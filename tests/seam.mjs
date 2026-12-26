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
const { PLATFORM_GUIDANCE, GUIDANCE, PROGRAM_GUIDANCE, linuxGuidance } = await local('lib/guidance.js')
const sharedGuidance = await import(pathToFileURL(cua.resolve('@deepseek-ai/dsh-cua/guidance')))
assert.equal(plugin.name, 'cua-linux')
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
assert.equal(plugin.Config({}).offerSkill, true)
assert.equal(plugin.Config({ offerSkill: false }).offerSkill, false)
assert.equal(plugin.Config({}).agentPreset, 'ptc')
assert.equal(plugin.Config({}).simulateUserInput, false)
assert.equal(plugin.Config({}).blockSystemInput, undefined)
assert.equal(plugin.Config({}).requireSystemInputApproval, true)
assert.equal(plugin.Config({}).screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({}).approvalTimeoutMs, 30_000)
assert.equal(plugin.Config({ approvalTimeoutMs: false }).approvalTimeoutMs, false)
assert.equal(plugin.Config({ simulateUserInput: true }).simulateUserInput, true)
assert.throws(() => plugin.apply({}, plugin.Config({ helperPath: 'bin/dsh-cua-atspi' })), /helperPath must be absolute/)
assert.throws(() => plugin.apply({}, plugin.Config({ simulateUserInput: true })), /simulateUserInput/)
assert.equal(GUIDANCE, linuxGuidance('raw', false))
assert.equal(PROGRAM_GUIDANCE, linuxGuidance('standalone', false))
assert(GUIDANCE.startsWith(`${PLATFORM_GUIDANCE}\n\nUse cua`))
assert(!PLATFORM_GUIDANCE.includes('##'))

const rawBlocked = linuxGuidance('raw', false)
const rawAllowed = linuxGuidance('raw', true)
const programAllowed = linuxGuidance('standalone', true)
for (const text of [rawBlocked, rawAllowed, programAllowed]) {
  assert(PLATFORM_GUIDANCE.length > 0)
  assert.match(text, /^Linux:/)
  assert.match(text, /Computer Use actions have four levels of disruption/)
  assert.match(text, /at-spi: or visual: prefix/)
  assert.match(text, /Pass an id unchanged to cua\.getApp/)
  assert.match(text, /saveScreenCaptureAuthorization/)
  assert.match(text, /window-only ScreenCast picker/)
  assert.match(text, /Never select, approve, dismiss, or bypass a prompt/)
  assert.match(text, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.match(text, /Proactively|Tell the user AT-SPI may be available/)
  assert.match(text, /does not authorize DSH application access/)
  assert.match(text, /Respect refusal or an explicit choice of visual/)
  assert.match(text, /diagnose at-spi2-core\/org\.a11y\.Bus activation/)
  assert.match(text, /GTK_A11Y.*NO_AT_BRIDGE.*AT_SPI_BUS_ADDRESS/)
  assert.match(text, /distribution and NixOS layouts/)
  assert.match(text, /Restore a previously disabled setting/)
  assert.match(text, /narrow startup exception/)
  assert.match(text, /rediscover the app and obtain a fresh getApp handle/)
  assert.match(text, /app\.show\(\).*Linux does not advertise show/)
  assert.match(text, /cua\.getApp\(selector: string\).*route-qualified id/)
  assert.match(text, /app\.launch\(\).*Linux takes no options/)
  assert.match(text, /does not advertise typeText/)
  assert.match(text, /does not advertise paste/)
  assert.match(text, /does not advertise scroll/)
  assert.match(text, /does not advertise drag/)
  assert.match(text, /does not advertise selectText/)
  assert.doesNotMatch(text, /setInteraction/)
  assert.doesNotMatch(text, /getApp\(selector: string, options/)
  assert.doesNotMatch(text, /interaction: 'at-spi' \| 'visual'/)
  assert.doesNotMatch(text, /described above is not yet callable|待实现的接口/)
  assert(!text.includes('{platform-input-notes}'))
  assert(!text.includes('dsh-computer-use-linux'))
  assert(!text.includes('linux-at-spi-setup'))
  assert(!text.includes('linux-app-launch'))
  assert.match(text, /Save screen capture|saveScreenCaptureAuthorization/)
}
assert.match(rawBlocked, /System input is disabled in this profile/)
assert.match(rawAllowed, /useSystemInput: true on every supported call/)
assert.doesNotMatch(rawAllowed, /System input is disabled in this profile/)
assert.match(rawAllowed, /normalized integer ratios into window points/)
assert.match(rawAllowed, /moveBy: true, pass signed 32-bit \[dx, dy\]/)
assert.match(rawAllowed, /systemPointerMoved reports requested nonzero relative motion/)
assert.match(rawAllowed, /current display window id/)
assert.doesNotMatch(rawAllowed, /relative: boolean|relative: true/)
const enabledInstructions = sharedGuidance.withSystemInputGuidance(rawAllowed)
assert.match(enabledInstructions, /mouseMove\(target: string \| \[number, number\], options\?: \{ normalized\?: boolean, moveBy\?: true, useSystemInput\?: boolean \}\)/)
assert.match(enabledInstructions, /click\(target: string \| \[number, number\], options\?: \{ .*useSystemInput\?: boolean \}\)/)
assert.match(enabledInstructions, /For moveBy, match useSystemInput to the held mouse button\./)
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
  assert.deepEqual(skills.map(skill => skill.name), ['computer-use'])
  assert.equal(skills[0].provider, 'dsh-cua')
  const skill = await enabled.ctx.skills.get('computer-use')
  assert.match(skill.content, /Level 1/)
  assert.match(skill.content, /Level 1 — System input/)
  assert.equal(await enabled.ctx.skills.get('linux-at-spi-setup'), undefined)
  assert.equal(await enabled.ctx.skills.get('linux-app-launch'), undefined)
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
} finally {
  await disabled.entry.dispose()
  await disabled.ctx.fiber.dispose()
}

console.log('Host seam: config, official guidance, shared skill and withdrawal passed')
