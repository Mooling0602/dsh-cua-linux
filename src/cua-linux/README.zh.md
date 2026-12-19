---
description: "选择环境和交互方式，配置 Linux 提供方，并通过自动电脑操作控制应用。"
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

[English](README.md) · 简体中文

本文说明 [package.json](package.json) 所声明 DSH 版本中 `cua` 和 `cua_run_code` 的 Linux 选项与行为。首次使用见[开始使用](../../README.zh.md#开始使用)，桌面版集成见[打包与兼容性](../../docs/compatibility.zh.md)。

## 选择交互方式

分别选择 `mode` 和 `interaction`。前者指定操作环境，而不是显示器或工作区。需要识别应用或操作具体控件时，优先选择 AT-SPI。

| `mode` | `interaction` | 目标和观察内容 | 输入范围 |
| --- | --- | --- | --- |
| `current` | `at-spi` | 无障碍应用及其元素树。Portal 捕获用户所选的窗口，但不证明其归属。 | 元素动作及核验前台后的系统按键。不支持坐标指针输入。 |
| `current` | `visual` | 按标题或应用 ID 尽力定位。图像覆盖**用户所选的整个显示输出**，不是指定窗口。 | 全局系统输入。按键发给当前焦点，点击可能落到其他应用上。 |
| `virtual` | `at-spi` | 私有总线上的无障碍应用，可捕获私有窗口。 | 元素动作及私有键盘和指针。 |
| `virtual` | `visual` | 经核验的私有进程和窗口，包括没有无障碍树的应用。 | 私有键盘和指针。不合成无障碍元素。 |

操作前检查 `cua.getCapabilities()`。列出的方法、键盘作用域、无障碍、`screenRecording` 和系统输入标志表示可用能力，不代表已授权或所有目标都支持。`sessionLocked` 为真时停止；状态未知时先确认会话已解锁。失败后不要自动切换环境或改用保证更弱的交互方式。

## 配置

在 `cua-linux` 条目的 `config` 下设置以下字段。示例展示 Linux 专属字段的默认值。

```yaml
config:
  indicator: true
  preview: true
  saveScreenCaptureAuthorization: false
  virtualScreen:
    width: 1280
    height: 720
```

| 字段 | 作用与限制 |
| --- | --- |
| `virtualScreen.width`、`virtualScreen.height` | 输出像素尺寸。各项须为 1 到 16384 的整数，总像素数不得超过 40,000,000。虚拟屏只有这两个尺寸选项。 |
| `preview` | 在宿主上显示普通可调整大小的窗口。首次显示时请求浮动放置，布局由宿主合成器决定。 |
| `indicator` | 启用可选的[视觉反馈](#视觉反馈)。关闭它不会禁用输入。 |
| `saveScreenCaptureAuthorization` | 在带 Linux 设置界面的构建中，对应**偏好设置 → 保存屏幕捕获授权**。控制 [Portal 授权复用](#portal-授权)，不控制应用或输入批准。 |
| `helperPath` | 默认为相对编译后入口的包内 `../bin/dsh-cua-atspi`。覆盖时必须指定匹配驱动的绝对路径。 |
| `screenshotTimeoutMs` | 默认为 `30000`，上限为 `timeoutMs`。包含用户选择捕获源的时间。 |

共享 CUA 字段保持原有语义。`approvalTimeoutMs` 控制授权询问的时限，而非原生操作时限。`screenshotTarget` 限制交付图像的大小，不改变桌面的逻辑尺寸。工具呈现与技能见[模型体验](#模型体验)。

## 发现、授权与启动

`cua.listApps()` 和 `cua.getState().apps` 列出可观察的运行目标。严格绑定的实例按进程和环境去重，各种绑定共用进程生命周期内的 `id`。当前桌面视觉条目使用原始窗口标题，标题为空时使用应用 ID。其 `id` 是临时定位符，不是 PID 或持久窗口标识。名称不带屏幕或交互方式后缀。

`cua.findApps(query)` 还会列出尚未按运行中的可执行文件或名称匹配到的安装项。传 `null` 或空字符串可列出全部条目。未运行条目标为 `isRunning: false` 和 `identity: null`。原样使用返回的 `id`；适用时用返回的 `identity` 或 PID 字符串消除歧义。唯一的原始标题或应用 ID 也能选中当前桌面视觉定位项。图标仅供展示。

| 程序调用 | 原始方法和必填 `params` |
| --- | --- |
| `cua.getApp(selector, { mode, interaction })` | `getApp` → `{ selector, mode, interaction }` |
| `app.launch({ mode, interaction })` | `launchApp` → `{ appHandle, mode, interaction }` |
| `app.setInteraction(interaction)` | `setInteraction` → `{ appHandle, interaction }` |

选择选项缺失、非法或多余时，在授权或启动前报错。运行中的匹配项只在另一环境时返回 `APP_MODE_MISMATCH`；多个匹配项返回 `AMBIGUOUS_APP`；缺少所需绑定时返回 `INTERACTION_UNAVAILABLE`。

`getApp` 通过 DSH 请求应用访问权。Linux 将应用授权标为 `persistable: false`，不要依赖跨连接记住的允许决定。选择应用不会读取元素树、激活窗口、选择显示器或批准系统输入。被拒绝或撤销授权后停止操作该应用，丢弃受影响的句柄，再次申请前先取得明确许可。

如果只匹配到未运行的安装项，通常会在授权后由 `getApp` 自动完成启动，返回已进入运行状态的同一句柄。当前桌面启动需要与所选交互方式对应的无障碍注册表或视觉后端。启动器将任务转交其他进程组，或在 25 秒内未出现新目标，都可能导致无法取得可用句柄。显式 `launchApp` 只适用于仍在原环境待启动的句柄，可以在启动前改变交互方式，不能另起实例。

启动前阅读 `linux-app-launch`。当 CUA 无法传递必要的启动参数或环境变量时，Linux 允许经用户授权后直接从 shell 启动。这样不会取得句柄，操作前要重新发现应用并申请访问。不得用这种方式绕过拒绝决定。

### 切换交互方式

在虚拟屏上，两种绑定都必须唯一对应同一个存活进程。切换返回 `{ interaction, changed }`，不重新启动。若 `changed: true`，应重新调用 `app.getWindows()`，丢弃旧窗口对象、元素 ID、快照、图像和坐标。切回也不会让旧观察重新生效。失败时保留原偏好。

在当前桌面上，两个方向都需要另行调用 `getApp`。视觉定位项没有经核验的进程身份，因此原地切换返回 `INTERACTION_UNAVAILABLE`。重复当前选择返回 `changed: false`；对视觉定位项来说，这不代表已检查目标是否存活。

## 窗口与无障碍动作

先调用 `app.getWindows()`（原始方法 `listWindows`），再将不透明 ID 传给 `app.getWindow(windowId)`。选择窗口不会抢占焦点。原生 Wayland 的无障碍边界可能是窗口局部坐标。当前桌面视觉交互只提供一个观察窗口，成功截图前其边界为占位值；`getState` 只描述观察面，不返回元素树。

| 操作 | 契约 |
| --- | --- |
| `window.getAccessibilityTree()`（原始方法 `getState`） | 返回完整编号的 AT-SPI 树，忽略 `showDiff`。`includeMenus` 和 `details` 可展开更多信息。`maxElements` 默认 2000（上限 10000），`maxDepth` 默认 25（上限 100）。新读取会使旧 ID 失效。 |
| `listActions`、`getActionSchema`、`performAction` | 使用当前树中列出的确切动作名称。Linux 动作不接收额外参数。仅有视觉绑定的目标对元素动作返回 `UNSUPPORTED_OPERATION`。 |
| `invoke`、`setValue`、`click` | 默认动作优先使用 `invoke`。它可以选择按钮唯一的未命名动作，不会在多个动作中猜测。对可编辑控件使用 `setValue`，或用当前元素 ID 调用 `click`。这些无障碍动作不需要系统输入。 |
| `app.activate()` | 仅当前桌面支持。先向用户说明焦点变化。AT-SPI 核验前台窗口，已经处于活动状态时返回 `dispatched: false`。视觉路径向唯一匹配项或唯一活动候选项请求激活，返回 `foregroundChanged: null`。请用新截图确认。 |

激活和当前桌面视觉发现需要完整 X11 会话中的 EWMH，或 Wayland 上各一个 `zwlr_foreign_toplevel_manager_v1` 和 `wl_seat`。XWayland、AT-SPI 的 `ACTIVE` 状态和可用的 Portal 均不能替代它们。没有专用的 GNOME Shell 或 KWin 适配器。不提供后台恢复（`show`）、剪贴板 `paste`、`selectText`、`scroll` 和 `drag`。不要用打字替代剪贴板粘贴请求。

如果 AT-SPI 似乎不可用，在建议视觉交互前应先介绍无障碍方案。协助检查、启用或恢复设置前阅读 `linux-at-spi-setup`。DSH 不会启用无障碍。修改设置需要授权，可能持续生效，也会允许本地辅助客户端读取受支持的元素树。在授权范围内排查会话特有的问题；安装软件、变更权限和重启都需要另行批准。

## 截图与坐标

`window.getScreenshot()`（原始方法 `screenshot`）返回附件。使用交付图像的像素尺寸，而非原生边界。相对坐标为 0 到 999 的整数千分比。窗口移动、尺寸变化、目标替换或交互方式改变后，先前的定位依据失效。

- **虚拟屏：** 直接从私有合成器捕获。坐标输入前先对所选窗口重新截图。帧已过期或缺失时要重新观察，不要盲目重试。
- **当前桌面视觉交互：** `click` 和 `mouseMove` 通过当前布局映射最新截图中的输出局部坐标。无法读取 X11 根窗口布局或 Wayland 输出管理器时，派发前即失败。`toggleMouse` 作用于指针当前位置。

### Portal 授权

说明涉及的应用、窗口或输出以及用途。只能由用户亲自选择、批准或取消。不得通过 CUA 或脚本操作权限对话框。当前桌面 AT-SPI 每次截图都会打开仅限窗口的选择器。视觉捕获建立仅限监视器的会话，在当前连接内复用该输出，直到失败、取消、撤销或断连。

开启 `saveScreenCaptureAuthorization` 后，驱动会请求 Portal 持久保存监视器选择。Portal 仍可能要求重选或撤销授权。只有驱动可以处理保存在 `$XDG_STATE_HOME/dsh-cua-linux/screencast-restore-token`（回退到 `~/.local/state/dsh-cua-linux/screencast-restore-token`）的不透明令牌。不要自行读取、打印、编辑或复制它。私有锁会在驱动进程间串行化令牌的恢复和替换；等待计入截图时限，锁或状态目录不可用时截图会失败。恢复时取消或拒绝会丢弃失效令牌。关闭选项会在驱动启动时尝试删除本地令牌，不撤销系统级授权；存储不可访问或其他进程持锁时可能删除失败。窗口捕获从不使用该令牌。

取消返回 `SCREENSHOT_CANCELLED`，拒绝返回 `PERMISSION_DENIED`，缺少后端支持返回 `UNSUPPORTED_OPERATION`。出错或超时后不要自动重新打开选择器。取消或拒绝后需等待用户明确许可。

## 键盘与指针输入

当前桌面系统输入要求用户允许发起请求（默认关闭）、取得必要的会话批准、使用受支持的后端、拥有操作系统对 `/dev/uinput` 的访问权，并且**每个受支持的调用都传入 `useSystemInput: true`**。关闭请求开关后即使已获批准也会被阻止。AT-SPI 在打开设备前和派发前分别核验前台归属，不持续锁定焦点。视觉输入没有这项保护。

`pressKey` 和 `sendKeyEvent` 接受可打印的 US-ASCII 字符及带修饰键的命名按键。共享 `typeText` 接口没有系统输入标志，因此不能在当前桌面打字。在虚拟屏上省略 `useSystemInput`，私有座席的 `typeText` 支持 Unicode。即使操作取消，也要用对应的抬起事件释放按住的按键和鼠标按钮。

### 视觉反馈

开启 `indicator` 后，支持 layer-shell 的 Wayland 宿主可以为当前桌面视觉指针移动显示标记，为点击显示涟漪。此路径没有可描边的已核验应用矩形。同时开启 `preview` 时，虚拟屏视觉点击会在宿主预览中显示约 900 毫秒的蓝点和涟漪，不出现在私有截图中。AT-SPI 动作不触发该效果。

`dispatched: true` 表示动作已发出，不表示应用已响应。依赖操作结果前先重新观察。若动作可能已经派发，出错、取消或超时后不要重放。

## 模型体验

`agentPreset` 默认为 `ptc`。组合后的预设与该值匹配时提供原始 `cua`，其他预设使用独立的 `cua_run_code` 工具。设置 `agentPreset: false` 会直接选择原始调用。存在技能注册表时，`offerSkill: true` 会注册 `computer-use` 和两个 Linux 补充技能，直到卸载。设置 `offerSkill: false` 时改为内联提供 Linux 流程。

在程序中只展示下一步判断所需的信息。例如，以下调用列出候选项，不会选择或启动应用：

```ts
const caps = await cua.getCapabilities()
inspect(caps)
if (caps.sessionLocked === false) inspect(await cua.findApps('Calculator'))
```

指引和参数结构构成提示前缀的一部分，修改它们可能影响前缀缓存复用。加载技能时才加入其说明。保留的对象留在程序内存中；`inspect(...)` 会将文本或图像加入对话。大树和截图可能增加 token 用量。
