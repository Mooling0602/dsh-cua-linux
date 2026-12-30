# 打包与 Desktop 兼容性

[English](compatibility.md) · 简体中文

**目标：x86_64 与 aarch64 Linux 上的 DSH `0.4.1-alpha.1`。** 提供方源码位于 [src/cua-linux](../src/cua-linux/)，并声明 `engines.dsh: ^0.4.1-alpha.1`。它只支持 0.4 契约，不保留面向更早 DSH 版本的兼容层。[driver](../nix/cua-driver.nix) 与 [provider](../nix/default.nix) Nix 定义仍引用旧的源码布局，无法装配当前包。独立的 [TypeScript 编译器定义](../nix/typescript.nix) 仍可用于开发。

## 包内容

为目标 Linux 系统构建。包含：

- [package.json](../src/cua-linux/package.json) 与完整的 `lib/` 输出：`index.js`、`guidance.js`、`native-runtime.js`、它们的源码映射以及 `lib/types/` 下的声明文件。包入口为 `lib/index.js`，声明入口为 `lib/types/index.d.ts`。包是私有的；仅发布源码并不是安装包。
- [locale](../src/cua-linux/locale/) 下导出的英文（`en`）、中文（`zh`）、日文（`ja`）、西班牙文（`es`）、法文（`fr`）、德文（`de`）、俄文（`ru`）与葡萄牙文（`pt`）资源，包含插件元数据以及 `saveScreenCaptureAuthorization` 的标题与描述。它们供渲染配置的提供方使用；插件不安装独立技能目录，也不读取 `dshLinux` 捕获设置。
- 可执行的 `bin/dsh-cua-atspi` 与 `bin/dsh-cua-ui` 条目。UI helper 只运行可选的指示器。将两个可执行文件放在一起，或在 driver 旁安排同级 `dsh-cua-ui`。为二者提供相同的运行环境。
- 一份共享的 `@deepseek-ai/dsh-cua` 模块实例，以及声明的 Host peer/包依赖。重复安装共享包会分裂 CuaAccess 状态。不要仅为运行提供方而附带 npm 开发工具。
- 包清单包含 `src/` 下的源码，供检查与 `./src/*` 导入；运行时入口仍是 `lib/index.js`。

## 原生运行时

[历史包装定义](../nix/cua-driver.nix)是依赖清单，不是当前可工作的构建配方。非 Nix 打包必须提供等价项。保留用户的图形会话环境；绝不要替换为 root 服务或另一个桌面。

| 设施 | 分发方责任 |
| --- | --- |
| 可访问性与应用发现 | 提供 AT-SPI（`at-spi2-core`）、DBus 以及标准 XDG 桌面条目/图标。Driver 使用已登录会话的 AT-SPI 注册表，本身不启用可访问性。通过共享技能或内联回退提供的提供方指导协助用户授权后的诊断。 |
| 当前桌面截图 | 提供可给出 ScreenCast 窗口/显示器源的 Portal 后端、PipeWire、GStreamer 以及所需插件。保留会话总线、`XDG_RUNTIME_DIR`、显示与 Portal 环境。 |
| 焦点与视觉发现 | 提供完整 EWMH X11 会话，或公开所需 wlroots foreign-toplevel 与 output-management 协议的 Wayland 合成器。不支持的会话失败关闭；不捆绑 GNOME Shell/KWin 适配器。 |
| 指示器 | 可选的 Wayland layer-shell 指示器只绘制窗口边框、指针和点击波纹，不需要字体或字体查询工具。请勿捆绑字体或覆盖用户的字体设置。指示器显示失败绝不会导致输入失败。 |
| 窗口动作与输入 | 通过编译后的 driver 链接 X11RB/evdev/zbus 与 Wayland 客户端库。输入要求操作用户对 `/dev/uinput` 的访问权限、显式逐调用 `useSystemInput: true` 以及 Host 的系统输入批准策略。共享 0.4 默认允许请求，除非另有配置，首次显式请求会询问许可。 |

## 集成检查清单

