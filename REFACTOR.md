# Linux CUA 后端：从 Python 完整重写为 Rust

**交接状态：Rust 后端是当前工作树的默认构建，源码位于 [src/cua-driver](src/cua-driver/)；[flake.nix](flake.nix) 的默认包与 [nix/default.nix](nix/default.nix) 均使用 [nix/cua-driver.nix](nix/cua-driver.nix)。旧 Python 源码、Python 包装器、`pyproject.toml` 与已替代的 unittest 已删除，需要查阅时从 `main@7651eb7` 或远程主分支获取。Rust 实现另有私有 D-Bus、无头 Sway、headless Umbriel、Zenity、假 grim 和假设备回归。用户此前在真实 Umbriel Wayland 会话、DSH Desktop 0.3.0-rc.2、提交 `7010bca` 上实测发现的虚拟屏预览回收、非前台系统输入与窗口坐标问题已在 `86a60f027543ea93aed27ef2acc98a8a28322d1b` 修复；随后维护反馈 Umbriel 不应是必需依赖且其二进制识别不可靠。当前工作树已移除运行与打包中的 Umbriel 专属依赖：Current Desktop 的窗口来源是 AT-SPI 应用，截图默认只走 XDG Portal，焦点与激活改走项目内部桌面后端。现有后端是完整 X11 会话的 EWMH，以及 Wayland 会话明确通告时的 wlroots foreign-toplevel 协议；不调用 Umbriel/wlrctl 命令，不读取 Umbriel 专属套接字。wlroots 后端需要应用归属和标题无歧义，无法确认时拒绝；AT-SPI 的 `ACTIVE` 不再作为焦点权威。该实现尚未提交；已用私有 headless Umbriel 完成真实协议与驱动的离屏激活、幂等和失焦拒绝回归，全程未操作用户桌面。真实 X11 EWMH 桌面、GNOME/KDE Wayland、真实 Portal/uinput、实际桌面拖动与缩放输出仍未验收，R7a 的完整环境验收仍未完成。** 工作分支为 `refactor!`，对照基线为 `main` 上的 `7651eb7c0f47c1ec96e1076617737a1452d330a9`。版本以本仓库 [package.json](package.json) 锁定的 `@deepseek-ai/dsh-cua@0.3.0-rc.2` 为准，不以开发机正在运行的 DSH 版本为准。

## 交付范围

- 用 Rust 替换整个 Python 后端，包括 AT-SPI、纯视觉窗口、输入、截图、虚拟屏、指示器和预览。旧 Python 实现已从当前分支删除（历史版本见 `main@7651eb7`）；安装包不调用旧 Python 实现，也不通过 PyO3 或常驻 Python 服务保留旧逻辑。
- 保留 [Host Provider 接缝](src/index.ts) 的运行时契约与 [兼容补丁](compat/)、Host 授权流程、技能、翻译和 Nix 对外入口。接缝源码已改为 TypeScript 并编译为 `dist/index.js`；Rust 原生进程边界不变。允许改变内部组织和开发方式，不借重写改变 Host 协议、扩大权限或升级 DSH。`refactor!` 是分支名，不是强推或提前替换 `main` 的理由。
- 仍然交付 `bin/dsh-cua-atspi`。不要求把 Sway、D-Bus、grim、Portal、PipeWire、GStreamer 等外部服务和程序重写为 Rust。逐项记录保留或替换的依赖，不承诺单文件静态部署。
- 一次会话只启动 Rust 实现，不把输入发给两种实现，不在 Rust 操作失败时回退。需要对照旧行为时从主分支或远程主分支临时获取旧源码，不在当前工作树保留可运行的旧后端。

## 接手方式

1. 先看 `git status -sb`，确认在 `refactor!`，保留已有修改。读本页当前任务和它引用的源文件、测试即可。需要背景再查 [维护说明](CONTEXT.md) 和 [兼容性约束](docs/compatibility.md)。
2. 每次只做一个可验证的小任务。先写失败用例，再实现，再运行对应检查。若本阶段过大，按下文分号分成独立提交，不顺带整理无关模块。
3. 在本页勾选已验收的步骤，更新末尾的交接记录。记录实际命令、结果和未跑原因；缺少桌面或打包依赖不等于通过。提交、推送和真实桌面操作按用户授权执行。
4. 若对照实现与本页明确列出的修复相冲突，以回归测试的新预期为准。其余差异先记录请求、预期、实际和依据，不直接改测试去迁就新实现。

## 必须先锁定的边界

### Host 与 driver

以 [createChannelFactory](src/index.ts)、`main@7651eb7` 的 Python CLI/方法分组（历史对照）和目标版本打过补丁的 Host schema 共同核对。不要把上层 `cua_run_code` 对象 API 当成 stdin 协议。

