# dsh-cua-linux

English · [简体中文](README.zh.md)

`dsh-cua-linux` lets a DeepSeek Harness Desktop agent work with Linux applications on your **Current Desktop** or a separate **Virtual Screen**.

## Getting started

Use a Desktop build that includes this backend. This repository is not a standalone plugin for the official Desktop app. The current Nix driver and provider build definitions still reference the former source layout, so this repository does not yet provide an installation command for the current source tree. See [Packaging and compatibility](docs/compatibility.md) for the remaining integration requirements.

1. In Desktop, open **Plugins → Built-in plugin settings** and enable **Computer use**.
2. Name the application, the screen and the stopping point. For a read-only first task, try: “Look at the text editor already open on my Current Desktop. Tell me the document title without changing anything.”
3. Review the application before approving access. If a screen picker appears, choose what to share yourself. Leave system input off unless the task needs your mouse or keyboard. It can move your pointer or send keys to the focused window.

## Working without interrupting your desktop

Choose an application that is not already running. For example: “Open the calculator on the Virtual Screen, calculate 37 × 24, tell me the result, then quit the calculator.”

The Virtual Screen has its own pointer and keyboard, but applications still have access to your files, settings and credentials. To close it without ending the conversation, ask the agent to quit the applications it opened there. Once those processes exit and no windows remain, the preview and Virtual Screen close automatically. Waiting between commands does not close a running app.

## Documentation

| I want to… | Read |
| --- | --- |
| Choose an interaction, configure permissions or call the tools | [Linux provider reference](src/cua-linux/README.md) |
| Build from source, trace a request or run offline checks | [Developer guide](DEVELOP.md) |
| Integrate the provider into a Desktop distribution | [Packaging and compatibility](docs/compatibility.md) |
| Find test evidence, run private fixtures or plan graphical acceptance | [Test guide](tests/fixtures/README.md) |
| Understand proposed desktop support and unresolved design decisions | [Desktop roadmap](docs/roadmap.md) |
| Load project context or check repository rules | [Project snapshot](CONTEXT.md) · [Agent instructions](AGENTS.md) |
