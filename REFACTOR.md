# Linux CUA 后端：从 Python 完整重写为 Rust

**交接状态：仅完成计划。下一步是 R0，不是删除 Python。** 工作分支为 `refactor!`，对照基线为 `main` 上的 `7651eb7c0f47c1ec96e1076617737a1452d330a9`。版本以本仓库 [package.json](package.json) 锁定的 `@deepseek-ai/dsh-cua@0.3.0-rc.2` 为准，不以开发机正在运行的 DSH 版本为准。

## 交付范围

- 用 Rust 替换 [整个 Python helper](src/python/cua_linux/)，包括 AT-SPI、纯视觉窗口、输入、截图、虚拟屏、指示器和预览。最终安装包不得调用 Python 实现，也不通过 PyO3 或常驻 Python 服务保留旧逻辑。
- 保留 [JS Provider](src/index.js)、[兼容补丁](compat/)、Host 授权流程、技能、翻译和 Nix 对外入口。允许改变内部组织和开发方式，不借重写改变 Host 协议、扩大权限或升级 DSH。`refactor!` 是分支名，不是强推或提前替换 `main` 的理由。
- 仍然交付 `bin/dsh-cua-atspi`。不要求把 Sway、D-Bus、grim、Portal、PipeWire、GStreamer 等外部服务和程序重写为 Rust。逐项记录保留或替换的依赖，不承诺单文件静态部署。
- 在 R7 前，Python 是可运行的对照实现，Rust 是独立构建的候选实现。一次会话只启动一种实现，不把同一输入请求同时发给两端，不在 Rust 操作失败时自动回退到 Python。

## 接手方式

1. 先看 `git status -sb`，确认在 `refactor!`，保留已有修改。读本页当前任务和它引用的源文件、测试即可。需要背景再查 [维护说明](CONTEXT.md) 和 [兼容性约束](docs/compatibility.md)。
2. 每次只做一个可验证的小任务。先写失败用例，再实现，再运行对应检查。若本阶段过大，按下文分号分成独立提交，不顺带整理无关模块。
3. 在本页勾选已验收的步骤，更新末尾的交接记录。记录实际命令、结果和未跑原因；缺少桌面或打包依赖不等于通过。提交、推送和真实桌面操作按用户授权执行。
4. 若对照实现与本页明确列出的修复相冲突，以回归测试的新预期为准。其余差异先记录请求、预期、实际和依据，不直接改测试去迁就新实现。

## 必须先锁定的边界

### Host 与 helper

以 [createChannel](src/index.js)、[CLI](src/python/cua_linux/cli.py)、[方法分组](src/python/cua_linux/constants.py) 和目标版本打过补丁的 Host schema 共同核对。不要把上层 `cua_run_code` 对象 API 当成 stdin 协议。

| 边界 | 必须保持的行为 |
| --- | --- |
| 进程 | 每条私有通道一个 helper；参数依次为 `axTimeoutMs maxResponseBytes [screenshotTimeoutMs]`，安装测试只传前两个。处理 EOF、SIGTERM、子进程退出与空闲清理。 |
| JSONL | stdin 为 `{id,method,params}` 或取消帧；stdout 只写单行 `{id,result}` 或 `{id,error:{code,message}}`，原样回传 id，及时 flush。日志走 stderr，不记录截图、树、输入文本或完整环境。 |
| 时限和错误 | 一个在途请求，执行期间仍能感知取消；取消帧不作为新业务请求。按 UTF-8 编码后含换行的字节数检查上限，超限返回 `NATIVE_RESPONSE_LIMIT`。对外保持错误码，未知方法不能 panic。 |
| 状态与发现 | `permissionStatus`、`getCapabilities`、`applicationIcons`、`listApps`、`findApps`、`getApp`、`launchApp`。Host 合成能力信息，helper 只回原生字段。区分内部调用与 [对外方法表](src/index.js)。 |
| 窗口与元素 | `listWindows`、`getState`、`listActions`、`getActionSchema`、`performAction`、`invoke`、`setValue`。无树时不伪造元素，过期快照拒绝操作。 |
| 截图与输入 | `screenshot`、`click`、`mouseMove`、`toggleMouse`、`typeText`、`pressKey`、`sendKeyEvent`。不新增 `paste`、切换焦点等能力。helper 返回 `window-points` 和图像像素尺寸，Host 对外提供 `screenshot-pixels`，不要重复换算。 |

