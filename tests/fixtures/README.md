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
| 虚拟屏 | `session::tests::{private_screen_smoke,private_buses_are_reclaimed,failed_query_never_means_finished,floating_client_geometry,light_and_dark_preferences_pick_white_and_black,screen_dimensions_are_checked_before_startup,host_theme_bridge_uses_inherited_then_desktop_setting,virtual_screen_accepts_only_size_options,dark_variant_is_chosen_only_when_the_theme_ships_one,gsettings_text_is_unquoted_and_invalid_output_is_ignored,session_environment_carries_accessibility_and_theme}`、`launch::tests::approved_private_window`、`ui_private.rs` 三个私有 Sway 用例 | 私有 headless Sway、AT-SPI/Zenity 启动、预览、关闭与崩溃恢复通过；真实主题渲染、完整空闲回收和真实 Unicode 应用未逐项核验 |
| 标注 | `ui::{naming,paint,client,indicator,preview}` 单测与 `tests/ui_private.rs`：双语标签、JSONL、禁用与三次失败停启、显式提示的指示器边框/指针/清空、客户端崩溃重生、预览抓帧/焦点/切屏/关闭、拖动与缩放夹取 | 单元与私有 Sway 像素断言通过；无 layer-shell 宿主、真实桌面叠加层、实际桌面拖动以及 native Wayland 指示器窗口跟随未测；后者已不再提供 |
| 隔离的 Umbriel IPC 原型（仅测试） | `tests/umbriel_ipc_private.rs::{private_umbriel_ipc_capture_coordinates_and_consent}`；[umbriel_ipc.rs](umbriel_ipc.rs)、[umbriel_adapter.rs](umbriel_adapter.rs)、[umbriel_probe.rs](umbriel_probe.rs) | 私有 headless Umbriel 1.0.0／wlroots 0.20.2 单输出实跑通过，连续三次重复各约 2.4 秒：ext 逐窗图像、IPC 全局几何加本地坐标点击、像素标记、拒绝／撤销、一次性批准、重排失效与重新捕获。模拟授权决定、仅 scale 1／Normal、关闭默认提示层；生产适配器和真实 Host 流程未实现 |

有状态用例须在假总线与假设备上采集。按首次出现分配句柄别名，后续请求引用同一别名，拒绝未知引用；稳定选择 ID 不归一化，授权 ID 必须匹配 `^[0-9a-f]{64}$`。回归测试应断言修复后的预期，不从旧实现的已知错误输出生成期望。

删除历史重构记录后，以下仍是必须保留的回归关注点，但不表示每项已由现有测试完整覆盖：应用授权和句柄隔离；截图及坐标与目标窗口变化的校验；前台和系统输入权限、按键按钮的取消与释放；虚拟屏、总线和子进程的生命周期及回收；指示器与预览的异常、关闭和恢复。新增或修改实现时应在上表补充对应测试、结果和未覆盖范围。

## 私有 headless Umbriel 回归

在启动图形客户端前，[模拟 Portal](portal.rs) 仅在私有会话总线上提供临时 ScreenCast 服务。依次验证不支持窗口源时不弹窗、用户取消、未说明原因的中止、明确拒绝和选窗超时，并检查驱动发出 `Request.Close`，不要求持久化授权或恢复令牌。此过程不访问真实弹窗、画面或 PipeWire 流。

[desktop_private.rs](../desktop_private.rs) 的 `private_headless_umbriel_activates_and_verifies_only_the_foreground_window` 默认 ignored。它在 `/tmp/dsh-cua-umbriel-*` 下用自己的 `XDG_RUNTIME_DIR` 启动 `WLR_BACKENDS=headless` 的 Umbriel，关闭 XWayland 和 autostart，并启动两个私有 `dbus-daemon`（session 与 accessibility）及两个 Zenity 窗口。所有子进程都清空环境并只接收私有变量，不连接用户的 `WAYLAND_DISPLAY`、D-Bus 或 AT-SPI；测试只为能力断言探测 `/dev/uinput` 能否打开，不会创建 uinput 设备或发送输入事件。

需要 PATH 中有 `umbriel`、`dbus-daemon`、`zenity` 和 AT-SPI 的私有总线服务，且无障碍服务目录存在于 `/usr/share/dbus-1/accessibility-services` 或由 `DSH_CUA_ATSPI_SERVICES` 指定。非 Nix 安装若把 Zenity 放在独立目录，可在运行测试时临时把该目录加入 PATH：

