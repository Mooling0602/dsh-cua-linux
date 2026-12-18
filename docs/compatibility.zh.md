# 打包与桌面版兼容性

[English](compatibility.md) · 简体中文

**目标：`x86_64-linux` 和 `aarch64-linux` 上的 DSH `0.3.0-rc.4`。** 提供方源码位于 [src/cua-linux](../src/cua-linux/)。Nix 的[驱动](../nix/cua-driver.nix)和[提供方](../nix/default.nix)构建定义仍引用旧源码布局，无法组装当前包；独立的 [TypeScript 编译器定义](../nix/typescript.nix)仍可用于开发。[兼容补丁](../compat/)针对 rc.2，不能证明当前目标版本的兼容性。本文列出[从源码构建](../DEVELOP.zh.md)后，发行版还须提供的内容。

## 包内文件

按桌面版的目标系统构建。JavaScript 可以跨架构使用，原生二进制及其运行依赖则与目标平台有关。包内应包含：

- [package.json](../src/cua-linux/package.json) 和完整的 `dist/` 输出：`index.js`、`guidance.js`、`skill.js`、`linux-interface.js`、`linux-bridge.js` 和 `native-runtime.js`。只复制入口会导致 ESM 导入失败。此包为私有包，用 npm 安装源码不会生成原生驱动。
- 导出的[英文](../src/cua-linux/locale/en.json)与[中文](../src/cua-linux/locale/zh.json)资源。不要另装 `skills/` 目录，也不要依赖旧的 `dshLinux.windowCapture` 提示。
- 可执行入口 `bin/dsh-cua-atspi` 和 `bin/dsh-cua-ui`。即使公共入口是包装脚本，实际二进制也要放在一起：驱动通过自身可执行文件所在目录寻找界面程序。两者应使用相同的运行环境。
- 提供方与界面共用的唯一 `@deepseek-ai/dsh-cua` 模块实例，以及声明的依赖和 Host 对等依赖。即使版本完全相同，重复安装也可能分裂 `CuaAccess` 状态。不要把仅构建时使用的依赖打进提供方包。

### 原生运行环境

[旧包装脚本](../nix/cua-driver.nix)可作为依赖清单，不能直接作为当前构建方案。非 Nix 发行版也要提供对应依赖。保留登录会话的显示和总线环境；不要用特权服务替代用户缺少的访问权限。

| 功能 | 发行版职责 |
| --- | --- |
| 无障碍 | 提供 `at-spi2-core`，让 `PATH` 能找到 `dbus-daemon`，将 `DSH_CUA_ATSPI_DATA` 指向数据根目录、`DSH_CUA_ATSPI_SERVICES` 指向无障碍服务目录。安装文件不会启用桌面无障碍总线。 |
| 屏幕捕获 | 提供合适的桌面 Portal 后端、PipeWire、GStreamer 及其 base、good 和 PipeWire 插件。通过 `PATH` 提供工具，必要时设置 `GST_PLUGIN_SYSTEM_PATH_1_0`。避免经 `GST_PLUGIN_PATH` 或 `GST_PLUGIN_PATH_1_0` 混入不兼容的插件目录。 |
| 虚拟屏 | 提供无头 `sway`、`grim`、`libxkbcommon` 和 `xkeyboard-config`；通过 `DSH_CUA_XKBCLI` 指定 `xkbcli`，将 `XKB_CONFIG_ROOT` 指向 XKB 数据。运行时不依赖 Umbriel。 |
| 图标与预览 | 通过 `DSH_CUA_RSVG_CONVERT` 提供 `rsvg-convert`，并提供 fontconfig 和覆盖中日韩字符的字体。旧包装脚本将 `DSH_CUA_PREVIEW_FONT` 默认设为更纱黑体；新包应选择可用字体。 |

## 集成检查表

原生通道可用不代表桌面版界面可用。请在目标发行版中重新验证以下边界，不要给新版共享包套用旧补丁。

