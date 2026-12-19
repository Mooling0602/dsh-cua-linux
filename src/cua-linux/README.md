---
description: "Choose an environment and interaction, configure the Linux provider and operate applications through Computer Use."
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

English · [简体中文](README.zh.md)

This reference describes the Linux options and behavior of `cua` and `cua_run_code` for the DSH version declared in [package.json](package.json). For a first task, see [Getting started](../../README.md#getting-started). For Desktop integration, see [Packaging and compatibility](../../docs/compatibility.md).

## Choose an interaction

Choose `mode` and `interaction` independently. The mode names an execution environment, not a monitor or workspace. Prefer AT-SPI when you need to identify an application or act on a specific control.

| `mode` | `interaction` | Target and observation | Input scope |
| --- | --- | --- | --- |
| `current` | `at-spi` | Accessible application and tree. Portal captures a window chosen by the user, without attesting ownership. | Element actions and foreground-checked system keys. No coordinate pointer input. |
| `current` | `visual` | Best-effort lookup by title or app ID. The image shows **one entire user-selected output**, not the named window. | Global system input. Keys go to whatever is focused and clicks may reach other apps. |
| `virtual` | `at-spi` | Accessible application on the private bus, with private window capture. | Element actions and private keyboard and pointer. |
| `virtual` | `visual` | Verified private process and window, including apps without an accessibility tree. | Private keyboard and pointer. No synthetic elements. |

Check `cua.getCapabilities()` before acting. The advertised methods, keyboard scopes, accessibility, `screenRecording` and system-input flags describe available facilities, not consent or support for every target. Stop if `sessionLocked` is true; if unknown, verify an unlocked session first. Never change environment or use weaker interaction automatically after failure.

## Configuration

Set these fields under `config` in the `cua-linux` row. The example shows the Linux-specific defaults.

```yaml
config:
  indicator: true
  preview: true
  saveScreenCaptureAuthorization: false
  virtualScreen:
    width: 1280
    height: 720
```

| Field | Effect and limits |
| --- | --- |
| `virtualScreen.width`, `virtualScreen.height` | Output pixels. Each must be an integer from 1 to 16384, with at most 40,000,000 pixels in total. These are the only private-screen options. |
| `preview` | Shows an ordinary resizable host window. It requests floating placement on first map; the host compositor decides. |
| `indicator` | Enables optional [visual feedback](#visual-feedback). Turning it off does not disable input. |
| `saveScreenCaptureAuthorization` | **Preferences → Save screen capture authorization** in builds with the Linux settings UI. Controls [Portal reuse](#portal-authorization), not application or input approval. |
| `helperPath` | Defaults to the packaged `../bin/dsh-cua-atspi` relative to the compiled entry point. An override must be an absolute path to a matching driver. |
| `screenshotTimeoutMs` | Defaults to `30000`, capped by `timeoutMs`. Includes the time the user spends choosing a source. |

Shared CUA fields retain their meaning. `approvalTimeoutMs` controls approval questions, not native operations. `screenshotTarget` controls delivered image limits; it does not change the desktop's logical size. Tool presentation and skills are described under [Model experience](#model-experience).

## Discovery, consent and launch

`cua.listApps()` and `cua.getState().apps` list observable running targets. Strict instances appear once per process and environment, with a process-lifetime `id` shared across bindings. Current Desktop visual rows use the raw title or, if empty, the app ID. Their `id` is a temporary locator, not a PID or persistent window identifier. Names have no screen or interaction suffix.

`cua.findApps(query)` also includes installed entries not already represented by a matching running executable or name. Pass `null` or an empty string for all entries. Idle entries have `isRunning: false` and `identity: null`. Use the returned `id` unchanged; where applicable, disambiguate using the returned `identity` or PID string. A unique raw title or app ID can also select a Current Desktop visual locator. An icon is only a display hint.

| Program call | Raw method and required `params` |
| --- | --- |
| `cua.getApp(selector, { mode, interaction })` | `getApp` → `{ selector, mode, interaction }` |
| `app.launch({ mode, interaction })` | `launchApp` → `{ appHandle, mode, interaction }` |
| `app.setInteraction(interaction)` | `setInteraction` → `{ appHandle, interaction }` |

Missing, invalid or extra selection options fail before consent or launch. A running match only in another environment yields `APP_MODE_MISMATCH`; multiple matches yield `AMBIGUOUS_APP`; a missing binding yields `INTERACTION_UNAVAILABLE`.

`getApp` requests application access through DSH. Linux marks application grants `persistable: false`; do not rely on a remembered allow across connections. Selection does not read a tree, activate a window, choose a display or approve system input. After denial or revocation stop using the app. Obtain explicit permission before asking again and discard affected handles.

If only a stopped installed entry matches, consent normally completes launch inside `getApp` and returns the same handle, now running. Current Desktop launch needs an accessibility registry or visual backend matching the requested interaction. A launcher that hands off to another process group or fails to expose a fresh target within 25 seconds can leave no usable handle. Explicit `launchApp` is only for still-pending handles in their original environment; it may change the interaction before launch but cannot start another instance.

Read `linux-app-launch` before launching. If startup flags or environment variables cannot be supplied through CUA, a user-authorized shell launch is a Linux exception. It gives no handle: rediscover the app and request access before operating it. Never use that route to bypass a refusal.

### Switching interactions

On the Virtual Screen, both bindings must uniquely identify the same live process. Switching returns `{ interaction, changed }` without relaunching. After `changed: true`, call `app.getWindows()` again and discard old window objects, element IDs, snapshots, images and coordinates. Switching back does not restore them. Failure preserves the previous preference.

On the Current Desktop, use a separate `getApp` in either direction. In-place changes return `INTERACTION_UNAVAILABLE` because the visual locator has no verified process identity. Repeating the current choice returns `changed: false`; for a visual locator that is not a liveness check.

## Windows and accessible actions

Use `app.getWindows()` (raw `listWindows`), then `app.getWindow(windowId)` with the opaque ID. Selecting a window does not take focus. Native Wayland accessibility bounds can be window-local. For Current Desktop visual access the sole observation window has placeholder bounds until a successful capture; `getState` describes the observation surface rather than returning a tree.

| Operation | Contract |
| --- | --- |
| `window.getAccessibilityTree()` (raw `getState`) | Full numbered AT-SPI tree; `showDiff` is ignored. `includeMenus` and `details` expand the result. `maxElements` defaults to 2000 (maximum 10000); `maxDepth` defaults to 25 (maximum 100). A new read invalidates older IDs. |
| `listActions`, `getActionSchema`, `performAction` | Use exact advertised labels from the current tree. Linux actions take no extra argument. Visual-only targets return `UNSUPPORTED_OPERATION` for element actions. |
| `invoke`, `setValue`, `click` | Prefer `invoke` for the default action. It can choose a sole unnamed button action but never guesses among several. Use `setValue` on editable controls or `click` with a current element ID. These accessibility actions need no system input. |
| `app.activate()` | Current Desktop only. Explain the focus change first. AT-SPI checks the foreground window and reports `dispatched: false` if already active. Visual lookup requests activation of a unique match or uniquely active candidate and returns `foregroundChanged: null`. Verify it with a fresh image. |

Activation and Current Desktop visual discovery require EWMH in a complete X11 session, or one `zwlr_foreign_toplevel_manager_v1` and one `wl_seat` on Wayland. XWayland, the AT-SPI `ACTIVE` state and a working Portal are not substitutes. There is no dedicated GNOME Shell or KWin adapter. Background restore (`show`), clipboard `paste`, `selectText`, `scroll` and `drag` are not provided. Do not substitute typing for a clipboard request.

If AT-SPI appears unavailable, explain the accessible option before proposing visual access. Read `linux-at-spi-setup` before helping with checks, enabling or restoring it. DSH does not enable accessibility. Changing the setting requires permission, may persist and lets local assistive clients read supported trees. Diagnose session-specific failures within scope; obtain separate approval for installations, privilege changes and restarts.

## Screenshots and coordinates

`window.getScreenshot()` (raw `screenshot`) returns an attachment. Use the delivered image's pixel dimensions, not the native bounds. Relative coordinates are integer thousandths from 0 to 999. A window move, resize, replacement or interaction change invalidates previous positioning evidence.

- **Virtual Screen:** capture comes directly from the private compositor. Take a fresh screenshot of the selected window before coordinate input. A stale or missing frame requires a new observation, not a blind retry.
- **Current Desktop visual:** `click` and `mouseMove` map a fresh output-local screenshot through the current layout. They fail before dispatch without a readable X11 root layout or Wayland output manager. `toggleMouse` operates at the current pointer position.

### Portal authorization

Explain which app, window or output is involved and why. The user alone selects, approves or cancels the picker. Never operate permission dialogs with CUA or scripts. Current Desktop AT-SPI uses a new window-only picker on each request. Visual capture opens a monitor-only session and reuses that output for the connection until failure, cancellation, revocation or disconnect.

With `saveScreenCaptureAuthorization` enabled, the driver asks Portal to persist the monitor selection. Portal may require selection again or revoke it. Only the driver handles the opaque token at `$XDG_STATE_HOME/dsh-cua-linux/screencast-restore-token` (fallback `~/.local/state/dsh-cua-linux/screencast-restore-token`). Never read, print, edit or copy it. A private lock serializes token restoration and replacement across driver processes; waiting counts against the screenshot deadline, and an unavailable lock or state directory fails the capture. Cancellation or denial during restoration discards the stale token. Disabling the option attempts to remove the local token at helper startup, not the system-wide grant; removal can fail if storage is inaccessible or another process holds the lock. Window capture never uses it.

Cancellation returns `SCREENSHOT_CANCELLED`, denial `PERMISSION_DENIED` and missing backend support `UNSUPPORTED_OPERATION`. Do not reopen the picker automatically after an error or timeout. Wait for explicit permission after cancellation or denial.

## Keyboard and pointer input

Current Desktop system input requires the user to enable requests (off by default), any required session approval, a supported backend, OS access to `/dev/uinput` and **`useSystemInput: true` on every supported call**. Turning requests off blocks them even after approval. AT-SPI checks foreground ownership before opening the device and again before dispatch, not continuously. Visual input has no such guard.

`pressKey` and `sendKeyEvent` accept printable US-ASCII and named keys with modifiers. The shared `typeText` interface has no system-input flag, so it cannot type on the Current Desktop. On the Virtual Screen omit `useSystemInput`; its private seat accepts Unicode `typeText`. Release held keys and buttons with matching up events even after cancellation.

### Visual feedback

With `indicator` enabled, a compatible Wayland layer-shell host can show a marker for Current Desktop visual pointer moves and a ripple for clicks. There is no verified app rectangle to outline. With `preview` also enabled, Virtual Screen visual clicks show a blue dot and ripple for about 900 ms in the host preview only, not in private screenshots. AT-SPI actions do not trigger that effect.

`dispatched: true` means the action was sent, not that the app responded. Inspect fresh state before relying on the result. If an action may have been dispatched, do not replay it after an error, cancellation or timeout.

## Model experience

`agentPreset` defaults to `ptc`. A matching composed preset receives raw `cua`; other presets use the standalone `cua_run_code` tool. Setting `agentPreset: false` selects raw calls directly. With a skill registry, `offerSkill: true` registers `computer-use` and both Linux supplements until unload. With `offerSkill: false` the Linux procedures appear inline instead.

In a program, inspect only the values needed for the next decision. For example, this lists candidates without selecting or launching one:

```ts
const caps = await cua.getCapabilities()
inspect(caps)
if (caps.sessionLocked === false) inspect(await cua.findApps('Calculator'))
```

Guidance and schemas contribute to the prompt prefix; changing them can invalidate prefix caching. Loading a skill adds its instructions. Retained objects stay in program memory; `inspect(...)` adds text or images to the conversation. Large trees and screenshots can increase token use.
