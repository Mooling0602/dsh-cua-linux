import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { createRequire } from 'node:module'
import { join } from 'node:path'

const dir = process.argv[2]
const local = createRequire(join(dir, 'package.json'))
const pkg = local('./package.json')
const peer = '@deepseek-ai/dsh-cua'
assert.equal(pkg.version, '0.3.0-rc.3')
assert.equal(local(`${peer}/package.json`).version, pkg.dependencies[peer])
const plugin = await import(local.resolve(pkg.name))
assert.equal(plugin.name, 'cua-linux')
assert.equal(existsSync(join(dir, 'skills')), false)
assert.equal('dshLinux' in pkg, false)
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
const defaults = plugin.Config({})
assert.equal(defaults.agentPreset, 'ptc')
assert.equal(defaults.offerSkill, true)
assert.equal(plugin.Config({ offerSkill: false }).offerSkill, false)
assert(!('capture' in plugin.Config.dict))
assert.equal(defaults.screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({ screenshotTimeoutMs: 7500 }).screenshotTimeoutMs, 7500)
assert.equal(defaults.indicator, true)
assert.equal(defaults.preview, true)
assert.equal(defaults.saveScreenCaptureAuthorization, false)
assert.equal(plugin.Config({ saveScreenCaptureAuthorization: true }).saveScreenCaptureAuthorization, true)
assert.deepEqual(defaults.virtualScreen, { width: 1280, height: 720 })
assert.deepEqual(Object.keys(plugin.Config.dict.virtualScreen.dict).sort(), ['height', 'width'])
assert.deepEqual(plugin.Config({ virtualScreen: { height: 480 } }).virtualScreen,
  { width: 1280, height: 480 })
for (const bad of [{ screenshotTimeoutMs: 0 }, { indicator: 'off' }, { preview: 0 },
  { saveScreenCaptureAuthorization: 'yes' },
  ...[{ width: 0 }, { height: 16385 }, { width: 1.5 }].map(virtualScreen => ({ virtualScreen }))]) {
  assert.throws(() => plugin.Config(bad))
}
assert.throws(() => plugin.apply({}, plugin.Config({ virtualScreen: { width: 8000, height: 5001 } })), /40 million/)
for (const locale of ['zh', 'en']) {
  const resource = local(`${pkg.name}/locale/${locale}.json`)
  assert.match(resource.meta.title, /Linux/)
  assert.match(resource.meta.description, /Linux/)
  const preference = resource.settings?.saveScreenCaptureAuthorization
  assert.deepEqual(Object.keys(preference).sort(), ['description', 'title'], `${locale}: unexpected preference metadata`)
  assert.equal(typeof preference.title, 'string')
  assert.equal(typeof preference.description, 'string')
  assert(preference.title.trim().length > 0, `${locale}: empty preference title`)
  assert(preference.description.includes('Portal'), `${locale}: description must explain the Portal token behavior`)
  assert(preference.description.length > preference.title.length, `${locale}: preference description must explain the setting`)
}
assert.equal(local(`${pkg.name}/locale/en.json`).settings.saveScreenCaptureAuthorization.title,
  'Save screen capture authorization')
assert.equal(local(`${pkg.name}/locale/zh.json`).settings.saveScreenCaptureAuthorization.title,
  '保存屏幕捕获授权')
assert(!existsSync(join(dir, 'dsh-computer-use-linux')),
  'The Linux backend must not install a separate skill file named for itself')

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
  const { indicator, preview, saveScreenCaptureAuthorization, virtualScreen, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs } = defaults
  check.stdin.write(JSON.stringify({ type: 'hello', protocol: 1, config: {
    indicator, preview, saveScreenCaptureAuthorization, virtualScreen, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs,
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
assert.equal(caps.result.permissions.systemInput, undefined)
assert.equal(invalid.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(screenshot.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(point.error.code, 'APP_ACCESS_REQUIRED')
// Input is routed through a selected application, so the handle is checked first.
assert.equal(key.error.code, 'APP_ACCESS_REQUIRED')
