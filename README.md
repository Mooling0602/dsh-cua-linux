# dsh-cua-linux

An experimental Linux backend for the **Computer use** bundle in DeepSeek
Harness Desktop. This is a downstream integration, not an official DeepSeek
package or a standalone plugin to install into a profile.

`cua-linux` registers through DSH's own `installCua` API, the same entry point
the official macOS and Windows providers use. It therefore keeps the shared
behaviour of Computer Use: per-application consent, revocation, saved grants,
`cua_run_code` in the `ptc` preset, the raw `cua` tool in a preset-free
composition, window previews, operation animations and the Linux permission
panel. It does not use MCP and does not run a separate driver daemon.

Operations go to applications through **AT-SPI**, the accessibility bus that
GTK/Qt applications already expose on Wayland and X11. `helper.py` opens a
private D-Bus connection per Agent and speaks the native JSONL protocol that
DSH's `NativeClient` expects. Every application handle is bound to the
accessibility bus instance, the application's unique bus name, its object path
and its PID, so a restarted application asks for consent again. A lost AT-SPI
connection invalidates all handles and snapshots. Discovery and status checks
retry once on a fresh bus. Select the app again before reading or acting on it;
the helper never replays an input request after losing its connection.

Supported: `getCapabilities`, `permissionStatus`, `listApps`, `findApps`,
`getApp`, `listWindows`, `getState`, `listActions`, `getActionSchema`,
`performAction`, `invoke`, `click` (single plain element click), `setValue`
(editable text only) and `applicationIcons` (none).

## Limitations

There is no screenshot, no global keyboard or mouse input, no coordinate click
and no window activation or launching. `getState` returns a full tree, not a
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

## Packaging

Target: x86_64 Linux, DSH 0.3.0-rc.1. The flake's default package is the
wrapper around the D-Bus helper (Python with `dbus-python`). To assemble the
Host component, pass the shared CUA package directory, including its
dependency links:

```nix
pkgs.callPackage ./default.nix {
  provider = "${dshRoot}/packages/experimental/cua";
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
```

The Linux provider imports `@deepseek-ai/dsh-cua` from its own `node_modules`.
Make that link, and the bundle's, point at the same directory: `CuaAccess`
must be a single module instance, and a Desktop build that patches the
permission union has to patch the copy both sides resolve to.

The install check needs no display, accessibility bus or permission prompt. It
runs the fixed entry point, the translator checks and a helper exchange that
must report AT-SPI as unavailable with no session bus.

## Testing

Run `python3 -B -m unittest test_helper` with `dbus-python` installed to check
reconnection, handle invalidation, non-replay and action selection offline.

`integration.mjs` is opt-in and only drives a disposable window:

```sh
node --expose-internals integration.mjs /absolute/plugin/directory PID
```

Run it inside a throwaway desktop session with a `zenity --entry` fixture of
that PID. It exercises the real Cordis composition, the default `cua_run_code`
path, `CuaAccess.systemStatus()`, denial then approval in a fresh session,
window enumeration, a rejected foreign window, text write and readback, a
rejected stale snapshot, action listing, invoke and teardown. It mounts
`danger-full-access` only inside that isolated test Context; the outer
container is the security boundary.
