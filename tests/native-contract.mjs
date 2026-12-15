import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { resolve } from 'node:path'
import { mkdtempSync, mkdirSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import cases from './fixtures/offline.json' with { type: 'json' }

const driver = resolve(process.argv[2])
async function check(args, requests, env = {}) {
  const child = spawn(driver, args, {
    env: { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null', LANG: 'C.UTF-8', ...env },
    stdio: ['pipe', 'pipe', 'inherit'], timeout: 5000, killSignal: 'SIGKILL',
  })
  const closed = once(child, 'close')
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
  try {
    for (const [index, [method, params, expected]] of requests.entries()) {
      const id = `契约:${index}`
      child.stdin.write(JSON.stringify({ id, method, params }) + '\n')
      const { value, done } = await lines.next()
      assert.equal(done, false, method)
      assert.ok(Buffer.byteLength(value) + 1 <= Number(args[1]), method)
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

await check(['500', '65536'], cases)
await check(['500', '65536', '3000'], cases)
await check(['500', '128', '3000'], [['permissionStatus', {}, 'NATIVE_RESPONSE_LIMIT']])
// Application entries are authorized against a live accessibility registry.
if (!process.argv.includes('--pending')) {
  console.log('Offline native contract passed')
  process.exitCode = 0
} else await pendingContract()

async function pendingContract() {
  const home = mkdtempSync(resolve(tmpdir(), 'cua-fixture-'))
  const dir = resolve(home, 'applications')
  mkdirSync(dir)
  const marker = resolve(home, 'unexpected-launch')
  writeFileSync(resolve(dir, 'fixture-editor.desktop'), `[Desktop Entry]\nType=Application\nName=Fixture Editor\nExec="${process.execPath}" -e "require('fs').writeFileSync('${marker}', 'ran')" %U\n`)
  let handle
  await check(['2000', '65536'], [
    ['findApps', { query: 'Fixture Editor', maxAppMatches: 2 }, rows => {
      assert.equal(rows.length, 1)
      assert.equal(rows[0].id, 'fixture-editor')
      assert.equal(rows[0].isRunning, false)
      assert.equal(rows[0].displayName, 'Fixture Editor (Virtual Screen)')
    }],
    ['getApp', { selector: 'fixture-editor' }, app => {
      assert.equal(app.running, false)
      assert.match(app.authorization.id, /^[0-9a-f]{64}$/)
      assert.equal(app.authorization.persistable, false)
      assert.equal(app.authorization.attributes, undefined)
      assert.ok(app.appHandle)
      handle = app.appHandle
    }],
    ['getApp', { selector: 'fixture-editor.desktop' }, app => assert.notEqual(app.appHandle, handle)],
  ], { HOME: home, XDG_DATA_HOME: home, XDG_DATA_DIRS: home })
  assert.ok(!existsSync(marker), 'discovery or selection launched an application')
  console.log('Offline native and pending contracts passed')
}