### 状态归属和授权

建议从根目录 `Cargo.toml`、`Cargo.lock` 和 `src/rust/{main,lib}.rs` 开始，用显式 Cargo 路径避开已有 `src/index.js`。先做一个 package，只有在预览进程或其他边界确实需要时再加二进制目标。不要把 923 行 `Desktop` 原样翻译成一个 Rust struct。

| 模块 | 拥有的数据和职责 | 不应承担的职责 |
| --- | --- | --- |
| `wire` / `runtime` | serde 请求与响应、错误映射、时限、取消、退出和路由 | 不直接访问设备，不保存当前桌面 |
| `world` / `handles` | `WorldId`、连接代次、`Pending / Atspi / Visual` 枚举、应用句柄、窗口、快照和帧的失效 | 不依赖可变 `active` 或裸 PID 推断目标 |
| `apps` / `atspi` | 桌面条目、图标、身份、D-Bus、树遍历和元素操作 | 不启动未获批准的应用，不跨 peer 遍历 |
| `compositor` / `capture` | Umbriel 和 Sway 适配、窗口几何、来源验证、PNG 校验与大小限制 | 不决定输入权限，不把 Portal 选窗当作身份证明 |
| `policy` / `input` | 先验证权限、目标、快照或帧，再生成仅可执行一次的输入操作；设备负责实际派发 | 不自行选择其他桌面，不重放失败或结果不明的输入 |
| `session` / `ui` | 私有进程组、总线、Wayland 连接、预览与指示器的启动和退出 | 不改进程全局环境，不让可选 UI 失败取消已完成的操作 |

环境标识统一为**当前桌面（Current Desktop）**和**虚拟屏（Virtual Screen）**，见[中英文标签](src/python/cua_linux/labels.json)。显示文本不参与身份匹配或输入路由。

实现时让 `World` 显式拥有连接和 seat；操作从句柄取得所属 World，窗口与快照至少绑定到 World 代次和应用。Rust 类型系统能区分标识符，但不会自动验证用户批准了哪个目标。

- **启动**：发现不启动虚拟屏；选择未运行条目只生成 `Pending`，授权 id 为 SHA-256，`persistable: false`。Host 同意后才处理 `launchApp`，沿用原句柄并重新核实实际进程。不能仅绑定轮询时第一个新出现的应用；证据不足或候选冲突时拒绝。虚拟屏隔离显示、输入和总线，不隔离用户文件。
- **连接**：AT-SPI 身份包含总线实例、唯一 peer、对象路径、PID 和可执行文件；视觉句柄也要检查进程更替。连接失效时立即撤销受影响的句柄、帧和快照；只允许无旧句柄依赖的状态和发现请求最多重试一次。不能重放启动或输入。
- **输入**：当前桌面的系统输入由 Host 管理开关与批准，helper 每次仍要求布尔值 `useSystemInput: true`。默认 AT-SPI 动作不等于系统输入。虚拟屏只能使用自己的 Wayland seat，绝不能回退到宿主 uinput。所有校验在移动指针或按键之前完成。
- **截图**：区分元素操作和依赖图像的坐标操作。后者仅接受同一应用、窗口、来源和几何的最新已验证帧，一帧一次尝试；新截图失败不得留下旧帧可用。截图前后复核窗口，Portal 图片不可授权点击。相对坐标、元素中心和 Host 下采样按 rc.2 实际入参分别测试。

## 迁移步骤

### R0：冻结可执行契约，不改生产逻辑

- [ ] R0a：重跑 Python 离线基线。用 Node 标准库新增 `tests/native-contract.mjs`，参数为 helper 可执行文件路径。抽取或复用 [安装检查](tests/test.mjs) 的无桌面请求，验证两参数和三参数启动、请求 id、状态字段、无句柄错误、响应上限和 EOF。用临时环境禁用桌面与总线，不依赖真实用户配置。
- [ ] R0b：建立 `tests/fixtures/` 和一张 Python 用例到 Rust 用例的覆盖表。保存脱敏的请求、结果字段和错误码，归一化随机句柄但检查引用关系；保留对稳定选择 id、授权 id 格式和错误优先级的断言。把下面五项已知缺陷单独列为修复，不把错误旧输出录成正确答案。

