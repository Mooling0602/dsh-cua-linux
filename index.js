import { fileURLToPath } from 'node:url'
import { CuaConfig, installCua } from '@deepseek-ai/dsh-cua'
import { COMMON_GUIDANCE, PLATFORM_INPUT_NOTES } from '@deepseek-ai/dsh-cua/guidance'

export const name = 'cua-linux'
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']
export const Config = CuaConfig

const baseMethods = ['getCapabilities', 'listApps', 'findApps', 'getApp', 'listWindows', 'getState',
  'listActions', 'getActionSchema', 'performAction', 'invoke', 'click', 'setValue', 'screenshot']
const inputMethods = ['mouseMove', 'toggleMouse', 'typeText', 'pressKey', 'sendKeyEvent']
const notes = (methods) => `Linux: only ${methods.join(', ')} are available. Select a running AT-SPI app by id or PID.
Use getAccessibilityTree on an app or window, then invoke a button, setValue on editable text,
or perform an exact listed action without arguments. Prefer element IDs. Only plain single left clicks.
With screenRecording true, getScreenshot() can capture a verified window. In opt-in portal mode,
tell the user which exact window to select before capture; the portal cannot verify its PID, so images
are read-only. Never retry a cancelled picker.
Only use a point click on a fresh matching image. It invokes the AT-SPI element at that point once;
it does not move the mouse and cannot activate a canvas or a SetFocus-only button.
System input is opt-in per profile (DSH_CUA_INPUT=wayland) and needs compositor support. When enabled,
pressKey/typeText send real keyboard events to the focused window and mouseMove/toggleMouse/click with
useSystemInput send real pointer events; a compositor that ignores virtual devices hides them silently,
so verify the effect on the following screenshot. typeText handles printable ASCII plus a few named keys.
Re-read after changes. Trees are full, not diffs. Wayland may not expose global window positions.
Two worlds are provided at once. Applications already running on the user's desktop are shared: observing and
driving them affects the user. Installed applications listed as not running start inside a private virtual-screen
session that the agent owns, so their windows, input and screenshots never touch the user's desktop. Application
names carry (真机) or (虚拟屏) to identify the world. Prefer the private session for new work and the shared world
only to take over an existing window. No foreground switching or clipboard paste. Do not fall back to desktop input.`

// One private stream per Agent or permission query. NativeClient owns request
// framing, deadlines, cancellation, cleanup and application handle lifetimes.
function createChannel({ subprocess }, config) {
  const child = subprocess.spawn({
    argv: [config.helperPath, String(config.axTimeoutMs), String(config.maxResponseBytes),
      String(Math.min(config.screenshotTimeoutMs, config.timeoutMs))],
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
  const input = process.env.DSH_CUA_INPUT === 'wayland'
  const methods = input ? [...baseMethods, ...inputMethods] : baseMethods
  installCua(ctx, config, {
    helperPath: fileURLToPath(new URL('./bin/dsh-cua-atspi', import.meta.url)),
    createChannel, acceptsPidSelector: true,
    capabilities: { platform: 'linux', methods, appLevelAccessibility: true, systemInput: input,
      keyboard: input ? ['app', 'window'] : [], browser: false, coordinateSpace: 'screenshot-pixels' },
    getGuidance: () => `${COMMON_GUIDANCE.replace(PLATFORM_INPUT_NOTES, '')}\n\n${notes(methods)}`,
    permissionParameters: (_method, permission) => ({ permission }),
  })
}
