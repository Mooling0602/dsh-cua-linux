# Linux 提供方开发指南

[English](DEVELOP.md) · 简体中文

本文介绍源码构建，以及 Host 调用如何到达原生驱动。公开行为见[提供方参考](src/cua-linux/README.zh.md)，桌面版集成见[打包指南](docs/compatibility.zh.md)，尚未实现的设计见[路线图](docs/roadmap.zh.md)。

## 从源码构建

在仓库根目录运行命令。唯一的提供方包位于 [src/cua-linux](src/cua-linux/)。准备 C 链接器、带 Cargo、rustfmt 和 Clippy 的稳定版 Rust、Node.js 24 和 TypeScript 6.0.3。迁移后的布局使用 Rust 1.99.1 和 Node.js 24.21.0 验证过；这是参考版本，不是最低版本。

- 确保能从包目录或其上级目录解析 [package.json](src/cua-linux/package.json) 中声明的依赖和 Host 对等依赖。下方 npm 命令需要 Node 类型和本地 TypeScript 编译器。仓库根目录没有 npm 项目。
- 使用与清单同目录的 [Cargo.lock](src/cua-linux/Cargo.lock)，离线工作前先缓存依赖。flake 开发环境提供 Node 和锁定版本的编译器，不含 Rust 或图形测试依赖。使用 Nix 时可将下方的 `npx --no-install tsc` 替换为 `nix run .#typescript --`。

```sh
cargo build --manifest-path src/cua-linux/Cargo.toml --release --locked
npx --no-install tsc -p src/cua-linux/tsconfig.json
```

Cargo 默认将 `dsh-cua-atspi` 和 `dsh-cua-ui` 输出到 `src/cua-linux/target/release/`。[tsconfig.json](src/cua-linux/tsconfig.json) 将 ESM 输出到 `src/cua-linux/dist/`。这些命令不会组装出已安装的插件。

## 离线检查

