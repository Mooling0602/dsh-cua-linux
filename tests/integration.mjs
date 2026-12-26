// Opt-in Host test: run ONLY inside an isolated desktop with a disposable
// Zenity --entry fixture. Usage: node integration.mjs /absolute/plugin/directory PID
import assert from 'node:assert/strict'
import { mkdtemp, rm } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { basename, dirname, isAbsolute, join } from 'node:path'
import { pathToFileURL } from 'node:url'

const [directory, selector, mode] = process.argv.slice(2)
assert(isAbsolute(directory ?? ''), 'Expected the absolute path to the installed Linux plugin')
assert(/^[1-9]\d*$/.test(selector) && Number(selector) <= 0x7fffffff, 'Expected the fixture PID')
assert(mode === undefined || mode === '--private-focus')
if (mode === '--private-focus') {
  // Only desktop_private.rs supplies this environment. A headless compositor
  // does not isolate /dev/uinput, so system input stays blocked throughout.
  const runtime = process.env.XDG_RUNTIME_DIR
  assert.match(runtime, /^\/tmp\/dsh-cua-umbriel-[a-f0-9]+$/)
  assert.equal(dirname(process.env.WAYLAND_DISPLAY), runtime)
  assert.match(basename(process.env.WAYLAND_DISPLAY), /^wayland-\d+$/)
  assert.equal(process.env.DBUS_SESSION_BUS_ADDRESS, `unix:path=${runtime}/session`)
  assert.equal(process.env.AT_SPI_BUS_ADDRESS, `unix:path=${runtime}/accessibility`)
  assert(!process.env.DISPLAY && !process.env.WAYLAND_SOCKET && !process.env.CUA_TEST_PORTAL_WINDOW)
}
const installed = createRequire(join(directory, 'package.json'))
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))

// Use an in-memory permission store (no profileContext) and a fresh DSH home.
const home = await mkdtemp(join(tmpdir(), 'cua-linux-integration-'))
process.env.DSH_HOME = home
delete process.env.DSH_PROFILE
delete process.env.DSH_PROFILE_DIR
try {
  const { Context } = await load('cordis')
  const ctx = new Context()
  try {
    await exercise(ctx)
  } finally {
    await ctx.fiber.dispose()
  }
} finally {
  await rm(home, { recursive: true, force: true })
}

