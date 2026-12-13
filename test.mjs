import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { createRequire } from 'node:module'
import { join } from 'node:path'

const dir = process.argv[2]
const local = createRequire(join(dir, 'package.json'))
const pkg = local('./package.json')
const peer = '@deepseek-ai/dsh-cua'
assert.equal(local(`${peer}/package.json`).version, pkg.peerDependencies[peer])
const plugin = await import(local.resolve(pkg.name))
assert.equal(plugin.name, 'cua-linux')
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
assert.equal(plugin.Config({}).agentPreset, 'ptc')
for (const locale of ['zh', 'en']) {
  const { meta } = local(`${pkg.name}/locale/${locale}.json`)
  assert.match(meta.title, /Linux/)
  assert.match(meta.description, /Linux/)
}

// No desktop, implicit session bus or permission prompt in an install check.
const input = [
  ['permissionStatus', {}], ['getCapabilities', {}], ['listWindows', { appHandle: 'unowned' }],
  ['screenshot', {}], ['click', { x: 0, y: 0 }], ['pressKey', { key: 'a' }],
]
const check = spawn(join(dir, 'bin/dsh-cua-atspi'), ['500', '65536'], {
  stdio: ['pipe', 'pipe', 'inherit'], timeout: 5000, env: { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null' },
})
const lines = createInterface({ input: check.stdout })[Symbol.asyncIterator]()
const replies = []
try {
  for (const [method, params] of input) {
    check.stdin.write(JSON.stringify({ id: method, method, params }) + '\n')
    const reply = JSON.parse((await lines.next()).value)
    assert.equal(reply.id, method)
    replies.push(reply)
  }
} finally { check.stdin.end() }
const [status, caps, invalid, screenshot, point, key] = replies
assert.deepEqual(status.result, { platform: 'linux', helper: { name: 'AT-SPI' }, accessibility: false, screenRecording: false, systemInput: false })
assert.equal(caps.result.permissions.accessibility, false)
assert.equal(caps.result.permissions.systemInput, false)
assert.equal(invalid.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(screenshot.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(point.error.code, 'APP_ACCESS_REQUIRED')
// Input is routed through a selected application, so the handle is checked first.
assert.equal(key.error.code, 'APP_ACCESS_REQUIRED')