```sh
PATH="/path/to/zenity/bin:$PATH" \
 DSH_CUA_ATSPI_SERVICES="/path/to/at-spi2-core/share/dbus-1/accessibility-services" \
 cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --nocapture
```

测试通过真实 Rust 驱动验证 wlroots 顶层枚举、权限状态与 `getCapabilities` 一致、AT-SPI `getApp`/`listWindows`、Beta 预置前台后 Alpha/Beta 的真实切换、已在前台时的幂等结果，以及 `focus::require_foreground` 接受唯一前台并拒绝失焦应用。退出时检查私有运行目录已删除。它不覆盖 X11 EWMH、真实桌面输入注入、Portal 截图、GNOME/KDE Wayland、多个显示器或原生输出缩放；真实桌面的 uinput 操作仍不能作为自动回归。

无头合成器不会隔离内核输入设备。不要在此夹具中调用会创建 uinput 设备的输入操作。`input::tests::foreground_must_survive_device_discovery` 用假设备模拟初始化期间失焦，`current_requires_boolean_and_frame_before_device` 验证没有可信帧时连独立鼠标按键也会在接触设备前被拒绝。

### 可选：打包插件与真实 rc.3 Host（待打包迁移）

在上述环境中增加 Node 24，并将 `DSH_CUA_TEST_PLUGIN` 指向可信的完整插件目录。打包侧的 Nix 和 Host 组装仍按 rc.2 编写；需要先迁到 `src/cua-linux/`、rc.3 共享模块和第三章所列的共享权限模型。`tests/integration.mjs` 已改为调用 rc.3 的应用决策并检查新的能力形状，不再请求封闭的 Linux 权限结果；它还需要 rc.3 打包组合和隔离的真实桌面才能验收，本次仅更新脚本，不能把未运行的夹具当作证据。不要指向裸驱动。未设置时仍只跑 Rust 回归。

```sh
DSH_CUA_TEST_PLUGIN="${PLUGIN_DIR:?}" cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --nocapture
```

夹具在 Beta 仍处于前台时启动 [integration.mjs](../integration.mjs)，使用临时 DSH 目录和独立 Cordis 上下文，在两个会话中分别拒绝和允许应用访问。测试禁用系统输入。在没有 Portal 服务的私有总线上，检查录屏能力为假且有效窗口截图返回 `UNSUPPORTED_OPERATION`，再验证激活 Alpha、重复激活、拒绝错误窗口和过期快照、通过 AT-SPI 写入并读回文本、调用确定按钮。最后确认 Alpha 正常退出、Beta 仍运行，再清理私有环境。不需要手工选择 PID，也不修改用户配置。脚本已更新到 rc.3 Host 应用决策和能力检查，但当前源码环境没有重新运行这条私有桌面打包验收。

### 隔离的 Umbriel IPC 适配器原型

[umbriel_ipc_private.rs](../umbriel_ipc_private.rs) 是默认 ignored 的验证夹具，不是接入驱动的适配器或稳定协议。它在格式为 `/tmp/dsh-cua-umbriel-ipc-*` 的私有 runtime 中自行启动 `dbus-daemon` 和 `umbriel -c <private config>`（`WLR_BACKENDS=headless`、`WLR_HEADLESS_OUTPUTS=1`、关闭 XWayland 与 autostart），并启动两个测试进程：同一集成测试二进制的 `fixture_probe_client` 子进程。不要手工运行该内部探针测试。父测试只把显式私有路径交给被测适配器；子进程均清空环境，只接收私有变量，不读取用户运行的 `WAYLAND_DISPLAY`、`UMBRIEL_SOCKET`、D-Bus、AT-SPI 或 `/dev/uinput`。

夹具包含以下三个仅测试使用的模块，均在 `tests/fixtures/`，不编入驱动二进制：

