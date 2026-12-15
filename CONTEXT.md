# Maintaining dsh-cua-linux

This is a downstream Computer Use provider for DeepSeek Harness (DSH) Desktop on x86_64 and aarch64 Linux. The current integration targets DSH `0.3.0-rc.2`. See the [user guide](README.md) for everyday use and the [compatibility guide](docs/compatibility.md) for the upstream blockers and patch checks.

## Packaging contract

The default flake package builds the native driver, not Desktop. For a complete distribution, prepare a writable copy of `@deepseek-ai/dsh-cua` with its dependency links, run `node compat/apply.mjs /absolute/path/to/copy` once with Node 24, and give that same patched module to the built-in `ui-cua` plugin and the Linux provider. Separate copies will not share `CuaAccess`.

```nix
pkgs.callPackage ./nix/default.nix {
  provider = cuaShared;
}
```

The flake exposes the Rust driver and TypeScript compiler for each system in `x86_64-linux` and `aarch64-linux`; both are native packages for the selected system, not x86_64 cross outputs. `lib.mkBackend` assembles the Host plugin from the caller's `pkgs` and `provider`. Select the package set matching the Desktop build and build `provider` for that same system. The TypeScript seam is architecture-independent, while the Rust driver and its wrapped runtime dependencies are target-specific.

DSH `0.3.0-rc.2` retired the optional `@deepseek-ai/dsh-cua-bundle` and moved the CUA packages from `packages/experimental/` to `packages/computer-use/`. Computer Use is now a built-in `ui-cua` profile entry with an `enabled` switch that defaults to false. The stock Web composition in `@deepseek-ai/dsh-web-app/cua.patch.yml` inserts `ui-cua` and a `cua-runtime` group; the group mounts rows that inject `cuaEnabled` only while `ui-cua.enabled` is true.

Link the result as `@mooling0602/dsh-cua-linux` under the Desktop runtime's `node_modules`. Patch the installed `@deepseek-ai/dsh-web-app/cua.patch.yml` (or the equivalent composition layer) so the `ui-cua` row is not disabled on Linux and the `cua-runtime` group contains the following entry alongside the other platform providers:

```yaml
- id: cua-linux
  name: '@mooling0602/dsh-cua-linux'
  inject: [cuaEnabled]
  disabled: !!js process.platform !== 'linux'
  config:
    agentPreset: ptc
    screenshotTimeoutMs: 30000
```

Keep the row inside `cua-runtime` and keep `inject: [cuaEnabled]`. That is how the runtime group withdraws the provider and its tools when Computer Use is turned off. Enable `ui-cua` in the profile, or set `ui-cua.config.enabled` to true in the composition, before expecting the native provider to load. The `screenshotTimeoutMs` value shown above is optional; packaging sets it for this backend's visual provider.

[nix/default.nix](nix/default.nix) assembles the Host plugin, compiles the TypeScript seam with the pinned compiler from [nix/typescript.nix](nix/typescript.nix), and links the Rust driver built by [nix/cua-driver.nix](nix/cua-driver.nix). That driver package compiles `dsh-cua-atspi` and the sibling `dsh-cua-ui` process from [src/cua-driver](src/cua-driver/), embeds its own translations from [src/cua-driver/ui/labels.json](src/cua-driver/ui/labels.json), and wraps both executables with the runtime tools and environment: `at-spi2-core`, `dbus`, GStreamer/PipeWire, `grim`, `umbriel`, `sway`, `libxkbcommon`/`xkeyboard-config`, fontconfig and a bundled CJK font. Its install check runs the offline native contract. The plugin install check loads the compiled plugin and both locales, then exercises the driver without a display or session bus; AT-SPI must report unavailable there. Only `dist/index.js` is installed; TypeScript sources, compiler and `node_modules` are build-time inputs.

The former Python implementation, its packaging metadata and its replaced unit tests have been removed. A non-Nix launcher must provide the runtime tools and variables set by the wrapper (`PATH`, `GST_PLUGIN_SYSTEM_PATH_1_0`, `XKB_CONFIG_ROOT`, `DSH_CUA_XKBCLI`, `DSH_CUA_ATSPI_DATA`, `DSH_CUA_ATSPI_SERVICES`, `DSH_CUA_RSVG_CONVERT`, and optionally `DSH_CUA_PREVIEW_FONT`/`DSH_CUA_UI_BIN`).

## Provider and application identity

