---
description: "Discover Linux applications and operate them on the Current Desktop or an isolated Virtual Screen with explicit environment and interaction choices."
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

English | [中文](README.zh.md)

## Summary

`@mooling0602/dsh-cua-linux` is a downstream Linux provider for DeepSeek Harness Desktop Computer Use, targeting shared package version `0.3.0-rc.3`. It connects the shared `cua` tool and `cua_run_code` object API to a Rust native driver. The provider distinguishes the user's **Current Desktop** from an isolated **Virtual Screen**, and AT-SPI accessibility interaction from visual interaction. Current Desktop visual access is deliberately coarse and best-effort: it locates windows by title or app ID without process identity, captures one user-selected output, and sends separately authorized global system input through `uinput`. Visual access on the Virtual Screen retains verified private-window interaction. This page describes the Linux-specific semantics and limits; see the repository [user guide](../../README.md) and [maintenance notes](../../CONTEXT.md) for packaging and daily use.

The provider is currently a source package intended for packaging and development, not a standalone plugin that can be installed into an official Desktop build. Distribution packaging is still being migrated from `rc.2`; see [Development notes](#dev-note).

## Table of Contents

- [Setup and configuration](#setup)
- [Interface semantics](#interface-semantics)
- [Permission model](#permissions)
- [Interaction rules](#interaction-rules)
- [Implementation overview](#implementation)
- [Model experience](#model-experience)
- [Known limitations and deferred work](#known-limitations-and-deferred-work)
- [Related documentation](#related-documentation)

<a id="setup"></a>
## Setup and configuration

The provider targets Linux `x86_64` and `aarch64`. It composes with the `rc.3` shared CUA implementation and requires writable registration objects there to add the Linux-specific options; it does not modify shared package files. The repository alone is not the Desktop distribution: the packaging project must supply the helper binaries, runtime libraries and environment for the selected target.

Each Agent, and each permission-status query, receives its own short-lived Rust helper process. The plugin starts the helper and sends one versioned `hello` configuration line over stdin before handing the connection to the shared `NativeClient`. The native helper is not a system-wide daemon. A runtime wrapper must provide the libraries and data used by AT-SPI, Portal capture, PipeWire/GStreamer, `libxkbcommon`, private headless Sway and `grim`; source-only setups must also satisfy the build requirements described in [CONTEXT](../../CONTEXT.md).

Set provider fields in the `cua-linux` row's `config`, alongside inherited shared CUA fields. The following are the Linux-specific fields:

```yaml
config:
  indicator: true
  preview: true
  virtualScreen:
    width: 1280
    height: 720
```

| Field | Default | Meaning |
| --- | --- | --- |
| `helperPath` | packaged `../bin/dsh-cua-atspi` | Absolute path to a matching driver binary; a relative override is rejected before startup. The plugin and driver must use the same `hello` and request contract. |
| `screenshotTimeoutMs` | `30000` | Deadline for one screenshot request, including time spent in the Current Desktop Portal picker. The effective value is capped by `timeoutMs`. |
| `indicator` | `true` | Allows the optional desktop indicator process and its layer-shell surface. Failure to display it does not cancel application operations. |
| `preview` | `true` | Allows the optional Virtual Screen preview process and its ordinary toplevel surface. Failure to display it does not cancel the private session. |
| `virtualScreen.width`, `virtualScreen.height` | `1280`, `720` | Private output size in pixels. Each value is an integer from 1 to 16384 and their product may not exceed 40,000,000. |

Inherited shared fields such as `agentPreset`, `offerSkill`, `approvalTimeoutMs`, operation deadlines, response limits and screenshot sizing keep their `rc.3` meaning. When a skill registry is mounted, `offerSkill` registers the shared `computer-use` skill and this provider's supplementary `linux-at-spi-setup` skill; both are withdrawn when the provider unloads. With `offerSkill: false` neither is registered, and Linux guidance retains the AT-SPI setup procedure inline. `agentPreset: 'ptc'` exposes `cua_run_code`, while other presets or `false` govern how the raw `cua` tool is presented. Setting `helperPath` or other shared fields does not change the Linux environment or interaction defaults: those remain mandatory choices on selection.

<a id="interface-semantics"></a>
## Interface semantics

### Application discovery

`cua.listApps()` lists observable running AT-SPI and Virtual Screen visual instances once per process environment, alongside fresh Current Desktop visual window locators. Strict process instances use a process-lifetime `id` shared by their bindings; a Current Desktop visual row is named by its raw window title (or app ID when no title exists) and its `id` is only a locator for that title/app ID pair. It carries no PID, start time, geometry or persistent window identity. Names are raw display names without mode or interaction suffixes. `cua.getState().apps` comes from this discovery result.

`cua.findApps(query)` searches installed desktop entries and appends those not already represented by a matching running executable or name. It also includes the fresh Current Desktop visual window locators that match the query; those locators do not prove that a process is running or map to an installed identity. Idle entries report `isRunning: false`, `identity: null` and a raw display name; running entries and visual locators report `isRunning: true`. An installed entry can be launched only into the Virtual Screen after successful application consent. This is not yet a fully installation-primary catalog, and desktop-entry aliases do not establish trusted identity.

For strict instances, an `id` identifies one process in one environment. For Current Desktop visual rows, an `id` identifies only a title/app ID locator and may disappear or change when windows change. Never construct a selector from a display name, window title or translation when a discovery result supplies an opaque `id`; use returned values unchanged. A Current Desktop visual `getApp` may also locate a fresh window by its unique raw title or app ID. Always choose the desired environment and interaction explicitly.

### Environments and interactions

The program API is `cua.getApp(selector, { mode, interaction })`. Raw `cua` calls pass `params.selector`, `params.mode` and `params.interaction`; raw `launchApp` requires `params.appHandle`, `params.mode` and `params.interaction`, and raw `setInteraction` requires `{ appHandle, interaction }`. Missing, invalid or extra options fail as argument errors before application consent, launch or native dispatch. There is no default environment or interaction.

- `mode: 'current'` addresses the user's real graphical environment. It supports AT-SPI applications, best-effort visual window locators with whole-output observation and separately authorized global input, and no launch of a stopped application.
- `mode: 'virtual'` addresses the private Virtual Screen. It supports AT-SPI applications and verified visual windows. A stopped installed entry may be started there after consent with the chosen interaction.
- `interaction: 'at-spi'` selects the accessible application object and its trees and element actions.
- `interaction: 'visual'` selects verified private window processes on the Virtual Screen. On the Current Desktop it selects a best-effort title/app ID locator and one user-selected display output; it does not establish application ownership, foreground state or input containment.

Selection is scoped to the named environment and interaction. If a running match exists only in the other environment, `getApp` returns `APP_MODE_MISMATCH` rather than crossing over or starting another instance. Multiple matching locators or instances return `AMBIGUOUS_APP`; a matching target without the requested interaction returns `INTERACTION_UNAVAILABLE`. Current Desktop visual selection succeeds only when a fresh backend window matches; a stopped installed entry in Current Desktop mode returns `UNSUPPORTED_MODE`. Only when no matching instance runs and an installed entry can be launched in `virtual` with the chosen interaction does successful consent start it. Denial or launch failure leaves no new process behind.

`app.setInteraction('at-spi' | 'visual')` and raw `setInteraction` change the preference of a strict live target without launching another process or changing its environment. They return `{ interaction, changed }`; repeating the current value yields `changed: false`. For strict targets the driver verifies the recorded process identity and a unique binding for the desired interaction. An actual switch invalidates old windows, element IDs, snapshots, screenshots and pixel/relative coordinates; switching back does not revive them, and failure preserves the previous preference. A Current Desktop visual locator has no live process identity to verify or rebind: repeating `visual` returns `changed: false` without a liveness check, while requesting `at-spi` returns `INTERACTION_UNAVAILABLE` and leaves the handle unchanged. `app.launch(options)` and raw `launchApp` also require both options but accept only a still-pending Virtual Screen handle; requesting another instance for a running app is unsupported.

### Application and window operations

- `cua.getApp` requests application consent before returning an App. It does not itself read a tree, activate a window, select an output or grant system input. Selecting an application or obtaining a Window object does not move focus.
- AT-SPI application objects become available after enabling the desktop accessibility bus. The driver verifies each strict handle against its accessible bus, unique peer, object path, process and executable. On the Virtual Screen, AT-SPI and visual bindings may describe the same process. A window-only application has no synthetic accessibility elements: it exposes window descriptions and screenshots, while element actions return `UNSUPPORTED_OPERATION`. A Current Desktop visual handle has no accessibility object at all; its `listWindows` returns one grant-scoped display-observation window, and element operations are unsupported.
- `window.getAccessibilityTree()` returns a full numbered AT-SPI tree; Linux does not apply `showDiff`. Supported options include `maxElements` and `maxDepth`, up to 10000 and 100 respectively, and applicable menu and detail options. A fresh read invalidates older element IDs. `getActionSchema`, `listActions`, `performAction`, `invoke` and `setValue` operate on the current tree. `invoke` chooses a default accessible action, or the sole unnamed action, and never guesses among multiple unnamed actions. For a Current Desktop visual handle, `getState` only explains the whole-output observation and returns no accessibility tree.
- `app.activate()` is offered on the Current Desktop only. For an AT-SPI application with a supported backend, complete X11 uses EWMH and Wayland requires an advertised wlroots foreign-toplevel manager and seat; only confirmed activation of the same backend window is reported. For a Current Desktop visual locator, the driver freshly matches the recorded title/app ID hints against backend windows, submits one activation request to the unique candidate (or the uniquely active candidate when titles changed), and returns `{ dispatched: true, foregroundChanged: null }`. That is a request result, not proof of focus or success; inspect a fresh screenshot. Ambiguous or missing matches fail. The Virtual Screen offers no activation and the provider does not advertise `show` or background restore.
- Clipboard `paste`, `scroll`, `drag`, and `selectText` are not provided. Do not substitute `typeText` for clipboard paste or guess another method when it is absent from the advertised operations.

### Screenshots and coordinates

On the Current Desktop, AT-SPI window screenshots use a fresh XDG Desktop Portal window-only ScreenCast picker on each request. The Portal limits that stream to the picked window but does not attest which application owns it; such a window screenshot cannot authorize coordinate pointer input. Current Desktop visual screenshots instead open a monitor-only ScreenCast picker on the first successful capture and retain that single user-selected output session for the driver connection. The user chooses the output once; subsequent captures reuse it without another picker. Capture uses PipeWire/GStreamer for one frame at a time, reports compositor-space output bounds, and drops the session after a capture error, cancellation, revocation or disconnect. No restore token or persistent consent is stored. A visual screenshot shows the entire selected output and does not prove which window or app is visible. Cancellation returns `SCREENSHOT_CANCELLED`, explicit denial `PERMISSION_DENIED`, and a missing Portal, monitor source or GStreamer returns `UNSUPPORTED_OPERATION`. The `screenRecording` capability means the backend is available, not that the user has already consented.

On the Virtual Screen, screenshots are captured directly from the private compositor without a Portal dialog. A successful fresh screenshot establishes the verified coordinate frame for that selected window. Coordinate `click` and pointer movement there use the private seat and require that frame; `drag` is not offered. `getState` returns the full tree, and screenshot responses separate actual encoded pixel dimensions from native window bounds. After observing, pass delivered screenshot pixels or supported integer-thousandth relative coordinates. Moving, resizing, replacing or rebinding the window invalidates the frame. Current Desktop visual screenshots establish only output-local screen coordinates over the selected monitor for global `uinput`; they do not prove an application window. Current Desktop AT-SPI Portal screenshots are intentionally not accepted as pointer frames.

<a id="permissions"></a>
## Permission model

### Application access

DSH's shared CUA service owns application consent, saved decisions, permission prompts and revocation. The first selection of an undecided application prompts the user to allow or reject it, with an option to remember that choice. Without remembering, an allow applies only to the current conversation; only an explicit persistent allow saves a cross-conversation grant. Delegated subagents in the same conversation inherit that conversation's grants; forked or new conversations ask separately. Rejection or revocation closes affected connections, so old application and window handles become invalid. After a cancelled or timed-out request, do not replay input; re-read state and obtain fresh handles when needed. The Linux provider adds no second approval dialog and does not weaken those decisions.

Consent is matched against the provider's native application identity, not display text. An AT-SPI handle is tied to its bus instance, unique peer, object path, PID and executable; a Virtual Screen visual handle is tied to recorded process start ticks, executable and verified private windows. A Current Desktop visual handle is different: its grant is scoped to that handle and conversation, but its target contains only title/app ID locators used for fresh lookup. Those hints are never identity, ownership or authorization for another window, and they are not retained as a remembered application across connections. Ambiguous or unavailable lookups fail rather than selecting the most likely target. Desktop-entry aliases and unique titles can help correlate strict wlroots windows in the AT-SPI focus-checking path, but titles never establish ownership or consent.

### System input

Application access and permission to use the host's system keyboard or pointer are separate. **Allow requests to use the system mouse and keyboard** in the Computer Use settings is off by default. When enabled, the user may still be asked to approve system-input use once per session; that approval does not bypass the required `useSystemInput: true` value on each supported call. The shared layer hides or rejects the option when the switch is off, including after a previously approved session. It is not an application grant and does not expand consent to another app.

On the Current Desktop, system input requires the session's `/dev/uinput` access and a supported desktop backend. For AT-SPI keyboard operations, the driver additionally verifies the selected accessible window is foreground before opening the device and again before dispatch; focus is not locked during typing. AT-SPI coordinate pointer operations remain unavailable because a Portal window screenshot supplies no accepted pointer frame. For a Current Desktop visual handle, every supported keyboard, pointer or button call still requires `useSystemInput: true`; keyboard events go through global `uinput` to whatever is focused, click and mouse movement require a fresh selected-output screenshot and map through the current output layout, and `toggleMouse` acts at the current pointer. These actions are best-effort global desktop input and are never claimed to stay within the hinted application or at the captured coordinate target. If output layout cannot be read, pointer movement/click fail before dispatch. AT-SPI `invoke` and `setValue` do not depend on system input. Shared `rc.3` `typeText` has no `useSystemInput` option, so Current Desktop system text typing is unavailable; use `setValue` for editable AT-SPI controls. `pressKey` and `sendKeyEvent` operate on Current Desktop only after system input is enabled and each call carries the explicit flag, with the additional strict checks only on the AT-SPI path.

The Virtual Screen never uses the host kernel seat for normal application input. Its private Sway session provides its own keyboard and pointer through wlroots virtual-device protocols, so typing and pointing there do not require system-input approval; omit `useSystemInput`. Its keyboard can type Unicode text through a generated keymap. Clipboard paste is still not implemented. An explicitly held synthetic key belongs to its connection and must be released with the matching `sendKeyEvent` even if another call fails or is cancelled.

### System prerequisites

Enabling AT-SPI on a desktop bus makes accessible trees observable to local assistive clients; it does not approve a DSH application, share a Portal output or grant system input. When AT-SPI appears unavailable for a Current Desktop task, guidance directs the model to proactively explain that AT-SPI is generally stronger than best-effort visual interaction and that it can check and, with the user's authorization, enable AT-SPI from the logged-in shell. The `linux-at-spi-setup` skill contains the exact check, enable and restore commands, the persistence and restart caveats, and the authorization boundary; the model must offer the choice and wait for authorization before changing the setting. `getCapabilities()` reports whether accessibility roots and Portal capture are available and whether the session is locked; the provider's permission-status extension additionally reports current system-input readiness. Neither is a consent record. Portal selections are user decisions; a successful Current Desktop visual selection of one monitor remains in memory only for that driver connection until screenshots fail or the connection ends, and is not persisted or silently reused after reconnect. `/dev/uinput` access is an operating-system permission held by the session user; the driver never elevates privileges to obtain it. Missing prerequisites produce explicit unsupported or permission errors rather than silent fallback to another backend.

<a id="interaction-rules"></a>
## Interaction rules

1. Check `cua.getCapabilities()` and the current discovery results before choosing operations. Capability flags describe available plumbing, not application approval or an existing target. Linux names are raw display names and carry no mode, interaction or trusted identity.
2. Choose the environment and interaction explicitly on `getApp`. The raw and program forms both require `mode` and `interaction`; absent, malformed or extra options fail before consent or launch. Never infer a mode from a name, application state or another environment's result, and never automatically retry in `virtual` or `at-spi` after the selected choice fails.
3. Prefer accessible element actions on an observed AT-SPI tree. Use current element IDs only from the latest successful read. Verified virtual coordinate clicks require a fresh Virtual Screen window screenshot and a new one after resizing, moving or switching. A Current Desktop visual click uses the latest successful whole-output screenshot and the selected monitor's current layout to move global system input; it does not verify which window receives the event, so inspect a new screenshot before relying on its effect. Current Desktop AT-SPI Portal screenshots still cannot enable pointer input.
4. Treat application selection, window/display selection, activation and input as separate steps. Activating a strict Current Desktop AT-SPI app issues a request through EWMH or the advertised wlroots protocol and reports confirmation only when verified. Activating a Current Desktop visual locator only submits a fresh title/app ID-matched request and reports `dispatched: true` with unknown foreground change; verify with a screenshot. Selecting an app, locator or display never changes host focus. The Virtual Screen has no separate activation operation and routes input to its private focused window.
5. Respect the system-input switch and interaction-specific checks. Only call a supported system route with `useSystemInput: true` after the user has enabled requests and any required session approval succeeds. Strict AT-SPI foreground checks can fail closed; Current Desktop visual global keyboard/pointer input is best-effort and is not confined to the selected application. Explain focus changes to the user before activating. A successful check does not stop later focus changes. On the Virtual Screen omit `useSystemInput` and use its private seat.
6. `dispatched: true` means input was handed to the native route, not that the application acted on it. Inspect fresh state or capture a new screenshot before the next dependent step. If an operation timed out, was cancelled, or failed after dispatch was possible, do not blindly replay it. Release explicitly held synthetic keys with a matching `sendKeyEvent` up even if unrelated calls fail.
7. When a Portal dialog appears, the user selects, cancels or denies it. Never automate, dismiss, approve or bypass a Portal picker, system permission dialog or application consent card through CUA or scripts. For Current Desktop visual capture the user selects one output for that driver connection; do not claim the output is an app window or reuse its capture after an error without a fresh attempt and consent semantics. After cancellation, denial or timeout, wait for explicit user permission before trying that capture again. Do not retain a Portal session or restore token. After revocation or a disconnected accessibility connection, obtain fresh handles instead of reusing old objects.

<a id="implementation"></a>
## Implementation overview

### TypeScript seam

The plugin entry is [index.ts](index.ts). It registers the provider with shared `installCua`, advertises Linux capabilities, supplies platform guidance from [guidance.ts](guidance.ts) and, while `offerSkill` is true, registers the supplemental Linux skill from [skill.ts](skill.ts). [native-runtime.ts](native-runtime.ts) launches one Rust helper per Agent or query and writes the internal `hello` frame; subsequent messages use the shared `NativeClient` JSONL protocol. It emits six runtime modules under `dist/`: `index.js`, `guidance.js`, `skill.js`, `native-runtime.js`, `linux-interface.js` and `linux-bridge.js`. Packaging must include all six and the locale files.

Shared `rc.3` has no provider hook for extending the strict request schema or the program object facade. [linux-interface.ts](linux-interface.ts) therefore keeps the registered definition object and wraps its writable schema and execute function in place; it also installs the Linux object wrapper for `cua_run_code` through the shared tool registry and removes that inclusion when the provider unloads. [linux-bridge.ts](linux-bridge.ts) provides the in-program `getApp` options and `app.setInteraction` and `app.launch` behavior. Internal envelopes carry these fields to Rust through otherwise allowed request fields, so unmodified vanilla `rc.3` clients cannot be expected to know the Linux options. This adaptation is version-pinned to `rc.3` and must be reviewed whenever the shared package changes; source references are detailed in [CONTEXT](../../CONTEXT.md).

### Native driver

The native crate is under `native/`. Its JSONL loop validates limits and cancellation, decodes Linux internal envelopes and dispatches authorized operations. Each driver connection shares one optional monitor ScreenCast session for Current Desktop visual access; it is created only on the first screenshot, reused by later visual screenshots, and dropped on capture failure or process exit. Visual discovery and activation use fresh backend window snapshots (complete X11 EWMH or an actually advertised wlroots foreign-toplevel manager and seat); they store only title/app ID hints, never PID, start time, geometry, workspace or persistent window IDs. Visual keyboard and pointer input share the session's `/dev/uinput` device only after the explicit per-call flag, and pointer coordinates additionally use a read-only X11 root or wlroots output-manager layout probe. Strict AT-SPI operations keep their own identity and foreground checks. The Virtual Screen still creates an isolated headless Sway compositor, session/accessibility buses and XDG runtime, launches applications only inside it, captures from its own output/windows and injects through its wlr seat. Optional preview and indicator are drawn by the same package's `dsh-cua-ui` process.

There is no universal Linux focus service and no GNOME Shell or KWin Wayland adapter in this driver. Current Desktop visual support is intentionally limited to title/app ID lookup plus request-only activation on the supported backends; it does not claim verified focus, app containment or exact click targeting. The backend never invokes a compositor's private CLI and never crosses from the user's desktop into the Virtual Screen. The private environment shares user files, settings and credentials; only its display, input seat and buses are isolated. Session cleanup, overlay prerequisites and runtime packaging details are in [CONTEXT.md](../../CONTEXT.md).

<a id="model-experience"></a>
## Model experience

### What the model sees

When the provider's tools are exposed, the model receives Linux platform guidance plus the shared Computer Use instructions and schemas. With `offerSkill` enabled, the skill catalog also lists `linux-at-spi-setup`, and guidance tells the model to read it before helping with setup and to proactively offer that stronger accessible path when AT-SPI is missing instead of silently defaulting to visual interaction. Raw `cua` calls see explicit `mode` and `interaction` fields on `getApp`, `launchApp` and `setInteraction`; `cua_run_code` programs receive the same options through the injected Linux object facade, while ordinary App and Window methods remain available. The model is instructed to inspect current discovery instead of guessing IDs, to choose environments explicitly and to call `inspect(...)` for text or screenshots it needs to see. Returned screenshots are stored attachments with actual pixel dimensions; only inspected images enter the model's prompt. A selection or a retained App object does not itself provide an accessibility snapshot or authorize input.

### Token effect

The platform guidance, schemas and operation rules add a fixed prefix when the provider is enabled. Loading the `linux-at-spi-setup` skill adds its setup instructions only when the model reads it; the catalog contributes its name and description. In a CUA program, calls return observations to program memory; only values passed to `inspect` are shown to the model as text or images. Reading a larger tree, viewing a screenshot or adding inspection calls can increase tokens. Keeping an App or Window object in the program does not add a token for each retained handle. A failed capability or effect check still appears in the program result and should be handled rather than hidden by a fallback.

### KV cache effect

Changing whether the provider is enabled, its shared system-input availability or its guidance changes the prompt prefix and can invalidate cached prompt reuse. Inspected results append to conversation history. Retaining app handles in a program does not change earlier messages, but a successful `setInteraction`, disconnect, revocation or reconnect invalidates their observations, so the next model-visible read uses fresh state.

<a id="known-limitations-and-deferred-work"></a>
## Known limitations and deferred work

- Current Desktop visual access is now present but remains deliberately best-effort, not a verified application-window capability. Title/app ID locators can be stale, duplicated or changed, activation is a request with `foregroundChanged: null`, screenshots show one user-selected whole output, and system input is global. There is no trusted window ownership, geometry, workspace, stable window ID or precise foreground verification on this path; do not use it where those guarantees are required.
- Current Desktop visual discovery and activation need a complete X11 EWMH backend or a Wayland compositor advertising the wlroots foreign-toplevel manager and seat; global pointer mapping additionally needs a complete X11 root or an advertised wlroots output manager. GNOME/KDE Wayland and compositors with private or absent interfaces are unsupported, and the driver does not branch by desktop name. Ambiguous title/app ID matches fail; point-input errors occur before dispatch when no layout is readable.
- Graphical acceptance remains narrower than unit/protocol checks. The read-only output-manager probe passed in the development Wayland session, and mocked/private tests cover parsing, frame mapping and guards. Real end-to-end Portal monitor selection, GStreamer frames, `/dev/uinput` pointer rounding, complete X11 EWMH, multi-output mixed-scale layouts, GNOME/KDE behavior, layer-shell-less indicators and a live AT-SPI/visual switch still require explicit GUI verification. Controlled peers validate protocol and cleanup behavior only.
- Unmodified shared `rc.3` has no Linux permission-status member and no per-call system input route for `typeText`. This package supplies explicit Linux environment/interaction behavior by wrapping `rc.3` registration internals and returns Linux permission information through its own extension status path. Upgrade only after revalidating the seam, raw schema, program facade and permission rendering together.
- Current Desktop shared `typeText` is still unavailable because unmodified `rc.3` gives it no `useSystemInput` option. Current Desktop AT-SPI coordinate pointer actions are unavailable; Current Desktop visual global pointer movement, clicks and mouse buttons can work only when system input is enabled with `useSystemInput: true`, a fresh selected-output screenshot exists where required, and the output layout is readable. Clipboard `paste`, `scroll`, `drag`, `selectText` and background window `show` remain unprovided. The keyboard understands printable US-layout ASCII and named keys/modifiers, not general Unicode text injection; the Virtual Screen can type Unicode into its private seat.
- Launching a running application again is unsupported. Only a pending installed Virtual Screen entry can be started with explicit options, and an existing App object keeps its original mode. An application may have multiple windows or only empty accessibility frames; on Current Desktop visual rows each window is only a locator and all share the one display-observation behavior after selection. Current Desktop visual handles cannot switch to AT-SPI in place.
- The optional preview relies on ordinary Wayland surfaces and supported viewport/presentation behavior, and the indicator needs layer-shell. Disabling them or lacking the required surface protocols does not enable another overlay or affect authorized non-visual operations. The Virtual Screen is not a security sandbox for files, settings or credentials.
- Distribution packaging is not finished. The repository source and package metadata target `rc.3`, but the older Nix wrapper and compatibility files still describe `rc.2`; assembling a Desktop build requires the packaging project's migration. The items under [Dev note](#dev-note) explain how to verify a source build without claiming a distributable installer.
- The best-effort Current Desktop visual path now implemented has intentional limits: it captures one monitor per driver connection, never a per-application window; requires the backend/Portal/GStreamer prerequisites above; can produce wrong or stale global hits after focus changes, window movement or output layout changes; and returns coarse activation results instead of proving success. It does not introduce trusted window identity, stable window IDs, exact frame authority or app-confined system input. Treat screenshots as fresh observations and re-check state after every dispatched action.

<a id="dev-note"></a>
### Dev note

Development and verification procedures live in [CONTEXT.md](../../CONTEXT.md) and the compatibility plan in [DEVELOP.md](../../DEVELOP.md). Source builds require Node.js 24, TypeScript 6.0.3, Rust 1.99.1 or compatible stable toolchain, and a resolvable published `@deepseek-ai/dsh-cua@0.3.0-rc.3`. The primary offline checks are:

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
nix run .#typescript -- --noEmit -p src/cua-linux/tsconfig.json
```

The rc.3 Host seam and contract checks are in [tests](../../tests); they exercise real shared registries with controlled native peers as well as the real Rust driver where applicable. They do not replace graphical acceptance on a real desktop. The packaging project owns runtime wrappers, Nix targets and any future adapter packages; changes to the shared CUA package are upstream work and are not part of this repository.

<a id="related-documentation"></a>
## Related documentation

- [Repository overview (English)](../../README.md)
- [Maintenance, runtime and testing notes](../../CONTEXT.md)
- [Development and compatibility plan](../../DEVELOP.md)
