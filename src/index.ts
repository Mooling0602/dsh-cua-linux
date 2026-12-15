import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { CuaConfig, installCua, type CuaBackend } from '@deepseek-ai/dsh-cua'
import { COMMON_GUIDANCE, PLATFORM_INPUT_NOTES } from '@deepseek-ai/dsh-cua/guidance'

type CuaContext = Parameters<typeof installCua>[0]

// The optional skills registry is supplied through Cordis injection. DSH's
// skills package owns its full declaration; this provider only needs register.
interface RuntimeSkill {
  name: string
  description: string
  source: string
  provider: string
  content: string
}
interface SkillsRegistry {
  register(skill: RuntimeSkill): void
}

export const name = 'cua-linux'
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']
export const Config = CuaConfig

const baseMethods = ['getCapabilities', 'listApps', 'findApps', 'getApp', 'activate', 'listWindows',
  'getState', 'listActions', 'getActionSchema', 'performAction', 'invoke', 'click', 'setValue', 'screenshot']
const inputMethods = ['mouseMove', 'toggleMouse', 'typeText', 'pressKey', 'sendKeyEvent']
const skillName = 'dsh-computer-use-linux'
const notes = (methods: readonly string[]): string => `Linux: only ${methods.join(', ')} are available. Load ${skillName} before driving applications.
Check the screen label (Current Desktop / 当前桌面 or Virtual Screen / 虚拟屏) and isRunning in findApps, then select by id. Selecting a stopped app launches it on the Virtual Screen, which shares the user's files but not its input devices.
Prefer AT-SPI elements from getAccessibilityTree. Without a tree, use getScreenshot and coordinate clicks. Take a fresh screenshot of the same window before each point operation. Recheck after changes; trees are full, not diffs.
On the Current Desktop, app.activate() focuses a window in an Umbriel session. System pointer and keyboard injection requires the user's system input setting, useSystemInput: true on every call, and the target window already in the foreground; call app.activate() first when needed. Use typeText(text, { useSystemInput: true }) for printable ASCII. On the Virtual Screen omit the flag; typeText accepts Unicode and input follows that screen's focused window. Clipboard paste is not implemented.`

// One private stream per Agent or permission query. NativeClient owns request
// framing, deadlines, cancellation, cleanup and application handle lifetimes.
const createChannel: CuaBackend['createChannel'] = ({ subprocess }, config) => {
  const child = subprocess.spawn({
    argv: [config.helperPath, String(config.axTimeoutMs), String(config.maxResponseBytes),
      String(Math.min(config.screenshotTimeoutMs, config.timeoutMs))],
    cwd: config.cwd, graceMs: config.graceMs,
    stdio: { stdin: 'pipe', stdout: 'pipe', stderr: { maxBytes: 65536 } },
  })
  const done = child.done.then(() => {})
  return {
    // The explicit stdio modes above require both pipes from a conforming
    // SubprocessRuntime. NativeClient writes requests and reads frames here.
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

export function apply(ctx: CuaContext, config: CuaConfig): void {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  // The virtual screen's seat is always usable; only the real desktop needs the
  // explicit system-input switch, which the Host passes per request and the
  // driver enforces per world.
  const methods = [...baseMethods, ...inputMethods]
  const skillPath = fileURLToPath(new URL(`../skills/${skillName}.md`, import.meta.url))
  ctx.inject(['skills'], (ctx) => {
    const skills = (ctx as typeof ctx & { skills: SkillsRegistry }).skills
    skills.register({
      name: skillName,
      description: 'Load before driving Linux applications. Covers screen selection, accessibility actions, screenshot-based clicks and keyboard input.',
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
