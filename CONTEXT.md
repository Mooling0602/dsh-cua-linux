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

[nix/default.nix](nix/default.nix) assembles the Host plugin, compiles the TypeScript seam with the pinned compiler from [nix/typescript.nix](nix/typescript.nix), and links the Rust driver built by [nix/cua-driver.nix](nix/cua-driver.nix). That driver package compiles `dsh-cua-atspi` and the sibling `dsh-cua-ui` process from [src/cua-driver](src/cua-driver/), embeds its own translations from [src/cua-driver/ui/labels.json](src/cua-driver/ui/labels.json), and wraps both executables with the runtime tools and environment: `at-spi2-core`, `dbus`, GStreamer/PipeWire, `grim`, `sway`, `libxkbcommon`/`xkeyboard-config`, fontconfig and a bundled CJK font. `grim` and `sway` belong only to the private Virtual Screen. Current Desktop discovery and elements use AT-SPI, screenshots use the XDG desktop portal, and focus uses the driver's own desktop backends: EWMH in complete X11 sessions and the wlroots foreign-toplevel protocol when a Wayland compositor advertises it. No Umbriel executable, socket or command is required; the Wayland and X11 client libraries are compiled into the driver. Its install check runs the offline native contract. The plugin install check loads the compiled plugin and both locales, then exercises the driver without a display or session bus; AT-SPI must report unavailable there. Only `dist/index.js` is installed; TypeScript sources, compiler and `node_modules` are build-time inputs.

The former Python implementation, its packaging metadata and its replaced unit tests have been removed. A non-Nix launcher must provide the runtime tools and variables set by the wrapper (`PATH`, `GST_PLUGIN_SYSTEM_PATH_1_0`, `XKB_CONFIG_ROOT`, `DSH_CUA_XKBCLI`, `DSH_CUA_ATSPI_DATA`, `DSH_CUA_ATSPI_SERVICES`, `DSH_CUA_RSVG_CONVERT`, and optionally `DSH_CUA_PREVIEW_FONT`/`DSH_CUA_UI_BIN`). For an explicitly isolated accessibility bus, the driver honors a non-empty standard `AT_SPI_BUS_ADDRESS`; otherwise it asks the session bus for the registry address.

## Provider and application identity

[src/index.ts](src/index.ts) registers the provider through `installCua` and compiles to `dist/index.js`. Type checking uses the upstream `CuaConfig`, `CuaBackend` and `installCua` types; [src/node-shims.d.ts](src/node-shims.d.ts) declares only the Node built-ins used here and the optional skills registry call. The compiler is TypeScript 6.0.3, pinned to the official npm tarball in [nix/typescript.nix](nix/typescript.nix). DSH manages application consent, saved grants and revocation. The `ptc` preset exposes `cua_run_code`; compositions without a preset can use the raw `cua` tool. The provider does not require MCP or a persistent driver service.

Each Agent or permission query gets a private Rust process. The plugin writes one JSONL `{"type":"hello","protocol":1,"config":{...}}` line to stdin before handing the streams to `NativeClient`. This internal startup frame contains only the Linux settings below and `axTimeoutMs`, `maxResponseBytes` and `screenshotTimeoutMs` (capped at `timeoutMs`). It is limited to 8192 bytes including the newline and produces no reply. A missing or invalid frame fails startup; positional arguments are no longer accepted. Update the plugin and driver together. Subsequent frames use the unchanged `NativeClient` JSONL protocol. The driver discovers applications in two ways:

- **Accessibility:** GTK and Qt applications can expose elements through AT-SPI on Wayland and X11. Each handle is tied to the bus instance, unique peer, object path, PID and executable. Disconnecting invalidates handles, snapshots and frames. The driver can retry discovery and status once, but never replays input. Select the application again after a disconnect.
- **Window-only applications:** only inside the private Virtual Screen does the driver's Sway session supply windows for processes with no AT-SPI root. A process with only empty accessibility frames can also switch to window access there when selected. These handles expose window descriptions and screenshots, not synthetic elements. Element actions return `UNSUPPORTED_OPERATION`. The shared Current Desktop has no compositor-specific window enumerator; only AT-SPI applications are selected there.

