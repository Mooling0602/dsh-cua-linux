/** Supplemental Linux skill for offering and performing user-authorized AT-SPI setup. */

export const ATSPI_SETUP_SKILL_NAME = 'linux-at-spi-setup'

/** Commands used by the skill, and by guidance only when skills are disabled. */
export const ATSPI_SETUP_PROCEDURE = [
  "Use the logged-in user's graphical session, never `sudo`, a private session bus or the Virtual Screen. `at-spi2-core` and GLib's `gdbus` must be installed; do not install packages or elevate privileges without separate explicit permission. Check the current value first:",
  '```sh',
  'gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Get org.a11y.Status IsEnabled',
  '```',
  "If it returns false and the user has authorized enabling accessibility, request the address so the bus starts on demand, then set the value:",
  '```sh',
  "gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>'",
  'gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress',
  '```',
  'Repeat the Get check and probe `cua.getCapabilities()` and `cua.findApps()` again. A bus address alone does not prove the registry or an application bridge is running. Some applications need the user to restart them with agreement. To restore a setting the user previously disabled, set it back to false in the same logged-in graphical session. Enabling AT-SPI grants neither DSH application access, Portal sharing, nor system input permission.',
].join('\n')

const SKILL_DESCRIPTION = 'MUST read on Linux before choosing Current Desktop visual just because AT-SPI is unavailable or no accessible app is listed, and before telling the user accessibility cannot be enabled. Explains how to offer user-authorized shell-assisted AT-SPI setup, its privacy and persistence effects, and how to check, enable and restore it.'

const CONTENT = [
  '# Enabling AT-SPI accessibility on Linux',
  '',
  'Read this when a Current Desktop task would benefit from accessibility trees or element actions but no accessible application appears, or before settling on the weaker Current Desktop visual interaction just because AT-SPI seems unavailable. This skill supplements the shared `computer-use` skill; it does not authorize changing any setting by itself.',
  '',
  '## Offer the stronger interaction first',
  '',
  'For Current Desktop tasks needing dependable element-level or background control, AT-SPI is generally the stronger choice: it exposes app-identified windows, live accessibility trees and element-targeted actions. Current Desktop visual is deliberately best-effort. It locates windows only by title or app ID, treats one user-selected display output as the whole observation surface, does not verify application ownership, and cannot confine input to an application.',
  '',
  'Do not silently make Current Desktop visual the default or imply that it is equivalent to AT-SPI. When AT-SPI appears unavailable or the requested app is missing from accessible discovery, proactively tell the user that you can check accessibility and, with their authorization, enable AT-SPI from their logged-in shell. Explain the scope in plain words:',
  '',
  "- Enabling AT-SPI lets local assistive tools read supported applications' accessibility trees, including this agent while the setting is on, and the setting may persist beyond this task.",
  "- It does not approve any DSH application, choose or share a screen in the Portal, or grant system input permission.",
  '- Some applications or desktops still may not expose an accessibility tree, and some applications may need the user to restart them before their tree appears.',
  '',
  'Offer to check and enable it, then wait for the user to authorize that assistance. Respect a refusal or an explicit choice of visual. Do not toggle the setting silently, do not switch interactions automatically after a failed operation, and do not repeatedly press the offer after the user declines.',
  '',
  '## Check and enable it with the user',
  '',
  ATSPI_SETUP_PROCEDURE,
  '',
  'If the check already reports true, do not write the setting again. Investigate with the user whether the target application exposes its accessibility bridge: enabled AT-SPI does not guarantee that an application exposes a tree.',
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

/** Register the Linux supplement under the provider's lifecycle. */
export function registerLinuxAtspiSkill(ctx: any): void {
  ctx.inject(['skills'], (scope: any) => {
    scope.skills.register(LINUX_ATSPI_SKILL)
  })
}
