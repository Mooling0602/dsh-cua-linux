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
assert.equal(plugin.Config({}).progressiveDisclosure, true)
assert.equal(plugin.Config({ progressiveDisclosure: false }).progressiveDisclosure, false)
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

async function host(config, { skillTool = false } = {}) {
  const ctx = new Context()
  await testkit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await testkit.mountAgentLoopTestHarness(ctx)
  await ctx.plugin(ComputerUseRegistry)
  await ctx.plugin(Subprocess, [])
  await ctx.plugin(SkillRegistry)
  if (skillTool) await ctx.plugin(await load('dsh-tool-skill'))
  // Exercise raw disclosure without starting a program runtime. host.mjs covers both forms.
  const entry = await ctx.plugin(plugin, { agentPreset: false, ...config })
  const { agent } = await ctx.agents.create({ sessionId: 'linux-seam' })
  return { ctx, entry, scope: agent }
}

const cuaPrompt = async ({ ctx, scope }) => {
  const assembly = await ctx.systemPrompt.assemble({ scope })
  return assembly.sections.find(section => section.name === 'computer-use:dsh-cua')?.text ?? ''
}

const enabled = await host({})
try {
  assert.deepEqual(await enabled.ctx.skills.list(), [], 'CUA must not register a global skill')
  const options = { scope: enabled.scope }
  const skills = await enabled.ctx.skills.list(options)
  assert.deepEqual(skills.map(skill => skill.name), ['computer-use'])
  assert.equal(skills[0].provider, 'dsh-cua')
  const skill = await enabled.ctx.skills.get('computer-use', options)
  assert.match(skill.content, /Level 1/)
  assert.match(skill.content, /Level 1 — System input/)
  assert.equal(await enabled.ctx.skills.get('linux-at-spi-setup', options), undefined)
  assert.equal(await enabled.ctx.skills.get('linux-app-launch', options), undefined)
  assert.equal(await enabled.ctx.skills.get('dsh-computer-use-linux', options), undefined)
} finally {
  await enabled.entry.dispose()
  assert.deepEqual(await enabled.ctx.skills.list({ scope: enabled.scope }), [])
  await enabled.ctx.fiber.dispose()
}

const disabled = await host({ offerSkill: false })
try {
  assert.deepEqual(await disabled.ctx.skills.list({ scope: disabled.scope }), [])
  assert.equal(await disabled.ctx.skills.get('computer-use', { scope: disabled.scope }), undefined)
} finally {
  await disabled.entry.dispose()
  await disabled.ctx.fiber.dispose()
}

// Default progressive disclosure: with a model-visible shared skill tool,
// the prompt points to the shared skill while its provider supplies the full
// Linux API/platform guidance and optional packaged rules on demand.
const progressive = await host({}, { skillTool: true })
try {
  const prompt = await cuaPrompt(progressive)
  assert.match(prompt, /^Use cua to observe and operate native applications\./)
  assert.match(prompt, /before using cua, you MUST call skill\(\{ name: "computer-use" \}\)/)
  assert.doesNotMatch(prompt, /Linux: this provider targets only the Current Desktop/)
  assert.doesNotMatch(prompt, /Computer Use actions have four levels of disruption/)
  assert.equal(progressive.ctx.tools.get('cua', progressive.scope)?.name, 'cua')
  assert.equal(progressive.ctx.tools.get('skill', progressive.scope)?.name, 'skill')
  const skills = await progressive.ctx.skills.list({ scope: progressive.scope })
  assert.equal(skills.length, 1)
  assert.equal(skills[0].name, 'computer-use')
  assert.equal(skills[0].provider, 'dsh-cua')
  assert.deepEqual(skills[0].invocation, { modelInvocable: true, userInvocable: true })
  const skill = await progressive.ctx.skills.get('computer-use', { scope: progressive.scope })
  assert.match(skill.content, /^# CUA API reference and platform rules\n\nLinux: this provider targets only the Current Desktop/)
  assert.match(skill.content, /Computer Use actions have four levels of disruption/)
  assert.match(skill.content, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.match(skill.content, /useSystemInput: true on every supported call/)
  assert.match(skill.content, /Part 1 — Minimize disturbance to the user/)
} finally {
  await progressive.entry.dispose()
  assert.deepEqual(await progressive.ctx.skills.list({ scope: progressive.scope }), [])
  await progressive.ctx.fiber.dispose()
}

// offerSkill:false removes only the packaged behavioral rules; the API-only
// shared skill remains model-invocable and carries the Linux guidance.
const apiOnly = await host({ offerSkill: false }, { skillTool: true })
try {
  const prompt = await cuaPrompt(apiOnly)
  assert.match(prompt, /^Use cua to observe and operate native applications\./)
  assert.match(prompt, /before using cua, you MUST call skill\(\{ name: "computer-use" \}\)/)
  const skills = await apiOnly.ctx.skills.list({ scope: apiOnly.scope })
  assert.equal(skills.length, 1)
  assert.equal(skills[0].name, 'computer-use')
  assert.equal(skills[0].provider, 'dsh-cua')
  assert.deepEqual(skills[0].invocation, { modelInvocable: true, userInvocable: false })
  const skill = await apiOnly.ctx.skills.get('computer-use', { scope: apiOnly.scope })
  assert.match(skill.content, /^Linux: this provider targets only the Current Desktop/)
  assert.match(skill.content, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.doesNotMatch(skill.content, /^# Acting on the user’s computer/m)
  assert.doesNotMatch(skill.content, /Part 1 — Minimize disturbance to the user/)
} finally {
  await apiOnly.entry.dispose()
  assert.deepEqual(await apiOnly.ctx.skills.list(), [])
  await apiOnly.ctx.fiber.dispose()
}

// Explicit opt-out restores the full inline guidance; offerSkill then controls
// the ordinary rules-only shared skill as before.
const inline = await host({ progressiveDisclosure: false }, { skillTool: true })
try {
  const prompt = await cuaPrompt(inline)
  assert.match(prompt, /^Linux: this provider targets only the Current Desktop/)
  assert.match(prompt, /Computer Use actions have four levels of disruption/)
  assert.match(prompt, /gdbus call --session --dest org\.a11y\.Bus/)
  assert.match(prompt, /useSystemInput: true on every supported call/)
  assert.match(prompt, /This is the raw cua operation interface/)
  assert.doesNotMatch(prompt, /NOT in this prompt/)
  const skill = await inline.ctx.skills.get('computer-use', { scope: inline.scope })
  assert.match(skill.content, /^# Acting on the user’s computer/)
  assert.doesNotMatch(skill.content, /Linux: this provider targets only the Current Desktop/)
} finally {
  await inline.entry.dispose()
  await inline.ctx.fiber.dispose()
}

// Without the shared skill tool, progressive disclosure is ineligible and the
// executor falls back to the complete inline guidance.
const fallback = await host({})
try {
  const prompt = await cuaPrompt(fallback)
  assert.match(prompt, /^Linux: this provider targets only the Current Desktop/)
  assert.match(prompt, /Computer Use actions have four levels of disruption/)
  assert.match(prompt, /This is the raw cua operation interface/)
  assert.doesNotMatch(prompt, /NOT in this prompt/)
} finally {
  await fallback.entry.dispose()
  await fallback.ctx.fiber.dispose()
}

console.log('Host seam: config, official guidance, progressive skill disclosure, API-only mode, inline fallback and withdrawal passed')