- [umbriel_ipc.rs](umbriel_ipc.rs)：通过显式 socket 查询私有 IPC 的 `windows`、`outputs`，并作为 Wayland 客户端绑定 `ext_foreign_toplevel_list_v1`、`ext_foreign_toplevel_image_capture_source_manager_v1`、`ext_image_copy_capture_manager_v1`，以 identifier 找到窗口并用 shm 抓取一帧。它把 capture transform、尺寸和呈现时间带回测试，当前只接受 Normal 与 ARGB/XRGB8888。`window-focus` 动作仅由测试夹具调用以准备确定的前台，不提供给被测适配器。
- [umbriel_probe.rs](umbriel_probe.rs)：自绘 Wayland 测试窗口，四角分别为纯红、绿、蓝、白，其余为 `#202020`；把收到的左键按钮事件连同客户端本地指针坐标写入 JSONL，并在该坐标画一个 16 像素的品红方块供下一次逐窗捕获核对。它处理 `xdg_toplevel.configure` 并按 compositor 重排后的尺寸重画。
- [umbriel_adapter.rs](umbriel_adapter.rs)：隔离的授权门控原型。显式应用 grant 记录 PID 与 `/proc/<pid>/stat` 启动时间，只允许捕获由该 PID 所有且 ext 返回的 identifier、尺寸、标题和 app_id 与 IPC 一致的窗口；系统输入每次必须传入一个不存储的 `ApprovedOnce`，拒绝时不得连接任何虚拟输入设备。点击前重新查询 IPC，核对身份、归属与尺寸未变，再把客户端本地坐标加到同一快照的全局位置，通过私有 socket 用 `Seat::connect` 创建 wlr 虚拟指针，仅作一次左键移动、按下和释放，随后丢弃连接。撤销 grant 后捕获和输入均拒绝。这里的 grant 与一次批准均由测试直接模拟，不证明真实 DSH Host 的授权界面、存储或取消流程。

需要 PATH 中有 `umbriel`、`dbus-daemon` 和 `xkbcli`。本次验证的 PATH 在其他工具之后加入了包含 `xkbcli` 的 `libxkbcommon-1.13.2/bin`：

```sh
PATH="/path/to/xkbcli/bin:$PATH" \
 cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test umbriel_ipc_private -- \
  --ignored --exact private_umbriel_ipc_capture_coordinates_and_consent --nocapture
```

2026-12-16 在安装的 Umbriel 1.0.0／wlroots 0.20.2（上游 tag v1.0.0 源码提交 `7bf60c5823f2bde80ea5878352dd399c1addbd62`）的私有 headless 会话中，测试观察到单输出 `HEADLESS-1` 为 1280×720。稳定后两个 360×700 探针窗口的 IPC 几何分别为 `(646,10)` 和 `(274,10)`，pid、app_id 和 ext identifier 与 ext 捕获返回值一致；抓到的 PNG 可从本测试生成的 `target/umbriel-ipc-evidence/` 核对四角色块。点击本地坐标 `(120,350)` 被正确送到几何 `(274,10)` 的 alpha，点击 `(180,233)` 被正确送到 `(646,10)` 的 beta；重排后 beta 的 IPC 位置从 `x=646` 移到 `x=460`，旧证明被拒绝，重新捕获后点击 `(180,350)` 又准确送达。每次收到的点击都在新帧中产生了对应位置的品红标记。拒绝和撤销没有打开 Seat，也没有产生事件；另一个仍有 grant 的应用保持可用。

夹具关闭 `general.show_cheatsheet`，因为 Umbriel 1.0.0 默认在启动时显示快捷键提示层，第一次未绑定点击会先关闭该提示层而不送达应用。窗口映射初期 IPC 还可能短暂报告动画中间几何（例如高度 240，而稳定后为 700）；测试等待几何连续 250 ms 不变，适配器也会在 ext 与 IPC 尺寸或标题不一致时拒绝证明。生产路径不能假设启动即稳定，也不能把首次点击一定送达客户端当成已证实事实。

这个夹具只验证单输出、scale 1、Normal transform、无 XWayland、无 Portal/PipeWire、无 AT-SPI 的确定性指针左键链路，以及测试内模拟的授权决定。点击前的 IPC 复核和随后注入不是合成器原子事务，未验证复核后立即移动或关闭的竞态。也未验证真实 Host 的批准 UI 与持久授权、应用启动与新进程归属、启动初始过渡期间的用户点击、多输出与排列、分数缩放和旋转、键盘文字、拖动与长按、真实破坏/崩溃恢复或 Portal 回退；不证明驱动已支持原生视觉交互，也不把私有 IPC 提升为通用协议。