1. **组合。** 通过 Host 支持的运行时组启用 Computer Use，并包含声明了注入依赖的 Linux 提供方。验证在 Host 禁用 Computer Use 会撤回提供方与工具。另行检查[预设注册](../src/cua-linux/README.zh.md#setup)：省略或禁用 `tool-cua` 后，该预设应当看不到两种 CUA 工具、提示词段落和共享技能，其他预设不受影响。在默认 `progressiveDisclosure: true`、已挂载技能注册表且模型可见 `skill` 工具时，只暴露共享 `computer-use` 技能：`offerSkill` 为 `true` 时，它包含完整 API 与 Linux 指导及随包行为规范；为 `false` 时仍可为模型调用，但不可由用户调用，且只含 API 与 Linux 指导。将 `progressiveDisclosure` 设为 `false` 或当前作用域无法提供该技能时，恢复完整内联指导；同时关闭技能提供与按需披露时，不保留任何 `computer-use` 技能。Linux 不注册自己的技能。保持 UI 偏好源连接，避免把缺失权限当作允许系统输入。
2. **Host 兼容性。** Linux 直接使用官方共享 0.4 工具 schema、原始 `cua` 操作与程序 `cua` 对象，遵循 Windows 和 macOS 提供方形状。提供方不包装工具定义、替换程序注册表，也不注册自定义方法或技能。共享 Host 代码将截图像素与 `normalized: true` 比例解析为窗口坐标点，将 `moveBy` 作为有符号 32 位相对移动直接转发且不要求帧，并可在已批准的 `moveBy` 派发前发送可选的 `activate.windowId`。Linux 原生代码校验所选行或当前 grant/epoch 的显示窗口 id。Linux 路由编码在 `listApps`/`findApps` 返回的带路由前缀 id 中；`getApp` 只接受这些 `at-spi:` 或 `visual:` id，`launchApp` 只接受 `appHandle`。纯名称、无限定 id 与额外选项全部失败关闭。不存在 `setInteraction`、`show` 或 Linux 专属兼容层。每次升级时重新检查提供方能力与共享 API 兼容性；不修改任何共享包文件。
3. **权限报告。** `getCapabilities` 只返回共享字段；`permissionStatus` 保留 Linux helper 状态字段。应用访问与系统输入批准仍由共享 CUA 拥有。提供方宣告 `systemInput: true`、`appLevelAccessibility: true`、`keyboard: ['app', 'window']`、`coordinateSpace: 'screenshot-pixels'` 与 `browser: false`。原生权限观测彼此独立：`accessibility` 报告 AT-SPI 注册表，`screenRecording` 即使在 AT-SPI 不可用时也报告 Portal 捕获能力，`permissionStatus.systemInput` 报告内核输入与桌面后端能力，不要求 AT-SPI 可用。校验、类型和界面须保留 Linux `permissionStatus` 的两个布尔字段：`windowCapture`（单窗口）和 `monitorCapture`（整个选定输出）。`screenRecording` 是二者的并集，不代表支持单窗口或已有授权。仅当 `windowCapture === true` 时才提示支持单窗口；遇到缺少字段的旧状态只显示通用说明。每个受支持的显式原始/对象系统输入调用都要求 `useSystemInput: true`；`typeText` 不被宣告，因为共享操作缺少该标志。共享 0.4 默认 `blockSystemInput` 未设置（允许请求）、`requireSystemInputApproval: true` 且 `approvalTimeoutMs: 30000`。`simulateUserInput: true` 会被拒绝，因为 Linux 不提供模拟输入活动追踪；它绝不会发送给原生 helper。
4. **偏好设置。** 共享 UI 不会自动渲染此提供方的持久化开关。提供 `saveScreenCaptureAuthorization` 的分发方必须将其绑定到 `cua-linux` 配置，并渲染插件本地化标题/描述。提供方已将该布尔值声明为动态配置（volatile），无需再修改 schema、通道或装配包测试。请配套交付 TypeScript 和 Rust 组件。不要在补丁中重复文案。该设置只允许私有 Portal 恢复令牌保存，不绕过选择器。不读取 `mode`、`virtualScreen` 与 `preview` 设置。
5. **打包验收。** 对实际装配并具有 `0.4.1-alpha.1` 依赖的包运行[离线检查](../DEVELOP.zh.md#离线检查)。然后在打包后的 Desktop 中验证：同意允许/拒绝、共享 `computer-use` 技能的内容与存在/移除、按需指导和内联回退、`listApps`/`findApps` 带路由前缀 id、无限定选择器拒绝、AT-SPI 发现/动作与截图、视觉定位器选择/捕获/全局输入、归一化坐标、相对 `moveBy`、批准触发的窗口激活、设置写入/UI 显示、撤销与卸载。受控 Node peer 与上游单元测试不能证明打包后的 Desktop 验收。
