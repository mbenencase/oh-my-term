# Decisions

What was decided, by whom, and why. The user's decisions are binding; change one only by asking
the user. Implementation decisions can change with a reason; record the change here and, if
project-wide, in `.specs/STATE.md`.

## Product decisions (the user's answers)

All of these were the recommended option, picked by the user on 2026-12-21. The verbatim answers
are in `plan.md` under `## Answers`.

| # | Question | Answer | What it means in the code |
| --- | --- | --- | --- |
| Q1 / AD-001 | What form? | TUI inside the host terminal | one binary `omt`, no own window, no GPU renderer |
| Q2 / AD-002 | How does editing work? | Built-in modal editor | `src/editor.rs`: a fixed Vim subset; no Neovim, no `$EDITOR` |
| Q3 / AD-003 | What survives a quit? | Layout restore only | no background server; processes die on quit; `layout.json` is restored |
| Q4 | What does visualizing Claude sessions mean? | Live list with state | sidebar list plus tab markers, driven by hooks |
| Q5 | Split panes? | Tabs only, plus a sidebar | no panes |
| Q6 | What does visualizing files cover? | Tree plus highlighted text | no Markdown rendering, no images |
| Q7 | What does fast mean? | Fixed budgets | first frame < 100 ms; 100 MB of output in 5 s with keys answered in 100 ms; no idle redraw |
| Q8 / AD-005 | How are commands triggered? | Prefix `ctrl+b` | no key without the prefix is ever taken from a tab's program |
| Q9 | What must never happen? | All five rows | see "Must never" below |
| Q10 | List a `claude` typed by hand? | No, only sessions omt starts | |
| Q11 | How is "needs you" signalled? | Marker on the tab and in the list | no bell, no notifications |
| Q12 | What does a Claude tab come back as? | Resume on demand | restored as `ended`; Enter resumes |
| Q14 | Keys and mouse | Mirror the visible tab | host modes follow the visible program (S8) |
| Q15 | Claude state fixes from the break round | Apply all | criteria 32, 64 |
| Q16 | A resume that fails | Keep the id, offer both | Enter retries, `n` starts a new session |

## Must never (binding)

1. **Unsaved edits are lost.** Closing a tab, a workspace or the app with a modified file asks
   first. A file changed on disk is not overwritten without `:w!`. SIGHUP, SIGTERM or losing the
   terminal writes recovery files.
2. **Running work is killed silently.** Closing with a live Claude process or a shell job asks
   first.
3. **Claude Code's own files are touched.** Nothing is written under `~/.claude` or a project's
   `.claude/`. Tracking travels only on the command line and in the environment (AD-004).
4. **Keystrokes land in the wrong place.** One routing function decides every key's single
   destination. Only the visible tab's PTY ever receives keys.
5. **The saved layout is corrupted or blocks launch.** Writes are atomic (temp file plus rename).
   An unreadable file is set aside. A second instance never writes.
6. **A tracking hook blocks or alters a Claude session.** `omt hook` prints nothing, exits 0
   within 1 s, and is registered in exec form with `"timeout": 2`.

## Architecture decisions (AD-NNN in `.specs/STATE.md`)

- **AD-001 to AD-005:** above.
- **AD-006:** every rule that changes an outcome lives in a module with no terminal or PTY I/O,
  and is covered by `cargo test`. That covers key routing, close questions, the Claude state
  reducer, ordering, editor commands, save guards and host-mode transitions. `src/app.rs`
  wires these rules to I/O and should hold none of them.
- **AD-007:** Linux and macOS are both supported. The OS-specific code is `src/pty/linux.rs` and
  `src/pty/macos.rs`.

## Implementation decisions made during the build

| Decision | Why | Where |
| --- | --- | --- |
| Stack: ratatui 0.30 + crossterm, alacritty_terminal 0.26 for VT parsing, portable-pty, syntect, `ignore`, crossbeam-channel, signal-hook | mature, fast; alacritty's parser handles kitty keyboard, mouse modes and scrollback | `Cargo.toml` |
| One main thread owns all state; helper threads only read and send (input, PTY readers, hook socket, signals, layout saver) | no locks around app state | [architecture.md](architecture.md) |
| Draw at most every 16 ms, only when dirty; drain PTY output with an 8 ms budget per loop | keeps keys live under floods (criterion 20) | `App::event_loop` |
| Claude integration through `--session-id`, `--settings <inline JSON>` with hooks, `--resume`, and the env vars `OMT_SOCKET` and `OMT_TAB` | verified in a sandbox not to touch the user's settings | [claude-integration.md](claude-integration.md) |
| Hooks are registered in exec form (`command` = omt's path, `args: ["hook"]`), `timeout: 2`, `onFailure: "continue"` | no shell; a missing binary can't exit 2 and block. `onFailure` needs Claude Code 2.1.295 or later (checked against the hooks docs) | `claude::hook_settings` |
| After `/clear` (a new session id), a tab that ever got a prompt resumes the new id | criterion 38 is about the tab, not the id (review finding 1) | `claude::reduce` |
| The layout is saved on a background thread; quitting waits at most 2 s for the last write | an fsync stalled the UI for seconds under disk load (WSL2); temp file plus rename keeps the old layout if cut short | `layout::Saver` |
| The host always reports clicks and the wheel (`?1000h` + SGR `?1006h`); drag and motion only when the visible program asks | the wheel scrolls output for programs that asked for no mouse; text selection needs Shift | `hostmodes` |
| Kitty keyboard flags are mirrored with `CSI = flags ; 1 u` (set, not push), and reset to 0 on leaving | omt runs on the alternate screen, which keeps its own flag stack | `hostmodes` |
| A key release (kitty event type 3) reaches a program only when that key's press did | otherwise releases of `ctrl+b` command keys leaked into shells (review finding 2) | `keys::Router`, `input::key_id` |
| One file is held by at most one tab across all workspaces | two buffers would share one recovery file and lose edits (review finding 3) | `App::open_file` |
| Editor counts are capped at 10,000; stuck motion, undo and redo loops stop early | a huge count froze omt, so SIGTERM couldn't save edits (review finding 4) | `editor::MAX_COUNT` |
| `cw` on a word changes to the end of that word; on a blank it acts like `dw` (Vim's default `cpoptions`) | criterion 54, "as in Vim" | `editor` |
| `:w` writes through a temp file and renames it over the target (following symlinks, keeping mode and owner) | a failed write keeps the old content. A known gap remains: the fallback path (judge F2) | `fileview::write_in_place` |
| Conflict detection compares content hashes (sha256), not mtime and size | a same-second, same-length rewrite must still be caught (criterion 59) | `fileview` |
| The file tree and the visible file are polled every 1 s, not watched with inotify | works on filesystems that report no changes (criterion 46) | `App::poll_files` |
| Files over 10 MiB, or that are not UTF-8 or contain NUL, are shown as a notice and can't be edited | criterion 48 | `buffer::load` |
| Recovery files are written on SIGHUP, SIGTERM and input EOF, before any terminal I/O | the terminal may already be gone | `App::on_signal` |
| Tests set `LANG=C.UTF-8` | bash dropped multibyte characters without it (looked like a redraw bug) | `tests/common` |
