# Developing the Linux provider

English · [简体中文](DEVELOP.zh.md)

This guide covers source builds, the request path and offline checks. Public behavior lives in the [provider reference](src/cua-linux/README.md); Desktop integration requirements are in [Packaging and compatibility](docs/compatibility.md).

## Build from source

Run commands from the repository root. The provider package is [src/cua-linux](src/cua-linux/). Use a complete stable Rust toolchain (including Cargo, rustfmt and Clippy), Node.js 24 and TypeScript 6.0.3. Development used Rust 1.100.1 and Node 24.24.0 with the `0.4.1-alpha.1` shared packages; these are observed versions, not minimum versions.

- Resolve the dependencies and Host peers declared in [package.json](src/cua-linux/package.json) from the package or an ancestor. Supply Node type declarations and a local TypeScript compiler. There is no root npm project.
- Keep [Cargo.lock](src/cua-linux/Cargo.lock) adjacent to its manifest. Cache dependencies before offline work. With Nix, `nix run .#typescript --` provides the pinned compiler. The flake is not a working packaged Desktop build.

```sh
cargo build --manifest-path src/cua-linux/Cargo.toml --release --locked
npx --no-install tsc -p src/cua-linux/tsconfig.json
```

Cargo emits `dsh-cua-atspi` and `dsh-cua-ui` under `src/cua-linux/target/release/`; `dsh-cua-ui` runs only the optional Current Desktop indicator. TypeScript emits ESM and declarations under `src/cua-linux/lib/`, with `lib/index.js` as the package entry and `lib/types/index.d.ts` as its declarations. Copy the built helpers into the package's `bin/` layout; these commands do not assemble an installed plugin.

## Offline checks

