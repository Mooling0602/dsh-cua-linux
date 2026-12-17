---
description: "显式选择当前桌面或隔离的虚拟屏，以及无障碍或视觉交互方式，在 Linux 上发现并操作应用。"
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

[English](README.md) | 中文

## 概述

`@mooling0602/dsh-cua-linux` 是 DeepSeek Harness Desktop 自动电脑操作面向 Linux 的下游提供方，目标共享包版本为 `0.3.0-rc.3`。它把共享的 `cua` 工具和 `cua_run_code` 对象 API 接到 Rust 原生驱动，区分用户的**当前桌面**与本项目隔离的**虚拟屏**，也区分 AT-SPI 无障碍交互与视觉交互。当前桌面的视觉访问有意保持粗粒度和尽力而为：按标题或 app ID 定位窗口而不建立进程身份，捕获一个由用户选择的输出，并在独立系统输入许可下通过 `uinput` 进行全局注入。虚拟屏的视觉访问仍保留经过验证的私有窗口交互。本页说明 Linux 专属语义和限制；打包和日常使用见仓库的[用户说明](../../README.zh.md)与[维护说明](../../CONTEXT.md)。

本提供方目前是供打包和开发使用的源码包，不是可直接安装到官方桌面版的独立插件。发行版打包仍在从 `rc.2` 迁移，详见[开发备注](#dev-note)。

## 目录

- [运行条件与配置](#setup)
- [接口语义](#interface-semantics)
- [权限模型](#permissions)
- [交互规范](#interaction-rules)
- [实现概述](#implementation)
- [模型体验](#model-experience)
- [已知限制与后续工作](#known-limitations-and-deferred-work)
- [相关文档](#related-documentation)

<a id="setup"></a>
## 运行条件与配置

本提供方面向 Linux `x86_64` 和 `aarch64`，与 `rc.3` 共享 CUA 实现组合使用，并依赖其中可写的注册对象来加入 Linux 专属选项；它不修改共享包文件。只有本仓库还不是桌面发行包：打包项目必须为所选目标提供 helper 可执行文件、运行库和环境。

每个 Agent 以及每次权限状态查询都会获得独立的短时 Rust helper 进程。插件启动 helper 后先通过标准输入发送一行带版本的 `hello` 配置，再把连接交给共享 `NativeClient`；原生 helper 不是系统常驻守护进程。运行时封装必须提供 AT-SPI、Portal 捕获、PipeWire／GStreamer、`libxkbcommon`、私有 headless Sway 和 `grim` 使用的库与数据；仅从源码运行时还须满足 [CONTEXT](../../CONTEXT.md) 中的构建要求。

在 `cua-linux` 行的 `config` 中设置提供方字段，共享 CUA 选项也可同时继承。Linux 专属字段如下：

```yaml
config:
  indicator: true
  preview: true
  virtualScreen:
    width: 1280
    height: 720
```

| 字段 | 默认值 | 含义 |
| --- | --- | --- |
| `helperPath` | 包内的 `../bin/dsh-cua-atspi` | 匹配驱动二进制的绝对路径；相对路径在启动前被拒绝。插件与驱动必须使用同一套 `hello` 和请求契约。 |
| `screenshotTimeoutMs` | `30000` | 单次截图请求的截止时间，包含用户在当前桌面 Portal 选窗中花费的时间；实际值受 `timeoutMs` 上限约束。 |
| `indicator` | `true` | 允许可选的桌面指示器进程及其 layer-shell 表面；显示失败不会取消应用操作。 |
| `preview` | `true` | 允许可选的虚拟屏预览进程及其普通顶层表面；显示失败不会取消私有会话。 |
| `virtualScreen.width`、`virtualScreen.height` | `1280`、`720` | 私有输出的像素尺寸。每项为 1～16384 的整数，乘积不超过 40,000,000。 |

`agentPreset`、`offerSkill`、`approvalTimeoutMs`、操作期限、响应大小限制和截图尺寸设置等共享字段保持 `rc.3` 的语义。挂载了 skill 注册表时，`offerSkill` 注册共享 `computer-use` skill 以及本提供方补充的 `linux-at-spi-setup` skill；提供方卸载时两者都会撤回。设为 `offerSkill: false` 时两者都不注册，Linux 指引会保留内联的 AT-SPI 启用步骤。`agentPreset: 'ptc'` 暴露 `cua_run_code`，其他预设或 `false` 决定原始 `cua` 工具的呈现方式。设置 `helperPath` 或其他共享字段不会给 Linux 环境和交互方式添加默认值，它们在选择应用时仍然必须显式给出。

<a id="interface-semantics"></a>
## 接口语义

### 应用发现

`cua.listApps()` 对每个进程环境列出一次可观察的 AT-SPI 与虚拟屏视觉实例，同时列出当前桌面新鲜的视觉窗口定位项。严格进程实例使用进程生命周期内的 `id`，其各绑定共用该标识；当前桌面视觉行以原始窗口标题（没有标题时用 app ID）为名称，其 `id` 只代表这对标题／app ID 定位信息，不携带 PID、启动时间、几何、工作区或持久窗口身份。名称是原始显示名，不带环境或交互方式后缀。`cua.getState().apps` 来自这项发现结果。

`cua.findApps(query)` 搜索已安装桌面条目，并追加尚未被匹配运行可执行文件或名称代表的条目；结果也包含匹配查询的新鲜当前桌面视觉窗口定位项，这些定位项不证明进程正在运行，也不能映射为安装身份。未运行条目报告 `isRunning: false`、`identity: null` 和原始显示名；运行中条目和视觉定位项报告 `isRunning: true`。安装项只有取得应用授权后才能启动到虚拟屏。这仍不是完全以安装项为主目录的目录服务，桌面条目别名也不建立可信身份。

对严格实例，`id` 标识一个环境中的一个进程；对当前桌面视觉行，`id` 只标识一组标题／app ID 定位信息，窗口变化后可能消失或改变。发现结果已经给出不透明 `id` 时，不要根据显示名、窗口标题或翻译文本自行构造选择器；请原样传递返回值。当前桌面视觉 `getApp` 也可以用唯一且原始的标题或 app ID 临时定位窗口。始终显式选择所需的环境和交互方式。

### 环境与交互方式

程序 API 为 `cua.getApp(selector, { mode, interaction })`。原始 `cua` 调用在 `params` 中传入 `params.selector`、`params.mode` 和 `params.interaction`；原始 `launchApp` 必填 `params.appHandle`、`params.mode` 和 `params.interaction`，原始 `setInteraction` 必填 `{ appHandle, interaction }`。缺失、非法或多余选项会在应用授权、启动或原生请求派发之前按参数错误拒绝。不存在默认环境或交互方式。

- `mode: 'current'` 指向用户当前真实的图形环境。它支持 AT-SPI 应用、按标题／app ID 定位的尽力而为视觉窗口、整输出观察和独立获准的全局输入，也不能启动未运行的应用。
- `mode: 'virtual'` 指向私有虚拟屏，支持 AT-SPI 应用和经过验证的视觉窗口。取得授权后，可在其中以所选交互方式启动已停止的安装项。
- `interaction: 'at-spi'` 选择无障碍应用对象，以及它的树和无障碍元素动作。
- `interaction: 'visual'` 在虚拟屏选择经过验证的私有窗口进程；在当前桌面选择尽力而为的标题／app ID 定位项和一个用户选择的显示输出，不建立应用归属、前台状态或输入范围保证。

选择只针对指定环境和交互方式。如果运行中的匹配实例只在另一个环境，`getApp` 返回 `APP_MODE_MISMATCH`，不会切换环境或另起实例。多个匹配定位项或实例返回 `AMBIGUOUS_APP`；存在匹配目标但没有所需交互时返回 `INTERACTION_UNAVAILABLE`。当前桌面视觉选择只有在后端新鲜窗口匹配时才成功；当前桌面模式下未运行的安装项返回 `UNSUPPORTED_MODE`。只有当前没有匹配实例运行，且安装项可以按所选交互方式在 `virtual` 中启动时，成功的授权才会启动它；拒绝或启动失败不会留下新进程。

`app.setInteraction('at-spi' | 'visual')` 和原始 `setInteraction` 可改变严格活动目标的交互偏好，不另起进程、不改变环境，返回 `{ interaction, changed }`；重复当前值返回 `changed: false`。对严格目标，驱动先验证记录的进程身份和所需交互的唯一绑定；实际切换成功后，旧窗口、元素 ID、快照、截图以及像素和相对坐标全部失效，切回也不会复活，失败保留旧偏好。当前桌面视觉定位项没有可供验证或重绑定的活动进程身份：重复 `visual` 不检查存活而直接返回 `changed: false`，请求 `at-spi` 则返回 `INTERACTION_UNAVAILABLE` 且句柄不变。`app.launch(options)` 和原始 `launchApp` 同样必填两个选项，但目前只接受仍在待启动状态的虚拟屏句柄；对已经运行的申请求额外实例不受支持。

### 应用与窗口操作

- `cua.getApp` 在返回 App 前请求应用授权。它本身不读取树、不激活窗口、不选择输出，也不授予系统输入权限。选择应用或取得 Window 对象不移动焦点。
- 启用桌面无障碍总线后，才能使用 AT-SPI 应用对象。驱动会为严格句柄核对所属无障碍总线、唯一对端、对象路径、进程和可执行文件；虚拟屏中 AT-SPI 和视觉绑定可以描述同一个进程。只有窗口而没有无障碍元素的应用不提供合成元素：它可以列出窗口描述并截图，但元素动作返回 `UNSUPPORTED_OPERATION`。当前桌面视觉句柄没有无障碍对象；其 `listWindows` 只返回一个与授权范围绑定的显示观察窗口，元素操作均不支持。
- `window.getAccessibilityTree()` 返回完整编号的 AT-SPI 树；Linux 不应用 `showDiff`。支持选项包括 `maxElements`（上限 10000）、`maxDepth`（上限 100）以及适用的菜单和详情选项。新读取会使旧元素 ID 失效。`getActionSchema`、`listActions`、`performAction`、`invoke` 和 `setValue` 作用于当前树；`invoke` 会选择默认无障碍动作，或在只有一个无名动作时选择它，不在多个无名动作中猜测。当前桌面视觉句柄的 `getState` 只说明整输出观察，不返回无障碍树。
- `app.activate()` 只在当前桌面提供。对拥有受支持后端的 AT-SPI 应用，完整 X11 使用 EWMH，Wayland 须实际通告 wlroots foreign-toplevel 管理器和座席；只有同一个后端窗口已激活得到确认才报告成功。对当前桌面视觉定位项，驱动重新用记录的标题／app ID 提示匹配后端窗口，向唯一候选（或标题改变后唯一处于活动的候选）提交一次聚焦请求，返回 `{ dispatched: true, foregroundChanged: null }`；这只是请求已派发，不证明焦点或成功，应用新截图确认。缺失或歧义会失败。虚拟屏不提供激活，提供方也不宣告 `show` 或后台恢复。
- 剪贴板 `paste`、`scroll`、`drag` 和 `selectText` 未提供。不要用 `typeText` 代替剪贴板粘贴，也不要在操作未出现在已宣告能力中时猜测其他方法。

### 截图与坐标

当前桌面的 AT-SPI 窗口截图每次新开仅面向窗口的 XDG Desktop Portal ScreenCast 选择器；Portal 把流限制在所选窗口上，却不证明所属应用，因此这种窗口截图不能授权坐标指针输入。当前桌面视觉截图改为首次成功捕获时打开仅面向监视器的 ScreenCast 选择器，并在该驱动连接内保留用户选定的这个单输出会话；用户只需要选一次输出，后续捕获复用它而不再次弹出选择器。每帧通过 PipeWire／GStreamer 获取，报告合成器坐标中的输出逻辑边界，捕获错误、取消、撤销或断连后丢弃会话；不保存恢复令牌或持久授权。视觉截图展示整个所选输出，不证明可见窗口或应用。取消返回 `SCREENSHOT_CANCELLED`，明确拒绝返回 `PERMISSION_DENIED`，缺少 Portal、监看源或 GStreamer 返回 `UNSUPPORTED_OPERATION`。`screenRecording` 只表示后端可用，不表示用户已经同意。

虚拟屏的截图直接从私有合成器取得，不打开 Portal 对话框。一次成功的新截图会为该选定窗口建立已验证的视觉坐标帧。坐标 `click` 和指针移动由私有座席处理并要求该帧；`drag` 不在提供的方法中。`getState` 返回完整树，截图响应分别给出编码图实际像素尺寸和原生窗口边界。完成观察后可传交付截图像素或受支持的整数千分比相对坐标；窗口移动、改变大小、被替换或重新绑定交互都会使帧失效。当前桌面视觉截图只为所选监视器上的全局 `uinput` 建立输出局部屏幕坐标，不证明某个应用窗口；当前桌面的 AT-SPI Portal 截图仍然有意不能作为指针帧。

<a id="permissions"></a>
## 权限模型

### 应用访问

DSH 共享 CUA 服务负责应用授权、已保存决定、审批提示和撤销。首次选择尚无决定的应用时，界面会询问允许或拒绝，并可勾选记住选择；未勾选时，允许只对当前对话有效，只有明确保存的“始终允许”才跨对话生效。同一对话委派的子智能体沿用该对话授权，分叉或新对话另行询问。拒绝或撤销会关闭受影响的连接，使旧应用和窗口句柄失效。请求被取消或超时后不要重放输入，应重新读取状态并在需要时取得新句柄。Linux 提供方不增加第二套审批窗口，也不会放宽这些决定。

授权依据提供方的原生应用身份，而不是显示文本。AT-SPI 句柄绑定到总线实例、唯一对端、对象路径、PID 和可执行文件；虚拟屏视觉句柄绑定到记录进程的启动滴答、可执行文件及其经过验证的私有窗口。当前桌面视觉句柄不同：授权范围仅限于该句柄和对话，其目标只保存用于新鲜查找的标题／app ID 提示；这些提示从不构成其他窗口的身份、归属或授权，也不会跨连接记住应用。查找失败或存在歧义时不会挑选最可能的目标。桌面条目别名和唯一标题可辅助严格 wlroots 窗口与无障碍应用的焦点核对，但标题从不建立归属或授权。

### 系统输入

应用访问与使用宿主系统键盘或鼠标的权限相互独立。「允许请求使用系统鼠标和键盘」默认关闭。开启后用户仍可能需要在每个会话首次使用系统输入时批准一次；该批准不能替代每次受支持调用必填的 `useSystemInput: true`。关闭开关时共享层会隐藏或拒绝该选项，之前已批准的会话也受此限制；它不是应用授权，也不扩展对其他应用的许可。

在当前桌面，系统输入要求当前会话可打开 `/dev/uinput` 并存在受支持的桌面后端。对 AT-SPI 键盘操作，驱动还在创建设备前核对所选无障碍窗口是否位于前台，并在派发前再次核对；打字期间不会锁住焦点。AT-SPI 坐标指针操作仍不可用，因为 Portal 窗口截图不被接受为指针帧。对当前桌面视觉句柄，每个受支持的键盘、指针或按钮调用仍需要 `useSystemInput: true`：键盘事件经全局 `uinput` 发给当前焦点，点击和鼠标移动需要新鲜的所选输出截图，并通过当前输出布局映射，`toggleMouse` 作用于当前指针位置。这些动作都是尽力而为的全局桌面输入，绝不宣称局限于提示的应用内或准确命中截图中的坐标目标；读不到输出布局时，移动或点击会在派发前失败。AT-SPI 的 `invoke`、`setValue` 等不依赖系统输入。共享 `rc.3` 的 `typeText` 没有 `useSystemInput` 选项，因此当前桌面仍不能用它走系统打字输入，可对可编辑 AT-SPI 控件使用 `setValue`。`pressKey` 和 `sendKeyEvent` 只在系统输入开关允许且每次调用显式带标志时用于当前桌面，额外的严格核对只适用于 AT-SPI 路径。

虚拟屏的正常应用输入不使用宿主内核座席。它的私有 Sway 会话通过 wlroots 虚拟设备协议提供自己的键盘和指针，因此在其中打字或指向不需要系统输入批准，应省略 `useSystemInput`。其键盘可借助生成的键映射输入 Unicode 文本，但剪贴板粘贴仍未实现。显式按下的合成键归所在连接持有，即使其他调用失败或被取消，也必须用对应的 `sendKeyEvent` 释放。

### 系统前提

在桌面总线上启用 AT-SPI 会让本地辅助客户端观察无障碍树；它既不批准某个 DSH 应用，也不共享 Portal 输出或授予系统输入。当前桌面任务中 AT-SPI 看起来不可用时，指引要求模型主动说明 AT-SPI 通常比尽力而为的视觉交互更强，并且自己可以在用户授权后从登录会话的 shell 检查并启用它。精确的检查、启用和恢复命令、持久化影响、应用重启前提及授权边界都在 `linux-at-spi-setup` skill 中；模型必须先提供这一选择并等待用户授权，才能修改设置。`getCapabilities()` 报告无障碍根和 Portal 捕获当前是否可用以及会话是否锁定；提供方的权限状态扩展还报告当前系统输入是否就绪。二者都不是授权记录。Portal 选择是用户决定；当前桌面视觉成功选定一个监视器后只在对应驱动连接的内存中保留到截图失败或连接结束，不持久化，重连后不会静默使用。`/dev/uinput` 访问是当前会话用户持有的操作系统权限；驱动不会为取得它而提权。缺少前提时返回明确的不可用或权限错误，不静默改用其他后端。

<a id="interaction-rules"></a>
## 交互规范

1. 选择操作前检查 `cua.getCapabilities()` 和当前发现结果。能力标志描述可用路径，不代表用户已批准应用或目标已经存在。Linux 返回原始显示名，其中没有环境、交互或可信身份信息。
2. 在 `getApp` 中显式选择环境和交互方式。原始工具和程序 API 都必填 `mode` 与 `interaction`；缺失、格式错误或多余选项在授权和启动前失败。不要根据名称、应用状态或其他环境的结果推断模式，也不要在所选选择失败后自动改到 `virtual` 或 `at-spi` 重试。
3. 优先在已观察的 AT-SPI 树上执行元素动作，元素 ID 只取自最近一次成功读取。虚拟屏的已验证坐标点击要求新鲜窗口截图，窗口改变大小、移动或切换后要重新截图。当前桌面视觉点击使用最近一次成功的整输出截图和所选监视器的当前布局来移动全局系统输入，但不验证哪个窗口收到事件，依赖效果前应检查新截图。当前桌面的 AT-SPI Portal 截图仍不能启用指针输入。
4. 选择应用、选择窗口／显示观察面、激活和输入是不同步骤。激活严格当前桌面 AT-SPI 应用会通过 EWMH 或实际通告的 wlroots 协议提交请求，只有验证成功才报告确认；激活当前桌面视觉定位项只提交一次按新鲜标题／app ID 匹配的请求，返回 `dispatched: true` 和未知的前台变化，应以截图确认。选择应用、定位项或显示面都不改变宿主焦点。虚拟屏没有单独激活操作，输入由其私有的焦点窗口接收。
5. 遵守系统输入开关和不同交互方式的检查。只有用户开启允许请求且所需的会话批准成功，才在每个受支持调用上传 `useSystemInput: true`。严格 AT-SPI 前台检查可失败关闭；当前桌面视觉的全局键盘／指针输入是尽力而为，不会限制在所选应用内。激活前先向用户说明焦点变化；一次检查成功不阻止之后焦点改变。虚拟屏省略该参数并使用自己的私有座席。
6. `dispatched: true` 表示输入已交给原生路由，不表示应用已经采用它。继续依赖该效果的步骤前，应重新读取状态或截图。超时、取消或在可能已派发后失败时，不要盲目重放；显式持有的合成键即使因其他调用失败，也要用匹配的 `sendKeyEvent` 松开。
7. Portal 对话框出现后由用户选择、取消或拒绝。不要通过 CUA、脚本或工具自动操作、关闭、批准或绕过 Portal 选择器、系统权限对话框或应用授权卡片。当前桌面视觉捕获由用户在首次成功时为一个驱动连接选定一个输出；不要把这个输出声称为应用窗口，也不要在出错后未经新的尝试和同意语义继续复用捕获。取消、拒绝或超时后，必须等待用户明确允许才能再次尝试该捕获。不要保存 Portal 会话或恢复令牌。授权被撤销或无障碍连接断开后，应重新取得句柄，而不是继续使用旧对象。

<a id="implementation"></a>
## 实现概述

### TypeScript 接缝

插件入口是 [index.ts](index.ts)：它通过共享 `installCua` 注册提供方，宣告 Linux 能力，从 [guidance.ts](guidance.ts) 提供平台指引，并在 `offerSkill` 为 true 时注册来自 [skill.ts](skill.ts) 的 Linux 补充 skill。[native-runtime.ts](native-runtime.ts) 为每个 Agent 或查询启动一个 Rust helper 并写入内部 `hello` 帧，之后按共享 `NativeClient` 的 JSONL 协议通信。它编译到 `dist/` 下的六个运行模块：`index.js`、`guidance.js`、`skill.js`、`native-runtime.js`、`linux-interface.js` 和 `linux-bridge.js`；打包必须包含这六个文件和 locale 文件。

共享 `rc.3` 没有扩展严格请求 schema 或程序对象门面的提供方钩子。[linux-interface.ts](linux-interface.ts) 因此保留已注册定义对象，原地包装其可写 schema 和执行函数，并通过共享工具注册表为 `cua_run_code` 安装 Linux 对象包装，卸载提供方时撤销这次 include。[linux-bridge.ts](linux-bridge.ts) 提供程序内的 `getApp` 选项，以及 `app.setInteraction` 和 `app.launch` 行为。这些字段通过原本允许的请求字段组成内部信封传给 Rust；未修改的原版 `rc.3` 客户端不能假定理解 Linux 选项。这项适配固定于 `rc.3`，共享包变化时必须复核；源码依据见 [CONTEXT](../../CONTEXT.md)。

### 原生驱动

原生 crate 位于 `native/`。其 JSONL 循环检查限制与取消，解码 Linux 内部信封，再把已授权操作分派给对应模块。每条驱动连接为当前桌面视觉共享一个可选的监视器 ScreenCast 会话：只有首次截图才创建，后续视觉截图复用它，捕获失败或进程退出时丢弃。视觉发现与激活使用新鲜后端窗口快照（完整 X11 EWMH，或实际通告的 wlroots foreign-toplevel 管理器和座席），只保存标题／app ID 提示，从不保存 PID、启动时间、几何、工作区或持久窗口 ID。视觉键盘与指针输入只能在显式逐调用标志下共用该连接的 `/dev/uinput` 设备，指针坐标还需要只读的 X11 根窗口或 wlroots 输出管理器布局探测。严格 AT-SPI 操作保留各自的身份与前台核对。虚拟屏仍创建独立 headless Sway 合成器、会话总线、无障碍总线和 XDG 运行时，只在其内部启动应用，从自己的输出或窗口捕获，并通过自己的 wlr 座席注入输入。可选预览和指示器由同包的 `dsh-cua-ui` 进程绘制。

Linux 没有通用的焦点服务，本驱动也不包含 GNOME Shell 或 KWin 的 Wayland 适配器。当前桌面视觉支持有意限定为在受支持后端上按标题／app ID 查找并提交请求式激活，不宣称验证过焦点、限制到应用内或准确命中坐标。后端不会调用某个合成器的私有 CLI，也不会从用户桌面跨入虚拟屏。私有环境共享用户的文件、设置和凭据；隔离的是它的显示、输入座席和总线。会话清理、覆盖层前提和运行时打包细节见 [CONTEXT.md](../../CONTEXT.md)。

<a id="model-experience"></a>
## 模型体验

### 模型可见内容

提供方工具可见时，模型会收到 Linux 平台指引、共享 Computer Use 说明和参数 schema。启用 `offerSkill` 时，技能目录还会列出 `linux-at-spi-setup`；指引要求模型在协助设置前阅读它，并在 AT-SPI 缺失时主动提出这条更强的无障碍路径，而不是静默默认采用视觉交互。原始 `cua` 调用会看到 `getApp`、`launchApp` 和 `setInteraction` 上显式的 `mode`、`interaction` 字段；`cua_run_code` 程序通过注入的 Linux 对象门面使用相同选项，同时保留普通 App 和 Window 方法。指引要求模型查看当前发现结果而不是猜 ID，显式选择环境，并通过 `inspect(...)` 展示它需要看到的文字或截图。返回的截图是带实际像素尺寸的已保存附件，只有被展示的图片才进入模型提示。选择应用或保留 App 对象本身不提供无障碍快照，也不批准输入。

### Token 影响

提供方启用后，平台指引、schema 和操作规则构成固定的提示前缀。模型读取 `linux-at-spi-setup` skill 时才加入其设置说明；技能目录只贡献名称和描述。在 CUA 程序中，调用把观察结果返回程序内存；只有传给 `inspect` 的值才会作为文字或图片展示给模型。读取更大的树、展示截图或增加检查调用会增加 token。在程序中保留 App 或 Window 对象不会为每个句柄追加 token。能力或效果检查的失败仍会出现在程序结果中，应显式处理，不能靠改用另一条路径隐藏。

### KV Cache 影响

改变提供方启用状态、共享系统输入可用性或指引会改变提示前缀，使已有前缀的缓存无法复用。通过 `inspect` 展示的结果追加到对话历史。在程序中保留应用句柄不改变早先消息，但成功调用 `setInteraction`、连接断开、授权撤销或重连会使旧观察失效，因此下一次模型可见的读取使用新状态。

<a id="known-limitations-and-deferred-work"></a>
## 已知限制与后续工作

- 当前桌面视觉访问已经提供，但仍有意保持尽力而为，不是经过验证的应用窗口能力。标题／app ID 定位项可能过期、重复或改变，激活只是请求并返回 `foregroundChanged: null`，截图显示用户选定的一个完整输出，系统输入是全局的。这条路径没有可信窗口归属、几何、工作区、稳定窗口 ID 或精确前台验证；需要这些保证时不要使用它。
- 当前桌面视觉的发现和激活需要完整 X11 EWMH 后端，或实际通告 wlroots foreign-toplevel 管理器和座席的 Wayland 合成器；全局指针映射还需要完整 X11 根窗口或通告的 wlroots 输出管理器。GNOME／KDE Wayland 以及使用私有或缺失接口的合成器不支持，驱动也不按桌面名分支。标题／app ID 匹配有歧义时会失败；无法读取布局时，指针输入在派发前报错。
- 真实图形验收范围仍窄于单元／协议检查。只读输出管理器探测已在开发用 Wayland 会话通过，模拟／私有测试覆盖解析、帧映射和门控；真实端到端 Portal 监视器选择、GStreamer 帧、`/dev/uinput` 指针取整、完整 X11 EWMH、多输出混合缩放布局、GNOME／KDE 行为、无 layer-shell 的指示器以及在线 AT-SPI／视觉切换仍需显式图形桌面验收。受控对端只能证明协议与清理行为。
- 未修改的共享 `rc.3` 没有 Linux 权限状态成员，也没有给 `typeText` 的逐调用系统输入路由。本包通过包装 `rc.3` 注册内部实现显式环境和交互选项，并通过自身扩展状态路径返回 Linux 权限信息。升级时必须一起复核接缝、原始 schema、程序门面和权限呈现。
- 当前桌面共享 `typeText` 仍因未修改的 `rc.3` 没有 `useSystemInput` 选项而不可用。当前桌面 AT-SPI 坐标指针操作不可用；当前桌面视觉的全局指针移动、点击和鼠标按钮仅在系统输入已开启、每次带 `useSystemInput: true`、需要时已有新鲜的所选输出截图且输出布局可读时才可用。剪贴板 `paste`、`scroll`、`drag`、`selectText` 和后台窗口 `show` 仍未提供。键盘理解可打印 US 布局 ASCII 及命名按键／修饰键，不是通用 Unicode 文本注入；虚拟屏可向自己的私有座席输入 Unicode。
- 不支持对已经运行的应用请求额外实例。只有待启动的虚拟屏安装项能携带显式选项启动，已有 App 对象保持原来的模式。一个应用可能拥有多个窗口，或只返回空的无障碍框架；当前桌面视觉的每个窗口只是定位项，选定后共享同一套显示观察行为。当前桌面视觉句柄不能原地切换到 AT-SPI。
- 可选预览依赖普通 Wayland 表面及受支持的 viewport／呈现能力，指示器还需要 layer-shell。关闭它们，或宿主缺少相应表面协议，不会启用其他覆盖层，也不影响已经获准的非视觉操作。虚拟屏不是文件、设置或凭据的安全沙箱。
- 发行打包尚未完成。仓库源码和包元数据面向 `rc.3`，但旧 Nix 封装和兼容文件仍描述 `rc.2`；组装桌面版需等待打包项目迁移。[开发备注](#dev-note) 说明如何验证源码构建，不代表当前已有可分发安装包。
- 现阶段落地的当前桌面视觉尽力而为路径有明确限制：每条驱动连接只捕获一个监视器，从不按应用窗口捕获；需要上述后端、Portal 和 GStreamer 前提；焦点切换、窗口移动或输出布局变化后，全局命中可能不准或过期；激活只返回粗粒度结果而不证明成功。它不引入可信窗口身份、稳定窗口 ID、精确帧权威或限制在应用内的系统输入。每次派发后都应把截图当作新鲜观察并重新核对状态。

<a id="dev-note"></a>
### 开发备注

开发与验证步骤见 [CONTEXT.md](../../CONTEXT.md)，兼容性计划见 [DEVELOP.md](../../DEVELOP.md)。从源码构建需要 Node.js 24、TypeScript 6.0.3、Rust 1.99.1 或兼容稳定工具链，以及可解析的已发布 `@deepseek-ai/dsh-cua@0.3.0-rc.3`。主要离线检查为：

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
nix run .#typescript -- --noEmit -p src/cua-linux/tsconfig.json
```

`rc.3` Host 接缝和契约检查位于 [tests](../../tests)；它们在适用处同时使用真实共享注册表、受控原生对端和真实 Rust 驱动，但不替代真实图形桌面的验收。运行时封装、Nix 目标和未来的独立适配器包由打包项目负责；修改共享 CUA 包属于上游工作，不在本仓库职责内。

<a id="related-documentation"></a>
## 相关文档

- [仓库说明（简体中文）](../../README.zh.md)
- [维护、运行与测试说明](../../CONTEXT.md)
- [开发与兼容性计划](../../DEVELOP.md)
