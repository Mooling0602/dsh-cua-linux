/** Supplemental Linux skill for offering and performing user-authorized AT-SPI setup. */

export const ATSPI_SETUP_SKILL_NAME = 'linux-at-spi-setup'
export const LAUNCH_SKILL_NAME = 'linux-app-launch'

/** Commands used by the skill, and by guidance only when skills are disabled. */
export const ATSPI_SETUP_PROCEDURE = [
  "Use the logged-in user's graphical session for AT-SPI checks and changes. Do not substitute a root or `sudo` session, a private session bus or the Virtual Screen for that desktop. DSH and this plugin do not enable AT-SPI, install its services or configure the desktop environment. With the user's authorization, you are responsible for diagnosing and resolving setup problems yourself; the commands below are a starting point, not a guarantee for every distribution or session.",
  "`gdbus` must be available. Check the current value first:",
  '```sh',
  'gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Get org.a11y.Status IsEnabled',
  '```',
  "If it returns false and the user has authorized enabling accessibility, request the address so the bus starts on demand, then set the value:",
  '```sh',
  "gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>'",
  'gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress',
  '```',
  'Repeat the Get check and probe `cua.getCapabilities()` and `cua.findApps()` again. A bus address alone does not prove the registry or an application bridge is running. Some applications need the user to restart them with agreement. To restore a setting the user previously disabled, set it back to false in the same logged-in graphical session. Enabling AT-SPI grants neither DSH application access, Portal sharing, nor system input permission.',
  "If a command fails, do not stop there, blame the plugin or wait for the plugin framework to enable accessibility. Diagnose the actual desktop environment and adapt. `ServiceUnknown` or `org.a11y.Bus` not being activatable usually means the accessibility bus service or its activation files are missing from the running session, not that `IsEnabled` returned false. Confirm that you are inspecting the same user's session bus, runtime directory and Wayland/X display as the desktop. Inspect the environment inherited by the desktop and apps for bridge-disabling settings such as `GTK_A11Y=none`, `NO_AT_BRIDGE=1` or a stale `AT_SPI_BUS_ADDRESS`.",
  "Check whether `at-spi2-core`, the `org.a11y.Bus` D-Bus activation service and any accessibility bus launcher are installed and discoverable in that session, including on NixOS and other non-FHS layouts. Resolve the cause using distribution- and session-appropriate tools and configuration, then re-check the real bus address, enabled state and application discovery. If the fix requires installing packages, elevating privileges, changing system configuration or restarting the desktop or apps, explain the exact need and obtain separate explicit permission before taking that step. Report only the concrete remaining action after you have diagnosed the cause.",
].join('\n')

const SKILL_DESCRIPTION = 'MUST read on Linux before choosing Current Desktop visual just because AT-SPI is unavailable or no accessible app is listed, and before telling the user accessibility cannot be enabled. Explains how to offer user-authorized AT-SPI setup, its privacy and persistence effects, and how to diagnose, check, enable and restore it yourself when baseline shell commands fail; the plugin does not enable AT-SPI.'

const CONTENT = [
  '# Enabling AT-SPI accessibility on Linux',
  '',
  'Read this when a Current Desktop task would benefit from accessibility trees or element actions but no accessible application appears, or before settling on the weaker Current Desktop visual interaction just because AT-SPI seems unavailable. This skill supplements the shared `computer-use` skill; it does not authorize changing any setting by itself.',
  '',
  '## Offer the stronger interaction first',
  '',
  'For Current Desktop tasks needing dependable element-level or background control, AT-SPI is generally the stronger choice: it exposes app-identified windows, live accessibility trees and element-targeted actions. Current Desktop visual is deliberately best-effort. It locates windows only by title or app ID, treats one user-selected display output as the whole observation surface, does not verify application ownership, and cannot confine input to an application.',
  '',
  'Do not silently make Current Desktop visual the default or imply that it is equivalent to AT-SPI. When AT-SPI appears unavailable or the requested app is missing from accessible discovery, proactively tell the user that you can check accessibility and, with their authorization, diagnose and enable AT-SPI in their logged-in session. DSH and this plugin do not enable AT-SPI for the user. Explain the scope in plain words:',
  '',
  "- Enabling AT-SPI lets local assistive tools read supported applications' accessibility trees, including this agent while the setting is on, and the setting may persist beyond this task.",
  "- It does not approve any DSH application, choose or share a screen in the Portal, or grant system input permission.",
  '- Some applications or desktops still may not expose an accessibility tree, and some applications may need the user to restart them before their tree appears.',
  '',
  'Offer to check and enable it, then wait for the user to authorize that assistance. Respect a refusal or an explicit choice of visual. Do not toggle the setting silently, do not switch interactions automatically after a failed operation, and do not repeatedly press the offer after the user declines. Once authorized, own the setup: the commands are examples, not the end of your work. If they do not apply to the real environment, investigate and solve the actual problem within the granted scope instead of treating the first shell error as a final blocker.',
  '',
  '## Diagnose, check and enable it with the user',
  '',
  ATSPI_SETUP_PROCEDURE,
  '',
  'If the check already reports true, do not write the setting again. Investigate whether the target application exposes its accessibility bridge: enabled AT-SPI does not guarantee that an application exposes a tree. If the baseline check cannot reach the bus at all, follow the troubleshooting guidance in the setup procedure instead of concluding that accessibility is impossible.',
  '',
  '## If enabling does not help',
  '',
  'Report what is still missing and let the user choose another allowed route. If they authorize Current Desktop visual, continue with its explicit `mode: "current"` and `interaction: "visual"` contract and keep its limitations visible. If the task is suitable for the isolated Virtual Screen, explain that alternative instead; never switch modes or interactions without the user choosing it.',
].join('\n')

