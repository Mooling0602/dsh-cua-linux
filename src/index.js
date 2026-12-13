import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { CuaConfig, installCua } from '@deepseek-ai/dsh-cua'
import { COMMON_GUIDANCE, PLATFORM_INPUT_NOTES } from '@deepseek-ai/dsh-cua/guidance'

export const name = 'cua-linux'
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']
export const Config = CuaConfig

const baseMethods = ['getCapabilities', 'listApps', 'findApps', 'getApp', 'listWindows', 'getState',
  'listActions', 'getActionSchema', 'performAction', 'invoke', 'click', 'setValue', 'screenshot']
const inputMethods = ['mouseMove', 'toggleMouse', 'typeText', 'pressKey', 'sendKeyEvent']
const notes = (methods) => `Linux: only ${methods.join(', ')} are available. Select a running app by id or name from findApps.
AT-SPI apps expose elements: read getAccessibilityTree, then use element ids. Visual apps (named with （…·视觉）)
have no tree: read getState, take getScreenshot, and use coordinate clicks; element operations are refused.
The virtual screen（虚拟屏）always accepts pointer and keyboard input because it cannot reach the user's desktop;
the real desktop（真机）requires enabling "Allow requests to use the system mouse and keyboard" in Computer use settings. For real-desktop typing use typeText(text, { useSystemInput: true }) with printable ASCII only; omit the option on the virtual screen.
A coordinate click needs a fresh screenshot of the same window; the frame is consumed when the window moves or changes.
Virtual-screen typeText accepts arbitrary Unicode. Re-read after changes; trees are full, not diffs.
Two worlds exist: applications already running on the user's desktop are shared and observing them affects the user;
installed applications start in a private virtual-screen session the agent owns. No foreground switching or clipboard paste.
Load the dsh-cua-linux-doc skill for the full workflow.`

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
  // The virtual screen's seat is always usable; only the real desktop needs the
  // explicit system-input switch, which the Host passes per request and the
  // helper enforces per world.
  const methods = [...baseMethods, ...inputMethods]
  const skillPath = fileURLToPath(new URL('../skills/dsh-cua-linux-doc.md', import.meta.url))
  ctx.inject(['skills'], (ctx) => {
    ctx.skills.register({
      name: 'dsh-cua-linux-doc',
      description: 'How to use this Linux CUA backend: AT-SPI elements, window screenshots, coordinate clicks for apps without an accessibility tree, the Agent-owned virtual screen, and typing. Load before driving Linux applications, especially ones named （…·视觉）.',
      source: 'runtime', provider: 'cua-linux',
      content: readFileSync(skillPath, 'utf8').trimEnd(),
    })
  })
  installCua(ctx, config, {
    helperPath: fileURLToPath(new URL('../bin/dsh-cua-atspi', import.meta.url)),
    createChannel, acceptsPidSelector: true,
    capabilities: { platform: 'linux', methods, appLevelAccessibility: true, systemInput: true,
      keyboard: ['app', 'window'], browser: false, coordinateSpace: 'screenshot-pixels' },
    getGuidance: () => `${COMMON_GUIDANCE.replace(PLATFORM_INPUT_NOTES, '')}\n\n${notes(methods)}`,
    permissionParameters: (_method, permission) => ({ permission }),
  })
}
