# Test coverage and isolated fixtures

English · [简体中文](README.zh.md)

Run the [offline commands](../../DEVELOP.md#offline-checks). This guide separates isolated evidence from desktop acceptance. No default test opens a real display, Portal, `/dev/uinput` or host input device.

## Test layers

| Check | Exercises | Does not establish |
| --- | --- | --- |
| Rust unit tests | JSONL/UTF-8 limits, route-qualified selector validation, world and grant generations, stale/ambiguous identity, image validation, output geometry, fake-input cancellation, relative uinput motion, requested activation rows, focus/target checks and indicator painting | Real compositor behavior, hardware response or app effects |
| [native-contract.mjs](../native-contract.mjs) | Real helper startup, strict `hello`, request IDs, configured limits, EOF and errors; `--pending` creates a temporary desktop entry and checks two route-qualified idle candidates, pending selection and authorization without launch, artwork and rejection of unqualified or unknown selectors | Live application consent or graphical launch |
| [test.mjs](../test.mjs) | Assembled package metadata and `0.4.1-alpha.1` dependency versions, Cordis and Schemastery ranges matching shared CUA, shared config defaults (`simulateUserInput`, approval, approval timeout and `progressiveDisclosure`), complete eight-language locale metadata and setting copy, and default/invalid configuration | Settings page rendering |
| [seam.mjs](../seam.mjs) | Real shared registries, provider setup, official guidance composition with Host-resolved coordinates and relative `moveBy`, shared `computer-use` skill disclosure with packaged rules, API-only `offerSkill: false`, `progressiveDisclosure` opt-out and no-skill-tool inline fallback, and disposal/unload | Real desktop permissions |
| [native.mjs](../native.mjs) | Shared `NativeClient` launches the real helper with the private hello, checks capabilities/status and turns saving off before the first screenshot request on a reused connection with isolated local state | Parsing Linux status through a packaged Host |
| [host.mjs](../host.mjs) | Preset isolation for raw, program, omitted and disabled `tool-cua` rows (tools, prompt and skill). Controlled Node driver peer behind the real Host on raw and program paths: shared schema and program object, route-qualified selection, extra-option and unqualified rejection, consent allow/deny, auto launch, icon, stale snapshots, actions, attachments, required system-input flags, refused unsupported `typeText` and no refusal bypass; 0.4 default system-input policy, normalized-to-window-point mapping, raw/program `moveBy`, approval-triggered `activate` with the selected `windowId`, and per-agent default progressive disclosure resolving Linux guidance through the shared `computer-use` skill | Native launch, real focus, captured pixels or actual input dispatch |

[offline.json](offline.json) is a list of `[method, params, expected]` triples. An object is an exact result; a string is an error code. Requests are sequential. Assert only isolated protocol behavior and never let fixtures touch the host desktop.

## Opt-in native and desktop tests

Default unit tests are isolated. Ignored tests need separately prepared private services and must not run together indiscriminately. `desktop::outputs::tests::live_session_exposes_output_layout` is an explicit read-only live probe; it is not a private fixture.

The standalone Portal persistence test uses a private DBus daemon and fake ScreenCast service with temporary state and synthetic tokens. It checks all four monitor/window combinations, token rotation and a first visual capture after opt-out, stopping before media I/O:

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test portal_persistence -- --ignored
```

The headless Umbriel desktop fixture supplies its own runtime, display and buses. It requires `umbriel`, `zenity`, `dbus-daemon` and AT-SPI services on an isolated path; never point it at the user's display.

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --test-threads=1 --nocapture
```

It compares capabilities/status, exercises switching foreground between two fixture windows, verifies activation checks and visual launch handling. A headless compositor is not a kernel sandbox; never open real `/dev/uinput` or dispatch host input from these tests.

The packaged Host variant requires an absolute assembled `0.4.1-alpha.1` plugin directory in `DSH_CUA_TEST_PLUGIN`. The Nix definitions still describe the former layout and do not assemble it. Packaged desktop behavior remains unverified here until exercised in the target Desktop.

```sh
DSH_CUA_TEST_PLUGIN=/absolute/plugin cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --nocapture
```

## Umbriel IPC prototype

[umbriel_ipc_private.rs](../umbriel_ipc_private.rs) is a test-only prototype, not a production driver backend or dependency. Its private single-output compositor runs with explicit fixture sockets and no host input. `fixtures/private_seat.rs` is a test-only virtual pointer helper; the adapter models per-decision approval rather than Host UI. Only the parent fixture command is used:

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test umbriel_ipc_private -- --ignored --exact private_umbriel_ipc_capture_coordinates_and_consent --nocapture
```

The fixture checks geometry against fresh IPC, binds grants to PID/start time, rejects stale frames and limits pointer action to one approved private click. The IPC recheck and dispatch are not atomic. This does not establish Host consent UI, production backend support, Portal, AT-SPI, multiple outputs, keyboard behavior or crash recovery.

## Graphical acceptance

1. Agree on versions, a disposable graphical VM, test data, risks and rollback. Do not use personal accounts or credentials.
2. The user installs the package and operates every system prompt. Record DSH/provider/compositor versions, output layout, scaling, capabilities and whether Portal is available.
3. Compare AT-SPI and best-effort visual discovery, route-qualified selection, launch, refusal, capture, activation, input gates, revocation, settings UI and cleanup with the [provider reference](../../src/cua-linux/README.md). Test normalized coordinates, relative `moveBy` and its approval-triggered activation, multi-output, mixed scale, cancellation, unsupported focus backends and that the shared `computer-use` skill appears with the expected API/Linux guidance and optional rules, follows `progressiveDisclosure` and `offerSkill` modes, and unloads.
4. Report headless, VM and hardware results separately. Mark skipped or desktop-only checks unverified; unit and controlled Host tests are not real desktop acceptance.
