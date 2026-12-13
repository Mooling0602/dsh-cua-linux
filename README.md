# dsh-cua-linux

An experimental Linux backend for the **Computer use** bundle in DeepSeek
Harness Desktop. This is a downstream integration, not an official DeepSeek
package or a standalone plugin to install into a profile.

`cua-linux` registers through DSH's own `installCua` API, the same entry point
the official macOS and Windows providers use. It therefore keeps the shared
behaviour of Computer Use: per-application consent, revocation, saved grants,
`cua_run_code` in the `ptc` preset, the raw `cua` tool in a preset-free
composition and the Linux permission panel. It does not use MCP and does not
run a separate driver daemon.

Window previews (`dsh-app-cast`) and operation animations
(`dsh-cua-animations`) are **not** available on Linux: both ship native
helpers only for macOS and Windows (Swift/.NET animator, and a cast helper
built against the LibreOffice Kit producer SDK). The provider therefore
reports `previewAvailable` and `animationsAvailable` as false, and no border,
virtual pointer or floating preview appears.

Operations go to applications through **AT-SPI**, the accessibility bus that
GTK/Qt applications already expose on Wayland and X11. The `cua_linux` package
opens a private D-Bus connection per Agent and speaks the native JSONL
protocol that DSH's `NativeClient` expects. Every application handle is bound to the
accessibility bus instance, the application's unique bus name, its object path
and its PID, so a restarted application asks for consent again. A lost AT-SPI
connection invalidates all handles and snapshots. Discovery and status checks
retry once on a fresh bus. Select the app again before reading or acting on it;
the helper never replays an input request after losing its connection.

Applications with no AT-SPI application object (custom toolkits such as
WeChat, Electron shells, games) are discovered from the compositor's window
list instead. Their handles are window-level: `listWindows`, `getState`,
`screenshot` and coordinate `click` work, while element operations are refused
with `UNSUPPORTED_OPERATION`. They are named with `（真机·视觉）` or
`（虚拟屏·视觉）`; a screenshot is required before each point operation, and the
frame is invalidated when the window moves, resizes or is replaced.
An AT-SPI application whose frames expose no readable child node (for example
an Electron window with accessibility disabled) is downgraded to the same
window-level handle when it is selected.

Supported: `getCapabilities`, `permissionStatus`, `listApps`, `findApps`,
`getApp`, `listWindows`, `getState`, `listActions`, `getActionSchema`,
`performAction`, `invoke`, `click` (element or coordinate), `setValue`
(editable text only), `screenshot` on supported desktops, `typeText`,
`pressKey`, `sendKeyEvent`, `mouseMove`, `toggleMouse` and
`applicationIcons`.

## Two worlds: the shared desktop and a virtual screen

A helper process serves both worlds at once, so the agent can take over an
application that is already open and still run work on a screen of its own.

- **Shared desktop (`真机`)**: the user's compositor and accessibility bus.
  Discovery lists only applications that are already running, and every
  observation, screenshot and input event lands on the user's real screen.
- **Virtual screen (`虚拟屏`)**: a headless wlroots session the helper owns,
  with its own `XDG_RUNTIME_DIR`, session bus, accessibility bus, seat and
  fixed-size output. Installed applications that are listed as not running are
  started here on demand (`getApp`), and nothing the agent does inside it can
  reach the user's pointers, focus or windows. Applications there still use
  the user's own files and settings: it is a screen, not a data sandbox.

Application names carry the world they belong to. The virtual screen starts
on first use, not at helper startup, and is torn down with the helper. Its
compositor, session bus and accessibility bus are chosen at runtime:

- `sway` with `WLR_BACKENDS=headless` provides the output, window rectangles
  (`swaymsg -t get_tree`) and screen copies (`grim -g`). `wlr-randr`-style
  output resizing goes through `swaymsg output`.
- The session bus is its own `dbus-daemon`, so single-instance activation
  cannot resolve to a copy already running on the user's desktop.
- The accessibility bus is a second `dbus-daemon` built from
  `accessibility.conf`, because the upstream launcher hands the bus to
  `dbus-broker`, whose activation needs a systemd user manager that a headless
  session does not have. Clients reach it through `AT_SPI_BUS_ADDRESS`.
- The session exports `GTK_A11Y=atspi`, `NO_AT_BRIDGE=0` and
  `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`; without those, toolkits expose no
  accessible tree inside the session.

