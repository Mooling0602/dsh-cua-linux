# dsh-cua-linux

English · [简体中文](README.zh.md)

`dsh-cua-linux` adds Linux support for Computer Use in DeepSeek Harness Desktop. You can ask an agent to inspect an open application on the **Current Desktop** or start one on the **Virtual Screen**.

The driver is implemented in Rust: a native `dsh-cua-atspi` process and a separate `dsh-cua-ui` process for the indicator and virtual-screen preview. The former Python backend has been removed.

The DSH Host plugin layer is TypeScript, compiled to ESM JavaScript. It registers the provider, reads configuration, starts native channels, and owns Linux-specific explicit environment selection (Current Desktop or Virtual Screen) and interaction switching (accessibility or visual). Desktop operations, process identity checks, observation invalidation and input enforcement remain in Rust. The plugin layer does not modify shared rc.3 package files.

## Installation

Use a Desktop build that includes this backend. The packaging project is moving. A link to the project and installation commands will appear here after the move.

This repository is for packagers. You cannot install it as a standalone plugin in the official Desktop app.

Packaging targets are provided for x86_64 and aarch64 Linux.

## Usage

1. Open Desktop, go to **Plugins → Built-in plugin settings**, and enable **Computer use**.
2. Tell the agent which application and screen to use and when to stop. For example: “Look at the text editor already open on my desktop. Tell me the document title without changing anything.”
3. Review the application and requested access when prompted. Only enable requests for system input in the Computer use settings if the agent needs your mouse or keyboard. It may move your pointer or type into the focused window.

To keep working without interruption, choose an application that is not running. For example: “Open the calculator on the Virtual Screen, calculate 37 × 24 and tell me the result.” The Virtual Screen has its own pointer and keyboard, but applications can still access your files and settings.

To release the Virtual Screen without ending the session, ask the agent to quit the applications it opened there. The preview and Virtual Screen close automatically once those processes have exited and no windows remain. Pausing between commands does not close an open application.

New calls must choose both the environment and interaction explicitly: use `cua.getApp(selector, { mode: 'current', interaction: 'at-spi' })` in programs, and include `mode` and `interaction` in raw `getApp` too. Missing or invalid options fail before application consent or launch; there is no guessing. After application consent, a stopped installed entry can be launched on the Current Desktop or on the Virtual Screen with the selected interaction. Current Desktop visual access is best-effort: it tracks windows by title or app ID, captures the chosen output and sends separately authorized global input; it does not prove app ownership. `app.setInteraction('visual')` or raw `setInteraction` changes the interaction preference of an existing strict app in place without launching another process; re-read windows and other state afterward. Requesting another instance from an already-running app remains unsupported. For startup flags or environment variables that cua cannot supply, a user-authorized direct shell launch is allowed on Linux, but it returns no cua handle; rediscover the app and obtain a fresh handle before operating it. Enable **保存屏幕捕获授权** (`saveScreenCaptureAuthorization`) under **Preferences** in the packaged Computer Use settings if you want Portal screen-capture authorization to survive later driver connections.

See [CONTEXT.md](CONTEXT.md) for packaging and maintenance notes, and [DEVELOP.md](DEVELOP.md) for the development and compatibility plan.
