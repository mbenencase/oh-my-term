# Terminal core: tabs, workspaces, Claude sessions, files and a modal editor

**Approved**: 2026-12-21 - user: "PLan is approved and you can implement it."
**Settled mid-build:** after the break round, 2026-12-21 - keys and mouse: "Mirror visible tab (Recommended)"; Claude state: "Apply all (Recommended)"; failed resume: "Keep id, offer both (Recommended)" - criteria 2, 19, 32, 37, 38, 62-64 changed accordingly
**Review:** sent at fe2a26b
**Fix pass:** done - (1) a new session id after /clear keeps the tab's conversation, so Enter resumes it; (2) a key release reaches a program only when its press did; (3) a file open in any workspace is shown there instead of opened twice; (4) counts are capped at 10000 and motion, undo and redo loops stop when nothing moves; (5) cw stops at the end of the word under the cursor
**Break the plan:** round 1 - critical: 0, high: 8 - returned after the approval; (1) a resume of a session moved to the background exits 1 and the id was then dropped: asked, criteria 38 and 32 (session-id gate) changed; (2, 3) the state was wrong under parallel subagents, long approved tools, denials that keep the turn and compaction: asked, criterion 32 changed and criterion 64 added; (4) the hook path breaks when the binary is rebuilt under a running `omt`: criterion 29 now resolves the path without ` (deleted)` and uses the exec form with no shell, so a missing binary can only fail, never block; (5) Shift+Enter and the wheel did not reach Claude as in bare WezTerm: asked, criteria 62 and 63 added, A3 and the Mouse row of Out of scope replaced; (6) a leaked `OMT_SOCKET` refused to start outside omt: criterion 10 now refuses only when that socket answers; (7) background and stopped jobs were killed without a question: criteria 15, 18 and 27 now count every process of the tab's session; (8) recovery files for a deleted file or a second instance had no route back, and a closed terminal fails every write: criterion 43 writes recovery before any terminal I/O and ignores its errors, criterion 61 also offers recovery at launch for files no tab holds

## Problem

Working with several Claude Code sessions across several projects takes one host-terminal tab per
shell and per session. Nothing says which session is working and which one is waiting on the
user, so the user cycles through tabs to find the stuck one. Looking at a file a session just
changed, or fixing a line in it, means leaving for another program or starting an editor in yet
another tab. The grouping of tabs by project lives only in the user's head and is rebuilt by hand
after every restart. The user pays for it in attention and in sessions that sit blocked unnoticed.

Evidence: the request gives none beyond naming `herdr` as the kind of tool wanted; `herdr 0.7.5`
is installed on this machine.

When this ships: from one `omt` window the user opens shells and Claude Code sessions in tabs
grouped by workspace, sees at a glance which session needs them, opens any file of the workspace
and edits it with Vim keys without leaving, and finds the same workspaces and tabs after a
restart. It draws its first frame within 100 ms and stays responsive under heavy output.

## Must never

| Must never | Mechanism | Criterion |
| --- | --- | --- |
| unsaved edits are lost: closing a tab, a workspace or the app with a modified file asks first, and a file changed on disk since it was opened is not overwritten without asking | close rules in `model` refuse or ask while a buffer is modified; `editor` compares the file on disk with what it read before every write; a failed write keeps the buffer; an orderly signal writes recovery files | 60, 18, 27, 59, 58, 61 |
| running work is killed silently: closing a tab or a workspace, or quitting, while a Claude session or a shell command is running asks first | close rules in `model` ask whenever a Claude process is alive or a shell has a foreground job | 15, 18, 27 |
| Claude Code's own files are touched: nothing is written under `~/.claude` or a project's `.claude/`; state tracking is passed only on the command line of sessions oh-my-term starts | `claude` builds argv and env only (`--session-id`, `--settings <inline JSON>`, `--resume`, `OMT_SOCKET`, `OMT_TAB`); it holds no file write | 31 |
| keystrokes land in the wrong place: keys typed into a prefix command, a dialog or the editor never leak into a shell or Claude, and input only goes to the visible tab | one routing function in `keys` decides the single destination of every key from the focus state; only the visible tab's PTY is ever a destination | 22 |
| the saved layout is corrupted or blocks launch | `layout` writes a temp file, fsyncs and renames; an unreadable file is renamed aside; a second running instance never writes | 39, 41, 42 |
| a tracking hook blocks, delays or alters a Claude session (added by the plan - approved, Q13) | `omt hook` prints nothing and exits 0 on every path within 1 s; each hook entry carries `"timeout": 2`; the hook is registered in exec form, so a missing binary fails without exit code 2 | 35, 29 |

## External behavior

