# dsh-cua-linux

English | [简体中文](README.zh.md)

`dsh-cua-linux` supplies the Linux Computer Use provider for DeepSeek Harness. It follows the official Windows and macOS provider shape: the shared [Computer Use package](https://github.com/deepseek-ai/deepseek-harness) owns the `cua` raw tool, `cua_run_code` program object, authorization, logging and attachments, while this package implements the Linux Current Desktop native operations and platform guidance. Application selectors returned by Linux discovery carry an explicit route: `at-spi:` selects an accessible application, and `visual:` selects a deliberately best-effort title/app-ID locator for one user-selected output. It has no private-screen environment, `mode` option, `setInteraction` method, custom tool wrapper or Linux-specific skill.

## Getting started

Use a Desktop build that includes this backend. This repository is not a standalone plugin for the official Desktop app. The current Nix driver and provider build definitions still reference the former source layout, so this repository does not yet provide an installation command for the current source tree. See [Packaging and compatibility](docs/compatibility.md) for integration requirements.

1. In Desktop, open **Plugins → Built-in plugin settings** and enable **Computer use**. Choose a preset that includes [the Computer Use tool](src/cua-linux/README.md#setup), such as Standard or PTC. Minimal and Chat omit it by default.
2. Name the application, the stopping point and any preferred route. For a read-only first task, try: “Look at the text editor already open on my Current Desktop through an `at-spi:` application. Tell me the document title without changing anything.”
3. Review the application before approving access. If a screen picker appears, choose what to share yourself. Approve system-input requests only when the task needs your mouse or keyboard: it can move your pointer or send keys to the focused window. DSH 0.4 permits these requests by default, and under the default settings the first explicit request asks for your approval. AT-SPI is preferred for dependable element actions; Current Desktop visual access is deliberately best-effort.

## Documentation

| I want to… | Read |
| --- | --- |
| Choose a returned application id, configure permissions or call the tools | [Linux provider reference](src/cua-linux/README.md) |
| Build from source, trace a request or run offline checks | [Developer guide](DEVELOP.md) |
| Integrate the provider into a Desktop distribution | [Packaging and compatibility](docs/compatibility.md) |
| Run offline fixtures or plan graphical acceptance | [Test guide](tests/fixtures/README.md) |
| Understand proposed desktop support and unresolved design decisions | [Desktop roadmap](docs/roadmap.md) |
| Load project context or check repository rules | [Project snapshot](CONTEXT.md) · [Agent instructions](AGENTS.md) |
