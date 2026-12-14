# Maintaining dsh-cua-linux

This is a downstream Computer Use provider for DeepSeek Harness (DSH) Desktop on x86_64 Linux. The current integration targets DSH `0.3.0-rc.2`. See the [user guide](README.md) for everyday use and the [compatibility guide](docs/compatibility.md) for the upstream blockers and patch checks.

## Packaging contract

The default flake package builds the native helper, not Desktop. For a complete distribution, prepare a writable copy of `@deepseek-ai/dsh-cua` with its dependency links, run `node compat/apply.mjs /absolute/path/to/copy` once with Node 24, and give that same patched module to the built-in `ui-cua` plugin and the Linux provider. Separate copies will not share `CuaAccess`.

```nix
pkgs.callPackage ./default.nix {
  provider = cuaShared;
}
```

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

[default.nix](default.nix) assembles the Host plugin and links the helper from [helper.nix](helper.nix). The wrapper supplies Python with dbus-python, PyGObject, Pillow and pywayland, plus the native capture, input and virtual screen dependencies. Its install check loads the plugin and both locales, then exercises the helper without a display or session bus. AT-SPI must report unavailable in that environment.

`pyproject.toml` also installs the helper as a normal Python package with a `dsh-cua-atspi` console script. A non-Nix launcher still has to provide the runtime variables that `helper.nix` sets (`PATH`, `GI_TYPELIB_PATH`, `GST_PLUGIN_SYSTEM_PATH_1_0`, `XKB_CONFIG_ROOT` and optionally `DSH_CUA_ATSPI_DATA`/`DSH_CUA_ATSPI_SERVICES`).

## Provider and application identity

[src/index.js](src/index.js) registers the provider through `installCua`. DSH manages application consent, saved grants and revocation. The `ptc` preset exposes `cua_run_code`; compositions without a preset can use the raw `cua` tool. The provider does not require MCP or a persistent driver service.

The Python helper speaks the `NativeClient` JSONL protocol over a private channel. It discovers applications in two ways:

- **Accessibility:** GTK and Qt applications can expose elements through AT-SPI on Wayland and X11. Each handle is tied to the bus instance, unique peer, object path, PID and executable. Disconnecting invalidates handles, snapshots and frames. The helper can retry discovery and status once, but never replays input. Select the application again after a disconnect.
- **Windows:** the compositor supplies windows for processes with no AT-SPI root. A process with only empty accessibility frames can also switch to window access when selected. These handles expose window descriptions and screenshots, not synthetic elements. Element actions return `UNSUPPORTED_OPERATION`.

A desktop entry matches an application through its exact id, `StartupWMClass`, or the executable named by `TryExec`/`Exec`. A bare `Exec` name such as `dolphin` is resolved against the running executable's own directory and its sibling `bin/` before `PATH`, because `PATH` often holds a different build of the same program. Nix apps start as the package's own `.foo-wrapped` program, so a wrapper in the same directory as `foo` also matches.

Use the `id` returned by `findApps`, not a title or a translated label. The desktop entry supplies a stable application name when available; document titles can change. The authorization prompt receives `applicationIcon`; the permission list uses `applicationIcons`. Both return small 64×64 PNG data URLs from `hicolor` or `pixmaps`, preferring the executable's Nix package. An entry that only ships `scalable/apps` artwork is rendered to PNG by `rsvg-convert` from `DSH_CUA_RSVG_CONVERT` under a time limit and without a base URI; without that renderer the candidate is skipped. Unresolved executables get generic artwork. Artwork is presentation, never proof of identity.

The native helper and preview share [localized labels](src/python/cua_linux/labels.json). They use the process locale (`LC_ALL`, then `LC_MESSAGES`, then `LANG`) and fall back to English. The Host's plugin metadata is translated separately in [locale](locale/). Neither display text nor punctuation is part of the application ID.

The [Linux skill](skills/dsh-computer-use-linux.md) describes the object API. The helper also serves `permissionStatus` and `applicationIcons`. Use `getCapabilities` for the current method list. Availability flags do not prove that a particular window supports capture or that system input is approved.

## Desktop sessions