**验收**：新契约脚本对基线可执行文件通过；记录其命令和结果。仍可用原 Nix 入口构建。不要等完整 Rust 实现才能开始回归测试。

### R1：可独立运行的 Rust 进程

- [ ] R1a：创建 Cargo package，提交锁文件并忽略 `target/`；先实现 JSONL、参数、错误、大小上限和无桌面响应，跑同一份契约。新增独立的 Nix 候选构建入口，例如 `.#helper-rust`，先不切换默认包。
- [ ] R1b：实现请求串行执行、取消、超时、EOF、SIGTERM。用可阻塞的假后端证明取消无需等下一次请求，清理有截止时间。正常请求不允许占位成功，尚未实现的路径明确拒绝。

**选型**：优先试 `serde` / `serde_json`、`thiserror`、`zbus`、`wayland-client`、`rustix` 或 `nix`。先验证锁定 nixpkgs 的 Rust 工具链、D-Bus 超时取消、所需 wlroots 协议和离线构建，再固定版本。只选一种主异步运行时；给阻塞外部命令单独设超时和回收逻辑。自定义 `unsafe` 必须局部封装并写明安全条件。

### R2：双桌面、身份与应用发现

- [ ] R2a：实现 World、句柄注册表、连接代次与失效。用两条有相同 peer 名的假总线完成回归 A、B。参考 [world.py](src/python/cua_linux/world.py)、[desktop.py](src/python/cua_linux/desktop.py)、[断线测试](tests/test_helper.py)。
- [ ] R2b：实现 AT-SPI 发现、纯视觉窗口分组、空树降级、桌面条目解析、Nix wrapper 匹配、图标与本地化。实现 `Pending` 和可注入的假启动器；覆盖拒绝授权、启动超时、无关应用先出现。参考 [应用测试](tests/test_visualapp.py) 和 [匹配测试](tests/test_visual.py)。

### R3：AT-SPI 树与操作

- [ ] 实现窗口枚举、树深度和节点上限、密码文本过滤、不可读节点、动作名去重、`invoke`、`performAction`、`setValue`。快照替换或读取失败后旧元素不可用；执行前复核父链、角色和名称。测试外部 peer、重复名称、对象复用和错误窗口。不要猜测默认动作。

### R4：窗口来源、截图与输入

- [ ] R4a：移植 [截图模块](src/python/cua_linux/capture/)，先做 Umbriel、Sway 几何和假图像，再接 `grim`、Portal 和 PipeWire。保留 `verified / portal / off` 语义；验证失败不能自动弹出 picker。覆盖小数缩放、歧义、最小化、截图中窗口变化和无效 PNG。
- [ ] R4b：移植 [输入模块](src/python/cua_linux/input/)，先用记录事件的假 seat 验证策略，再接 uinput 和 wlroots。使用 `OwnedFd` 等管理设备；测试部分初始化失败、修饰键释放、跨屏布局、ASCII 与虚拟屏 Unicode。实现回归 C、D、E。参考 [输入测试](tests/test_input.py)。

### R5：真实虚拟会话生命周期

- [ ] 按 [虚拟屏实现](src/python/cua_linux/session/virtualscreen.py) 和 [测试](tests/test_virtualscreen.py) 接入 headless Sway、独立 session bus 和 AT-SPI bus、常驻虚拟 seat、主题与应用启动。私有环境只传给对应子进程或连接。处理部分启动失败、应用派生进程、空闲期间 compositor 退出、最后窗口关闭、进程组回收和 Portal 挂载清理。

**验收**：没有应用进程且确认无窗口才自动关屏；窗口查询失败或 Agent 在等待时不能错误销毁仍在使用的屏幕。重复启动和退出后无遗留进程、挂载或运行目录，当前桌面句柄仍可用。

### R6：指示器与预览

- [ ] 移植 [UI](src/python/cua_linux/ui/) 与 [标注测试](tests/test_annotation.py)。复用翻译数据，替换生成的 Python Wayland 绑定。保留 layer-shell、点击穿透、指针提示、窗口跟随、缩放、拖动、预览帧率和关闭开关。测试无 layer-shell、UI 子进程崩溃、消息通道断开；主操作不可重复或被误报失败。

### R7：切换、验证和清理

