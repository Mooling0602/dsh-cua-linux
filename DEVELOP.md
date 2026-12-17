# 开发与兼容性指南

本文面向开发者和维护者，定义本项目的开发原则、分层兼容性计划、官方接口对齐方式和验收要求。用户使用说明见 [README](README.zh.md)，当前实现与打包细节见 [CONTEXT](CONTEXT.md)，官方 Desktop 集成阻碍见 [兼容性说明](docs/compatibility.md)，测试夹具见 [测试覆盖表](tests/fixtures/README.md)。本文中的“计划”不是已实现或已验证的功能；发生冲突时，当前行为以源码、测试和版本明确的实测为准，并同步修正文档。每次设计讨论形成的新决定、排期调整、协议核查结果和被否决方案都要及时写回本文，分别标明现状、已决定但未实现、拟议方向和已验证结论，避免磁盘记录落后于讨论或把计划误当成现状。

> **当前状态更新（2026-12-17）：** 在已落地的尽力而为 Current Desktop `visual` 之上，本轮新增可选的 `saveScreenCaptureAuthorization`（**保存屏幕捕获授权**）：默认关闭；开启时由驱动向 Portal 请求持久选择，并把不透明恢复令牌存入私有 `0700` 目录下的 `0600` 文件，后续新建驱动连接复用；关闭时在 helper 启动阶段忘记本地令牌，撤销/拒绝时清除过期令牌。当前桌面视觉授权卡片补上按窗口 app ID／启动类解析的应用图标，解析不到时使用通用图标，纯展示而不建立身份。`getApp` 现可在用户授权后把未运行安装项启动到 Current Desktop 或 Virtual Screen；Current Desktop 启动在继承图形环境中以独立会话和进程组启动获准桌面条目，等待新鲜 AT-SPI 或视觉目标，超时或无法关联时清理该新进程组并撤销句柄。补充 skill 新增 `linux-app-launch`，明确优先使用 cua 启动，以及需要启动参数／无障碍开关／环境变量时经适当授权直接由 shell 启动的狭窄 Linux 例外；直接启动不返回句柄，之后必须重新发现并单独申请应用授权，不用于绕过拒绝。视觉反馈调查确认：蓝色窗口框仅用于有可信窗口 PID／几何的路径，`DesktopVisual` 没有可靠应用窗口矩形故不绘制整屏假框；指针落点／点击涟漪曾在通用化时断开，本轮已为成功派发后的 Current Desktop 视觉 `mouseMove`／`click` 重新接通基于所选输出帧与布局映射的坐标提示（仅 `indicator` 且宿主为支持 layer-shell 的 Wayland 时可见，不证明命中）。真机 Portal 持久化、真实当前桌面启动、新图标显示和指针提示显示仍需图形验收；受控 Host、离线原生契约和 Rust 单元测试所证明的范围以 [CONTEXT](CONTEXT.md) 为准。

## 目标和原则

- 目标是统一适配、广泛兼容，而不是让开发者当前的桌面恰好可用。开发机的发行版、配置、合成器、Portal 和硬件只是一组测试样本，不代表其他用户的环境。
- 优先使用社区维护的跨桌面规范与公共接口；其次按能力使用可以跨多个合成器复用的协议。仅在共同接口无法表达必要能力时，设计明确的扩展边界，不把某个合成器的私有 IPC、命令或名称分支直接塞进驱动。
- 针对特定合成器的缺口，优先向上游贡献合成器或 Portal 补丁，或由独立项目实现适配器；驱动只消费通用协议或经过设计的扩展接口。已有通用协议客户端、X11 后端及自建的私有虚拟屏属于现状，不是新增合成器专属分支的先例。
- 所有能力按实际协议、版本、配置和授权探测。库依赖、桌面名称、Portal 前端存在、编译通过或单次运行成功，都不能单独证明某项能力可用。
- 区分当前桌面的用户授权与私有虚拟屏。虚拟屏隔离显示、座席和总线，不隔离用户文件、设置或凭据。真实桌面输入会影响用户，绝不将测试流量意外回退到真实座席。
- 限制资源、处理取消和撤销、保护敏感数据、保留清晰的错误与可观测性。输入“已派发”不等于“达成预期”；副作用结果不明时不得盲目重放。

## 对齐 DSH 0.3.0-rc.3 的设计与落地现状

### 基线、范围与官方结构

