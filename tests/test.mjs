import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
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
const skill = readFileSync(join(dir, 'skills/dsh-computer-use-linux.md'), 'utf8')
assert.match(skill, /The user should operate Portal pickers/)
assert.match(skill, /org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>'/)
assert.match(skill, /exact window title and purpose/)
assert.match(readFileSync(local.resolve(pkg.name), 'utf8'), /wait for the user rather than operate or bypass Portal/)
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
const defaults = plugin.Config({})
assert.equal(defaults.agentPreset, 'ptc')
assert(!('capture' in plugin.Config.dict))
assert.equal(defaults.screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({ screenshotTimeoutMs: 7500 }).screenshotTimeoutMs, 7500)
assert.equal(defaults.indicator, true)
assert.equal(defaults.preview, true)
assert.deepEqual(defaults.virtualScreen, { width: 1280, height: 720, theme: true })
assert.deepEqual(plugin.Config({ virtualScreen: { height: 480 } }).virtualScreen,
  { width: 1280, height: 480, theme: true })
for (const bad of [{ screenshotTimeoutMs: 0 }, { indicator: 'off' }, { preview: 0 },
  ...[{ width: 0 }, { height: 16385 }, { width: 1.5 }, { background: '#123' },
    { theme: 'off' }, { gtkTheme: 'name\nextra' }].map(virtualScreen => ({ virtualScreen }))]) {
  assert.throws(() => plugin.Config(bad))
}
assert.throws(() => plugin.apply({}, plugin.Config({ virtualScreen: { width: 8000, height: 5001 } })), /40 million/)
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
const check = spawn(join(dir, 'bin/dsh-cua-atspi'), [], {
  stdio: ['pipe', 'pipe', 'inherit'], timeout: 5000, env: { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null' },
})
const lines = createInterface({ input: check.stdout })[Symbol.asyncIterator]()
const replies = []
try {
  const { indicator, preview, virtualScreen, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs } = defaults
  check.stdin.write(JSON.stringify({ type: 'hello', protocol: 1, config: {
    indicator, preview, virtualScreen, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs,
  } }) + '\n')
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
