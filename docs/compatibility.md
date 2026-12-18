# Packaging and Desktop compatibility

English · [简体中文](compatibility.zh.md)

**Target: DSH `0.3.0-rc.4` on `x86_64-linux` and `aarch64-linux`.** The provider source is in [src/cua-linux](../src/cua-linux/). The [driver](../nix/cua-driver.nix) and [provider](../nix/default.nix) Nix build definitions still refer to the former source layout, so they cannot assemble the current package. The separate [TypeScript compiler definition](../nix/typescript.nix) remains usable for development. The [compatibility patches](../compat/) target rc.2 and do not establish compatibility with the current target. This page lists what a distributor must supply beyond a [source build](../DEVELOP.md).

## Package contents

Build for the same system as Desktop. The JavaScript is portable, but the binaries and their runtime dependencies are target-specific. Include:

- [package.json](../src/cua-linux/package.json) and the complete `dist/` output: `index.js`, `guidance.js`, `skill.js`, `linux-interface.js`, `linux-bridge.js` and `native-runtime.js`. Copying only the entry point breaks ESM imports. The package is private; installing the source with npm does not produce the native helper.
- The exported [English](../src/cua-linux/locale/en.json) and [Chinese](../src/cua-linux/locale/zh.json) resources. Do not install a separate `skills/` directory or depend on the old `dshLinux.windowCapture` hint.
- Executable `bin/dsh-cua-atspi` and `bin/dsh-cua-ui` entry points. Keep the real executables together even if the public entries are wrappers: the driver finds the UI next to its own executable. Supply the same runtime environment to both.
- One shared `@deepseek-ai/dsh-cua` module instance for the provider and UI, plus the declared dependencies and Host peers. Duplicate installs can split `CuaAccess` state even at identical versions. Do not ship build-only dependencies as part of the provider.

### Native runtime

Use [the historical wrapper](../nix/cua-driver.nix) as a dependency inventory, not as a working build recipe. Non-Nix packages must provide equivalents. Preserve the logged-in session's display and bus environment; never substitute a privileged service for missing user access.

| Facility | Distribution responsibility |
| --- | --- |
| Accessibility | Supply `at-spi2-core`, `dbus-daemon` on `PATH`, `DSH_CUA_ATSPI_DATA` pointing at the data root and `DSH_CUA_ATSPI_SERVICES` at the accessibility service directory. Installing files does not enable a desktop's accessibility bus. |
| Screen capture | Provide a suitable desktop Portal backend, PipeWire and GStreamer with base, good and PipeWire plugins. Expose tools on `PATH` and set `GST_PLUGIN_SYSTEM_PATH_1_0` when needed. Avoid mixing incompatible plugin trees via `GST_PLUGIN_PATH` or `GST_PLUGIN_PATH_1_0`. |
| Virtual Screen | Provide headless `sway`, `grim`, `libxkbcommon` and `xkeyboard-config`; expose `xkbcli` via `DSH_CUA_XKBCLI` and point `XKB_CONFIG_ROOT` at XKB data. Umbriel is not a runtime dependency. |
| Artwork and preview | Provide `rsvg-convert` via `DSH_CUA_RSVG_CONVERT`, fontconfig and a font with CJK coverage. The old wrapper sets `DSH_CUA_PREVIEW_FONT` to Sarasa Gothic by default; a new package should choose an available font. |

## Integration checklist

A working native channel does not imply a working Desktop UI. Revalidate these boundaries in the target distribution rather than applying the old patches to a new shared package.

1. **Composition.** Enable the Linux Computer Use path, include `cua-linux` in the enabled runtime group and supply the services in [the provider's injection list](../src/cua-linux/index.ts). Verify that disabling Computer Use withdraws the provider, tools and skills. Connect the UI's `cuaInputPreference`; a missing preference must not silently allow system input.
2. **Permissions.** The stock shared `systemPermissions` union accepts only `darwin` and `windows`. A valid native `permissionStatus` with `platform: "linux"` does not pass `CuaAccess.systemStatus()`. Resolve the Host and Remote schemas and Client status, retry and translation paths together. Application decisions alone do not validate these paths.
3. **Preferences.** The shared UI has no provider preference slot. A distribution that exposes this setting needs to add a **Preferences** switch to its permission page and verify it in the packaged application. Bind it to `cua-linux.config.saveScreenCaptureAuthorization`, read `settings.saveScreenCaptureAuthorization.title` and `settings.saveScreenCaptureAuthorization.description` from the plugin locales, fall back to English and surface write failures. Do not duplicate these translations in a patch.
4. **Tool contract.** Recheck the [Linux options and shared contract](../DEVELOP.md#linux-options-and-the-shared-contract) against the actual shared registration objects. They need no on-disk patch. In contrast, stock `typeText` has no per-call system-input flag. Any future extension must cover the object facade, raw and system-input schemas, approval and dispatch together; do not advertise it solely because a helper can accept it.
5. **Acceptance.** Run the [assembled-package checks](../DEVELOP.md#offline-checks) for each target, then the [isolated integration and graphical checks](../tests/fixtures/README.md). Verify the settings UI, denial, revocation and unload in the packaged application. A controlled Host peer is not a packaged Desktop run.

The distribution can maintain a downstream composition while upstream considers platform discovery, extensible permission reporting, provider preferences and a documented native distribution contract. Merely publishing a provider package does not resolve these boundaries.

## Historical rc.2 distribution only

DSH `0.3.0-rc.2` moved the packages to `packages/computer-use/` and replaced `@deepseek-ai/dsh-cua-bundle` with built-in `ui-cua` and `@deepseek-ai/dsh-cua/runtime-group`. In `@deepseek-ai/dsh-web-app/cua.patch.yml`, the stock UI row excluded Linux and the group contained no Linux provider. The distribution enabled the UI row on Linux, added `cua-linux` under `cua-runtime` with `inject: [cuaEnabled]`, and used `dshLinux.windowCapture` for a longer screenshot deadline.

The old flake default built the driver, not Desktop. `lib.mkBackend` and [nix/default.nix](../nix/default.nix) assembled the provider against a writable Desktop-only copy of the rc.2 shared package. The old root manifests and `src/cua-driver/` paths no longer exist in the current tree; reproducing that build requires a matching historical checkout. The following patch and mock test can be run with Node 24 on a fresh writable rc.2 shared-package copy with its original `node_modules` link. Keep the whole `compat/` directory together and never apply both this patch and its packaging-side predecessor.

```sh
node compat/apply.mjs /absolute/path/to/writable/rc2/dsh-cua
node --expose-internals tests/compat.mjs /absolute/path/to/writable/rc2/dsh-cua
```

[apply.mjs](../compat/apply.mjs) checks the version, patch sites and syntax before writing. [permissions.mjs](../compat/permissions.mjs) extends the Host and Remote permission unions and patches the generated rc.2 Client panel. [type-text.mjs](../compat/type-text.mjs) adds explicit typing requests to the system-input path, not the default schema; it does not grant permission. [compat.mjs](../tests/compat.mjs) checks the patched status, approval flow and UI with a mock channel. None of these results establish compatibility with the current target.