先备好依赖缓存。将路径传给 Node 前先构建调试版驱动；如果覆盖了 `CARGO_TARGET_DIR`，请使用实际输出路径。

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
cargo build --manifest-path src/cua-linux/Cargo.toml --offline --locked
node tests/native-contract.mjs src/cua-linux/target/debug/dsh-cua-atspi --pending
npx --no-install tsc -p src/cua-linux/tsconfig.json --noEmit
```

运行 Host 检查前，将 `PLUGIN_DIR` 设为可信的[已组装插件包](docs/compatibility.zh.md#包内文件)的绝对路径，并确保可以解析声明的依赖。源码变更后需重新组装。不要传入仓库目录或单个可执行文件。带 `rc3` 的测试文件名为保持连续性而保留；检查以包清单声明的版本为准。

```sh
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/seam.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/native-rc3.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/host-rc3.mjs "${PLUGIN_DIR:?}"
```

[测试指南](tests/fixtures/README.zh.md)说明每项检查能证明什么，以及如何选跑图形夹具。不要一次运行全部忽略项：部分测试需要私有服务，另有一项会探测真实桌面。

## 追踪一次请求

对照基线为 [DSH `dsh-v0.3.0-rc.4`，提交 `22a53e1`](https://github.com/deepseek-ai/deepseek-harness/tree/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/computer-use)。rc.4 相比 rc.3 修改了 Bash 行为和包版本，未修改自动电脑操作源码行为。与 Swift 和 C# 提供方一样，共享包负责 Host 契约，不负责原生实现。比对时使用该版本，而非本机打过补丁的安装包。

### 注册与指引

[index.ts](src/cua-linux/index.ts) 校验提供方配置，调用 `installCua` 并传入 Linux 的能力、指引、权限参数与通道工厂。共享 CUA 负责应用授权决定、系统输入批准、日志、截图准入与附件存储。Rust 返回 PNG、像素尺寸、原生边界、窗口 ID 和坐标空间；Linux 两层都不应自行拼装模型内容块。

[guidance.ts](src/cua-linux/guidance.ts) 将上游指引与原始调用和独立程序调用所需的 Linux 说明组合起来。[skill.ts](src/cua-linux/skill.ts) 只负责补充流程。关闭技能时使用的内联说明也要同步更新；不要复制共享的 `computer-use` 技能。只有实现完整生命周期并验证取消行为后，才可宣告 `heldInputState`、`windowRead` 或原生 `prepare` 等可选能力。

### Linux 选项与共享契约

1. [linux-interface.ts](src/cua-linux/linux-interface.ts) 保留已注册的原始工具对象，扩展其参数结构并包装执行函数。程序模式下，它拦截 `tools.include` 以取得私有 `PtcToolRegistry` 绑定。[linux-bridge.ts](src/cua-linux/linux-bridge.ts) 为程序对象增加 Linux 方法，同时保留普通 App 方法。卸载时移除对 include 的包装。
2. 共享请求解析器拒绝未知字段。内部实现通过版本化的 `selector` 信封传递选择参数，交互切换和待启动配置则通过 `elementId` 中带标记的 `listActions` 请求传递。这样仍会经过共享 `access.run` 的句柄与撤销检查。这些信封不是公开调用接口。
3. [contract.rs](src/cua-linux/native/contract.rs) 和 [main.rs](src/cua-linux/native/main.rs) 解码信封，核对内嵌句柄与请求是否一致。修改时要同步两端。每次升级共享包都要复查参数结构能否写入、引入顺序、卸载及两种工具模式；这不是稳定的上游扩展点。

### 原生连接

[native-runtime.ts](src/cua-linux/native-runtime.ts) 为每个智能体或每次权限查询启动一个辅助进程。标准输入首行是私有的 `{"type":"hello","protocol":1,"config":{...}}` 帧，携带 Linux 设置、超时和响应限制。启动参数结构、字节上限和协议版本必须与驱动一致。后续使用共享 `NativeClient` 的 JSONL 协议，同一时间只处理一个请求。取消或断连时清理本连接持有的资源并使旧观察失效，不重放请求。

## 原生实现必须保持的约束

| 领域 | 修改位置 | 必须保持的约束 |
| --- | --- | --- |
| 发现与身份 | [apps.rs](src/cua-linux/native/apps.rs)、[world.rs](src/cua-linux/native/world.rs)、[atspi.rs](src/cua-linux/native/atspi.rs) | 严格实例的标识包含环境、PID、进程启动滴答和可执行路径。核对无障碍总线、唯一对端和对象路径。不得把 `DesktopVisual` 定位项合并到此标识。只在成功重新绑定后递增观察代次，同时清空快照和帧。 |
| 启动 | [launch.rs](src/cua-linux/native/launch.rs) | 在新进程组运行获准的桌面条目。匹配新目标时，能核对进程组就使用组内成员关系；没有 PID 的视觉窗口只能按别名尽力匹配。关联失败后不得留下可用的待启动句柄，也不得终止无关进程。 |
| 桌面状态 | [desktop.rs](src/cua-linux/native/desktop.rs)、[wlroots.rs](src/cua-linux/native/desktop/wlroots.rs)、[x11.rs](src/cua-linux/native/x11.rs)、[focus.rs](src/cua-linux/native/focus.rs) | 区分前台核对与激活请求。探测实际协议，不猜桌面名称。XWayland 不能代表 Wayland 桌面的权威状态。 |
| 观察 | [tree.rs](src/cua-linux/native/tree.rs)、[capture.rs](src/cua-linux/native/capture.rs)、[portal.rs](src/cua-linux/native/portal.rs)、[current_visual.rs](src/cua-linux/native/current_visual.rs)、[visual.rs](src/cua-linux/native/visual.rs) | 分清无障碍快照、Portal 窗口图像、输出局部坐标帧及已验证的私有窗口帧。捕获前后复核身份与几何。不得在协议结果或日志中暴露恢复令牌。 |
| 输入 | [input.rs](src/cua-linux/native/input.rs)、[uinput.rs](src/cua-linux/native/uinput.rs)、[seat.rs](src/cua-linux/native/seat.rs) | 打开设备前校验，必要时在派发前复核。只释放本连接持有的合成输入。私有 Unicode 输入将字符分批映射到 36 个美式字母数字键，延迟 10 毫秒恢复键映射，让客户端有时间处理事件。 |
| 反馈 | [overlay.rs](src/cua-linux/native/overlay.rs)、[界面模块](src/cua-linux/native/ui/)、[ui_main.rs](src/cua-linux/native/ui_main.rs) | 独立界面进程嵌入[自己的文案](src/cua-linux/native/ui/labels.json)，不提供目标身份或输入许可。预览提示不能出现在被捕获的画面中。 |

### 虚拟屏生命周期与外观

[session.rs](src/cua-linux/native/session.rs) 管理私有运行目录、无头 Sway、会话总线、无障碍总线和子进程清理。窗口查询失败不能证明会话已空。私有操作失败时不能转发到宿主座席。

裸合成器没有宿主的 XSettings 守护进程。优先转发非空的 `GTK_THEME`，否则通过宿主 `gsettings` 查询主题；仅在偏好深色且已安装对应变体时选择 `-dark`。探测失败时不强制指定主题。Qt 继承自身环境变量、插件路径和共享配置。由于 `XDG_CURRENT_DESKTOP=sway`，Qt 自动探测的主题可能与宿主不同；不要按桌面名称猜测平台主题。

透明表面下的纯色背景取自 Portal 的 `org.freedesktop.appearance` 配色偏好：浅色用白色，深色或未知用黑色。这不是壁纸设置。原生握手会拒绝已废弃的 `background`、`theme` 和 `gtkTheme` 字段。
