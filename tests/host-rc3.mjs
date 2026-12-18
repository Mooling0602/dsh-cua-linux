// Exercise the shared Host, authorization flow, tool execution and attachment
// path against a controlled helper. The helper is only a protocol peer: native
// Linux behavior is covered separately by tests/native-contract.mjs.
import assert from 'node:assert/strict'
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const directory = resolve(process.argv[2] ?? '')
assert(process.argv[2], 'Usage: node tests/host-rc3.mjs /absolute/plugin/directory')
const installed = createRequire(join(directory, 'package.json'))
assert.equal(installed('@deepseek-ai/dsh-cua/package.json').version, installed('./package.json').dependencies['@deepseek-ai/dsh-cua'])
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const plugin = await import(pathToFileURL(installed.resolve(installed('./package.json').name)))

const icon = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
const home = mkdtempSync(join(tmpdir(), 'cua-linux-host-rc3-'))
const log = join(home, 'native.jsonl')
const helper = join(home, 'controlled-helper.mjs')
writeFileSync(helper, `#!${process.execPath}
import { appendFileSync } from 'node:fs'
import { createInterface } from 'node:readline'
const log = ${JSON.stringify(log)}
const icon = ${JSON.stringify(icon)}
const image = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
let value = 'before'
let running = false
let deniedLaunched = false
let interaction = 'at-spi'
let pendingOptions = null
const identity = name => ({ id: 'a'.repeat(63) + ({ 'Fixture Editor': 'a', 'Stopped Editor': 'b', 'Denied Editor': 'c', 'Current Launcher': 'd' })[name], name, executablePath: '/usr/bin/fixture-editor' })
const selectorRows = () => [
  { id: 'app-run', identity: 'identity-run', name: 'Fixture Editor', displayName: 'Fixture Editor', pid: 4242, isRunning: true },
]
const currentVisualRow = { id: 'app-current-visual', identity: null, name: 'Clash Verge', displayName: 'Clash Verge', isRunning: true }
const decodeSelector = selector => {
  if (typeof selector === 'string' && selector.startsWith('@linux-cua:getApp:1:')) {
    return JSON.parse(Buffer.from(selector.slice('@linux-cua:getApp:1:'.length), 'hex').toString('utf8'))
  }
  return { selector, mode: undefined, interaction: undefined }
}
const windows = [{ windowId: 'win-1', appName: 'Fixture Editor', title: 'Fixture Editor', bounds: { x: 10, y: 20, width: 320, height: 240 }, isOnScreen: true, onCurrentSpace: null }]
const tree = () => '[e1] text box "Editor" text=' + JSON.stringify(value) + '\\n[e2] button "OK"'
function send(id, result) { process.stdout.write(JSON.stringify({ id, result }) + '\\n') }
createInterface({ input: process.stdin }).on('line', line => {
  const message = JSON.parse(line)
  if (message.type === 'hello') {
    appendFileSync(log, JSON.stringify({ pid: process.pid, hello: message }) + '\\n')
    return
  }
  if (!('method' in message)) return
  const { id, method, params = {} } = message
  appendFileSync(log, JSON.stringify({ pid: process.pid, method, params }) + '\\n')
  switch (method) {
    case 'getCapabilities': return send(id, { permissions: { accessibility: true, screenRecording: true }, sessionLocked: null })
    case 'listApps': return send(id, [...selectorRows(), currentVisualRow])
    case 'findApps': {
      if (params.query !== null && params.query !== undefined && params.query.trim() === '') {
        return process.stdout.write(JSON.stringify({ id, error: { code: 'INVALID_QUERY', message: 'Enter a non-blank application query' } }) + '\\n')
      }
      return send(id, [...selectorRows(), { id: 'app-pending', identity: null, displayName: 'Stopped Editor (Virtual Screen)', isRunning: false }, { id: 'app-denied', identity: null, displayName: 'Denied Editor (Virtual Screen)', isRunning: false }, { id: 'app-current-pending', identity: null, displayName: 'Current Launcher (Current Desktop)', isRunning: false }])
    }
    case 'getApp': {
      const request = decodeSelector(params.selector)
      if (request.mode === 'current' && request.interaction === 'visual' && request.selector === currentVisualRow.id) {
        return send(id, { appHandle: 'linux:visual-1', name: 'Clash Verge', running: true, authorization: { id: 'b'.repeat(64), name: 'Clash Verge', persistable: false }, applicationIcon: icon })
      }
      if (request.mode === 'current' && request.selector === 'app-current-pending' && ['at-spi', 'visual'].includes(request.interaction)) {
        pendingOptions = { ...request, handle: 'linux:current-pending-' + request.interaction }
        return send(id, { appHandle: pendingOptions.handle, name: 'Current Launcher', running: false, authorization: { ...identity('Current Launcher'), persistable: false }, applicationIcon: icon })
      }
      if (request.mode !== 'virtual' || !['at-spi', 'visual'].includes(request.interaction)) return process.stdout.write(JSON.stringify({ id, error: { code: 'INVALID_ARGUMENT', message: 'getApp requires explicit mode and interaction' } }) + '\\n')
      if (request.selector === 'app-pending') { pendingOptions = { ...request, handle: 'linux:pending-1' }; return send(id, { appHandle: 'linux:pending-1', name: 'Stopped Editor', running: false, authorization: { ...identity('Stopped Editor'), persistable: false }, applicationIcon: icon }) }
      if (request.selector === 'app-denied') return send(id, { appHandle: 'linux:denied-1', name: 'Denied Editor', running: false, authorization: { ...identity('Denied Editor'), persistable: false } })
      return send(id, { appHandle: 'linux:run-1', name: 'Fixture Editor', running: true, authorization: { ...identity('Fixture Editor'), persistable: false }, applicationIcon: icon })
    }
    case 'launchApp': {
      if (!pendingOptions || params.appHandle !== pendingOptions.handle) return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'launch requires explicit pending options' } }) + '\\n')
      if (params.appHandle === 'linux:denied-1') { deniedLaunched = true; return send(id, { appHandle: params.appHandle, name: 'Denied Editor', running: true }) }
      const launched = { handle: pendingOptions.handle, name: pendingOptions.selector === 'app-current-pending' ? 'Current Launcher' : 'Stopped Editor' }
      running = true
      pendingOptions = null
      return send(id, { appHandle: launched.handle, name: launched.name, running: true })
    }
    case 'listWindows': return send(id, windows)
    case 'getState': {
      if (params.windowId !== undefined && params.windowId !== null && params.windowId !== 'win-1') return process.stdout.write(JSON.stringify({ id, error: { code: 'WINDOW_NOT_FOUND', message: 'Refresh the window list' } }) + '\\n')
      return send(id, { appHandle: params.appHandle, windowId: params.windowId ?? null, snapshotId: 'snapshot-' + (value === 'before' ? '1' : '2'), tree: tree(), windows, truncated: false, hasUnreadableElements: false })
    }
    case 'listActions': {
      if (typeof params.elementId === 'string' && params.elementId.startsWith('@linux-cua:control:1:')) {
        const control = JSON.parse(Buffer.from(params.elementId.slice('@linux-cua:control:1:'.length), 'hex').toString('utf8'))
        if (control.appHandle !== params.appHandle) return process.stdout.write(JSON.stringify({ id, error: { code: 'INVALID_ARGUMENT', message: 'Control handle mismatch' } }) + '\\n')
        if (control.op === 'setInteraction') {
          const current = {
            'linux:visual-1': 'visual',
            'linux:current-pending-visual': 'visual',
            'linux:current-pending-at-spi': 'at-spi',
          }[params.appHandle]
          if (current) {
            if (current === control.interaction) return send(id, { interaction: current, changed: false })
            return process.stdout.write(JSON.stringify({ id, error: { code: 'INTERACTION_UNAVAILABLE', message: 'Select the other interaction with getApp' } }) + '\\n')
          }
          const changed = interaction !== control.interaction
          interaction = control.interaction
          return send(id, { interaction, changed })
        }
        if (control.op === 'configureLaunch') {
          if (!pendingOptions || pendingOptions.handle !== params.appHandle || pendingOptions.handle !== control.appHandle) return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'Application already running' } }) + '\\n')
          pendingOptions = { ...pendingOptions, mode: control.mode, interaction: control.interaction }
          return send(id, { interaction: control.interaction, changed: false })
        }
      }
      return send(id, ['click'])
    }
    case 'getActionSchema': return send(id, { type: 'object', properties: { argument: {} }, required: [], additionalProperties: false })
    case 'performAction': case 'setValue': case 'invoke': case 'click': case 'toggleMouse': case 'typeText': case 'pressKey': case 'sendKeyEvent': {
      if (method === 'setValue') value = params.value
      return send(id, { dispatched: true })
    }
    case 'mouseMove': return send(id, { dispatched: true, hoverRoute: 'system-pointer', systemPointerMoved: true })
    case 'screenshot': return send(id, { mimeType: 'image/png', data: image, pixelWidth: 1, pixelHeight: 1, bounds: { x: 10, y: 20, width: 1, height: 1 }, windowId: params.windowId, coordinateSpace: 'window-points' })
    default: return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'Controlled helper does not implement ' + method } }) + '\\n')
  }
})
`, { mode: 0o744 })
try { chmodSync(helper, 0o744) } catch {}
process.env.DSH_HOME = join(home, 'dsh-home')
delete process.env.DSH_PROFILE
delete process.env.DSH_PROFILE_DIR