A desktop entry matches an application through its exact id, `StartupWMClass`, or the executable named by `TryExec`/`Exec`. A bare `Exec` name such as `dolphin` is resolved against the running executable's own directory and its sibling `bin/` before `PATH`, because `PATH` often holds a different build of the same program. Nix apps start as the package's own `.foo-wrapped` program, so a wrapper in the same directory as `foo` also matches.

The wlroots protocol does not publish a PID, so the focus verifier derives candidate app IDs from the accessible application's executable, `/proc/<pid>/comm`, the first command-line argument and matching desktop entries in the XDG data directories and up to three adjacent `share/applications` ancestors. `StartupWMClass` and the entry id can contribute aliases. This mapping is only an aid to ownership: confirmation also requires a non-empty window title that is unique among all backend windows and matches exactly one visible accessibility window of the selected application, and a selected `windowId` must be that row. Missing, duplicate or stale names fail closed. A title never establishes application ownership by itself.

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

The official `dsh-app-cast` and `dsh-cua-animations` components do not ship for Linux. Their capability flags remain false. The Linux driver provides two independent, optional Wayland interfaces:

- **Desktop indicator:** a click-through layer-shell surface can draw a frame around an explicitly hinted window and a pointer marker. On the Current Desktop, the daemon's best-effort window lookup now obtains rectangles only from EWMH in complete X11 sessions. The wlroots protocol supplies no global geometry and Portal screenshots do not, so target-follow borders are unavailable on native Wayland. Current Desktop coordinate pointer input is also unavailable, so the driver does not emit pointer hints; the private protocol still supports pointer and clear events for the daemon tests and future backends. The frame fades after 60 seconds and the pointer after 30 seconds. Compositors without layer-shell cannot display the overlay.
- **Virtual screen preview:** an ordinary `xdg_toplevel` with app ID `dsh-cua-preview` mirrors the private screen or selected window. Your compositor controls placement, stacking, focus and workspaces. It can tile the window; to float it automatically, match the app ID in a window rule (Sway: `for_window [app_id="^dsh-cua-preview$"] floating enable`). Use the compositor's decorations where available; otherwise drag the title bar or resize from the lower right. Closing the preview keeps it closed for the rest of this virtual session, without closing the applications. At session end the driver stops and reaps the helper, escalating from `SIGTERM` to `SIGKILL` after one second if necessary.

The preview uses `wp_viewporter` and synchronized subsurfaces, not layer-shell. It passes the original pixels to the compositor and fits them without stretching, including on fractionally scaled outputs. Resizing reuses the last frame. A background worker runs at most one private `grim` capture at a time, up to 10 frames per second, and waits for compositor frame callbacks between updates. It does not forward input to the virtual seat. A host without the required protocols gets no preview rather than an always-on-top fallback.

Both surfaces are optional. Failure to show one does not cancel the underlying operation.

## Capture and actions

Current Desktop screenshots use the XDG desktop portal's window-only ScreenCast picker on every request. This requires a portal reporting a window source, PipeWire and GStreamer. The portal restricts the stream to the picked window but does **not** attest its AT-SPI owner. Selecting the wrong window can share its contents, even if dimensions match. These images cannot authorize point clicks. No portal session or restore token is retained. The virtual screen captures its own private compositor directly and does not use the picker.

The plugin has no separate screenshot switch. DSH controls application access; the user decides whether to share a window in the system picker. `screenRecording` reflects backend availability, not prior consent. Each call opens its own connection and ends the session after one frame. The driver requests neither persistence nor a restore token, so even back-to-back calls may prompt again. There is no automatic retry or fallback to a different provider.