[src/index.ts](src/index.ts) registers the provider through `installCua` and compiles to `dist/index.js`. Type checking uses the upstream `CuaConfig`, `CuaBackend` and `installCua` types; [src/node-shims.d.ts](src/node-shims.d.ts) declares only the Node built-ins used here and the optional skills registry call. The compiler is TypeScript 6.0.3, pinned to the official npm tarball in [nix/typescript.nix](nix/typescript.nix). DSH manages application consent, saved grants and revocation. The `ptc` preset exposes `cua_run_code`; compositions without a preset can use the raw `cua` tool. The provider does not require MCP or a persistent driver service.

The Rust driver speaks the `NativeClient` JSONL protocol over a private channel. It discovers applications in two ways:

- **Accessibility:** GTK and Qt applications can expose elements through AT-SPI on Wayland and X11. Each handle is tied to the bus instance, unique peer, object path, PID and executable. Disconnecting invalidates handles, snapshots and frames. The driver can retry discovery and status once, but never replays input. Select the application again after a disconnect.
- **Windows:** the compositor supplies windows for processes with no AT-SPI root. A process with only empty accessibility frames can also switch to window access when selected. These handles expose window descriptions and screenshots, not synthetic elements. Element actions return `UNSUPPORTED_OPERATION`.

A desktop entry matches an application through its exact id, `StartupWMClass`, or the executable named by `TryExec`/`Exec`. A bare `Exec` name such as `dolphin` is resolved against the running executable's own directory and its sibling `bin/` before `PATH`, because `PATH` often holds a different build of the same program. Nix apps start as the package's own `.foo-wrapped` program, so a wrapper in the same directory as `foo` also matches.

Use the `id` returned by `findApps`, not a title or a translated label. The desktop entry supplies a stable application name when available; document titles can change. The authorization prompt receives `applicationIcon`; the permission list uses `applicationIcons`. Both return small 64×64 PNG data URLs from `hicolor` or `pixmaps`, preferring the executable's Nix package. An entry that only ships `scalable/apps` artwork is rendered to PNG by `rsvg-convert` from `DSH_CUA_RSVG_CONVERT` under a time limit and without a base URI; without that renderer the candidate is skipped. Unresolved executables get generic artwork. Artwork is presentation, never proof of identity.

The native driver and preview embed their own [localized labels](src/cua-driver/ui/labels.json). They use the process locale (`LC_ALL`, then `LC_MESSAGES`, then `LANG`) and fall back to English. The Host's plugin metadata is translated separately in [locale](locale/). Neither display text nor punctuation is part of the application ID.

The [Linux skill](skills/dsh-computer-use-linux.md) describes the object API. The driver also serves `permissionStatus` and `applicationIcons`. Use `getCapabilities` for the current method list. Availability flags do not prove that a particular window supports capture or that system input is approved.

## Desktop sessions

One driver can access running applications on the user's desktop and start installed applications on a separate virtual screen. Discovery alone does not start the virtual session. Selecting a stopped entry only prepares a handle; the driver starts that application after the Host approves access, so a refusal leaves no process behind. The driver tears the session down when it ends (closed stdin, or `SIGTERM` from `NativeClient`), when the compositor exits or a startup fails, and when the last application process exits while no window remains. Windows that are still open and a failed compositor query both keep the screen alive. Teardown stops the session bus as a process group, waits a shared deadline for its children, and removes the runtime directory after any portal mount disappears. The virtual screen isolates the display, input seat and buses, not files, settings or credentials.

- `sway` with `WLR_BACKENDS=headless` provides the output, window rectangles (`swaymsg -t get_tree`) and screen copies (`grim -g`). A node's `window_rect` is the client area inside `rect`, so capture and placement use the client rectangle; floating dialogs otherwise report a few pixels of server-side border. `wlr-randr`-style output resizing goes through `swaymsg output`.
- The session bus is its own `dbus-daemon`, so single-instance activation cannot resolve to a copy already running on the user's desktop.
- The accessibility bus is a second `dbus-daemon` built from `accessibility.conf`, because the upstream launcher hands the bus to `dbus-broker`, whose activation needs a systemd user manager that a headless session does not have. Clients reach it through `AT_SPI_BUS_ADDRESS`.
- The session exports `GTK_A11Y=atspi`, `NO_AT_BRIDGE=0` and `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`; without those, toolkits expose no accessible tree inside the session.