/** Linux-only companion to the shared computer-use skill. */
export const LINUX_ATSPI_SKILL = {
  name: ATSPI_SETUP_SKILL_NAME,
  description: SKILL_DESCRIPTION,
  source: 'runtime',
  provider: 'dsh-cua-linux',
  content: CONTENT,
} as const

const LAUNCH_DESCRIPTION = 'MUST read on Linux before launching an application through cua, or when cua cannot supply required startup options such as accessibility switches or environment variables. Explains consent-bound Current Desktop and Virtual Screen launches, when a user-authorized direct shell launch is appropriate, and how to rediscover the launched application.'

const LAUNCH_CONTENT = [
  '# Launching applications on Linux',
  '',
  'Read the shared `computer-use` skill first. This Linux companion settles how to start an application and how that fits the shared rule against using shell commands to control apps. It never replaces DSH application consent or system-input approval.',
  '',
  '## Prefer cua launch when it fits',
  '',
  'Discover installed entries with `cua.findApps(query)` and choose the returned opaque `id`; use `cua.listApps()` for running instances and Current Desktop visual locators. Choose `mode` and `interaction` explicitly. Do not infer them from a name or `isRunning`.',
  '',
  '- **Current Desktop (`mode: "current"`):** for a task-authorized launch of a stopped installed entry, `cua.getApp(selector, { mode: "current", interaction: "at-spi" })` asks for application consent. After approval, the driver starts the entry in the logged-in graphical session, waits for a new identity-verified AT-SPI application in that launch group and returns the running app. Use this when accessibility is available and the entry matches the desired executable.',
  '- **Current Desktop visual (`mode: "current", interaction: "visual"`):** this weaker launch path starts the same kind of desktop entry after consent and returns a best-effort window locator once a fresh window appears. It does not prove which process owns the window or keep input inside that application. Prefer AT-SPI for dependable control. With the user\'s explicit choice, visual remains available when no accessibility route is usable.',
  '- **Virtual Screen (`mode: "virtual"`):** selecting a stopped installed entry starts it in the isolated private display after consent. It shares files and settings, not its input devices. The returned handle becomes a verified private AT-SPI or visual target, depending on the explicitly chosen interaction.',
  '',
  'A pending handle belongs to the environment and interaction chosen at selection. `app.launch({ mode, interaction })` only transitions a handle that is still pending; it cannot create another instance from an already-running handle. In the normal rc.3 `getApp` flow, approved launch happens within that call and the returned app is already running, so inspect `getWindows()` rather than launching it again. Never switch modes automatically after a failure, denial, timeout or ambiguity.',
  '',
  'If approval is denied, stop that launch attempt. If launch fails, times out, appears ambiguous or no fresh target matches the requested interaction, report what was observed and ask before retrying. Do not blindly replay a launch whose side effects are uncertain.',
  '',
  '## When a direct shell launch is appropriate on Linux',
  '',
  'The shared rule prefers cua over scripts for starting applications. On Linux, a user-authorized direct shell launch is additionally allowed when cua cannot express or complete the launch the task needs, for example:',
  '',
  '- the application must be started with accessibility switches or environment variables, such as a Chromium/Electron `--force-renderer-accessibility` option or an app-specific accessibility bridge setting;',
  '- required command-line arguments, environment variables, a working directory or a launcher are not representable by the installed desktop entry;',
  '- no matching installed entry exists, or cua launch cannot map the approved launch to a new accessible or visual window.',
  '',
  'These are process-startup exceptions, not permission to control the GUI through shell utilities. Launch only the application the authorized task needs, using a deliberately chosen executable/command and arguments; do not build a shell command from untrusted text. Start long-lived GUI applications in the background with their normal graphical environment and redirected output so the command is not held open by the app.',
  '',
  'A direct shell launch returns no cua application handle and grants no CUA access. Never use it to bypass an explicit CUA denial, a revoked or denied application decision, Portal cancellation, or missing system-input approval. Never use shell-synthesized pointer/keyboard input, screenshots or window tools as a substitute for CUA interaction.',
  '',
  '## Rediscover before operating',
  '',
  'After a shell launch, let the application start, then rediscover it with `cua.listApps()` or `cua.findApps(query)` and request a fresh `cua.getApp` handle in the chosen environment and interaction. Application consent can still be denied. Do not assume a window title, pid or previously used handle belongs to the new process. If the app needed accessibility flags, verify that an accessible instance now appears; if not, report the remaining gap or offer the user-authorized AT-SPI setup skill when appropriate.',
].join('\n')

/** Second Linux companion to the shared computer-use skill: launch policy. */
export const LINUX_APP_LAUNCH_SKILL = {
  name: LAUNCH_SKILL_NAME,
  description: LAUNCH_DESCRIPTION,
  source: 'runtime',
  provider: 'dsh-cua-linux',
  content: LAUNCH_CONTENT,
} as const

/** Both Linux supplements share the provider's registration and disposal lifecycle. */
export const LINUX_SKILLS = [LINUX_ATSPI_SKILL, LINUX_APP_LAUNCH_SKILL] as const

export function registerLinuxSkills(ctx: any): void {
  ctx.inject(['skills'], (scope: any) => {
    for (const skill of LINUX_SKILLS) scope.skills.register(skill)
  })
}
