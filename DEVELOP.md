# Developing the Linux provider

English · [简体中文](DEVELOP.zh.md)

This guide covers source builds and the path from a Host call to a native operation. Use the [provider reference](src/cua-linux/README.md) for public behavior, the [packaging guide](docs/compatibility.md) for Desktop integration and the [roadmap](docs/roadmap.md) for designs that are not yet implemented.

## Build from source

Run commands from the repository root. The sole provider package is [src/cua-linux](src/cua-linux/). Use a C linker, stable Rust with Cargo, rustfmt and Clippy, Node.js 24 and TypeScript 6.0.3. The migrated layout was checked with Rust 1.99.1 and Node.js 24.21.0; these are reference versions, not minimum versions.

- Resolve the dependencies and Host peers declared in [package.json](src/cua-linux/package.json) from the package or an ancestor. Provide Node types and a local TypeScript compiler for the npm commands below. There is no root npm project.
- Use [Cargo.lock](src/cua-linux/Cargo.lock) next to the manifest. Cache its dependencies before working offline. The flake development shell supplies Node and the pinned compiler, not Rust or graphical test dependencies. With Nix, `nix run .#typescript --` can replace `npx --no-install tsc` below.

```sh
cargo build --manifest-path src/cua-linux/Cargo.toml --release --locked
npx --no-install tsc -p src/cua-linux/tsconfig.json
```

Cargo emits `dsh-cua-atspi` and `dsh-cua-ui` under `src/cua-linux/target/release/` by default. [tsconfig.json](src/cua-linux/tsconfig.json) emits ESM under `src/cua-linux/dist/`. These commands do not assemble an installed plugin.

## Offline checks