Input inside the virtual screen uses the wlroots virtual pointer and keyboard protocols, never `uinput`, because that would attach to the user's kernel seat. The session holds a keyboard and pointer for its whole lifetime: Chromium-family applications abort their Wayland connection when a seat cannot hand out both, and the Agent may never have enabled input at all. This also means virtual-screen typing and pointing do not need the system-input permission; only the shared desktop does.

The session inherits the host Qt theme, palette, plugin paths and icon settings. The driver supplies a GTK theme because a bare compositor lacks an XSettings daemon. The desktop portal's color scheme selects a white or black backdrop for transparent windows.

### Indicators and previews

The official `dsh-app-cast` and `dsh-cua-animations` components do not ship for Linux. Their capability flags remain false. The Linux driver provides its own optional layer-shell surfaces instead:

- **Desktop indicator:** a click-through frame follows the target window and a pointer marks clicks and hovers. The frame fades after 60 seconds and the pointer after 30 seconds. The annotation client sends window and pointer updates over a Unix socket. Compositors without layer-shell cannot display the overlay.
- **Virtual screen preview:** a floating panel mirrors the full screen until a window is selected, then follows that window. Drag the title bar to move it or the bottom-right corner to resize it. It preserves the aspect ratio, uses the output scale and captures frames with `grim` at 4 fps. The transparent margin passes input through. When the virtual session finishes, the driver closes the preview before dropping the session: `SIGTERM` gets a one-second grace period, then `SIGKILL`, and the child is reaped. This also removes a preview that ignores `SIGTERM`.

Both surfaces are optional. Failure to show one does not cancel the underlying operation.

## Capture and actions

`DSH_CUA_CAPTURE` selects the shared desktop capture path for AT-SPI windows at Host startup. Application consent is still required. The virtual screen uses its own compositor. Window-only handles use the compositor directly, not the portal picker.

- **`verified` (default):** only capture a single native Wayland window if its owner can be checked. `ext-foreign-toplevel-list` does not expose a PID. The first optional resolver uses Umbriel's `windows --json` to obtain the compositor's window identifier, matching the approved AT-SPI PID, title and logical size uniquely. Hidden, XWayland, missing and ambiguous targets fail closed. The image comes from `grim -T` (1.5+); the ID and application are checked again after capture. No automatic fallback to the picker. Other compositors can add a trusted resolver without changing the DSH protocol.
- **`portal` (explicit opt-in):** select exactly one window in the XDG ScreenCast picker on every request. This requires a portal reporting a window source, PipeWire and GStreamer. The portal restricts the stream but does **not** attest its AT-SPI owner. Selecting the wrong window can share its contents, even if dimensions match. These images cannot authorize point clicks. No session or restore token is retained.
- **`off`:** disable this capture path. Unknown values also disable it.

Use coordinates in pixels of the delivered screenshot. The native response keeps `coordinateSpace: "window-points"` and reports the encoded PNG's `pixelWidth`/`pixelHeight` separately from native `bounds`. DSH rc.2's `CuaCoordinates` maps screenshot pixels or relative ratios into native window points before dispatch; `Frame::point` validates those native coordinates against the placement's width and height, then applies its global origin. For example, a 1240×1344 image of an 843×914 window is valid while native input stays in `0..843` by `0..914`. Take a fresh screenshot of the same window before each point operation. A moved, resized or replaced window can invalidate the frame.

For an accessible window, a default point click uses AT-SPI hit testing and invokes the target or its immediate button parent. It cannot operate canvas content without actions. Visual windows use a pointer instead. The shared desktop requires explicit system input for this path.

`getState` returns a full tree rather than a diff. On Wayland, AT-SPI `GetExtents` may report a window-local origin such as `0,0`; `listWindows` and `getState` replace `bounds` with the global layout of the unique matching native placement (Umbriel on the Current Desktop or the private Sway tree on the Virtual Screen). A missing or ambiguous placement keeps the original extents, and internal frame validation retains the raw AT-SPI values. Raw screenshot responses likewise use the verified placement bounds. A fresh read or a changed parent chain, role or name invalidates element handles. `performAction` takes an exact advertised action name without arguments. The driver resolves blank names with `GetName` and disambiguates any remaining blanks or duplicates. Use the labels from `listActions`. `invoke` selects a default action such as click, press, activate, toggle or open, or the sole unnamed action on a button. It does not guess between multiple unnamed actions.

## Keyboard and pointer input

