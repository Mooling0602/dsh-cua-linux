// Exercise the shared NativeClient envelope against the real Rust helper through
// the provider-owned channel factory. No desktop or permission prompt is used.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const directory = resolve(process.argv[2] ?? '')
assert(process.argv[2], 'Usage: node tests/native.mjs /absolute/plugin/directory')
const installed = createRequire(join(directory, 'package.json'))
assert.equal(installed('@deepseek-ai/dsh-cua/package.json').version, installed('./package.json').dependencies['@deepseek-ai/dsh-cua'])
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const local = path => import(pathToFileURL(join(directory, path)))

const { NativeClient } = await load('dsh-cua/native-client')
const { createLinuxChannelFactory } = await local('lib/native-runtime.js')
const { Config } = await local('lib/index.js')
const schema = createRequire(installed.resolve('@deepseek-ai/schemastery'))
const { updateVolatile } = await import(pathToFileURL(schema.resolve('@deepseek-ai/cosmokit')))

function spawnProcess(spec) {
  assert.equal(spec.stdio.stderr.maxBytes > 0, true)
  const child = spawn(spec.argv[0], spec.argv.slice(1), {
    cwd: spec.cwd,
    env: { XDG_STATE_HOME: home, DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null' },
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  let exited = false
  const exit = new Promise((resolveExit, rejectExit) => {
    child.once('close', (code, signal) => {
      exited = true
      if (code === 0) resolveExit()
      else rejectExit(new Error(`driver exited with code ${code} signal ${signal}`))
    })
  })
  child.stderr.on('data', () => {})
  return {
    stdin: child.stdin,
    stdout: child.stdout,
    done: exit,
    terminate() { if (!exited) child.kill('SIGTERM') },
    waitForExit() {
      if (exited) return Promise.resolve(true)
      return new Promise(resolveExit => {
        const timer = setTimeout(() => resolveExit(false), 2000)
        child.once('close', () => { clearTimeout(timer); resolveExit(true) })
      })
    },
  }
}

const config = Config({
  indicator: false,
  saveScreenCaptureAuthorization: true,
  timeoutMs: 5000,
  screenshotTimeoutMs: 5000,
  axTimeoutMs: 3000,
  maxRequestBytes: 1024 * 1024,
  maxResponseBytes: 4 * 1024 * 1024,
})
const nativeConfig = {
  helperPath: join(directory, 'bin/dsh-cua-atspi'),
  cwd: process.cwd(),
  timeoutMs: config.timeoutMs,
  connectTimeoutMs: 5000,
  screenshotTimeoutMs: config.screenshotTimeoutMs,
  axTimeoutMs: config.axTimeoutMs,
  maxRequestBytes: config.maxRequestBytes,
  maxResponseBytes: config.maxResponseBytes,
  graceMs: 3000,
  textEventIntervalMs: 0,
  maxClickHoldMs: 5000,
}
const createChannel = createLinuxChannelFactory(config)
const setSaving = value => updateVolatile(config.saveScreenCaptureAuthorization,
  Config({ saveScreenCaptureAuthorization: value }).saveScreenCaptureAuthorization)
const home = mkdtempSync(join(tmpdir(), 'linux-cua-policy-'))
const state = join(home, 'dsh-cua-linux')
mkdirSync(state, { mode: 0o700 })
const marker = join(state, 'screencast-restore-token')
writeFileSync(marker, 'fixture', { mode: 0o600 })
const client = new NativeClient({ subprocess: { spawn: spawnProcess } }, nativeConfig, createChannel)
try {
  const abilities = await client.request('getCapabilities', {}, AbortSignal.timeout(5000))
  assert.equal(abilities.sessionLocked, null)
  assert.equal(typeof abilities.permissions, 'object')
  assert.equal(typeof abilities.permissions.accessibility, 'boolean')
  assert.equal(abilities.permissions.systemInput, undefined)
  const status = await client.request('permissionStatus', {}, AbortSignal.timeout(5000))
  assert.equal(status.platform, 'linux')
  assert.equal(status.accessibility, false)
  assert.equal(status.screenRecording, false)
  assert.equal(status.monitorCapture, false)
  assert.equal(status.windowCapture, false)

  // Dispatch on the same connection. No handle means no picker or real capture,
  // but policy changes must take effect before even the first screenshot refusal.
  setSaving(false)
  assert.ok(existsSync(marker), 'an idle channel has not observed the change yet')
  await assert.rejects(client.request('screenshot', {}, AbortSignal.timeout(5000)), { code: 'APP_ACCESS_REQUIRED' })
  assert.ok(!existsSync(marker), 'first screenshot must observe opt-out before dispatch')
  setSaving(true)
  await client.request('getCapabilities', {}, AbortSignal.timeout(5000))
  writeFileSync(marker, 'fixture', { mode: 0o600 })
  setSaving(false)
  await client.request('getCapabilities', {}, AbortSignal.timeout(5000))
  assert.ok(!existsSync(marker), 'a second opt-out also applies on a non-capture request')
} finally {
  try { await client.dispose() } finally { rmSync(home, { recursive: true, force: true }) }
}
console.log('NativeClient: hello, distinct capture sources, live opt-out before first screenshot and disposal passed')