One helper can access running applications on the user's desktop and start installed applications on a separate virtual screen. Discovery alone does not start the virtual session. Selecting a stopped entry only prepares a handle; the helper starts that application after the Host approves access, so a refusal leaves no process behind. The helper tears the session down when it ends (closed stdin, or `SIGTERM` from `NativeClient`), when the compositor exits or a startup fails, and when the last application process exits while no window remains. Windows that are still open and a failed compositor query both keep the screen alive. Teardown stops the session bus as a process group, waits a shared deadline for its children, and removes the runtime directory after any portal mount disappears. The virtual screen isolates the display, input seat and buses, not files, settings or credentials.

- `sway` with `WLR_BACKENDS=headless` provides the output, window rectangles (`swaymsg -t get_tree`) and screen copies (`grim -g`). A node's `window_rect` is the client area inside `rect`, so capture and placement use the client rectangle; floating dialogs otherwise report a few pixels of server-side border. `wlr-randr`-style output resizing goes through `swaymsg output`.
- The session bus is its own `dbus-daemon`, so single-instance activation cannot resolve to a copy already running on the user's desktop.
- The accessibility bus is a second `dbus-daemon` built from `accessibility.conf`, because the upstream launcher hands the bus to `dbus-broker`, whose activation needs a systemd user manager that a headless session does not have. Clients reach it through `AT_SPI_BUS_ADDRESS`.
- The session exports `GTK_A11Y=atspi`, `NO_AT_BRIDGE=0` and `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`; without those, toolkits expose no accessible tree inside the session.

Input inside the virtual screen uses the wlroots virtual pointer and keyboard protocols, never `uinput`, because that would attach to the user's kernel seat. The session holds a keyboard and pointer for its whole lifetime: Chromium-family applications abort their Wayland connection when a seat cannot hand out both, and the Agent may never have enabled input at all. This also means virtual-screen typing and pointing do not need the system-input permission; only the shared desktop does.

The session inherits the host Qt theme, palette, plugin paths and icon settings. The helper supplies a GTK theme because a bare compositor lacks an XSettings daemon. The desktop portal's color scheme selects a white or black backdrop for transparent windows.

### Indicators and previews

The official `dsh-app-cast` and `dsh-cua-animations` helpers do not ship for Linux. Their capability flags remain false. The Linux helper provides its own optional layer-shell surfaces instead:

- **Desktop indicator:** a click-through frame follows the target window and a pointer marks clicks and hovers. The frame fades after 60 seconds and the pointer after 30 seconds. The annotation client sends window and pointer updates over a Unix socket. Compositors without layer-shell cannot display the overlay.
- **Virtual screen preview:** a floating panel mirrors the full screen until a window is selected, then follows that window. Drag the title bar to move it or the bottom-right corner to resize it. It preserves the aspect ratio, uses the output scale and captures frames with `grim` at 4 fps. The transparent margin passes input through.

Both surfaces are optional. Failure to show one does not cancel the underlying operation.

## Capture and actions

`DSH_CUA_CAPTURE` selects the shared desktop capture path for AT-SPI windows at Host startup. Application consent is still required. The virtual screen uses its own compositor. Window-only handles use the compositor directly, not the portal picker.

- **`verified` (default):** only capture a single native Wayland window if its owner can be checked. `ext-foreign-toplevel-list` does not expose a PID. The first optional resolver uses Umbriel's `windows --json` to obtain the compositor's window identifier, matching the approved AT-SPI PID, title and logical size uniquely. Hidden, XWayland, missing and ambiguous targets fail closed. The image comes from `grim -T` (1.5+); the ID and application are checked again after capture. No automatic fallback to the picker. Other compositors can add a trusted resolver without changing the DSH protocol.
- **`portal` (explicit opt-in):** select exactly one window in the XDG ScreenCast picker on every request. This requires a portal reporting a window source, PipeWire and GStreamer. The portal restricts the stream but does **not** attest its AT-SPI owner. Selecting the wrong window can share its contents, even if dimensions match. These images cannot authorize point clicks. No session or restore token is retained.
- **`off`:** disable this capture path. Unknown values also disable it.

