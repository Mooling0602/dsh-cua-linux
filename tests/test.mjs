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
assert.equal(pkg.version, '0.4.0-alpha.2')
assert.equal(pkg.engines?.dsh, '^0.4.0-alpha.2')
assert.equal(pkg.dependencies[peer], '0.4.0-alpha.2')
assert.equal(local(`${peer}/package.json`).version, pkg.dependencies[peer])
for (const [name, version] of Object.entries(pkg.peerDependencies)) {
  if (name.startsWith('@deepseek-ai/dsh-')) {
    assert.equal(version, pkg.dependencies[peer], `${name}: Host version differs from the shared CUA dependency`)
    assert.equal(local(`${name}/package.json`).version, version, `${name}: unexpected installed Host version`)
  }
}
const plugin = await import(local.resolve(pkg.name))
assert.equal(plugin.name, 'cua-linux')
assert.equal(existsSync(join(dir, 'skills')), false)
assert.equal('dshLinux' in pkg, false)
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
const defaults = plugin.Config({})
assert.equal(defaults.agentPreset, 'ptc')
assert.equal(defaults.offerSkill, true)
assert.equal(defaults.progressiveDisclosure, true)
assert.equal(defaults.simulateUserInput, false)
assert.equal(defaults.requireSystemInputApproval, true)
assert.equal(defaults.approvalTimeoutMs, 30_000)
assert.equal(defaults.blockSystemInput, undefined)
assert.equal(plugin.Config({ simulateUserInput: true }).simulateUserInput, true)
assert.equal(plugin.Config({ offerSkill: false }).offerSkill, false)
assert.equal(plugin.Config({ progressiveDisclosure: false }).progressiveDisclosure, false)
assert(!('capture' in plugin.Config.dict))
assert.equal(defaults.screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({ screenshotTimeoutMs: 7500 }).screenshotTimeoutMs, 7500)
assert.equal(defaults.indicator, true)
assert(!('preview' in plugin.Config.dict))
assert.equal(defaults.saveScreenCaptureAuthorization, false)
assert.equal(plugin.Config({ saveScreenCaptureAuthorization: true }).saveScreenCaptureAuthorization, true)
assert(!('virtualScreen' in plugin.Config.dict))
for (const bad of [{ screenshotTimeoutMs: 0 }, { indicator: 'off' },
  { saveScreenCaptureAuthorization: 'yes' }, { simulateUserInput: 'yes' }, { progressiveDisclosure: 'yes' }]) {
  assert.throws(() => plugin.Config(bad))
}
const preferenceCopy = {
  en: {
    title: 'Save screen capture authorization',
    description: 'Allow DeepSeek Harness to reuse screen-capture authentication tokens for agents and let agents perform later visual operations without asking for permission to read screen content again.',
  },
  zh: {
    title: '保存屏幕捕获授权',
    description: '允许 DeepSeek Harness 为智能体复用屏幕捕获的认证令牌，并允许智能体后续执行视觉操作时无需再次请求读取屏幕内容。',
  },
}
for (const [locale, expected] of Object.entries(preferenceCopy)) {
  const resource = local(`${pkg.name}/locale/${locale}.json`)
  assert.match(resource.meta.title, /Linux/)
  assert.match(resource.meta.description, /Linux/)
  const preference = resource.settings?.saveScreenCaptureAuthorization
  assert.deepEqual(preference, expected, `${locale}: preference copy drifted from the user-facing contract`)
}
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
  const { indicator, saveScreenCaptureAuthorization, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs } = defaults
  check.stdin.write(JSON.stringify({ type: 'hello', protocol: 1, config: {
    indicator, saveScreenCaptureAuthorization, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs,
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
