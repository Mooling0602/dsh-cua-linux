# dsh-cua-linux

An experimental Linux component for the **Computer use** bundle in DeepSeek
Harness Desktop. This is a downstream integration, not an official DeepSeek
package or a standalone plugin to install into a profile.

`cua-linux` delegates registration, MCP tool discovery and shutdown to DSH's
`@deepseek-ai/dsh-experimental-computer-use-cua-driver-mcp` provider. It
starts a pinned [Cua Driver](https://github.com/trycua/cua) over stdio. Only
one computer-use provider can run at a time. Disable and re-enable the bundle
to reconnect after a driver failure.

## Access and limitations

Enabling the bundle can grant **desktop-wide** input and screenshot access.
Use a dedicated desktop for testing. The MCP tools are not the Windows/macOS
`cua_run_code` API. DSH's native per-app consent, system input preference,
preview and pointer animations do not mediate them. Do not substitute desktop
input for a failed window-scoped action without explicit authorization.

Wayland support is experimental. Window tools depend on the app's AT-SPI
implementation. Global input and capture depend on compositor protocols and
portal permissions. The wrapper supplies `wtype`, `grim` and ImageMagick and
defaults `CUA_DRIVER_RS_ENABLE_WAYLAND` to `1`. It does not install extensions,
change desktop permissions or start a separate daemon. The driver's upstream
telemetry defaults apply.

## Packaging

Target: x86_64 Linux, DSH 0.3.0-rc.1 and Cua Driver 0.73.7. The flake's default
package is the driver only. To assemble the Host component from this source,
pass the existing DSH provider directory, including its dependency links:

```nix
pkgs.callPackage ./default.nix {
  provider = "${dshRoot}/packages/experimental/computer-use-cua-driver-mcp";
}
```

Link the result as `@mooling0602/dsh-cua-linux` under the Desktop bundle's
`node_modules`, declare the dependency, add `linux` to its supported platforms,
and insert the following entry alongside the other platform providers:

```yaml
- id: cua-linux
  name: '@mooling0602/dsh-cua-linux'
  disabled: !!js process.platform !== 'linux'
```

The install check verifies the provider version, entry point and translations
without accessing a display. To test interactively, use an isolated session,
check `check_permissions`, enumerate a test window with `list_windows` and
verify its accessibility tree with `get_window_state` before attempting input.
