# 测试覆盖与隔离夹具

[English](README.md) · 简体中文

先运行[离线检查命令](../../DEVELOP.zh.md#离线检查)。本文说明每项检查能证明什么、如何选跑私有图形测试，以及哪些行为仍需用户在桌面环境中验收。历史对照基线是 `main@7651eb7` 上的 Python 测试，不是当前分支还要运行的另一套实现。

## 各层测试能提供的证据

| 检查 | 覆盖范围 | 不能证明的事项 |
| --- | --- | --- |
| Rust 单元测试 | JSONL 与 UTF-8 限制、句柄与授权隔离、歧义或过期目标、图像校验、焦点检查、输出映射、假设备上的按住与取消、主题选择和界面消息 | 实际合成器行为、硬件输入或应用响应 |
| [native-contract.mjs](../native-contract.mjs) | 真实驱动的启动、请求 ID、结果上限、错误及 EOF。`--pending` 增加临时桌面条目、两种环境的显式选择、授权 ID、图标和检测意外启动的标记。 | 运行中的应用、真实授权或图形化启动 |
| [test.mjs](../test.mjs) | 安装包导出、版本、两种语言的偏好项翻译、配置默认值、覆盖、非法值和驱动协议 | 设置页渲染 |
| [seam.mjs](../seam.mjs) | 真实共享注册表、提供方初始化、技能注册与撤回 | 桌面权限 |
| [native-rc3.mjs](../native-rc3.mjs) | 共享 `NativeClient` 与 Rust 驱动通信，调用 `getCapabilities` 和 `permissionStatus` 后释放资源 | 通过共享 Host 权限联合类型解析 Linux 状态 |
| [host-rc3.mjs](../host-rc3.mjs) | 真实 Host 与受控 Node 对端：原始及程序模式校验、允许与拒绝、自动启动、图标传递、切换、常规方法、过期状态、动作、附件处理和系统输入标志 | 原生启动、真实焦点、实际捕获的像素或注入的事件 |

[offline.json](offline.json) 保存 `[method, params, expected]` 三元组。对象表示完整结果，字符串表示错误码。每次只发送一个请求。有状态用例只在假总线和假设备上采集。按出现顺序分配句柄别名，拒绝未知引用。保留稳定选择器原值，授权 ID 必须匹配 `^[0-9a-f]{64}$`。断言修复后的预期行为，不要沿用旧实现的错误输出。

## 私有 Sway 与无障碍测试

从仓库根目录运行，确保有无头 Sway、`swaymsg`、`grim`、`dbus-daemon`、AT-SPI 服务、Zenity、XKB 工具和可用字体。服务文件不在 `/usr/share/dbus-1/accessibility-services` 时请设置 `DSH_CUA_ATSPI_SERVICES`。保留下面的筛选条件：`live_session_exposes_output_layout` 会读取登录会话，不属于私有测试。

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --lib -- --ignored --test-threads=1 atspi::tests:: session::tests:: launch::tests:: overlay::tests::
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test ui_private -- --ignored --test-threads=1
```

- 私有 D-Bus 测试检查独立注册表、树、动作、窗口框架状态、当前桌面同名目标的区分和私有进程重新绑定。Sway 测试覆盖启动、几何、绘制和资源回收。
- [ui_private.rs](../ui_private.rs) 检查指示器像素及清除、预览抓帧、位置、尺寸调整、焦点和点击提示，以及关闭和崩溃恢复。不证明其他宿主合成器的浮动策略或实际 GTK/Qt 主题渲染效果。
- 另在私有 Sway 中使用原生驱动和 KWrite 验证过双向交互切换及 24 次冷启动输入。这是特定环境的观察结果，不是自动化 KWrite 测试套件，也不保证其他应用的行为。

## 私有 headless Umbriel 回归

独立的 [portal_persistence.rs](../portal_persistence.rs) 测试启动私有 D-Bus 守护进程和模拟 ScreenCast 服务，只使用临时状态和合成令牌。它验证无效流之后仍会替换令牌，以及后续连接能够复用；不会访问桌面或真实 Portal。

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test portal_persistence -- --ignored
```

[desktop_private.rs](../desktop_private.rs) 创建临时 `XDG_RUNTIME_DIR`，启动关闭 XWayland 和自动启动项的无头 Umbriel，并提供独立的会话总线和无障碍总线。子进程环境重新构建，不继承用户的显示或总线地址。将 `umbriel`、`zenity` 和 `dbus-daemon` 放在 `PATH` 中，并按上文准备 AT-SPI 服务。只跑 Rust 测试时不要设置 `DSH_CUA_TEST_PLUGIN`。

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test desktop_private -- --ignored --test-threads=1 --nocapture
```

[模拟 Portal](portal.rs) 覆盖缺少窗口源、取消、原因不明的失败、拒绝、超时和 `Request.Close`，不会访问真实选择器或 PipeWire 流。桌面测试对照能力与权限状态，在两个 Zenity 窗口间切换前台，检查重复激活并拒绝错误的前台目标。其他用例会在新窗口出现后刷新已有后端，启动临时视觉桌面条目，并检查待启动句柄保持不变、退出后窗口消失。

**无头环境不是内核沙箱。** 就绪探测可能检查 `/dev/uinput` 能否打开。不得在这些测试中创建真实输入设备或向宿主发送事件。设备初始化期间失焦和缺少指针帧的情况应由假设备测试覆盖。

### 可选的打包版 Host 集成

需要 Node 24 和包含声明依赖的可信[已组装包](../../docs/compatibility.zh.md#包内文件)。夹具不会组装插件；当前 Nix 驱动和提供方构建定义仍引用旧源码布局。将 `DSH_CUA_TEST_PLUGIN` 设为另行组装的插件包绝对路径，重新运行上一条命令。不要指向单个驱动文件。夹具会向 [integration.mjs](../integration.mjs) 提供 PID 和私有环境；不要手工传入 `--private-focus`。

脚本使用临时 DSH 状态和独立 Cordis 上下文，不使用用户配置。它在不同会话中分别拒绝和允许访问，始终禁用系统输入，检查没有 Portal 时无法截图，再激活 Alpha、拒绝过期快照和错误窗口、写入并读回无障碍控件，最后确认 Alpha 退出而 Beta 仍在运行。脚本使用应用授权决定，而不是共享的系统状态联合类型；尚未针对打包版 rc.4 桌面版重新运行，受控 Host 检查不能替代这项验收。

## Umbriel IPC 原型

[umbriel_ipc_private.rs](../umbriel_ipc_private.rs) 只用于实验，不是驱动后端。它启动私有单输出合成器和两个探针子进程，显式指定私有套接字，关闭 XWayland 和自动启动项，不使用宿主输入设备。确保 `PATH` 中有 `umbriel`、`dbus-daemon` 和 `xkbcli`。只运行父测试，不要单独执行 `fixture_probe_client`。

```sh
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --test umbriel_ipc_private -- --ignored --exact private_umbriel_ipc_capture_coordinates_and_consent --nocapture
```

- [umbriel_ipc.rs](umbriel_ipc.rs) 查询 `windows` 和 `outputs`，按标识关联 ext 顶层窗口，捕获共享内存帧及其变换、尺寸和呈现时间。只接受 Normal 与 ARGB/XRGB8888。只有夹具准备阶段使用 `window-focus`。
- [umbriel_probe.rs](umbriel_probe.rs) 缩放时重画四角色块，将左键点击的局部坐标写入 JSONL，并在收到事件的位置绘制 16 像素的品红方块。
- [umbriel_adapter.rs](umbriel_adapter.rs) 将模拟授权绑定到 PID 和启动时间，核对标识、尺寸、标题及应用 ID，在局部坐标加上全局原点前复核几何。一个 `ApprovedOnce` 仅允许一次私有虚拟指针点击。拒绝和撤销都不得打开座席或产生事件。

2026-12-16 在 Umbriel 1.0.0（`7bf60c5823f2bde80ea5878352dd399c1addbd62`）与 wlroots 0.20.2 上连续三次复测通过。`HEADLESS-1` 为 1280×720、缩放 1，两个 360×700 的探针分别在原点 `(274,10)` 和 `(646,10)` 收到局部点击 `(120,350)` 和 `(180,233)`。Beta 移到 `x=460` 后旧帧被拒绝，重新捕获后允许点击 `(180,350)`。后续图像均出现预期标记。生成的 PNG 位于 `src/cua-linux/target/umbriel-ipc-evidence/`。

夹具关闭 `general.show_cheatsheet`，因为启动提示层会消耗首次点击；又因动画会暴露中间尺寸，夹具等待几何稳定 250 毫秒。IPC 复核与派发不是原子操作。实验不覆盖复核后立即移动、真实 Host 批准、启动归属、Portal、AT-SPI、多输出、分数缩放、旋转、键盘、拖动或崩溃恢复。

## 图形环境验收

1. 确定版本、目标桌面、测试数据、风险和回退步骤。用户创建可丢弃的图形虚拟机，安装所需 Portal 并创建快照。不要使用个人文件、账户或生产凭据。
2. 用户安装指定构建并亲自处理所有系统提示。记录 DSH、提供方、合成器和 Portal 版本、输出布局、缩放及能力结果。智能体可以提供步骤，不操作虚拟机或代为批准对话框。
3. 对照[提供方参考](../../src/cua-linux/README.zh.md)核验发现、启动、交互切换、焦点、截图选择、授权复用、拒绝与撤销、键盘、指针和清理。覆盖弹窗、尺寸变化、多输出、混合缩放与取消场景。独立确认操作效果，不能只看派发结果。
4. 分别报告脱敏后的无头、虚拟机与真机结果。缺项标为未测或不支持。必要时恢复快照，并为失败项添加回归用例。

可选的手动集成检查**仅限隔离桌面内部**：用户启动可丢弃的 `zenity --entry`，将 `FIXTURE_PID` 设为其 PID，`PLUGIN_DIR` 设为插件包绝对路径。测试上下文使用 `danger-full-access`。只有在人工验证 Portal 选窗时才设置 `CUA_TEST_PORTAL_WINDOW=1`，并亲自选择夹具窗口。此项不测试坐标点击。

```sh
node --expose-internals tests/integration.mjs "${PLUGIN_DIR:?}" "${FIXTURE_PID:?}"
```
