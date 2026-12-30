# 开发 Linux 提供方

[English](DEVELOP.md) · 简体中文

本指南说明源码构建、请求路径与离线检查。公开行为见[提供方参考](src/cua-linux/README.zh.md)；Desktop 集成要求见[打包与兼容性](docs/compatibility.zh.md)。

## 从源码构建

在仓库根目录运行命令。提供方包位于 [src/cua-linux](src/cua-linux/)。需要完整的稳定版 Rust 工具链（包括 Cargo、rustfmt 和 Clippy）、Node.js 24 与 TypeScript 6.0.3。开发使用 Rust 1.100.1 和 Node 24.24.0，以及 `0.4.1-alpha.1` 共享包；这些是观察到的版本，不是最低版本要求。

- 从该包或祖先目录解析 [package.json](src/cua-linux/package.json) 中声明的依赖和 Host peer。提供 Node 类型声明和本地 TypeScript 编译器。仓库没有根 npm 工程。
- 将 [Cargo.lock](src/cua-linux/Cargo.lock) 保持在 manifest 旁边。离线工作前缓存依赖。使用 Nix 时，`nix run .#typescript --` 提供固定版本的编译器。该 flake 不是可工作的 Desktop 打包构建。

```sh
cargo build --manifest-path src/cua-linux/Cargo.toml --release --locked
npx --no-install tsc -p src/cua-linux/tsconfig.json
```

Cargo 在 `src/cua-linux/target/release/` 下生成 `dsh-cua-atspi` 与 `dsh-cua-ui`；`dsh-cua-ui` 只运行可选的当前桌面指示器。TypeScript 在 `src/cua-linux/lib/` 下生成 ESM 与声明文件，包入口为 `lib/index.js`，声明入口为 `lib/types/index.d.ts`。将构建出的 helper 复制到包的 `bin/` 布局；这些命令不会组装可安装插件。

## 离线检查