Input inside the virtual screen uses the wlroots virtual pointer and keyboard
protocols, never `uinput`, because that would attach to the user's kernel seat.
The session holds a keyboard and pointer for its whole lifetime: Chromium-family
applications abort their Wayland connection when a seat cannot hand out both,
and the Agent may never have enabled input at all. This also means virtual-screen
typing and pointing do not need the system-input permission; only the shared
desktop does.
The shared desktop keeps the `uinput`-first device from the section below. Set
`DSH_CUA_VIRTUAL_SCREEN_SIZE` (default `1280x720`) to change the virtual
screen's size.

Applications keep the user's own look. The session inherits the host
environment, so Qt applications use the same `QT_QPA_PLATFORMTHEME` integration
(qt5ct/qt6ct), plugin path, palette and icon theme as the shared desktop. GTK
applications are handed the host theme as `GTK_THEME`, read from
`org.gnome.desktop.interface gtk-theme` (with the `-dark` variant when the
desktop prefers dark), because a bare compositor has no xsettings daemon to ask
and GTK's dconf backend cannot reach the virtual screen's bus. Set
`DSH_CUA_VIRTUAL_SCREEN_GTK_THEME` to force a name, or
`DSH_CUA_VIRTUAL_SCREEN_THEME=0` to leave toolkit defaults alone.

The virtual world has no window-position protocol of its own beyond sway's
tree, so coordinates come from the compositor's rectangles rather than from a
toolkit; the accessibility bus confirms ownership before any capture or click.

## Showing the user what the agent does

Both worlds explain themselves on the user's screen:

- **Indicator (shared desktop)**: while the helper works in a window there, a
  cobalt frame follows that window and a virtual pointer marks the point the
  agent clicks or hovers. Both are layer-shell surfaces on the overlay layer
  with an empty input region: they never take focus, never swallow a click and
  never appear in the window list. The frame fades 60 s after the last action
  and the pointer after 30 s. `cua_linux.ui.indicator` is a separate process
  against the user's compositor; `cua_linux.ui.annotate` pushes window identity
  and pointer points over a Unix socket and disables itself when the compositor
  has no `zwlr_layer_shell_v1`.
- **Preview (virtual screen)**: `cua_linux.ui.preview` is a floating window on the
  user's screen that mirrors the virtual one, so work done behind the scenes
  can be watched without switching desktop. It shows the whole virtual screen
  until the agent works in one window, then it switches to that window alone,
  captured at its own resolution and aspect ratio and titled `KWrite (虚拟屏)`
  or `微信（虚拟屏）`: an ASCII name gets a space and ASCII brackets, a Chinese
  name full-width brackets, whose side bearings already separate them. Drag its
  title bar to move it and drag the bottom-right grip to resize it, with the
  shown content's ratio locked (content 320-760 px wide, at most 640 px tall),
  so the image never stretches, and the window slides back inside the screen
  when it grows near an edge. The buffer is rendered at the output's integer
  scale (2x on a 1.5x screen) and is never upscaled past 1:1, so mirrored text
  stays crisp. Input is limited to the panel itself, so the transparent margin
  around it stays click-through. Frames come from `grim` in the virtual
  screen's environment at 4 fps; the panel exits with the helper.

The virtual screen paints a solid backdrop behind its windows: `#ffffff` in
light mode and `#000000` in dark mode, read from the desktop portal's
`color-scheme` key. Transparent or blur-behind applications such as terminals
otherwise show the compositor's grey through their own surfaces. Set
`DSH_CUA_VIRTUAL_SCREEN_BG` to a `#rrggbb` value to force one, and
`DSH_CUA_INDICATOR=0` or `DSH_CUA_PREVIEW=0` to switch either surface off.
Both daemons are best-effort: any failure leaves the operation untouched. Set
`DSH_CUA_DAEMON_LOG` to a file path to keep their stderr.

## Window images and clicks (0.3.0)

`DSH_CUA_CAPTURE` is a launch-time environment variable for the Desktop Host.
`screenRecording` on Linux reports availability, not a persistent OS grant.
The DSH application decision still comes first. No capture path uses the full
desktop, a cropped monitor, the clipboard, a virtual pointer or RemoteDesktop.

- **`verified` (default):** only capture a single native Wayland window if its
  owner can be checked. `ext-foreign-toplevel-list` does not expose a PID.
  The first optional resolver uses Umbriel's `windows --json` to obtain the
  compositor's window identifier, matching the approved AT-SPI PID, title and
  logical size uniquely. Hidden, XWayland, missing and ambiguous targets fail
  closed. The image comes from `grim -T` (1.5+); the ID and application are
  checked again after capture. No automatic fallback to the picker. Other
  compositors can add a trusted resolver without changing the DSH protocol.
