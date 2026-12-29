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
assert(process.argv[2], 'Usage: node tests/host.mjs /absolute/plugin/directory')
const installed = createRequire(join(directory, 'package.json'))
assert.equal(installed('@deepseek-ai/dsh-cua/package.json').version, installed('./package.json').dependencies['@deepseek-ai/dsh-cua'])
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const plugin = await import(pathToFileURL(installed.resolve(installed('./package.json').name)))

const icon = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
const home = mkdtempSync(join(tmpdir(), 'cua-linux-host-'))
const log = join(home, 'native.jsonl')
const helper = join(home, 'controlled-helper.mjs')
writeFileSync(helper, `#!${process.execPath}
import { appendFileSync } from 'node:fs'
import { createInterface } from 'node:readline'
const log = ${JSON.stringify(log)}
const icon = ${JSON.stringify(icon)}
const image = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
let value = 'before'
let pendingOptions = null
const runningHandles = new Set(['linux:run-1', 'linux:visual-1'])
const identity = name => ({ id: 'a'.repeat(63) + ({ 'Fixture Editor': 'a', 'Stopped Editor': 'b', 'Denied Editor': 'c', 'Current Launcher': 'd' })[name], name, executablePath: '/usr/bin/fixture-editor' })
const selectorRows = () => [
  { id: 'at-spi:app-run', identity: 'at-spi:app-run', name: 'Fixture Editor', displayName: 'Fixture Editor', pid: 4242, isRunning: true },
]
const currentVisualRow = { id: 'visual:app-current-visual', identity: 'visual:app-current-visual', name: 'Clash Verge', displayName: 'Clash Verge', isRunning: true }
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
      return send(id, [...selectorRows(), currentVisualRow,
        { id: 'at-spi:app-pending', identity: null, displayName: 'Stopped Editor', isRunning: false },
        { id: 'visual:app-pending', identity: null, displayName: 'Stopped Editor', isRunning: false },
        { id: 'at-spi:app-denied', identity: null, displayName: 'Denied Editor', isRunning: false },
        { id: 'visual:app-denied', identity: null, displayName: 'Denied Editor', isRunning: false },
        { id: 'at-spi:app-current-pending', identity: null, displayName: 'Current Launcher', isRunning: false },
        { id: 'visual:app-current-pending', identity: null, displayName: 'Current Launcher', isRunning: false },
      ])
    }
    case 'getApp': {
      if (typeof params.selector !== 'string' || !params.selector.includes(':')) {
        return process.stdout.write(JSON.stringify({ id, error: { code: 'INVALID_ARGUMENT', message: 'getApp requires a route-qualified id from listApps or findApps (at-spi: or visual:)' } }) + '\\n')
      }
      const [route, subject] = params.selector.split(/:(.*)/s)
      if (!['at-spi', 'visual'].includes(route) || !subject) {
        return process.stdout.write(JSON.stringify({ id, error: { code: 'INVALID_ARGUMENT', message: 'getApp requires a route-qualified id from listApps or findApps (at-spi: or visual:)' } }) + '\\n')
      }
      if (route === 'visual' && subject === 'app-current-visual') {
        return send(id, { appHandle: 'linux:visual-1', name: 'Clash Verge', running: true, authorization: { id: 'b'.repeat(64), name: 'Clash Verge', persistable: false }, applicationIcon: icon })
      }
      if (subject === 'app-current-pending') {
        const handle = 'linux:current-pending-' + route
        pendingOptions = { ...params, route, subject, handle, name: 'Current Launcher' }
        return send(id, { appHandle: handle, name: 'Current Launcher', running: false, authorization: { ...identity('Current Launcher'), persistable: false }, applicationIcon: icon })
      }
      if (route !== 'at-spi') return process.stdout.write(JSON.stringify({ id, error: { code: 'INTERACTION_UNAVAILABLE', message: 'Select an id reported by discovery' } }) + '\\n')
      if (subject === 'app-pending') {
        pendingOptions = { ...params, route, subject, handle: 'linux:pending-at-spi', name: 'Stopped Editor' }
        return send(id, { appHandle: 'linux:pending-at-spi', name: 'Stopped Editor', running: false, authorization: { ...identity('Stopped Editor'), persistable: false }, applicationIcon: icon })
      }
      if (subject === 'app-denied') return send(id, { appHandle: 'linux:denied-1', name: 'Denied Editor', running: false, authorization: { ...identity('Denied Editor'), persistable: false } })
      if (subject === 'app-run') return send(id, { appHandle: 'linux:run-1', name: 'Fixture Editor', running: true, authorization: { ...identity('Fixture Editor'), persistable: false }, applicationIcon: icon })
      return process.stdout.write(JSON.stringify({ id, error: { code: 'APP_NOT_FOUND', message: 'Select an application id from discovery' } }) + '\\n')
    }
    case 'launchApp': {
      if (pendingOptions && params.appHandle === pendingOptions.handle) {
        if (pendingOptions.subject === 'app-denied') return process.stdout.write(JSON.stringify({ id, error: { code: 'APP_ACCESS_DENIED', message: 'Refused selection must not launch' } }) + '\\n')
        const launched = { handle: pendingOptions.handle, name: pendingOptions.name }
        runningHandles.add(launched.handle)
        pendingOptions = null
        return send(id, { appHandle: launched.handle, name: launched.name, running: true })
      }
      if (runningHandles.has(params.appHandle)) return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'Application already running' } }) + '\\n')
      return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'launch requires a selected pending application' } }) + '\\n')
    }
    case 'listWindows': return send(id, windows)
    case 'getState': {
      if (params.windowId !== undefined && params.windowId !== null && params.windowId !== 'win-1') return process.stdout.write(JSON.stringify({ id, error: { code: 'WINDOW_NOT_FOUND', message: 'Refresh the window list' } }) + '\\n')
      return send(id, { appHandle: params.appHandle, windowId: params.windowId ?? null, snapshotId: 'snapshot-' + (value === 'before' ? '1' : '2'), tree: tree(), windows, truncated: false, hasUnreadableElements: false })
    }
    case 'listActions': return send(id, ['click'])
    case 'getActionSchema': return send(id, { type: 'object', properties: { argument: {} }, required: [], additionalProperties: false })
    case 'activate': return send(id, { dispatched: true, foregroundChanged: true, windowId: params.windowId ?? 'win-1' })
    case 'performAction': case 'setValue': case 'invoke': case 'click': case 'toggleMouse': case 'pressKey': case 'sendKeyEvent': {
      if (method === 'setValue') value = params.value
      return send(id, { dispatched: true })
    }
    case 'mouseMove': return send(id, { dispatched: true, hoverRoute: 'system-pointer', systemPointerMoved: true })
    case 'screenshot': return send(id, { mimeType: 'image/png', data: image, pixelWidth: 1, pixelHeight: 1, bounds: windows[0].bounds, windowId: params.windowId, coordinateSpace: 'window-points' })
    case 'typeText': return process.stdout.write(JSON.stringify({ id, error: { code: 'UNSUPPORTED_OPERATION', message: 'System input is not enabled for this session' } }) + '\\n')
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
  ctx.baseUrl = import.meta.url
  await ctx.use((await load('cordis-plugin-loader')).default)
  ctx.loader.builtins['tool-cua'] = await load('dsh-tool-cua')
  const testkit = await load('dsh-agent-loop-testkit')
  await testkit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await testkit.mountAgentLoopTestHarness(ctx)
  await ctx.plugin((await load('dsh-attachment-local')).default, { dshHome: join(home, 'attachments') })
  for (const name of ['dsh-computer-use', 'dsh-subprocess-local', 'dsh-user-questions']) {
    await ctx.plugin((await load(name)).default)
  }
  await ctx.plugin((await load('dsh-sandbox-local')).default)
  await ctx.plugin((await load('dsh-sandbox-policy')).default, { workspaceRoot: home, mode: 'danger-full-access' })
  await ctx.plugin((await load('dsh-skill')).default)
  await ctx.plugin(await load('dsh-tool-skill'))
  provider = await ctx.plugin(plugin, {
    helperPath: helper,
    agentPreset: false,
    offerSkill: false,
    requireSystemInputApproval: false,
    indicator: false,
    screenshotTimeoutMs: 5000,
    screenshotTarget: { longEdge: 64, maxBytes: 65536 },
  })
  assert.equal(ctx.computerUse.providerName, 'dsh-cua')
  const agent = await ctx.agents.create({ sessionId: 'cua-linux-host' })
  const rawTool = ctx.tools.get('cua', agent.agent)
  assert(rawTool, 'Missing raw cua tool')
  const schema = rawTool.parameters
  for (const method of ['getApp', 'launchApp']) {
    const branch = schema.oneOf.find(item => item.properties?.method?.const === method)
    assert.deepEqual([...branch.properties.params.required].sort(), method === 'getApp' ? ['selector'] : ['appHandle'])
  }
  assert.equal(schema.oneOf.some(item => item.properties?.method?.const === 'setInteraction'), false)
  const getAppBranch = schema.oneOf.find(item => item.properties?.method?.const === 'getApp')
  assert(!Object.hasOwn(getAppBranch.properties.params.properties, 'interaction'))
  assert(!rawTool.description.includes('setInteraction'))

  const choices = ['Allow for this session', 'Allow for this session', 'Deny', 'Allow for this session', 'Allow for this session']
  let prompts = 0
  let systemPrompts = 0
  ctx.on('user-questions/request', async ({ questions }) => {
    assert.equal(questions.length, 1)
    const [{ id, options, intent }] = questions
    if (id === 'cua-system-input') {
      systemPrompts++
      const allow = options.find(option => option.label === 'Allow for this session')
      assert(allow, 'Missing shared system-input approval option')
      return { answers: [{ id, selected: [allow.label] }] }
    }
    assert.equal(id, 'cua-app-access')
    const choice = choices[prompts++] ?? 'Allow for this session'
    assert(options.some(option => option.label === choice), 'Unexpected approval option')
    if (choice === 'Allow for this session') assert.equal(intent.subject.icon, icon)
    return { answers: [{ id, selected: [choice] }] }
  })

  let sequence = 0
  const call = async (method, params = {}, expected) => {
    const batch = await ctx.tools.execute({
      agent: agent.agent, signal: AbortSignal.timeout(15000), calls: [{
        type: 'tool-call', id: `host-${++sequence}`, name: 'cua', arguments: JSON.stringify({ method, params }),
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
  assert.equal(caps.methods.includes('launchApp'), true)
  assert.equal(caps.methods.includes('setInteraction'), false)
  assert.equal(caps.methods.includes('typeText'), false)
  const applications = await call('listApps')
  assert.equal(applications.length, 2)
  const listedAccessible = applications.find(row => row.id === 'at-spi:app-run')
  assert.equal(listedAccessible.isRunning, true)
  assert.equal(listedAccessible.identity, 'at-spi:app-run')
  const listedVisual = applications.find(row => row.id === 'visual:app-current-visual')
  assert.equal(listedVisual.isRunning, true)
  assert.equal(listedVisual.identity, 'visual:app-current-visual')
  await call('findApps', { query: 'Editor' }).then(rows => {
    assert.equal(rows.length, 8)
    assert.equal(rows.find(row => row.id === 'at-spi:app-current-pending').isRunning, false)
    assert.equal(rows.find(row => row.id === 'visual:app-current-pending').isRunning, false)
  })
  await call('findApps', { query: '   ' }, /INVALID_QUERY/)

  await call('getApp', { selector: 'app-run' }, /route-qualified id/)
  await call('getApp', { selector: 'at-spi:app-run', interaction: 'at-spi' }, /interaction/)
  await call('getApp', { selector: 'at-spi:app-run', mode: 'current' }, /mode/)
  await call('getApp', { selector: 'at-spi:app-run', extra: true }, /extra/)
  await call('launchApp', { appHandle: 'linux:pending-1', mode: 'current' }, /mode/)
  await call('launchApp', { appHandle: 'linux:pending-1', interaction: 'visual' }, /interaction/)
  await call('setInteraction', { appHandle: 'linux:run-1', interaction: 'visual' }, /setInteraction|invalid|matches/i)

  const selected = await call('getApp', { selector: 'at-spi:app-run' })
  assert.equal(prompts, 1)
  assert.deepEqual(Object.keys(selected).sort(), ['appHandle', 'name', 'running'])
  assert.equal(selected.running, true)
  const appHandle = selected.appHandle
  const stopped = await call('getApp', { selector: 'at-spi:app-pending' })
  assert.equal(prompts, 2)
  assert.equal(stopped.running, true)
  assert.equal(stopped.appHandle, 'linux:pending-at-spi')
  await call('getApp', { selector: 'at-spi:app-denied' }, /APP_ACCESS_DENIED/)
  const currentVisual = await call('getApp', { selector: 'visual:app-current-visual' })
  assert.equal(prompts, 4)
  assert.deepEqual(Object.keys(currentVisual).sort(), ['appHandle', 'name', 'running'])
  assert.equal(currentVisual.appHandle, 'linux:visual-1')
  assert.equal(currentVisual.running, true)
  const currentLaunched = await call('getApp', { selector: 'at-spi:app-current-pending' })
  assert.equal(prompts, 5)
  assert.equal(currentLaunched.running, true)
  assert.equal(currentLaunched.appHandle, 'linux:current-pending-at-spi')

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
  await call('launchApp', { appHandle }, /Application already running/)

  // Relative motion needs no prior screenshot. The Host forwards moveBy and
  // signed 32-bit displacements directly to the native protocol.
  const relative = await call('mouseMove', { appHandle, windowId: 'win-1', x: -12, y: 7, moveBy: true, useSystemInput: true })
  assert.equal(relative.dispatched, true)
  assert.equal(relative.hoverRoute, 'system-pointer')
  assert.equal(relative.systemPointerMoved, true)

  const shot = await call('screenshot', { appHandle, windowId: 'win-1' })
  assert.equal(shot.windowId, 'win-1')
  assert.equal(shot.coordinateSpace, 'screenshot-pixels')
  assert.equal(shot.pixelWidth, 1)
  assert.equal(shot.pixelHeight, 1)
  assert.ok(shot.attachment?.attachmentId, 'Screenshot was not admitted to the attachment store')
  const content = (await ctx.tools.execute({ agent: agent.agent, signal: AbortSignal.timeout(5000), calls: [{ type: 'tool-call', id: 'host-image', name: 'cua', arguments: JSON.stringify({ method: 'screenshot', params: { appHandle, windowId: 'win-1' } }) }] })).results[0].result.content
  assert(content.some(block => block.type === 'image'), 'Model result is missing the stored image block')
  assert(content.some(block => block.type === 'text' && !block.text.includes('iVBOR')), 'Metadata leaked native base64')

  const moved = await call('mouseMove', { appHandle, windowId: 'win-1', x: 500, y: 750, normalized: true, useSystemInput: true })
  assert.equal(moved.hoverRoute, 'system-pointer')
  await call('typeText', { appHandle, windowId: 'win-1', text: 'typed' }, /System input is not enabled|UNSUPPORTED_OPERATION/)
  await call('pressKey', { appHandle, windowId: 'win-1', key: 'a', useSystemInput: true })
  await call('sendKeyEvent', { appHandle, windowId: 'win-1', key: 'a', direction: 'down', useSystemInput: true })
  await call('sendKeyEvent', { appHandle, windowId: 'win-1', key: 'a', direction: 'up', useSystemInput: true })
  await call('click', { appHandle, windowId: 'win-1', x: 500, y: 750, normalized: true, useSystemInput: true })

  const logRows = readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line))
  assert.equal(logRows.filter(row => row.hello).length, 1, 'The agent should own one private native connection')
  const launches = logRows.filter(row => row.method === 'launchApp')
  assert.deepEqual(launches.map(row => row.params), [
    { appHandle: 'linux:pending-at-spi' },
    { appHandle: 'linux:current-pending-at-spi' },
    { appHandle: 'linux:run-1' },
  ])
  assert.equal(launches.some(row => row.params.appHandle === 'linux:denied-1'), false, 'Refused selection launched a process')
  const last = method => logRows.filter(row => row.method === method).at(-1).params
  assert.equal(last('mouseMove').useSystemInput, true)
  const relativeLog = logRows.filter(row => row.method === 'mouseMove' && row.params.moveBy === true)
  assert.equal(relativeLog.length, 1)
  assert.deepEqual(relativeLog[0].params, {
    appHandle, windowId: 'win-1', x: -12, y: 7, moveBy: true, useSystemInput: true,
  })
  const absoluteMotion = logRows.filter(row => row.method === 'mouseMove' && row.params.moveBy === undefined).at(-1).params
  assert.equal(absoluteMotion.x, 160, 'Shared Host maps normalized coordinates into window points before native dispatch')
  assert.equal(absoluteMotion.y, 180)
  assert.equal('normalized' in absoluteMotion, false)
  assert.equal('relative' in absoluteMotion, false)
  assert.equal(last('click').x, 160)
  assert.equal(last('click').y, 180)
  assert.equal('normalized' in last('click'), false)
  assert.equal('relative' in last('click'), false)
  assert.equal(last('pressKey').useSystemInput, true)
  assert.equal(last('sendKeyEvent').useSystemInput, true)
  assert.equal(last('click').useSystemInput, true)
  assert.equal(last('typeText').useSystemInput, undefined, 'shared typeText does not forward useSystemInput')
  assert.equal(last('setValue').value, 'after')
  assert.equal(last('getState').maxElements, 2000, 'Host supplies configured traversal limits when the caller omits them')
  assert.equal(last('getState').maxDepth, 25)
  assert.equal(logRows.some(row => row.params?.elementId?.startsWith?.('@linux-cua:control:1:')), false)
  assert.equal(logRows.some(row => row.params?.selector?.startsWith?.('@linux-cua:')), false)
  await agent.dispose()
  await provider.dispose()
  provider = undefined
  assert.equal(ctx.computerUse.providerName, undefined)
  console.log('Host: capabilities, consent, discovery, tools, screenshot admission, system-input flags and teardown passed')

  // Default approval policy: system input is requestable without an explicit
  // blockSystemInput: false, and successful approval reactivates the selected
  // moveBy window through the 0.4 implicit activate contract.
  provider = await ctx.plugin(plugin, {
    helperPath: helper,
    agentPreset: false,
    offerSkill: false,
    requireSystemInputApproval: true,
    indicator: false,
    screenshotTimeoutMs: 5000,
  })
  const approvalAgent = await ctx.agents.create({ sessionId: 'cua-linux-host-approval' })
  const approvalCall = async (id, method, params) => {
    const batch = await ctx.tools.execute({
      agent: approvalAgent.agent, signal: AbortSignal.timeout(15000), calls: [{
        type: 'tool-call', id, name: 'cua', arguments: JSON.stringify({ method, params }),
      }],
    })
    assert.equal(batch.results.length, 1)
    const { result } = batch.results[0]
    assert.equal(result.isError, false, `${method}: ${JSON.stringify(result.content).slice(0, 1200)}`)
    return result.value
  }
  const approvedApp = await approvalCall('approval-selection', 'getApp', { selector: 'at-spi:app-run' })
  assert.equal(approvedApp.appHandle, 'linux:run-1')
  assert.equal(systemPrompts, 0)
  const approvedMotion = await approvalCall('approval-motion', 'mouseMove', {
    appHandle: approvedApp.appHandle, windowId: 'win-1', x: 3, y: -4, moveBy: true, useSystemInput: true,
  })
  assert.equal(approvedMotion.dispatched, true)
  assert.equal(approvedMotion.hoverRoute, 'system-pointer')
  assert.equal(approvedMotion.systemPointerMoved, true)
  assert.equal(systemPrompts, 1, 'Default policy must request system-input approval once')
  const approvalRows = readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line))
  const approvalLog = approvalRows.slice(approvalRows.findLastIndex(row => row.hello) + 1)
  const activations = approvalLog.filter(row => row.method === 'activate')
  assert.deepEqual(activations.map(row => row.params), [{ appHandle: 'linux:run-1', windowId: 'win-1' }])
  assert.equal(approvalLog.filter(row => row.method === 'mouseMove').length, 1)
  assert.ok(approvalLog.findIndex(row => row.method === 'activate')
    < approvalLog.findIndex(row => row.method === 'mouseMove'), 'Activation must precede approved motion')
  await approvalAgent.dispose()
  await provider.dispose()
  provider = undefined
  console.log('Host approval: default policy, implicit window activation and moveBy dispatch passed')

  // Without a preset, shared CUA defaults to cua_run_code and the cua object.
  provider = await ctx.plugin(plugin, {
    helperPath: helper,
    offerSkill: true,
    requireSystemInputApproval: false,
    indicator: false,
    screenshotTimeoutMs: 5000,
    screenshotTarget: { longEdge: 64, maxBytes: 65536 },
  })
  const programmed = await ctx.agents.create({ sessionId: 'cua-linux-program' })
  const programEntry = ctx.tools.get('cua_run_code', programmed.agent)
  assert(programEntry, 'An agent without a preset must receive cua_run_code by default')
  const code = [
    "const fail = message => { throw new Error(message) }",
    "if (typeof cua.getApp !== 'function') fail('cua global is not the official object')",
    "let rejected = ''",
    "try { await cua.getApp('app-run') } catch (error) { rejected = String(error) }",
    "if (!rejected.includes('route-qualified id')) fail('unqualified selector was not rejected: ' + rejected)",
    "const app = await cua.getApp('at-spi:app-run')",
    "if (app.appHandle !== 'linux:run-1') fail('official object did not keep the selected handle')",
    "if (typeof app.setInteraction !== 'undefined') fail('unexpected custom setInteraction method')",
    "const windows = await app.getWindows()",
    "if (!Array.isArray(windows) || windows[0]?.windowId !== 'win-1') fail('official app methods did not survive')",
    "const fixtureWindow = await app.getWindow(windows[0].windowId)",
    "const moved = await fixtureWindow.mouseMove([-7, 12], { moveBy: true, useSystemInput: true })",
    "if (!moved.dispatched || moved.hoverRoute !== 'system-pointer' || !moved.systemPointerMoved) fail('official relative mouseMove did not forward through the shared object API')",
    "const launchTarget = await cua.getApp('visual:app-current-pending')",
    "if (launchTarget.appHandle !== 'linux:current-pending-visual') fail('program launch did not keep its approved handle')",
    "const launchWindows = await launchTarget.getWindows()",
    "if (!Array.isArray(launchWindows) || launchWindows.length === 0) fail('program launch returned no operable handle')",
    "inspect({ program: 'linux-cua', windows: windows.length })",
  ].join('\n')
  const programRun = await ctx.tools.execute({
    agent: programmed.agent,
    signal: AbortSignal.timeout(20000),
    calls: [{
      type: 'tool-call', id: 'host-program', name: 'cua_run_code',
      arguments: JSON.stringify({ code, description: 'Verify official Linux program facade' }),
    }],
  })
  assert.equal(programRun.results[0].result.isError, false, JSON.stringify(programRun.results[0].result.content).slice(0, 1600))
  const allRows = readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line))
  const programLog = allRows.slice(allRows.findLastIndex(row => row.hello) + 1)
  assert.equal(programLog.some(row => row.method === 'setInteraction'), false)
  assert.equal(programLog.some(row => row.params?.snapshotId === 'linux-cua-control'), false)
  const programMotion = programLog.filter(row => row.method === 'mouseMove')
  assert.equal(programMotion.length, 1)
  assert.deepEqual(programMotion[0].params, {
    appHandle: 'linux:run-1', windowId: 'win-1', x: -7, y: 12, moveBy: true, useSystemInput: true,
  })
  const selectors = programLog.filter(row => row.method === 'getApp').map(row => row.params.selector)
  assert.deepEqual(selectors, ['app-run', 'at-spi:app-run', 'visual:app-current-pending'])
  console.log('Program path: official shared binding, object facade and route-qualified selectors passed')

  // Default progressive disclosure: the per-agent prompt only directs the model to
  // the shared runtime skill, whose content combines shared API guidance, the
  // Linux platform guidance and the packaged behavioral rules.
  const disclosureAgent = await ctx.agents.create({ sessionId: 'cua-linux-host-disclosure' })
  try {
    assert.equal(ctx.tools.get('skill', disclosureAgent.agent)?.name, 'skill')
    const assembly = await ctx.systemPrompt.assemble({ scope: disclosureAgent.agent })
    const prompt = assembly.sections.find(section => section.name === 'computer-use:dsh-cua')?.text ?? ''
    assert.match(prompt, /^Use cua_run_code \(with preinstalled global cua\) to observe and operate native applications\./)
    assert.match(prompt, /before calling cua_run_code, you MUST call skill\(\{ name: "computer-use" \}\) to load them\./)
    assert.doesNotMatch(prompt, /Linux: this provider targets only the Current Desktop/)
    assert.doesNotMatch(prompt, /CuaAppInfo =/)
    const skills = await ctx.skills.list({ scope: disclosureAgent.agent })
    assert.equal(skills.length, 1)
    assert.equal(skills[0].name, 'computer-use')
    assert.equal(skills[0].provider, 'dsh-cua')
    assert.deepEqual(skills[0].invocation, { modelInvocable: true, userInvocable: true })
    const skill = await ctx.skills.get('computer-use', { scope: disclosureAgent.agent })
    assert.match(skill.content, /^# CUA API reference and platform rules\n\nLinux: this provider targets only the Current Desktop/)
    assert.match(skill.content, /gdbus call --session --dest org\.a11y\.Bus/)
    assert.match(skill.content, /Part 1 — Minimize disturbance to the user/)
  } finally {
    await disclosureAgent.dispose()
  }
  console.log('Progressive disclosure: per-agent prompt delegation and Linux skill content passed')

  // Presets own the tool, prompt and skill together. A preset without tool-cua
  // must not inherit the default program tool from an uncomposed Agent.
  await ctx.use((await load('dsh-agent-preset-registry')).default, { default: 'program' })
  const row = { name: 'cordis:tool-cua' }
  const presets = [
    ['raw', [{ ...row, config: { exposedTool: 'cua' } }], 'cua'],
    ['program', [row], 'cua_run_code'],
    ['omitted', [], undefined],
    ['disabled', [{ ...row, disabled: true }], undefined],
  ]
  await ctx.use({
    inject: ['agentPresets'],
    async *apply(owner) {
      for (const [id, plugins] of presets) yield await owner.agentPresets.register({ id, plugins })
    },
  })
  for (const [id, , expected] of presets) {
    const handle = await ctx.agents.create({
      sessionId: `linux-preset-${id}`,
      setup: async owner => { await ctx.agentPresets.mount(owner, id) },
    })
    try {
      const scope = handle.agent
      for (const name of ['cua', 'cua_run_code']) {
        assert.equal(ctx.tools.get(name, scope)?.name, name === expected ? name : undefined, `${id}: ${name}`)
      }
      const { sections } = await ctx.systemPrompt.assemble({ scope })
      const prompts = sections.filter(section => section.name === 'computer-use:dsh-cua')
      const skill = await ctx.skills.get('computer-use', { scope })
      if (expected) {
        assert.equal(prompts.length, 1)
        assert.ok(prompts[0].text.startsWith(`Use ${expected} `))
        assert.match(skill.content, /Linux: this provider targets only the Current Desktop/)
        assert.ok(skill.content.includes(`This is the ${expected === 'cua' ? 'raw cua operation' : 'cua_run_code program'} interface`))
      } else {
        assert.deepEqual(prompts, [])
        assert.equal(skill, undefined)
      }
    } finally {
      await handle.dispose()
    }
  }
  console.log('Preset isolation: raw, program, omitted and disabled tool-cua rows passed')
} finally {
  if (provider) await provider.dispose().catch(() => {})
  if (ctx) await ctx.fiber.dispose().catch(() => {})
  rmSync(home, { recursive: true, force: true })
}