使用锁定依赖缓存。向 Node 传入路径前先构建 debug helper；如果设置了 `CARGO_TARGET_DIR`，相应调整路径。

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
cargo build --manifest-path src/cua-linux/Cargo.toml --offline --locked
node tests/native-contract.mjs src/cua-linux/target/debug/dsh-cua-atspi --pending
npx --no-install tsc -p src/cua-linux/tsconfig.json --noEmit
```

Host 检查的参数须为绝对路径且受信任的[已装配包](docs/compatibility.zh.md#package-contents)，其自身或祖先 `node_modules` 能解析声明的 `0.4.1-alpha.1` 依赖，包括匹配的 `@deepseek-ai/dsh-cua`。修改 TypeScript 或原生源码后要重新构建它。不要传入源码检出目录或裸可执行文件。

Seam 与 Host 检查还会挂载匹配版本的 Host 包 `@deepseek-ai/dsh-skill` 和 `@deepseek-ai/dsh-tool-skill` 以验证按需披露；Host 检查还使用 `@deepseek-ai/cordis-plugin-loader`、`@deepseek-ai/dsh-agent-preset-registry` 和 `@deepseek-ai/dsh-tool-cua` 验证预设隔离。这些包都不是 Linux 提供方的 peer 依赖。

```sh
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/seam.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/native.mjs "${PLUGIN_DIR:?}"
node --expose-internals tests/host.mjs "${PLUGIN_DIR:?}"
```

[测试指南](tests/fixtures/README.zh.md)将检查对应到证据与可选的图形夹具。默认 Rust 测试使用隔离的 mock 或夹具，不触碰用户桌面、Portal 或输入设备。被忽略的测试需要另行安排的私有服务。Mock 和单元测试不是真实桌面验收。

## 请求路径

### 注册、配置与指导

[src/index.ts](src/cua-linux/src/index.ts) 校验配置并调用共享 `installCua`，传入 Linux 能力、指导、共享权限参数和通道工厂。共享 CUA 拥有应用与系统输入决策、日志、截图接纳和附件。Rust 返回 PNG 数据、尺寸、原生边界、窗口 ID 和坐标空间；两个 Linux 层都不构造模型内容块。提供方在注册前拒绝 `simulateUserInput: true`，因为 Linux 没有模拟用户输入的活动追踪。共享 0.4 默认允许系统输入请求、在默认设置下要求首次批准，并且仍然要求每个调用显式传入 `useSystemInput: true`；Linux 不增加绕过。

提供方直接使用共享工具 schema 和程序对象，不对任何一方包装或拦截。不安装自定义 raw/program 兼容层、私有 schema 信封或 Linux 专属技能。[src/guidance.ts](src/cua-linux/src/guidance.ts) 将共享 Computer Use 指导与当前桌面事实组合，并导出 `PLATFORM_GUIDANCE`、`linuxGuidance`、`GUIDANCE` 与 `PROGRAM_GUIDANCE`。共享 Host 代码将截图像素或 `normalized: true` 比例解析为窗口坐标点，直接转发有符号的相对 `moveBy` 位移，并按当前策略加入系统输入指导。共享 `progressiveDisclosure` 默认为 `true`：技能注册表和模型可见的 `skill` 工具可用时，共享 CUA 通过共享 `computer-use` 技能提供完整 API 与 Linux 指导（`offerSkill` 为 `true` 时还包含随包行为规范），系统提示词只保留加载指令。`offerSkill: false` 时，该技能仍可被模型调用，但只包含 API 与 Linux 指导；禁用按需披露或条件不满足时，改为内联完整指导。Linux 不注册自己的技能。`screenshotTimeoutMs` 默认 30 秒，创建通道时受 `timeoutMs` 上限约束。`indicator` 控制可选的指示器 helper。`saveScreenCaptureAuthorization` 只控制视觉显示器捕获的私有 Portal 令牌保存。Driver 不选择启用共享按住输入状态，因此不提供按住输入提醒或按住输入查询/释放方法。

`CAPABILITIES` 宣告 Linux 支持的官方共享方法名：`activate`、`click`、`findApps`、`getActionSchema`、`getApp`、`getCapabilities`、`getState`、`invoke`、`launchApp`、`listActions`、`listApps`、`listWindows`、`mouseMove`、`performAction`、`pressKey`、`screenshot`、`sendKeyEvent`、`setValue` 和 `toggleMouse`。它不宣告 `show`、`setInteraction`、`typeText`、`paste`、`scroll`、`drag` 或 `selectText`。方法由共享执行器与 Rust driver 分发；不支持的操作会失败，而不会静默模拟。

### 路由限定选择与共享契约

Linux 路由只由发现接口返回的应用 id 承载。`listApps` 返回带 `at-spi:<raw>` 或 `visual:<raw>` id 与相同 `identity` 的运行中行。`findApps` 将每个空闲已安装条目按两条路由各添加一次，`identity: null`；查询匹配、`maxAppMatches` 与响应限制保持共享/提供方行为。原始 id 取决于发现的对象：AT-SPI 行使用可访问性会话身份，视觉行使用新鲜定位器提示，空闲条目使用桌面条目 id。

原生 `getApp` 只接受非空 `selector` 字符串，并在选择目标前解码精确的 `at-spi:` 或 `visual:` 前缀。纯名称、空原始 id、未知前缀和额外公开选项都会在授权或派发前失败。程序形式为 `cua.getApp(selector)`，传入相同返回字符串；不存在 `interaction` 或 `mode` 选项。原始 `launchApp` 只接受 `{ appHandle }`；`app.launch()` 不接受参数并复用已绑定到句柄的路由。只有待处理的已安装条目句柄会转为运行中；已运行句柄绝不启动第二实例。不存在 `setInteraction` 控制，也不自动切换路由。

发现结果的构造与选择位于 [native/apps.rs](src/cua-linux/native/apps.rs)。共享 `installCua` 拥有授权、会话与已保存授权、批准展示、系统输入准入和共享对象外观。提供方不增加私有应用授权、系统输入绕过，也不修改共享 `@deepseek-ai/dsh-cua` 包。升级时重新检查共享方法清单与提供方能力；如果 Linux 宣告了共享形状之外的方法或选项，包测试会失败。

### 原生通道

[src/native-runtime.ts](src/cua-linux/src/native-runtime.ts) 为每个 Agent 或权限查询启动一个 helper。其 stdin 第一行是私有 `{"type":"hello","protocol":1,"config":{...}}`，包含 Linux 限制、`indicator` 和 `saveScreenCaptureAuthorization`。`simulateUserInput` 在通道启动前就被拒绝，绝不会进入 hello 帧。启动帧上限为包含换行在内的 8192 字节，且不产生回复。通道在 `NativeClient` 每次写入前读取动态偏好。若有变化，在原样转发 JSONL 帧前先写一行私有 `{"type":"capturePolicy","saveScreenCaptureAuthorization":false}`（或 `true`），无需回复。读取线程在取消请求后仍保留最新策略，工作线程在分派前应用该策略。同一时间仍只有一个在途请求。取消或断开时清理拥有的资源并使观察失效，而不是重放请求。

## 原生不变量

| 领域 | 模块 | 不变量 |
| --- | --- | --- |
| 发现与身份 | [apps.rs](src/cua-linux/native/apps.rs)、[world.rs](src/cua-linux/native/world.rs)、[atspi.rs](src/cua-linux/native/atspi.rs) | 严格的 AT-SPI 应用键包含总线实例、peer、PID、可执行文件与进程生命周期。绝不把视觉定位器并入该身份。连接丢失会使句柄、快照和帧失效。路由前缀属于提供方签发的选择器；未知或无限定选择器失败关闭。 |
| 启动 | [launch.rs](src/cua-linux/native/launch.rs) | 在独立会话/进程组中运行已批准条目。只匹配该启动组中的新可访问或视觉目标。关联失败或超时只停止新进程组并撤销待处理句柄。绝不终止无关进程。 |
| 桌面权威 | [desktop.rs](src/cua-linux/native/desktop.rs)、[desktop/wlroots.rs](src/cua-linux/native/desktop/wlroots.rs)、[desktop/outputs.rs](src/cua-linux/native/desktop/outputs.rs)、[x11.rs](src/cua-linux/native/x11.rs)、[focus.rs](src/cua-linux/native/focus.rs) | 探测协议，而不是桌面名称。存在 Wayland（包括 XWayland）时禁用 X11。将后端前台验证与激活请求分开。 |
| 捕获与视觉 | [capture.rs](src/cua-linux/native/capture.rs)、[portal.rs](src/cua-linux/native/portal.rs)、[tree.rs](src/cua-linux/native/tree.rs)、[current_visual.rs](src/cua-linux/native/current_visual.rs)、[visual.rs](src/cua-linux/native/visual.rs) | 区分可访问性快照、Portal 窗口图像、所选输出帧与平台几何。捕获前后重新检查身份和边界。绝不在回复或日志中暴露恢复令牌。 |
| 输入 | [input.rs](src/cua-linux/native/input.rs)、[uinput.rs](src/cua-linux/native/uinput.rs)、[focus.rs](src/cua-linux/native/focus.rs) | 共享 Host 代码已将像素或归一化比例转换为窗口坐标点。在打开设备前验证显式权限、精确的有符号 32 位相对位移、目标与前台，并在派发前再次验证。相对 `moveBy` 不消费帧，使用专用相对指针虚拟设备，要求当前视觉显示窗口 id 或一个 AT-SPI 行，并报告请求的非零移动，而不是最终指针位置。可选激活 `windowId` 只选择该可见 AT-SPI 行或当前 grant/epoch 的视觉显示窗口。只释放此连接拥有的合成状态。拒绝陈旧或有歧义的几何。 |
| 反馈 | [overlay.rs](src/cua-linux/native/overlay.rs)、[ui](src/cua-linux/native/ui)、[ui_main.rs](src/cua-linux/native/ui_main.rs) | 可选指示器是独立的尽力而为进程。它绝不作为目标身份、焦点权威或输入权限。其失败绝不取消操作。 |

## 当前桌面行为

AT-SPI 发现与动作使用已登录用户的可访问性注册表。捕获使用 XDG Portal 窗口专用选择器逐次截图；成功的 Portal 像素不是坐标权威。在完整 X11 会话中，无歧义的 EWMH 放置可替换返回行中的工具包本地窗口边界。没有权威全局放置的 Wayland 会话保持原报告值。

刻意保持粗粒度的当前桌面视觉路径从公开的 Wlroots 或 EWMH 管理接口发现新鲜的标题/应用 ID 定位器。选择 `visual:` id 只保存路由提示。目标暴露一个显示观察表面；首次成功捕获使用 Portal 显示器选择器，在同一 driver 连接中复用该 ScreenCast 会话，并记录所选输出的合成器空间矩形与显示尺寸。像素和输入都是尽力而为：driver 绝不声称某个应用拥有所选输出。可选的 `saveScreenCaptureAuthorization` 标志只通过关闭、私有、锁串行化的所有者发送 Portal 的 `persist_mode` 和恢复令牌。驱动在启动时发现已关闭保存或观察到开关从开变为关时尝试清理本地文件。锁竞争或文件系统错误可能导致删除失败，但不会重新开启保存。

严格 AT-SPI 输入需要权威前台状态，并在每次调用中显式传入 `useSystemInput: true`。共享 0.4 默认允许系统输入请求，除非另有配置，首次显式请求会询问许可；如果配置或 profile 禁止请求，共享 schema 与 driver 都会失败关闭。Driver 在验证后惰性打开 `/dev/uinput`，并在设备发现后重新验证前台。当前桌面不支持 `typeText`，因为共享接口没有逐调用的系统输入标志；`paste`、`scroll`、`drag` 与 `selectText` 也不被宣告。`simulateUserInput: true` 会被拒绝，而不是静默模拟。视觉输入是显式系统输入批准后的全局 `uinput`：键盘送往当前焦点；绝对指针移动/点击使用新鲜所选输出帧与可读全局布局。相对 `moveBy` 二者都不需要，但要求当前 grant/epoch 的显示窗口 id；AT-SPI `moveBy` 要求所选行是权威前台目标。两条路由都无法限制在提示应用内，且 `systemPointerMoved` 报告请求的非零移动，而不是最终指针位置。共享 0.4 可在已批准的 `moveBy` 派发前用所选 `windowId` 调用 `activate`；Linux 只选择该可见 AT-SPI 行，或要求当前视觉显示窗口 id。绝不声称应用隔离或重放不确定输入。

## 源码布局

```text
src/cua-linux/
  package.json, tsconfig.json   官方风格包清单与 TS 构建
  README.md, README.zh.md       双语提供方参考
  README.i18n.yaml              按章节记录的双语一致性哈希
  src/
    index.ts                    Host 提供方注册、Config 与能力
    guidance.ts                 共享指导加当前桌面策略
    native-runtime.ts           私有 hello 帧与原生通道路由
    node-shims.d.ts             面向离线 TypeScript 的最小 Node 声明
  lib/                          生成的 ESM、源码映射与类型（不提交）
  locale/{en,zh,ja,es,fr,de,ru,pt}.json
                                八种语言的提供方元数据与设置文案
  Cargo.toml, Cargo.lock        Rust driver 构建
  native/
    main.rs, runtime.rs         JSONL 循环、边界、取消与路由
    lib.rs, world.rs            世界/句柄、代次、授权与身份
    apps.rs, atspi.rs, tree.rs  发现、路由 id、可访问性与动作
    capture.rs, portal.rs       图像检查、ScreenCast 与私有令牌存储
    current_visual.rs, visual.rs, desktop.rs
                                粗粒度当前桌面视觉路径与协议探测
    desktop/{wlroots,outputs}.rs, x11.rs, focus.rs
                                前台权威、激活与布局探测
    input.rs, uinput.rs, overlay.rs, ui/, ui_main.rs
                                输入策略、合成设备与指示器
tests/                          原生契约、Host 接缝测试与私有夹具
nix/                            旧构建定义与固定版本 TypeScript 编译器
flake.nix, flake.lock           声明的 flake 输出
```

此源码树不包含私有显示/会话实现。Nix driver/provider 定义仍指向旧源码布局，不证明当前打包构建可用。
