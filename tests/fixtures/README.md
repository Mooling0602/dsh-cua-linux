# Rust driver 契约覆盖表

`node tests/native-contract.mjs <driver>` 在无桌面环境下逐条发送 [offline.json](offline.json) 的 `[method, params, expected]`。对象代表完整结果，字符串代表错误码。每次只允许一个在途请求。离线测试不能证明桌面操作可用。

下表对照基线来自 `main@7651eb7` 的 Python 测试；旧实现、元数据和这些测试已从当前分支删除，需要查阅时使用主分支或远程主分支内容。本仓库只保留 Rust 验收。

| 对照基线（已从当前分支移除） | Rust 验收 | 状态 |
| --- | --- | --- |
| 安装检查（当前保留为 [test.mjs](../test.mjs)） | 插件配置默认值、部分覆盖、错误值拒绝；驱动首帧 `hello.config`、权限状态、未知句柄优先于输入参数校验、EOF | Rust 默认包和插件分别验证 |
| JSONL 入口 | 请求 ID、响应超限、非法方法；单测补充 UTF-8 和换行边界 | Rust 单测与离线契约通过 |
| 应用和总线 | `world::tests::same_peer_has_disjoint_connections_and_grants`、`atspi::tests::{independent_registries,tree_and_actions}`、`tree::tests::names_reserve_later_aliases`、`launch::tests::*`；假设备拒绝副作用、取消消费待启动句柄 | 单元与私有 D-Bus/Zenity 通过；尚未逐项覆盖断线重试矩阵，真实桌面未测 |
| 视觉应用 | `capture::tests::reject_ambiguous_and_changed_windows`、`visual::tests::moved_during_capture_clears_old_proof`、`apps::tests::ignores_action_groups_and_handles_quoted_arguments`、`artwork::tests::wrapper_matches_only_own_package` | 单元与私有 Sway 几何通过；真实 desktop entry 未测 |
| 截图 | `capture::tests::{reject_invalid_and_misshapen_images,external_limits}`、`portal::tests::only_one_window_stream`、`input::tests::{one_shot_pointer_and_cancel_release,layout}`、`tests/ui_private.rs::preview_*`；验证帧一次尝试、Portal 不建立输入帧 | 单元与假 grim/PNG 通过；真实 Portal、PipeWire、GStreamer 链路未测 |
| 输入 | `seat::tests::unicode_and_controls`、`input::tests::{one_shot_pointer_and_cancel_release,current_requires_boolean_and_frame_before_device,current_rejects_non_ascii_and_missing_bus_without_opening_device}`、`focus::tests::*`、`desktop::wlroots::tests::decodes_protocol_state_array_as_native_u32_values`、`atspi::tests::frame_state_is_exposed_by_atspi`、`uinput::tests::{held_chords_and_drop,probe_and_guards,validation_and_cancel}`、`x11::tests::x11_integration_never_claims_wayland_or_xwayland_sessions`、`tests/desktop_private.rs` | 记录事件的假 seat/假设备、私有 D-Bus 与 headless Umbriel/Zenity 回归通过；离屏测试只为能力断言探测 `/dev/uinput` 能否打开，从未创建或写入真实 uinput 设备。未实测真实 X11 EWMH 激活、GNOME/KDE Wayland 或多输出 |
| 虚拟屏 | `session::tests::{private_screen_smoke,private_buses_are_reclaimed,failed_query_never_means_finished,floating_client_geometry,light_and_dark_preferences_pick_white_and_black,screen_overrides_are_checked_before_startup,explicit_theme_wins_and_adoption_can_be_switched_off,dark_variant_is_chosen_only_when_the_theme_ships_one,gsettings_text_is_unquoted_and_invalid_output_is_ignored,session_environment_carries_accessibility_and_theme}`、`launch::tests::approved_private_window`、`ui_private.rs` 三个私有 Sway 用例 | 私有 headless Sway、AT-SPI/Zenity 启动、预览、关闭与崩溃恢复通过；真实主题渲染、完整空闲回收和真实 Unicode 应用未逐项核验 |
| 标注 | `ui::{naming,paint,client,indicator,preview}` 单测与 `tests/ui_private.rs`：双语标签、JSONL、禁用与三次失败停启、显式提示的指示器边框/指针/清空、客户端崩溃重生、预览抓帧/焦点/切屏/关闭、拖动与缩放夹取 | 单元与私有 Sway 像素断言通过；无 layer-shell 宿主、真实桌面叠加层、实际桌面拖动以及 native Wayland 指示器窗口跟随未测；后者已不再提供 |

