// Exercise the packaged bridge and Host with an in-memory native channel, and
// check the generated Client bundle for the Linux permission UI. No desktop,
// real permission store, helper process or input device is used.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { PassThrough } from 'node:stream'

const local = createRequire(resolve(process.argv[2], 'package.json'))
const load = name => import(local.resolve(`@deepseek-ai/${name}`))

// The generated Client bundle is minified. Keep a lightweight guard that the
// rc.2 settings page received the Linux status, retry and translation patch.
const client = readFileSync(resolve(process.argv[2], 'lib/client.js'), 'utf8')
assert.match(client, /function LinuxStatus\(/)
for (const lang of ['en', 'zh', 'ja', 'es', 'fr', 'de', 'ru', 'pt']) {
  assert.ok(client.includes(`const ${lang}={"linuxReady":`), `missing Linux labels for ${lang}`)
}
assert.match(client, /switch\(system\.platform\)\{case "linux":return system\.accessibility;/)
assert.match(client, /observed\?\.platform==="linux"\?/)

const home = await mkdtemp(join(tmpdir(), 'type-text-'))
process.env.DSH_HOME = home
delete process.env.DSH_PROFILE
delete process.env.DSH_PROFILE_DIR

const sent = []
const status = { platform: 'linux', accessibility: true, screenRecording: false, helper: { name: 'AT-SPI' } }
function createChannel() {
  const stdin = new PassThrough()
  const stdout = new PassThrough()
  const { promise: done, resolve: close } = Promise.withResolvers()
  stdin.on('data', chunk => {
    const { id, method, params } = JSON.parse(chunk)
    let result
    if (method === 'permissionStatus') {
      result = status
    } else if (method === 'getCapabilities') {
      result = { permissions: { accessibility: false, screenRecording: false }, sessionLocked: false }
    } else if (method === 'getApp') {
      result = { appHandle: 'fixture', running: true, name: 'Mock',
        authorization: { id: 'a'.repeat(64), name: 'Mock', persistable: false } }
    } else {
      assert.equal(method, 'typeText')
      sent.push(params)
      result = { dispatched: true }
    }
    stdout.write(JSON.stringify({ id, result }) + '\n')
  })
  return { stdin, stdout, done, close, waitForClose: () => done }
}

async function exercise(ctx) {
  const kit = await load('dsh-agent-loop-testkit')
  const { installCua, CuaConfig } = await load('dsh-cua')
  const { connectCua } = await load('dsh-cua/bridge')
  const { createCuaApi } = await load('dsh-cua/api')
  const { COMMON_GUIDANCE, withSystemInputGuidance } = await load('dsh-cua/guidance')
  const { Request, SystemInputRequest } = await load('dsh-cua/protocol')
  const params = { appHandle: 'fixture', text: 'abc', useSystemInput: true }
  const request = { method: 'typeText', params }
  assert(!Request.safeParse(request).success)
  assert(SystemInputRequest.safeParse(request).success)
  assert(!SystemInputRequest.safeParse({ ...request, params: { ...params, useSystemInput: 'true' } }).success)
  assert.match(withSystemInputGuidance(COMMON_GUIDANCE), /typeText\(text: string, options\?: \{ useSystemInput\?: boolean \}\)/)

  await kit.mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await kit.mountAgentLoopTestHarness(ctx)
  for (const name of ['dsh-computer-use', 'dsh-subprocess-local', 'dsh-user-questions']) {
    await ctx.plugin((await load(name)).default)
  }
  const prompts = []
  ctx.on('user-questions/request', async ({ questions: [q] }) => {
    prompts.push(q.id)
    const deny = q.id === 'cua-system-input' && prompts.length === 2
    return { answers: [{ id: q.id, selected: [deny ? 'Deny' : 'Allow for this session'] }] }
  })
  const capabilities = { platform: 'linux', systemInput: true, appLevelAccessibility: true,
    methods: ['getApp', 'getCapabilities', 'typeText'], keyboard: ['app', 'window'],
    browser: false, coordinateSpace: 'screenshot-pixels' }
  let sequence = 0
  for (const mode of ['denied', 'approved', 'blocked']) {
    const plugin = await ctx.plugin({
      inject: ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'],
      apply(context) {
        const config = CuaConfig({ agentPreset: false, blockSystemInput: mode === 'blocked', requireSystemInputApproval: true })
        installCua(context, config, { helperPath: '/mock', createChannel, capabilities,
          getGuidance: () => COMMON_GUIDANCE, permissionParameters: () => ({}) })
      },
    })
    const session = await ctx.agents.create({ sessionId: `typing-${mode}` })
    const dispatch = async operation => {
      const batch = await ctx.tools.execute({ agent: session.agent, signal: AbortSignal.timeout(5000),
        calls: [{ type: 'tool-call', id: `call-${++sequence}`, name: 'cua', arguments: JSON.stringify(operation) }] })
      const { result } = batch.results[0]
      if (result.isError) throw new Error(JSON.stringify(result.content))
      return result.value
    }
    try {
      assert.deepEqual(await ctx.cuaAccess.systemStatus(), status)
      const app = await connectCua(() => dispatch).getApp('fixture')
      const window = await app.getWindow('1')
      const type = () => window.typeText('abc', { useSystemInput: true })
      if (mode === 'denied') {
        await assert.rejects(type, /SYSTEM_INPUT_DENIED/)
      } else if (mode === 'approved') {
        await type()
        assert.deepEqual(sent.shift(), { ...params, windowId: '1' })
        const direct = await createCuaApi(dispatch).getApp('fixture')
        await direct.typeText('abc', { useSystemInput: true })
        assert.deepEqual(sent.shift(), params)
        await app.typeText('abc', { useSystemInput: false })
        assert.deepEqual(sent.shift(), { appHandle: 'fixture', text: 'abc' })
      } else {
        await assert.rejects(type, /useSystemInput/)
      }
      assert.deepEqual(sent, [])
      await app.typeText('虚拟屏')
      assert.deepEqual(sent.splice(0), [{ appHandle: 'fixture', text: '虚拟屏' }])
    } finally {
      await session.dispose()
      await plugin.dispose()
    }
  }
  assert.deepEqual(prompts, ['cua-app-access', 'cua-system-input', 'cua-app-access', 'cua-system-input', 'cua-app-access'])
}

try {
  const { Context } = await load('cordis')
  const ctx = new Context()
  try { await exercise(ctx) } finally { await ctx.fiber.dispose() }
  console.log('Linux permission status and typeText: denied, approved, blocked and default input routes passed')
} finally {
  await rm(home, { recursive: true, force: true })
}
