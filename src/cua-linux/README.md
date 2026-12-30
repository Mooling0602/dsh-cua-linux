---
description: "Operate Linux Current Desktop applications through shared Computer Use application and window objects."
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

English | [中文](README.zh.md)

## Summary

This package installs the Linux Computer Use provider through the shared `@deepseek-ai/dsh-cua` executor. It targets only the logged-in user's **Current Desktop** and exposes the standard `cua` raw operations and `cua_run_code` program object. Application selectors returned by discovery are route-qualified: `at-spi:` selects a strict AT-SPI application, while `visual:` selects a deliberately best-effort title or app-ID locator for one user-selected output. Application access, system-input approval, observations, and native dispatch remain separate. This page describes Linux behavior; the shared package owns authorization, tool registration, logging, and the object facade.

## Table of Contents

- [Setup and configuration](#setup)
- [Interface semantics](#interface-semantics)
- [Interaction rules](#interaction-rules)
- [Model Experience](#model-experience)
- [Known Limitations and Deferred Work](#known-limitations-and-deferred-work)

<a id="setup"></a>
## Setup and configuration

The provider targets only DSH `0.4.1-alpha.1` on Linux x86_64 or aarch64 and declares `engines.dsh: ^0.4.1-alpha.1`. It keeps no compatibility layer for older DSH releases. Keep the package directory and its declared peer dependencies available to the Host. Source lives under [src](src/), native code under [native](native/), and the TypeScript build emits `lib/index.js` with declarations under `lib/types/`. Run `npx --no-install tsc -p src/cua-linux/tsconfig.json` from the repository root after resolving the declared dependencies; the Rust helper is built with `cargo build --manifest-path src/cua-linux/Cargo.toml --locked`.

The package does not ship a built helper in this source tree. Install `bin/dsh-cua-atspi` beside `lib/`; the default helper path is the sibling `bin/dsh-cua-atspi` executable. The optional indicator helper `bin/dsh-cua-ui` is looked up beside it. Set `helperPath` to the absolute path of another trusted helper if needed. The Nix driver and provider definitions still describe the former source layout and are not a working installation recipe; see [Packaging and compatibility](../../docs/compatibility.md).

Enable Computer Use on the Host and check the Agent preset. The built-in `ptc` preset exposes `cua` for `tools.cua` inside `run_code`; `standard` and `cua-mcp` expose `cua_run_code`. Minimal and Chat omit Computer Use by default. For custom presets or saved plugin lists, add this row to the preset's `config.plugins`, not to the Linux provider:

```yaml
- id: tool-cua
  name: '@deepseek-ai/dsh-tool-cua'
  config:
    exposedTool: cua_run_code
```

Choose `exposedTool: cua` for raw calls. Omitting the row or setting `disabled: true` alongside `name` removes both tools, the guidance and the shared skill for that preset. Agents without a preset receive `cua_run_code` by default.

Configure the provider through its `cua-linux` entry. All fields are optional:

```yaml
- id: cua-linux
  config:
    indicator: true
    saveScreenCaptureAuthorization: false
    screenshotTimeoutMs: 30000
```

| Field | Default | Meaning |
| --- | --- | --- |
| `indicator` | `true` | Enables the optional layer-shell indicator helper. It is best-effort feedback only; its failures never cancel or change an operation. |
| `saveScreenCaptureAuthorization` | `false` | Allows the driver to keep Portal's opaque monitor restore token in private local state for later visual captures. It does not bypass a picker or authorize input. |
| `screenshotTimeoutMs` | `30000` | Deadline for one capture, including the user's time in a picker; capped by `timeoutMs` when the channel is created. |
| `helperPath` | package `bin/dsh-cua-atspi` | Absolute path to the native helper executable. Relative paths are rejected. |
| `agentPreset` | `ptc` | A string enables the program runtime; it no longer selects a preset. `false` restricts enabled presets and agents without a preset to raw `cua`. |
| `offerSkill` | `true` | Includes the shared package's behavioral rules in the shared `computer-use` skill. Under on-demand disclosure, `false` still exposes an API-only, model-invocable and not user-invocable skill carrying Linux guidance. No Linux-specific skill is registered. |
| `progressiveDisclosure` | `true` | Uses shared on-demand guidance: with a mounted skill registry and model-visible `skill` tool, the system prompt only points to the shared `computer-use` skill, whose content carries the full API and Linux guidance (plus the packaged behavioral rules when `offerSkill` is `true`). Setting it to `false`, or making the skill unavailable in scope, restores full inline guidance. |
| `maxElements` / `maxDepth` | `2000` / `25` | Default accessibility traversal limits for one read; the shared request can raise or lower them per call. |
| `blockSystemInput` / `requireSystemInputApproval` / `approvalTimeoutMs` | shared CUA defaults: unset / `true` / `30000` | Shared controls for explicit system input. Leaving `blockSystemInput` unset allows requests; under the default approval policy the first explicit request asks for permission. Linux adds no bypass, and every supported explicit call still requires `useSystemInput: true`. |
| `simulateUserInput` | `false` | Shared setting accepted only as `false`. Setting it to `true` is rejected when the provider starts because Linux does not provide simulated-input activity tracking; it is never silently ignored. |

Other `CuaConfig` fields use the shared package's defaults and validation. The driver accepts only the Current Desktop session environment; it does not read `mode`, `virtualScreen`, or `preview` settings.

<a id="interface-semantics"></a>
## Interface semantics

### Application discovery

`cua.listApps()` returns running accessible applications and fresh Current Desktop visual locators. AT-SPI rows carry `id` and `identity` values prefixed with `at-spi:`; visual rows carry `visual:` prefixed values. Visual locators are derived from current title or app-ID hints and are not persistent process or window identity. `cua.getState().apps` comes from `listApps()`.

`cua.findApps(query)` returns the same running rows plus installed desktop entries not already represented. Every idle installed entry appears twice, once with an `at-spi:` id and once with a `visual:` id; idle rows have `identity: null` and `isRunning: false`. Queries are case-insensitive literal substring matches on display names. `""` and `null` list all candidates. A nonempty query must contain a non-whitespace character and is bounded by `maxAppMatches`; excessive matches fail instead of truncating. Discovery never launches an application or requests consent.

Treat every returned `id` as opaque and pass it unchanged. Labels, titles, application names, and icons are presentation or routing hints only. A visual id can disappear or change meaning as windows change, while an AT-SPI id names the accessible application discovered in the current session.

### Application and window selection

`cua.getApp(selector)` accepts only a route-qualified id from `listApps` or `findApps`; there is no interaction option, mode option, or unqualified selector. The `at-spi:` prefix selects the accessible application route. The `visual:` prefix selects a fresh best-effort locator route and, for capture, one user-selected output. Plain names, unknown prefixes, empty selectors, and extra options fail before consent. Do not infer a route from a label or silently switch routes after failure.

The first selection of an application in a conversation uses the shared Computer Use consent flow. The returned `App` has an `appHandle` and does not read an accessibility tree or activate a window. A running selection returns `running: true`. Selecting an idle installed entry returns a pending handle with `running: false`; after approval, the shared flow calls `launchApp` for that handle and returns it once the new target is matched. A denied, failed, timed-out, or ambiguous launch leaves no usable handle; re-observe before selecting again.

Raw `launchApp` accepts only `{ appHandle }`. The program method `app.launch()` takes no arguments and uses the route already bound to the handle. Only a still-pending handle can be launched; launching an already-running handle fails instead of starting another instance. The driver starts the approved entry in its own session and process group, waits for a fresh target of that route, and stops only that new group on failure or timeout. It never reuses an unrelated running process as launch evidence. If startup flags, environment variables, or arguments cannot be expressed by the desktop entry, a user-authorized direct shell launch is a narrow startup exception only; rediscover the application and obtain a fresh `getApp` handle before operating it.

The provider does not advertise `setInteraction`, `show`, or `window.show`, and there is no automatic route switch. Select the other route's returned id with a fresh `getApp` if it was offered. Window IDs are scoped to the selected application handle; pass them unchanged to app or window methods.

### Permission and system-input controls

Application access and system-input approval are separate. The shared executor owns consent, denial, revocation, and approval presentation; the Linux native layer checks handle generation, target identity, and authorization again before use. Application icons are display data only and never establish identity or consent.

Every supported explicit system keyboard or pointer call requires `useSystemInput: true` on that call. Omitting it or passing `false` fails before device access. Shared CUA 0.4 allows system-input requests by default (`blockSystemInput` is unset), requires approval for the first explicit request under the default `requireSystemInputApproval: true` policy, and uses the shared `approvalTimeoutMs` default of 30 seconds. If the profile disables system input, the shared schema rejects `useSystemInput: true`, and no Linux layer may bypass that refusal. AT-SPI element actions such as `invoke`, `performAction`, and `setValue` can remain usable without system input when the observed element exposes the action. Portal window screenshots are observations, not permission to inject input. See the shared [Computer Use package](https://github.com/deepseek-ai/deepseek-harness) for profile controls and consent persistence; this package adds no private grant or system-input policy.

<a id="interaction-rules"></a>
## Interaction rules

1. Call `cua.getCapabilities()` before choosing an operation. Linux advertises `activate`, `click`, `findApps`, `getActionSchema`, `getApp`, `getCapabilities`, `getState`, `invoke`, `launchApp`, `listActions`, `listApps`, `listWindows`, `mouseMove`, `performAction`, `pressKey`, `screenshot`, `sendKeyEvent`, `setValue`, and `toggleMouse`. It does not advertise `show`, `setInteraction`, `typeText`, `paste`, `scroll`, `drag`, or `selectText`; do not substitute an unlisted method or silently emulate it.
2. AT-SPI reads return a full accessibility tree with opaque element IDs from the current snapshot. Read before using an element ID; any new read or changed identity invalidates the old snapshot. `includeMenus` and `details` expand the observation, and `maxElements` and `maxDepth` override configured traversal limits for one read. `performAction` requires an exact advertised action name, `invoke` uses the default action, and `setValue` writes an editable control. A visual locator has no accessibility tree; inspect a fresh screenshot instead.
3. For AT-SPI screenshots, each request uses the XDG desktop portal's window-only ScreenCast picker. The returned image is restricted to the selected window but does not prove its AT-SPI owner, so it must not authorize coordinate input. For visual capture, the first successful request asks the user to choose one monitor/output through the Portal picker; the driver reuses that ScreenCast session and the selected output's compositor rectangle for later captures until cancellation, denial, failure, revocation, or channel exit. The image covers the whole selected output and does not prove which application or window is visible. Never select, approve, dismiss, or bypass a Portal prompt through CUA, scripts, simulated input, or another tool.
4. `saveScreenCaptureAuthorization: true` permits only the driver to persist Portal's opaque restore token through the Portal owner at `$XDG_STATE_HOME/dsh-cua-linux/screencast-restore-token` (falling back to `~/.local/state/...`). Never read, print, edit, or copy that token; it is not application-authority evidence and Portal may still prompt or revoke. A new connection checks the setting at startup; an existing connection checks it before its next request. When the driver observes that saving is off, it attempts to remove the local copy. An idle connection does not clean up immediately. Even if cleanup fails, new monitor sessions opened while saving is off neither request persistence nor use or store a token. This does not cancel an in-flight request, close an active stream or revoke the system grant. On cancellation or denial, wait for explicit user permission before trying a picker again; on timeout or another failure, explain what happened and do not automatically reopen the prompt.
5. Strict AT-SPI activation uses complete X11 EWMH authority or an advertised wlroots foreign-toplevel manager on supported Wayland desktops. It verifies an exact, unambiguous foreground target and fails closed when authority is unavailable or ambiguous; an AT-SPI `ACTIVE` state alone is not foreground proof. Visual activation freshly matches the stored title or app-ID hint, sends one backend request, and reports dispatch without proving focus. When shared 0.4 approves system input for `mouseMove` with `moveBy: true`, it may first call `activate` with the selected `windowId`; Linux then activates only that visible AT-SPI row and fails closed if it is absent or offscreen. A visual activation with `windowId` accepts only the current grant/epoch display window id. Either route requires a fresh observation before relying on an earlier tree, bounds, or frame.
6. AT-SPI system input verifies the selected application and authoritative foreground target before opening `/dev/uinput` and again before dispatch. Visual input is global best-effort `uinput`: keyboard input goes to whatever currently has focus, absolute pointer actions require a fresh selected-output frame and readable output layout, and none is guaranteed to remain inside the hinted application. Coordinates are window points: the shared Host resolves screenshot pixels or `normalized: true` ratios into window points and strips `normalized` before native dispatch. The retired `relative` coordinate flag is not part of the 0.4 API. `mouseMove` with `moveBy: true` instead sends signed 32-bit `[dx, dy]` for one selected window through a dedicated relative pointer uinput device. It needs no screenshot, accessibility tree, or output layout; AT-SPI requires the selected window to be the verified foreground target, while visual requires the current display window id bound to that grant and epoch. `systemPointerMoved` is true only when the requested delta is nonzero; it reports requested motion, not the final pointer position. Supported modifiers are `ctrl` (or `control`), `alt`, `shift`, and `super`; pointer buttons are `left`, `right`, and `middle`. Held keys or buttons are owned by the native connection until matching up events; send them promptly and never replay uncertain input.
7. `typeText` is not advertised because the shared `typeText` operation has no per-call `useSystemInput` flag, while Current Desktop input requires it. Use AT-SPI `setValue` for editable controls. `paste` is not implemented; `scroll`, `drag`, and `selectText` are not advertised. `simulateUserInput: true` is rejected when the provider starts because Linux does not simulate user activity. Prefer observed accessibility actions where available. Treat `dispatched` as dispatch evidence, not confirmation of the intended effect.
8. No Linux skill is registered. Shared CUA decides whether to deliver the API reference, Linux AT-SPI setup procedure and launch policy inline or through the shared `computer-use` skill, as described under [Model Experience](#model-experience). A user-authorized direct shell launch is allowed only for startup options that CUA cannot express; it does not bypass application consent, Portal prompts, or system-input approval, and the resulting application must be rediscovered and selected again.

<a id="model-experience"></a>
## Model Experience

### Native application operations

#### What the model sees

Raw calls use the shared `{ method, params }` shape. Discovery rows contain route-qualified ids, display names, `identity`, and `isRunning`; `getApp` accepts only that id and returns an `appHandle`; window and element operations use the corresponding returned IDs. Program calls receive the shared `cua` object through `cua_run_code`: `await cua.getApp(id)`, then methods on the returned `App` and `Window` objects. Linux adds no `setInteraction` method, no mode option, and no Linux-specific tool or skill.

With the default `progressiveDisclosure: true`, a mounted skill registry and a model-visible `skill` tool, shared CUA replaces the full API and platform guidance in the system prompt with a short instruction to load the shared `computer-use` skill. Linux supplies the full guidance to that skill and adds no separate skill. With `offerSkill: true` the shared provider combines it with the packaged behavioral rules; with `offerSkill: false` the skill remains model-invocable but not user-invocable and carries only the API and Linux guidance. When `progressiveDisclosure` is `false` or the shared skill cannot be disclosed in scope, the complete guidance is inlined instead.

The provider does not advertise the shared `heldInputState` capability. Consequently shared 0.4 neither adds the optional held-input reminder nor exposes held-input status or release methods for Linux programs. Held keys and buttons are still owned by the native connection: send a matching up event promptly and never replay uncertain input. The native connection releases synthetic state it owns when that connection closes; do not rely on program failure or cancellation to release an explicit down. You can display observations with `inspect(...values)`.

#### Token effect

Process returned accessibility trees and screenshots in memory. In a CUA program, call `inspect(...values)` with the text or images you need to display. Screenshot pixels are admitted to attachments by the shared executor and returned as image content; the native helper's base64 payload is not repeated in model text. Raw and program calls share the same provider observations and input policy. With on-demand disclosure, the long API and Linux guidance stays out of the initial system prompt until the shared skill is loaded.

#### KV Cache effect

Inspected results append to model history. Retaining an `App`, `Window`, or returned observation in a program preserves the existing prompt prefix. A fresh accessibility read replaces the current snapshot, and visual locators can change as windows change; re-observe rather than reusing stale IDs or frames.

<a id="known-limitations-and-deferred-work"></a>
## Known Limitations and Deferred Work

- The provider supports only the logged-in Current Desktop. It never creates a private compositor, alternate desktop, virtual screen, or fallback session. `mode`, `virtualScreen`, and `preview` settings are not accepted.
- AT-SPI depends on a reachable accessibility registry and a toolkit that exposes its tree. The driver does not enable AT-SPI by itself. Follow the shared guidance after the user authorizes diagnosis and setup, whether it is loaded from `computer-use` or inlined; never treat a missing bus as permission to switch routes.
- Current Desktop visual access is deliberately coarse. Locators depend on title or app-ID hints and are not verified process or window identity. One selected output is observed; the driver does not prove which application owns it. Full workspace, output-mapping, occlusion, and mediation guarantees remain future work tracked in the [Desktop support roadmap](../../docs/roadmap.md).
- System input requires explicit per-call `useSystemInput: true`, a supported desktop backend, and operating-user access to `/dev/uinput`. Shared 0.4 allows requests by default and applies its approval policy; `simulateUserInput: true` is rejected. AT-SPI foreground verification is limited to complete X11 EWMH or advertised wlroots protocols; other compositors fail closed. Visual system input is global and may reach another focused application. Relative `moveBy` is also global best-effort: it requires no screenshot or layout, and its `systemPointerMoved` result does not prove that the pointer reached a particular position or window.
- The provider does not opt into shared held-input state, so there is no held-input reminder or held-input status/release API. Explicit downs remain owned by the native connection until matching up events or connection disposal; do not assume program failure automatically releases them.
- `typeText`, `paste`, `scroll`, `drag`, `selectText`, `show`, `window.show`, and `setInteraction` are not advertised. Use supported AT-SPI element actions or the explicit press and pointer primitives instead; never emulate a missing method through shell input.
- Portal must provide a usable ScreenCast picker for screenshots. The driver does not silently substitute another capture backend. Restore-token persistence is optional and never guarantees that Portal will skip a prompt.
- The repository's Nix packaging definitions still reference the former source layout and are not a verified installation path for this source tree. Offline unit, fixture, and controlled Host tests do not establish real desktop, Portal, or hardware input behavior.

<a id="dev-note"></a>
### Dev Note

None.