| 边界 | 必须保持的行为 |
| --- | --- |
| 进程 | 每条私有通道一个 driver；不再传位置参数。插件先向 stdin 写入唯一一行 `{type:"hello",protocol:1,config}`，传递超时、响应上限与 Linux 显示配置；含换行最多 8192 字节，失败即退出，成功无单独应答。处理 EOF、SIGTERM、子进程退出与空闲清理。 |
| JSONL | 首帧之后 stdin 为 `{id,method,params}` 或取消帧；stdout 只写单行 `{id,result}` 或 `{id,error:{code,message}}`，原样回传 id，及时 flush。日志走 stderr，不记录截图、树、输入文本或完整环境。 |
| 时限和错误 | 一个在途请求，执行期间仍能感知取消；取消帧不作为新业务请求。按 UTF-8 编码后含换行的字节数检查上限，超限返回 `NATIVE_RESPONSE_LIMIT`。对外保持错误码，未知方法不能 panic。 |
| 状态与发现 | `permissionStatus`、`getCapabilities`、`applicationIcons`、`listApps`、`findApps`、`getApp`、`launchApp`。Host 合成能力信息，driver 只回原生字段。区分内部调用与 [对外方法表](src/index.ts)。 |
| 窗口与元素 | `listWindows`、`getState`、`listActions`、`getActionSchema`、`performAction`、`invoke`、`setValue`。无树时不伪造元素，过期快照拒绝操作。 |
| 截图与输入 | `screenshot`、`click`、`mouseMove`、`toggleMouse`、`typeText`、`pressKey`、`sendKeyEvent`，以及 Current Desktop 的 `activate`。不新增 `paste`。driver 原始截图返回 `window-points` 和图像像素尺寸，Host 对外提供 `screenshot-pixels` 并把截图像素或相对比例换算为原生窗口点，driver 不再二次缩放。AT-SPI 对外 `bounds` 在与唯一原生 placement 匹配后采用真实全局坐标；系统输入前校验前台窗口，非前台返回 `WINDOW_NOT_FOCUSED`。 |

### 状态归属和授权

Cargo 入口为根目录 `Cargo.toml`、`Cargo.lock`，库与二进制入口位于 `src/cua-driver/{lib,main,ui_main}.rs`。当前仍是一个 package，指示器/预览作为第二个二进制目标隔离运行。不要把旧 `Desktop` 原样翻译成一个 Rust struct。

| 模块 | 拥有的数据和职责 | 不应承担的职责 |
| --- | --- | --- |
| `wire` / `runtime` | serde 请求与响应、错误映射、时限、取消、退出和路由 | 不直接访问设备，不保存当前桌面 |
| `world` / `handles` | `WorldId`、连接代次、`Pending / Atspi / Visual` 枚举、应用句柄、窗口、快照和帧的失效 | 不依赖可变 `active` 或裸 PID 推断目标 |
| `apps` / `atspi` | 桌面条目、图标、身份、D-Bus、树遍历和元素操作 | 不启动未获批准的应用，不跨 peer 遍历 |
| `capture` / `x11` / `portal` | PNG 校验与大小限制、Portal 窗口截图、完整 X11 会话的 EWMH 几何与激活请求；Sway 私有屏保留窗口来源和 grim 捕获 | 不依赖特定显示合成器的专有接口，不决定输入权限，不把 Portal 选窗当作身份证明 |
| `desktop` | 内部焦点后端边界、X11 EWMH 窗口与激活后端、Wayland 的 wlroots foreign-toplevel 客户端；如实报告未知 PID 与几何 | 不把 AT-SPI ACTIVE 当作焦点权威，不调用合成器 CLI，不虚构 PID/坐标，不在当前阶段冻结外部适配器 ABI |
| `policy` / `input` | 先验证权限、目标、快照或帧，再生成仅可执行一次的输入操作；设备负责实际派发 | 不自行选择其他桌面，不重放失败或结果不明的输入 |
| `session` / `ui` | 私有进程组、总线、Wayland 连接、预览与指示器的启动和退出；虚拟屏结束后关闭并回收预览子进程 | 不改进程全局环境，不让可选 UI 失败取消已完成的操作，不遗留不可见会话 |

环境标识统一为**当前桌面（Current Desktop）**和**虚拟屏（Virtual Screen）**，见 Rust 自有的[中英文标签](src/cua-driver/ui/labels.json)。显示文本不参与身份匹配或输入路由。

实现时让 `World` 显式拥有连接和 seat；操作从句柄取得所属 World，窗口与快照至少绑定到 World 代次和应用。Rust 类型系统能区分标识符，但不会自动验证用户批准了哪个目标。

- **启动**：发现不启动虚拟屏；选择未运行条目只生成 `Pending`，授权 id 为 SHA-256，`persistable: false`。Host 同意后才处理 `launchApp`，沿用原句柄并重新核实实际进程。不能仅绑定轮询时第一个新出现的应用；证据不足或候选冲突时拒绝。虚拟屏隔离显示、输入和总线，不隔离用户文件。
- **连接**：AT-SPI 身份包含总线实例、唯一 peer、对象路径、PID 和可执行文件；视觉句柄也要检查进程更替。连接失效时立即撤销受影响的句柄、帧和快照；只允许无旧句柄依赖的状态和发现请求最多重试一次。不能重放启动或输入。
- **输入**：当前桌面的系统输入由 Host 管理开关与批准，driver 每次仍要求布尔值 `useSystemInput: true`。默认 AT-SPI 动作不等于系统输入。虚拟屏只能使用自己的 Wayland seat，绝不能回退到宿主 uinput。所有校验在移动指针或按键之前完成。
- **截图**：区分元素操作和依赖图像的坐标操作。后者仅接受同一应用、窗口、来源和几何的最新已验证帧，一帧一次尝试；新截图失败不得留下旧帧可用。截图前后复核窗口，Portal 图片不可授权点击。相对坐标、元素中心和 Host 下采样按 rc.2 实际入参分别测试。

## 迁移步骤

### R0：冻结可执行契约，不改生产逻辑

- [x] R0a：重跑 Python 离线基线。用 Node 标准库新增 `tests/native-contract.mjs`，参数为 driver 可执行文件路径。抽取或复用 [安装检查](tests/test.mjs) 的无桌面请求，验证两参数和三参数启动、请求 id、状态字段、无句柄错误、响应上限和 EOF。用临时环境禁用桌面与总线，不依赖真实用户配置。
- [ ] R0b：建立 `tests/fixtures/` 和一张 Python 用例到 Rust 用例的覆盖表。保存脱敏的请求、结果字段和错误码，归一化随机句柄但检查引用关系；保留对稳定选择 id、授权 id 格式和错误优先级的断言。把下面五项已知缺陷单独列为修复，不把错误旧输出录成正确答案。

