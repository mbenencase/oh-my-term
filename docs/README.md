# oh-my-term docs

Start here. Each level links to the next one down; read only as deep as your task needs.

## Level 0: what this is (30 seconds)

`oh-my-term` builds one binary for Linux and macOS, `omt`: a terminal UI that runs **inside** your
terminal (WezTerm, the author's terminal). It gives you tabs of shells and Claude Code sessions, grouped
into workspaces in a sidebar, with each Claude session's state shown live (working, needs you,
idle, done, ended). It also has a file tree and a built-in Vim-like editor. Every command sits
behind the `ctrl+b` prefix. Quitting ends every process; only the layout (workspaces and tabs) is
saved and restored next time.

It is one Rust crate (edition 2024): binary `omt` plus library `oh_my_term`, so the end-to-end
tests in `tests/` can import its modules.

## Level 1: where to go next

| You want to... | Read |
| --- | --- |
| know why it is built the way it is, and what you must not change | [decisions.md](decisions.md) |
| find which module owns what, and how an event flows | [architecture.md](architecture.md) |
| work on Claude Code session tracking | [claude-integration.md](claude-integration.md) |
| work on keys, the prefix, mouse or the host terminal's modes | [input-and-keys.md](input-and-keys.md) |
| work on the file tree, the file view or the editor | [files-and-editor.md](files-and-editor.md) |
| touch anything written to disk (layout, recovery files, lock) | [persistence.md](persistence.md) |
| install it, or change how it is installed | [../README.md](../README.md#install), `install.sh` |
| run or write tests | [testing.md](testing.md) |
| commit, branch, open a PR, or plan a new feature | [workflow.md](workflow.md) |

## Level 2: the sources of truth

These files outrank the docs. When the docs and these disagree, these win; fix the docs.

- `AGENTS.md`: the repository's workflow rules.
- `.specs/STATE.md`: the decision log (AD-NNN). New project-wide decisions are appended here.
- `.specs/features/terminal-core/plan.md`: the approved spec. It has 64 numbered acceptance
  criteria (S1-S8), the "Must never" table, the user's verbatim answers (Q1-Q16), out-of-scope
  items and verified Claude Code behaviour.
- `.specs/features/terminal-core/review.md`: the independent review and its findings.
- The code: each module opens with a `//!` comment saying what it owns.

## Status (2026-12-22)

- All slices S1-S8 (criteria 1-64) are built and committed on `development`.
- The independent review is closed by one fix pass.
- PR #1 (`development` -> `main`) is open. The-judge posted REQUEST_CHANGES:
  - F1 🔴: `src/app.rs` is 1696 lines and `src/editor.rs` is 1039 lines; both should be split.
  - F2 🟠: the fallback in `write_in_place` can truncate a file when a write fails.
  - F3-F5 🟡: smaller items.

  Nothing has been merged into `main` and no CHANGELOG entry exists yet. See
  [workflow.md](workflow.md#open-items).
