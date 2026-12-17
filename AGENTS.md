# AGENTS.md

Working rules for coding agents in this repository. Read the relevant sections of [CONTEXT.md](CONTEXT.md) and [DEVELOP.md](DEVELOP.md) for architecture, behavior, compatibility, and full check commands.

## Development

- Keep runtime changes under `src/cua-linux/`. TypeScript owns Host registration, configuration, guidance, and channel lifecycle; Rust owns native operations, identity and authorization checks, cancellation, and input enforcement. Never modify shared `@deepseek-ai/dsh-cua` packages.
- Preserve explicit `mode`/`interaction` selection and strict versus best-effort guarantees. Fail closed on mismatch, ambiguity, stale observations, or uncertain side effects; never guess, silently fall back, or replay input.
- Use standard protocols and runtime capability probes. Do not turn local desktop quirks into project-wide assumptions, and treat labels, titles, identifiers, and artwork as presentation or routing hints rather than identity or authorization.
- Respect permission boundaries in tests, fixtures, guidance, skills, and helpers. Never bypass CUA consent, Portal prompts, or system-input approval, never expose Portal tokens, and never let tests touch the user's desktop or real input devices.
- Change the TypeScript seam and Rust driver together when their config or internal protocol changes. Add regression coverage for changed behavior, including raw `cua` and program-mode paths where both exist.
- Run the applicable offline checks referenced in [CONTEXT.md](CONTEXT.md#offline-checks). Report skipped or desktop-only validation as unverified; mocks and unit tests are not real-desktop acceptance.
- `nix/`, `compat/`, and `tests/compat.mjs` belong to the historical rc.2 packaging path. Do not treat them as current rc.3 validation or change them unless the task explicitly covers packaging migration.

## Documentation and Git

- Do not hard-wrap Markdown lines. Keep implemented, planned, and verified claims distinct; update paired English and Chinese user docs when behavior or configuration changes.
- Preserve unrelated worktree changes. Stage, commit, amend, or push only on explicit request.
- Write commit messages as short, single-line English summaries in Conventional Commits format, without manual wrapping or a change-log body.