**验收**：新契约脚本对基线可执行文件通过；记录其命令和结果。仍可用原 Nix 入口构建。不要等完整 Rust 实现才能开始回归测试。

### R1：可独立运行的 Rust 进程

- [ ] R1a：创建 Cargo package，提交锁文件并忽略 `target/`；先实现 JSONL、参数、错误、大小上限和无桌面响应，跑同一份契约。新增独立的 Nix 候选构建入口，例如 `.#driver-rust`，先不切换默认包。
- [ ] R1b：实现请求串行执行、取消、超时、EOF、SIGTERM。用可阻塞的假后端证明取消无需等下一次请求，清理有截止时间。正常请求不允许占位成功，尚未实现的路径明确拒绝。

**选型**：优先试 `serde` / `serde_json`、`thiserror`、`zbus`、`wayland-client`、`rustix` 或 `nix`。先验证锁定 nixpkgs 的 Rust 工具链、D-Bus 超时取消、所需 wlroots 协议和离线构建，再固定版本。只选一种主异步运行时；给阻塞外部命令单独设超时和回收逻辑。自定义 `unsafe` 必须局部封装并写明安全条件。

### R2：双桌面、身份与应用发现

- [ ] R2a：实现 World、句柄注册表、连接代次与失效。用两条有相同 peer 名的假总线完成回归 A、B。对照基线为 `main@7651eb7` 的 `world.py`、`desktop.py` 与 `tests/test_helper.py`。
- [ ] R2b：实现 AT-SPI 发现、桌面条目解析、Nix wrapper 匹配、图标与本地化。纯视觉窗口与空树降级只在私有 Virtual Screen 内由 Sway 提供；Current Desktop 不依赖合成器窗口枚举。实现 `Pending` 和可注入的假启动器；覆盖拒绝授权、启动超时、无关应用先出现。对照基线为 `main@7651eb7` 的 `test_visualapp.py` 与 `test_visual.py`。

### R3：AT-SPI 树与操作

- [ ] 实现窗口枚举、树深度和节点上限、密码文本过滤、不可读节点、动作名去重、`invoke`、`performAction`、`setValue`。快照替换或读取失败后旧元素不可用；执行前复核父链、角色和名称。测试外部 peer、重复名称、对象复用和错误窗口。不要猜测默认动作。

### R4：窗口来源、截图与输入

- [ ] R4a：Current Desktop 使用 XDG ScreenCast Portal 的显式选窗和 PipeWire/GStreamer 路径，移除 `verified` 语义及 Umbriel/grim 共享桌面实现；Virtual Screen 保留私有 Sway 几何和 grim。PNG 校验、拒绝无效或变化的图像，不把 Portal 选窗当成所有权证明，不自动切换到其他来源。
- [ ] R4b：记录事件的假 seat/假设备验证策略，再接 uinput 和虚拟 wlroots seat。Current Desktop 在打开 uinput 前用内部桌面后端核验唯一前台顶层窗口，AT-SPI 只提供元素与窗口归属；后端为完整 X11 会话的 EWMH 与通告 wlroots foreign-toplevel 的 Wayland 会话。Current Desktop 没有可授权坐标指针的通用窗口帧，Virtual Screen 保留坐标指针和 Unicode。测试部分初始化失败、修饰键释放、设备释放、焦点拒绝先于开设备及虚拟屏输入，另有私有 headless Umbriel 对真实后端与驱动的离屏回归。

### R5：真实虚拟会话生命周期

- [ ] 按旧虚拟屏行为（历史对照 `main@7651eb7` 的 `session/virtualscreen.py` 与测试）接入 headless Sway、独立 session bus 和 AT-SPI bus、常驻虚拟 seat、背景/GTK 主题与应用启动。私有环境只传给对应子进程或连接。处理部分启动失败、应用派生进程、空闲期间 compositor 退出、最后窗口关闭、进程组回收和 Portal 挂载清理。

**验收**：没有应用进程且确认无窗口才自动关屏；窗口查询失败或 Agent 在等待时不能错误销毁仍在使用的屏幕。重复启动和退出后无遗留进程、挂载或运行目录，当前桌面句柄仍可用。

### R6：指示器与预览

- [ ] 移植 UI 与标注行为（Rust 实现在 [src/cua-driver/ui](src/cua-driver/ui/)，旧对照在 `main@7651eb7`）。翻译数据已归 Rust 自有，Wayland 使用 Rust 协议绑定。指示器保留 layer-shell、点击穿透和指针提示；预览改为普通顶层窗口，验证窗口跟随、缩放、拖动、帧率及关闭行为。测试无 layer-shell、UI 子进程崩溃、消息通道断开；主操作不可重复或被误报失败。

### R7：切换、验证和清理

- [ ] R7a：在默认 Rust 包上完成下方全部验收。[nix/cua-driver.nix](nix/cua-driver.nix) 提供 `dsh-cua-atspi`、`dsh-cua-ui` 与运行时依赖；[flake.nix](flake.nix) 的默认包、`lib.mkBackend` 和 [nix/default.nix](nix/default.nix) 的插件布局保持兼容。安装包只编译并安装必要的 JS Provider 入口，不夹带 Rust 源码、TS 源码或旧实现。真实桌面验收仍未完成。
- [ ] R7b：默认构建切换、旧实现/Python 元数据/已替代测试删除、文档同步已在当前工作树完成，可回退的最后一个 Python 提交为 `main@7651eb7`；但工作树未提交且真实 Desktop 验收未完成，因此不勾选。回滚用版本控制恢复旧构建，不在请求期间动态切换。