Claude Code is the only third party. Installed version: 2.1.354. Spikes ran on 2026-12-21 in a
scratch folder with a logging hook script; nothing of the spike is in the repo.

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| `claude --settings '<inline JSON with hooks>'` runs those hooks for that session only and writes nothing to the user's settings | sandbox | 2026-12-21: `claude -p` and an interactive run with 10 hook events passed inline; `sha256sum ~/.claude/settings.json` identical before and after; doc: [CLI reference](https://code.claude.com/docs/en/cli-reference.md) `--settings` "override the same keys ... but most lists merge" |
| a hook process inherits the environment of the `claude` process, and receives `session_id` and `hook_event_name` as JSON on stdin | sandbox | 2026-12-21: `OMT_TAB=tab-7 claude ...` - every logged event carried `OMT_TAB=tab-7`; doc: [hooks](https://code.claude.com/docs/en/hooks.md) "A hook process inherits the parent environment" |
| `--session-id <uuid>` makes that uuid the session id the hooks report | sandbox | 2026-12-21: started with `4db2e58b-...`, all four events reported it |
| `--resume <uuid>` continues that conversation with the same id and reports `SessionStart` `source: resume`; it finds the session from another directory too | sandbox | 2026-12-21: resumed run answered with the earlier turn's word; a run from a different cwd resumed it as well; doc: CLI reference `--resume` "searches the current project directory ... then every other project" |
| `--resume <unknown uuid>` in `-p` mode prints `No conversation found with session ID: <uuid>` and exits; what the interactive mode shows instead (a picker or an exit) was not observed | sandbox | 2026-12-21, `-p` only; criterion 38 holds for both outcomes |
| interactive order of events for a turn with a tool that needs approval: `SessionStart` -> `UserPromptSubmit` -> `PreToolUse` -> `PermissionRequest` (43 ms later, the prompt on screen) -> `Notification` `permission_prompt` (about 6 s later) -> `PostToolUse` (after approval) -> `Stop` | sandbox | 2026-12-21: interactive run under tmux, `--permission-mode manual`, prompt "run touch spikefile" |
| a `PermissionRequest` hook that prints nothing leaves the permission prompt as it is | sandbox | same run: the prompt stayed on screen and was answered by hand |
| no hook fires while a startup dialog is open; in a folder not yet trusted every settings hook is held back until the trust dialog is accepted | sandbox | same run: the "Allow external CLAUDE.md file imports?" dialog was open for 9 s with zero events; `SessionStart` arrived after it was answered; doc: hooks, "Workspace trust" |
| `/clear` keeps the process and changes the session id: `SessionEnd` `reason: clear`, then `SessionStart` `source: clear` with a new id | sandbox | same run: `48cb7ebc` -> `dd934df2` |
| exiting fires `SessionEnd` (`prompt_input_exit`) and the process ends | sandbox | same run |
| `Interrupt` fires when Esc ends a turn or a permission dialog is denied (`reason: permission_denied`); `Stop` does not fire then; needs Claude Code 2.1.335 or later | doc | [hooks](https://code.claude.com/docs/en/hooks.md) "Interrupt", "Stop" |
| `AskUserQuestion` and `ExitPlanMode` are tool calls that wait for the user; `PreToolUse` fires before every tool call with `tool_name` | doc | hooks, "Tools that require user interaction", "PermissionRequest" |
| `Stop` fires for the main agent only; hooks also fire inside subagents; `PermissionRequest` input has `tool_name` and no `tool_use_id` | doc | hooks, "Stop", "Hook locations", "PermissionRequest input" |
| a command hook that exits 0 with empty stdout makes no decision; a hook past its `timeout` is cancelled and renders no decision; `SessionEnd` hooks share 1.5 s | doc | hooks, "Exit code output", "Timeouts" |
| an organization's `allowManagedHooksOnly` blocks hooks that are not managed, so no event ever arrives | doc | hooks, "Hook locations"; consequence carried by the `started` state in criterion 32 |

## Shape

The repository holds no code, so nothing is reused from it; the terminal drawing, PTY handling
and VT emulation are reused from crates (door 1) instead of written. Every rule that changes an
outcome - where a key goes, when a close asks, how a Claude event changes a state, how the file
tree is ordered and filtered, what an editor command does, what a save refuses - runs in modules
that touch no terminal and no PTY and are covered by `cargo test`; drawing is asserted against
ratatui's in-memory backend, and the whole binary is driven through a real PTY by tests that read
its screen back through the same VT emulator.

1. host terminal bytes -> `input` (new) - decodes keys, pastes and resizes
2. `keys` (new) - prefix state machine and focus routing: decides the one destination of each key - a command, a dialog, the sidebar, scroll mode, the editor, or the visible tab's PTY
3. `model` (new) - workspaces, tabs, focus; applies commands; decides when a close asks
4. `pty` (door 1) - one PTY per shell or Claude tab; writes the routed bytes, a reader thread per PTY hands output on
5. `term` (door 1) - VT emulation per tab: the grid, the alternate screen and 10,000 lines of scrollback
6. `claude` (new) - builds argv and env for a Claude tab; `omt hook` (run by Claude Code) sends each event to the socket; a reducer turns events into the tab's state
7. `files` (new) - lists the tree (order, ignore rules), loads a file behind its guards, notices changes on disk
8. `editor` (new) - the modal engine over a buffer; the save rules
9. `layout` (door 2) - serialises and restores workspaces and tabs; atomic write, lock; recovery files (door 3)
10. `ui` (new) - draws tab bar, sidebar, content and status line from the model, only when something changed and at most 60 times a second -> host terminal

```mermaid
flowchart LR
    HT[host terminal]
    IN["input (new)"]
    K["keys (new)"]
    M["model (new)"]
    P["pty (door 1)"]
    T["term (door 1)"]
    CC[claude process]
    H["omt hook (new)"]
    C["claude (new)"]
    F["files (new)"]
    E["editor (new)"]
    L["layout (door 2)"]
    U["ui (new)"]
    HT -->|1. keys, paste, resize| IN
    IN -->|2. route| K
    K -->|3. command| M
    K -->|4. bytes for the visible tab| P
    K -->|8. editor keys| E
    P -->|5. output| T
    CC -. runs .-> H
    H -->|6. event over socket| C
    C -->|6. state| M
    M -->|4. spawn, resize, end| P
    M -->|7. open, list| F
    F -->|8. buffer| E
    M -->|9. save, restore| L
    E -->|9. recovery| L
    M -->|10. frame| U
    T -->|10. grid| U
    E -->|10. buffer view| U
    U -->|10. bytes| HT
```

**Changes underneath**

| Front | What changes |
| --- | --- |
| shared code | none - nothing existing changes: the repository holds no code |

```mermaid
erDiagram
    Layout ||--o{ Workspace : "holds, in order"
    Workspace ||--o{ Tab : "holds, in order"
    Tab ||--o| Process : "shell or claude, in a PTY"
    Tab ||--o| ClaudeSession : "when it is a Claude tab"
    Tab ||--o| FileBuffer : "when it is a file tab"
    FileBuffer ||--o| RecoveryFile : "written on SIGHUP or SIGTERM"
```

New: all of them. `Layout` (door 2) and `RecoveryFile` (door 3) are stored on disk; `Process`,
`ClaudeSession` state and `FileBuffer` live only while `omt` runs. One-way constraints:
`layout.json` carries `"version": 1` (door 2).

The state of a Claude session (criterion 32). `started` is a process that has reported nothing
yet: a startup or trust dialog is open, or hooks are blocked.

```mermaid
stateDiagram-v2
    [*] --> started : tab opened, process spawned
    started --> idle : SessionStart
    idle --> working : UserPromptSubmit
    working --> needs_you : PermissionRequest, question tool, blocking Notification
    needs_you --> working : PostToolUse of the pending tool, UserPromptSubmit
    needs_you --> idle : Interrupt, Stop, StopFailure (tab visible)
    needs_you --> done : Interrupt, Stop, StopFailure (tab hidden)
    working --> idle : Stop, StopFailure, Interrupt (tab visible)
    working --> done : Stop, StopFailure, Interrupt (tab hidden)
    done --> idle : the tab becomes visible
    done --> working : UserPromptSubmit
    idle --> idle : SessionStart with a new id (/clear, /resume)
    started --> ended : process exits
    idle --> ended : process exits
    working --> ended : process exits
    needs_you --> ended : process exits
    done --> ended : process exits
    ended --> started : Enter on the notice
    ended --> [*] : tab closed
```

A file buffer (criteria 58-61):

```mermaid
stateDiagram-v2
    [*] --> clean : file opened
    clean --> modified : an edit
    modified --> clean : :w succeeds, undo back to the saved text, :e!
    clean --> clean : file changes on disk (reloaded)
    modified --> conflicted : file changes on disk
    conflicted --> clean : :w! or :e!
    modified --> [*] : :q!, or "y" on the discard question
    conflicted --> [*] : :q!, or "y" on the discard question
    clean --> [*] : :q, ctrl+b x
    modified --> recovered : SIGHUP or SIGTERM writes a recovery file
    conflicted --> recovered : SIGHUP or SIGTERM writes a recovery file
    recovered --> modified : "y" when the file is next opened
    recovered --> clean : "n" when the file is next opened
```

## Surface

None - nothing consumed outside over a route: this is a terminal program with no network
interface. Its command line and exit statuses, the `omt hook` command that Claude Code runs and
the local socket line are specified in Criteria (S1, S4), and the names a user or a script types
are door 4.

## Landing

| One-way door | Literal shape | Alternative rejected |
| --- | --- | --- |
| 1. the runtime stack | Rust, edition 2024, one binary crate `oh-my-term` that builds `omt`; `ratatui` 0.30 with `crossterm` 0.29 for drawing and input; `portable-pty` 0.9 for PTYs; `alacritty_terminal` 0.26 for VT emulation, used only inside `term`. Repo commands: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `cargo build --release` | Go with bubbletea - no Go toolchain on this machine and no VT emulator of the same maturity; the `vt100` crate - smaller escape-sequence surface and unproven against the 100 MB budget; writing the VT parser here - months of edge cases before a first tab |
| 2. the layout file | `$XDG_STATE_HOME/oh-my-term/layout.json` (default `~/.local/state/oh-my-term/layout.json`): `{"version":1,"active_workspace":0,"sidebar_visible":true,"workspaces":[{"name":"oh-my-term","dir":"/abs/dir","active_tab":0,"tabs":[{"kind":"shell","cwd":"/abs/dir"},{"kind":"claude","cwd":"/abs/dir","session_id":"<uuid>","has_conversation":true},{"kind":"file","path":"/abs/file"}]}]}`; a reader that meets another `version` sets the file aside (criterion 41); beside it `layout.lock`, held with `flock` while an instance owns the layout | one file per workspace - a crash between two writes leaves an order nobody saved; no `version` field - the first schema change could not tell old from new |
| 3. recovery files | `$XDG_STATE_HOME/oh-my-term/recovery/<sha256 of the absolute path>.json`, mode `0600` in a `0700` directory: `{"version":1,"path":"/abs/file","saved_at":"<RFC 3339>","content":"<the buffer>"}` | Vim-style `.swp` beside the file - litters the user's repositories and shows up in `git status` |
| 4. the names a user types and scripts | the binary `omt`; the prefix `ctrl+b`; the environment variables `OMT_SOCKET` and `OMT_TAB` | `oh-my-term` as the binary - eleven characters for the most typed command |

- Nothing else in this change is hard to reverse

## Criteria

Every screen below is described by what the user can see and do; where things sit is the
builder's call. All of them hold at 80x24 and at 200x50.

### S1: A shell in a tab (P1)

Running `omt` gives a working shell inside one tab, fast, and quitting gives the terminal back.

**Acceptance Criteria**

1. WHEN the user runs `omt` in a terminal with no saved layout THEN the system SHALL show one workspace, named after the basename of the current directory, holding one shell tab that runs `$SHELL` (or `/bin/sh` when unset) in that directory, with keyboard focus in the tab
2. WHILE a shell or Claude tab is visible and nothing else has focus, the system SHALL send every key and pasted text to that tab's process unchanged, except `ctrl+b`
   - `ctrl+c` -> the foreground job gets SIGINT and `omt` keeps running; `ctrl+d` at an empty prompt -> the shell exits; a 3-line bracketed paste -> arrives as one paste, not three commands; `ctrl+b ctrl+b` -> the process receives the single byte `0x02`
3. The system SHALL draw what the tab's process draws: 24-bit colour, bold, italic, underline, reverse, wide characters, the cursor's position and visibility, and the alternate screen
   - `printf '\e[38;2;255;0;0mred\e[0m'` -> `red` in rgb(255,0,0); `printf '日本'` -> four cells; a full-screen program that exits -> the shell's earlier screen is back
4. WHEN the host terminal is resized, or the sidebar is shown or hidden, THEN the system SHALL resize every tab's PTY to the content area so that `stty size` in a tab prints the rows and columns drawn for it
5. IF the host terminal is smaller than 40 columns by 8 rows THEN the system SHALL show only `terminal too small - need 40x8` and keep every tab's process running
6. WHEN the user presses `ctrl+b q` and nothing needs confirming (criterion 18) THEN the system SHALL end every tab's process, leave the alternate screen, show the cursor, restore the terminal modes it found, and exit with status `0`
7. IF `omt` panics or receives SIGTERM or SIGHUP THEN the system SHALL restore the host terminal's modes before the process ends
   - after `kill -TERM <pid>` the host shell echoes typed characters and its prompt is on the main screen
8. WHEN `omt` starts THEN the system SHALL write its first complete frame within 100 ms of process start (release build)
9. WHILE no tab produces output, no key arrives and no file or state changes, the system SHALL write zero bytes to the host terminal
   - 2 s idle with a shell at its prompt -> 0 bytes read from `omt`'s output
10. IF `omt` is started with stdin or stdout not a terminal, inside one of its own tabs (`OMT_SOCKET` names a socket that accepts a connection; a stale value is ignored), or with an unknown argument THEN the system SHALL draw nothing, print one message on stderr and exit non-zero; `omt --version` and `omt --help` print to stdout and exit `0`
    - `omt < /dev/null` -> `omt: not a terminal`, exit 1; `omt` typed in a tab of `omt` -> `omt: already inside oh-my-term`, exit 1; `omt --frobnicate` -> the usage text, exit 2; `omt --version` -> `omt <version>`, exit 0; `omt --help` -> the usage text, exit 0

### S2: Tabs (P1)

The user opens, switches and closes tabs; a close never ends running work without asking.

**Acceptance Criteria**

11. WHEN the user presses `ctrl+b c` THEN the system SHALL open a shell tab in the active workspace's directory, after the last tab, and show it
12. The system SHALL show, for the active workspace, every tab in order with its position counted from 1, a title and which one is visible: a shell tab is titled with the name of its foreground process (`bash`, `cargo`), a Claude tab `claude`, a file tab the file's name followed by ` [+]` while it is modified; a title longer than 20 characters is cut with `…`
13. WHEN the user presses `ctrl+b n`, `ctrl+b p` or `ctrl+b 1` to `ctrl+b 9` THEN the system SHALL show the next tab, the previous tab (both wrapping around) or the tab at that position; IF no tab is at that position THEN it SHALL change nothing and show `no tab <n>` in the status line
14. WHEN the user presses `ctrl+b x` on a tab with nothing running and nothing unsaved THEN the system SHALL close it, end its process, and show the tab that was on its left, or the new first tab
15. IF the tab being closed holds a Claude process that is alive, or a shell whose session holds any process besides the shell itself (a foreground, background or stopped job) THEN the system SHALL ask `Close tab? <name> is still running (y/n)`; `y` closes it and ends the process; any other key keeps the tab and reaches no process
    - shell at its prompt -> closes without asking; shell running `sleep 100` -> asks, naming `sleep`; `sleep 100 &` or a `ctrl+z`-stopped `vi` at the prompt -> asks, naming it; Claude tab `started`, `idle`, `working`, `needs you` or `done` -> asks; Claude tab `ended` -> closes without asking
16. WHEN a shell tab's process exits by itself THEN the system SHALL close that tab as in criterion 14, without asking
17. WHEN the last tab of a workspace closes THEN the system SHALL keep the workspace and show `No tabs - ctrl+b c shell · ctrl+b a Claude · ctrl+b e files` in the content area
18. IF the user presses `ctrl+b q` while any tab in any workspace holds a live Claude process, a shell with any job (criterion 15) or a modified file THEN the system SHALL ask `Quit? <n> running, <m> unsaved (y/n)`; `y` quits as in criterion 6 and discards the unsaved edits; any other key returns with nothing closed
    - 1 Claude session and 1 `sleep` in another workspace, 1 modified file -> `Quit? 2 running, 1 unsaved (y/n)`; nothing running or unsaved -> quits without asking
19. The system SHALL keep the last 10,000 lines that scrolled off each shell or Claude tab; WHEN the user presses `ctrl+b [` THEN it SHALL enter scroll mode, where `k`/`j` move one line, `ctrl+u`/`ctrl+d` half a screen, `g`/`G` to the oldest line and the live screen, `q` or `esc` leave, the status line shows `scroll <line>/<total>`, no key reaches the process and new output does not move the view
20. WHEN a tab's process writes 100 MB of text THEN the system SHALL have consumed all of it within 5 s, write at most 60 frames a second to the host terminal meanwhile, and show the effect of a key pressed during the flood (`ctrl+b n`) within 100 ms (release build)
21. IF the key after `ctrl+b` is not a command THEN the system SHALL show `unknown key: ctrl+b <key>` in the status line and send nothing to any process; `esc` after `ctrl+b` cancels silently; `ctrl+b ?` shows every command with its key until any key is pressed
22. The system SHALL give every key exactly one destination, decided from the focus state alone: WHILE a prefix is pending, a question or prompt is open, the sidebar has focus, scroll mode is on, the help is shown, a file tab is visible or an `ended` notice is shown, no byte SHALL reach any process; and bytes SHALL only ever be written to the visible tab's process
    - question open, user types `rm -rf x` and Enter -> the shell under it receives nothing; file tab in insert mode, user types `ls` -> the text enters the buffer and no shell receives it; a paste while the sidebar has focus -> dropped

### S3: Workspaces and the sidebar (P1)

The user groups tabs by project directory and moves between the groups.

**Acceptance Criteria**

23. WHEN the user presses `ctrl+b b` THEN the system SHALL show or hide a sidebar holding three lists - the workspaces (name, number of tabs, number of Claude sessions in `needs you` or `done`), the Claude sessions of every workspace, and the file tree of the active workspace's directory - and give the content area the remaining width
24. WHEN the user presses `ctrl+b w` THEN the system SHALL show the sidebar and move focus to the workspace list, where `j`/`k` move the selection, `enter` switches to the selected workspace and returns focus to its active tab, `n` creates one, `x` closes the selected one, and `esc` returns focus to the tab
25. WHEN the user presses `n` in the workspace list THEN the system SHALL ask `Workspace directory:` (prefilled with the active workspace's directory) and then `Workspace name:` (prefilled with that directory's basename), create the workspace with one shell tab in that directory, and switch to it; `esc` at either prompt creates nothing
    - `~/proj` -> the home directory's `proj`; a relative path -> resolved against the active workspace's directory; a path that is not a directory -> the prompt stays open with `not a directory: <path>`; an empty name -> the basename; a name and directory another workspace already has -> allowed
26. WHEN the user switches workspace THEN the system SHALL show that workspace's tabs with the tab that was visible there last, and keep every other workspace's processes running and their output consumed
27. WHEN the user presses `x` on a workspace THEN the system SHALL close it and end its processes; IF it holds a live Claude process, a shell with any job (criterion 15) or a modified file THEN it SHALL first ask `Close workspace <name>? <n> running, <m> unsaved (y/n)`; IF it is the only workspace THEN it SHALL refuse with `cannot close the last workspace - ctrl+b q quits`
28. The system SHALL list workspaces in the order they were created, and Claude sessions by workspace order, then tab order

### S4: Claude Code sessions (P1)

One key starts a Claude session in a tab; a list shows every session and what it is doing.

**Acceptance Criteria**

29. WHEN the user presses `ctrl+b a` THEN the system SHALL open a Claude tab in the active workspace that runs `claude --session-id <new v4 uuid> --settings <inline JSON>` in the workspace's directory with `OMT_SOCKET` and `OMT_TAB` set, and show it; the inline JSON registers, in the exec form with no shell (`"command"` the path, `"args": ["hook"]`), the path of the running `omt` read at its start with any ` (deleted)` suffix removed, with `"timeout": 2`, for `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `PostToolUseFailure`, `Notification`, `Stop`, `StopFailure`, `Interrupt` and `SessionEnd`
    - `omt` installed at a path with a space or a `(` -> the hook still runs; the binary rebuilt while `omt` runs -> new tabs still name the path, not `<path> (deleted)`; the binary missing -> the hook fails without exit code 2, and nothing is blocked
30. IF `claude` is not on `PATH` THEN the system SHALL open no tab and show `claude not found on PATH` in the status line
31. The system SHALL NOT create, modify or delete any file under `~/.claude`, `~/.claude.json` or any `.claude/` directory, except a `:w` the user types on a file they opened there
    - with `HOME` pointed at a temp directory: start, end, resume and close a Claude tab, quit and relaunch -> the hash of every file under `~/.claude` and `<workspace>/.claude` is unchanged
32. The system SHALL hold one state per Claude tab, changed only by these events for that tab:
    - an event other than `SessionStart` whose `session_id` is not the tab's -> ignored; `SessionStart` with `source` `compact` -> ignored
    - process spawned -> `started`; `SessionStart` -> `idle`; `UserPromptSubmit` -> `working`
    - `PermissionRequest`; `PreToolUse` with `tool_name` `AskUserQuestion` or `ExitPlanMode`; `Notification` of type `permission_prompt`, `elicitation_dialog`, `elicitation_url_dialog` or `agent_needs_input` -> `needs you`, remembering the tool's name and `agent_id` when there are
    - any other `PreToolUse` -> `working`, unless the state is `needs you`, which stays
    - `PostToolUse`, `PostToolUseFailure` -> `working`; while `needs you` with a remembered tool, only one with that tool's name and the same `agent_id` (both absent counts as the same)
    - `Stop`, `StopFailure`, `Interrupt` -> `idle` when the tab is visible, `done` when it is not; `done` -> `idle` when the tab becomes visible
    - `SessionEnd`, other `Notification` types, unknown events -> unchanged; process exit -> `ended`
    - `PermissionRequest(Bash)` then `PostToolUse(Read)` -> still `needs you`, then `PostToolUse(Bash)` -> `working`; `PermissionRequest(Bash, agent a)` then `PostToolUse(Bash, agent b)` -> still `needs you`; `PreToolUse(Bash)` arriving after its own `PermissionRequest` -> still `needs you`; `PermissionRequest` then `Interrupt` -> `idle`; `Stop` in a hidden tab -> `done`, then showing the tab -> `idle`; `SessionStart(compact)` while `working` -> `working`; `Stop` from another session id -> unchanged; no event at all (trust dialog open, or hooks blocked) -> `started` until the process exits
33. WHEN the user presses `ctrl+b s` THEN the system SHALL show the sidebar and move focus to the Claude sessions list: one row per Claude tab of every workspace with the workspace's name, the tab's position and its state as one of `started`, `working`, `needs you`, `done`, `idle`, `ended`; `j`/`k` move, `enter` switches to that workspace and tab, `esc` returns focus; with no Claude tab it shows `No Claude sessions - ctrl+b a starts one`
34. WHEN a Claude tab's state changes THEN the system SHALL change the marker and colour on its tab label and on its sessions-list row, and the count on its workspace's row, in the next frame; it SHALL NOT write BEL to the host terminal, neither for a state change nor when a tab's process rings the bell
35. WHEN Claude Code runs `omt hook` THEN the system SHALL write the one line `{"tab":"<OMT_TAB>","event":<the JSON read from stdin>}` to the unix socket `OMT_SOCKET`, print nothing on stdout or stderr, and exit `0` within 1 s on every path
    - socket file gone -> 0, silent; nobody accepting -> 0 within 1 s; stdin not JSON -> 0, silent; `OMT_SOCKET` unset -> 0, silent
36. IF a line received on the socket is not valid JSON, names a tab that does not exist, or names a tab that is not a Claude tab THEN the system SHALL drop it and change nothing; the socket SHALL be `$XDG_RUNTIME_DIR/oh-my-term/<pid>.sock` (`/tmp/oh-my-term-<uid>/<pid>.sock` when the variable is unset), its directory `0700` and the socket `0600`, and removed when `omt` exits
37. WHEN a Claude tab's process exits THEN the system SHALL keep the tab, set it to `ended`, and show `Claude session ended - press Enter to resume` under its last screen; `enter` runs `claude --resume <the tab's session id> --settings <inline JSON>` in the same directory in that tab; every other key except the `ctrl+b` commands does nothing
38. WHEN a `SessionStart` arrives with a session id different from the tab's THEN the system SHALL make it the tab's session id; IF the tab never received a `UserPromptSubmit` THEN the notice SHALL read `Claude session ended - press Enter to start a new one` and `enter` SHALL run `claude --session-id <new v4 uuid>` instead; IF a resumed `claude` exits within 5 s having sent no `SessionStart` THEN the notice SHALL read `Claude could not resume this session (it may be running in the background) - Enter retries, n starts a new one`, keep the session id, and replace it only when the user presses `n`
    - `/clear` in a session, then quit Claude, then `enter` -> resumes the id that `/clear` created, not the first one

### S5: The layout comes back (P1)

After a quit and a relaunch the same workspaces and tabs are there.

**Acceptance Criteria**

39. WHEN a workspace or tab is created, closed, renamed, reordered or selected, the sidebar is shown or hidden, a Claude tab's session id changes, or `omt` quits THEN the system SHALL write the layout to `layout.json` (door 2) by writing a temporary file in the same directory, syncing it, and renaming it over the old one
    - a process killed between the write and the rename -> the old `layout.json` is intact and parses
40. WHEN `omt` starts and `layout.json` exists THEN the system SHALL restore the workspaces in order with their names and directories, their tabs in order, the active workspace, each workspace's visible tab and the sidebar's visibility; a shell tab starts a new shell in the directory its shell was in at the last save; a Claude tab comes back `ended` with its notice (criteria 37, 38) and no `claude` process is started; a file tab reopens its file unmodified
    - `cd /tmp` in a tab, `ctrl+b q`, `omt` -> `pwd` in that tab prints `/tmp`; a saved directory that no longer exists -> the workspace's directory, and when that is gone too the home directory, with `directory gone: <path>` in the status line; a saved file that no longer exists -> the tab is dropped with `file gone: <path>`; 3 saved Claude tabs -> 0 `claude` processes after launch
41. IF `layout.json` is not valid JSON, carries a `version` other than `1`, or lacks a required field THEN the system SHALL rename it to `layout.json.bad-<unix seconds>`, start as in criterion 1, and show `saved layout was unreadable - kept as <file name>` in the status line
42. IF another `omt` of the same user holds `layout.lock` THEN the system SHALL start as in criterion 1, never write `layout.json`, and keep `another oh-my-term is running - this window's layout will not be saved` in the status line
43. WHEN `omt` receives SIGHUP or SIGTERM, or its input reaches end of file or fails (the host terminal closed), THEN the system SHALL, without asking anything and before any write to the host terminal, write a recovery file for every modified buffer (criterion 61) and the layout, then end every tab's process, try to restore the host terminal ignoring any error, and exit

### S6: The file tree and the file view (P2)

The user browses the workspace's files and reads any of them, and sees it change as a session edits it.

**Acceptance Criteria**

44. WHEN the user presses `ctrl+b e` THEN the system SHALL show the sidebar and move focus to the file tree of the active workspace's directory: in each directory the subdirectories first, then the files, each group sorted by name without regard to case; `.git` and whatever the repository's ignore rules exclude are hidden and dotfiles are shown; `I` shows or hides the ignored entries
    - `Zed.txt`, `alpha.txt`, `src/`, `.env`, `target/` (ignored) -> `src/`, `.env`, `alpha.txt`, `Zed.txt`; after `I` -> `.git/`, `src/`, `target/`, `.env`, `alpha.txt`, `Zed.txt`
45. WHILE the file tree has focus, `j`/`k` SHALL move the selection, `l` or `enter` on a directory open it, `h` close it or move to its parent, `enter` on a file open it in a file tab of the active workspace and move focus there - or show the tab that already holds that file - and `esc` return focus to the tab; an opened directory with nothing to list shows `(empty)`, one that cannot be read `(permission denied)`
46. WHEN a file or directory is created, deleted or renamed inside the root or an opened directory THEN the system SHALL show the tree's new content within 2 s, on filesystems that report changes and on those that do not
47. WHEN a file is opened THEN the system SHALL show its text with line numbers and syntax highlighting chosen by its name, in NORMAL mode with the cursor on line 1, lines longer than the width cut at the edge and scrolled sideways with the cursor
    - `main.rs` -> `fn` drawn in another colour than the identifier after it; a file named `notes` -> plain text, no error
48. IF a file is not valid UTF-8 or holds a NUL byte THEN the system SHALL show `binary file - <size> bytes - not shown` in its tab and accept no edit; IF it is larger than 10 MiB THEN it SHALL show `file too large to open - <size> (limit 10 MiB)`; an empty file opens as one empty line
49. WHEN a file changes on disk while its tab holds no unsaved edit THEN the system SHALL show the new content within 2 s, keeping the cursor on its line or on the last line when the file got shorter; IF the file is deleted THEN the tab SHALL keep its text and show `file deleted on disk` in the status line
50. IF a file cannot be read THEN the system SHALL open no tab and show `cannot open <path>: <the system's error>` in the status line

### S7: Editing with Vim-like commands (P2)

The user edits the file in view with a fixed subset of Vim's keys and saves it.

**Acceptance Criteria**

51. WHILE a file tab is visible the system SHALL show its mode - `NORMAL`, `INSERT`, `VISUAL` or `V-LINE` - in the status line; `esc` returns to `NORMAL` from any mode and clears a pending count or operator
52. WHILE in `NORMAL` or a visual mode, the motions `h` `j` `k` `l` `w` `b` `e` `0` `^` `$` `gg` `G` `<n>G` `ctrl+d` `ctrl+u` SHALL move the cursor as in Vim, each taking a count where Vim's does
    - `l` at the end of a line -> stays; `j` from column 30 onto a 5-character line and `j` again onto a 40-character line -> column 5, then column 30; `3w` across a line end -> lands on the next line's word; `l` over `é` -> one character, not one byte; `5G` in a 3-line file -> line 3
53. WHEN the user presses `i`, `a`, `I`, `A`, `o` or `O` THEN the system SHALL enter `INSERT` at the place Vim would, where typed characters, `enter`, `tab` and `backspace` edit the text and the arrow keys move
    - `backspace` at column 0 -> joins with the line above; `a` at the end of a line -> appends after the last character; `o` on the last line -> a new last line
54. The operators `d`, `c` and `y` SHALL combine with every motion of criterion 52 and with a count, with `dd`, `cc`, `yy`, `D`, `C`, `x`, `p`, `P`, `J`, `u` and `ctrl+r` as in Vim; one unnamed register is shared by every file tab while `omt` runs; one undo step undoes one command or one whole stay in `INSERT`
    - `dw` on the last word of a line -> the line break stays; `3dd` with 2 lines left -> deletes those 2; `dd` on the only line -> one empty line; `yy` then `p` -> a copy below; `yw` then `p` -> after the cursor; `ihello<esc>u` -> all of `hello` gone; `u` with nothing to undo and any key with no meaning in `NORMAL` -> no change
55. WHEN the user presses `v` or `V` THEN the system SHALL select by character or by line as the cursor moves, and `d`, `c` and `y` SHALL act on the selection and return to `NORMAL` (or `INSERT` for `c`)
56. WHEN the user types `/` followed by text and `enter` THEN the system SHALL move to the next place that exact text occurs, case-sensitive and wrapping around the end; `n` and `N` repeat it forward and backward; IF it does not occur THEN it SHALL show `not found: <text>` and leave the cursor
57. WHEN the user types `:` THEN the system SHALL accept `:w`, `:w!`, `:q`, `:q!`, `:wq`, `:x`, `:e!` and `:<n>` (go to line n); IF anything else is entered THEN it SHALL show `not an editor command: <text>` and change nothing
58. WHEN the user enters `:w` THEN the system SHALL make the file's content equal the buffer, keep the file's permission bits and keep a symlink a symlink; IF the write fails THEN the buffer SHALL stay modified, the file on disk SHALL keep its previous content, and the status line SHALL show `cannot write <path>: <the system's error>`
    - a read-only file -> `cannot write ...: Permission denied`, the buffer still modified; a file opened and saved with no edit -> byte-identical, CRLF line endings and a missing final newline included
59. IF the file on disk no longer holds what was last read from or written to it and the buffer has unsaved edits THEN the system SHALL NOT reload it, SHALL show `file changed on disk` in the status line, and `:w` SHALL refuse with `file changed on disk - :w! to overwrite, :e! to reload`; `:w!` writes the buffer; `:e!` discards the edits and loads the file
    - the file rewritten within the same second to the same length with different text -> still refused: the check compares content, not time and size
60. IF the buffer has unsaved edits THEN `:q` SHALL refuse with `unsaved changes - :w to save, :q! to discard`, and `ctrl+b x` SHALL ask `Discard unsaved changes to <name>? (y/n)` where only `y` closes the tab; `:q!` closes the tab discarding the edits; `:wq` and `:x` save and, only when the save succeeds, close the tab
61. WHEN a file that has a recovery file (door 3) is opened THEN the system SHALL ask `Recover unsaved changes to <name> from <saved_at>? (y/n)`: `y` loads the recovered text as a modified buffer, `n` loads the file from disk, and both delete the recovery file; the recovery directory SHALL be `0700` and each file `0600`
    - edit `a.txt` without saving, `kill -HUP <pid>`, relaunch, open `a.txt`, `y` -> the edited text, marked modified, and `a.txt` on disk still as before
    - WHEN `omt` starts and a recovery file names a file no restored tab holds THEN it SHALL open a file tab for it and ask the same question; a file that no longer exists opens as an empty buffer with that path, and `y` gives the recovered text, which `:w` writes to that path

### S8: Keys and mouse as the visible tab asked (P2)

The program in the visible tab gets Shift+Enter, the wheel and clicks as it would in the host terminal.

**Acceptance Criteria**

62. WHILE a shell or Claude tab is visible, the system SHALL enable on the host terminal the keyboard enhancement the tab's program asked for (the kitty keyboard protocol flags) and disable it when the tab is hidden or asks to; the prefix SHALL still be recognised in every encoding the host then sends
    - Claude asks for the kitty protocol -> Shift+Enter reaches it as `\x1b[13;2u` and inserts a new line; `ctrl+b` sent as `\x1b[98;5u` -> still the prefix; switching to a shell tab that asked for nothing -> the host is back to plain keys
63. WHILE the visible tab's program has asked for mouse reporting, the system SHALL forward the host's mouse events over its content area to it in the encoding it asked for, with coordinates relative to the content area, and drop the ones outside it; WHILE it has not, the wheel SHALL scroll the tab's scrollback as in scroll mode (criterion 19) and send no key to the program
    - Claude fullscreen -> a wheel notch scrolls its conversation; a click at content cell (1,1) reaches it as (1,1) whatever the sidebar's width; a shell at its prompt -> the wheel moves the scrollback, and no Up arrow reaches the shell; a click on the sidebar -> reaches no program
64. WHILE a Claude tab is `needs you`, WHEN the user types any key that is routed to its process THEN the system SHALL set it to `working`
    - approve a permission prompt with Enter -> `working` at once, not when the tool finishes; deny with "No, and tell Claude what to do" -> `working`

## Out of scope

| Excluded | Why |
| --- | --- |
| Split panes inside a tab | user: "Tabs only, plus sidebar" - a later feature |
| A background server with detach and attach; processes surviving a quit | user: "Layout restore only" |
| Listing a `claude` typed by hand in a shell tab | user: "No - app-started only"; it runs normally in its tab |
| Browsing and resuming past Claude conversations from disk | user: "Live list with state", not "Live list + past sessions" |
| Rendered Markdown, images | user: "Tree + highlighted text" |
| Terminal bell and desktop notifications | user: "Marker on tab and list" - "No sound, no popup" |
| Opening the file in `$EDITOR` or a real Neovim | user: "Built-in modal editor" |
| Text objects (`iw`, `i"`), `.` repeat, macros, marks, named registers, regex search, `:s`, `:e <file>`, system-clipboard yank, plugins, LSP, user configuration of the editor | beyond the subset the user chose: "normal/insert/visual, hjkl/w/b, i/a/o, dd/yy/p, u/ctrl-r, /search, :w :q" |
| A configuration file, rebinding keys, themes | not in the request; the keys are fixed in this version |
| Mouse on `omt`'s own controls (clicking tabs, the sidebar) | not in the request; the mouse reaches only the visible tab's program (criterion 63), and selecting text in a mouse-using tab takes the host's shift+drag |
| Renaming or reordering workspaces and tabs; creating, renaming or deleting files from the tree | not in the request |
| Edits surviving SIGKILL, a crash or power loss | recovery files are written on SIGHUP and SIGTERM only; a swap file written while typing is its own feature |
| macOS and native Windows | this version reads `/proc` for a tab's foreground process and directory; Linux, WSL2 included |
| Agents other than Claude Code (Codex, opencode, ...) | the request names Claude Code only |
| Release packaging, an installer, `CHANGELOG.md` | no release is cut by this feature; `AGENTS.md` asks for the changelog after a release |

## Assumptions

| Assumption | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| A1. The command's name | `omt`, built by the crate `oh-my-term` | typed many times a day | y |
| A2. Platforms | Linux only, WSL2 included | the machine this is built and used on; `/proc` gives the foreground process and directory without shell setup | y |
| A3. Mouse | superseded by criterion 63 - user: "Mirror visible tab (Recommended)" | the break round showed the wheel typing arrows | y |
| A4. Commands beyond the ones in the chosen key option | `ctrl+b s` sessions list, `ctrl+b b` sidebar, `ctrl+b [` scrollback, `ctrl+b q` quit, `ctrl+b ?` help | each is needed to reach something the request asks for, or to leave | y |
| A5. What stays when things end | a shell that exits closes its tab; a Claude process that exits keeps its tab as `ended`; closing the last tab keeps the workspace; the last workspace cannot be closed | a Claude tab holds a conversation worth resuming, a dead shell holds nothing | y |
| A6. The host terminal is closed, or `omt` gets SIGTERM | nothing can be asked: processes end, the layout is saved, unsaved edits go to recovery files offered when the file is next opened | the only way must-never 1 holds on that path | y |
| A7. The file tree | ignored files and `.git` hidden, dotfiles shown, `I` toggles the ignored ones | `target/` and `node_modules/` would bury the files that matter | y |
| A8. Two `omt` running at once | the second starts empty and does not save its layout, and says so | two writers of one layout file lose one of them silently | y |
| A9. Session states shown | `started` and `ended` at the edges; `done` for a turn that finished in a tab you were not looking at, until you look | "finished its turn" in a background tab needed its own marker to be told from an idle session you already saw | y |
| A10. Limits | usable from 80x24, a notice below 40x8; 10,000 lines of scrollback per tab; files up to 10 MiB | fixed numbers the tests can hold | y |
| A11. The editor's exact command list | criteria 52-57, with the `Out of scope` row naming what is left out | the chosen option listed a core; the list makes it testable | y |
| A12. A tab's bell | never forwarded to the host terminal | "No sound, no popup" | y |
| A13. Git | built on a local `development` branch cut from `main`, one commit per slice; no push, issue or pull request until you say so | `AGENTS.md` names `development`; pushing needs its own go-ahead | y |
| Form: a TUI inside the host terminal, in Rust | as chosen | user chose it | y |
| Built-in modal editor | as chosen | user chose it | y |
| One process; only the layout persists | as chosen | user chose it | y |
| Tabs only, with a sidebar | as chosen | user chose it | y |
| Speed budgets | 100 ms first frame; 100 MB in 5 s with a key answered in 100 ms; no idle redraw | user chose them | y |
| Prefix key | `ctrl+b` | user chose it | y |

**Open questions:** none - all resolved or logged above. The defaults A1-A13 and the sixth `Must never` row were presented as open in the plan the user approved (Q13).

## Answers

- Q1 form of the product: "TUI in your terminal (Recommended)" - criteria 1, 10; door 1; AD-001
- Q2 how editing works: "Built-in modal editor (Recommended)" - criteria 51-61; Out of scope (`$EDITOR`, the editor's left-out commands); AD-002
- Q3 what survives a quit: "Layout restore only (Recommended)" - criteria 6, 39, 40, 43; Out of scope (background server); AD-003
- Q4 what start/visualize Claude sessions means: "Live list with state (Recommended)" - criteria 29, 32, 33; Out of scope (past conversations)
- Q5 split panes: "Tabs only, plus sidebar (Recommended)" - criteria 12, 23; Out of scope (split panes)
- Q6 what visualize files covers: "Tree + highlighted text (Recommended)" - criteria 44, 45, 47, 48; Out of scope (Markdown, images)
- Q7 what fast means: "Fixed budgets (Recommended)" - criteria 8, 9, 20
- Q8 how commands are triggered: "Prefix ctrl+b (Recommended)" - criteria 2, 11, 13, 14, 21, 24, 29, 44; AD-005
- Q9 what must never happen: "Yes, all five (Recommended)" - Must never rows 1-5; criteria 15, 18, 22, 27, 31, 39, 41, 42, 58, 59, 60, 61
- Q10 a `claude` typed by hand: "No - app-started only (Recommended)" - criterion 33 (one row per Claude tab); Out of scope
- Q11 how a session that needs you is signalled: "Marker on tab and list (Recommended)" - criteria 23, 34; Out of scope (bell, notifications)
- Q12 what a Claude tab comes back as: "Resume on demand (Recommended)" - criteria 37, 38, 40
- Q13 the plan with defaults A1-A13 and Must never row 6: "PLan is approved and you can implement it." - Assumptions A1-A13 marked y; Must never row 6
- Q14 keys and mouse (after the break round): "Mirror visible tab (Recommended)" - criteria 62, 63; A3; Out of scope (mouse)
- Q15 Claude state fixes (after the break round): "Apply all (Recommended)" - criteria 32, 64
- Q16 a failed resume (after the break round): "Keep id, offer both (Recommended)" - criterion 38

## Differences from the source

None - no source binds: `herdr` was named as a likeness, not as the result to match.

## Sources

- the request, 2026-12-21 - binding - "I want to create a Terminal that is fast, that allows me to visualize files, edit files with NVIM-like commands and start/visualize Claude Code sessions and start new tabs, close new tabs, create workspaces, similar to 'herdr'"
- `herdr` 0.7.5, installed locally; https://herdr.dev - non-binding - user: "similar to 'herdr'" - the workspace / tab / sidebar model, the `ctrl+b` prefix, the working / blocked / idle marking
- https://code.claude.com/docs/en/hooks.md and https://code.claude.com/docs/en/cli-reference.md, read 2026-12-21 - the `doc` rows of External behavior
