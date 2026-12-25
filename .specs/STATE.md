# Project state

## Decisions

| ID | Decision | Rationale | Status | Date |
| --- | --- | --- | --- | --- |
| AD-001 | oh-my-term is a TUI that runs inside the host terminal, one Rust binary (`omt`); it is not its own window | user, asked "What form should oh-my-term take?": "TUI in your terminal (Recommended)" | active | 2026-12-21 |
| AD-002 | Files are edited by a built-in modal editor with a fixed Vim subset; no embedded Neovim, no `$EDITOR` hand-off | user, asked "How should 'edit files with NVIM-like commands' work?": "Built-in modal editor (Recommended)" | active | 2026-12-21 |
| AD-003 | One process, no background server: quitting ends every tab's process; only the layout persists | user, asked "What should survive when you quit oh-my-term or close the host terminal?": "Layout restore only (Recommended)" | active | 2026-12-21 |
| AD-004 | Claude Code is integrated through argv and environment only (`--session-id`, `--settings <inline JSON>`, `--resume`, `OMT_SOCKET`, `OMT_TAB`); oh-my-term never writes under `~/.claude` or a project's `.claude/` | user, asked "What must never happen?": "Yes, all five (Recommended)" - item 3; verified in a sandbox on 2026-12-21 that inline `--settings` hooks fire and leave the user's settings unchanged | active | 2026-12-21 |
| AD-005 | Every oh-my-term command sits behind the `ctrl+b` prefix; no key without the prefix is taken from the program in a tab | user, asked how commands are triggered: "Prefix ctrl+b (Recommended)" | active | 2026-12-21 |
| AD-006 | Rules that change an outcome (key routing, close rules, state reducers, ordering and filtering, editor commands, save guards) live in modules with no terminal or PTY I/O and are covered by `cargo test` | the skill's rule 2; set by the terminal-core plan's Shape | active | 2026-12-21 |
| AD-007 | Linux and macOS are both supported, installed from source by `install.sh`; replaces the terminal-core plan's A2 (Linux only) | user: "I'd like to add installation scripts for MacOS and Ubuntu." A2 rested on `/proc`; macOS now reads the same facts from libproc | active | 2026-12-25 |
