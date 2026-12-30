import { Buffer } from 'node:buffer'
import { Writable } from 'node:stream'
import type { CuaBackend, CuaConfig } from '@deepseek-ai/dsh-cua'

/** Linux channel settings. Only the capture preference is live. */
export interface LinuxRuntimeConfig extends Pick<
  CuaConfig,
  'axTimeoutMs' | 'maxResponseBytes' | 'screenshotTimeoutMs' | 'timeoutMs'
> {
  indicator: boolean
  saveScreenCaptureAuthorization: { get(): boolean }
}

/**
 * Build one private native connection per Agent or permission query. The
 * hello and capturePolicy frames are private to the Linux transport. Leave
 * shared requests, including their IDs, parameters and cancellation, intact.
 */
export function createLinuxChannelFactory(config: LinuxRuntimeConfig): CuaBackend['createChannel'] {
  return ({ subprocess }, native) => {
    let persist = config.saveScreenCaptureAuthorization.get()
    const hello = JSON.stringify({
      type: 'hello',
      protocol: 1,
      config: {
        axTimeoutMs: native.axTimeoutMs,
        maxResponseBytes: native.maxResponseBytes,
        screenshotTimeoutMs: Math.min(native.screenshotTimeoutMs, native.timeoutMs),
        indicator: config.indicator,
        saveScreenCaptureAuthorization: persist,
      },
    })
    const child = subprocess.spawn({
      argv: [native.helperPath],
      cwd: native.cwd,
      graceMs: native.graceMs,
      stdio: { stdin: 'pipe', stdout: 'pipe', stderr: { maxBytes: 65536 } },
    })
    const pipe = child.stdin!
    // NativeClient writes one JSONL frame at a time. Queue a changed policy
    // ahead of that frame on the same pipe, never retrying the operation.
    const stdin = new Writable({
      write(frame, _encoding, callback) {
        const next = config.saveScreenCaptureAuthorization.get()
        if (next !== persist) {
          persist = next
          const policy = JSON.stringify({ type: 'capturePolicy', saveScreenCaptureAuthorization: persist })
          frame = Buffer.concat([Buffer.from(policy + '\n'), frame])
        }
        pipe.write(frame, callback)
      },
    })
    pipe.on('error', error => stdin.destroy(error))
    pipe.write(hello + '\n')
    const done = child.done.then(() => {})
    return {
      stdin,
      stdout: child.stdout!,
      done,
      close() { stdin.destroy(); child.terminate() },
      async waitForClose() {
        await done
        if (!await child.waitForExit()) throw new Error('Linux CUA driver did not exit')
      },
    }
  }
}
