/** Linux platform guidance composed with the shared Computer Use instructions. */
import { COMMON_GUIDANCE, PLATFORM_INPUT_NOTES } from '@deepseek-ai/dsh-cua/guidance'

/** Linux operation levels, route-qualified selectors, and native constraints. */
export const PLATFORM_GUIDANCE = 'Linux: this provider targets only the Current Desktop. Application selectors returned by listApps and findApps are provider-issued ids with an at-spi: or visual: prefix. Pass an id unchanged to cua.getApp; the prefix selects the route. at-spi uses accessible applications and window-scoped element actions. visual is a deliberately best-effort title/app-ID locator and one user-selected output, not a verified application window. The Host resolves screenshot pixels or normalized integer ratios into window points before dispatch. Visual absolute pointer input requires a fresh selected-output screenshot and readable layout; relative mouseMove with moveBy: true requires neither. Input methods accept ctrl (or control), alt, shift, and super; clicks accept left, right, and middle.'

const ATSPI_SETUP_GUIDANCE = [
  'If a Current Desktop task needs dependable element-level or background control and no accessible application is listed, do not silently choose the weaker visual route. Tell the user AT-SPI may be available after diagnosis and ask to check it. Enabling AT-SPI lets local assistive tools read supported applications’ accessibility trees, including this agent while enabled; it may persist and does not authorize DSH application access, Portal screen sharing, or system input. Respect refusal or an explicit choice of visual.',
  'After authorization, check the logged-in user’s graphical session, not a root or private session bus. Run `gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Get org.a11y.Status IsEnabled`. If it is false, request the address with `gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress` and set the property with `gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled \'<true>\'`, then repeat the check and rediscover applications. If the service is unknown or fails, diagnose at-spi2-core/org.a11y.Bus activation in that same session, inspect `GTK_A11Y`, `NO_AT_BRIDGE`, and stale `AT_SPI_BUS_ADDRESS`, and adapt for distribution and NixOS layouts. Obtain separate permission before installing packages, elevating privileges, changing system settings, or restarting the desktop. Restore a previously disabled setting when done. Enabling the bus does not guarantee an application exposes a tree.',
].join('\n\n')

const LAUNCH_GUIDANCE = 'Prefer cua.getApp(id) for a discovered installed entry whose normal startup fits. After consent, the shared flow launches an idle entry on the Current Desktop and waits for a fresh target of the selected route; a returned pending handle is normally already running. app.launch() takes no options and only transitions a still-pending handle for its selection; it never starts another instance of a running app. When startup options cua cannot supply are necessary, such as accessibility flags, environment variables, arguments, or a working directory, a user-authorized direct shell launch is a narrow startup exception on Linux: run it in the background with redirected output in the normal graphical session. It returns no handle and grants no access; never use it to bypass an application denial, Portal cancellation, or system-input refusal, never synthesize GUI input through shell tools, and rediscover the app and obtain a fresh getApp handle before operating it.'

const PORTAL_GUIDANCE = 'Current Desktop at-spi screenshots use the XDG desktop portal window-only ScreenCast picker on every request. Current Desktop visual screenshots ask the user once per driver connection to choose one monitor/output; that output is the whole observed surface and does not prove which window or application is visible. Tell the user which application, title or app-ID hint, display, and purpose are involved, and let the user approve or cancel the picker. Never select, approve, dismiss, or bypass a prompt through CUA, scripts, simulated input, or another tool. screenRecording means at least one capture source is available, not necessarily single-window capture or prior consent. After cancellation or denial, wait for explicit user permission before trying again; on timeout or another failure, explain what happened and do not automatically reopen the prompt. With `saveScreenCaptureAuthorization` enabled, the driver alone may persist Portal’s opaque restore token in the private user state file `$XDG_STATE_HOME/dsh-cua-linux/screencast-restore-token` (falling back to `~/.local/state/...`) so later connections may avoid a picker; Portal can still prompt or revoke. The option defaults off; an existing connection applies changes on its next request. Disabling saving stops future token use and attempts local cleanup; it does not end an active stream or revoke the system grant. Never read, print, edit, or copy the token or treat it as window ownership proof.'