**基线。** 本节依据官方 tag `dsh-v0.3.0-rc.3`、提交 `181d6850adc0aee018af2e4d66def7f42f23e3be` 的[官方 computer-use 源码](https://github.com/deepseek-ai/deepseek-harness/tree/181d6850adc0aee018af2e4d66def7f42f23e3be/packages/computer-use)。本仓库的源码布局、平台指导、rc.3 默认接缝和 provider/Cargo 元数据已经迁移，并以窄范围的 Linux 补充 skill 承载 AT-SPI 启用流程；后续补齐了绝对 `helperPath` 覆盖、仅列运行实例的 `listApps`、符合 rc.3 形状的能力权限字段，并在本项目的 TypeScript 插件层实现了原始工具和程序对象的显式 `mode`／`interaction` 契约、应用句柄保留的原地交互切换及观察失效；Rust 驱动同步恢复原始应用名、按进程生命周期的稳定运行实例标识、请求环境内的选择与身份相关切换。真实 rc.3 Host 和受控协议对端验证了授权、工具、程序桥接、切换传输与截图存储；真实图形桌面中的新切换路径尚未验收。共享层仍没有 Linux 权限判别成员、`typeText` 系统输入选项或 provider 扩展钩子；发行版 Nix 路径、安装布局和旧补丁由另一个打包项目随新布局另行适配，尚未完成。当前行为以 [CONTEXT](CONTEXT.md) 和源码为准。

官方第一方实现采用同样的分层：共享 CUA 包拥有 Host 契约和通用规则，平台 provider 包拥有平台配置、能力、提示和启动接缝，原生辅助进程执行桌面操作。三者的职责不能互相替代。

| 官方包 | 原生实现 | TypeScript 接缝 |
| --- | --- | --- |
| `@deepseek-ai/dsh-cua` | 不提供平台原生驱动 | `installCua` 统一处理应用授权、每次系统输入的批准、调用日志、截图附件准入与存储、按能力追加输入说明，并按 `offerSkill` 注册共享 skill |
| `@deepseek-ai/dsh-cua-macos` | `native/Sources/CuaNative/` 的 Swift 6／SwiftPM 辅助程序，二进制由 provider 包准备和启动 | 只准备 `helperPath`、建立每 Agent 的通道、声明能力、提供 `getGuidance(kind, systemInput)` 与权限参数；不自行注册 macOS 专属 skill |
| `@deepseek-ai/dsh-cua-windows` | `native/entry/` 的 C#／.NET Framework 4.8 辅助程序及其协议定义，按目标架构发布到包内 | 同样只做配置、原生准备与连接、生命周期、能力及提示；不自行注册 Windows 专属 skill |

`packages/experimental/computer-use-cua-driver-native` 和 `computer-use-cua-driver-mcp` 是对外部 `trycua/cua-driver` 的实验性接入，不是第一方原生驱动的实现方式；本项目的 Rust 驱动是对应本仓库 Linux provider 的原生辅助进程，不改为加载该外部驱动。共享包只声明 `platform: string` 也不等于已经为 Linux 定义了对象、输入路径或授权行为；Linux 语义仍须由本项目的 provider 和驱动真实实现。

### 已落地的源码布局

源码采用“每个插件包一个目录，原生驱动和它的 TS 接缝同包、按语言分层”的风格，不再把 Rust 工程放在仓库根、再由 TS 包跨目录引用。当前树如下；省略号表示现有实现模块按职责迁入，不是新增模块清单。

```text
src/
  cua-linux/                       Linux provider 包根目录
    package.json                   本插件包唯一的 npm 元数据
    tsconfig.json                  TS 接缝编译配置，rootDir 为本包
    index.ts                       插件导出：name、inject、Config、apply；只做注册
    guidance.ts                    Linux 平台指导，组合上游通用指导与按条件变化的平台说明
    native-runtime.ts              helperPath、通道工厂、启动和资源生命周期
    node-shims.d.ts                最小 Node 类型补充
    Cargo.toml                     Rust/Cargo 包元数据，lib 和两个 bin 的路径指向 native/
    Cargo.lock                     与上述 manifest 同目录的锁定依赖
    native/
      lib.rs
      main.rs                      dsh-cua-atspi JSONL 入口
      ui_main.rs                   dsh-cua-ui 独立入口
      desktop.rs, desktop/wlroots.rs
      session.rs, input.rs, ...
      ui/                          标签等 Rust 自有资源和实现
    locale/                        Host 插件元数据和提供方设置文案的语言文件
  <other-dsh-plugin>/              其他 DSH 插件包，各自拥有 package.json、TS 入口和按需的 locale
    package.json
    index.ts
    ...
```

`src/cua-linux` 是 Linux 原生 provider 的包根，Rust 源码只能位于它的 `native/` 下，Cargo 清单和锁位于它顶层，旧的根 Cargo 清单、旧 `src/cua-driver` 目录和旧根 `src/index.ts` 已删除。TS 接缝在同一个包根按职责拆分：`index.ts` 只保留插件声明、配置与安装调用，`guidance.ts` 与原生启动分离；后续若抽成子目录，仍在 `src/cua-linux/` 内，不能反向依赖 `native/` 的源码文件。原无障碍、发现、截图、输入、桌面后端和 UI 模块整体成为 `src/cua-linux/native/` 的下级，`dsh-cua-atspi`、`dsh-cua-ui` 两个二进制名和驱动内嵌翻译的所有权不变。

“更上层”的其他 DSH 插件包也各有一个可独立发布的源码目录，源码入口和 `package.json` 放在该目录；它们声明对 provider 或官方共享包的依赖，不把自身接缝塞进 `src/cua-linux/native/`，也不直接引用另一个包的 `.rs` 或未导出 `.ts`。本仓库当前只有 Linux provider 这个插件包；将来若增加上级组合、界面集成或 Linux 扩展适配包，才为它们建立 `src/<plugin>/`，不预造空包。`tests/` 继续区分驱动离线契约、私有图形夹具和跨包安装检查；测试不是运行时源码，不要求复制进各语言目录。打包用的 Nix 表达式不属于源码布局，仍留待打包项目修改。

对应关系是移动而非复制：原根 TS 入口的配置、注册与启动逻辑分别进入 `src/cua-linux/index.ts`、`guidance.ts` 和 `native-runtime.ts`；根 `Cargo.toml`、`Cargo.lock` 进入 `src/cua-linux/`；Rust 模块进入 `native/`；根 `package.json` 变为 `src/cua-linux/package.json`；根 `locale/` 进入 `src/cua-linux/locale/`。旧路径已删除，没有保留两套 Cargo 工程或 TS 入口。

### 技能与平台指导

rc.3 的 `CuaConfigFields` 已提供 `offerSkill`，默认 `true`。`installCua` 在 provider 运行时按该开关通过 `ctx.inject(['skills'], ...)` 注册共享的 `computer-use` skill，正文在上游 `cua/assets/computer-use.md`，注册代码是 `cua/src/skill.ts`。它要求模型在调用任何 CUA 操作前读完整个流程，内容负责尽量减少干扰、申请确认、失败处理和隐私等通用规则。这个开关、名称、正文和注册生命周期都属于上游共享包。

本项目不再维护旧的宽泛 `skills/dsh-computer-use-linux.md`，也不在仓库中复制一份改名的 `computer-use.md`；共享 `computer-use` 的名称、正文和注册生命周期仍属于上游。`src/cua-linux/skill.ts` 现注册两个窄范围补充 skill，正文均直接内联，不依赖额外资源文件：`linux-at-spi-setup` 在无障碍不可用时主动说明 AT-SPI 通常更强、自己可以在用户授权后于登录会话中诊断、检查、启用或恢复，并给出作为起点的 shell 命令、持久化效果、隐私边界与验证步骤；它明确说明 DSH 与插件框架本身不负责开启 AT-SPI，通用命令因真实发行版、会话总线或桥接环境变量而失败时，Agent 必须自行定位并解决授权范围内的问题，安装包、提权、系统配置修改及桌面／应用重启须另获明确授权；`linux-app-launch` 说明 cua 的授权启动流程及何时可作为启动例外直接由 shell 启动（如应用所需的无障碍开关、环境变量或启动参数无法由 cua 提供），强调直接启动不返回句柄、不授予 CUA 权限、不能绕过应用／Portal／系统输入拒绝，之后必须重新发现并取得新的授权。`index.ts` 只在 `offerSkill` 为 true 时通过 `ctx.inject(['skills'], ...)` 注册这两个补充 skill，provider 卸载时一并撤回；`offerSkill: false` 时上游和本项目都不注册 skill。官方共享包缺少可读 skill 时仍应停止，而不是回退到本地通用手册。

其余 Linux 专属信息位于 `src/cua-linux/guidance.ts`，其结构对齐官方 Windows 与 macOS 的 `src/guidance.ts`：导出平台说明和按运行条件生成指导的函数，由 provider 以 `getGuidance(kind, systemInput, offerSkill)` 交给共享 `installCua`。实现只组合上游导出的 `COMMON_GUIDANCE`、`PLATFORM_INPUT_NOTES` 与 `guidance` 辅助能力，不复制通用规则正文；按 `raw`／`standalone` 调整两种运行方式实际需要的说明，按 `systemInput` 是否可用选择输入限制与操作说明，并只描述当前 Linux 后端确实提供的路径。共享层随后追加目录、上限、系统输入批准及只有后端选择启用后才有的 held-input 说明，provider 不再手工拼接这些内容，也不重复添加系统输入说明。平台提示在技能可用时只负责行为与路由：Current Desktop 需要可靠元素控制时不得因 AT-SPI 不可用就静默降级到较弱的视觉路径，必须主动告知用户可授权助手在登录会话中诊断并开启，说明 DSH 与插件不负责开启，再指向 `linux-at-spi-setup` 读取作为起点的流程和排障责任。只有 `offerSkill: false`、技能未注册时，guidance 才内联同一份诊断、启用步骤作为回退；这样命令的来源归属清晰，又不丢失无技能模式的能力。

现有 Linux skill 的内容按归属迁移，不能整段复制成第二个通用手册：

| 现有内容 | 目标归属 |
| --- | --- |
| Choose a screen、Current Desktop 与 Virtual Screen 的操作环境差异、窗口与坐标限制 | Linux 平台指导，并随真实能力更新；不写成其他平台承诺 |
| Guide the user through Portal、处理批准超时／拒绝／撤销、协助启用 AT-SPI | Portal 与授权边界属于 Linux 平台指导；主动告知和作为起点的检查／启用／恢复命令、失败时的自主排障责任属于 `linux-at-spi-setup` skill，技能关闭时由 guidance 回退内联。DSH 与插件框架不开启用户会话的 AT-SPI 服务 |
| Selecting and launching、应用和窗口标识、`activate` 的实际桌面后端条件 | 原始与对象调用的方法说明及 Linux 平台指导，参数语义须与驱动能力和 Host 契约一致 |
| AT-SPI applications、Visual applications、Typing、Reading results | 共享技能已有复查、失败不换路和不盲目重放的通用规则；Linux 只补充 AT-SPI、虚拟座席、可用输入方式和坐标有效期的具体限制 |

`guidance.ts` 与 `skill.ts` 都不得提前描述尚未实现的能力，也不得把尽力而为路径写成精确保证。当前桌面视觉已提供定位、单输出截图、请求式激活和受系统输入门控的全局输入，因此必须同时说明其无归属证明、无精确前台确认、不限于所授权应用及输出布局前提；严格 AT-SPI 和虚拟屏规则另行区分。开启 AT-SPI 可能持久化并影响辅助客户端可观察的范围，因此只能先告知并取得用户授权再写入，不能把“用户曾要求操作应用”当成改动无障碍设置的许可，也不得向模型承诺 Windows／macOS 的对象级别、输入方式或权限行为。

### TypeScript 接缝与 Rust 驱动边界

TS 包只保留插件声明、Linux 配置 schema、原生路径与准备、`createChannel`、能力声明、指导生成及官方 rc.3 `CuaBackend` 生命周期回调。应用访问、授权、系统输入按次批准及截图附件存储由共享 `installCua` 管；元素、窗口、焦点、输入设备、取消和授权的最终校验由 Rust 管。TS 不实现桌面操作或授权判断，Rust 不负责注册 Host 工具或 skill。

接缝按 rc.3 `CuaBackend` 实现：`getGuidance(kind, systemInput)` 使用上述平台指导；`capabilities` 只宣告实际可执行的方法、无障碍级别、键盘范围、坐标空间和输入能力，不能用共享协议里存在某个方法就宣告支持；`permissionParameters(method, permission, locale)` 按 Linux 实际输入返回共享权限界面使用的参数。`disposeNative` 只在确有跨连接共享的原生传输时使用，不能让它代替每个 Agent 自有连接和进程的回收。`heldInputState` 与 `windowRead` 都是可选的，只有 Rust 实现并测试了对应原生方法、清理和宿主行为后才能 opt-in；当前不能靠类型可选项声称支持 held inputs。

原生连接仍是一 Agent 或一次权限查询一条私有通道，不改为全局单例驱动。渠道形状、JSONL 请求与响应、单在途请求、取消后的清理、连接失败使旧句柄失效、进程退出和资源回收，以 rc.3 `NativeClient`／`NativeChannel` 为准。rc.3 支持请求的 `prepare` 标记、原生 `prepare` 帧、`cancel`／`dispatch` 控制帧和稳定的错误码结构；Linux 只有在实现对应操作确认后才参与可选帧，其他请求必须保持官方可接受的格式。本项目为 `indicator`、`preview`、`virtualScreen` 等 Linux 专属设置保留的 `hello` 启动帧是内部版本化契约，不属于上游公开 API；其字段、字节限制和版本必须与同一发布中的 Rust 驱动一起升级，不能把旧字段假定为 rc.3 仍然接受。迁移后的默认通道已通过真实 rc.3 `NativeClient` 对 Rust helper 发出 `getCapabilities`、`permissionStatus` 并正常释放的检查；`prepare`、`windowRead`、`heldInputState` 等可选能力仍须逐个实现和 opt-in，不能仅因接口存在而宣告。

截图遵循 rc.3 分层：驱动按共享原生截图响应返回 PNG、真实像素尺寸、窗口原生边界、窗口标识和 `coordinateSpace`；模型路由的图像能力检查、附件准入与存储、程序结果中的元数据与图像块由共享 Host 完成。TS 接缝和 Rust 驱动不自行拼装模型内容块、不持有第二套附件规则，也不把 Portal 截图变成未经验证的点按授权。当前 Linux 的窗口坐标语义、Portal 权限边界和 Rust 校验仍须另行符合共享协议，版本升级不改变这些产品语义。

rc.2 的 `compat/` 安装后改写共享包文件只属于旧分发补丁，不是目标 provider 的接缝。rc.3 已提供的共享行为和新的 `NativeClient`、技能、指导及截图契约直接对齐。对于 rc.3 没有 provider 钩子的 Linux 专属请求与对象契约，本项目在自己的 TypeScript 插件层内保留已注册定义的对象身份，原地包装其可写 schema 和执行函数，并只在 Linux 对象桥接中安装新语义；共享包文件、Windows 和 macOS 的调用均不改变。这是依赖当前 rc.3 发布对象形状的版本限定适配，不是上游 API，升级共享包时必须重新验证，不能将它描述为官方已支持的参数。

**rc.3 仍未解决的共享层缺口。** 以下经 rc.3 源码核对，仍需上游共享模型或版本限定的打包扩展；显式环境和交互选择不在此列，已经由本项目的插件层实现：

- **Linux 系统权限状态与界面：** 共享 `cua/src/access.ts` 的 `systemPermissions` 仍是只含 `darwin` 和 `windows` 的封闭判别联合，`protocol.ts` 的能力结果也只有通用 `platform: string`；客户端 `PermissionPanel.tsx` 只按这两个平台选择状态卡，偏好区也只渲染共享 `ui-cua` 的固定开关，不会自动渲染提供方配置字段。Linux 的 AT-SPI／helper 权限结果没有对应判别成员和面板，未修改的 rc.3 Host 无法完整显示或验证它。rc.2 补丁曾扩展联合和面板，但该类安装后修改不是 rc.3 的正式接口；须把 Linux 平台纳入上游共享模型与客户端，或由版本限定的打包扩展交付。当前 `deepseek-harness-linux` 的 rc.3 权限页补丁扩展了状态卡，并把 `cua-linux` 配置里的 `saveScreenCaptureAuthorization` 开关挂到偏好区，通过配置表单写回提供方条目；本项目不修改共享文件。该开关的说明向用户表达允许 DeepSeek Harness 为智能体复用屏幕捕获的认证令牌，使后续视觉操作无需再次请求读取屏幕内容；底层实现仍是本驱动的 Portal 恢复令牌存储与复用。文案由本项目 [locale 资源](src/cua-linux/locale) 的 `settings.saveScreenCaptureAuthorization.title`／`description` 以中英文维护，与官方插件 locale 一致；打包补丁只保留渲染与配置接线，从插件导出资源读取文案，其他界面语言回退到英文。等共享组件提供插件贡献偏好项的能力后，再把开关组件也迁回提供方。客户端的 provider 映射也只认识两个官方平台包，Linux 按键历史可能退回 Windows 记法，这是次要的界面完整性问题。
- **当前桌面 `typeText` 的显式系统输入：** rc.3 虽让系统输入请求具备 `useSystemInput`，协议中 `typeText` 的原始定义却没有展开该选项，对象 `typeText(text)` 不接受第二参数，`cua/src/index.ts` 的 `routedInputMethods` 也不含 `typeText`。因此“每次调用显式写 `useSystemInput: true` 才允许真实桌面键盘输入”的 Linux 契约仍不能被官方共享包接收或路由；旧 `compat/type-text.mjs` 只对应 rc.2，不能原样算作 rc.3 对齐。须在上游共享协议与对象接缝加入版本化扩展，或明确改用共享层已有的显式输入路径并重新评审 Linux 语义；在此之前，虚拟屏自己的输入和无障碍 `setValue` 不受这一项阻塞，但真实桌面系统打字不能宣称为已交付。
- **Linux 操作环境选择与交互切换（已由插件层交付）：** 上游 rc.3 的 `Request`、对象 facade 与 provider 钩子仍不接受这些 Linux 专属语义；本项目不等待共享扩展，也不改共享文件。`linux-interface.ts` 在安装后原地扩展 raw `cua` 的 schema/执行，并通过 `tools.include` 捕获私有绑定、在 `cua_run_code` 注入 Linux 对象 facade；[linux-bridge.ts](src/cua-linux/linux-bridge.ts) 提供 `cua.getApp(selector, options)` 与 `app.setInteraction`。插件的公开原始契约和内部传输信封见下文。其边界是 rc.3 当前可写定义对象和程序入口，已用真实 rc.3 Host 验证；真实桌面图形验收另列。这不再是一项被共享层阻塞而未实现的功能。

上述前两项分别影响完整权限 UI、当前桌面显式系统打字。严格、可信的当前桌面视觉操作仍缺可信窗口归属、逻辑几何及可验证的捕获／句柄关联；本轮按用户确认另行交付了明确较弱、放弃这些保证的尽力而为路径，不把它计入可信能力。GNOME／KDE Wayland 的真实桌面前台和系统输入仍缺通用协议或对应后端。这些是 Linux 功能缺口，与 rc.3 共享接口缺口分别跟踪。

### 插件元数据与迁移验收

`src/cua-linux/package.json` 是唯一的 DSH provider 包元数据，目标版本与官方 rc.3 基线同步为 `0.3.0-rc.3`，仍是 `type: "module"`、`os: ["linux"]`，入口和 `locale/*.json`、`package.json` 的导出继续指向本包实际编译或安装的文件；`locale/` 同时承载中英文 Host 元数据和 `settings.saveScreenCaptureAuthorization.{title,description}` 设置文案。Cargo 包版本同标为 `0.3.0-rc.3`，`Cargo.lock` 随 manifest 移动并保持锁定。版本号只说明对齐基线，不证明所有 Linux 能力已实现。`private`、是否发布到 npm 及最终产物是否随附源码由发布策略和打包项目决定，不借升级放开发布。

依赖按 rc.3 官方 provider 的角色声明：直接使用的共享库（`@deepseek-ai/dsh-cua`、Schemastery，以及将来实际直接导入的库）放在运行时依赖，由共享 Host 注入的 Cordis 和 DSH 服务放在 `peerDependencies`，只由实际 Cargo/npm 引用决定，不能复制官方 provider 清单中未使用的包。外部仓库不直接写官方 monorepo 的 `workspace:*` 或 `workspace:~`，而应解析、锁定到与 rc.3 兼容的可取得版本；打包项目要验证宿主、共享包与 provider 使用同一份兼容的 `@deepseek-ai/dsh-cua`，而不是两份各自初始化授权和工具状态的副本。旧的自定义 `dshLinux.windowCapture` 标记不是 rc.3 官方 provider 元数据：若打包方仍消费它，应迁入打包层协议并单独记录，不能冒充共享包会读取的字段；没有消费者时删除。

迁移进度和验收：

1. **已落地：** 建立 `src/cua-linux/` 包根，移动 Cargo 清单与锁、Rust 模块、TS 接缝、locale 和包元数据；模块路径、include、编译配置和 Rust 测试目标已更新，旧入口、旧 Cargo 根和旧 skill 已删除。打包项目的 Nix 路径仍待另一个项目更新，不能用旧 Nix 成功构建当作新布局完成。
2. **已落地：** 保留 rc.3 `installCua` 按 `offerSkill` 自动注册共享 `computer-use` 的路径；本项目另由 `skill.ts` 在相同开关和生命周期下注册窄范围的补充 skill `linux-at-spi-setup` 与 `linux-app-launch`，前者负责主动告知、给出基础 shell 命令并要求 Agent 在用户授权后自行诊断和解决真实环境的 AT-SPI 启用问题，明确插件不负责开启该服务，后者说明 cua 启动与受限的直接 shell 启动例外。`guidance.ts` 在技能可用时只给行为规则与技能路由，关闭技能时才内联诊断、启用步骤和启动规范。以真实 rc.3 Host 服务验证 `offerSkill: true` 同时出现三个 skill（含共享 `computer-use`），销毁 provider 后补充 skill 都撤回，`false` 均不注册；测试同时核对主动告知文案、命令归属、自主排障与权限边界文案、启动及 shell 例外文案、`raw`／`standalone` 和系统输入开关的指导差异。
3. **已落地默认路径：** 以 rc.3 实际类型和运行时更新接缝、配置、启动参数、连接及生命周期；真实 rc.3 `NativeClient` 对 Rust helper 的默认请求与释放检查通过。未实现的 Linux 方法和可选 `heldInputState`／`windowRead`、`prepare` 保持不宣告或不启用；`permissionStatus` 的原始 helper 响应可由 NativeClient 解析，但共享 Host 的 Linux 权限模型仍有上列缺口，不能把该检查当作完整 Host 集成完成。
4. **已落地元数据与离线检查：** provider/Cargo 版本更新到 `0.3.0-rc.3`，共享库和 Host 服务按 rc.3 角色声明，移除自定义 `dshLinux` 标记；TypeScript 编译、Rust 格式／clippy／测试、原生离线契约及可装的 rc.3 seam 测试可运行。
5. **已落地行为补齐与 Linux 契约：** 原生 `getCapabilities` 的 `permissions` 只保留 rc.3 的 `accessibility` 和 `screenRecording`，顶层 `systemInput` 由 Host 按配置与运行时决定，不再混入旧 Linux 扩展的内层字段（`permissionStatus` 扩展仍保留旧字段以描述其历史形状）。`listApps` 只列可观察运行实例；`findApps` 提供原始名称和安装项；运行标识按进程生命周期合并两种交互绑定。Linux 指导对未宣告的 `show`、`drag`、`scroll`、`selectText` 给出明确限制，并说明 `activate` 仅用于当前桌面。provider 接受绝对 `helperPath` 覆盖，便于可信包装器和测试使用明确的驱动。新增 [linux-interface.ts](src/cua-linux/linux-interface.ts) 与 [linux-bridge.ts](src/cua-linux/linux-bridge.ts) 在本项目插件层提供原始及程序对象的显式 `mode`／`interaction`、`setInteraction` 和授权后分支；Rust 驱动贯通真实目标选择、原始名称与观察代次。扩展后的 [tests/host-rc3.mjs](tests/host-rc3.mjs) 在真实 rc.3 Host 的 raw 和默认 program 模式中验证参数拒绝早于原生请求、对象切换、幂等和授权后的控制传输；受控对端不替代真实桌面验收。打包清单和 Host Linux 权限集成仍待打包项目；当前桌面 `typeText` 路由及完整安装项主目录仍保持未交付，不纳入“已完成 rc.3 全面对齐”的结论。

## DSH 插件：配置、工具和协议

本节保留通用 Linux 行为与配置说明，显式环境和交互契约以[上节已落地内容](#已落地原始发现显式环境与原地交互切换)为准；当前 [插件入口](src/cua-linux/index.ts)、[Rust 驱动](src/cua-linux/native/main.rs) 和 provider 元数据已迁到 rc.3 与当前布局。共享 Host 的权限模型等仍存在上节所列 rc.3 缺口；运行时通过 `cordis_inspect` 可以查看已加载插件的实际 Config schema。配置示例是插件 Config 对象，不是可以直接粘贴到任意位置的完整 Cordis 配置文件；具体放置方式取决于发行版组合。

### 配置数据结构

下面是符合当前入口 schema 的示例，使用安全的系统输入默认策略；未列出的共享字段使用各自默认值。修改配置可能重载 provider，不要把示例当成用户授权。

```json
{
  "blockSystemInput": true,
  "requireSystemInputApproval": true,
  "agentPreset": "ptc",
  "indicator": true,
  "preview": true,
  "virtualScreen": {
    "width": 1280,
    "height": 720
  },
  "timeoutMs": 30000,
  "screenshotTimeoutMs": 30000,
  "axTimeoutMs": 3000,
  "maxAppMatches": 20,
  "maxElements": 2000,
  "maxDepth": 25
}
```

| 字段 | 现状及约束 |
| --- | --- |
| `blockSystemInput` | 可选；覆盖 profile 的系统输入偏好。两者都没有时默认阻止，`false` 也不代表已获本次授权。 |
| `requireSystemInputApproval` | 默认 `true`；明确请求系统输入时按会话请求批准。虚拟屏自己的座席不使用系统输入授权。 |
| `agentPreset` | 默认 `"ptc"`：该 preset 获得原始 `cua`，其他 Agent 获得 `cua_run_code`；`false` 全局注册原始 `cua`。实际还取决于所需运行时服务。 |
| `offerSkill` | 由 rc.3 `CuaConfigFields` 提供，默认 `true`；共享 `installCua` 自动注册 `computer-use`，本项目同时注册补充的 `linux-at-spi-setup`；设为 `false` 时两者都不注册，guidance 回退内联 AT-SPI 启用步骤。 |
| `indicator`、`preview` | 布尔值，均默认 `true`；分别控制 Linux 自有提示与虚拟屏预览，具体行为见 [维护说明](CONTEXT.md#indicators-and-previews)。 |
| `virtualScreen` | 默认 `{}`；只配置 `width`、`height`，分别默认 1280、720，均为 1–16384 的整数且乘积不得超过 4000 万像素；不提供主题、GTK 主题覆盖或自定义背景字段。 |
| `timeoutMs`、`screenshotTimeoutMs`、`axTimeoutMs` | 默认分别为 30000、30000、3000 毫秒，正整数；Portal 选窗时间包含在截图期限内，传给驱动的截图期限不超过 `timeoutMs`。 |
| `maxAppMatches`、`maxElements`、`maxDepth` | 默认分别为 20、2000、25；范围分别为 1–1000、1–10000、1–100；非空应用搜索超过上限时拒绝而非截断。 |
| `screenshotTarget` | 可省略；若设置必须同时提供 `longEdge`（1–16384）和 `maxBytes`（至少 1024），否则由模型路由决定图像目标。 |
| `allowedApps` | 默认空数组，是一次性导入旧授权的兼容字段，不应手写来绕过授权；后续授权由 DSH 管理。 |
| `helperPath`、`buildTimeoutMs`、`connectTimeoutMs`、`graceMs` | 共享执行和资源管理字段。Linux 在省略 `helperPath` 时使用包内 `../bin/dsh-cua-atspi`，显式提供时必须为绝对路径，并直接启动那个驱动；构建超时字段不参与已安装驱动的启动。不要假设任意路径包含正确版本驱动。 |
| `maxRequestBytes`、`maxResponseBytes`、`maxClipboardBytes`、`pasteReadTimeoutMs`、`dragDurationMs`、`dragSteps`、`maxClickHoldMs`、`textEventIntervalMs`、`standaloneRunCode` | 共享资源或运行时限制；配置存在不意味着 Linux 实现了对应动作，例如 `paste` 和 `drag` 当前不可用。完整范围和嵌套默认值以运行时 schema 和共享包源码为准。 |

虚拟屏不需要单独的主题或壁纸配置。它共享宿主的文件系统与用户设置，主题文件直接来自宿主路径；驱动把当前桌面的 GTK 主题环境桥接到私有会话，因为裸合成器没有 XSettings 守护进程，且私有会话总线不能代替宿主桌面的设置来源。非空的宿主 `GTK_THEME` 原样转发；否则通过宿主环境中的 `gsettings` 读取 GTK 主题名称，仅在宿主偏好深色且对应主题目录存在 `-dark` 变体时选用该变体。无法读取设置时不强制指定主题。

Qt 不复用 GTK 主题，也没有额外配置项。宿主显式设置的 Qt 主题选择变量（例如 `QT_QPA_PLATFORMTHEME`、`QT_QPA_PLATFORMTHEME_QT6` 和 `QT_STYLE_OVERRIDE`）、插件与图标路径以及 qt5ct／qt6ct 等共享配置随继承环境提供给虚拟应用；这与旧 Python 驱动依靠宿主环境与共享配置文件的做法一致。由于虚拟会话把 `XDG_CURRENT_DESKTOP` 设为 `sway`，仅在宿主没有显式指定 Qt 平台主题、依赖桌面名称自动探测时，Qt 可能不会采用宿主外观。当前没有按桌面名称猜测平台主题，也没有把任意宿主调色板转换为 Qt 调色板的桥接；需在目标桌面用 Qt 5、Qt 6 应用分别验证，确认差距后再设计不写死桌面的方案。

虚拟屏背景只用于提供透明窗口下方的纯色底层，不为用户桌面工作环境提供壁纸或外观定制。宿主外观偏好通过 Portal 的 `org.freedesktop.appearance` `color-scheme` 读取：偏好深色时使用 `#000000`，偏好浅色时使用 `#ffffff`；偏好不可读或未知时按深色使用黑色。`background`、`theme` 和 `gtkTheme` 不再是配置字段，插件不再转发它们；直接向原生驱动发送这些旧字段会被严格握手拒绝。主题渲染与背景选择的真实验收仍以图形环境中的测试记录为准，自动选择 GTK 主题的离线测试不代表真实桌面已完成验收。

Host 为每个 Agent 或权限查询创建独立驱动通道，先向 stdin 写单行内部握手 `{"type":"hello","protocol":1,"config":{...}}`，其中包含 Linux 设置和超时、响应限制；后续使用共享 `NativeClient` JSONL 请求。该握手是 Host 与驱动内部契约，不是模型应直接调用的工具，也不是稳定的第三方公共 API。

### 当前工具清单和调用方式

面向模型的工具是**一个**原始 `cua` 或 **一个** `cua_run_code`，不是每个操作各注册一个工具。`cua` 的请求结构为 `{"method":"...","params":{...}}`；`cua_run_code` 的参数是 `code`、`description` 和可选 `timeoutMs` 等，程序内使用全局 `cua` 对象。下表的“原始方法”与对象 API 是两种视图；以下仅列当前 Linux 宣告的方法，运行时仍应先调用 `getCapabilities`，而不是把宣告当作某个桌面和窗口一定可用的证明。

| 原始方法 | 主要参数 | 对象 API 与用途 |
| --- | --- | --- |
| `getCapabilities` | `{}` | `cua.getCapabilities()`：报告权限状态、方法、输入能力和会话锁定状态，不请求授权。 |
| `listApps`、`findApps` | `{}`；`{query: string \| null}` | `cua.listApps()` 只返回当前可观察的运行实例；`cua.findApps(query)` 另含可启动的已安装项，空字符串或 `null` 搜索全部，不启动。结果包含原始 `id`、`identity`、`displayName`、`isRunning`，运行项可能带 `pid`；名称不带环境或交互后缀，运行项在同一环境的同一进程内去重。 |
| `getApp`、`launchApp`、`activate` | `{selector, mode, interaction}`；`{appHandle, mode, interaction}`；`{appHandle}` | `cua.getApp(selector, { mode, interaction })` 按显式环境和交互选择并请求授权；所选环境没有运行实例而安装项可启动时，在授权后自动启动到当前桌面或虚拟屏。`app.launch({ mode, interaction })` 只支持属于该环境的待启动句柄，正常 `getApp` 流程已自动完成启动，已运行句柄不能请求额外实例；`app.activate()` 请求当前桌面前台。选项缺失或非法时在授权前拒绝，`getApp` 失败、拒绝、超时或无法关联新目标时不留可用句柄。需要无障碍开关、环境变量或额外参数时，可按 `linux-app-launch` 的授权例外直接由 shell 启动，之后重新发现并取得新句柄。 |
| `setInteraction` | `{appHandle, interaction}` | `app.setInteraction(interaction)`：仅对同一存活且身份一致的应用更改交互偏好，不启动、不更改环境、不派发动作，成功返回 `{interaction, changed}`；实际切换后旧窗口、快照和坐标失效。 |
| `listWindows` | `{appHandle}` | `app.getWindows()` 返回窗口记录；`app.getWindow(windowId)` 只在对象层选窗，不是单独的原始方法。 |
| `getState` | `{appHandle, windowId?, includeMenus?, details?, showDiff?, maxElements?, maxDepth?}` | `app/window.getAccessibilityTree(options)` 读取无障碍树。原始方法返回 `snapshotId` 和 `tree` 等；对象层保存快照并返回树。`cua.getState()` 则是对象层的运行应用摘要，二者不是同一个调用。 |
| `listActions`、`invoke` | `{appHandle, windowId?, snapshotId, elementId}` | `app/window.listActions(elementId)`、`invoke(elementId)`；元素 ID 只能来自最新成功快照。 |
| `getActionSchema`、`performAction`、`setValue` | `{action}`；快照参数加 `{action, argument?}`；快照参数加 `{value}` | `getActionSchema(action)` 描述参数；`performAction(elementId, action, argument?)`、`setValue(elementId, value)` 操作已观察的元素。具体动作以当前元素和驱动为准。 |
| `screenshot` | `{appHandle, windowId}` | `window.getScreenshot()`；当前桌面须先告知用户应用、准确窗口标题及用途，由用户操作 Portal 选窗；窗口截图不授权真实桌面的坐标指针。 |
| `click`、`mouseMove` | 窗口、元素快照或窗口内 `x,y`；可选 `relative`、输入选项；`click` 可选 `mouseButton`、`clickCount`、`modifiers`、`holdMs` | `window.click(target, options?)`、`window.mouseMove(target, options?)`；坐标默认是最新截图像素，`relative: true` 为 0–999 整数比例。当前真实桌面坐标指针不可用，虚拟屏可用。 |
| `toggleMouse` | `{appHandle, windowId, mouseButton, direction, useSystemInput?}` | `window.toggleMouse(button, 'down' \| 'up', options?)`；`up` 用于释放已按下按钮。 |
| `typeText`、`pressKey`、`sendKeyEvent` | `{appHandle, windowId?, text}`；`{appHandle, windowId?, key, modifiers?, useSystemInput?}`；`{appHandle, windowId?, key, direction, useSystemInput?}` | `app/window.typeText(text)`、`pressKey(key, modifiers?, options?)`、`sendKeyEvent(key, direction, options?)`；当前桌面 AT-SPI 键盘按严格前台检查；当前桌面视觉的 `pressKey`／`sendKeyEvent` 在显式 `useSystemInput: true` 下走全局 `uinput`，不声称限定到定位应用。rc.3 共享 schema／对象 API 仍无 `typeText` 选项，当前桌面系统打字继续不可交付；虚拟屏可输入 Unicode。 |

`show`、`selectText`、`paste`、`scroll`、`drag` 虽在共享协议中存在，但当前 Linux 方法列表未宣告，不可按支持使用。所有支持系统输入的调用必须按实际 provider 和授权策略选择输入路径；任何 `dispatched` 结果都需要重新观察。应用、窗口和快照标识是不透明的，不能跨驱动生命周期复用。

原始工具只读发现示例：

```json
{"method":"findApps","params":{"query":"Editor"}}
```

程序工具示例：下面是 `cua_run_code` 的 `code`，仅发现，不启动或触发 Portal；实际返回的 `id`、`identity` 和窗口 ID 必须从本次结果取得，不能照抄占位符。

```ts
const caps = await cua.getCapabilities()
const apps = await cua.findApps('Editor')
inspect(caps, apps)
```

用户确认目标后，按返回的 `id` 以及明确选择的 `mode`、`interaction` 选取：`const app = await cua.getApp(selectedId, { mode: 'current', interaction: 'at-spi' })`；若同一环境有多个匹配实例，依据身份消歧，不能靠相同名称猜测。若所选环境中没有匹配实例且找到未运行的安装项，应用授权成功后会按所选交互在当前桌面或虚拟屏启动；其他情况依照下文的环境不匹配、歧义或交互不可用错误处理。接着 `await app.getWindows()`，再以返回的 `windowId` 调用 `await app.getWindow(windowId)` 并读取树或经授权截图。当前桌面视觉图标仅用于展示，不能作为身份或授权依据。对已有应用需要另一种交互时调用 `await app.setInteraction('visual')`，成功切换后重新读取窗口与观察；它不派发操作，也不会自动改变当前桌面的不适配能力。

### 已落地：原始发现、显式环境与原地交互切换

Linux 的[应用发现代码](src/cua-linux/native/apps.rs)返回原始应用名，不把“当前桌面／虚拟屏／视觉”拼入 `name`、`displayName` 或授权记录。`listApps` 对严格 AT-SPI／虚拟屏视觉实例按环境与进程只列一次并合并其绑定；此外为当前桌面视觉列出新鲜窗口定位项，其名称是原始标题（无标题时用 app ID），`id` 仅由 `(app_id, title)` 派生，不携带 PID、启动时间、几何、工作区或持久窗口身份。严格运行实例标识仍由环境、PID、进程启动滴答和可执行路径派生，不能与当前视觉定位项混用。`findApps` 同时列出已安装项和匹配的当前视觉定位项，并补上未由相同可执行文件或名称代表的已安装项；待启动项为 `isRunning: false`、`identity: null`。它仍不是“安装项为主、每项实时运行状态”的完整目录。

**公开原始契约（`cua`）：** Linux 的 `getApp` 与 `launchApp` 在原始 `params` 中严格必填 `mode` 与 `interaction`；`mode` 为 `current` 或 `virtual`，`interaction` 为 `at-spi` 或 `visual`。`setInteraction` 接受 `{ appHandle, interaction }`，成功结果只有 `{ interaction, changed }`。缺失、非法、多余字段由[插件层](src/cua-linux/linux-interface.ts)在应用授权、启动和任何原生动作之前拒绝，不用默认值猜测。

```json
{"method":"getApp","params":{"selector":"<selectedId>","mode":"virtual","interaction":"at-spi"}}
```

```json
{"method":"launchApp","params":{"appHandle":"<appHandle>","mode":"virtual","interaction":"visual"}}
```

```json
{"method":"setInteraction","params":{"appHandle":"<appHandle>","interaction":"visual"}}
```

**公开对象 API（`cua_run_code`）：** `cua.getApp(selector, { mode, interaction })` 验证并传递两个显式选项，返回保留普通方法的同一个应用包装对象。`app.setInteraction(interaction)` 与 `app.launch({ mode, interaction })` 均要求相应字段；`app.launch` 在 Linux 只接受属于请求环境的待启动应用句柄（当前桌面或虚拟屏，两种交互均支持），对已经运行的句柄请求新实例返回 `UNSUPPORTED_OPERATION`，不会重启或替换原对象。普通 `getApp` 选择未运行安装项时，rc.3 Host 在授权后自动调用 `launchApp`，因此通常直接返回已启动实例；当前桌面启动以独立进程组运行获准桌面条目，返回后目标句柄已绑定新的严格 AT-SPI 或尽力而为视觉目标。应用对象在成功切换后继续有效，但旧窗口对象、元素 ID、快照、截图像素和比例坐标全部失效；需要重新 `app.getWindows()` 和观察，切回旧交互也不复活旧观察。需要 cua 无法提供的启动参数或无障碍环境时，可按 `linux-app-launch` 的授权例外直接由 shell 启动；它不返回应用句柄，之后必须重新发现并取得新的授权。

**环境与交互语义：** `current` 表示用户当前图形环境，`virtual` 表示本项目私有合成器；`at-spi` 要求可验证的无障碍应用对象。虚拟屏的 `visual` 要求可验证的进程与窗口；当前桌面 `visual` 则明确是尽力而为的标题／app ID 定位与整输出观察：由受支持的 X11 EWMH 或 wlroots foreign-toplevel 后端列出新鲜窗口，选中后只保存定位提示，不建立进程或窗口归属；授权卡片的图标只按桌面条目 id 或 `StartupWMClass` 解析并做展示，不建立身份。二者独立，不从应用名、显示标签或 `isRunning` 推断。未运行安装项可在当前桌面或虚拟屏按所选交互启动：当前桌面 `at-spi` 要求无障碍注册表可用，并等待新进程组中的严格 AT-SPI 应用；当前桌面 `visual` 等待新窗口，X11 可按窗口 PID 归属新进程组，wlroots 无 PID 时只能按桌面条目／app ID 别名做尽力而为关联；虚拟屏启动后返回私有屏的严格视觉或无障碍目标。启动超时（25 秒）、进程提前退出、目标歧义或无法关联时清理新进程组并撤销句柄，不授予可操作目标；其余匹配情况按 `APP_MODE_MISMATCH`、`INTERACTION_UNAVAILABLE`、`AMBIGUOUS_APP` 或 `APP_NOT_FOUND` 返回。

**原地切换：** [world.rs](src/cua-linux/native/world.rs) 将交互偏好和单调观察代次保存在 `Application` 上。[apps.rs](src/cua-linux/native/apps.rs) 的 `set_interaction` 对严格 AT-SPI／虚拟屏视觉目标先验证原实例仍存活且身份一致：AT-SPI 用私有总线 peer 到 PID／可执行文件关联，虚拟视觉用 `/proc/<pid>/stat` 启动滴答和可执行文件；目标交互还必须能与该进程唯一对应。成功时保留句柄、更换目标并递增观察代次，清除快照与帧；旧窗口 ID 含代次，不能在新旧严格交互间复活，失败不修改原偏好。只有虚拟屏具备两种可验证绑定。当前桌面视觉目标 `Target::DesktopVisual` 没有进程身份，两个方向的原地切换均返回 `INTERACTION_UNAVAILABLE` 且句柄不变；重复 `visual` 只返回 `changed: false` 而不做存活检查。需要另一交互时重新显式 `getApp`。

**授权与传输：** 插件层没有共享 API 可扩展，所以保留官方已注册 `cua` 的同一对象身份，克隆并扩展模型可见 schema，包装其 `execute`；程序模式在 `tools.include` 时捕获官方私有的 `PtcToolRegistry`，包装其中 `cua` 绑定并在 `cua_run_code` 代码前幂等注入只作用于全局 `cua` 的 Linux facade。Linux provider 卸载时撤销该 include 包装。共享包源码、Windows 与 macOS 提供者均不修改；它依赖当前 rc.3 声明对象可写及内部包含时序，属于版本限定的发布适配，而非上游正式 hook。由于共享 `Request` 和对象 facade 的严格解析先于驱动，原始插件的合法字段被编码为版本化内部信封：`getApp` 经允许的 `selector` 字符串携带选项；`setInteraction` 和待启动配置通过带内部标记的 `listActions` `elementId` 携带控制指令。驱动 [contract.rs](src/cua-linux/native/contract.rs) 与 [main.rs](src/cua-linux/native/main.rs) 解码这类请求，校验控制载荷中的句柄与请求句柄一致；控制请求仍经过共享 `access.run` 对已选句柄及撤销状态的检查。该信封是插件与驱动的内部协议，不是上游公开 API。

**证据与尚未覆盖：** [tests/host-rc3.mjs](tests/host-rc3.mjs) 以真实 rc.3 Host、默认程序模式及受控协议对端验证 raw schema、缺失／非法／多余选项的拒绝早于原生请求、程序内 `cua.getApp` 新签名、`app.setInteraction` 严格路径正反向切换和幂等结果、旧普通对象方法保持可用、虚拟屏和当前桌面待启动项的授权后自动启动（含当前视觉图标透传）、对已运行句柄的显式启动拒绝及控制传输。[tests/native-contract.mjs](tests/native-contract.mjs) 验证真实 Rust 驱动收到的显式信封、当前桌面与虚拟屏待启动项选择及当前视觉待启动图标，不启动安装项。[tests/seam.mjs](tests/seam.mjs) 验证 `offerSkill` 注册共享 `computer-use` 与 `linux-at-spi-setup`、`linux-app-launch` 并在卸载时撤回。Rust 单元测试覆盖严格切换代次、失败不改偏好、当前视觉定位与作用域窗口 ID、Portal 输出流解析、恢复令牌文件的 `0600`/`0700` 权限与往返、非法内容和符号链接拒绝、默认不持久化、终止令牌保存；桌面图标按 app ID 解析与通用回退；当前待启动环境匹配；分离进程组启动与清理；以及输出截图/帧换算、布局归一化、输入门控及请求式激活候选选择。真实图形环境仍须验收 Portal 监视器帧与新进程复用恢复令牌、GStreamer 管线、真实当前桌面启动到两种交互、实际应用图标展示、全局指针取整和点击命中、多输出混合缩放、完整 X11 EWMH、GNOME／KDE、撤销后重连及虚拟屏真实双交互切换；受控对端和 headless 夹具不能替代这些验收。

## 开发环境与用户环境

| 环境 | 作用 | 不能据此宣称 |
| --- | --- | --- |
| 开发机的当前桌面 | 排查该机器上的问题；先获得用户对真实屏幕、输入及操作范围的明确许可 | 代表一般 Linux 桌面，或其他合成器、版本、发行版的行为 |
| 假设备、模拟 D-Bus、私有 headless 合成器 | 可重复验证协议、状态机、错误、取消和清理；分别使用独立运行目录、显示连接及总线 | 真实 Portal 授权、真实用户桌面、内核设备派发或物理多显示器已通过；headless 本身不隔离 `/dev/uinput` |
| 带图形桌面的虚拟机 | 在可恢复快照和可丢弃数据中覆盖不同发行版、桌面、Portal 及显示设置 | 替代所有真实硬件、GPU、显示器或每个发行版的验证 |
| 用户生产环境 | 最终使用环境；仅在用户明确同意且说明风险后进行针对性复测 | 能把该用户的结果推广到未经验证的组合 |

缺少本机图形测试环境时，先完成实现、契约与隔离测试，再请用户在带完整图形桌面的虚拟机内操作；Agent 提供安装、测试步骤与结果记录指导，不替用户操作虚拟机。不要为凑一个通过结果而把驱动绑定到本机合成器，也不要用纯 QEMU 用户态编译、容器或 headless 会话冒充完整图形桌面验收。

每次记录项目提交与构建、DSH 和插件版本、CPU 架构、发行版、显示协议、桌面和合成器版本、相关底层库与 Portal 前后端版本及配置、应用类型、显示器数量和缩放；注明测试类型、命令或人工步骤、实际结果、失败和未测项。不要把屏幕内容、输入文本、授权令牌或用户隐私写入公开日志。

## 从显示协议到合成器的实施路线

开发按以下层次推进；上层先查规范与实际能力，下层差异单独记录，不能根据某一层的存在推断整条链路可用。

| 层次 | 共同接口与当前方向 | 接入和验收重点 |
| --- | --- | --- |
| 显示协议：Wayland | 优先研究 [XDG Desktop Portal ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)、[RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html)、PipeWire、AT-SPI 与适用的 [Wayland 协议](https://wayland.app/protocols/)；Portal 是前端与桌面后端的组合 | 探测实际接口、版本、源类型、设备类型和授权；截图、输入、窗口发现及焦点是不同能力，分别验证。RemoteDesktop 的 EIS 与 D-Bus Notify 是可选输入路径，具体以前端和后端实际支持为准 |
| 显示协议：X11 | 以 X11、[EWMH](https://specifications.freedesktop.org/wm-spec/latest/) 和 AT-SPI 为基础，单独处理完整 X11 会话 | 窗口管理器可能只实现规范的一部分；XWayland 不是完整 X11 桌面，不得将 X11 全局状态当成宿主 Wayland 权威 |
| 共享底层库和跨合成器协议 | 部分合成器使用 [wlroots](https://gitlab.freedesktop.org/wlroots/wlroots/) 或实现相同协议；可通过一个协议客户端服务多个实际通告兼容接口的合成器 | wlroots 是合成器库，不是客户端可调用的通用桌面服务；同一库不保证启用同一功能，非 wlroots 合成器也可能实现相同协议。按运行时协议及版本探测，不按库名猜测 |
| 合成器与桌面后端 | 调研具体版本的协议、Portal 实现和发行版默认配置；将缺口作为上游补丁或独立适配器工作 | 对每个组合给出可复现证据。通用接口不可用时报告受限能力，不以开发机合成器专有功能替代其他环境 |

例如，现有 [wlroots foreign-toplevel 客户端](src/cua-linux/native/desktop/wlroots.rs) 面向的是 [wlr-foreign-toplevel-management 协议](https://wayland.app/protocols/wlr-foreign-toplevel-management-unstable-v1)，不是所有 Wayland 桌面的通用窗口 API。该协议提供标题、应用 ID、状态及激活请求等，但不提供窗口 PID 或全局位置；激活请求也不保证一定成功。此路径当前仅在私有 headless Umbriel 夹具中验证过，不能据此标记所有 wlroots 合成器已支持。

### 本轮范围与已核对的 wlroots／Umbriel 协议事实

当前 PR 以基于 [wlroots 合成库](https://gitlab.freedesktop.org/wlroots/wlroots/)构建的合成器实现完整视觉路径为首要目标；GNOME、KDE 等其他桌面实现不属于这一轮的交付前置，相关矩阵继续保留为后续工作。扩大范围时仍按协议探测，不能仅因使用了同一个合成库就假定功能存在。

**覆盖范围澄清（2026-12-16 讨论）：** 不能把“适配了 wlroots 库或其某个扩展”理解为“自动支持所有使用 wlroots 的合成器”。wlroots 是提供对象、协议实现和扩展点的合成器框架，不是客户端可见的统一桌面规范；合成器决定通告哪些全局协议及版本、如何管理窗口与布局、是否启用捕获或输入后端，以及如何校验请求。标准 Wayland 协议客户端可以复用于多个实际通告相同接口的合成器，wlroots 的公共实现也能减少重复代码，但受控归属、几何和策略仍须各合成器主动接入。因此本项目先以一个合成器实现打通路径，再按实际通告和实现逐项验证其他合成器；非 wlroots 合成器若实现同一协议同样可以支持。

2026-12-16 在本机取得并核对了运行中 Wayland 注册表、Umbriel 1.0.0 源码及其 wlroots 0.20.2 基线。以下是带版本边界的现状，不是对其他基于 wlroots 的合成器的承诺：

- **窗口身份和状态：** Umbriel 已通告并维护 `wlr_foreign_toplevel_manager_v1` v3 与 `ext_foreign_toplevel_list_v1`。前者提供标题、app ID、激活／最小化／全屏等状态及激活等请求；后者提供独立句柄、标题、app ID 和随机 identifier。两者都不含可信进程归属、窗口全局逻辑几何或可互相配对的标识。
- **逐窗画面和输出：** wlroots 0.20.2 提供 `ext_image_capture_source_v1` 的顶层源、`ext_foreign_toplevel_image_capture_source_manager_v1` 和 `ext_image_copy_capture_manager_v1`；Umbriel 已注册这些全局接口，为顶层句柄创建独立捕获源并处理逐窗捕获，同时保留 `wlr_screencopy_manager_v1` 和输出捕获源。驱动目前只实现 Portal 当前桌面截图，尚未实现这些原生捕获客户端。
- **输入：** 运行中的 Umbriel 通告 `zwlr_virtual_pointer_manager_v1` v2 和 `zwp_virtual_keyboard_manager_v1`，并将虚拟指针接入与物理指针相同的悬停、聚焦、约束及抓取流程。驱动已有这些客户端，但目前只连接私有虚拟屏座席，尚未为当前桌面建立经 DSH 批准的独立注入路径。原生逐窗捕获和虚拟输入本身都不是本轮缺失的协议。
- **Portal：** Umbriel Portal 缺少 RemoteDesktop 注入不会阻塞上述 wlroots 原生路径；InputCapture 仍是输入接收能力，不是本机注入接口。Portal 继续作为没有这些原生协议时的通用后备及独立能力，不要求 wlroots 路径逐次经过 Portal 选窗。

**已决定的授权边界：** 对启用的 wlroots 原生捕获路径，DSH 中对应用的选择授权同时覆盖读取和截图，不再要求每次截图弹 Portal 选窗；系统指针、按钮和键盘仍与系统输入批准分开，每次请求按当次批准执行。撤销或拒绝 DSH 授权后，驱动不得再用其他方式完成同一操作。协议本身不认证调用者，其他 Wayland 客户端也可能直接使用这些接口；该保证只约束本项目驱动遵守 DSH 决定，不能描述成合成器替用户授权。

**仍需协议或上游补齐的三类信息：**

| 缺口 | 仅靠现有协议结果 | 可行路线与取舍 |
| --- | --- | --- |
| 窗口到进程的可信归属 | app ID、标题由客户端提供；两套顶层协议均无 PID。PID 本身还可能复用。Umbriel 的内部 IPC 已有 PID，wlroots 服务端也接触客户端连接凭据，但未形成公开接口。 | 由合成器在可信扩展中报告经过校验的进程凭证，并核对启动时间等稳定信息；访问应限制给受认可客户端。Native Wayland 可用连接凭据；XWayland 共用连接，需由 X server 侧解析具体 X11 客户端，自报的 `_NET_WM_PID` 不足以充当安全身份。另一种产品选择是让用户直接授权具体窗口，不再把应用授权当成窗口归属证明，但现有 `getApp` 契约和启动后验证仍需要进程归属。扫描 `/proc`、标题匹配或 AT-SPI 提示只能辅助，不能作为授权依据。 |
| 窗口位置及截图像素到指针坐标的映射 | 逐窗捕获只给出缓冲区尺寸、变换、损伤和呈现时间；`output_enter`／`set_rectangle` 不是窗口位置；`xdg-output` 只描述输出布局。合法窗口操作仍无法据此算出一个确定的全局指针坐标。 | 由合成器发布应用内容在桌面逻辑布局中的矩形及变化通知，并约定分数缩放、旋转、服务端装饰和效果下缓冲区到逻辑坐标的映射。wlroots 可提供发布接口，最终几何由合成器布局决定。让合成器按窗口接受目标坐标输入可避免暴露几何，但需重做抓取、拖动、约束和弹窗交互，工程与设计风险更高。模板匹配、移动探测指针或 AT-SPI 范围都不是通用依据。 |
| ext 捕获句柄与 wlr 状态／控制句柄的关联 | Umbriel 内部为同一个窗口创建两套对象，但导出的句柄没有可验证的对应字段；标题和创建顺序不是标识。 | 建议本轮优先把 wlroots 顶层句柄作为驱动唯一标识，由合成器的受控扩展增加用该句柄创建标准捕获源的入口，并在同一扩展提供进程凭证和逻辑几何；Umbriel 已有内部对象和几何数据，负责实现服务端，不需要先改 wlroots 核心库。长期也可把状态、操作、归属和几何补到 ext 句柄，减少对 wlroots 专属协议的依赖，但标准协调和改动更大。只补一个跨协议关联标识虽较小，驱动仍需维护两套句柄生命周期。按标题、app ID 或截图相似度配对不可靠。 |

上述扩展尚未定义或实现；驱动不能先按猜测接通需要这些信息的视觉点击。当前桌面启动本身也不是协议问题：它仍缺 Host 与驱动侧的授权后启动、新进程验证、单实例转发处理和退出清理，并且新窗口归属要等可信进程信息才能验证。Umbriel 私有 IPC 已经提供 PID、位置和更新订阅，可由独立下游适配器快速验证授权及点击流程，但依赖私有 JSON，不是通用 wlroots 能力，不并入驱动核心或当作本轮协议已经完成。

**实现层位置（2026-12-16 讨论澄清）：** “合成器提供”不等于“先改 wlroots 库”。wlroots 是合成器框架；Umbriel 已使用它的公共 API 自行导出 `umbriel-capture-scale-v1` 并处理逐窗捕获源请求，也持有窗口到两套顶层句柄的对应、布局与呈现几何和原生 Wayland 连接上的凭据。因此，先做原生 Wayland 窗口时，受控协议、可信元数据发布以及以选定窗口创建标准捕获源均可在 Umbriel 侧实现，无须修改 wlroots 核心；进程归属仍须超出单次 PID 查询，绑定启动时间或生命周期凭据并明确应用身份语义。需要 wlroots 侧改动或不同实现的情况主要是：XWayland 窗口共用连接，现有 `wlr_xwayland_surface.pid` 来自客户端可伪造的 `_NET_WM_PID`，须由 X server 侧解析真实客户端归属，可能涉及 xwm 或 wlroots 之外的能力；若要求捕获帧与当帧几何严格原子绑定，当前标准捕获接口只提供变换和呈现时间，须扩展或替换 wlroots 的捕获实现，而非只在旁边另发几何；若还要其他基于 wlroots 的合成器通用支持，仍需把接口标准化并由各合成器提供自身布局与归属，单靠 wlroots 库不会自动获得这些数据。

**隔离原型实测（2026-12-16，仅 Umbriel 1.0.0／wlroots 0.20.2 的私有 headless 会话）：** [测试原型](tests/umbriel_ipc_private.rs)及其[夹具说明](tests/fixtures/README.md)已跑通下列链路；实现只在测试树中，不是驱动功能：

- 私有 runtime、D-Bus、显示连接和总线启动一个输出 1280×720 的 headless Umbriel，两个确定性 Wayland 探针实际被 tile 为 360×700。IPC 报告 pid、title、app_id、ext identifier、全局 x/y 和宽高；逐窗 ext 捕获返回的标题、app_id、identifier、尺寸与 IPC 一致，抓出的 RGBA 四角色块和背景全部符合客户端提交的图案。原生捕获并不等价于输出截图：每个窗口只拿到自己的内容。
- 原型 grant 绑定 PID 与 `/proc/<pid>/stat` 启动时间，只准捕获该进程的匹配 ext 窗口。未授权和跨应用使用 grant 均被拒绝。真实虚拟指针按 IPC 全局几何加客户端本地坐标输入：几何 `(274,10)` 的 alpha 在本地 `(120,350)` 收到点击，几何 `(646,10)` 的 beta 在本地 `(180,233)` 收到；两张后续捕获都在相同本地位置出现探针的品红标记。第三窗触发重新布局后，beta 的全局 x 从 646 移到 460；旧捕获证明被拒绝，重新捕获后本地 `(180,350)` 再准确送达并产生标记。这验证了“全局窗口位置 + 捕获/指针本地坐标”的算术在此单输出、scale 1、Normal 配置成立，不能外推到变换或分数缩放。
- 授权门控按建模的决策工作：未批准的点击不连接虚拟输入，拒绝撤销后即便携带一次批准也不产生效果；每次成功操作需要单独的一次批准并只创建一个短生命周期 Seat，释放按钮后销毁虚拟设备；撤销 alpha 不撤销 beta。grant 和 `ApprovedOnce` 是测试内直接模拟的 DSH 决策，尚未验证真实 Host 的批准界面、持久化、竞态或会话转发，也不能把该测试当作 `getApp`/系统输入端到端完成。
- 发现两项必须进入正式契约的事实：Umbriel 1.0.0 默认 `general.show_cheatsheet=true`，启动提示层会吞掉第一次未绑定点击（夹具显式关闭后动作才送达），所以“已经发出输入”不等于客户端已经收到；窗口映射动画期间 IPC 可短暂报告中间几何（例如 alpha 高度 240、随后 700），ext 捕获与 IPC 不一致时应拒绝证明，夹具等待连续稳定后才操作。生产路径还需处理遮挡、覆盖层、焦点和动画，而非只依赖一次查询。
- 此原型使用私有 IPC 作为可信元数据入口，并用现有标准 ext／wlr 客户端验证捕获和输入，不依赖 Umbriel Portal、PipeWire 或 InputCapture。它证明适配器路线可快速暴露真实坐标、权限顺序和清理问题，但没有实现通用扩展，也没有在项目驱动中增加名称分支，不能替代上游归属与几何契约。点击前复核一次 IPC 与随后注入仍是两个操作，不是合成器原子校验，未覆盖复核后立即移动或关闭的竞态。

**通用驱动代码的推进边界（2026-12-16 讨论建议，尚未据此改动驱动）：** 可以继续开发不依赖私有 IPC、也不假装已经补齐缺失元数据的通用驱动代码，但不能据此把通用 wlroots 当前桌面视觉捕获或点击作为可用能力接入产品。可先行的工作包括：把目标证据、捕获证明与坐标有效期做成不绑定具体合成器的驱动内部约束，沿用按次批准先于设备连接、拒绝或撤销不换路、旧证明不得重放等规则；在现有通用应用发现、进程身份的启动时间校验和输入授权路径上补强实现与测试。若为后续扩展先写标准协议客户端，只能作为受能力探测控制的内部实现，未获可信归属和几何前不得开放工具调用。

正式启用前仍需满足三项门槛：合成器通过受控接口给出可核验的窗口到进程归属、窗口逻辑几何到捕获及指针坐标的映射（含缩放、旋转和效果），以及窗口句柄与捕获源的可验证关联；驱动须在每次读取或注入前校验当前授权、目标与证据有效期。即使这些静态信息齐全，点击前校验与注入之间仍可能发生移动或关闭，必须另行决定由合成器原子路由目标输入，或明确接受并测试该竞态窗口；启动动画、遮挡、焦点和提示层也不能以几何稳定作为充分条件。Host 与驱动的授权后启动、应用选择授权和撤销语义须同步完成，不能只改 Rust 后端。私有 IPC 适配器继续留在隔离测试中，不作为通用驱动后端或名称分支并入核心。

### 桌面实现与验证矩阵

下表是明确的调研和验收队列，不是兼容性承诺。不同版本、发行版、Portal 路由与配置都可能改变结果；更新表格时应附版本、来源及可复现测试记录。本轮先完成 wlroots 系中已验证的路径，其余行是后续范围，不阻塞本轮。

| 目标 | 上游实现线索 | 本项目现状及下一步 |
| --- | --- | --- |
| GNOME / Mutter，Wayland | [GNOME Portal 后端](https://github.com/GNOME/xdg-desktop-portal-gnome) 使用 GNOME 基础设施 | 未完成真实桌面验收；在图形 VM 中分别测试 AT-SPI、Portal 选源、RemoteDesktop 可用性、授权与输入，不假定 wlr 协议存在 |
| KDE Plasma / KWin，Wayland | [KDE Portal 后端](https://github.com/KDE/xdg-desktop-portal-kde) 面向 Qt/KDE 环境 | 未完成真实桌面验收；与 GNOME 分开测试相同能力，并记录不同版本和 Portal 路由 |
| Sway 等 wlroots 合成器，Wayland | [xdg-desktop-portal-wlr](https://github.com/emersion/xdg-desktop-portal-wlr) 的上游说明列出 Screenshot 和 ScreenCast，不应假设其提供 RemoteDesktop | 私有 Sway 用于本项目虚拟屏和部分夹具；图形桌面中的协议通告、Portal、输入与多屏仍须逐项验证 |
| niri，Wayland | [niri 屏幕共享文档](https://niri-wm.github.io/niri/Screencasting.html) 描述通过 GNOME Portal 和 PipeWire 共享显示器或窗口 | 尚未完成真实桌面验收；逐项探测实际路由、窗口关联、焦点和输入，不能从共享成功推断其他能力 |
| Hyprland，Wayland | [Hyprland Portal 文档](https://wiki.hypr.land/Hypr-Ecosystem/xdg-desktop-portal-hyprland/) 描述屏幕共享等能力及与其他 Portal 后端的组合 | 尚未完成真实桌面验收；按版本实测协议、Portal 路由、焦点和输入，不能仅因后端已启动就认定支持 RemoteDesktop |
| Umbriel，Wayland | 本机使用的合成器只是具体样本；[Umbriel Portal 项目](https://github.com/noctalia-dev/xdg-desktop-portal-umbriel) 具有自己的实现范围 | 有私有 headless 焦点夹具；之前对 1.0.0 的本机调查发现其 Portal 未提供 RemoteDesktop 后端。此结果只适用于当时的版本和配置，不作为通用设计依据 |
| 完整 X11 桌面 | 窗口管理器通过 X11 / EWMH 提供能力 | 当前有 EWMH 后端，但真实 X11 焦点、输入与多输出仍待图形环境验证 |

### 分层与各环境的落地事项

本节是工程任务分配，不代表计划中的接口已经存在。驱动只加入跨环境可复用的协议客户端和能力检查；合成器专属的代码、特权策略和 Portal 后端属于各自上游或独立下游项目。某一项无法安全实现时可以单独不支持，而不是为了矩阵标绿而降低授权或目标校验。

#### X11：完整 X11 会话

- **驱动内：** 沿用并测试 X11/EWMH 的窗口枚举、活动窗口判断和激活请求；通过 AT-SPI 观察和操作控件。为当前桌面启动增加明确目标、进程身份与单实例路由校验；对窗口消失、多个活动候选、窗口管理器未实现所需 EWMH 属性及显示连接断开返回明确错误。
- **上游或发行版：** 窗口管理器负责符合其支持的 EWMH 语义；Portal 后端和发行版负责截图选源及部署配置。确实需要窗口管理器专有扩展时，在其上游或独立适配器实现，不在驱动按 WM 名称分支。
- **验收：** 用户在完整 X11 图形 VM 中分别验证 GTK/Qt、无树应用、多个同名窗口、激活竞态、截图授权和取消、多显示器及缩放；XWayland 应另记，不能算完整 X11 会话通过。当前系统键盘的 `/dev/uinput` 路径需单独验证设备权限和前台检查，不能由 EWMH 本身推导出安全的全局指针能力。

#### Wayland：跨桌面通用路径

- **驱动内：** 将应用发现、AT-SPI、Portal 前端与 PipeWire 作为独立能力，分别处理会话创建、用户选源、响应、撤销、超时、流关闭和进程清理；评估标准 RemoteDesktop 与 ScreenCast 联合授权后的设备类型、EIS 或 Notify 事件路径。只在协议明确支持且授权有效时派发输入；把图像、输出身份、缩放、变换和输入坐标映射作为同一会话契约验证。现有窗口 Portal 截图不能证明所选窗口归属，也不能据此打开真实坐标点击。
- **上游或发行版：** 合成器与桌面 Portal 后端负责公开受控的窗口/显示源及授权后注入；发行版负责前后端匹配和路由。缺少能力时先向相应项目提交标准接口支持；若标准本身缺少必要语义，先上游讨论扩展，再考虑独立适配器，而不是在驱动直接调用私有 IPC。
- **验收：** 分别记录窗口/显示器源、Portal 前后端与版本、设备类型、同会话映射、授权拒绝/撤销、流重选/关闭、遮挡、锁屏、多屏与分数缩放；视觉输入和目标归属不能由截图成功代替。当前无可靠桌面级视觉输入时明确保持不支持。

#### wlroots 系及实现相同协议的合成器

- **驱动内：** 维护现有 [foreign-toplevel 协议客户端](src/cua-linux/native/desktop/wlroots.rs)，按全局对象、协议版本和座席探测。保持 app ID、标题与 AT-SPI 的严格关联和歧义失败；单一 wlr 句柄不能提供进程归属或几何，不能凭它单独支撑真实桌面视觉命中。先在私有虚拟屏和经过明确选择、已有可靠目标验证的路径实现新交互契约；新增现行捕获、虚拟输入与窗口信息能力均须分别宣告和失败关闭。私有虚拟屏的 Sway／Umbriel、私有总线和虚拟座席继续作为独立沙箱路径，不与真实桌面系统座席混用。
- **上游扩展：** 对于现有协议没有的可信窗口归属、逻辑几何和句柄关联，按上节的建议在 wlroots 设计明确、版本化、限制访问的扩展接口，并由 Umbriel 或其他目标合成器接入；使用标准协议能够表达的部分优先向上游贡献。扩展是可选能力，合成器升级库或通告管理器都不代表已经实现它。`xdg-desktop-portal-wlr` 的 [README](https://github.com/emersion/xdg-desktop-portal-wlr) 列出 Screenshot、ScreenCast，不能把它当成 RemoteDesktop 后端。
- **验收：** 本轮先在 Umbriel 1.0.0／wlroots 0.20.2 的隔离会话验证现有协议客户端，再由用户允许后在真实 wlroots 会话验证逐窗图像、焦点、虚拟输入、授权拒绝与撤销及窗口移动竞态。再在 Sway 等实际实现新增扩展和相同协议版本的合成器中逐项验证；比较无协议、多座席、重复 app ID／标题、窗口关闭与焦点切换，并验证虚拟屏异常退出不会向宿主派发输入。现有私有 headless 测试和 Umbriel 的接口通告不能证明这些真实能力已通过。

#### niri

- **事实与驱动：** niri 上游描述通过 `xdg-desktop-portal-gnome` 和 PipeWire 共享显示器及窗口，也列出其他捕获协议；这只是共享能力线索，并不证明指定版本已提供当前驱动所需的 foreign-toplevel、可信归属或 RemoteDesktop 输入。驱动复用 Wayland 通用探测和 Portal/AT-SPI 路径，不加入 `niri msg` 等专属调用。
- **上游或独立适配器：** 对真实会话缺少的标准窗口关联、焦点或输入能力，先与 niri 及其使用的 Portal 上游讨论；若需要 niri IPC 转换，放在独立适配器并采用经评审的通用边界，不在驱动内实现。
- **验收：** 用户在 niri 图形 VM 中记录其版本、Portal 路由、实际通告协议与授权；分别测试窗口/显示器选源、动态源变化导致的失效、AT-SPI、焦点和输入，不支持项单列。不得将上游 README 的功能清单当成本项目验收。

#### Hyprland

- **事实与驱动：** Hyprland 的 Portal 后端可提供屏幕共享等功能，但其能力、版本和具体路由仍需探测；驱动只消费选定的公共接口和跨合成器协议，不调用 `hyprctl` 或接入 Hyprland 私有协议来绕过公共能力缺口。
- **上游或独立适配器：** Hyprland 或其 Portal 后端负责合成器特定窗口共享、授权和可能需要的输入实现；需要私有 IPC 时由独立下游转换为前述通用扩展接口。不要把其他 Portal 的存在当成 Hyprland 后端自动支持该能力。
- **验收：** 用户在图形 VM 中记录 Hyprland、Portal 及配置版本，逐项验证窗口/显示器共享、拒绝/撤销、AT-SPI、焦点和输入，覆盖多输出、浮动窗口及缩放；同名窗口和焦点变化要保持失败关闭。

#### Umbriel：本机样本，不是通用前提

- **事实与驱动：** 本项目已有私有 headless Umbriel 焦点夹具；此前本机检查的 Portal 未提供 RemoteDesktop。上游 [Portal README](https://github.com/noctalia-dev/xdg-desktop-portal-umbriel) 列出 ScreenCast、Screenshot、InputCapture 和 GlobalShortcuts，并明确 RemoteDesktop 注入不受支持；InputCapture 不是注入方案。1.0.0 已实现逐窗捕获和虚拟输入，但尚未提供上节所需的标准／wlroots 扩展。驱动继续只复用实际通告的协议，不增加 Umbriel 名称分支或私有 IPC。上述结论均有版本边界，不代表其他版本；其他基于 wlroots 的合成器仍须分别探测和实现。
- **上游或独立适配器：** 授权注入若使用当前会话的 wlr 虚拟指针和键盘，须由驱动建立与私有虚拟屏隔离的连接并遵守 DSH 按次批准；Umbriel 已提供协议服务端，不需要另造注入协议。可信进程归属、逻辑几何和句柄关联需由 wlroots 与 Umbriel 上游实现。确需使用 Umbriel 私有 IPC 时由独立下游适配器承担，不把私有 JSON 写进驱动；这些能力未落实前，涉及它们的视觉点击保持不可用。
- **验收：** 先运行隔离 headless 契约，再经用户明确许可由用户在图形环境验证当前版本、逐窗捕获、虚拟输入及 DSH 授权；如需本机复测，单独获得真实桌面的操作许可，记录版本、输入路径、授权和清理结果。不能把本机成功推广到其他合成器。

#### 独立适配器最小契约与归属

目前不存在已稳定的适配器协议；先写规范和两个独立实现的契约测试，再决定是否增加驱动通用客户端。适配器须由用户或发行版显式配置并验证连接身份，不从桌面名称自动执行程序；协商协议版本及逐项能力，返回带生命周期的窗口、输出和座席不透明标识，声明坐标单位、变换、捕获源与目标的可验证关联及授权来源。每次输入须检查目标和授权仍有效，支持超时、取消、断连和撤销，结果区分拒绝、不可用、已派发和不确定；不允许私有适配器把未经授权的全局截图或输入伪装成窗口级操作。适配器和合成器侧共同维护各自的安全策略；驱动负责保守消费和拒绝不满足契约的结果。

### 解决当前桌面视觉归属、几何和关联：受控合成器会话（拟议）

**根因与路线。** 缺少可信归属、逻辑几何和句柄关联不是驱动再取一次 PID、再截一张图或再读一次窗口属性就能补上的。Wayland 有意不让普通客户端知道全局窗口和输入路由；合成器和桌面 Portal 后端才持有窗口到客户端、几何、堆叠、捕获源和座席的权威状态。只在驱动里组合现有公共协议，最多得到可伪造或会过期的线索。因此解决方向是把安全边界移入持有权威状态的桌面侧：由合成器或其 Portal 后端提供**受用户授权、版本化的窗口操作会话**，一次会话处理窗口证明、内容捕获和输入派发。驱动消费这个标准会话，不读取合成器私有 IPC，不按桌面名称分支。

优先把公开契约做成 `xdg-desktop-portal` 的受控窗口操作能力（可作为新的 portal 会话接口或扩展现有 ScreenCast／RemoteDesktop 能力），由各桌面 Portal 后端在合成器进程内或经其受支持的内部 API 实现。原因是：普通 Wayland global 默认可被同会话客户端绑定，不能仅因协议存在就当作特权接口；Portal 已有 mediate 用户选择、撤销和按应用身份授权的机制，可以把会话仅授予用户启用的 CUA provider，并让后端在合成器中执行。若先在 wlroots 系做成 Wayland 扩展，该扩展也只是 Portal 后端的内部实现路径，用户授权和驱动可见契约仍不得跳过 Portal。GNOME、KDE 等各有自己的 Portal 后端和合成器 API，须分别实现同一语义，不能假定一个 wlroots 扩展会普遍生效。

**最小契约。** 会话在建立时协商版本、坐标系、捕获和输入能力，用户或桌面确认后才允许创建；撤销、锁屏、Provider 退出或连接断开立即结束会话。至少要提供以下语义，字段名称和编码尚待规范，不是现有 Portal 接口：

| 能力 | 必须由桌面侧证明或执行的内容 |
| --- | --- |
| 窗口枚举与归属 | 返回会话内不透明窗口句柄和可核验的归属：至少包含 UID、由 `pidfd` 或 PID 加进程启动时间确认的进程组、可信的启动作用域／cgroup 等。多进程应用、Flatpak／Snap、helper 和子进程须按真实应用分组；仅凭标题、`app_id`、桌面文件名或可伪造的 `_NET_WM_PID` 不算归属。若无法稳定归到唯一受权应用，该窗口不可用于视觉操作。标题只作显示和辅助匹配，身份始终取自权威句柄。 |
| 原子捕获与坐标映射 | 同一捕获事务返回图像、捕获帧序号或代次、窗口内容矩形及其到逻辑坐标的可逆映射；CSD 阴影和窗口边框不算点击内容。协议须说明输出缩放、旋转、镜像、多输出及分数缩放。混合缩放下一个截图不应被暗中假定为单一统一比例；可以先限定只捕获完整位于单输出、单一线性变换的窗口，超出则要求重新分块捕获或由 Host 扩展坐标模型，不能带错误比例点击。 |
| 场景与生命周期 | 归属覆盖同一应用拥有的 transient／popup surface；菜单和提示层不能作为无主窗口绕过授权或被漏截。返回最小化、不可见、移动、重排和遮挡状态。窗口移动、缩放、重映射、替换、关闭、会话撤销或合成器断线都使相关句柄、帧和映射失效；同一 PID 或相同标题不使旧证明复活。 |
| 输入事务 | 点按不是把截图像素换成全局桌面坐标再交给 `/dev/uinput`。调用携带会话、窗口、捕获代次、客户端内容坐标、动作及本会话的输入许可上下文，由门户后端／合成器在自己的事件循环中再次核对目标仍存活、归属未变、该坐标仍属于目标且未被其他窗口遮挡，并在同一次状态检查中交给正常命中测试或选定座席的路由。目标是系统输入时还必须确认它当前持有系统焦点，不满足就返回 `WINDOW_NOT_FOCUSED`／`WINDOW_CHANGED`，不尝试另一个窗口；若只向指定客户端合成事件，必须作为独立的窗口定向能力声明，不能称为系统输入。 |

输入事务尤其不能省去。即使窗口列表、几何和捕获都由合成器可信返回，驱动在“查询几何”和“注入”两个请求之间仍可能遇到用户移动窗口、弹出菜单、焦点切换或撤销。只把两次查询做快一些没有原子性。合成器负责一次事件循环内的事务，才能保证不会把已获准点按送到后来覆盖该位置的另一应用；事务返回的“已接受派发”仍不是操作成功，模型须重新观察。用户输入与合成事件并发时，合成器不得释放用户持有的按键或按钮；取消只清理属于本次事务且尚未交付的输入，已经交付的副作用按不确定处理。这个保证只覆盖坐标目标和路由，不自动解决文本输入法、Unicode 键盘输入或任意控件的语义效果。

**授权与信任边界。** Portal／桌面确认的是“用户允许这个 CUA provider 建立受控窗口会话”，DSH Host 仍独立负责应用访问授权，驱动仍独立取得每次系统输入的批准；两者不能互相替代。桌面侧不因调用者说“Host 已批准”就开放全桌面；它只对会话中指定的窗口执行经确认的捕获和输入，并检查实时目标。驱动是本地受信组件，负责把 Host 的决定绑定到具体询问和调用，且不能把被拒绝或已撤销的授权复用；若威胁模型还要求抵御已攻陷的驱动进程，则需 Host 的不可伪造批准令牌并由桌面验证，这比当前 macOS／Windows 的驱动信任模型更强，须另行设计，不能口头声明满足。

**由谁实现、怎样落地。**

1. **先固化规范和可执行契约。** 把上面的归属、捕获绑定、坐标单位和输入事务写成版本化接口草案及状态机，明确错误优先级、撤销／取消、遮挡与混合缩放语义；编写不依赖具体合成器的参考服务端和契约测试，覆盖窗口移动后的旧帧、被另一窗口遮挡、Popup、PID 复用、多进程应用、焦点被抢、用户按键持有及断线。此时不加入驱动公开能力。
2. **在 Umbriel 做参考 Portal 后端。** Umbriel 已用现有 `ext-foreign-toplevel-list-v1`、标准逐窗捕获源和 wlr 虚拟座席验证核心链路，且持有所需的内部对应关系；在它自己的 Portal 后端中实现上述会话，私有 IPC 只能留在合成器内部。逻辑内容矩形应从合成器的最终布局、viewporter 和变换计算；捕获和证明必须由同一次呈现状态产生，不能再用“最近一次 IPC 几何”拼装。若 wlroots 公共 API 无法在同一提交上取得画面与几何或无法按目标事务路由输入，再向 wlroots 提议必要钩子，不把合成器私有命令搬进驱动。
3. **争取第二种实现并标准化。** 先在 `xdg-desktop-portal`／wayland-protocols 上游讨论接口及特权边界，再在至少另一个独立桌面后端实现。GNOME、KDE、Sway 等各自的上游是否实现是外部依赖；未实现的桌面继续只有 AT-SPI，不能用名称映射或通用 wlroots 库假定支持。需要厂商私有 API 的工作留在对应 Portal 后端或独立适配器，不与驱动绑定发布。
4. **驱动只消费经验证的公共契约。** 至少两个独立实现通过契约测试后，才在 Rust 驱动加通用客户端并以实际会话能力开放视觉工具；默认宣告仍只含 AT-SPI 可用方法。捕获帧、句柄代次和输入事务失败必须使旧证据失效；驱动准备、取消、资源释放和取消后不重放沿用现有规则。私有原型和 headless 结果只作为规范依据，最终仍须由用户在真实图形桌面的虚拟机中验证遮挡、移动竞态、多输出、混合缩放和撤销。

**XWayland 与完整 X11 不以此自动解决。** 原生 Wayland 方案不能把 XWayland 窗口的可疑 PID 或 X11 全局坐标直接当权威；若要纳入，须由 XWayland／窗口管理器提供真实 X11 客户端到 Wayland 合成器窗口的受信对应，仍走同一个窗口事务。完整 X11 会话没有这种合成器 mediation：EWMH 可提供实用几何和焦点，XRes 等可补充客户端信息，但同一 X 会话里的客户端通常属于同一信任域，属性不能提供与 Wayland 相同的归属保证。可把完整 X11 作为单独标注较低保证等级的兼容路径，用 X Composite／Damage 或窗口管理器合作实现捕获及可验证的目标检查；不能满足系统输入端到端目标时保持不支持，不能把它与受控 Wayland 会话合并宣称安全。

## 实施阶段与扩展边界

1. **建立契约和能力矩阵。** 以官方 CUA 版本和本项目源码为基线，按应用发现、无障碍、截图、焦点、键盘、指针、指示器和虚拟屏分别记录支持、限制和错误；为真实、虚拟屏及不同授权状态编写契约与失败测试。
2. **实现并核实已有可复用路径。** 本轮先完成 AT-SPI 和无障碍操作，优先实现基于 wlroots 的合成器已有的逐窗捕获、虚拟输入和经探测协议；Portal 保留为通用后备与独立能力，完整 X11/EWMH 等不阻塞 wlroots 范围。对缺失功能明确返回不支持。复用协议不意味着绕过 DSH 授权，也不意味着所有基于该库的合成器都已兼容。
3. **补齐上游、明确受控扩展或定义外部适配器。** 通用规范不能覆盖时，先向 wlroots、相应合成器或 Portal 项目提出补丁；针对 wlroots 缺少的归属、几何和句柄关联，可以采用明确版本化、限制访问的 wlroots 扩展接口，由合成器显式实现，不按名称写分支。确需转换合成器私有接口时由独立下游适配器承担，不并入驱动。设计应覆盖版本和能力协商、可信发现与显式配置、权限边界、连接身份、窗口和输出标识及生命周期、坐标单位、超时取消、断线失效与错误语义；不执行未经信任的自动发现程序。接口在多实现及契约测试验证前不宣布稳定 ABI。
4. **逐环境验收并回馈上游。** 先离线/隔离回归，本轮再由用户允许后在 Umbriel／wlroots 的真实图形会话按能力逐项操作；GNOME、KDE 与其他范围作为后续计划。把证据、失败与限制写回矩阵；缺少环境的项保持未验证，不能按合成器名称批量标绿。
5. **发布与长期维护。** 对照官方版本、共享接口和补丁逐项审查；兼容性说明必须跟随代码更新。通过上游改进减少分发补丁，在可复现的多环境证据充分后再扩大支持声明。

### 可交付的工作顺序

1. **发现层与数据模型（主要部分已落地）：** [应用发现](src/cua-linux/native/apps.rs) 已恢复原始名称，按环境、进程启动滴答、PID 和可执行路径生成稳定运行标识，并在同环境内合并 AT-SPI／视觉绑定；`getApp` 按显式环境和交互选择、区分环境不匹配与交互不可用。剩余工作是让 `findApps` 真正以可靠安装身份为主、将可观察运行状态映射到每个安装项，并补齐同名不同应用、多安装副本及发现失败时的契约测试；当前实现仍先列运行实例再补安装项，不能把 `isRunning` 当模式或交互路由依据。
2. **共享接口和 Host（已由插件层交付 Linux 契约）：** [linux-interface.ts](src/cua-linux/linux-interface.ts) 与 [linux-bridge.ts](src/cua-linux/linux-bridge.ts) 在本项目插件层覆盖 raw schema／执行、`cua_run_code` 注入及对象 facade，不改共享包文件，因此 Windows／macOS 仍走各自官方提供者。公开参数缺失、非法或多余时在授权前失败；程序绑定经同一已注册对象身份转发。该路径依赖 rc.3 可写定义与私有 include 捕获时序，不是上游稳定 hook，每次升级必须以真实 rc.3 Host 测试重新核对；若上游以后提供 provider 扩展点，应迁移过去并移除原地包装。
3. **驱动启动与目标验证（严格路径与受限尽力路径分别记录）：** 严格路径已实现虚拟待启动目标配置、运行实例选择、同句柄交互切换、存活与身份核对、失败不改偏好和代次失效。当前桌面视觉已按用户批准另行接入明确较弱的粗粒度路径（定位项、单输出监视器会话、请求式激活、门控全局 `uinput`），不冒充可信目标验证；其设计边界与实测缺口见 CONTEXT 和 README。剩余是额外实例启动与单实例转发、严格当前桌面安全启动、真实图形环境双向切换和空无障碍树验收。
4. **wlroots 严格原生能力（未落地）：** 下文的可信窗口归属、精确逻辑几何与受控扩展仍是独立上游方向，本轮未把它们作为尽力而为视觉路径的前置条件，也未实现。当前仅使用实际通告的 foreign-toplevel 做定位/激活，并用只读 output-management 客户端计算全局指针归一化所需输出并集；不以这些公共协议声称可信归属或精确窗口坐标。
5. **用户操作的逐环境验收：** 先跑隔离自动测试，本轮再优先请用户允许后在 Umbriel／wlroots 0.20.2 的真实图形会话测试逐窗截图、虚拟输入、拒绝／撤销、焦点、窗口移动和多输出；其余合成器只在实现相应协议后单独验证。X11、GNOME、KDE、niri、Hyprland 等继续列为后续范围，未配置或无法测试的组合保持未验证。依据证据更新矩阵、分发补丁和 [兼容性说明](docs/compatibility.md)，而不是把接口完成等同于桌面全部兼容。

### 截图与系统输入的后续设计

早期设计记录的当前桌面截图是 Portal 窗口截图，不能授权坐标指针；后来已实现两类路径：AT-SPI 窗口截图仍不能作为指针帧，当前桌面 `visual` 的监视器整输出截图仅在显式系统输入许可下用于全局指针，不声称精确应用命中。当前桌面视觉输入不再全部拒绝，而是按 [当前实现](CONTEXT.md#capture-and-actions) 的尽力而为契约执行；以下保留的更强方向仍未实现，不得当作已有保证。

- **已决定的 wlroots 原生捕获与输入：** 应用在 DSH 中获得授权后，wlroots 路径可用合成器逐窗捕获源取图，不再要求每次选 Portal 窗口；系统指针／键盘注入仍须每次请求按次批准。当前实现尚未接入该路径。权限由驱动执行，协议本身不校验调用者；不可把“取得 wlr 句柄”或“虚拟设备创建成功”当成授权成功。
- 可研究由用户明确选择并授权**整个显示器**，将显示器截图和桌面级输入作为新契约，允许模型观察遮挡与弹窗。必须说明可能暴露的其他窗口和通知，且该模式不保证只操作某一个应用。用户让出鼠标键盘是工作约定，不是系统强制独占。
- Portal 的 monitor 流可携带 `position` 和 `size`，但它们可选且使用合成器坐标，未必是截图像素；输出身份、变换、缩放、多屏、热插拔、流重建和输入座席映射均须验证。缺少可靠映射时不能猜测。
- 优先评估 RemoteDesktop + ScreenCast 同会话授权和输入；也可评估需要设备权限的 `/dev/uinput` 桌面级路径。两条路径都要考虑用户授权、会话结束、设备清理、输入竞争和截图时效，不能承诺合成器原子窗口命中。RemoteDesktop 是本地 Portal 接口的名称，不要求 CUA 通过网络远程操作。
- InputCapture 用于让客户端在捕获激活期间取得指定输入的控制并处理事件，而不是让这些事件照常送往本机桌面应用；客户端可以将事件转发，用于远程控制或输入设备共享。它不负责将模型生成的操作注入本机，也不会自动重放捕获的输入，因此不属于当前 CUA 本地输入注入方案；以后若新增输入转发等需求，再单独评估，不应把 InputCapture 后端当作输入注入适配器。
- 官方当前 `window.getScreenshot()` 和 `CuaCoordinates` 是窗口语义；不能将整屏伪装为窗口截图。若采用显示器级能力，先评审 Host 公共 API、权限和坐标契约，必要时向上游提出扩展，并同步技能、提示、错误与测试。
- 窗口高亮是提示而非权限或命中证明；缺少窗口几何时应明确降级。桌面控制状态、停止途径及可恢复性也应一并设计。

## 对齐官方 Windows 与 macOS CUA（rc.2 迁移前对照）

本仓库当前依赖基线已是 [src/cua-linux/package.json](src/cua-linux/package.json) 指定的 rc.3，rc.3 设计和落地进度见[对齐 DSH 0.3.0-rc.3](#对齐-dsh-0300-rc3-的设计与落地现状)。以下保留迁移前的 rc.2 官方源码对照与通用产品原则，不把它们当作 rc.3 接口或已完成目标。对照相同版本的 DSH 源码，而不是假设运行中的安装、其他版本或本机补丁等同于目标版本。核查时的 rc.2 官方源码位于 DSH 源树的以下位置；获取源码的仓库地址以该版本的包元数据为准：

| 官方位置（均相对于 DSH 源树） | 对照内容 |
| --- | --- |
| `packages/computer-use/cua/src/index.ts`、`types.ts`、`native-client.ts`、`coordinates.ts`、`access.ts` | 共享 `installCua`、操作与能力、原生通道、窗口截图坐标、应用与系统输入授权 |
| `packages/computer-use/cua-windows/src/index.ts`、`native/entry/`、`tests/`、`README.md` | Windows 提供者、C# 原生实现、窗口与系统输入、测试和用户交互语义 |
| `packages/computer-use/cua-macos/src/index.ts`、`native/Sources/`、`tests/`、`README.md` | macOS 提供者、Swift 原生实现、无障碍与截图、输入和资源生命周期 |

两个官方提供者都注册共享接口，但平台能力不完全一样：Windows 的无障碍与键盘是窗口级，macOS 有应用级无障碍与键盘；输入路径和权限也有平台差异。应对齐公开接口、授权和可观察行为，不复制另一平台不能在 Linux 上成立的承诺，不宣称尚未实现的方法可用。

### 工作区与多显示器的渐进完善

以下依据 rc.2 官方共享协议与提供者源码对照，不代表 Windows、macOS 或本项目在特定图形环境中已完成实机验证。Linux 的 `current` / `virtual` 操作环境与工作区、物理显示器是不同维度；本项目虚拟屏也不同于 Windows 用来表示多显示器组合坐标范围的“虚拟屏幕”。

| 维度 | 官方 rc.2 对照 | Linux 后续方向 |
| --- | --- | --- |
| 工作区 | 共享窗口记录有可空的 `onCurrentSpace`；Windows 当前固定返回 `null`，`isOnScreen` 不是工作区归属。macOS 查询窗口相对于关联显示器当前 Space 的状态，使用 SkyLight 私有接口，无法确定时返回 `null`；对其他 Space 的窗口，恢复和辅助功能读取另有处理 | 仍以应用和窗口为操作目标，不把工作区选择作为普通窗口操作的前提。在后端能可靠判断时逐步提供状态；不能判断时保持 `null`，不从可见性推断归属。工作区切换、窗口恢复及跨工作区限制按实际后端能力单独设计和验证，不照搬 macOS 私有接口 |
| 多显示器 | 共享接口以窗口为中心，返回窗口原生边界，没有面向模型的显示器枚举或选择操作。Windows 考虑窗口 DPI 和多显示器组合坐标；macOS 区分原生 points 与截图 pixels，Host 按交付图片尺寸映射窗口坐标 | 优先保证窗口截图、输入坐标、缩放与变换的一致性，在窗口移动、缩放或输出变化时按实际后端能力校验观察是否仍有效；不能安全映射时要求重新观察或报告不支持。单独的显示器枚举、选择及显示器级截图和输入不是普通窗口操作的前提，需要时再评审 API、授权和坐标契约 |

后续按实际需求和平台能力逐步完善，并在隔离测试及用户操作的图形 VM 验收中覆盖多显示器排列、不同及分数缩放、窗口跨输出移动、工作区切换、能力未知和窗口状态变化。每种显示协议、合成器和 Portal 后端的结果分别记录；未验证的组合保持未验证，不以某个平台的实现推断 Linux 通用能力。

逐项对照并建立测试：

- **对象与能力：** 应用选择、窗口选择、快照生命周期、截图与坐标空间；声明的方法必须实际可用。注意官方 `CuaCoordinates` 将交付给模型的窗口截图坐标转换成窗口原生坐标。
- **授权与错误：** 区分应用访问和系统输入；拒绝、撤销、会话锁定、能力缺失、过期对象、超时和取消均应有可验证的结果，不把权限探测当作授权。
- **交互与并发：** 官方 Windows 和 macOS 均有输入静默期与窗口活动提醒设计，可研究适合 Linux 的等效机制；检查前台和用户活动并不等于内核级独占或原子窗口命中。
- **可靠性：** 限制消息、树、图像和等待时间；处理按键/按钮持有、取消、断连与资源回收；结果不确定的输入不自动重试；复查行为而非把 `dispatched` 当作完成。
- **质量门槛：** 参照官方 Host/provider/native 分层与测试，补充 Linux 的契约、失败注入、集成、性能和资源泄漏回归，并在有图形环境时执行多桌面真实验收。代码质量和稳定性是目标，须以证据证明，不能因接口相似就声称已达到官方水平。

本项目通过 [src/cua-linux/index.ts](src/cua-linux/index.ts) 调用 rc.3 `installCua`，通过单独的 Rust 进程实现原生操作。rc.2 的 Linux 平台门禁、权限 schema 等靠分发侧兼容补丁；rc.3 仍未提供上列权限等共享接口，须优先推动上游扩展并在每次升级时重新验证，不把打补丁的本机当作未修改官方版本。旧 [兼容性说明](docs/compatibility.md) 和 Nix／`compat` 仍描述 rc.2 分发状态，待打包项目迁移。

## 开发与验证

旧布局根目录的 Cargo/npm 文件已删除，以下命令从仓库根目录使用新 manifest 路径。Rust 使用 [src/cua-linux/Cargo.lock](src/cua-linux/Cargo.lock)；Nix flake 的开发 shell 只提供 Node 24 和锁定的 TypeScript，Rust 工具链及图形测试依赖须自行准备。完整的打包、非 Nix 构建与运行依赖见 [维护说明](CONTEXT.md#source-layout)。

```sh
cargo fmt --manifest-path src/cua-linux/Cargo.toml --all -- --check
cargo clippy --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path src/cua-linux/Cargo.toml --offline --locked --all-targets
cargo build --manifest-path src/cua-linux/Cargo.toml --offline --locked
node tests/native-contract.mjs src/cua-linux/target/debug/dsh-cua-atspi --pending
nix run .#typescript -- --noEmit -p src/cua-linux/tsconfig.json
nix run .#typescript -- -p src/cua-linux/tsconfig.json
```

`--offline` 要求依赖已缓存；缺失时记录未运行的原因。类型检查需要可解析的 rc.3 共享包及其类型，具体环境见 [非 Nix 构建](CONTEXT.md#non-nix-development-builds)。`tests/seam.mjs` 与 `tests/native-rc3.mjs` 需要一个按包布局组装好 `dist/`、`bin/dsh-cua-atspi` 和 rc.3 依赖的插件目录，当前由本地临时组装验证，打包项目的安装检查尚待迁移。离线契约和模拟设备不验证真实桌面；需要私有图形依赖的 ignored 测试应先按 [夹具说明](tests/fixtures/README.md) 配置独立环境再有选择地运行；不得让夹具连接用户的桌面或发送真实 uinput。旧 `nix build .#default` 尚指向迁移前路径，不能当作新布局完成；Git flake 输入可能不包含未跟踪文件，避免把工作区大目录直接导入 Nix store。

### 用户操作的图形虚拟机验收

1. Agent 先列出需要验证的桌面组合、目标版本、构建产物、可丢弃测试数据、风险及可回退步骤。由用户创建 VM、安装图形桌面和所需 Portal，创建快照；不要使用个人文件、账户或生产凭据。
2. 用户在 VM 内安装明确版本的测试构建并手动完成系统授权；Agent 提供步骤，不操作 VM 或替用户确认系统对话框。记录合成器、Portal、显示设置、插件和 DSH 版本及能力探测结果。
3. 用户按测试矩阵分别验证发现、无障碍、选窗或选屏、授权拒绝/撤销、焦点、键盘、指针、截图和结果复查，以及单屏、多屏、缩放、弹窗、窗口变化、取消与资源清理。只测已实现路径；未实现的计划项标为未测或不支持。
4. 用户反馈脱敏结果，Agent 对照预期定位问题、补回归并更新文档；必要时指导恢复快照。headless、VM 和真机结果分别记录，缺项不标通过。