Use coordinates in pixels of the delivered screenshot. The Host maps them to window units, accounting for fractional scaling and downsampling. Take a fresh screenshot of the same window before each point operation. A moved, resized or replaced window can invalidate the frame.

For an accessible window, a default point click uses AT-SPI hit testing and invokes the target or its immediate button parent. It cannot operate canvas content without actions. Visual windows use a pointer instead. The shared desktop requires explicit system input for this path.

`getState` returns a full tree rather than a diff. Missing global bounds may appear as zero on Wayland. A fresh read or a changed parent chain, role or name invalidates element handles. `performAction` takes an exact advertised action name without arguments. The helper resolves blank names with `GetName` and disambiguates any remaining blanks or duplicates. Use the labels from `listActions`. `invoke` selects a default action such as click, press, activate, toggle or open, or the sole unnamed action on a button. It does not guess between multiple unnamed actions.

## Keyboard and pointer input

Application access and permission to use the system mouse and keyboard are separate decisions. The shared desktop requires the user to enable system input requests and the caller to pass `useSystemInput: true` on **each** system input operation. A previous approval does not supply the flag. The backend cannot activate a window. Check focus before typing and read the result afterwards: dispatch does not prove that the intended application received the event.

1. **`/dev/uinput`** is preferred on the shared desktop. The session user must already have permission to open it. The compositor sees a kernel input device, not an application-scoped action. Umbriel 1.0.0 ignores wlroots virtual pointer events, so the pointer needs this path there.
2. **wlroots virtual devices** (`zwp_virtual_keyboard_v1` + `zwlr_virtual_pointer_v1`) through pywayland, with a keymap compiled by `xkbcli` from `xkeyboard-config`. Used when `/dev/uinput` is unavailable.

Without a usable channel the helper returns `UNSUPPORTED_OPERATION`. Pointer positioning additionally requires verified window placement from the compositor. The current shared desktop adapter uses Umbriel IPC. The virtual screen uses the Sway tree and its own wlroots devices, never the host's kernel seat.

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

## Source layout

The repository separates the Host plugin from the native helper:

```text
src/index.js                         DSH plugin entry (installCua registration)
src/python/cua_linux/
  cli.py, desktop.py, world.py       JSONL loop, AT-SPI/visual provider, worlds
  constants.py, errors.py, util.py   protocol constants and small helpers
  input/                             uinput, wlroots virtual input, seat channels
  capture/                           portal and compositor single-window capture
  session/                           headless virtual screen
  ui/                                indicator, preview and layer-shell overlay
  protocols/                         generated pywayland protocol bindings
skills/                              the dsh-computer-use-linux skill
tests/                               Python unit tests and opt-in JS tests
helper.nix, default.nix              Nix wrapper and Host package assembly
pyproject.toml                       standard Python package metadata
```

Run the helper directly with `PYTHONPATH=src/python python3 -m cua_linux`; the Nix wrapper does the same from an isolated interpreter with the runtime dependencies on `PATH`.

## Offline checks

Run these commands from the repository root with the helper's Python dependencies and a patched shared module. The Python suite mocks the virtual session. The compatibility test uses a mock native channel to exercise the real Host's Linux permission status and input approval paths. Neither needs a desktop session.

```sh
PYTHONPATH=src/python python3 -B -m unittest discover -s tests -p 'test_*.py'
node --expose-internals tests/compat.mjs /absolute/path/to/patched/dsh-cua
```

## Live integration test

`tests/integration.mjs` is opt-in and only drives a disposable window:

```sh
node --expose-internals tests/integration.mjs /absolute/plugin/directory PID
```

Run it inside a throwaway desktop session with a `zenity --entry` fixture of that PID. It exercises the real Cordis composition, the default `cua_run_code` path, `CuaAccess.systemStatus()`, denial then approval in a fresh session, window enumeration, a rejected foreign window, text write and readback, a rejected stale snapshot, action listing, invoke and teardown. It mounts `danger-full-access` only inside that isolated test Context; the outer container is the security boundary. Set `CUA_TEST_VERIFIED_WINDOW=1` only in the isolated fixture to include a real screenshot. Optionally set `CUA_TEST_OK_PIXEL=x,y` to a known OK button position in that image to test a point click instead of `invoke`.
