---
description: "通过共享 Computer Use 应用与窗口对象操作 Linux 当前桌面的应用。"
kind: "package-reference"
---

# @mooling0602/dsh-cua-linux

[English](README.md) | 中文

## 概述

本包通过共享 `@deepseek-ai/dsh-cua` 执行器安装 Linux Computer Use 提供方。它只面向登录用户的**当前桌面**，并暴露标准的 `cua` 原始操作与 `cua_run_code` 程序对象。发现接口返回的应用选择器带有路由前缀：`at-spi:` 选择严格的 AT-SPI 应用，`visual:` 选择一个刻意保持尽力而为语义的标题或应用 ID 定位器，对应一个用户选定的输出。应用访问、系统输入批准、观察和原生派发彼此独立。本页说明 Linux 的行为；授权、工具注册、日志和对象外观由共享包拥有。

## 目录

- [运行条件与配置](#setup)
- [接口语义](#interface-semantics)
- [交互规范](#interaction-rules)
- [模型体验](#model-experience)
- [已知限制与后续工作](#known-limitations-and-deferred-work)

<a id="setup"></a>
## 运行条件与配置

提供方仅面向 Linux x86_64 或 aarch64 上的 DSH `0.4.1-alpha.1`，并声明 `engines.dsh: ^0.4.1-alpha.1`。它不保留面向更早 DSH 版本的兼容层。保持包目录及其声明的 peer 依赖对 Host 可用。源码位于 [src](src/)，原生代码位于 [native](native/)，TypeScript 构建输出 `lib/index.js`，类型声明位于 `lib/types/`。解析声明的依赖后，在仓库根目录运行 `npx --no-install tsc -p src/cua-linux/tsconfig.json`；Rust helper 使用 `cargo build --manifest-path src/cua-linux/Cargo.toml --locked` 构建。

此源码树不随包附带已构建的 helper。请将 `bin/dsh-cua-atspi` 安装在 `lib/` 旁；默认 helper 路径是同级 `bin/dsh-cua-atspi` 可执行文件。可选的指示器 helper `bin/dsh-cua-ui` 也会在其旁边查找。如需使用另一个受信任的 helper，可将 `helperPath` 设为它的绝对路径。Nix driver 与 provider 定义仍描述旧的源码布局，不是当前可用的安装步骤；参见[打包与兼容性](../../docs/compatibility.zh.md)。

在 Host 启用 Computer Use 后，还要检查智能体预设。内置 `ptc` 预设暴露 `cua`，供 `run_code` 内的 `tools.cua` 使用；`standard` 和 `cua-mcp` 暴露 `cua_run_code`。极简和聊天模式默认不提供电脑操作。自定义预设或已保存的插件列表需要将以下条目添加到预设的 `config.plugins`，而不是 Linux 提供方的配置中：

```yaml
- id: tool-cua
  name: '@deepseek-ai/dsh-tool-cua'
  config:
    exposedTool: cua_run_code
```

原始调用使用 `exposedTool: cua`。省略该条目或在与 `name` 同级的位置设置 `disabled: true`，即可从该预设撤回两种工具、操作指引和共享技能。没有预设的智能体默认使用 `cua_run_code`。

通过 `cua-linux` 条目配置提供方。所有字段都是可选的：

```yaml
- id: cua-linux
  config:
    indicator: true
    saveScreenCaptureAuthorization: false
    screenshotTimeoutMs: 30000
```

| 字段 | 默认值 | 含义 |
| --- | --- | --- |
| `indicator` | `true` | 启用可选的 layer-shell 指示器 helper。它只提供尽力而为的反馈；其失败绝不会取消或改变操作。 |
| `saveScreenCaptureAuthorization` | `false` | 允许 driver 在私有本地状态中保存 Portal 的不透明显示器恢复令牌，供后续视觉捕获复用。它不会绕过选择器，也不会授权输入。 |
| `screenshotTimeoutMs` | `30000` | 单次捕获的截止时间，包含用户在 Portal 选择器中花费的时间；创建通道时受 `timeoutMs` 上限约束。 |
| `helperPath` | 包内 `bin/dsh-cua-atspi` | 原生 helper 可执行文件的绝对路径。相对路径会被拒绝。 |
| `agentPreset` | `ptc` | 字符串值启用程序运行时，不再选择预设。设为 `false` 时，已启用电脑操作的预设和无预设的智能体只能使用原始 `cua`。 |
| `offerSkill` | `true` | 是否在共享 `computer-use` 技能中包含共享包的行为规范。按需披露启用时，设为 `false` 仍提供仅含 API 与 Linux 指导、可被模型调用但不可由用户调用的技能。不注册任何 Linux 专属技能。 |
| `progressiveDisclosure` | `true` | 使用共享的按需指导：技能注册表已挂载且模型可见 `skill` 工具时，系统提示词只指向共享 `computer-use` 技能，技能内容包含完整 API 与 Linux 指导（`offerSkill` 为 `true` 时还包含随包行为规范）。设为 `false` 或当前作用域无法提供该技能时，恢复完整内联指导。 |
| `maxElements` / `maxDepth` | `2000` / `25` | 单次读取的默认可访问性遍历限制；共享请求可按调用提高或降低限制。 |
| `blockSystemInput` / `requireSystemInputApproval` / `approvalTimeoutMs` | 共享 CUA 默认值：未设置 / `true` / `30000` | 共享的显式系统输入控制。不设置 `blockSystemInput` 时允许请求；在默认批准策略下，首次显式请求会询问许可。Linux 不提供额外绕过，每个受支持的显式调用仍然要求 `useSystemInput: true`。 |
| `simulateUserInput` | `false` | 共享设置只接受 `false`。将其设为 `true` 时，提供方启动会被拒绝，因为 Linux 不提供模拟用户输入的活动追踪；它绝不会被静默忽略。 |

其他 `CuaConfig` 字段使用共享包的默认值和校验。Driver 只接受当前桌面会话环境；它不读取 `mode`、`virtualScreen` 或 `preview` 设置。

<a id="interface-semantics"></a>
## 接口语义

### 应用发现

`cua.listApps()` 返回正在运行且可访问的应用，以及当前桌面的新鲜视觉定位器。AT-SPI 行的 `id` 与 `identity` 均带 `at-spi:` 前缀；视觉行的值带 `visual:` 前缀。视觉定位器根据当前标题或应用 ID 提示生成，不是持久的进程或窗口身份。`cua.getState().apps` 来自 `listApps()`。

`cua.findApps(query)` 返回相同的运行中行，再加上尚未由运行中应用表示的已安装桌面条目。每个空闲的已安装条目会出现两次，一次带 `at-spi:` id，一次带 `visual:` id；空闲行具有 `identity: null` 与 `isRunning: false`。查询对显示名称做不区分大小写的字面子串匹配。`""` 与 `null` 列出所有候选。非空查询必须包含非空白字符，并受 `maxAppMatches` 上限约束；匹配过多时失败，而不是截断。发现操作绝不会启动应用或请求授权。

应将每个返回的 `id` 视为不透明值并原样传递。标签、标题、应用名称和图标都只是展示或路由提示。视觉 id 可能随着窗口变化而消失或改变含义，而 AT-SPI id 命名当前会话中发现的该可访问应用。

### 应用与窗口选择

`cua.getApp(selector)` 只接受来自 `listApps` 或 `findApps` 的带路由前缀 id；不存在 interaction 选项、mode 选项或无限定选择器。`at-spi:` 前缀选择可访问应用路由。`visual:` 前缀选择新鲜的尽力而为定位器路由，并在捕获时对应一个用户选定的输出。纯名称、未知前缀、空选择器和额外选项都会在授权前失败。不要从标签推断路由，也不要在失败后静默切换路由。

会话中首次选择应用时使用共享 Computer Use 授权流程。返回的 `App` 具有 `appHandle`，不会读取可访问性树或激活窗口。选择正在运行的应用返回 `running: true`。选择空闲的已安装条目返回 `running: false` 的待处理句柄；授权后，共享流程会为该句柄调用 `launchApp`，在匹配到新的目标后返回它。被拒绝、失败、超时或有歧义的启动不会留下可用句柄；再次选择前应重新观察。

原始 `launchApp` 只接受 `{ appHandle }`。程序方法 `app.launch()` 不接受参数，并使用已绑定到该句柄的路由。只有仍处于待处理状态的句柄可以启动；启动已经运行的句柄会失败，不会启动第二个实例。Driver 在独立的会话与进程组中启动已批准条目，等待该路由的新目标；失败或超时时只停止这个新进程组。它绝不会将无关的运行中进程当作启动证据。若桌面条目无法表达启动标志、环境变量或参数，用户授权的直接 shell 启动只是一个狭窄的启动例外；之后必须重新发现应用并获取新的 `getApp` 句柄再操作。

提供方不宣告 `setInteraction`、`show` 或 `window.show`，也不自动切换路由。若发现结果同时提供了另一路由，应使用其返回的 id 重新调用 `getApp`。窗口 ID 的作用域限定于所选应用句柄；应将其原样传给应用或窗口方法。

### 权限与系统输入控制

应用访问与系统输入批准彼此独立。共享执行器拥有授权、拒绝、撤销和批准展示；Linux 原生层会在使用前再次检查句柄代次、目标身份和授权。应用图标只作展示，绝不建立身份或授权。

每个受支持的显式系统键盘或指针调用都必须在当次调用中传入 `useSystemInput: true`。省略或传入 `false` 会在访问设备前失败。共享 CUA 0.4 默认允许系统输入请求（`blockSystemInput` 未设置），在默认 `requireSystemInputApproval: true` 策略下要求首次显式请求获得批准，并使用共享 `approvalTimeoutMs` 默认值 30 秒。若配置禁用了系统输入，共享 schema 会拒绝 `useSystemInput: true`，任何 Linux 层都不得绕过该拒绝。若观察到的元素公开了对应动作，`invoke`、`performAction` 和 `setValue` 等 AT-SPI 元素动作仍可不依赖系统输入使用。Portal 窗口截图只是观察，不是注入输入的许可。有关配置控制与授权持久化，参见共享 [Computer Use 包](https://github.com/deepseek-ai/deepseek-harness)；本包不增加私有授权或系统输入策略。

<a id="interaction-rules"></a>
## 交互规范

1. 选择操作前先调用 `cua.getCapabilities()`。Linux 宣告 `activate`、`click`、`findApps`、`getActionSchema`、`getApp`、`getCapabilities`、`getState`、`invoke`、`launchApp`、`listActions`、`listApps`、`listWindows`、`mouseMove`、`performAction`、`pressKey`、`screenshot`、`sendKeyEvent`、`setValue` 和 `toggleMouse`。它不宣告 `show`、`setInteraction`、`typeText`、`paste`、`scroll`、`drag` 或 `selectText`；不要使用未列出的方法或静默模拟它。
2. AT-SPI 读取返回完整可访问性树，其中元素 ID 来自当前快照，是不透明值。使用元素 ID 前先读取；任何新的读取或身份变化都会使旧快照失效。`includeMenus` 与 `details` 可扩展观察内容，`maxElements` 与 `maxDepth` 可覆盖单次读取的已配置遍历限制。`performAction` 需要精确的已公开动作名称，`invoke` 使用默认动作，`setValue` 写入可编辑控件。视觉定位器没有可访问性树；应检查新鲜截图。
3. AT-SPI 截图每次请求都使用 XDG 桌面 Portal 的窗口专用 ScreenCast 选择器。返回图像只限于所选窗口，但不证明其 AT-SPI 所有者，因此不得据此授权坐标输入。视觉捕获的首次成功请求会通过 Portal 选择器请用户选择一个显示器/输出；Driver 会在后续捕获中复用该 ScreenCast 会话及所选输出的合成器矩形，直到取消、拒绝、失败、撤销或通道退出。图像覆盖整个所选输出，不证明哪个应用或窗口可见。绝不要通过 CUA、脚本、模拟输入或其他工具选择、批准、关闭或绕过 Portal 提示。
4. `saveScreenCaptureAuthorization: true` 仅允许 driver 通过 Portal 所有者将 Portal 的不透明恢复令牌保存在 `$XDG_STATE_HOME/dsh-cua-linux/screencast-restore-token`（回退到 `~/.local/state/...`）。绝不要读取、打印、编辑或复制该令牌；它不是应用权限证据，Portal 仍可能提示或撤销。新连接在启动时检查开关，已有连接在下一次请求前检查。驱动发现保存已关闭时会尝试删除本地副本；空闲连接不会立即清理。即使清理失败，关闭期间新开的显示器会话也不会请求持久化、使用或保存令牌。关闭保存不会取消在途请求、关闭已有视频流或撤销系统授权。取消或拒绝后，须等待用户明确许可才能再次尝试选择器；超时或其他失败时应解释发生的情况，不要自动重新打开提示。
5. 严格 AT-SPI 激活在完整 X11 EWMH 会话中或受支持 Wayland 桌面上公开的 wlroots foreign-toplevel 管理器中确认权威前台状态。它验证精确且无歧义的前台目标，在权威信息不可用或有歧义时失败关闭；单独的 AT-SPI `ACTIVE` 状态不是前台证据。视觉激活会重新匹配保存的标题或应用 ID 提示，发出一次后端请求并报告派发，但不证明焦点。共享 0.4 为带 `moveBy: true` 的 `mouseMove` 批准系统输入时，可能先以所选 `windowId` 调用 `activate`；Linux 随后只激活该可见 AT-SPI 行，若该行缺失或离屏则失败关闭。携带 `windowId` 的视觉激活只接受当前 grant/epoch 的显示窗口 id。无论哪条路由，在依赖先前的树、边界或帧前都需要新鲜观察。
6. AT-SPI 系统输入在打开 `/dev/uinput` 前验证所选应用与权威前台目标，并在派发前再次验证。视觉输入是全局尽力而为的 `uinput`：键盘输入送到当前拥有焦点的位置，绝对指针动作需要新鲜所选输出帧与可读输出布局，且都不保证留在提示的应用内。坐标是窗口坐标点：共享 Host 将截图像素或 `normalized: true` 比例解析为窗口坐标点，并在原生派发前移除 `normalized`。已退役的 `relative` 坐标标志不属于 0.4 API。带 `moveBy: true` 的 `mouseMove` 改为通过专用相对指针 uinput 设备，向一个所选窗口发送有符号 32 位 `[dx, dy]`。它不需要截图、可访问性树或输出布局；AT-SPI 要求所选窗口是经验证的前台目标，视觉则要求当前绑定的 grant 与 epoch 对应的显示窗口 id。`systemPointerMoved` 只在请求的位移非零时为真；它报告请求的移动，而非最终指针位置。支持的修饰键为 `ctrl`（或 `control`）、`alt`、`shift` 和 `super`；指针按钮为 `left`、`right` 和 `middle`。按住按键或按钮由原生连接拥有，直到匹配的抬起事件；请及时发送并绝不重放不确定的输入。
7. `typeText` 不被宣告，因为共享 `typeText` 操作没有逐调用的 `useSystemInput` 标志，而当前桌面输入需要它。编辑控件可使用 AT-SPI `setValue`。`paste` 未实现；`scroll`、`drag` 和 `selectText` 不被宣告。`simulateUserInput: true` 在提供方启动时被拒绝，因为 Linux 不模拟用户活动。优先使用已观察到的可访问性动作。`dispatched` 只是派发证据，不是预期效果确认。
8. 不注册任何 Linux 技能。共享 CUA 决定是将 API 参考、Linux AT-SPI 设置流程与启动策略内联，还是通过共享 `computer-use` 技能提供，详见[模型体验](#model-experience)。只有 CUA 无法表达的启动选项才允许用户授权的直接 shell 启动；它不绕过应用授权、Portal 提示或系统输入批准，且之后必须重新发现并选择产生的应用。

<a id="model-experience"></a>
## 模型体验

### 原生应用操作

#### 模型看到什么

原始调用使用共享 `{ method, params }` 形状。发现行包含带路由前缀 id、显示名称、`identity` 与 `isRunning`；`getApp` 只接受该 id 并返回 `appHandle`；窗口和元素操作使用对应返回的 ID。程序调用通过 `cua_run_code` 接收共享 `cua` 对象：`await cua.getApp(id)`，随后在返回的 `App` 和 `Window` 对象上调用方法。Linux 不增加 `setInteraction` 方法、mode 选项或 Linux 专属工具与技能。

在默认的 `progressiveDisclosure: true`、已挂载技能注册表且模型可见 `skill` 工具时，共享 CUA 会用一条要求加载共享 `computer-use` 技能的短指令替代系统提示词中的完整 API 与平台指导。Linux 向该技能提供完整指导，不另外注册技能。`offerSkill: true` 时，共享提供方将其与随包行为规范合并；`offerSkill: false` 时，该技能仍可供模型调用但不可供用户调用，且只包含 API 与 Linux 指导。`progressiveDisclosure` 为 `false` 或当前作用域无法披露该共享技能时，改为内联完整指导。

提供方不宣告共享的 `heldInputState` 能力。因此共享 0.4 既不会为 Linux 程序添加可选的按住输入提醒，也不会暴露按住输入查询或释放方法。按住按键和按钮仍由原生连接拥有：请及时发送匹配的抬起事件，并绝不重放不确定的输入。原生连接关闭时会释放它拥有的合成状态；不要依赖程序失败或取消来释放显式按下。可以使用 `inspect(...values)` 显示观察结果。

#### Token 影响

在内存中处理返回的可访问性树和截图。在 CUA 程序中调用 `inspect(...values)` 显示所需文本或图像。截图像素由共享执行器接纳为附件并以图像内容返回；原生 helper 的 base64 载荷不会在模型文本中重复。原始调用与程序调用共享同一提供方观察和输入策略。按需披露会把较长的 API 与 Linux 指导从初始系统提示词中移出，直到模型加载共享技能。

#### KV 缓存影响

检查过的结果会追加到模型历史。在程序中保留 `App`、`Window` 或返回的观察结果会保持现有提示前缀。新的可访问性读取会替换当前快照，视觉定位器会随窗口变化；应重新观察，而不是复用陈旧 ID 或帧。

<a id="known-limitations-and-deferred-work"></a>
## 已知限制与后续工作

- 提供方只支持登录用户的当前桌面。它绝不创建私有合成器、备用桌面、虚拟屏或回退会话。`mode`、`virtualScreen` 和 `preview` 设置不会被接受。
- AT-SPI 依赖可达的可访问性注册表以及公开其树的应用工具包。Driver 不会自行启用 AT-SPI。用户授权诊断与设置后，应遵循共享指导，无论它从 `computer-use` 技能加载还是以内联形式提供；绝不要把缺失总线当作切换路由的许可。
- 当前桌面视觉访问刻意保持粗粒度。定位器依赖标题或应用 ID 提示，不是经验证的进程或窗口身份。观察的是一个选定输出；Driver 不证明哪个应用拥有它。完整工作区、输出映射、遮挡与中介保证仍是[桌面支持路线图](../../docs/roadmap.zh.md)中的后续工作。
- 系统输入需要逐调用显式传入 `useSystemInput: true`、受支持的桌面后端以及操作用户对 `/dev/uinput` 的访问权限。共享 0.4 默认允许请求并应用其批准策略；`simulateUserInput: true` 会被拒绝。AT-SPI 前台验证仅限完整 X11 EWMH 或公开的 wlroots 协议；其他合成器会失败关闭。视觉系统输入是全局的，可能发送到另一个拥有焦点的应用。相对 `moveBy` 同样是全局尽力而为：它不要求截图或布局，其 `systemPointerMoved` 结果不证明指针到达了某个位置或窗口。
- 提供方不选择启用共享按住输入状态，因此不存在按住输入提醒或按住输入查询/释放 API。显式按下由原生连接拥有，直到匹配的抬起事件或连接释放；不要假设程序失败会自动释放它们。
- `typeText`、`paste`、`scroll`、`drag`、`selectText`、`show`、`window.show` 和 `setInteraction` 不被宣告。请改用受支持的 AT-SPI 元素动作或显式按键与指针原语；绝不要通过 shell 输入模拟缺失方法。
- Portal 必须为截图提供可用的 ScreenCast 选择器。Driver 不会静默替换为其他捕获后端。恢复令牌保存是可选的，也绝不保证 Portal 会跳过提示。
- 仓库中的 Nix 打包定义仍引用旧的源码布局，不是此源码树经验证的安装路径。离线单元、夹具和受控 Host 测试不能证明真实桌面、Portal 或硬件输入行为。

<a id="dev-note"></a>
### 开发备注

无。
