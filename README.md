# dsh-cua-linux

English · [简体中文](README.zh.md)

`dsh-cua-linux` adds Linux support for Computer Use in DeepSeek Harness Desktop. You can ask an agent to inspect an open application on the **Current Desktop** or start one on the **Virtual Screen**.

The helper is implemented in Rust: a native `dsh-cua-atspi` process and a separate `dsh-cua-ui` process for the indicator and virtual-screen preview. The former Python backend has been removed.

The thin DSH Host registration seam is TypeScript, compiled to ESM JavaScript. It only registers the provider, reads configuration and starts native channels; desktop operations and input enforcement remain in Rust.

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

See [CONTEXT.md](CONTEXT.md) for packaging and maintenance notes.