## 必须转化为回归测试的五个问题

下列行为已在基线 driver 上用模拟总线和设备复现，不代表已在真实 Host 上复现。测试应从请求入口触发并断言实际副作用，不要只检查内部字段。

| 编号 | 场景 | Rust 验收断言 |
| --- | --- | --- |
| A | 真实、虚拟总线都在线，枚举结束后选真实应用 | `frames_only` 的目标探测只走真实总线；交换顺序再测 |
| B | 虚拟总线断开，发现请求重试 | 只关闭并重建故障连接；旧虚拟句柄失效，真实连接不被误关；重试有界 |
| C | 初始化虚拟输入设备，分别模拟成功与失败 | 宿主进程的显示、运行目录、D-Bus、AT-SPI、Sway 和主题环境全部不变 |
| D | 纯视觉窗口截图一次，连续发出两次坐标点击 | 第一次派发；第二次 `SCREENSHOT_REQUIRED`，事件计数不增加；同测 AT-SPI 坐标路径 |
| E | AT-SPI 窗口带系统输入标志，但无有效截图就发坐标点击 | 返回 `SCREENSHOT_REQUIRED`；移动、按下、释放次数全部为零 |

## 验收命令与边界

在仓库根目录执行。只运行当前阶段已经存在的目标；引号中的环境变量由测试者指向对应构建，不要使用个人桌面作为测试夹具。

