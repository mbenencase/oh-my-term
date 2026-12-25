# Workflow

## Repository rules (`AGENTS.md`)

1. Found an issue? Add it to GitHub with steps to reproduce.
2. Every PR is checked with the `the-judge` skill.
3. When the-judge passes, the PR may be merged into `main`.
4. `main` is the release; `development` is `main` plus a few commits ahead.
5. After a release, append the changes to `CHANGELOG.md`, which is append-only.

## How features are built (the `tlc-spec-lean` skill)

The skill lives in `.claude/skills/tlc-spec-lean/`.

1. **Plan:** product questions are asked with a recommendation; answers go verbatim into the plan.
   A fresh sub-agent tries to break the plan, then the user approves it. The plan sits in
   `.specs/features/<feature>/plan.md` and is checked with `scripts/validate_plan.py`.
2. **Build:** one vertical slice at a time, S1 first, with one commit per slice naming the slice
   and its criteria, e.g. `feat(files): ... (S6, criteria 44-50)`. Check messages with
   `scripts/check_commit.py --message "<msg>"`.
3. **Review:** a fresh sub-agent reviews and writes `review.md`, followed by exactly one fix pass.
   The plan's `**Review:**` and `**Fix pass:**` lines record both.

Choices that later work must follow go into `.specs/STATE.md` as AD-NNN.

**Pushing, deploying, merging and opening PRs need the user's explicit go-ahead for that
action.**

## Commits

- Conventional Commits; subject lines under 72 characters.
- One slice or one fix per commit.
- Don't commit secrets, scratch files or `__pycache__/`.

## Open items

Status as of 2026-12-22:

- **PR #1 (`development` -> `main`)** has REQUEST_CHANGES from the-judge. The user has not yet
  decided whether to fix these items.
  - F1 🔴: split `src/app.rs` into `src/app/` modules (file tabs and recovery, layout, Claude tabs)
    and move the motions out of `src/editor.rs`.
  - F2 🟠: the `write_in_place` fallback must not truncate before a write that can fail.
  - F3 🟡: `i` then Esc with no typing marks the buffer modified.
  - F4 🟡: `tests/s4_claude.rs:62` copies a trace to a hardcoded scratch path.
  - F5 🟡: any lock failure is reported as "another oh-my-term is running".
- **Review notes not fixed:**
  - a file you can't write, inside a folder you can, gets replaced instead of refused;
  - hard links are broken by `:w`;
  - `J` strips trailing whitespace;
  - shell titles and file polling only update in the active workspace;
  - the empty-workspace hint is cut at 80x24 with the sidebar showing.
- **Not done:** a `CHANGELOG.md` entry (written after the first release to `main`), and a manual
  run with a real Claude session in WezTerm.
