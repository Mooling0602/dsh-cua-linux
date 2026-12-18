// Seam checks against a real shared Host consumer. They do not start a
// desktop session, request permissions, create a native channel, or send input.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const directory = resolve(process.argv[2] ?? '')
assert(process.argv[2], 'Usage: node tests/seam.mjs /absolute/plugin/directory')

const installed = createRequire(join(directory, 'package.json'))
const pkg = installed('./package.json')
assert.equal(installed('@deepseek-ai/dsh-cua/package.json').version, pkg.dependencies['@deepseek-ai/dsh-cua'])
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const local = path => import(pathToFileURL(join(directory, path)))

const plugin = await import(pathToFileURL(installed.resolve(pkg.name)))
const { PLATFORM_GUIDANCE, linuxGuidance } = await local('dist/guidance.js')
const {
  ATSPI_SETUP_SKILL_NAME, LAUNCH_SKILL_NAME, LINUX_ATSPI_SKILL, LINUX_APP_LAUNCH_SKILL,
} = await local('dist/skill.js')
assert.equal(plugin.name, 'cua-linux')
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
assert.equal(plugin.Config({}).offerSkill, true)
assert.equal(plugin.Config({ offerSkill: false }).offerSkill, false)
assert.equal(plugin.Config({}).agentPreset, 'ptc')
assert.equal(plugin.Config({}).screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({}).approvalTimeoutMs, 30_000)
assert.equal(plugin.Config({ approvalTimeoutMs: false }).approvalTimeoutMs, false)
assert.throws(() => plugin.apply({}, plugin.Config({ helperPath: 'bin/dsh-cua-atspi' })), /helperPath must be absolute/)