完整私有测试需要 Sway、grim、Umbriel、Zenity、D-Bus、AT-SPI 服务和 XKB 工具。用 `env -i` 只传入 `HOME`、`USER`、`LOGNAME`、工具 `PATH`、`LANG=C.UTF-8`、`TMPDIR=/tmp` 及驱动包装器提供的 AT-SPI、XKB、字体和渲染器路径，不继承用户会话的显示、总线或 GTK 设置。只跑焦点回归见[私有夹具说明](tests/fixtures/README.md#私有-headless-umbriel-回归)。

构建优先使用 Git 工作树的 `.#default`，确保新增源码已纳入版本控制。若需在提交前验证未跟踪的源码，先将 `Cargo.toml`、`Cargo.lock`、`flake.nix`、`flake.lock`、`package.json`、`tsconfig.json`、`nix/`、`src/`、`tests/`、`skills/` 和 `locale/` 复制到空临时目录，再对该目录使用 `path:`。不要对含有 `target/` 的工作树直接使用 `path:.`：Nix 会在应用构建文件筛选规则前先导入整份目录。

```sh
# Rust 默认后端：格式、静态检查、单元与私有夹具、构建和契约。
cargo fmt --all -- --check
cargo clippy --offline --locked --all-targets -- -D warnings
cargo test --offline --locked --all-targets -- --include-ignored
rust_out=$(nix build --offline --no-link --print-out-paths .#default)
node tests/native-contract.mjs "$rust_out/bin/dsh-cua-atspi"

# Node 24；需要同一份已打补丁的 rc.2 共享模块和组装后的插件目录。
node --expose-internals tests/compat.mjs "${PATCHED_CUA:?}"
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"
DSH_CUA_TEST_PLUGIN="${PLUGIN_DIR:?}" cargo test --offline --locked --test desktop_private -- --ignored --nocapture

# 仅限获准的隔离桌面和可丢弃的 zenity --entry 窗口。
node --expose-internals tests/integration.mjs "${PLUGIN_DIR:?}" "${FIXTURE_PID:?}"
```

`tests/compat.mjs` 使用模拟通道，不证明 driver 可用；`tests/test.mjs` 检查组装包，不接受裸 driver 目录；`tests/integration.mjs` 只覆盖部分真实路径。真实切换验收还要在隔离环境补测纯视觉窗口、虚拟屏 Unicode、截图与坐标、取消和退出清理，并核实应用拒绝、系统输入拒绝和撤销后无副作用。无法验证的项保持未勾选。

同机同夹具记录冷启动、树遍历、截图延迟、预览 CPU/RSS 和退出残留，注明样本数与环境；历史 Python 数据只作对照，必要时从主分支临时检出。性能数据用来定位回退，不替代功能与授权验收。完成标准是行为覆盖、资源正确释放、默认构建可交付且不再依赖旧 Python 后端。

## 交接记录

| 进度 | 已验证 | 下一步 / 阻塞 |
| --- | --- | --- |
| 2026-12-16：分数缩放、预览和授权指引（基线 `674258f`） | `cargo test --offline --locked -q --all-targets -- --include-ignored` 在隔离环境通过 71 项（63+3+1+4）。私有 Portal 模拟验证 843×914 → 1265×1371 可到达打开远端阶段，PNG 单测保留像素尺寸和逻辑边界，后置 AT-SPI 检查仍拒绝位移。私有 Umbriel 能枚举普通预览窗口，Sway 验证 1.5 倍缩放单像素条纹、浮动改尺寸、工作区和关闭行为。技能新增用户亲自授权建议和按需启用 AT-SPI 的命令。格式、严格 Clippy、两架构 flake 求值、x86_64 离线打包、安装检查、rc.2 Host 离屏集成及 Node 契约通过。 | 未安装、未改用户桌面。真实 Portal 流尺寸、PipeWire 取帧、实际桌面拖动手感仍须人工复测。平铺桌面可按 `dsh-cua-preview` 设置浮动规则，见[预览说明](CONTEXT.md#indicators-and-previews)。 |
| 2026-12-16：当前桌面截图交由 Portal 授权 | 移除下行的临时 `capture` 开关，保留 DSH 应用授权。每次只请求一个窗口，不缓存授权或自动重试；Linux 截图默认超时改为 30 秒。私有总线模拟取消、拒绝、未说明原因的中止和超时关闭；打包 Host 在缺少 Portal 时仍能继续操作已授权的 AT-SPI 窗口。 | 不保证连续截图免弹窗。未在真实桌面测试 Portal 选窗或 PipeWire 取帧。 |
| 2026-12-16：对齐官方插件配置 | 取代下行的临时环境变量白名单。`CuaConfigFields` 扩展截图、指示器、预览和虚拟屏设置，按连接写入 `hello.config`。`cargo test --offline --locked --all-targets -- --include-ignored` 在隔离环境下通过 72 项，含 rc.2 Host 在旧环境变量指定 Portal 时仍按 `capture: 'off'` 拒绝截图。格式、Clippy、Node 离线和模拟权限契约、两架构 flake 求值与 x86_64 插件安装检查通过。 | 插件与驱动须同时更新；迁移见 [运行设置](CONTEXT.md#runtime-settings)。未改运行中的插件、用户配置或真实桌面。 |
| 2026-12-16：打包 rc.2 Host 离屏集成 | 运行中的 rc.2 仍加载旧版 Linux 插件。用同一份共享模块组装工作树插件，私有双窗口验证真实 Host 的发现、授权拒绝与允许、激活与重复激活、AT-SPI 编辑回读、过期快照拒绝和关闭。测试先复现 `DSH_CUA_CAPTURE=off` 被子进程过滤后仍尝试 Portal，再验证插件显式转发七项设置后直接拒绝截图。Nix 安装检查只依赖离线契约及其 JSON，修改私有夹具说明不再改变驱动推导。 | 未修改运行中的插件或用户配置。测试禁用真实系统输入和 Portal，只覆盖拒绝路径，不证明实际截图或内核输入可用。 |
| 2026-12-16：桌面焦点后端与离屏回归（工作树未提交） | 移除 Umbriel 运行与打包依赖，接入 X11 EWMH 和 wlroots foreign-toplevel。私有 headless Umbriel、两个 Zenity 窗口及独立总线验证了应用枚举、前台切换、重复激活与失焦拒绝。假设备覆盖首次初始化期间失焦；无可信帧时独立鼠标按键也会被拒绝。格式检查、严格 Clippy、清空会话环境后的 `cargo test --offline --locked --all-targets -- --include-ignored` 全部 72 项通过（库 65、主程序 3、离屏桌面 1、私有 UI 3）。从 584 KiB 精简副本执行两个架构的 flake 求值，x86_64 离线构建默认驱动 `/nix/store/rpr4wzfi2rarpqpdcm7ychir568n6y5q-dsh-cua-linux-driver-0.3.0` 和 rc.2 插件 `/nix/store/8xcyprzdi1r54h8wa1mngbs0ac8hddd1-dsh-cua-linux-0.3.0`，安装检查、插件加载和 `--pending` 契约通过。 | 离屏回归仅探测 uinput 访问权限，不创建内核输入设备。未覆盖真实 X11、GNOME/KDE Wayland、Portal、系统输入派发、多输出及原生缩放；当前桌面不能用 Portal 截图授权坐标输入，原生 Wayland 无窗口跟随边框。仅验证构建产物，未安装到用户配置。 |
| R7b 工作树切换、删除旧实现与源码重构（未提交） | Cargo 总包已改名为 `dsh-cua-linux-driver`，crate 导入同步为 `dsh_cua_linux_driver`，Nix `pname` 同为新名；Rust 源从 `src/rust` 迁至 `src/cua-driver`，Cargo 入口、Nix 构建 fileset 与文档同步。删除 `src/python` 全部旧实现、`helper.nix`、`pyproject.toml`、六个已替代的 Python unittest 及缓存；默认 flake 和 `default.nix` 现调用 `cua-driver.nix`，插件安装只复制 `src/index.js`。复测 `cargo fmt --all -- --check`、`cargo clippy --offline --locked -q --all-targets -- -D warnings`、`cargo build --offline --locked -q` 通过；`cargo test --offline --locked -q --all-targets -- --include-ignored` 62 项通过（库 56、二进制 3、私有 UI 集成 3），契约通过。`nix build --offline --no-link --print-out-paths 'path:.#default'` 成功，输出 `/nix/store/5lx44zsgdr7qy2yf4mxmzawjlankph0a-dsh-cua-linux-driver-0.3.0`；Nix release 库 50 通过/6 ignored、二进制 3 通过、installCheck 通过。构建源仅含 `Cargo.toml`、`Cargo.lock`、`src/cua-driver`，无 Python 文件；产物仍为两个包装脚本与两个 stripped ELF。`default.nix` 插件推导可求值（`dsh-cua-linux-0.3.0`），未用真实共享模块构建完整插件。 | 改动尚未提交或推送；真实或隔离桌面的焦点、多输出、Portal、uinput、无 layer-shell、实际桌面拖动、视觉渲染、性能与完整有状态验收未执行。不得把工作树切换或离线构建通过当作完整 R7 验收。 |
| TypeScript Host 接缝（未提交） | `src/index.js` 迁为 `src/index.ts`，编译为 ESM 的 `dist/index.js`；Rust 驱动和 `cargo test` 边界不变，Node 验收测试保留 `.mjs`。TypeScript 6.0.3 由 `nix/typescript.nix` 固定到官方 npm 包哈希并暴露为 flake 包，`nix run --offline path:.#typescript -- --noEmit -p tsconfig.json` 通过；`nix/default.nix` 在构建阶段用该编译器生成产物且仅安装 `dist/index.js`。用 npm 发布的 rc.2 共享包及其依赖作为 provider，Nix 插件构建和 installCheck 通过，输出 `/nix/store/ac3bayyi6bk3ilcgwzrjaiyzvnnb9g00-dsh-cua-linux-0.3.0`，随后离线构建复用成功。补丁后 Host 的 `node --expose-internals tests/compat.mjs` 通过，Nix driver 的 `node tests/native-contract.mjs ... --pending` 通过，`cargo fmt --all -- --check` 通过。 | 改动尚未提交或推送；真实桌面、Portal、uinput、拖动与视觉渲染验收仍未执行。`node-shims.d.ts` 只声明接缝用到的 Node 与可选 skills 接口，`skipLibCheck` 不深检上游声明文件内部；上游 DSH 包版本或导出变化时仍需同步类型与 peerDependencies。 |
| Nix 模块目录收敛（未提交） | `cua-driver.nix`、`default.nix`、`typescript.nix` 迁入 `nix/`，根目录只保留 `flake.nix` 入口和 `flake.lock` 锁文件。模块内相对路径改为指向仓库根部的 Cargo 清单、Rust 源、TypeScript 接缝、locale、skills 和测试；flake 的 `packages.default`、`packages.driver-rust`、`packages.typescript`、`devShells.default` 与 `lib.mkBackend` 入口保持原有输出名。`nix flake show --offline path:.`、`nix build --offline path:.#default`（仍为 `/nix/store/5lx44zsgdr7qy2yf4mxmzawjlankph0a-dsh-cua-linux-driver-0.3.0`）、`nix run --offline path:.#typescript -- --version`（6.0.3）通过；用 rc.2 provider 执行 `nix build --offline --rebuild` 强制重跑插件编译和 installCheck，通过并得到 `/nix/store/ac3bayyi6bk3ilcgwzrjaiyzvnnb9g00-dsh-cua-linux-0.3.0`。 | 改动尚未提交或推送；真实桌面、Portal、uinput、拖动和视觉渲染验收仍未执行。`flake.lock` 未改内容，仍锁住原有 nixpkgs 输入。 |
| aarch64-linux 构建目标（未提交） | `flake.nix` 改为 `x86_64-linux` 与 `aarch64-linux` 系统矩阵，为两个系统暴露 `packages.{default,driver-rust,typescript}` 与 `devShells.default`，保留 `lib.mkBackend` 接口；`nix/cua-driver.nix` 与 `nix/default.nix` 的 `meta.platforms` 均加入 `aarch64-linux`，driver 的 installCheck 仅在构建平台能运行目标二进制时启用。文档补充两个原生目标以及 `provider` 必须与目标架构匹配。验证：`nix flake check --offline --no-build --all-systems path:.` 通过并求出 aarch64 driver/typescript 推导（driver 的 `stdenv.hostPlatform.system` 为 `aarch64-linux`，`lib.mkBackend` 也能在 aarch64 包集合中求出插件推导）；x86_64 默认包输出不变，TypeScript 仍为 6.0.3。另用 `pkgsCross.aarch64-multiplatform` 的最小 Rust 构建交叉编译 `dsh-cua-atspi`，产物为 ARM aarch64 ELF，并通过 qemu-aarch64 运行 `node tests/native-contract.mjs --pending` 通过。 | 改动尚未提交或推送。本机为 x86_64 且没有 aarch64 原生 builder，未在原生 aarch64 环境完整构建包含所有 wrapper 运行时依赖的 flake 包，也未验证 aarch64 真实桌面、AT-SPI、Portal、uinput、拖动或视觉渲染；不要把交叉编译与模拟契约通过当作完整 aarch64 桌面验收。 |
| QEMU aarch64 与非 Nix 发行版验证（未提交） | 在 x86_64 NixOS 主机利用 QEMU 11.1.2 用户态 binfmt 实际构建 aarch64 Nix 目标：`nix build --option extra-platforms aarch64-linux --option sandbox false path:.#packages.aarch64-linux.default` 完整编译并通过 installCheck，输出 `/nix/store/s7zgdm3y38z795s3yiig0dqaq0m7kvm8-dsh-cua-linux-driver-0.3.0`，两个二进制均为 ARM aarch64 ELF，另在主机用 Node 24 执行该产物 wrapper 的 `tests/native-contract.mjs --pending` 通过；以 aarch64 `pkgs` 和已验证的 rc.2 provider 调用 `lib.mkBackend` 也完整构建并通过 installCheck，产出 `/nix/store/7aja4m511z3f941fhzvrf8g685wzr5d4-dsh-cua-linux-0.3.0` 和 aarch64 TypeScript 6.0.3。`sandbox=false` 仅用于绕过本地 Nix 构建沙箱未挂载 `/run/binfmt` 的限制，不是表达式变更。非 Nix 环境使用官方 Ubuntu Base 26.04.1：arm64 根文件系统在 QEMU 中安装发行版 rustc/cargo 1.93.1、GCC 15.2 和官方 Node.js 24.22.3；`cargo build --locked --release` 成功（43m26s），两个产物为使用发行版 `/lib/ld-linux-aarch64.so.1` 的 ARM aarch64 ELF，离线契约 `node tests/native-contract.mjs target/release/dsh-cua-atspi --pending` 与安装布局的 `node tests/test.mjs /work/install` 均通过；npm 11.19.1 安装 TypeScript 6.0.3 与 `@deepseek-ai/dsh-cua@0.3.0-rc.2`（42 包）后，`tsc --noEmit` 和发出 `dist/index.js` 均通过，产物 SHA-256 `75d0c217d58311e621276f641a5332844c46dbad227c596eb990e231ae847fda` 与 Nix 编译的工作树 `dist/index.js` 相同。x86_64 Ubuntu 26.04.1 原生环境用同一 rustc/cargo 1.93.1、Node.js 24.22.3 完成 `cargo build --locked --release`（3m09s）和 `cargo test --locked --all-targets`（库 50 通过/6 ignored，主程序 3 通过，UI 主程序 0，私有 UI 集成 3 ignored；合计 53 通过、9 ignored）；TypeScript 6.0.3 类型检查与编译、安装布局插件加载和离线契约均通过。CONTEXT 增加非 Nix 开发构建命令。 | 改动尚未提交或推送；QEMU 与 Ubuntu 根文件系统验证均为用户态，不是原生 aarch64 硬件或完整 QEMU 系统虚拟机，也未覆盖真实桌面、AT-SPI、Portal、uinput、实际拖动或视觉渲染；`cargo test` 的 9 项 ignored 仍需私有/真实桌面环境。临时 Ubuntu 根文件系统、npm 依赖与日志已清理。 |
| driver 术语统一（未提交） | Rust 后端模块更名为 `nix/cua-driver.nix`，flake 输出 `packages.helper-rust` 改为 `packages.driver-rust`，局部标识 `rustHelper`/`helper` 改为 `rustDriver`/`driver`；README、CONTEXT、docs/compatibility、REFACTOR、兼容补丁注释、Rust/TS 注释与错误消息、Node 测试变量及 fixture 说明统一使用 driver/驱动。保留上游协议字段与配置属性 `helper`、`helperPath`（`permissionStatus` 的 `{name:"AT-SPI"}` 与 `CuaSystemPermissionState`），以及历史记录中已删除的文件名 `helper.nix` 和 `tests/test_helper.py`。验证：`nix flake check --offline --no-build --all-systems path:.` 通过且两个系统均暴露 `driver-rust`；`nix build --offline --no-link --print-out-paths path:.#default` 成功并通过 installCheck（输出 `/nix/store/m9wmjw3111z5b11c4w024wvsywgb1pn3-dsh-cua-linux-driver-0.3.0`）；x86_64 插件重新编译并通过 installCheck（输出 `/nix/store/23wrax7zzbrjnw59jppchm92541y1pyf-dsh-cua-linux-0.3.0`）；`cargo fmt --all -- --check`、`cargo test --locked -q --all-targets`（53 通过、9 ignored）及离线 native contract 通过。 | 改动尚未提交或推送；真实桌面验收仍未执行。上游协议字段名保留 `helper`，避免破坏 DSH rc.2 类型和权限 schema。 |
| Rust Nix 模块文件对齐（未提交） | `nix/driver-rust.nix` 更名为 `nix/cua-driver.nix`，与 Rust 源码模块目录 `src/cua-driver` 对齐；`flake.nix`、`nix/default.nix`、CONTEXT、docs/compatibility 与 REFACTOR 的模块路径同步。flake 包属性仍为 `packages.driver-rust`，默认包及插件接口不变。验证：`nix flake check --offline --no-build --all-systems path:.` 通过；`nix build --offline --no-link --print-out-paths path:.#default` 复用并通过既有输出 `/nix/store/m9wmjw3111z5b11c4w024wvsywgb1pn3-dsh-cua-linux-driver-0.3.0`，x86_64 插件构建仍为 `/nix/store/23wrax7zzbrjnw59jppchm92541y1pyf-dsh-cua-linux-0.3.0`，`git diff --check` 通过。 | 仅重命名模块文件与更新引用，无行为变化；改动尚未提交或推送。 |
| 真实桌面报告修复（工作树未提交） | 用户实测 DSH Desktop 0.3.0-rc.2 + Umbriel Wayland（提交 `7010bca`）发现的三个问题已修复：虚拟屏 `Session::finished()` 后由 `main` 关闭 `Ui.preview`，`Preview::close` 对忽略 `SIGTERM` 的子进程在 1 秒后升级 `SIGKILL` 并 `wait` 回收；新增 `focus` 模块用 `umbriel msg window-focus <id>` 激活 Current Desktop 应用窗口并用 `focused-window --json` 核实，`listWindows`/`getState` 与原始截图对唯一 placement 输出真实全局 `bounds`（AT-SPI 原始 extents 仍作帧校验），Host 的 `screenshot-pixels`→原生 `window-points` 换算由 rc.2 `CuaCoordinates` 保持且补 1240×1344 图像/843×914 窗口回归测试；Current Desktop 系统输入在打开 `/dev/uinput` 前核验前台 PID 与可选精确窗口，非前台返回 `WINDOW_NOT_FOCUSED`，`permissionStatus.systemInput` 要求 `/dev/uinput` 可用且 Umbriel 可核验，Host 能力方法与技能说明加入 `activate`。验证：`cargo fmt --all -- --check`、`cargo clippy --offline --locked -q --all-targets -- -D warnings`、`cargo test --offline --locked -q --all-targets`（58 通过、9 ignored）；在临时提取的 Nix driver 运行时 PATH 外加既有 zenity store 路径下，`--include-ignored` 67 项全部通过（含无头 Sway、虚拟屏 Unicode/输入、私有 AT-SPI D-Bus、私有 UI）；`node tests/native-contract.mjs target/debug/dsh-cua-atspi --pending` 通过；`nix build --offline --no-link --print-out-paths path:.#default` 输出 `/nix/store/55qyql4jcaqr4igpg0scnhhnsg2j790z-dsh-cua-linux-driver-0.3.0` 并通过 release/installCheck，另对该输出运行 native contract `--pending` 通过；用 rc.2 provider 重新组装插件输出 `/nix/store/mf38nsdxyndw4n4dghhsg881ccwvbqly-dsh-cua-linux-0.3.0` 并通过 installCheck；`nix flake check --offline --no-build --all-systems path:.` 通过。未改真实用户窗口布局或输入；未被真实桌面重新验证的部分包括新 `activate` 实际切换、虚拟屏浮窗退出后的可见结果及绝对截图坐标点击。 | 等待用户用新驱动复测真实桌面；改动尚未提交。 |
| 计划基线 `7651eb7` | 评审时 101 项 Python 离线测试通过，另用模拟对象复现 A–E。未跑真实桌面集成。 | 从 R0a 开始。尚无 Rust 工程、候选 Nix 目标或独立契约脚本。 |
| R0a / R1a 离线入口 | Nix Python 环境下 `PYTHONPATH=src/python python3 -B -m unittest discover -s tests` 通过 101 项；`node tests/native-contract.mjs <driver>` 对工作区 Python 临时启动器及 `target/debug/dsh-cua-atspi` 均通过。`cargo test --offline --locked` 通过 2 项，`cargo build --offline --locked`、Clippy 和 `nix-instantiate --parse flake.nix` 通过。 | [覆盖表](tests/fixtures/README.md) 仅有离线夹具；补有状态引用断言。新文件纳入 Git 后再验证 `nix build .#driver-rust`。未验证真实桌面，尚未实现运行中取消或任何设备后端。 |
| R0a–R4b 的 Rust 候选进展 | 沙箱内 `cargo test --offline -q -- --include-ignored` 通过 32 项（29 项库测试和 3 项二进制测试，含私有 D-Bus、无头 Sway、Zenity 批准后启动/截图/输入，以及记录事件的假键盘鼠标）；`cargo clippy --offline -q --all-targets -- -D warnings`、`cargo build --offline -q` 和 `node tests/native-contract.mjs target/debug/dsh-cua-atspi --pending` 通过。主机环境已清理桌面变量并使用工作区 `target/cargo-home`；未访问真实 `/dev/uinput`、Portal 或桌面。 | 仍待做：完整有状态 Python/Rust 覆盖表、异常边界与对象复用、会话/打包验收、当前桌面真实焦点与多输出核验（沙箱无法验证）、UI 指示器和预览的 Rust 实现，以及 R7 切换前全部验收。不要把已编译或私有夹具通过视为真实桌面验收。 |
| R0a–R6 的 Rust 候选进展（阶段记录） | `cargo fmt --all -- --check`、`cargo clippy --offline --locked -q --all-targets -- -D warnings`、`cargo build --offline --locked -q` 通过；`cargo test --offline --locked -q --all-targets -- --include-ignored` 通过 62 项（库 56、二进制 3、私有 UI 集成 3）；`node tests/native-contract.mjs target/debug/dsh-cua-atspi --pending` 通过。Rust UI 覆盖圆角/预乘绘制、指针波纹、窗口跟随、点击穿透区域、预览抓帧与缩放、标题栏移动/右下 grip 缩放与屏幕边界夹取、双语标签、JSONL 客户端、禁用与连续失败停启、守护进程崩溃后重生及关闭清理；私有 Sway 中以 grim 像素和假 grim/umbriel 验证，不接触真实桌面。虚拟屏补齐 Portal 配色偏好到浅/深背景、撤销开关、显式 GTK 主题优先、gsettings 解析、深色主题变体探测及 `GTK_THEME` 子进程传递；偏好测试仅用纯函数，不读取/操作真实桌面设置或 Portal。UI 翻译数据已复制为 Rust 自有的 [labels.json](src/cua-driver/ui/labels.json) 并由 Rust 模块直接嵌入，源码、构建输入与运行路径不引用或读取旧 Python 模块。 | 当时默认仍为 Python；后续工作树已切换默认并删除旧实现，如下一行候选打包记录属于切换前阶段。真机/隔离桌面验收、完整有状态覆盖与切换评估仍未完成。 |
| R7a 候选打包（切换前阶段记录） | 用 `nix build --no-link --print-out-paths 'path:.#driver-rust'` 成功（首次在线填充缓存，随后相同 `--offline` 构建通过）；Nix 构建 release 库测试 50 通过、6 个需私有夹具的用例按预期 ignored，二进制 3 通过，`installCheckPhase` 及对输出再次运行 `node tests/native-contract.mjs "$out/bin/dsh-cua-atspi" --pending` 通过。当时构建源已确认仅含 Cargo 清单/锁、Rust 源树与测试入口，UI 翻译来自 Rust 自有 labels.json；产物仅 `bin/dsh-cua-atspi`、`bin/dsh-cua-ui`（注入 PATH、AT-SPI、GStreamer、XKB、字体等环境的包装脚本）与 `libexec/dsh-cua/` 中两个 stripped ELF。GStreamer 自身的传递闭包带 Python 文档缓存生成脚本，但不调用旧 `cua_linux` 模块。 | 真实桌面、真实 Portal、真实 uinput、无 layer-shell 宿主、实际桌面拖动、性能对比未完成。该阶段 R7a 打包检查通过，但完整 R7a/R7b 不勾选。 |