User cancellation returns `SCREENSHOT_CANCELLED`, an explicit portal access denial returns `PERMISSION_DENIED`, and a missing service or window source returns `UNSUPPORTED_OPERATION`. A non-specific portal termination (response 2) returns `SCREENSHOT_FAILED`, not a claim that the user denied access. If a deadline or Host cancellation interrupts the wait, the driver sends `Request.Close` best-effort and disconnects the dedicated bus client. Other authorized AT-SPI operations do not require sharing a window.

Portal stream dimensions (when provided) and decoded PNG dimensions are checked separately against AT-SPI bounds. Both accept uniform scaling with pixel rounding, e.g. 843×914 logical points to 1265×1371 pixels at 1.5×. A `WINDOW_CHANGED` message distinguishes stream mismatch, PNG mismatch and the final AT-SPI visibility or geometry check. The last check still rejects a window moved by the picker. The [Linux skill](skills/dsh-computer-use-linux.md) covers user selection and enabling AT-SPI on request on desktops without a settings panel.

Use coordinates in pixels of the delivered screenshot. The native response keeps `coordinateSpace: "window-points"` and reports the encoded PNG's `pixelWidth`/`pixelHeight` separately from native `bounds`. DSH rc.2's `CuaCoordinates` maps screenshot pixels or relative ratios into native window points before dispatch; `Frame::point` validates those native coordinates against the placement's width and height, then applies its global origin. Take a fresh screenshot of the same window before each Virtual Screen point operation. A moved, resized or replaced window can invalidate the frame.

An element click without system input uses the selected AT-SPI element's action. A coordinate click uses the private Virtual Screen pointer and requires a verified frame; the Current Desktop offers no equivalent pointer route.

`getState` returns a full tree rather than a diff. On native Wayland, AT-SPI `GetExtents` may report a window-local origin such as `0,0`, and the generic driver does not claim to know the compositor's global window position. A complete X11 session exposes global bounds through EWMH; the Virtual Screen exposes the private Sway client rectangle as the unique placement. Only in those cases do `listWindows`, `getState` or raw screenshot responses substitute that placement for AT-SPI bounds. Missing or ambiguous placements keep the original extents, and internal frame validation retains the raw AT-SPI values. A fresh read or a changed parent chain, role or name invalidates element handles. `performAction` takes an exact advertised action name without arguments. The driver resolves blank names with `GetName` and disambiguates any remaining blanks or duplicates. Use the labels from `listActions`. `invoke` selects a default action such as click, press, activate, toggle or open, or the sole unnamed action on a button. It does not guess between multiple unnamed actions.

## Keyboard and pointer input

Application access and permission to use system input are separate decisions. The shared desktop requires the user to enable system input requests and the caller to pass `useSystemInput: true` on **each** system input operation. A previous approval does not supply the flag. Foreground authority comes from the internal desktop backend, never from AT-SPI's toolkit-dependent `ACTIVE` bit. AT-SPI supplies the selected application's identity, visible window rows and title. Before each Current Desktop keyboard or text request, the driver requires one active non-minimized window. It checks the app ID and unique title on wlroots, or the PID on X11 with an additional title and size match when a window ID was supplied. No active window returns `WINDOW_NOT_FOCUSED`; multiple active windows, ambiguous matches or no supported backend fail closed. The driver verifies focus before creating a device and again after the 250 ms discovery delay, before sending the first event. This does not lock focus during typing. `permissionStatus.systemInput` requires a readable accessibility registry, permission to open `/dev/uinput` and a desktop backend. It does not guarantee that a particular application can be focused. Read fresh state after dispatch.

On the Current Desktop, `app.activate()` selects the largest visible accessible window of the application and opens the backend. If that application is already the backend's verified foreground owner it returns `dispatched: false, foregroundChanged: false` with the matching accessible `windowId` when one can be identified.