- [ ] R7a：在候选包上完成下方全部验收。用 [helper.nix](helper.nix) 或其等价入口提供 Rust 二进制与运行时依赖，保持 [flake.nix](flake.nix) 的默认 helper、`lib.mkBackend` 和 [default.nix](default.nix) 的插件布局。审查安装产物，不要让 `cp -r src` 把旧 helper 或构建目录带进交付包。
- [ ] R7b：单独提交默认构建切换，记录可回退的最后一个 Python 提交。先验证完整 Desktop，再单独移除旧实现、Python 专属元数据与已替代的测试；保留独立契约和回归夹具。同步更新中英文 README、维护说明、兼容文档和本页失效链接。回滚用版本控制恢复旧构建，不在请求期间动态切换。

## 必须转化为回归测试的五个问题

下列行为已在基线 helper 上用模拟总线和设备复现，不代表已在真实 Host 上复现。测试应从请求入口触发并断言实际副作用，不要只检查内部字段。

| 编号 | 场景 | Rust 验收断言 |
| --- | --- | --- |
| A | 真实、虚拟总线都在线，枚举结束后选真实应用 | `frames_only` 的目标探测只走真实总线；交换顺序再测 |
| B | 虚拟总线断开，发现请求重试 | 只关闭并重建故障连接；旧虚拟句柄失效，真实连接不被误关；重试有界 |
| C | 初始化虚拟输入设备，分别模拟成功与失败 | 宿主进程的显示、运行目录、D-Bus、AT-SPI、Sway 和主题环境全部不变 |
| D | 纯视觉窗口截图一次，连续发出两次坐标点击 | 第一次派发；第二次 `SCREENSHOT_REQUIRED`，事件计数不增加；同测 AT-SPI 坐标路径 |
| E | AT-SPI 窗口带系统输入标志，但无有效截图就发坐标点击 | 返回 `SCREENSHOT_REQUIRED`；移动、按下、释放次数全部为零 |

## 验收命令与边界

在仓库根目录执行。只运行当前阶段已经存在的目标；引号中的环境变量由测试者指向对应构建，不要使用个人桌面作为测试夹具。

```sh
# R0：需要带 dbus-python、PyGObject、Pillow、pywayland 的 Python 环境。
PYTHONPATH=src/python python3 -B -m unittest discover -s tests -p 'test_*.py'
python_out=$(nix build --no-link --print-out-paths .#default)
node tests/native-contract.mjs "$python_out/bin/dsh-cua-atspi"

# R1 起：以下目标和脚本由前述阶段新增。
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
rust_out=$(nix build --no-link --print-out-paths .#helper-rust)
node tests/native-contract.mjs "$rust_out/bin/dsh-cua-atspi"

# Node 24；需要同一份已打补丁的 rc.2 共享模块和组装后的插件目录。
node --expose-internals tests/compat.mjs "${PATCHED_CUA:?}"
node --expose-internals tests/test.mjs "${PLUGIN_DIR:?}"

# 仅限获准的隔离桌面和可丢弃的 zenity --entry 窗口。
node --expose-internals tests/integration.mjs "${PLUGIN_DIR:?}" "${FIXTURE_PID:?}"
```

`tests/compat.mjs` 使用模拟通道，不证明 Rust helper 可用；`tests/test.mjs` 检查组装包，不接受裸 helper 目录；`tests/integration.mjs` 只覆盖部分真实路径。切换前还要在隔离环境补测纯视觉窗口、虚拟屏 Unicode、截图与坐标、取消和退出清理，并核实应用拒绝、系统输入拒绝和撤销后无副作用。无法验证的项保持未勾选。

同机同夹具记录 Python 与 Rust 的冷启动、树遍历、截图延迟、预览 CPU/RSS 和退出残留，注明样本数与环境。性能数据用来定位回退，不替代功能与授权验收。完成标准是行为覆盖、资源正确释放、默认构建可交付且不再依赖 Python 后端，不是 Rust 测试数恰好等于旧测试数。

## 交接记录

| 进度 | 已验证 | 下一步 / 阻塞 |
| --- | --- | --- |
| 计划基线 `7651eb7` | 评审时 101 项 Python 离线测试通过，另用模拟对象复现 A–E。未跑真实桌面集成。 | 从 R0a 开始。尚无 Rust 工程、候选 Nix 目标或独立契约脚本。 |