const rawBlocked = linuxGuidance('raw', false)
const rawAllowed = linuxGuidance('raw', true)
const programAllowed = linuxGuidance('standalone', true)
for (const text of [rawBlocked, rawAllowed, programAllowed]) {
  assert(PLATFORM_GUIDANCE.length > 0)
  assert.match(text, /^Linux:/)
  assert.match(text, /Computer Use actions have four levels of disruption/)
  assert.match(text, /mode is current.*or virtual/)
  assert.match(text, /interaction is at-spi or visual/)
  assert.match(text, /saveScreenCaptureAuthorization/)
  assert.match(text, /Current Desktop visual screenshots instead ask the user once/)
  assert(text.includes(`read the \`${LAUNCH_SKILL_NAME}\` skill`))
  assert.match(text, /app\.setInteraction\('visual'\) or app\.setInteraction\('at-spi'\)/)
  assert.match(text, /Current Desktop supports both interactions through separate getApp selections/)
  assert.match(text, /APP_MODE_MISMATCH/)
  assert.match(text, /INTERACTION_UNAVAILABLE/)
  assert.match(text, /Proactively tell the user that you may be able to check/)
  assert.match(text, /may persist/)
  assert.match(text, /Never change accessibility settings without their authorization/)
  assert(text.includes(`read the \`${ATSPI_SETUP_SKILL_NAME}\` skill`))
  assert.doesNotMatch(text, /described above is not yet callable|待实现的接口/)
  assert(!text.includes('{platform-input-notes}'))
  assert(!text.includes('dsh-computer-use-linux'))
}
assert.match(rawBlocked, /System input is disabled in this profile/)
assert.match(rawAllowed, /useSystemInput: true on every supported call/)
assert.doesNotMatch(rawAllowed, /System input is disabled in this profile/)
assert.doesNotMatch(rawBlocked, /gdbus call --session --dest org\.a11y\.Bus/)
const rawWithoutSkills = linuxGuidance('raw', false, false)
assert.match(rawWithoutSkills, /Proactively tell the user that you may be able to check/)
  assert.match(rawWithoutSkills, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.match(rawWithoutSkills, /DSH and this plugin do not enable AT-SPI/)
  assert.match(rawWithoutSkills, /you are responsible for diagnosing and resolving setup problems yourself/)
  assert.match(rawWithoutSkills, /ServiceUnknown/)
  assert.match(rawWithoutSkills, /GTK_A11Y=none.*NO_AT_BRIDGE=1/)
  assert.match(rawWithoutSkills, /distribution- and session-appropriate tools and configuration/)
  assert.match(rawWithoutSkills, /obtain separate explicit permission before taking that step/)
  assert.match(rawWithoutSkills, /Launching: prefer cua for a discovered installed entry/)
  assert.match(rawWithoutSkills, /startup exception/)
assert.match(rawBlocked, /typeText accepts Unicode through the private keyboard/)
assert.match(rawAllowed, /typeText has no useSystemInput option/)
assert.match(rawAllowed, /does not advertise show and cannot restore an application window/)
assert.match(rawAllowed, /does not advertise scroll/)
assert.match(rawAllowed, /does not advertise drag/)
assert.match(rawAllowed, /does not advertise selectText/)
assert.match(rawAllowed, /The Virtual Screen does not offer activation/)
assert.notEqual(rawAllowed, programAllowed)
assert.match(rawAllowed, /This is the raw cua operation interface/)
assert.match(programAllowed, /This is the cua_run_code program interface/)

const { Context } = await load('cordis')
const testkit = await load('dsh-agent-loop-testkit')
const ComputerUseRegistry = (await load('dsh-computer-use')).default
const Subprocess = (await load('dsh-subprocess')).default
const SkillRegistry = (await load('dsh-skill')).default

async function host(config) {
  const ctx = new Context()
  await testkit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await testkit.mountAgentLoopTestHarness(ctx)
  await ctx.plugin(ComputerUseRegistry)
  await ctx.plugin(Subprocess, [])
  await ctx.plugin(SkillRegistry)
  const entry = await ctx.plugin(plugin, config)
  return { ctx, entry }
}

const enabled = await host({})
try {
  const skills = await enabled.ctx.skills.list()
  assert.deepEqual(skills.map(skill => skill.name).sort(), ['computer-use', ATSPI_SETUP_SKILL_NAME, LAUNCH_SKILL_NAME].sort())
  assert.equal(skills.find(skill => skill.name === 'computer-use').provider, 'dsh-cua')
  const skill = await enabled.ctx.skills.get('computer-use')
  assert.match(skill.content, /Level 1/)
  assert.match(skill.content, /Level 1 — System input/)
  const atspi = await enabled.ctx.skills.get(ATSPI_SETUP_SKILL_NAME)
  assert.equal(atspi.provider, 'dsh-cua-linux')
  assert.equal(atspi.content, LINUX_ATSPI_SKILL.content)
  assert.match(atspi.content, /Do not silently make Current Desktop visual the default/)
  assert.match(atspi.content, /wait for the user to authorize that assistance/)
  assert.match(atspi.content, /DSH and this plugin do not enable AT-SPI/)
  assert.match(atspi.content, /own the setup: the commands are examples, not the end of your work/)
  assert.match(atspi.content, /If a command fails, do not stop there, blame the plugin/)
  assert.match(atspi.content, /missing from the running session/)
  assert.match(atspi.content, /same user's session bus, runtime directory and Wayland\/X display/)
  assert.match(atspi.content, /including on NixOS and other non-FHS layouts/)
  assert.match(atspi.content, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.match(atspi.content, /Set org\.a11y\.Status IsEnabled '<true>'/)
  assert.match(atspi.content, /does not approve any DSH application/)
  assert.match(atspi.content, /set it back to false/)
  const launch = await enabled.ctx.skills.get(LAUNCH_SKILL_NAME)
  assert.equal(launch.provider, 'dsh-cua-linux')
  assert.equal(launch.content, LINUX_APP_LAUNCH_SKILL.content)
  assert.match(launch.content, /mode: "current"/)
  assert.match(launch.content, /--force-renderer-accessibility/)
  assert.match(launch.content, /Never use it to bypass an explicit CUA denial/)
  assert.match(launch.content, /Rediscover before operating/)
  assert.equal(await enabled.ctx.skills.get('dsh-computer-use-linux'), undefined)
} finally {
  await enabled.entry.dispose()
  assert.deepEqual(await enabled.ctx.skills.list(), [])
  await enabled.ctx.fiber.dispose()
}

const disabled = await host({ offerSkill: false })
try {
  assert.deepEqual(await disabled.ctx.skills.list(), [])
  assert.equal(await disabled.ctx.skills.get('computer-use'), undefined)
  assert.equal(await disabled.ctx.skills.get(ATSPI_SETUP_SKILL_NAME), undefined)
  assert.equal(await disabled.ctx.skills.get(LAUNCH_SKILL_NAME), undefined)
} finally {
  await disabled.entry.dispose()
  await disabled.ctx.fiber.dispose()
}

console.log('Host seam: config, proactive AT-SPI and launch guidance, supplemental skills and withdrawal passed')