- **`portal` (explicit opt-in):** select exactly one window in the XDG
  ScreenCast picker on every request. This requires a portal reporting a
  window source, PipeWire and GStreamer. The portal restricts the stream but
  does **not** attest its AT-SPI owner. Selecting the wrong window can share
  its contents, even if dimensions match. These images cannot authorize point
  clicks. No session or restore token is retained.
- **`off`:** AT-SPI only. Unrecognized values also disable capture.

In verified mode the Host converts pixels from the **delivered** screenshot
to window units, including fractional scaling and model downsampling. A point
click consumes one fresh verified frame, checks window identity again, and
uses AT-SPI `GetAccessibleAtPoint` inside that window. It invokes the hit
element or a label's immediate button parent. It is not mouse injection:
`SetFocus`-only buttons and canvas contents without actions still cannot be
clicked. Read back the result before acting again. Prefer element IDs.

The authorization prompt receives `applicationIcon`; the permission list
uses `applicationIcons`. Both return small PNG data URLs from `hicolor` or
`pixmaps`, preferring the executable's Nix package, with generic artwork
for unresolved executables. Artwork is presentation, never proof of identity.

## System input (opt-in)

Keyboard and pointer injection on the **shared desktop** is off until the user
enables **Allow requests to use the system mouse and keyboard** in the Computer
use settings. The provider advertises `systemInput` so that switch exists, but
it starts blocked. Once enabled, the Host marks each request with
`useSystemInput: true`; the helper refuses real-desktop input without that flag.
The virtual screen is separate: its own seat is always usable, so `typeText`
and `pressKey` there never need the switch. The provider always advertises
`keyboard`, because the virtual screen can receive keystrokes.

Two backends exist, chosen at runtime:

1. **`/dev/uinput`** (preferred). A kernel-level device the compositor sees as
   real hardware. It works on Wayland, X11 and any compositor, and needs no
   compositor protocol at all. The session user must be able to open
   `/dev/uinput` (group `uinput`, or an equivalent udev rule such as
   `MODE="0660", GROUP="uinput"`). This is the only path that reaches
   applications on compositors that ignore the wlroots virtual-device
   protocols, e.g. Umbriel 1.0.0, which accepts `zwp_virtual_keyboard_v1` but
   silently drops `zwlr_virtual_pointer_v1` events.
2. **wlroots virtual devices** (`zwp_virtual_keyboard_v1` +
   `zwlr_virtual_pointer_v1`) through pywayland, with a keymap compiled by
   `xkbcli` from `xkeyboard-config`. Used when `/dev/uinput` is unavailable.

Either way the channel is reported as unavailable with
`UNSUPPORTED_OPERATION` when neither backend is usable; it never falls back to
another injection path.

Because uinput is a kernel device, the compositor cannot tell it from a
physical mouse: there is no per-application consent at that layer. The
provider still requires an approved application handle for every operation,
and `click` with `useSystemInput` still requires a fresh verified frame.

`typeText` and `paste` are keyboard-only (paste is unsupported: no clipboard
bridge), so they need `appHandle`. In the virtual screen `typeText` accepts
arbitrary Unicode by uploading a one-key-per-character keymap; on the shared
desktop it is limited to printable US-ASCII and other text needs the
application's own paste UI. `pressKey` and `sendKeyEvent` accept
printable US-ASCII characters, `Enter`, `Tab`, `Escape`, `Backspace`,
`Delete`, `Insert`, `Space`, `Home`, `End`, `PageUp`, `PageDown`, the four
`Arrow*` keys, `F1`–`F12`, and `Shift`/`Control`/`Alt`/`Meta` as modifiers.
Non-ASCII text is rejected before anything is sent.