Use a populated dependency cache. Build the debug helper before passing its path to Node; use the actual output path if you override `CARGO_TARGET_DIR`.

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
cargo build --manifest-path src/cua-linux/Cargo.toml --offline --locked
node tests/native-contract.mjs src/cua-linux/target/debug/dsh-cua-atspi --pending
npx --no-install tsc -p src/cua-linux/tsconfig.json --noEmit
```

For the Host checks, set `PLUGIN_DIR` to an absolute, trusted [assembled package](docs/compatibility.md#package-contents) with the declared dependencies. Rebuild it after changing the source. Do not pass a checkout or a bare executable. The `rc3` test filenames are retained for continuity; the checks validate the versions declared in the package manifest.

```sh
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/seam.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/native-rc3.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/host-rc3.mjs "${PLUGIN_DIR:?}"
```

The [test guide](tests/fixtures/README.md) maps these checks to their evidence and covers opt-in graphical fixtures. Do not run all ignored tests together: some need private services and one probes the live desktop.

## Follow a request

The baseline is [DSH `dsh-v0.3.0-rc.4` at `22a53e1`](https://github.com/deepseek-ai/deepseek-harness/tree/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/computer-use). The rc.4 release changes Bash behavior and package versions, not Computer Use source behavior relative to rc.3. As with the Swift and C# providers, the shared package owns the Host contract, not the native implementation. Compare against that revision, not a locally patched installation.

### Registration and guidance

[index.ts](src/cua-linux/index.ts) validates the provider configuration and calls `installCua` with the Linux capabilities, guidance, permission parameters and channel factory. Shared CUA owns application decisions, system-input approval, logging, screenshot admission and attachment storage. Rust returns the PNG, pixel dimensions, native bounds, window ID and coordinate space; neither Linux layer should construct model content blocks.

[guidance.ts](src/cua-linux/guidance.ts) combines upstream guidance with Linux-specific instructions for raw and standalone calls. [skill.ts](src/cua-linux/skill.ts) owns only the supplementary procedures. Keep their inline fallback in sync when skills are disabled; do not fork the shared `computer-use` skill. Advertise optional facilities such as `heldInputState`, `windowRead` or native `prepare` only after implementing their lifecycle and testing cancellation.

### Linux options and the shared contract

1. [linux-interface.ts](src/cua-linux/linux-interface.ts) retains the registered raw tool object, extends its schema and wraps execution. For programs it intercepts `tools.include` to reach the private `PtcToolRegistry` binding. [linux-bridge.ts](src/cua-linux/linux-bridge.ts) adds Linux methods to the program objects while retaining the normal App methods. The include wrapper is removed on disposal.
2. The shared request parser rejects unknown fields. Internally, selection travels in a versioned `selector` envelope. Interaction changes and pending-launch configuration use tagged `listActions` requests in `elementId`. This keeps the shared `access.run` handle and revocation checks in the path. These envelopes are not public calls.
3. [contract.rs](src/cua-linux/native/contract.rs) and [main.rs](src/cua-linux/native/main.rs) decode the envelopes and check the embedded handle against the request. Change both ends together. Recheck schema mutability, inclusion order, disposal and both tool modes on every shared-package upgrade; this is not a stable upstream hook.

### Native connection

[native-runtime.ts](src/cua-linux/native-runtime.ts) starts one helper per Agent or permission query. Its first stdin line is a private `{"type":"hello","protocol":1,"config":{...}}` frame with Linux settings, deadlines and response limits. Keep the startup schema, byte limits and protocol version aligned with the helper. Subsequent traffic uses the shared `NativeClient` JSONL protocol with one request in flight. On cancellation or disconnect, clean up owned resources and invalidate observations rather than replaying requests.

## Native invariants

| Area | Where to make changes | Invariant |
| --- | --- | --- |
| Discovery and identity | [apps.rs](src/cua-linux/native/apps.rs), [world.rs](src/cua-linux/native/world.rs), [atspi.rs](src/cua-linux/native/atspi.rs) | A strict instance key includes environment, PID, start ticks and executable. Correlate the accessibility bus, unique peer and object path. Never merge a `DesktopVisual` locator into this key. Advance the observation generation only after a successful rebind; clear snapshots and frames together. |
| Startup | [launch.rs](src/cua-linux/native/launch.rs) | Run the approved desktop entry in a new process group. Match a fresh target, using group membership where available and only a best-effort alias match for PID-less visual windows. Failed association must not leave a usable pending handle or kill unrelated processes. |
| Desktop state | [desktop.rs](src/cua-linux/native/desktop.rs), [wlroots.rs](src/cua-linux/native/desktop/wlroots.rs), [x11.rs](src/cua-linux/native/x11.rs), [focus.rs](src/cua-linux/native/focus.rs) | Keep foreground checks separate from activation requests. Probe protocols, not desktop names. XWayland is not the authority for a Wayland desktop. |
| Observation | [tree.rs](src/cua-linux/native/tree.rs), [capture.rs](src/cua-linux/native/capture.rs), [portal.rs](src/cua-linux/native/portal.rs), [current_visual.rs](src/cua-linux/native/current_visual.rs), [visual.rs](src/cua-linux/native/visual.rs) | Keep accessibility snapshots, Portal window images, output-local frames and verified private-window frames distinct. Recheck identity and geometry across capture. Never expose restore tokens in protocol results or logs. |
| Input | [input.rs](src/cua-linux/native/input.rs), [uinput.rs](src/cua-linux/native/uinput.rs), [seat.rs](src/cua-linux/native/seat.rs) | Validate before opening a device and again at dispatch where required. Release only synthetic state owned by the connection. Private Unicode typing maps batches onto 36 US alphanumeric keys and delays keymap restoration by 10 ms so clients can consume the events. |
| Feedback | [overlay.rs](src/cua-linux/native/overlay.rs), [UI modules](src/cua-linux/native/ui/), [ui_main.rs](src/cua-linux/native/ui_main.rs) | The separate UI process embeds [its own labels](src/cua-linux/native/ui/labels.json). It is not a source of target identity or input permission. Keep preview feedback out of the captured surface. |

### Virtual Screen lifecycle and appearance

[session.rs](src/cua-linux/native/session.rs) owns the private runtime directory, headless Sway, session and accessibility buses, and child cleanup. A failed window query is not proof of an empty session. Do not forward a failed private operation to the host seat.

A bare compositor has no host XSettings daemon. Forward a nonempty `GTK_THEME` first; otherwise query host `gsettings` and choose a `-dark` variant only if requested and installed. Leave the theme unset if detection fails. Qt inherits its own environment, plugin paths and shared configuration. With `XDG_CURRENT_DESKTOP=sway`, automatic Qt theme detection can differ from the host; do not guess a platform theme from the desktop name.

The solid backing color for transparent surfaces comes from the Portal `org.freedesktop.appearance` color scheme: white for light, black for dark or unknown. It is not a wallpaper setting. The native handshake rejects the obsolete `background`, `theme` and `gtkTheme` fields.