Application access and permission to use the system mouse and keyboard are separate decisions. The shared desktop requires the user to enable system input requests and the caller to pass `useSystemInput: true` on **each** system input operation. A previous approval does not supply the flag. On the Current Desktop, `app.activate()` asks Umbriel to focus the application's largest visible native window (or confirms that the application is already in front) and succeeds only after `focused-window --json` reports that exact window. It returns `dispatched: false` when already in front; activation is not offered on the Virtual Screen or compositors other than Umbriel. Before any Current Desktop system input, the driver verifies the foreground window through Umbriel: a different PID returns `WINDOW_NOT_FOCUSED` before `/dev/uinput` is opened, and a provided `windowId` must also match the focused window. Without Umbriel the driver returns an explicit foreground-verification error, and `permissionStatus.systemInput` requires both a usable `/dev/uinput` and Umbriel. Dispatch still proves only that input was sent to the foreground target; read fresh state afterwards.

1. **`/dev/uinput`** is the shared-desktop path. The Rust `evdev` driver creates virtual absolute pointer and keyboard devices only after target, frame and permission validation. The session user must already have permission to open the device. The device stays open across requests so held keys and buttons are released correctly. Umbriel 1.0.0 ignores wlroots virtual pointer events, so the pointer needs this path there.
2. **wlroots virtual devices** are used inside the virtual screen only, through a persistent seat connection to its private Sway compositor and a keymap compiled by `xkbcli`. They never fall back to the host kernel seat.

Without a usable channel the driver returns `UNSUPPORTED_OPERATION`. The current shared-desktop Rust path reports system input only when `/dev/uinput` can be opened and Umbriel can verify the foreground window; it has no host wlroots virtual-device fallback. Pointer positioning additionally requires verified window placement from the compositor. The current shared desktop adapter uses Umbriel IPC for placement, focus and activation. The virtual screen uses the Sway tree and its own wlroots devices, never the host's kernel seat; its input already targets the session's focused window.

Use printable US-layout ASCII for shared desktop `typeText`. The virtual keyboard can generate a Unicode keymap for each text. Clipboard paste is not supported. `pressKey` and `sendKeyEvent` accept printable US-ASCII characters, `Enter`, `Tab`, `Escape`, `Backspace`, `Delete`, `Insert`, `Space`, `Home`, `End`, `PageUp`, `PageDown`, the four `Arrow*` keys, `F1`–`F12`, and `Shift`/`Control`/`Alt`/`Meta` as modifiers.

## Runtime settings

| Variable | Purpose |
| --- | --- |
| `DSH_CUA_CAPTURE` | Select `verified`, `portal` or `off` for accessible desktop windows. |
| `DSH_CUA_UMBRIEL` | Override the Umbriel command used by the indicator and preview. |
| `DSH_CUA_VIRTUAL_SCREEN_SIZE` | Set the virtual output size, default `1280x720`. |
| `DSH_CUA_VIRTUAL_SCREEN_BG` | Override the backdrop with a `#rrggbb` color. |
| `DSH_CUA_VIRTUAL_SCREEN_GTK_THEME` | Override the inherited GTK theme. |
| `DSH_CUA_VIRTUAL_SCREEN_THEME` | Set to `0` to leave the toolkit defaults alone. |
| `DSH_CUA_INDICATOR`, `DSH_CUA_PREVIEW` | Set either to `0` to disable the corresponding surface. |
| `DSH_CUA_PREVIEW_FONT` | Choose the preview title font. |
| `DSH_CUA_DAEMON_LOG` | Save the indicator and preview processes' stderr to a file. |
| `DSH_CUA_UI_BIN` | Override the sibling `dsh-cua-ui` executable, mainly for development and tests. |
| `DSH_CUA_XKBCLI` | Override the `xkbcli` binary used to compile the virtual keyboard keymap. |

## Source layout

The repository separates the Host plugin from the native driver:

```text
src/index.ts                         DSH plugin entry source (installCua registration)
src/node-shims.d.ts                  minimal Node and optional skills declarations for tsc
src/cua-driver/
  main.rs, runtime.rs                JSONL loop, limits, cancellation and routing
  world.rs, apps.rs, launch.rs       worlds, handles, discovery, icons and launch
  atspi.rs, tree.rs                  accessibility trees, snapshots and actions
  capture.rs, visual.rs, portal.rs   verified/visual screenshots and Portal mode
  input.rs, uinput.rs, seat.rs       input policy, uinput and virtual wlroots seat
  session.rs                         private headless Sway, buses and cleanup
  overlay.rs, ui/                    layer-shell indicator, preview and clients
  ui/labels.json                     Rust-owned localized labels
  ui_main.rs                         independent dsh-cua-ui entry point
skills/                              the dsh-computer-use-linux skill
Cargo.toml, Cargo.lock               Rust package and locked dependencies
tests/                               native contract, fixtures, JS tests, Rust UI fixtures
nix/cua-driver.nix                  Rust Nix wrapper and runtime environment
nix/default.nix                      Host plugin assembly (lib.mkBackend)
nix/typescript.nix                   pinned TypeScript 6.0.3 compiler
flake.nix, flake.lock                flake entry point and locked inputs
tests/*.mjs                          black-box Node tests kept independent of TS sources
```

`nix build .#default` builds the Rust driver; `lib.mkBackend` calls [nix/default.nix](nix/default.nix) to assemble the plugin around that driver and a supplied shared CUA module. For development, `cargo build --offline --locked` creates `target/debug/dsh-cua-atspi`; the Nix wrapper supplies the runtime dependencies on `PATH` and the environment listed above. The seam can be checked or built without npm by using the pinned toolchain: `nix run .#typescript -- --noEmit -p tsconfig.json` or `nix run .#typescript -- -p tsconfig.json`, which writes `dist/index.js`. The Nix plugin build performs that compilation itself.

## Non-Nix development builds

The Rust driver and TypeScript seam also build on a regular Linux distribution with a C linker and Node.js 24. This was verified on Ubuntu 26.04.1 for x86_64 and aarch64 with distribution `rustc`/`cargo` 1.93.1 and official Node.js 24.22.3. The TypeScript compiler and shared CUA types are build-time dependencies installed in the gitignored `node_modules`; they are not shipped in the Nix output.

```sh
cargo build --release --locked
cargo test --locked --all-targets
npm install --no-save --no-package-lock --ignore-scripts typescript@6.0.3 @deepseek-ai/dsh-cua@0.3.0-rc.2
node ./node_modules/typescript/bin/tsc -p tsconfig.json --noEmit
node ./node_modules/typescript/bin/tsc -p tsconfig.json
```

The release build creates `target/release/dsh-cua-atspi` and `target/release/dsh-cua-ui`. A non-Nix deployment still has to provide the native runtime dependencies and environment variables listed in [docs/compatibility.md](docs/compatibility.md); the Nix wrapper is what packages them into a closure.

## Offline checks

Run these commands from the repository root with a patched shared module for the last command. The Rust suite mocks or uses private compositor/bus fixtures and does not touch the user's desktop. The compatibility test uses a mock native channel to exercise the real Host's Linux permission status and input approval paths.

```sh
cargo fmt --all -- --check
cargo clippy --offline --locked --all-targets -- -D warnings
cargo test --offline --locked --all-targets
node tests/native-contract.mjs target/debug/dsh-cua-atspi --pending
node --expose-internals tests/compat.mjs /absolute/path/to/patched/dsh-cua
nix run .#typescript -- --noEmit -p tsconfig.json
```

The Node tests stay JavaScript ESM: they exercise the installed `dist/index.js`, generated bundle and Rust executable rather than importing TypeScript sources. Private Rust integration fixtures are opt-in with `cargo test --offline --locked --all-targets -- --include-ignored` in a sanitized environment with the required headless tools. Real-desktop focus, multi-output placement, real Portal/uinput, layer-shell-less hosts and visual theme rendering are not covered by these offline checks.

## Live integration test

`tests/integration.mjs` is opt-in and only drives a disposable window:

```sh
node --expose-internals tests/integration.mjs /absolute/plugin/directory PID
```

Run it inside a throwaway desktop session with a `zenity --entry` fixture of that PID. It exercises the real Cordis composition, the default `cua_run_code` path, `CuaAccess.systemStatus()`, denial then approval in a fresh session, window enumeration, a rejected foreign window, text write and readback, a rejected stale snapshot, action listing, invoke and teardown. It mounts `danger-full-access` only inside that isolated test Context; the outer container is the security boundary. Set `CUA_TEST_VERIFIED_WINDOW=1` only in the isolated fixture to include a real screenshot. Optionally set `CUA_TEST_OK_PIXEL=x,y` to a known OK button position in that image to test a point click instead of `invoke`.