Use the locked dependency cache. Build debug helpers before passing their path to Node; adjust paths if `CARGO_TARGET_DIR` is set.

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
cargo build --manifest-path src/cua-linux/Cargo.toml --offline --locked
node tests/native-contract.mjs src/cua-linux/target/debug/dsh-cua-atspi --pending
npx --no-install tsc -p src/cua-linux/tsconfig.json --noEmit
```

For Host checks, set the argument to an absolute, trusted [assembled package](docs/compatibility.md#package-contents) whose own and ancestor `node_modules` resolve the declared `0.4.1-alpha.1` dependencies, including a matching `@deepseek-ai/dsh-cua`. Rebuild it after changing TypeScript or native source. Do not pass a checkout or bare executable.

The seam and Host checks also mount the matching Host `@deepseek-ai/dsh-skill` and `@deepseek-ai/dsh-tool-skill` packages to exercise progressive disclosure; the Host check also uses `@deepseek-ai/cordis-plugin-loader`, `@deepseek-ai/dsh-agent-preset-registry` and `@deepseek-ai/dsh-tool-cua` to test preset isolation. These are not Linux provider peer dependencies.

```sh
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/seam.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/native.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/host.mjs "${PLUGIN_DIR:?}"
```

The [test guide](tests/fixtures/README.md) maps checks to evidence and opt-in graphical fixtures. Default Rust tests use isolated mocks or fixtures and do not touch the user's desktop, Portal or input devices. Ignored tests require separately arranged private services. Mocks and unit tests are not real-desktop acceptance.

## Request path

### Registration, configuration and guidance

[src/index.ts](src/cua-linux/src/index.ts) validates configuration and calls shared `installCua` with Linux capabilities, guidance, shared permission parameters and a channel factory. Shared CUA owns application and system-input decisions, logging, screenshot admission and attachments. Rust returns PNG data, dimensions, native bounds, window ID and coordinate space; neither Linux layer constructs model content blocks. The provider rejects `simulateUserInput: true` before registration because Linux has no simulated-input activity tracking. Shared 0.4 enables system-input requests by default, requires first-request approval under default settings and still requires explicit per-call `useSystemInput: true`; Linux adds no bypass.

The provider uses the shared tool schema and program object without wrapping or intercepting either one. It does not install custom raw/program compatibility layers, private schema envelopes, or Linux-specific skills. [src/guidance.ts](src/cua-linux/src/guidance.ts) composes shared Computer Use guidance with Current Desktop facts and exports `PLATFORM_GUIDANCE`, `linuxGuidance`, `GUIDANCE` and `PROGRAM_GUIDANCE`. Shared Host code resolves screenshot pixels or `normalized: true` ratios into window points, forwards signed relative `moveBy` deltas and adds system-input guidance for the active policy. Shared `progressiveDisclosure` defaults to `true`: when a skill registry and model-visible `skill` tool are available, shared CUA delivers the complete API and Linux guidance (plus packaged behavioral rules when `offerSkill` is `true`) through the shared `computer-use` skill and leaves only a load instruction in the system prompt. With `offerSkill: false`, that skill remains model-invocable and API-only; when progressive disclosure is disabled or ineligible, the complete guidance is inlined instead. Linux registers no skill of its own. `screenshotTimeoutMs` defaults to 30 seconds and is capped by `timeoutMs` when the channel is built. `indicator` controls the optional indicator helper. `saveScreenCaptureAuthorization` controls only private Portal token persistence for visual monitor capture. The driver does not opt into shared held-input state, so no held-input reminder or held-input status/release methods are offered.

`CAPABILITIES` declares the official shared method names that Linux supports: `activate`, `click`, `findApps`, `getActionSchema`, `getApp`, `getCapabilities`, `getState`, `invoke`, `launchApp`, `listActions`, `listApps`, `listWindows`, `mouseMove`, `performAction`, `pressKey`, `screenshot`, `sendKeyEvent`, `setValue` and `toggleMouse`. It does not advertise `show`, `setInteraction`, `typeText`, `paste`, `scroll`, `drag` or `selectText`. Methods are dispatched by the shared executor and Rust driver; unsupported operations fail without silent emulation.

### Route-qualified selection and shared contract

Linux routes are carried only in the application ids returned by discovery. `listApps` returns running rows with `at-spi:<raw>` or `visual:<raw>` ids and matching `identity` values. `findApps` adds each idle installed entry twice, once per route, with `identity: null`; query matching, `maxAppMatches`, and the response limits stay shared/provider behavior. The raw id depends on the discovered object: AT-SPI rows use the accessibility session identity, visual rows use fresh locator hints, and idle entries use the desktop-entry id.

Native `getApp` accepts only a nonempty `selector` string and decodes the exact `at-spi:` or `visual:` prefix before choosing a target. Plain names, empty raw ids, unknown prefixes, and extra public options fail before consent or dispatch. The program form is `cua.getApp(selector)` with the same returned string; there is no `interaction` or `mode` option. Raw `launchApp` accepts only `{ appHandle }`, and `app.launch()` accepts no arguments and uses the route already bound to the handle. Only pending installed-entry handles cross to running; already-running handles never launch a second instance. There is no `setInteraction` control and no automatic route switch.

Discovery shaping and selection live in [native/apps.rs](src/cua-linux/native/apps.rs). Shared `installCua` owns consent, session and saved grants, approval presentation, system-input admission and the shared object facade. The provider adds no private application grant, no system-input bypass and no modification to shared `@deepseek-ai/dsh-cua` packages. Recheck the shared method inventory and provider capabilities on upgrades; package tests fail if Linux advertises a method or option outside the shared shape.

### Native channel

[src/native-runtime.ts](src/cua-linux/src/native-runtime.ts) starts one helper per Agent or permission query. Its first stdin line is a private `{"type":"hello","protocol":1,"config":{...}}` containing Linux limits, `indicator` and `saveScreenCaptureAuthorization`. `simulateUserInput` is rejected before the channel starts and never enters the hello frame. The startup frame is capped at 8192 bytes including newline and produces no reply. The channel reads the volatile preference before each `NativeClient` write. On change it prefixes the unchanged JSONL frame with a private `{"type":"capturePolicy","saveScreenCaptureAuthorization":false}` line (or `true`) that takes no reply. The reader retains the latest policy across cancellations; the worker applies it before dispatch. There is still only one request in flight. On cancellation or disconnect, clean up owned resources and invalidate observations rather than replaying requests.

## Native invariants

| Area | Modules | Invariant |
| --- | --- | --- |
| Discovery and identity | [apps.rs](src/cua-linux/native/apps.rs), [world.rs](src/cua-linux/native/world.rs), [atspi.rs](src/cua-linux/native/atspi.rs) | A strict AT-SPI application key includes bus instance, peer, PID, executable and process lifetime. Never merge a visual locator into that identity. Connection loss invalidates handles, snapshots and frames. Route prefixes are part of the provider-issued selector; unknown or unqualified selectors fail closed. |
| Startup | [launch.rs](src/cua-linux/native/launch.rs) | Run the approved entry in its own session/process group. Match a new accessible or visual target in that launch group. Failed or timed-out association stops only the new group and revokes the pending handle. Never kill unrelated processes. |
| Desktop authority | [desktop.rs](src/cua-linux/native/desktop.rs), [desktop/wlroots.rs](src/cua-linux/native/desktop/wlroots.rs), [desktop/outputs.rs](src/cua-linux/native/desktop/outputs.rs), [x11.rs](src/cua-linux/native/x11.rs), [focus.rs](src/cua-linux/native/focus.rs) | Probe protocols, not desktop names. X11 is disabled whenever Wayland is present, including XWayland. Keep backend foreground verification separate from activation requests. |
| Capture and visuals | [capture.rs](src/cua-linux/native/capture.rs), [portal.rs](src/cua-linux/native/portal.rs), [tree.rs](src/cua-linux/native/tree.rs), [current_visual.rs](src/cua-linux/native/current_visual.rs), [visual.rs](src/cua-linux/native/visual.rs) | Keep accessibility snapshots, Portal window images, selected-output frames and platform geometry distinct. Recheck identity and bounds across capture. Never expose restore tokens in replies or logs. |
| Input | [input.rs](src/cua-linux/native/input.rs), [uinput.rs](src/cua-linux/native/uinput.rs), [focus.rs](src/cua-linux/native/focus.rs) | Shared Host code already converted pixels or normalized ratios into window points. Validate explicit permission, exact signed int32 relative deltas, target and foreground before opening a device and again before dispatch. Relative `moveBy` consumes no frame, uses the dedicated relative pointer virtual device, requires the current visual display window id or an AT-SPI row, and reports requested nonzero motion rather than a final pointer position. Optional activation `windowId` selects only that visible AT-SPI row or the current grant/epoch visual display window. Release only synthetic state owned by this connection. Reject stale or ambiguous geometry. |
| Feedback | [overlay.rs](src/cua-linux/native/overlay.rs), [ui](src/cua-linux/native/ui), [ui_main.rs](src/cua-linux/native/ui_main.rs) | The optional indicator is a separate best-effort process. It is never target identity, focus authority or input permission. Failures never cancel the operation. |

## Current Desktop behavior

AT-SPI discovery and actions use the logged-in accessibility registry. Capture uses the XDG Portal window-only picker for each screenshot; successful Portal pixels are not coordinate authority. In complete X11 sessions, unambiguous EWMH placements can replace toolkit-local window bounds in returned rows. Wayland sessions with no authoritative global placement leave them as reported.

The deliberately coarse Current Desktop visual path discovers fresh title/app-ID locators from advertised Wlroots or EWMH management interfaces. Selecting a `visual:` id stores routing hints only. The target exposes one display observation surface; the first successful capture uses the Portal monitor picker, reuses that ScreenCast session for the same driver connection, and records the selected output's compositor-space rectangle and displayed size. Pixels and input are best-effort: the driver never claims that a particular application owns the selected output. The optional `saveScreenCaptureAuthorization` flag sends only Portal's `persist_mode` and restore token through a closed, private, lock-serialized owner. The driver attempts local cleanup on startup with saving off and on an observed transition to off. Lock contention or filesystem errors can prevent removal; they never re-enable saving.

Strict AT-SPI input needs authoritative foreground state and explicit `useSystemInput: true` on every call. Shared 0.4 enables system-input requests by default and asks approval for the first explicit request unless configured otherwise; if the profile or configuration blocks requests, the shared schema and driver fail closed. The driver opens `/dev/uinput` lazily after validation and revalidates foreground after device discovery. `typeText` is unavailable on the Current Desktop because the shared interface has no per-call system-input flag; `paste`, `scroll`, `drag` and `selectText` are also not advertised. `simulateUserInput: true` is rejected instead of silently emulated. Visual input is global `uinput` after explicit system-input approval: keyboard goes to current focus; absolute pointer movement/click uses a fresh selected-output frame and a readable global layout. Relative `moveBy` needs neither but requires the current grant/epoch display window id; AT-SPI `moveBy` requires the selected row to be the authoritative foreground target. Neither route is confined to the hinted application, and `systemPointerMoved` reports requested nonzero motion rather than the final pointer position. Shared 0.4 may call `activate` with the selected `windowId` before approved `moveBy` dispatch; Linux selects only that visible AT-SPI row or requires the current visual display window id. Never claim application confinement or replay uncertain input.

## Source layout

```text
src/cua-linux/
  package.json, tsconfig.json   Official-style package manifest and TS build
  README.md, README.zh.md       Bilingual provider reference
  README.i18n.yaml              Per-section bilingual consistency hashes
  src/
    index.ts                    Host provider registration, Config and capabilities
    guidance.ts                 Shared guidance plus Current Desktop policy
    native-runtime.ts           Private hello frame and native channel lifecycle
    node-shims.d.ts             Minimal Node declarations for offline TypeScript
  lib/                          Generated ESM, source maps and types (not committed)
  locale/{en,zh,ja,es,fr,de,ru,pt}.json
                                Provider metadata and setting copy in eight languages
  Cargo.toml, Cargo.lock        Rust driver build
  native/
    main.rs, runtime.rs         JSONL loop, bounds, cancellation and routing
    lib.rs, world.rs            World/handles, generations, grants and authorization
    apps.rs, atspi.rs, tree.rs  Discovery, route ids, accessibility and actions
    capture.rs, portal.rs       Image checks, ScreenCast and private token storage
    current_visual.rs, visual.rs, desktop.rs
                                Coarse Current Desktop visual path and protocol probes
    desktop/{wlroots,outputs}.rs, x11.rs, focus.rs
                                Foreground authority, activation, layout probes
    input.rs, uinput.rs, overlay.rs, ui/, ui_main.rs
                                Input policy, synthetic devices and indicator
tests/                          Native contracts, Host seam tests and private fixtures
nix/                            Legacy build definitions and pinned TypeScript compiler
flake.nix, flake.lock           Declared flake outputs
```

There is no private display/session implementation in this tree. The Nix driver/provider definitions still point at the former source layout; they are not evidence of a current packaged build.
