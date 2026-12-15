# Rust driver 契约覆盖表

`node tests/native-contract.mjs <driver>` 在无桌面环境下逐条发送 [offline.json](offline.json) 的 `[method, params, expected]`。对象代表完整结果，字符串代表错误码。每次只允许一个在途请求。离线测试不能证明桌面操作可用。

下表对照基线来自 `main@7651eb7` 的 Python 测试；旧实现、元数据和这些测试已从当前分支删除，需要查阅时使用主分支或远程主分支内容。本仓库只保留 Rust 验收。

| 对照基线（已从当前分支移除） | Rust 验收 | 状态 |
| --- | --- | --- |
| 安装检查（当前保留为 [test.mjs](../test.mjs)） | 两种启动参数、权限状态、未知句柄优先于输入参数校验、EOF | Rust 默认包通过 |
| JSONL 入口 | 请求 ID、响应超限、非法方法；单测补充 UTF-8 和换行边界 | Rust 单测与离线契约通过 |
| 应用和总线 | `world::tests::same_peer_has_disjoint_connections_and_grants`、`atspi::tests::{independent_registries,tree_and_actions}`、`tree::tests::names_reserve_later_aliases`、`launch::tests::*`；假设备拒绝副作用、取消消费待启动句柄 | 单元与私有 D-Bus/Zenity 通过；尚未逐项覆盖断线重试矩阵，真实桌面未测 |
| 视觉应用 | `capture::tests::{compositor_missing_fields_use_documented_defaults,reject_ambiguous_and_changed_windows}`、`visual::tests::moved_during_capture_clears_old_proof`、`apps::tests::ignores_action_groups_and_handles_quoted_arguments`、`artwork::tests::wrapper_matches_only_own_package` | 单元与私有 Sway 几何通过；真实 Umbriel/desktop entry 未测 |
| 截图 | `capture::tests::{reject_invalid_and_misshapen_images,external_limits}`、`portal::tests::only_one_window_stream`、`input::tests::{one_shot_pointer_and_cancel_release,layout}`、`tests/ui_private.rs::preview_*`；验证帧一次尝试、Portal 不建立输入帧 | 单元与假 grim/PNG 通过；真实 Portal、PipeWire、GStreamer 链路未测 |
| 输入 | `seat::tests::unicode_and_controls`、`input::tests::{one_shot_pointer_and_cancel_release,current_requires_boolean_and_frame_before_device,current_rejects_non_ascii_and_missing_bus_without_opening_device}`、`uinput::tests::{held_chords_and_drop,probe_and_guards,validation_and_cancel}` | 记录事件的假 seat/假设备与私有 Sway 通过；未打开真实 `/dev/uinput`，当前桌面真实焦点与多输出未测 |
| 虚拟屏 | `session::tests::{private_screen_smoke,private_buses_are_reclaimed,failed_query_never_means_finished,floating_client_geometry,light_and_dark_preferences_pick_white_and_black,background_override_wins_and_invalid_values_fall_back,explicit_theme_wins_and_adoption_can_be_switched_off,dark_variant_is_chosen_only_when_the_theme_ships_one,gsettings_text_is_unquoted_and_invalid_output_is_ignored,session_environment_carries_accessibility_and_theme}`、`launch::tests::approved_private_window`、`ui_private.rs` 三个私有 Sway 用例 | 私有 headless Sway、AT-SPI/Zenity 启动、预览、关闭与崩溃恢复通过；真实主题渲染、完整空闲回收和真实 Unicode 应用未逐项核验 |
| 标注 | `ui::{naming,paint,client,indicator,preview}` 单测与 `tests/ui_private.rs`：双语标签、JSONL、禁用与三次失败停启、指示器边框跟随/指针/清空、客户端崩溃重生、预览抓帧/焦点/切屏/关闭、拖动与缩放夹取 | 单元与私有 Sway 像素断言通过；无 layer-shell 宿主、真实桌面叠加层与实际桌面拖动未测 |

有状态用例须在假总线与假设备上采集。按首次出现分配句柄别名，后续请求引用同一别名，拒绝未知引用；稳定选择 ID 不归一化，授权 ID 必须匹配 `^[0-9a-f]{64}$`。重写计划中的 A–E 按修复后预期单独测试，不从旧输出生成期望。
