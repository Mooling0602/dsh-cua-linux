// rc.3 seam checks against a real shared Host consumer. They do not start a
// desktop session, request permissions, create a native channel, or send input.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const directory = resolve(process.argv[2] ?? '')
assert(process.argv[2], 'Usage: node tests/seam.mjs /absolute/plugin/directory')

const installed = createRequire(join(directory, 'package.json'))
const pkg = installed('./package.json')
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const local = path => import(pathToFileURL(join(directory, path)))

const plugin = await import(pathToFileURL(installed.resolve(pkg.name)))
const { PLATFORM_GUIDANCE, linuxGuidance } = await local('dist/guidance.js')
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
  assert.match(text, /app\.setInteraction\('visual'\) or app\.setInteraction\('at-spi'\)/)
  assert.match(text, /APP_MODE_MISMATCH/)
  assert.match(text, /INTERACTION_UNAVAILABLE/)
  assert.doesNotMatch(text, /described above is not yet callable|待实现的接口/)
  assert(!text.includes('{platform-input-notes}'))
  assert(!text.includes('dsh-computer-use-linux'))
}
assert.match(rawBlocked, /System input is disabled in this profile/)
assert.match(rawAllowed, /useSystemInput: true on every supported call/)
assert.doesNotMatch(rawAllowed, /System input is disabled in this profile/)
assert.match(rawBlocked, /gdbus call --session --dest org\.a11y\.Bus/)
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
  assert.deepEqual(skills.map(skill => skill.name), ['computer-use'])
  assert.equal(skills[0].provider, 'dsh-cua')
  const skill = await enabled.ctx.skills.get('computer-use')
  assert.match(skill.content, /Level 1/)
  assert.match(skill.content, /Level 1 — System input/)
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

console.log('rc.3 seam: config, guidance, automatic computer-use skill and withdrawal passed')
