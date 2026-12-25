# Architecture

## One process, one owner of state

`omt` is a single process. The main thread owns all application state (`App` in `src/app.rs`).
Helper threads never touch that state; they only send events on crossbeam channels.

| Thread | Sends | Source |
| --- | --- | --- |
| `input` | `InputEvent` (keys, pastes, mouse) | reads fd 0 with `poll`, parses with `input::InputParser`; a lone ESC is flushed after 25 ms; EOF sends `INPUT_CLOSED` on the signal channel |
| `pty-<id>` (one per shell or Claude tab) | `PtyEvent::Output(id, bytes)`, `Closed(id)` | `pty::Pty::spawn` |
| `hook-socket` | a `Received` hook event per line | unix socket `$XDG_RUNTIME_DIR/oh-my-term/<pid>.sock` (`claude::listen`) |
| `signals` | SIGWINCH, SIGTERM, SIGHUP | signal-hook |
| `layout-saver` | nothing; writes `layout.json` | `layout::Saver` |

The event loop (`App::event_loop`):
1. Handle signals, input and hook events, then drain PTY output for at most 8 ms.
2. Run a 500 ms tick: shell tab titles, and every second the file tree and visible-file poll.
3. Sync the host terminal's keyboard and mouse modes.
4. Draw if anything is dirty and 16 ms have passed since the last frame.
5. Otherwise block on `select!` until the next event or deadline.

## Modules

Rule (AD-006): **logic lives in modules with no I/O and has tests there.** `app.rs` and `ui.rs`
are the wiring.

| Module | Owns | I/O? |
| --- | --- | --- |
| `main.rs` | arguments (`--version`, `--help`, `hook`), refusals ("not a terminal", "already inside oh-my-term") | yes |
| `app.rs` | `App`: the event loop and everything wired together (tabs' bodies, modals, sidebar focus, layout save and restore, recovery questions, mouse) | yes; due to be split (judge F1) |
| `ui.rs` | drawing: tab bar, sidebar (Workspaces, Claude, Files boxes), content area, status line, modals; `areas()` layout math | draws only |
| `model.rs` | workspaces, tabs, the active indexes, close and quit questions, title cutting | no |
| `keys.rs` | `Router`: the single destination of every key, paste and mouse event given the focus; the `ctrl+b` command table; `HELP` | no |
| `input.rs` | byte parser: CSI, SS3, Alt, UTF-8 split across reads, bracketed paste, kitty CSI-u keys and releases, SGR mouse; `key_id` | no |
| `term.rs` | `Screen`: one tab's VT emulation (alacritty_terminal), scrollback of 10,000 lines, drawing the grid into a ratatui buffer, `modes()` the program asked for | no |
| `pty.rs` | spawning a child in a PTY, resize, write, terminate (SIGHUP to the group, then kill), foreground job and cwd via `/proc` (`pty/linux.rs`) or libproc (`pty/macos.rs`) | yes |
| `claude.rs` | Claude tab state reducer, restart and notice rules, hook settings JSON, `omt hook`, the hook socket | the reducer has none; the hook and socket parts do |
| `hostterm.rs` | entering and leaving raw mode and the alternate screen; panic-safe restore | yes |
| `hostmodes.rs` | which kitty and mouse modes the host is in for the visible tab; encoding a host mouse event for the tab's program | no |
| `layout.rs` | `layout.json` schema, load (bad file set aside), atomic save, `layout.lock`, background `Saver` | yes |
| `recovery.rs` | recovery files for unsaved edits | yes |
| `files.rs` | the file tree: listing with ignore rules, ordering, open directories, rows | reads dirs |
| `buffer.rs` | `TextBuf`: lines plus line ending (LF or CRLF) plus final newline, byte-exact round trip; loading with the size and binary guards | reads files |
| `editor.rs` (+ `editor/tests.rs`) | the modal editor: modes, motions, operators, register, undo, search, `:` commands; returns an `Outcome` | no |
| `highlight.rs` | syntect highlighting, lazy, with a checkpoint every 64 lines | no |
| `fileview.rs` | a file tab: editor plus highlighter plus disk state (hash, stamp, deleted, conflict), draw, poll, write, reload | yes |

## How a key travels

```
host bytes -> input thread (InputParser) -> InputEvent
  -> App::on_input -> Router::route(focus, event) -> Route
       Process(bytes)    -> visible tab's PTY, unchanged
       Command(c)        -> App::command (after ctrl+b)
       Focused(key)      -> modal / sidebar / scroll mode / file editor / ended Claude tab
       Mouse(m)          -> App::mouse (to the program, or wheel scrolling)
       Drop / Unknown    -> nothing / "unknown key: ctrl+b X"
```

The focus is computed fresh for each event (`App::focus`), in this order:
1. a modal;
2. the sidebar;
3. scroll mode;
4. the visible tab's content (`Process`, `Ended`, `File` or `Empty`).

## Bodies of tabs

`model::Tab` is the data the model knows (id, kind, cwd). The live part is `App::bodies[id]`:
- `Body::Proc(Proc { pty, screen, spawned_at })` for a shell or Claude tab;
- `Body::File(FileView)` for a file tab.

A Claude tab whose process exited keeps its `Proc` with `pty: None`.
