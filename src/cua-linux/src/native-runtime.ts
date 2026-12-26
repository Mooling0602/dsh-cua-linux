import type { CuaBackend, CuaConfig } from '@deepseek-ai/dsh-cua'

/** Linux startup settings sent in the driver's internal hello frame. */
export interface LinuxRuntimeConfig extends Pick<
  CuaConfig,
  'axTimeoutMs' | 'maxResponseBytes' | 'screenshotTimeoutMs' | 'timeoutMs'
> {
  indicator: boolean
  saveScreenCaptureAuthorization: boolean
}

/**
 * Build one private native connection per Agent or permission query. The
 * hello frame is an internal, versioned contract between this seam and the
 * Rust driver; subsequent frames use the shared NativeClient protocol.
 */
export function createLinuxChannelFactory(config: LinuxRuntimeConfig): CuaBackend['createChannel'] {
  return ({ subprocess }, native) => {
    const hello = JSON.stringify({
      type: 'hello',
      protocol: 1,
      config: {
        axTimeoutMs: native.axTimeoutMs,
        maxResponseBytes: native.maxResponseBytes,
        screenshotTimeoutMs: Math.min(native.screenshotTimeoutMs, native.timeoutMs),
        indicator: config.indicator,
        saveScreenCaptureAuthorization: config.saveScreenCaptureAuthorization,
      },
    })
    const child = subprocess.spawn({
      argv: [native.helperPath],
      cwd: native.cwd,
      graceMs: native.graceMs,
      stdio: { stdin: 'pipe', stdout: 'pipe', stderr: { maxBytes: 65536 } },
    })
    child.stdin!.write(hello + '\n')
    const done = child.done.then(() => {})
    return {
      stdin: child.stdin!,
      stdout: child.stdout!,
      done,
      close() { child.terminate() },
      async waitForClose() {
        await done
        if (!await child.waitForExit()) throw new Error('Linux CUA driver did not exit')
      },
    }
  }
}