1. **组合。** 启用 Linux 自动电脑操作路径，将 `cua-linux` 放入受开关控制的运行组，提供[插件注入列表](../src/cua-linux/index.ts)所需的服务。确认禁用自动电脑操作会撤回提供方、工具和技能。接入界面的 `cuaInputPreference`，偏好缺失时不得默许系统输入。
2. **权限。** 原版共享 `systemPermissions` 联合类型只接受 `darwin` 和 `windows`。原生 `permissionStatus` 返回的 `platform: "linux"` 即使合法，也无法通过 `CuaAccess.systemStatus()` 校验。须一并处理 Host 和 Remote 的参数结构及客户端的状态展示、重试和翻译。应用授权决定本身不能验证这些路径。
3. **偏好设置。** 共享界面没有提供方偏好项插槽。需要暴露此设置的发行版须在权限页增加**偏好设置**开关，并在打包应用中验证。将它绑定到 `cua-linux.config.saveScreenCaptureAuthorization`，从插件语言资源读取 `settings.saveScreenCaptureAuthorization.title` 和 `settings.saveScreenCaptureAuthorization.description`，缺少相应语言时回退到英文，并显示写入错误。不要在补丁中重复维护这些翻译。
4. **工具契约。** 对照真实的共享注册对象复查 [Linux 选项与共享契约](../DEVELOP.zh.md#linux-选项与共享契约)。这些选项不需要修改磁盘上的共享包。相比之下，原版 `typeText` 不接受逐调用系统输入标志。未来若扩展，必须同时覆盖对象接口、原始与系统输入参数结构、批准和派发，不能仅因驱动可接收就宣告支持。
5. **验收。** 对每个目标运行[组装包检查](../DEVELOP.zh.md#离线检查)，再进行[隔离集成与图形检查](../tests/fixtures/README.zh.md)。在打包应用中核验设置界面、拒绝、撤销和卸载。受控 Host 对端不等于打包桌面版实测。

在上游考虑平台发现、可扩展权限报告、提供方偏好项和正式原生分发契约期间，发行版可以维护下游组合。仅发布提供方包并不能解决这些集成问题。

## 仅供追溯的 rc.2 发行版

DSH `0.3.0-rc.2` 将相关包迁至 `packages/computer-use/`，用内置 `ui-cua` 和 `@deepseek-ai/dsh-cua/runtime-group` 替代 `@deepseek-ai/dsh-cua-bundle`。在 `@deepseek-ai/dsh-web-app/cua.patch.yml` 中，原版界面条目排除了 Linux，运行组也没有 Linux 提供方。发行版为 Linux 启用该界面条目，在 `cua-runtime` 下增加带 `inject: [cuaEnabled]` 的 `cua-linux`，并通过 `dshLinux.windowCapture` 延长截图期限。

旧 flake 默认构建驱动而非桌面版。`lib.mkBackend` 和 [nix/default.nix](../nix/default.nix) 使用仅供桌面版使用的可写 rc.2 共享包副本组装提供方。旧根目录清单和 `src/cua-driver/` 路径在当前源码树中已不存在；复现该构建需要匹配的历史检出。以下补丁和模拟测试可用 Node 24 在保留原 `node_modules` 链接的全新可写 rc.2 共享包副本上运行。完整保留 `compat/` 目录，不要同时应用此补丁和它在打包端的旧版本。

```sh
node compat/apply.mjs /absolute/path/to/writable/rc2/dsh-cua
node --expose-internals tests/compat.mjs /absolute/path/to/writable/rc2/dsh-cua
```

[apply.mjs](../compat/apply.mjs) 写入前检查版本、补丁位置和语法。[permissions.mjs](../compat/permissions.mjs) 扩展 Host 和 Remote 的权限联合类型并修补生成的 rc.2 客户端面板。[type-text.mjs](../compat/type-text.mjs) 将显式打字请求加入系统输入路径而非默认参数结构，不授予权限。[compat.mjs](../tests/compat.mjs) 用模拟通道检查补丁后的状态、批准流程和界面。这些结果均不能证明当前目标版本的兼容性。
