import { fileURLToPath } from 'node:url'
import { CuaConfig, installCua } from '@deepseek-ai/dsh-cua'
import { COMMON_GUIDANCE, PLATFORM_INPUT_NOTES } from '@deepseek-ai/dsh-cua/guidance'

export const name = 'cua-linux'
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']
export const Config = CuaConfig

const methods = ['getCapabilities', 'listApps', 'findApps', 'getApp', 'listWindows', 'getState',
  'listActions', 'getActionSchema', 'performAction', 'invoke', 'click', 'setValue']
const notes = `Linux: only ${methods.join(', ')} are available. Select a running AT-SPI app by id or PID.
Use getAccessibilityTree on an app or window, then invoke a button, setValue on editable text,
or perform an exact listed action without arguments. click only supports a single plain element click.
Re-read after changes. Trees are full, not diffs. Wayland may not expose global window positions.
No launch, foreground switching, screenshots, coordinates, keyboard or global input. Do not fall back to desktop input.`

// One private stream per Agent or permission query. NativeClient owns request
// framing, deadlines, cancellation, cleanup and application handle lifetimes.
function createChannel({ subprocess }, config) {
  const child = subprocess.spawn({
    argv: [config.helperPath, String(config.axTimeoutMs), String(config.maxResponseBytes)],
    cwd: config.cwd, graceMs: config.graceMs,
    stdio: { stdin: 'pipe', stdout: 'pipe', stderr: { maxBytes: 65536 } },
  })
  const done = child.done.then(() => {})
  return {
    stdin: child.stdin, stdout: child.stdout, done,
    close() { child.terminate() },
    async waitForClose() {
      await done
      if (!await child.waitForExit()) throw new Error('Linux CUA helper did not exit')
    },
  }
}

export function apply(ctx, config) {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  installCua(ctx, config, {
    helperPath: fileURLToPath(new URL('./bin/dsh-cua-atspi', import.meta.url)),
    createChannel, acceptsPidSelector: true,
    capabilities: { platform: 'linux', methods, appLevelAccessibility: true, systemInput: false,
      keyboard: [], browser: false, coordinateSpace: 'screenshot-pixels' },
    getGuidance: () => `${COMMON_GUIDANCE.replace(PLATFORM_INPUT_NOTES, '')}\n\n${notes}`,
    permissionParameters: (_method, permission) => ({ permission }),
  })
}