In a complete X11 session, the driver locates a unique visible client by PID, preferring an exact title and size match for the selected accessible row. It sends `_NET_ACTIVE_WINDOW` to the window manager and polls until EWMH reports that exact X11 window active. In a supported Wayland session, activation and input verification both require a matching app ID and a non-empty title unique among backend windows and among visible accessible rows for that application. The driver sends `activate(seat)` through the foreign-toplevel protocol and polls that backend for the same opaque toplevel ID for at most two seconds. Success therefore means the desktop authority made that backend window active, not merely that a request was written. X11 detection is disabled when a Wayland display is present, including XWayland sessions.

There is no separate GNOME Shell or KWin Wayland adapter, and no desktop-neutral activation API. A Wayland compositor that does not advertise exactly one `zwlr_foreign_toplevel_manager_v1` and one `wl_seat`, or whose names cannot be mapped unambiguously, returns `UNSUPPORTED_OPERATION` or `FOREGROUND_FAILED`. GNOME and KDE Wayland focus behavior has not been validated even when their accessibility and portal services work. Activation is not offered on the Virtual Screen.

System keyboard and text input require an accessible target and a verified foreground desktop window. System coordinate pointer operations also require a fresh verified window frame. Current Desktop portal screenshots are not such a frame, so coordinate clicks and pointer moves via system input are unavailable there and return `SCREENSHOT_REQUIRED`; taking another Portal screenshot cannot make them available. Accessible AT-SPI element actions and `setValue` remain usable, as does keyboard input only when a supported desktop backend is present and confirms the foreground target. The Virtual Screen retains its full pointer and keyboard path.

1. **`/dev/uinput`** is the shared-desktop path. The Rust `evdev` driver creates virtual absolute pointer and keyboard devices only after target, foreground and permission validation. The session user must already have permission to open the device. The device stays open across requests so held keys and buttons are released correctly.
2. **wlroots virtual devices** are used inside the virtual screen only, through a persistent seat connection to its private Sway compositor and a keymap compiled by `xkbcli`. They never fall back to the host kernel seat.

Without a usable channel the driver returns `UNSUPPORTED_OPERATION`. The shared-desktop path has no host wlroots virtual-device fallback: AT-SPI supplies elements, the internal X11 or wlroots backend supplies focus authority, and Portal supplies screenshots only. The virtual screen uses the Sway tree and its own wlroots devices, never the host's kernel seat; its input already targets the session's focused window.

Use printable US-layout ASCII for shared desktop `typeText`. The virtual keyboard can generate a Unicode keymap for each text. Clipboard paste is not supported. `pressKey` and `sendKeyEvent` accept printable US-ASCII characters, `Enter`, `Tab`, `Escape`, `Backspace`, `Delete`, `Insert`, `Space`, `Home`, `End`, `PageUp`, `PageDown`, the four `Arrow*` keys, `F1`–`F12`, and `Shift`/`Control`/`Alt`/`Meta` as modifiers.

## Runtime settings

Set these fields in the `cua-linux` row's `config`, alongside the shared CUA options. The Linux Schema extends the upstream `CuaConfigFields`. **Migration:** the old `DSH_CUA_CAPTURE`, `DSH_CUA_INDICATOR`, `DSH_CUA_PREVIEW` and `DSH_CUA_VIRTUAL_SCREEN_*` switches are no longer read. Remove any experimental `capture` setting; neither `capture: 'off'` nor an environment variable disables the picker. To decline a Current Desktop screenshot, cancel window sharing in the portal.

```yaml
config:
  indicator: true
  preview: false
  virtualScreen:
    width: 1600
    height: 900
    background: '#202020'
    theme: true
    gtkTheme: 'Adwaita:dark'
```

