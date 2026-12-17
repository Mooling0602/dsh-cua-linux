# 桌面适配路线图

[English](roadmap.md) · 简体中文

本文记录设计，不是受支持的桌面清单。已提供的操作见[提供方参考](../src/cua-linux/README.zh.md)，验证证据见[测试指南](../tests/fixtures/README.zh.md)。新的设计决定应在此注明状态、版本和被否决的备选方案。

## 待解决的问题

1. **发现与启动。** 建立以安装项为主的目录，在发现结果不完整时也能区分同名应用和多个安装副本。明确额外实例、单实例转发和跨进程组移交任务的启动器如何授权。已存在的窗口不能证明新启动成功。
2. **工作区与输出。** 区分操作环境、工作区和显示器。无法判断时让 `onCurrentSpace` 保持 `null`，不从 `isOnScreen` 推断。工作区切换与窗口恢复应作为独立能力处理。在扩展 Host 的显示器选择接口前，明确输出变化、旋转、分数缩放和热插拔时如何映射交付的截图像素。
3. **桌面输入。** 评估在同一已授权会话中使用 [RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) 和 [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)。检查设备类型、EIS 或 D-Bus Notify 支持以及与所选流的映射。流的位置和尺寸是可选的合成器坐标，不一定是像素。InputCapture 接收事件，不向本机注入输入。用户活动时暂停和停止控制需与目标验证分开研究。

## 为什么严格视觉控制需要桌面侧支持

目标是将当前桌面的图像与输入事件绑定到**同一获准窗口**。这比目前尽力而为的视觉交互提供更强的保证。即使快速复核几何再发送全局输入，另一个窗口仍可能在两步之间遮住目标。

2026-12-16 对 Umbriel 1.0.0 和 wlroots 0.20.2 的核查发现三个缺口。[wlroots](https://gitlab.freedesktop.org/wlroots/wlroots/) 是合成器库，不是桌面服务。其他合成器即使用同一个库，也需要独立探测。

| 观察到的接口 | 缺失的保证 |
| --- | --- |
| [wlr foreign-toplevel](https://wayland.app/protocols/wlr-foreign-toplevel-management-unstable-v1) v3 报告标题、应用 ID 和状态，并接受激活请求。`ext_foreign_toplevel_list_v1` 提供另一套标识。 | 两者都不证明进程归属。标题、客户端自报的 ID 和创建顺序都无法可靠关联两套句柄。 |
| `ext_foreign_toplevel_image_capture_source_manager_v1` 和 `ext_image_copy_capture_manager_v1` 可以捕获单个表面。 | 缓冲区尺寸、变换和呈现时间不能给出最终逻辑内容矩形。输出归属和 `set_rectangle` 也不能定位窗口。 |
| `zwlr_virtual_pointer_manager_v1` v2 和 `zwp_virtual_keyboard_manager_v1` 提供虚拟设备。 | 创建设备既不证明授权，也不证明事件送达。焦点、抓取、约束与命中测试仍由合成器控制。 |

早期的纯原生方案设想在 DSH 应用授权后重复逐窗捕获，不必逐帧弹出选择器，系统输入另行批准。任意客户端都能绑定的 Wayland 全局接口无法强制执行这种策略。[隔离 IPC 实验](../tests/fixtures/README.zh.md#umbriel-ipc-原型)为设计提供依据，不是生产后端。不要按图像相似度配对窗口、移动指针试探窗口或用无障碍边界代替权威几何。

## 提案：由桌面仲裁的窗口会话

**尚未实现。** 优先采用由合成器支持、带版本的桌面 Portal 会话。协商捕获、输入、坐标单位及窗口、输出、座席的不透明标识。桌面授权允许提供方建立会话，不取代 DSH 应用授权或系统输入批准。撤销、锁屏、提供方退出或断连时终止会话。此信任模型不防御已被攻陷的驱动；若需防御，必须让桌面能独立验证 Host 的批准。

| 事务 | 桌面侧职责 |
| --- | --- |
| 绑定 | 利用经核验的 UID、`pidfd` 或 PID 加启动时间、启动作用域或 cgroup 将窗口关联到唯一应用。考虑辅助进程、Flatpak、Snap 和子进程。归属不确定时拒绝。 |
| 捕获 | 从同一次呈现状态返回图像、代次、内容矩形和可逆映射。排除阴影和非内容边框。先限定为单一线性变换；混合缩放时分块或拒绝，不猜比例。 |
| 跟踪 | 纳入有归属的弹窗和临时窗口。移动、缩放、重新映射、遮挡、替换或关闭时使相关证明失效。复用 PID 或标题不能让旧帧重新生效。 |
| 派发 | 在同一个合成器事务中复核授权、窗口、代次、内容落点、可见性、座席及必要的前台状态，然后路由事件或返回 `WINDOW_CHANGED` 或 `WINDOW_NOT_FOCUSED`。区分定向客户端事件和系统输入。取消时只清理自己持有的合成输入；单独报告结果不确定、拒绝、不可用及已派发。 |

### 实施顺序

1. 规定状态机、错误、取消和超时。开放工具前，先用参考服务验证旧帧、窗口遮挡、弹窗、PID 复用、焦点变化、用户按住按键和断连。
2. 在 Umbriel 中试做 Portal 后端。私有 IPC 留在桌面侧。合成器可以自行关联句柄，不必先改 wlroots；若无法实现与帧绑定的几何或原子派发，再向上游提出扩展需求。
3. 与 Portal、Wayland 上游讨论契约。至少两个独立实现通过同一组测试后，再增加通用 Rust 客户端。外部适配器必须显式配置、验证连接对端并协商能力。不要根据桌面名称执行命令。
4. 单独处理 XWayland：共享连接和客户端自报的 `_NET_WM_PID` 需要可信的 X 服务器映射。完整 X11 会话的信任模型不同；可评估 XRes 和 Composite/Damage，但不宣称隔离强度相同。

## 桌面调研队列

下表是按版本调查的线索，不是通过记录。每种组合都应遵循[图形环境验收流程](../tests/fixtures/README.zh.md#图形环境验收)。

| 目标 | 待核查的问题 |
| --- | --- |
| [Umbriel](https://github.com/noctalia-dev/xdg-desktop-portal-umbriel) | 参考后端能否提供与帧绑定的几何？已调查的 Portal 不提供 RemoteDesktop 注入。 |
| Sway 与 [xdg-desktop-portal-wlr](https://github.com/emersion/xdg-desktop-portal-wlr) | 实际会话提供哪些协议和源类型？ScreenCast 不意味着有 RemoteDesktop。 |
| [GNOME / Mutter](https://github.com/GNOME/xdg-desktop-portal-gnome) 和 [KDE / KWin](https://github.com/KDE/xdg-desktop-portal-kde) | 分别测试选窗、焦点和设备授权，不预设存在 wlr 协议。 |
| [niri](https://niri-wm.github.io/niri/Screencasting.html) | 核对 GNOME Portal 路由及共享源变化时的失效行为。 |
| [Hyprland](https://wiki.hypr.land/Hypr-Ecosystem/xdg-desktop-portal-hyprland/) | 核对混合 Portal 路由、浮动窗口和多输出缩放。 |
| 完整 [X11 / EWMH](https://specifications.freedesktop.org/wm-spec/latest/) | 核对窗口管理器只实现部分规范时的行为、活动窗口竞态、同名窗口、GTK/Qt 客户端和输出布局。 |
