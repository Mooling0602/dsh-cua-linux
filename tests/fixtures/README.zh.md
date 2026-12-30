# 测试覆盖与隔离夹具

[English](README.md) · 简体中文

先运行[离线检查](../../DEVELOP.zh.md#离线检查)。本指南区分隔离证据与桌面验收。默认测试不会打开真实显示器、Portal、`/dev/uinput` 或宿主输入设备。

## 测试层次

| 检查 | 验证内容 | 不能证明 |
| --- | --- | --- |
| Rust 单元测试 | JSONL/UTF-8 限制、带路由前缀选择器校验、世界与授权代数、过期/歧义身份、图像校验、输出几何、假设备输入取消、相对 uinput 移动、指定激活行、焦点/目标检查与指示器绘制 | 真实合成器行为、硬件响应或应用效果 |
| [native-contract.mjs](../native-contract.mjs) | 真实辅助程序启动、严格 `hello`、请求 ID、限制、EOF 与错误；`--pending` 创建临时桌面条目，检查两个带路由前缀的空闲候选、待定选择与授权而不启动、图标以及无限定或未知选择器拒绝 | 真实应用同意或图形启动 |
| [test.mjs](../test.mjs) | 装配包元数据与 `0.4.1-alpha.1` 依赖版本、与共享 CUA 一致的 Cordis 和 Schemastery 版本范围、共享配置默认值（`simulateUserInput`、批准、批准超时与 `progressiveDisclosure`）、完整八语言 locale 元数据与设置文案，以及默认/非法配置 | 设置页渲染 |
| [seam.mjs](../seam.mjs) | 真实共享注册表、提供方初始化、含 Host 解析坐标与相对 `moveBy` 的官方指导组合、含随包行为规范的共享 `computer-use` 技能按需披露、`offerSkill: false` 的仅 API 模式、关闭 `progressiveDisclosure` 及无技能工具时的内联回退，以及释放和卸载 | 真实桌面权限 |
| [native.mjs](../native.mjs) | 共享 `NativeClient` 用私有 hello 启动真实辅助程序，检查能力和状态，并在隔离的本地状态下复用通道，在首次截图请求前关闭保存 | 通过打包 Host 解析 Linux 状态 |
| [host.mjs](../host.mjs) | 验证 `tool-cua` 的原始、程序、省略和禁用四种预设下的工具、提示词和技能隔离。真实 Host 后面的受控 Node 驱动对端，覆盖原始与程序路径的共享 schema 与程序对象、带路由选择、额外选项与无限定拒绝、同意/拒绝、自动启动、图标、过期快照、动作、附件、必需系统输入标志、拒绝不支持的 `typeText` 以及拒绝不被绕过；还覆盖 0.4 默认系统输入策略、归一化坐标到窗口坐标点的映射、原始/程序路径 `moveBy`、批准触发且携带所选 `windowId` 的 `activate`，以及每 Agent 默认按需披露通过共享 `computer-use` 技能提供 Linux 指导 | 原生启动、真实焦点、实际像素或输入派发 |

[offline.json](offline.json) 是 `[method, params, expected]` 三元组列表。对象是精确结果，字符串是错误码。请求顺序发送。只断言隔离协议行为，绝不让夹具触碰宿主桌面。

## 可选原生与桌面测试

默认单元测试使用隔离环境。忽略的测试需要单独准备的私有服务，不能不加区分地一起运行。`desktop::outputs::tests::live_session_exposes_output_layout` 是显式只读实时探测，不属于私有夹具。

独立 Portal 持久化测试使用私有 DBus 守护进程、模拟 ScreenCast 服务、临时状态和合成令牌。它检查显示器与窗口的四种组合、令牌轮换和关闭保存后的首次视觉捕获，在读取媒体前停止：

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test portal_persistence -- --ignored
```

无头 Umbriel 桌面夹具提供自有运行时、显示和总线，需要隔离路径中的 `umbriel`、`zenity`、`dbus-daemon` 和 AT-SPI 服务；绝不能指向用户显示器。

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --test-threads=1 --nocapture
```

它比较能力与状态，在两个夹具窗口间切换前台，验证激活动作及视觉启动处理。无头合成器不是内核沙箱；这些测试绝不打开真实 `/dev/uinput` 或派发宿主输入。

打包版 Host 变体需要通过 `DSH_CUA_TEST_PLUGIN` 指定绝对路径的已装配 `0.4.1-alpha.1` 插件目录。Nix 定义仍描述旧布局，不会自动装配。在目标桌面版中实际运行前，打包行为仍未验证。

```sh
DSH_CUA_TEST_PLUGIN=/absolute/plugin cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --nocapture
```

## Umbriel IPC 原型

[umbriel_ipc_private.rs](../umbriel_ipc_private.rs) 只是测试原型，不是生产驱动后端或依赖。私有单输出合成器使用显式夹具套接字且不接触宿主输入。`fixtures/private_seat.rs` 是仅测试的虚拟指针辅助；适配器模拟逐次批准，不代表 Host UI。只运行父夹具命令：

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test umbriel_ipc_private -- --ignored --exact private_umbriel_ipc_capture_coordinates_and_consent --nocapture
```

夹具根据新鲜 IPC 校验几何，把授权绑定到 PID/启动时间，拒绝过期帧，并限制指针动作只能执行一次已批准的私有点击。IPC 复核与派发不是原子的。这不证明 Host 同意 UI、生产后端支持、Portal、AT-SPI、多输出、键盘行为或崩溃恢复。

## 图形环境验收

1. 确定版本、可丢弃的图形 VM、测试数据、风险和回退步骤。不要使用个人账户或凭据。
2. 用户安装包并亲自操作所有系统提示。记录 DSH/提供方/合成器版本、输出布局、缩放、能力及 Portal 是否可用。
3. 对照[提供方参考](../../src/cua-linux/README.zh.md)检查 AT-SPI 与尽力而为的视觉发现、带路由选择、启动、拒绝、捕获、激活、输入门槛、撤销、设置 UI 和清理。覆盖归一化坐标、相对 `moveBy` 及批准触发的激活、多输出、混合缩放、取消、不支持的焦点后端，以及共享 `computer-use` 技能以预期的 API/Linux 指导与可选行为规范出现、按 `progressiveDisclosure` 与 `offerSkill` 模式工作并卸载。
4. 分别报告无头、VM 和硬件结果。跳过的或仅桌面可测的检查应标为未验证；单元测试及受控 Host 测试不是真实桌面验收。