let ctx
let provider
try {
  const { Context } = await load('cordis')
  ctx = new Context()
  const testkit = await load('dsh-agent-loop-testkit')
  await testkit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await testkit.mountAgentLoopTestHarness(ctx)
  await ctx.plugin((await load('dsh-attachment-local')).default, { dshHome: join(home, 'attachments') })
  for (const name of ['dsh-computer-use', 'dsh-subprocess-local', 'dsh-user-questions']) {
    await ctx.plugin((await load(name)).default)
  }
  await ctx.plugin((await load('dsh-sandbox-local')).default)
  await ctx.plugin((await load('dsh-sandbox-policy')).default, { workspaceRoot: home, mode: 'danger-full-access' })
  provider = await ctx.plugin(plugin, {
    helperPath: helper,
    agentPreset: false,
    offerSkill: false,
    blockSystemInput: false,
    requireSystemInputApproval: false,
    indicator: false,
    preview: false,
    screenshotTimeoutMs: 5000,
    screenshotTarget: { longEdge: 64, maxBytes: 65536 },
  })
  assert.equal(ctx.computerUse.providerName, 'dsh-cua')
  const rawTool = ctx.tools.get('cua')
  assert(rawTool, 'Missing raw cua tool')
  const schema = rawTool.parameters
  for (const method of ['getApp', 'launchApp']) {
    const branch = schema.oneOf.find(item => item.properties?.method?.const === method)
    assert.deepEqual([...branch.properties.params.required].sort(), method === 'getApp'
      ? ['interaction', 'mode', 'selector'] : ['appHandle', 'interaction', 'mode'])
  }
  const switchBranch = schema.oneOf.find(item => item.properties?.method?.const === 'setInteraction')
  assert.deepEqual(switchBranch.properties.params.required, ['appHandle', 'interaction'])
  assert.match(rawTool.description, /setInteraction|interaction/i)

  const choices = ['Allow for this session', 'Allow for this session', 'Deny', 'Allow for this session', 'Allow for this session', 'Allow for this session']
  let prompts = 0
  ctx.on('user-questions/request', async ({ questions }) => {
    assert.equal(questions.length, 1)
    const [{ id, options, intent }] = questions
    assert.equal(id, 'cua-app-access')
    const choice = choices[prompts++] ?? 'Allow for this session'
    assert(options.some(option => option.label === choice), 'Unexpected approval option')
    if (choice === 'Allow for this session') assert.equal(intent.subject.icon, icon)
    return { answers: [{ id, selected: [choice] }] }
  })

  const agent = await ctx.agents.create({ sessionId: 'cua-linux-host-rc3' })
  let sequence = 0
  const call = async (method, params = {}, expected) => {
    const batch = await ctx.tools.execute({
      agent: agent.agent, signal: AbortSignal.timeout(15000), calls: [{
        type: 'tool-call', id: `host-rc3-${++sequence}`, name: 'cua', arguments: JSON.stringify({ method, params }),
      }],
    })
    assert.equal(batch.results.length, 1)
    const { result } = batch.results[0]
    const message = `${method}: ${JSON.stringify(result.content).slice(0, 1200)}`
    if (expected instanceof RegExp) {
      assert.equal(result.isError, true, message)
      assert.match(message, expected)
      console.log(`cua.${method}: refused as expected`)
      return undefined
    }
    assert.equal(result.isError, false, message)
    console.log(`cua.${method}: ok`)
    return result.value
  }

  const caps = await call('getCapabilities')
  assert.equal(caps.platform, 'linux')
  assert.equal(caps.systemInput, true)
  assert.equal(caps.permissions.systemInput, undefined)
  assert.equal(caps.methods.includes('show'), false)
  assert.equal(caps.methods.includes('launchApp'), false)
  assert.equal(caps.methods.includes('setInteraction'), true)
  const applications = await call('listApps')
  assert.equal(applications.length, 2)
  const listedVirtual = applications.find(row => row.id === 'app-run')
  assert.equal(listedVirtual.isRunning, true)
  assert.equal(listedVirtual.identity, 'identity-run')
  const listedCurrentVisual = applications.find(row => row.id === 'app-current-visual')
  assert.equal(listedCurrentVisual.isRunning, true)
  assert.equal(listedCurrentVisual.identity, null)
  await call('findApps', { query: 'Editor' }).then(rows => {
    assert.equal(rows.length, 4)
    assert.equal(rows.find(row => row.id === 'app-current-pending').isRunning, false)
  })
  await call('findApps', { query: '   ' }, /INVALID_QUERY/)

  await call('getApp', { selector: 'app-run' }, /getApp params\.mode/)
  await call('getApp', { selector: 'app-run', mode: 'somewhere', interaction: 'at-spi' }, /mode must be current or virtual/)
  await call('getApp', { selector: 'app-run', mode: 'virtual', interaction: 'guessing' }, /interaction must be at-spi or visual/)
  await call('getApp', { selector: 'app-run', mode: 'virtual', interaction: 'at-spi', extra: true }, /not accepted/)
  await call('launchApp', { appHandle: 'linux:pending-1' }, /mode must be current or virtual/)
  await call('setInteraction', { appHandle: 'linux:run-1' }, /interaction must be at-spi or visual/)

  const selected = await call('getApp', { selector: 'app-run', mode: 'virtual', interaction: 'at-spi' })
  assert.equal(prompts, 1)
  assert.deepEqual(Object.keys(selected).sort(), ['appHandle', 'name', 'running'])
  assert.equal(selected.running, true)
  const appHandle = selected.appHandle
  const stopped = await call('getApp', { selector: 'app-pending', mode: 'virtual', interaction: 'visual' })
  assert.equal(prompts, 2)
  assert.equal(stopped.running, true)
  assert.equal(stopped.appHandle, 'linux:pending-1')
  await call('getApp', { selector: 'app-denied', mode: 'virtual', interaction: 'at-spi' }, /APP_ACCESS_DENIED/)
  const currentVisual = await call('getApp', { selector: 'app-current-visual', mode: 'current', interaction: 'visual' })
  assert.equal(prompts, 4)
  assert.deepEqual(Object.keys(currentVisual).sort(), ['appHandle', 'name', 'running'])
  assert.equal(currentVisual.appHandle, 'linux:visual-1')
  assert.equal(currentVisual.running, true)
  const currentLaunched = await call('getApp', { selector: 'app-current-pending', mode: 'current', interaction: 'at-spi' })
  assert.equal(prompts, 5)
  assert.equal(currentLaunched.running, true)
  assert.equal(currentLaunched.appHandle, 'linux:current-pending-at-spi')
  await call('setInteraction', { appHandle: currentLaunched.appHandle, interaction: 'visual' }, /INTERACTION_UNAVAILABLE/)
  await call('setInteraction', { appHandle: currentVisual.appHandle, interaction: 'at-spi' }, /INTERACTION_UNAVAILABLE/)
  assert.deepEqual(await call('setInteraction', { appHandle: currentVisual.appHandle, interaction: 'visual' }), { interaction: 'visual', changed: false })

  const listed = await call('listWindows', { appHandle })
  assert.equal(listed[0].windowId, 'win-1')
  const before = await call('getState', { appHandle, windowId: 'win-1', includeMenus: true, details: true })
  assert.equal(before.windowId, 'win-1')
  assert.match(before.tree, /before/)
  await call('setValue', { appHandle, windowId: 'win-1', snapshotId: before.snapshotId, elementId: 'e1', value: 'after' })
  const after = await call('getState', { appHandle, windowId: 'win-1' })
  assert.match(after.tree, /after/)
  await call('getState', { appHandle, windowId: 'not-this-window' }, /WINDOW_NOT_FOUND/)
  await call('listActions', { appHandle, windowId: 'win-1', snapshotId: after.snapshotId, elementId: 'e2' }).then(actions => assert.deepEqual(actions, ['click']))
  const action = await call('invoke', { appHandle, windowId: 'win-1', snapshotId: after.snapshotId, elementId: 'e2' })
  assert.equal(action.dispatched, true)
  assert.deepEqual(Object.keys(action), ['dispatched'])

  assert.deepEqual(await call('setInteraction', { appHandle, interaction: 'visual' }), {
    interaction: 'visual', changed: true,
  })
  assert.deepEqual(await call('setInteraction', { appHandle, interaction: 'visual' }), {
    interaction: 'visual', changed: false,
  })
  assert.deepEqual(await call('setInteraction', { appHandle, interaction: 'at-spi' }), {
    interaction: 'at-spi', changed: true,
  })
  await call('setInteraction', { appHandle, interaction: 'image-recognition' }, /interaction must be at-spi or visual/)
  await call('launchApp', { appHandle, mode: 'virtual', interaction: 'visual' }, /Application already running/)

  const shot = await call('screenshot', { appHandle, windowId: 'win-1' })
  assert.equal(shot.windowId, 'win-1')
  assert.equal(shot.coordinateSpace, 'screenshot-pixels')
  assert.equal(shot.pixelWidth, 1)
  assert.equal(shot.pixelHeight, 1)
  assert.ok(shot.attachment?.attachmentId, 'Screenshot was not admitted to the attachment store')
  const content = (await ctx.tools.execute({ agent: agent.agent, signal: AbortSignal.timeout(5000), calls: [{ type: 'tool-call', id: 'host-rc3-image', name: 'cua', arguments: JSON.stringify({ method: 'screenshot', params: { appHandle, windowId: 'win-1' } }) }] })).results[0].result.content
  assert(content.some(block => block.type === 'image'), 'Model result is missing the stored image block')
  assert(content.some(block => block.type === 'text' && !block.text.includes('iVBOR')), 'Metadata leaked native base64')

  const moved = await call('mouseMove', { appHandle, windowId: 'win-1', x: 0, y: 0, useSystemInput: true, relative: false })
  assert.equal(moved.hoverRoute, 'system-pointer')
  await call('typeText', { appHandle, windowId: 'win-1', text: 'typed' })
  await call('pressKey', { appHandle, windowId: 'win-1', key: 'a', useSystemInput: true })
  await call('sendKeyEvent', { appHandle, windowId: 'win-1', key: 'a', direction: 'down', useSystemInput: true })
  await call('sendKeyEvent', { appHandle, windowId: 'win-1', key: 'a', direction: 'up', useSystemInput: true })
  await call('click', { appHandle, windowId: 'win-1', x: 0, y: 0, useSystemInput: true, relative: false })

  const logRows = readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line))
  assert.equal(logRows.filter(row => row.hello).length, 1, 'The agent should own one private native connection')
  const launches = logRows.filter(row => row.method === 'launchApp')
  assert.deepEqual(launches.map(row => row.params), [{ appHandle: 'linux:pending-1' }, { appHandle: 'linux:current-pending-at-spi' }])
  assert.equal(launches.some(row => row.params.appHandle === 'linux:denied-1'), false, 'Refused selection launched a process')
  const last = method => logRows.filter(row => row.method === method).at(-1).params
  assert.equal(last('mouseMove').useSystemInput, true)
  assert.equal(last('pressKey').useSystemInput, true)
  assert.equal(last('sendKeyEvent').useSystemInput, true)
  assert.equal(last('click').useSystemInput, true)
  assert.equal(last('typeText').useSystemInput, undefined, 'shared typeText does not forward useSystemInput')
  assert.equal(last('setValue').value, 'after')
  assert.equal(last('getState').maxElements, 2000, 'Host supplies configured traversal limits when the caller omits them')
  assert.equal(last('getState').maxDepth, 25)
  await agent.dispose()
  await provider.dispose()
  provider = undefined
  assert.equal(ctx.computerUse.providerName, undefined)
  console.log('Host: capabilities, consent, discovery, tools, screenshot admission, system-input flags and teardown passed')

  // Default program mode: the private cua binding and cua_run_code are both
  // provided by the shared package; Linux wraps them without replacing identity.
  provider = await ctx.plugin(plugin, {
    helperPath: helper,
    offerSkill: false,
    blockSystemInput: false,
    requireSystemInputApproval: false,
    indicator: false,
    preview: false,
    screenshotTimeoutMs: 5000,
    screenshotTarget: { longEdge: 64, maxBytes: 65536 },
  })
  const programmed = await ctx.agents.create({ sessionId: 'cua-linux-program-rc3' })
  const programEntry = ctx.tools.get('cua_run_code', programmed.agent)
  assert(programEntry, 'Default preset must expose cua_run_code')
  const code = [
    "const fail = message => { throw new Error(message) }",
    "if (typeof cua.getApp !== 'function') fail('cua global is not the official object')",
    "let rejected = ''",
    "try { await cua.getApp('app-run') } catch (error) { rejected = String(error) }",
    "if (!rejected.includes('requires options with explicit mode and interaction')) fail('missing program options were not rejected: ' + rejected)",
    "let launchRejected = ''",
    "try { await (await cua.getApp('app-run', { mode: 'virtual', interaction: 'at-spi' })).launch({ mode: 'virtual', interaction: 'visual' }) } catch (error) { launchRejected = String(error) }",
    "if (!launchRejected.includes('Application already running')) fail('running launch options were not rejected by the explicit target contract: ' + launchRejected)",
    "const app = await cua.getApp('app-run', { mode: 'virtual', interaction: 'at-spi' })",
    "if (typeof app.setInteraction !== 'function') fail('missing in-place interaction method')",
    "const first = await app.setInteraction('visual')",
    "if (!first.changed || first.interaction !== 'visual') fail('first interaction change failed')",
    "const again = await app.setInteraction('visual')",
    "if (again.changed || again.interaction !== 'visual') fail('idempotent interaction result is wrong')",
    "const back = await app.setInteraction('at-spi')",
    "if (!back.changed || back.interaction !== 'at-spi') fail('reverse interaction change failed')",
    "const windows = await app.getWindows()",
    "if (!Array.isArray(windows) || windows[0]?.windowId !== 'win-1') fail('original app methods did not survive wrapping')",
    "let launchTarget = await cua.getApp('app-current-pending', { mode: 'current', interaction: 'visual' })",
    "if (launchTarget.appHandle !== 'linux:current-pending-visual') fail('current visual program launch did not keep its approved handle')",
    "let switchError = ''",
    "try { await launchTarget.setInteraction('at-spi') } catch (error) { switchError = String(error) }",
    "if (!switchError.includes('INTERACTION_UNAVAILABLE')) fail('current locator unexpectedly switched: ' + switchError)",
    "if ((await launchTarget.setInteraction('visual')).changed) fail('failed switch changed the current locator')",
    "const launchWindows = await launchTarget.getWindows()",
    "if (!Array.isArray(launchWindows) || launchWindows.length === 0) fail('current program launch returned no operable handle')",
    "let invalid = ''",
    "try { await app.setInteraction('guess') } catch (error) { invalid = String(error) }",
    "if (!invalid.includes('interaction must be at-spi or visual')) fail('invalid interaction was not rejected')",
    "inspect({ program: 'linux-cua', interaction: back.interaction, windows: windows.length })",
  ].join('\n')
  const programRun = await ctx.tools.execute({
    agent: programmed.agent,
    signal: AbortSignal.timeout(20000),
    calls: [{
      type: 'tool-call', id: 'host-rc3-program', name: 'cua_run_code',
      arguments: JSON.stringify({ code, description: 'Verify Linux program facade and in-place interaction' }),
    }],
  })
  assert.equal(programRun.results[0].result.isError, false, JSON.stringify(programRun.results[0].result.content).slice(0, 1600))
  const allRows = readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line))
  const programLog = allRows.slice(allRows.findLastIndex(row => row.hello) + 1)
  const controls = programLog.filter(row => row.method === 'listActions' && row.params.snapshotId === 'linux-cua-control')
  assert.deepEqual(controls.map(row => row.params.appHandle), [
    ...Array(4).fill('linux:run-1'), 'linux:current-pending-visual', 'linux:current-pending-visual',
  ], 'program changes must keep the authorized handle')
  const programGet = programLog.find(row => row.method === 'getApp')
  assert(programGet.params.selector.startsWith('@linux-cua:getApp:1:'), 'program getApp must carry the explicit-options envelope')
  console.log('Program mode: private binding wrapping, object API, in-place switching and rejection passed')
} finally {
  if (provider) await provider.dispose().catch(() => {})
  if (ctx) await ctx.fiber.dispose().catch(() => {})
  rmSync(home, { recursive: true, force: true })
}