| Field | Purpose |
| --- | --- |
| `screenshotTimeoutMs` | Linux defaults to 30000 ms including selection time, capped by `timeoutMs`. This is a request deadline, not an authorization lifetime. |
| `indicator`, `preview` | Booleans, both default to `true`. Disable either surface independently. |
| `virtualScreen.width`, `virtualScreen.height` | Integer pixels, default `1280` and `720`. Each must be 1–16384 and the product at most 40 million. |
| `virtualScreen.background` | Optional `#rrggbb` backdrop. Otherwise follow the host color scheme. |
| `virtualScreen.theme` | Default `true`. Set to `false` to skip GTK theme selection and leave the inherited environment alone. |
| `virtualScreen.gtkTheme` | Optional GTK theme override when `theme` is enabled. |

These path overrides are for direct driver launches or a trusted wrapper only. The plugin does not forward them from the Host:

| Variable | Purpose |
| --- | --- |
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
  capture.rs, visual.rs, portal.rs   screenshot validation, private visual windows and Portal capture
  desktop.rs, desktop/wlroots.rs     internal focus backend and direct foreign-toplevel protocol client
  x11.rs                             standard EWMH geometry and activation for complete X11 sessions
  input.rs, uinput.rs, seat.rs       input policy, uinput and virtual wlroots seat
  session.rs                         private headless Sway, buses and cleanup
  overlay.rs, ui/                    layer-shell indicator, preview and clients
  ui/labels.json                     Rust-owned localized labels
  ui_main.rs                         independent dsh-cua-ui entry point
skills/                              the dsh-computer-use-linux skill
Cargo.toml, Cargo.lock               Rust package and locked dependencies
tests/                               native contract, fixtures, JS tests, private Rust desktop/UI fixtures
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
npm install --no-save --no-package-lock --ignore-scripts typescript@6.0.3 @deepseek-ai/dsh-cua@0.3.0-rc.2 @deepseek-ai/schemastery@3.20.0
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

The Node tests stay JavaScript ESM: they exercise the installed `dist/index.js`, generated bundle and Rust executable rather than importing TypeScript sources. Private Rust integration fixtures are opt-in with `cargo test --offline --locked --all-targets -- --include-ignored` in a sanitized environment with the required headless tools. `tests/desktop_private.rs` starts its own headless Umbriel, private session and accessibility D-Bus daemons, and two Zenity fixtures, then verifies protocol discovery, capability gating, activation, the idempotent repeat and foreground rejection through the real driver. It probes `/dev/uinput` access for the capability assertion but never creates a uinput device or emits an input event, connects to the user's compositor or buses, or exercises the Host input path. Real X11 EWMH, multi-output placement, real Portal/uinput, GNOME/KDE Wayland focus, layer-shell-less hosts and visual theme rendering are not covered by these offline checks.

## Packaged Host integration

Prefer the [private desktop fixture](tests/fixtures/README.md#私有-headless-umbriel-回归). With Node 24 and a trusted plugin assembled against the patched rc.2 provider, run:

```sh
DSH_CUA_TEST_PLUGIN=/absolute/plugin/directory cargo test --offline --locked --test desktop_private -- --ignored --nocapture
```

This adds a Cordis Host inside the disposable session with system input blocked. The earlier mock portal has already disconnected. A valid screenshot request must report the missing service without disrupting activation, repeat activation or AT-SPI editing. Only the expected Zenity window closes. No user profile is mounted. A private compositor is not a filesystem or kernel sandbox.

For manual coverage **only in a separately isolated desktop**, the same script also accepts an existing disposable window:

```sh
node --expose-internals tests/integration.mjs /absolute/plugin/directory PID
```

Use a `zenity --entry` fixture of that PID. Both modes exercise the real Cordis composition, the `cua_run_code` path, `CuaAccess.systemStatus()`, denial then approval in a fresh session, window enumeration, a rejected foreign window, text write and readback, a rejected stale snapshot, action listing, accessible invoke and teardown. The test mounts `danger-full-access` only inside its test Context. Set `CUA_TEST_PORTAL_WINDOW=1` only in the manual isolated fixture to include a real portal screenshot; this optional check expects a human to select the fixture window. Point clicks are not tested through portal screenshots because they do not attest window ownership.