const FOCUS_GUIDANCE = 'On the Current Desktop, app.activate() through an at-spi selector uses EWMH in complete X11 sessions or an advertised wlroots foreign-toplevel manager on supported Wayland desktops. It requires an authoritative foreground state and returns dispatched false when the app is already foreground; it fails closed on ambiguity or unsupported authority. An AT-SPI ACTIVE state is not foreground proof. Visual activation freshly matches the stored title/app-ID hint, sends one backend request, and reports dispatched true with foregroundChanged null without proving focus; observe again. at-spi keyboard input needs that verified foreground target and explicit useSystemInput true. Visual keyboard input is global uinput sent to whatever is focused; visual pointer input uses a fresh selected-output frame and a readable global output layout, cannot be confined to the hinted app, and requires explicit system-input permission.'

const methodDetails = new Map<string, string>([
  ['cua.listApps', 'Linux lists current accessible applications with at-spi: ids and fresh best-effort visual window locators with visual: ids. Visual ids depend on title or app-ID hints and are not stable process identity.'],
  ['cua.findApps', 'Linux searches running entries plus installed desktop entries. Each installed idle entry is returned under both at-spi: and visual: ids; names are raw display names and idle rows have identity: null.'],
  ['cua.getApp', 'Pass a route-qualified id returned by listApps or findApps unchanged. The at-spi: prefix selects an accessible process; the visual: prefix selects a fresh window locator and one selected output. Plain names, unknown ids, and extra options are rejected before consent. After consent, an idle installed entry is launched on the Current Desktop for that route. Never silently switch routes after refusal, ambiguity, or failure.'],
  ['cua.launchApp', 'Linux uses the route already bound to appHandle. Only a still-pending handle can be launched; normal getApp already launches idle entries after approval.'],
  ['app.launch', 'Linux launch takes no options and uses the route recorded by getApp. Only a still-pending handle can be launched; an already-running handle cannot be relaunched.'],
  ['app.show', 'Linux does not advertise show and cannot restore an application window in the background. Do not substitute activate for a background restore.'],
  ['window.show', 'Linux does not advertise window.show and cannot restore a selected window in the background.'],
  ['app.activate', FOCUS_GUIDANCE],
  ['getAccessibilityTree', 'Linux reads an AT-SPI full numbered tree and does not apply showDiff; includeMenus, details, maxElements, and maxDepth are supported up to 10000 elements and depth 100. A fresh read invalidates element ids from older snapshots. A visual handle has no accessibility tree; getState only explains the display observation, so inspect its screenshot instead.'],
  ['getScreenshot', PORTAL_GUIDANCE],
  ['click', 'Prefer an AT-SPI element action. Without useSystemInput, an element id click uses the accessibility action. Every system pointer click requires useSystemInput: true, a fresh selected-output screenshot and readable layout on visual, and is global there rather than application-confined. On visual, normalized coordinates still need that screenshot. An at-spi Portal window screenshot cannot authorize coordinate input.'],
  ['mouseMove', 'Requires explicit useSystemInput true. Absolute movement on visual requires a fresh selected-output screenshot and readable output layout; at-spi Portal captures provide no pointer coordinate authority here. With moveBy: true, pass signed 32-bit [dx, dy] for one selected window: no screenshot, tree, or output layout is required, and systemPointerMoved reports requested nonzero relative motion rather than the final position. Visual moveBy requires that grant and epoch’s current display window id; at-spi requires the selected window to be the verified foreground target. Relative motion is still global best-effort uinput and is not confined to the hinted application.'],
  ['toggleMouse', 'Requires explicit useSystemInput true and acts at the current system pointer; on visual this is global and not application-confined. at-spi pointer injection without a verified frame is unavailable.'],
  ['pressKey', 'Requires explicit useSystemInput true. at-spi also requires the verified foreground target; visual keyboard input goes to current focus without per-app confinement.'],
  ['sendKeyEvent', 'Requires explicit useSystemInput true for both down and up. Explicit downs stay held across calls until released; use the same route and window for down and up and never replay uncertain input.'],
  ['typeText', 'Linux does not advertise typeText: shared typeText has no system-input flag, while Current Desktop input requires explicit useSystemInput true. Use AT-SPI setValue for editable controls.'],
  ['paste', 'Linux does not advertise paste; do not substitute typeText.'],
  ['scroll', 'Linux does not advertise scroll; use an observed accessibility action when available.'],
  ['drag', 'Linux does not advertise drag; use an observed accessibility action when available.'],
  ['selectText', 'Linux does not advertise selectText.'],
])