Pointer operations need the window's **screen position**, which Wayland does
not give to clients. `mouseMove`, `toggleMouse` and `click` with
`useSystemInput` therefore require a compositor that publishes window
placement through the same verified provider used for screenshots (currently
Umbriel's IPC). Everywhere else they refuse instead of clicking blind.

Always confirm the effect on the next screenshot: an application may accept
input yet ignore it (a compositor/focus question the provider cannot detect).

## Limitations

There is no window activation, and the shared desktop cannot launch anything:
only applications listed as not running can be started, and they start inside
the virtual screen. System input is opt-in as described above. On Umbriel the pointer works only through `/dev/uinput`;
its own compositor protocol path is dead. `getState` returns a full tree, not a
diff, and reports global window bounds as `0` when the toolkit does not expose
them on Wayland. Element handles are rejected as `STALE_SNAPSHOT` after any
new read, when their parent chain changed, or when the role or name changed.
`performAction` accepts only an exact advertised action name without an
argument. When a bulk action name is blank (e.g. Chrome), the helper asks
`GetName` for the canonical name at that index. Remaining blank or duplicate
names get unique labels such as `action0`; use exactly what `listActions`
returns. `invoke` uses click, press, activate, toggle or open, or the sole
unnamed action on a button. It does not guess between multiple unnamed actions
or default to an unrelated first action such as `window.close`.

This backend never falls back to desktop-wide input. Applications without
AT-SPI (electron apps started with accessibility disabled, most terminals,
games, canvas-only UIs) are simply out of reach.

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
skills/                              the dsh-cua-linux-doc skill
tests/                               Python unit tests and opt-in JS tests
helper.nix, default.nix              Nix wrapper and Host package assembly
pyproject.toml                       standard Python package metadata
```

Run the helper directly with `PYTHONPATH=src/python python3 -m cua_linux`;
the Nix wrapper does the same from an isolated interpreter with the runtime
dependencies on `PATH`.

## Packaging

Target: x86_64 Linux, DSH 0.3.0-rc.1. The flake's default package is the
wrapper around the D-Bus helper (Python with `dbus-python`, PyGObject and
Pillow; grim and GStreamer with PipeWire) plus the virtual-screen runtime:
`sway`, `dbus` (session and accessibility buses) and `at-spi2-core` (registry
and accessibility service files). To assemble the
Host component, pass the shared CUA package directory, including its
dependency links:

```nix
pkgs.callPackage ./default.nix {
  provider = cuaShared;
}
```

Link the result as `@mooling0602/dsh-cua-linux` under the Desktop bundle's
`node_modules`, declare the dependency, add `linux` to its supported platforms,
and insert the following entry alongside the other platform providers:

```yaml
- id: cua-linux
  name: '@mooling0602/dsh-cua-linux'
  inject: [cuaInputPreference]
  disabled: !!js process.platform !== 'linux'
  config:
    agentPreset: ptc
    screenshotTimeoutMs: 30000
```

`cuaShared` must be a writable copy of `packages/experimental/cua` patched once with [compat/apply.mjs](compat/apply.mjs) during packaging. Link both the Linux provider and the Desktop bundle to that same patched package so they share one `CuaAccess` instance. See the [compatibility guide](docs/compatibility.md) for the patch command and offline test.

`pyproject.toml` also installs the helper as a normal Python package with a
`dsh-cua-atspi` console script. A non-Nix launcher still has to provide the
runtime variables that `helper.nix` sets (`PATH`, `GI_TYPELIB_PATH`,
`GST_PLUGIN_SYSTEM_PATH_1_0`, `XKB_CONFIG_ROOT` and optionally
`DSH_CUA_ATSPI_DATA`/`DSH_CUA_ATSPI_SERVICES`).

The install check needs no display, accessibility bus or permission prompt. It
runs the fixed entry point, the translator checks and a helper exchange that
must report AT-SPI as unavailable with no session bus.

The packaging patch around the Desktop application is still required. An
unmodified official Desktop bundle does not enable Computer Use on Linux, does
not accept a `platform: "linux"` permission result, and does not provide the
helper executable or its system libraries. See
[docs/compatibility.md](docs/compatibility.md) for the exact failure points and
what an upstream or standalone distribution would need to change.

## Testing

Run `PYTHONPATH=src/python python3 -B -m unittest discover -s tests -p 'test_*.py'`
with the Python dependencies above to check the transport, icon resolution,
window matching, scaling, frame invalidation, action selection, the key table,
output layout maths, uinput coordinate scaling, the opt-in gate, desktop-entry
parsing, session placement, two-world routing, overlay pixel order, backdrop
choice, indicator state transitions and the annotation client's failure
handling offline.
A live virtual screen needs `sway` and `dbus-daemon` on `PATH`; the tests mock
both. No real portal prompts or compositor are
needed. The virtual-input modules import `pywayland` lazily, so the remaining
tests run without it.

`tests/integration.mjs` is opt-in and only drives a disposable window:

```sh
node --expose-internals tests/integration.mjs /absolute/plugin/directory PID
```

Run it inside a throwaway desktop session with a `zenity --entry` fixture of
that PID. It exercises the real Cordis composition, the default `cua_run_code`
path, `CuaAccess.systemStatus()`, denial then approval in a fresh session,
window enumeration, a rejected foreign window, text write and readback, a
rejected stale snapshot, action listing, invoke and teardown. It mounts
`danger-full-access` only inside that isolated test Context; the outer
container is the security boundary. Set `CUA_TEST_VERIFIED_WINDOW=1` only in
the isolated fixture to include a real screenshot. Optionally set
`CUA_TEST_OK_PIXEL=x,y` to a known OK button position in that image to test a
point click instead of `invoke`.
