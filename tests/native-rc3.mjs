// Exercise the shared NativeClient envelope against the real Rust helper through
// the provider-owned channel factory. No desktop or permission prompt is used.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const directory = resolve(process.argv[2] ?? '')
assert(process.argv[2], 'Usage: node tests/native-rc3.mjs /absolute/plugin/directory')
const installed = createRequire(join(directory, 'package.json'))
assert.equal(installed('@deepseek-ai/dsh-cua/package.json').version, installed('./package.json').dependencies['@deepseek-ai/dsh-cua'])
const cua = createRequire(installed.resolve('@deepseek-ai/dsh-cua/package.json'))
const load = name => import(pathToFileURL(cua.resolve(`@deepseek-ai/${name}`)))
const local = path => import(pathToFileURL(join(directory, path)))

const { NativeClient } = await load('dsh-cua/native-client')
const { createLinuxChannelFactory } = await local('dist/native-runtime.js')

function spawnProcess(spec) {
  assert.equal(spec.stdio.stderr.maxBytes > 0, true)
  const child = spawn(spec.argv[0], spec.argv.slice(1), {
    cwd: spec.cwd,
    env: { ...process.env, DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null' },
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

const config = {
  indicator: false,
  preview: false,
  virtualScreen: { width: 640, height: 480 },
  timeoutMs: 5000,
  screenshotTimeoutMs: 5000,
  axTimeoutMs: 3000,
  maxRequestBytes: 1024 * 1024,
  maxResponseBytes: 4 * 1024 * 1024,
}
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
} finally {
  await client.dispose()
}
console.log('NativeClient: hello channel, requests and disposal passed')
