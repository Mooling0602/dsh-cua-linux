import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { resolve } from 'node:path'
import { mkdtempSync, mkdirSync, writeFileSync, existsSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import cases from './fixtures/offline.json' with { type: 'json' }

const driver = resolve(process.argv[2])
const defaults = {
  axTimeoutMs: 500, maxResponseBytes: 65536, screenshotTimeoutMs: 3000,
  indicator: false,
}
const hello = config => JSON.stringify({ type: 'hello', protocol: 1, config }) + '\n'
async function check(options, requests, env = {}) {
  const config = { ...defaults, ...options }
  const child = spawn(driver, [], {
    env: { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null', LANG: 'C.UTF-8', ...env },
    stdio: ['pipe', 'pipe', 'inherit'], timeout: 5000, killSignal: 'SIGKILL',
  })
  const closed = once(child, 'close')
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
  try {
    child.stdin.write(hello(config))
    for (const [index, [method, params, expected]] of requests.entries()) {
      const id = `契约:${index}`
      child.stdin.write(JSON.stringify({ id, method, params }) + '\n')
      const { value, done } = await lines.next()
      assert.equal(done, false, method)
      assert.ok(Buffer.byteLength(value) + 1 <= config.maxResponseBytes, method)
      const reply = JSON.parse(value)
      if (typeof expected === 'function') {
        assert.equal(reply.id, id)
        expected(reply.result)
      } else if (typeof expected === 'string') {
        assert.equal(reply.id, id)
        assert.equal(reply.error?.code, expected, method)
        assert.equal(typeof reply.error.message, 'string')
        assert.ok(!('result' in reply))
      } else assert.deepEqual(reply, { id, result: expected })
    }
    child.stdin.end()
    assert.ok((await lines.next()).done, 'unexpected stdout after EOF')
  } finally {
    child.stdin.end()
    assert.deepEqual(await closed, [0, null])
  }
}

for (const input of ['', '{}\n', hello(defaults).replace('"protocol":1', '"protocol":2'),
  hello({ ...defaults, capture: 'off' }), hello(defaults) + hello(defaults),
  hello(defaults) + '{"type":"capturePolicy","saveScreenCaptureAuthorization":"false"}\n',
  hello(defaults) + '{"type":"capturePolicy","saveScreenCaptureAuthorization":true,"id":"bad"}\n',
  hello({ ...defaults, virtualScreen: { width: 1280, height: 720 } }),
  hello({ ...defaults, preview: true })]) {
  const failed = spawnSync(driver, [], { input, env: {}, timeout: 5000 })
  assert.ifError(failed.error)
  assert.equal(failed.status, 1)
  assert.equal(failed.stdout.length, 0)
}
await check({}, cases)
await check({ indicator: true }, cases)
await check({ maxResponseBytes: 128 }, [['permissionStatus', {}, 'NATIVE_RESPONSE_LIMIT']])
// Application entries are authorized against a live accessibility registry.
if (!process.argv.includes('--pending')) {
  console.log('Offline native contract passed')
  process.exitCode = 0
} else {
  const home = mkdtempSync(resolve(tmpdir(), 'cua-fixture-'))
  try { await pendingContract(home) } finally { rmSync(home, { recursive: true, force: true }) }
}

async function pendingContract(home) {
  const dir = resolve(home, 'applications')
  mkdirSync(dir)
  const marker = resolve(home, 'unexpected-launch')
  writeFileSync(resolve(dir, 'fixture-editor.desktop'), `[Desktop Entry]\nType=Application\nName=Fixture Editor\nExec="${process.execPath}" -e "require('fs').writeFileSync('${marker}', 'ran')" %U\n`)
  let handle
  await check({ axTimeoutMs: 2000 }, [
    ['listApps', {}, rows => assert.deepEqual(rows, [])],
    ['findApps', { query: 'Fixture Editor', maxAppMatches: 2 }, rows => {
      assert.equal(rows.length, 2)
      assert.deepEqual(rows.map(row => row.id).sort(), ['at-spi:fixture-editor', 'visual:fixture-editor'])
      for (const row of rows) {
        assert.equal(row.isRunning, false)
        assert.equal(row.displayName, 'Fixture Editor')
        assert.equal(row.identity, null)
      }
    }],
    ['getApp', { selector: 'at-spi:fixture-editor' }, app => {
      assert.equal(app.running, false)
      assert.match(app.authorization.id, /^[0-9a-f]{64}$/)
      assert.equal(app.authorization.persistable, false)
      assert.equal(app.authorization.attributes, undefined)
      assert.ok(app.appHandle)
      handle = app.appHandle
    }],
    ['getApp', { selector: 'fixture-editor' }, 'INVALID_ARGUMENT'],
    ['getApp', { selector: '' }, 'INVALID_ARGUMENT'],
    ['getApp', { selector: 'at-spi:' }, 'INVALID_ARGUMENT'],
    ['getApp', { selector: 'guessing:fixture-editor' }, 'INVALID_ARGUMENT'],
    ['getApp', { selector: 'at-spi:fixture-editor' }, app => {
      assert.equal(app.running, false)
      assert.ok(app.appHandle)
      assert.notEqual(app.appHandle, handle)
      assert.equal(app.authorization.persistable, false)
      assert.ok(app.applicationIcon?.startsWith('data:image/png;base64,'))
    }],
    ['getApp', { selector: 'visual:fixture-editor' }, app => {
      assert.equal(app.running, false)
      assert.ok(app.appHandle)
      assert.equal(app.authorization.persistable, false)
    }],
  ], { HOME: home, XDG_DATA_HOME: home, XDG_DATA_DIRS: home })
  assert.ok(!existsSync(marker), 'discovery or selection launched an application')
  console.log('Offline native and pending contracts passed')
}