有状态用例须在假总线与假设备上采集。按首次出现分配句柄别名，后续请求引用同一别名，拒绝未知引用；稳定选择 ID 不归一化，授权 ID 必须匹配 `^[0-9a-f]{64}$`。重写计划中的 A–E 按修复后预期单独测试，不从旧输出生成期望。

## 私有 headless Umbriel 回归

在启动图形客户端前，[模拟 Portal](portal.rs) 仅在私有会话总线上提供临时 ScreenCast 服务。依次验证不支持窗口源时不弹窗、用户取消、未说明原因的中止、明确拒绝和选窗超时，并检查驱动发出 `Request.Close`，不要求持久化授权或恢复令牌。此过程不访问真实弹窗、画面或 PipeWire 流。

[desktop_private.rs](../desktop_private.rs) 的 `private_headless_umbriel_activates_and_verifies_only_the_foreground_window` 默认 ignored。它在 `/tmp/dsh-cua-umbriel-*` 下用自己的 `XDG_RUNTIME_DIR` 启动 `WLR_BACKENDS=headless` 的 Umbriel，关闭 XWayland 和 autostart，并启动两个私有 `dbus-daemon`（session 与 accessibility）及两个 Zenity 窗口。所有子进程都清空环境并只接收私有变量，不连接用户的 `WAYLAND_DISPLAY`、D-Bus 或 AT-SPI；测试只为能力断言探测 `/dev/uinput` 能否打开，不会创建 uinput 设备或发送输入事件。

需要 PATH 中有 `umbriel`、`dbus-daemon`、`zenity` 和 AT-SPI 的私有总线服务，且无障碍服务目录存在于 `/usr/share/dbus-1/accessibility-services` 或由 `DSH_CUA_ATSPI_SERVICES` 指定。非 Nix 安装若把 Zenity 放在独立目录，可在运行测试时临时把该目录加入 PATH：

```sh
PATH="/path/to/zenity/bin:$PATH" \
DSH_CUA_ATSPI_SERVICES="/path/to/at-spi2-core/share/dbus-1/accessibility-services" \
cargo test --offline --locked --test desktop_private -- --ignored --nocapture
```

测试通过真实 Rust 驱动验证 wlroots 顶层枚举、权限状态与 `getCapabilities` 一致、AT-SPI `getApp`/`listWindows`、Beta 预置前台后 Alpha/Beta 的真实切换、已在前台时的幂等结果，以及 `focus::require_foreground` 接受唯一前台并拒绝失焦应用。退出时检查私有运行目录已删除。它不覆盖 X11 EWMH、真实桌面输入注入、Portal 截图、GNOME/KDE Wayland、多个显示器或原生输出缩放；真实桌面的 uinput 操作仍不能作为自动回归。

无头合成器不会隔离内核输入设备。不要在此夹具中调用会创建 uinput 设备的输入操作。`input::tests::foreground_must_survive_device_discovery` 用假设备模拟初始化期间失焦，`current_requires_boolean_and_frame_before_device` 验证没有可信帧时连独立鼠标按键也会在接触设备前被拒绝。

### 可选：打包插件与真实 rc.2 Host

在上述环境中增加 Node 24，并将 `DSH_CUA_TEST_PLUGIN` 指向可信的完整插件目录（由 `lib.mkBackend` 组装，依赖带测试工具的 rc.2 共享模块）。不要指向裸驱动。未设置时仍只跑 Rust 回归。

```sh
DSH_CUA_TEST_PLUGIN="${PLUGIN_DIR:?}" cargo test --offline --locked --test desktop_private -- --ignored --nocapture
```

夹具在 Beta 仍处于前台时启动 [integration.mjs](../integration.mjs)，使用临时 DSH 目录和独立 Cordis 上下文，在两个会话中分别拒绝和允许应用访问。测试禁用系统输入。在没有 Portal 服务的私有总线上，检查录屏能力为假且有效窗口截图返回 `UNSUPPORTED_OPERATION`，再验证激活 Alpha、重复激活、拒绝错误窗口和过期快照、通过 AT-SPI 写入并读回文本、调用确定按钮。最后确认 Alpha 正常退出、Beta 仍运行，再清理私有环境。不需要手工选择 PID，也不修改用户配置。
