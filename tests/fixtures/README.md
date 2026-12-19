# Test coverage and isolated fixtures

English · [简体中文](README.zh.md)

Start with the [offline commands](../../DEVELOP.md#offline-checks). This guide describes what each check can establish, how to opt into private graphical tests and what still needs a user-operated desktop. The historical comparison point is the Python suite at `main@7651eb7`; it is not a second implementation to run on this branch.

## Evidence by test layer

| Check | What it exercises | What it cannot prove |
| --- | --- | --- |
| Rust unit tests | JSONL and UTF-8 limits, handle and grant isolation, ambiguous or stale targets, image validation, focus checks, output mapping, held input and cancellation with fake devices, theme selection and UI messages | Actual compositor behavior, hardware input or application response |
| [native-contract.mjs](../native-contract.mjs) | Real helper startup, request IDs, result limits, errors and EOF. `--pending` adds a temporary desktop entry, explicit targeting in both environments, authorization IDs, artwork and a marker that detects an unintended launch. | A running application, real consent or graphical launch |
| [test.mjs](../test.mjs) | Installed exports, version, both preference translations, configuration defaults, overrides, invalid values and driver protocol | Rendering the settings page |
| [seam.mjs](../seam.mjs) | Real shared registries, provider setup, skill registration and withdrawal | Desktop permissions |
| [native-rc3.mjs](../native-rc3.mjs) | Shared `NativeClient` communicating with the Rust helper for `getCapabilities` and `permissionStatus`, then disposal | Parsing Linux status through the shared Host permission union |
| [host-rc3.mjs](../host-rc3.mjs) | Real Host with a controlled Node peer: raw/program validation, allow/deny, automatic launch, icon transfer, switching, ordinary methods, stale state, actions, attachment handling and system-input flags | Native launch, real focus, captured pixels or injected events |

[offline.json](offline.json) contains `[method, params, expected]` triples. An object is a complete result; a string is an error code. Send one request at a time. Record stateful cases only on fake buses and devices. Alias handles in first-seen order and reject unknown references. Preserve stable selectors and require authorization IDs to match `^[0-9a-f]{64}$`. Assert the corrected behavior, not an old implementation's erroneous output.

## Private Sway and accessibility tests

Run from the repository root with headless Sway, `swaymsg`, `grim`, `dbus-daemon`, AT-SPI services, Zenity, XKB tools and a usable font available. Set `DSH_CUA_ATSPI_SERVICES` if the service files are outside `/usr/share/dbus-1/accessibility-services`. Keep the filters: `live_session_exposes_output_layout` reads the logged-in session and is not a private test.

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --lib -- --ignored --test-threads=1 atspi::tests:: session::tests:: launch::tests:: overlay::tests::
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test ui_private -- --ignored --test-threads=1
```

- Private D-Bus tests check independent registries, trees, actions, frame state, separation of same-name Current Desktop targets and rebinding a private process. Sway exercises launch, geometry, painting and resource reclamation.
- [ui_private.rs](../ui_private.rs) checks indicator pixels and clearing, preview capture, placement, resizing, focus and click feedback, close behavior and crash recovery. It does not certify another host compositor's floating policy or actual GTK/Qt theme rendering.
- Separate native KWrite trials on private Sway exercised both interaction directions and 24 cold starts for typing. These are observations from a specific setup, not an automated KWrite suite or a guarantee for other applications.

## Private headless Umbriel regression

The standalone [portal_persistence.rs](../portal_persistence.rs) test starts a private D-Bus daemon and a fake ScreenCast service, using only temporary state and synthetic tokens. It verifies token replacement after an invalid stream and reuse by subsequent connections; it does not access the desktop or a real Portal.

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test portal_persistence -- --ignored
```

[desktop_private.rs](../desktop_private.rs) creates a temporary `XDG_RUNTIME_DIR`, starts headless Umbriel without XWayland or autostart and supplies its own session and accessibility buses. Child environments are rebuilt rather than inheriting the user's display or bus addresses. Put `umbriel`, `zenity` and `dbus-daemon` on `PATH` and provide AT-SPI services as above. Leave `DSH_CUA_TEST_PLUGIN` unset for Rust-only tests.

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --test-threads=1 --nocapture
```

The [fake Portal](portal.rs) covers missing window sources, cancellation, unexplained failure, denial, timeout and `Request.Close` without a real picker or PipeWire stream. The desktop tests compare capabilities with status, switch foreground between two Zenity windows, check repeated activation and reject the wrong foreground target. Other cases refresh a running backend after new windows appear and launch a temporary visual desktop entry, checking that the pending handle survives and the window disappears on exit.

**Headless is not a kernel sandbox.** The readiness probe may check whether `/dev/uinput` can be opened. Never create a real input device or dispatch host events in these tests. Focus loss during device initialization and missing pointer frames belong in fake-device tests.

### Optional packaged Host integration

This requires Node 24 and a trusted [assembled package](../../docs/compatibility.md#package-contents) with the declared dependencies. The fixture does not assemble it; the current Nix driver and provider definitions still refer to the former source layout. Set `DSH_CUA_TEST_PLUGIN` to the separately assembled package's absolute directory and rerun the preceding command. Do not point it at the helper. The fixture supplies the PID and private environment to [integration.mjs](../integration.mjs); never supply `--private-focus` by hand.

The script uses temporary DSH state and an isolated Cordis context, not a user profile. It denies and allows access in separate sessions, keeps system input blocked, checks that capture is unavailable without Portal, activates Alpha, rejects stale snapshots and wrong windows, writes and reads an accessible field, then confirms Alpha exits while Beta remains. The script uses application access decisions rather than the shared system-status union. It has not been rerun against a packaged rc.4 Desktop; controlled Host checks do not replace that acceptance.

## Umbriel IPC prototype

[umbriel_ipc_private.rs](../umbriel_ipc_private.rs) is a test-only experiment, not a driver backend. It starts a private single-output compositor and two probe children with explicit private sockets, no XWayland or autostart, and no host input device. Provide `umbriel`, `dbus-daemon` and `xkbcli` on `PATH`. Run only the parent test, not `fixture_probe_client`.

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test umbriel_ipc_private -- --ignored --exact private_umbriel_ipc_capture_coordinates_and_consent --nocapture
```

- [umbriel_ipc.rs](umbriel_ipc.rs) queries `windows` and `outputs`, joins an ext toplevel by identifier and captures a shared-memory frame with transform, dimensions and presentation time. Only Normal and ARGB/XRGB8888 are accepted. Only fixture setup uses `window-focus`.
- [umbriel_probe.rs](umbriel_probe.rs) repaints four colored corners on resize, logs local left clicks to JSONL and draws a 16-pixel magenta square at the received point.
- [umbriel_adapter.rs](umbriel_adapter.rs) binds a simulated grant to PID and start time, compares identifier, size, title and app ID, and rechecks geometry before adding the local point to the global origin. One `ApprovedOnce` permits one private virtual-pointer click. Denial and revocation must not open a seat or produce events.

On 2026-12-16, three repeat runs with Umbriel 1.0.0 (`7bf60c5823f2bde80ea5878352dd399c1addbd62`) and wlroots 0.20.2 passed. On `HEADLESS-1` at 1280×720, scale 1, the 360×700 probes received `(120,350)` at origin `(274,10)` and `(180,233)` at `(646,10)`. After Beta moved to `x=460`, the old frame was rejected; a new capture allowed `(180,350)`. The next images showed the expected markers. Check generated PNGs under `src/cua-linux/target/umbriel-ipc-evidence/`.

The fixture disables `general.show_cheatsheet` because the startup overlay consumes the first click, and waits for 250 ms of stable geometry because animation exposes intermediate sizes. The IPC recheck and dispatch are not atomic. This does not cover movement after recheck, real Host approval, launch ownership, Portal, AT-SPI, multiple outputs, fractional scale, rotation, keyboard, dragging or crash recovery.

## Graphical acceptance

1. Agree on versions, target desktops, test data, risks and rollback. The user creates a disposable graphical VM, installs the required Portal and takes a snapshot. Do not use personal files, accounts or production credentials.
2. The user installs the selected build and handles all system prompts. Record DSH, provider, compositor and Portal versions, output layout, scaling and capability results. An agent can provide steps, not operate the VM or approve dialogs.
3. Compare discovery, launch, interaction changes, focus, screenshot selection, authorization reuse, denial and revocation, keyboard, pointer and cleanup with the [provider reference](../../src/cua-linux/README.md). Include popup, resize, multi-output, mixed-scale and cancellation cases. Verify effects independently of dispatch results.
4. Report sanitized results for headless, VM and real hardware separately. Mark missing cases untested or unsupported. Restore the snapshot as needed and add regression cases for failures.

For the optional manual integration check **inside the isolated desktop only**, the user starts a disposable `zenity --entry` and sets `FIXTURE_PID` to its PID and `PLUGIN_DIR` to the absolute package directory. The test context uses `danger-full-access`. Only for a human-operated Portal window check, set `CUA_TEST_PORTAL_WINDOW=1` and select the fixture personally. This does not test coordinate clicks.

```sh
node --expose-internals tests/integration.mjs "${PLUGIN_DIR:?}" "${FIXTURE_PID:?}"
```