const disabledInputNotes = 'System input is disabled in this profile: do not pass useSystemInput: true; the shared schema rejects it. AT-SPI element actions such as invoke, setValue, and performAction remain usable. Visual selection and screenshots remain available, but keyboard, pointer movement, clicks, and mouse buttons cannot be dispatched.'
const enabledInputNotes = 'Current Desktop keyboard and pointer actions require explicit useSystemInput: true on every supported call, a supported desktop backend, and user-enabled system input. at-spi input additionally requires the exact verified foreground target. Visual input is deliberately global best-effort uinput: keyboard goes to current focus; absolute pointer movement and clicking need a fresh selected-output screenshot plus a readable output layout, while relative moveBy needs neither and still requires the current display window id for its grant and epoch; none is guaranteed to remain inside the hinted application. An explicit down stays held until a matching up; release synthetic state promptly and never replay uncertain input.'

const interfaceAdvice = {
  raw: 'This is the raw cua operation interface: send one documented method and its parameters. Discovery, reads, and screenshots never authorize input. If a method is absent from getCapabilities().methods, do not attempt it.',
  standalone: 'This is the cua_run_code program interface: use the shared cua object inside the program, keep one in-flight operation awaited at a time, and call inspect(...) to display the observations you need. A dispatched action is not proof of success; re-read state before further input.',
} as const

/**
 * Build Linux policy and platform details for the shared CUA executor.
 * Shared installCua adds common limits and the system-input wrapper appropriate
 * to this connection, then delivers this guidance inline or through the shared
 * computer-use skill according to its progressive-disclosure contract. This
 * function does not duplicate that wrapper, skill or disclosure policy.
 * @param kind - Program environment receiving the instructions.
 * @param systemInput - Whether explicit system input is available in this profile.
 * @returns Full model-facing instructions for the configured Linux operations.
 */
export function linuxGuidance(kind: 'raw' | 'standalone', systemInput: boolean): string {
  const inputNotes = systemInput ? enabledInputNotes : disabledInputNotes
  const catalog = COMMON_GUIDANCE.replace(
    /^CuaAppInfo = .*$/m,
    "$& Linux ids are route-qualified: at-spi: selects an accessible application; visual: selects a best-effort window locator. Copy a returned id unchanged; neither interaction nor any other option is accepted by getApp.",
  ).replace(
    /^- cua\.getApp\(selector: string\).*$/m,
    "- cua.getApp(selector: string) -> App — pass an id returned by listApps or findApps unchanged; no options are accepted. The at-spi: id selects an accessible process and the visual: id selects a best-effort window locator with one selected output. Consent is required before any launch. When the selected id is an idle installed entry, successful consent starts it on the Current Desktop through the route encoded in that id and returns it once a matching fresh target appears. Normally the returned App is already running; denial, failure, or timeout leaves no usable handle.",
  ).replace(
    /^- app\.launch\(\).*$/m,
    "- app.launch() -> ActionResult — Linux takes no options and uses the route recorded by getApp. Only a still-pending handle can be launched. In the normal getApp flow, an approved pending launch has already completed; use app.getWindows() instead of launching again. Startup flags or environment that cua cannot supply may use a user-authorized direct shell launch on Linux, followed by fresh discovery and consent.",
  ).replace(/^- ([\w.]+)\(.*$/gm, (entry, method: string) => {
    const detail = methodDetails.get(method)
    return detail === undefined ? entry : `${entry} ${detail}`
  }).replace(PLATFORM_INPUT_NOTES, `${inputNotes}\n`)
  return `${PLATFORM_GUIDANCE}\n\n${catalog}\n\n${ATSPI_SETUP_GUIDANCE}\n\n${LAUNCH_GUIDANCE}\n\n${interfaceAdvice[kind]}`
}

/** Linux operation instructions with system input requests blocked. */
export const GUIDANCE = linuxGuidance('raw', false)

/** Linux standalone program instructions with system input requests blocked. */
export const PROGRAM_GUIDANCE = linuxGuidance('standalone', false)
