import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import Schema from '@deepseek-ai/schemastery'
import { installCua, type CuaConfig, type CuaBackend } from '@deepseek-ai/dsh-cua'
import { CuaConfigFields } from '@deepseek-ai/dsh-cua/config'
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
const virtualScreen = Schema.object({
  width: Schema.number().step(1).min(1).max(16384).default(1280),
  height: Schema.number().step(1).min(1).max(16384).default(720),
  background: Schema.string().pattern(/^#[0-9a-fA-F]{6}$/),
  theme: Schema.boolean().default(true),
  gtkTheme: Schema.string().min(1).max(256).pattern(/^[^\x00-\x1f\x7f]+$/),
})

export interface Config extends CuaConfig {
  indicator: boolean
  preview: boolean
  virtualScreen: ReturnType<typeof virtualScreen>
}

export const Config = Schema.object({
  ...CuaConfigFields,
  // The deadline includes the user's time to select a window in the portal.
  screenshotTimeoutMs: CuaConfigFields.screenshotTimeoutMs.default(30_000),
  indicator: Schema.boolean().default(true),
  preview: Schema.boolean().default(true),
  virtualScreen: virtualScreen.default({}),
}) satisfies Schema<Record<string, unknown>, Config>

const baseMethods = ['getCapabilities', 'listApps', 'findApps', 'getApp', 'activate', 'listWindows',
  'getState', 'listActions', 'getActionSchema', 'performAction', 'invoke', 'click', 'setValue', 'screenshot']
const inputMethods = ['mouseMove', 'toggleMouse', 'typeText', 'pressKey', 'sendKeyEvent']
const skillName = 'dsh-computer-use-linux'
const notes = (methods: readonly string[]): string => `Linux: only ${methods.join(', ')} are available. Load ${skillName} before driving applications.
Check the screen label (Current Desktop / 当前桌面 or Virtual Screen / 虚拟屏) and isRunning in findApps, then select by id. Selecting a stopped app launches it on the Virtual Screen, which shares the user's files but not its input devices.
Prefer AT-SPI elements from getAccessibilityTree. On the Virtual Screen only, use getScreenshot and coordinate clicks when there is no tree. Take a fresh screenshot of the same window before each point operation. Recheck after changes; trees are full, not diffs.
Before a Current Desktop screenshot, tell the user the app, exact window title and purpose, and ask them to select and share only that window if they agree. You should wait for the user rather than operate or bypass Portal or other system consent dialogs through CUA, scripts, simulated input or other tools. After cancellation or denial you should wait for explicit permission before retrying. This is separate from helping the user enable AT-SPI on request when there is no settings panel; see the Linux skill. Portal screenshots cannot authorize pointer input.
On the Current Desktop, app.activate() uses EWMH in a complete X11 session or the wlroots foreign-toplevel protocol on a Wayland compositor that advertises it. Without a supported backend, activation and system input are unavailable; use AT-SPI actions instead. System keyboard and text input require the user's system input setting, useSystemInput: true on every call, an accessible target, and that desktop backend to confirm the target is the single active window. Use typeText(text, { useSystemInput: true }) for printable ASCII. On the Virtual Screen omit the flag; typeText accepts Unicode and input follows that screen's focused window. Clipboard paste is not implemented.`

// Each Agent or permission query owns a private driver. Queue one configuration
// frame before handing the streams to NativeClient; no shared service or reply.
function createChannelFactory({ indicator, preview, virtualScreen }: Config): CuaBackend['createChannel'] {
  const { width, height, background, theme, gtkTheme } = virtualScreen
  if (width * height > 40_000_000) throw new Error('virtualScreen cannot exceed 40 million pixels')
  return ({ subprocess }, config) => {
    const hello = JSON.stringify({ type: 'hello', protocol: 1, config: {
      axTimeoutMs: config.axTimeoutMs, maxResponseBytes: config.maxResponseBytes,
      screenshotTimeoutMs: Math.min(config.screenshotTimeoutMs, config.timeoutMs),
      indicator, preview, virtualScreen: { width, height, background, theme, gtkTheme },
    } })
    const child = subprocess.spawn({
      argv: [config.helperPath], cwd: config.cwd, graceMs: config.graceMs,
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

export function apply(ctx: CuaContext, config: Config): void {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  const createChannel = createChannelFactory(config)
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
