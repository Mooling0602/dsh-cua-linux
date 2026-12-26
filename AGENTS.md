# AGENTS.md

Working rules for coding agents in this repository. Start with [the project snapshot](CONTEXT.md), then follow the [documentation index](README.md#documentation) to the guide that owns the topic.

## Development

- Keep runtime changes under `src/cua-linux/`. TypeScript under `src/cua-linux/src/` owns Host registration, configuration, guidance, and channel lifecycle; Rust under `src/cua-linux/native/` owns native operations, identity and authorization checks, cancellation, and input enforcement. Never modify shared `@deepseek-ai/dsh-cua` packages.
- Preserve explicit route selection through the route-qualified ids returned by discovery and strict versus best-effort guarantees. Fail closed on unqualified selectors, mismatch, ambiguity, stale observations, or uncertain side effects; never guess, silently fall back, or replay input.
- Use standard protocols and runtime capability probes. Do not turn local desktop quirks into project-wide assumptions, and treat labels, titles, identifiers, and artwork as presentation or routing hints rather than identity or authorization.
- Respect permission boundaries in tests, fixtures, guidance, skills, and helpers. Never bypass CUA consent, Portal prompts, or system-input approval, never expose Portal tokens, and never let tests touch the user's desktop or real input devices.
- Change the TypeScript seam and Rust driver together when their config or internal protocol changes. Add regression coverage for changed behavior, including raw `cua` and program paths where both exist. Use the official shared Computer Use API directly; do not add schema wrappers, program bridges, custom methods, or Linux-specific skills.
- Run the applicable [offline checks](DEVELOP.md#offline-checks). Report skipped or desktop-only validation as unverified; mocks and unit tests are not real-desktop acceptance.

## Documentation and Git

- Do not hard-wrap Markdown lines. Document each topic in one place and link to it elsewhere. Keep implemented, planned, and verified claims distinct.
- Author English `*.md` first and update the sibling `*.zh.md` in the same change, including examples, links and any existing pairing record. Only `AGENTS.md` and `CONTEXT.md` are unpaired; the latter may repeat facts for quick context loading.
- Preserve unrelated worktree changes. Stage, commit, amend, or push only on explicit request.
- Write commit messages as short, single-line English summaries in Conventional Commits format, without manual wrapping or a change-log body.