async function exercise(ctx) {
  const testkit = await load('dsh-agent-loop-testkit')
  const { CapabilitiesResult, NativeAppsResult, ActionResult } = await load('dsh-cua/protocol')
  await testkit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await testkit.mountAgentLoopTestHarness(ctx)
  await ctx.plugin((await load('dsh-attachment-local')).default, { dshHome: home })
  for (const name of ['dsh-computer-use', 'dsh-subprocess-local', 'dsh-user-questions']) {
    await ctx.plugin((await load(name)).default)
  }
  const plugin = await import(pathToFileURL(installed.resolve(installed('./package.json').name)))
  await ctx.plugin((await load('dsh-sandbox-local')).default)
  // This policy is local to the test Context. Only run trusted fixture code:
  // a private desktop and bus do not isolate files or kernel input devices.
  await ctx.plugin((await load('dsh-sandbox-policy')).default, { workspaceRoot: home, mode: 'danger-full-access' })
  const options = { blockSystemInput: true, ...(mode === '--private-focus'
    ? { indicator: false } : {}) }
  const standard = await ctx.plugin(plugin, options)
  const program = await ctx.agents.create({ sessionId: 'cua-linux-standard', meta: { cwd: home } })
  assert(ctx.tools.get('cua_run_code', program.agent), 'Missing standard CUA tool')
  const code = `const caps = await cua.getCapabilities(); const apps = await cua.listApps();
    if (caps.platform === 'linux' && apps.some(app => app.pid === ${selector} && app.id.startsWith('at-spi:'))) inspect('linux-atspi-ready')`
  const batch = await ctx.tools.execute({
    agent: program.agent, signal: AbortSignal.timeout(15000), calls: [{
      type: 'tool-call', id: 'linux-standard', name: 'cua_run_code',
      arguments: JSON.stringify({ code, description: 'Check Linux computer use' }),
    }],
  })
  assert.match(JSON.stringify(batch.results[0].result.content), /linux-atspi-ready/)
  console.log('cua_run_code: Linux application discovery passed')
  await program.dispose()
  await standard.dispose()
  const mounted = await ctx.plugin(plugin, { ...options, agentPreset: false,
    screenshotTarget: { longEdge: 1024, maxBytes: 1024 * 1024 } })
  assert.equal(ctx.computerUse.providerName, 'dsh-cua')
  assert(ctx.get('cuaAccess'), 'Missing native application consent service')
  // The shared systemStatus schema has no Linux member. Application decisions are
  // independent of that closed permission union and remain usable here.
  const decisions = await ctx.cuaAccess.applications()
  assert.deepEqual(decisions.allowedApps, [])
  assert.deepEqual(decisions.blockedApps, [])

  const choices = ['Deny', 'Allow for this session']
  let prompts = 0
  ctx.on('user-questions/request', async ({ questions }) => {
    assert.equal(questions.length, 1)
    const [{ id, options }] = questions
    assert.equal(id, 'cua-app-access')
    const icon = questions[0].intent.subject.icon
    assert.match(icon, /^data:image\/png;base64,iVBOR/)
    assert(icon.length <= 65536)
    const choice = choices[prompts++]
    assert(options.some(option => option.label === choice), 'Unexpected approval prompt')
    console.log(`cua-app-access: ${choice}`)
    return { answers: [{ id, selected: [choice] }] }
  })

  let sequence = 0
  async function call(agent, method, params = {}, expectedError) {
    const batch = await ctx.tools.execute({
      agent, signal: AbortSignal.timeout(15_000), calls: [{
        type: 'tool-call', id: `linux-${++sequence}`, name: 'cua',
        arguments: JSON.stringify({ method, params }),
      }],
    })
    assert.equal(batch.results.length, 1)
    const { result } = batch.results[0]
    const message = `${method}: ${JSON.stringify(result.content).slice(0, 800)}`
    assert.equal(result.isError, Boolean(expectedError), message)
    if (expectedError) assert.match(message, expectedError)
    console.log(`cua.${method}: ${expectedError ? 'denied as expected' : 'ok'}`)
    return result.value
  }

  const first = await ctx.agents.create({ sessionId: 'cua-linux-denied' })
  const caps = CapabilitiesResult.parse(await call(first.agent, 'getCapabilities'))
  assert.equal(caps.platform, 'linux')
  assert.equal(caps.systemInput, false)
  assert(caps.methods.includes('screenshot'))
  assert(caps.methods.includes('activate'))
  assert.equal(typeof caps.permissions.screenRecording, 'boolean')
  assert.equal(caps.permissions.systemInput, undefined)
  const apps = NativeAppsResult.parse(await call(first.agent, 'listApps'))
  const fixture = apps.find(app => app.pid === Number(selector) && app.id.startsWith('at-spi:'))
  assert(fixture, `Route-qualified AT-SPI row for fixture PID ${selector} not in listApps`)
  const fixtureSelector = fixture.id
  await call(first.agent, 'getApp', { selector: fixtureSelector }, /APP_ACCESS_DENIED/)
  assert.equal(prompts, 1)
  await first.dispose()

  const second = await ctx.agents.create({ sessionId: 'cua-linux-approved' })
  const { agent } = second
  const { appHandle } = await call(agent, 'getApp', { selector: fixtureSelector })
  assert.equal(prompts, 2)
  const windows = await call(agent, 'listWindows', { appHandle })
  assert.equal(windows.length, 1, 'Expected exactly one fixture window')
  const target = { appHandle, windowId: windows[0].windowId }
  if (mode === '--private-focus') {
    assert.equal(windows[0].title, 'DSH CUA Headless Alpha')
    assert.equal(caps.permissions.screenRecording, false)
    await call(agent, 'screenshot', target, /UNSUPPORTED_OPERATION/)
    for (const changed of [true, false]) {
      const result = await call(agent, 'activate', { appHandle })
      assert.equal(result.dispatched, changed)
      assert.equal(result.foregroundChanged, changed)
    }
  }
  await call(agent, 'getState', { ...target, windowId: 'not-this-window' }, /WINDOW_NOT_FOUND/)
  await call(agent, 'screenshot', { ...target, windowId: 'not-this-window' }, /WINDOW_NOT_FOUND/)
  const before = await call(agent, 'getState', target)
  if (process.env.CUA_TEST_PORTAL_WINDOW === '1') {
    assert(caps.permissions.screenRecording, 'Missing portal capture backend')
    console.log('Window bounds:', windows[0].bounds)
    const image = await call(agent, 'screenshot', target)
    assert.equal(image.windowId, target.windowId)
    assert.equal(image.coordinateSpace, 'screenshot-pixels')
    assert(image.pixelWidth > 0 && image.pixelHeight > 0)
    console.log(`Approved window: ${image.pixelWidth}x${image.pixelHeight}`)
  }
  const entry = before.tree.match(/^\s*\[(e\d+)\]\s+text box\b/m)
  assert(entry, 'No text box in the fixture tree')
  const value = 'ViaDSH123'
  const edit = await call(agent, 'setValue', {
    ...target, snapshotId: before.snapshotId, elementId: entry[1], value,
  })
  assert(ActionResult.parse(edit).dispatched, 'Text edit was not dispatched')
  const after = await call(agent, 'getState', target)
  assert(after.tree.includes(value), 'The new tree did not contain the edited value')
  await call(agent, 'invoke', { ...target, snapshotId: before.snapshotId, elementId: entry[1] }, /STALE_SNAPSHOT/)
  const ok = after.tree.match(/^\s*\[(e\d+)\]\s+button "OK"/m)
  assert(ok, 'No OK button in the refreshed fixture tree')
  const actions = await call(agent, 'listActions', { ...target, snapshotId: after.snapshotId, elementId: ok[1] })
  assert(actions.some(name => name.toLowerCase() === 'click'))
  const click = await call(agent, 'invoke', {
    ...target, snapshotId: after.snapshotId, elementId: ok[1],
  })
  assert(ActionResult.parse(click).dispatched, 'OK was not dispatched')
  assert.equal(prompts, 2)
  await second.dispose()
  await mounted.dispose()
  assert.equal(ctx.computerUse.providerName, undefined)
  assert.equal(ctx.tools.get('cua'), undefined)
  console.log(`dsh-cua linux: session consent, ${value} readback, OK and teardown passed`)
}
