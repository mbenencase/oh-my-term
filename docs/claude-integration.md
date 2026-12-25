# Claude Code integration

Read the "External behavior" table in `.specs/features/terminal-core/plan.md` before changing
anything here. Each behaviour relied on was verified in a sandbox or in the docs on 2026-12-21,
with Claude Code 2.1.354.

## Starting a session (`ctrl+b a`)

`claude::spawn_new` runs, in the workspace directory:

```
claude --session-id <new v4 uuid> --settings '<inline JSON>'
```

with the environment variables `OMT_SOCKET=<socket path>` and `OMT_TAB=<tab id>`. A resume runs
`claude --resume <session id> --settings ...`.

The inline JSON registers one exec-form hook for each of these events:

- SessionStart, UserPromptSubmit
- PreToolUse, PermissionRequest
- PostToolUse, PostToolUseFailure
- Notification
- Stop, StopFailure, Interrupt
- SessionEnd

Each hook looks like this:

```json
{ "type": "command", "command": "<path to omt>", "args": ["hook"], "timeout": 2, "onFailure": "continue" }
```

- **omt's path:** taken from `std::env::current_exe`, with any ` (deleted)` suffix stripped, so
  a rebuilt binary still works.
- **Nothing written to disk:** AD-004 forbids writing to `~/.claude` or `.claude/`.
  `tests/s4_claude.rs::c31` hashes those trees before and after a run to check it.

## The hook path

`omt hook`, the hook command started by Claude Code:
1. reads the event JSON on stdin;
2. sends `{"tab":"<OMT_TAB>","event":<json>}\n` to `OMT_SOCKET`;
3. exits 0, printing nothing, on every path.

A 900 ms watchdog makes sure it never hangs.

The socket lives in `$XDG_RUNTIME_DIR/oh-my-term/` (directory 0700, socket 0600; falls back to
`/tmp/oh-my-term-<uid>`). The `hook-socket` thread parses each line and drops junk.

If `OMT_SOCKET` is set and alive when `omt` starts, it refuses: "already inside oh-my-term".

## States (`claude::reduce`, pure, unit-tested)

| State | Marker | Meaning |
| --- | --- | --- |
| started | … | launched, no `SessionStart` yet. Hooks are held back while a trust dialog is open, or blocked by `allowManagedHooksOnly` |
| idle | ○ | waiting for a prompt |
| working | ◐ | `UserPromptSubmit`, or a tool running |
| needs you | ● | `PermissionRequest`, `PreToolUse` of `AskUserQuestion` or `ExitPlanMode`, or a blocking `Notification` |
| done | ✓ | the turn ended (`Stop`, `StopFailure` or `Interrupt`) while the tab was not visible; becomes idle when seen |
| ended | ✕ | the process exited |

Rules worth knowing:

- **Ignored events:** after `ended`, every event is ignored. An event carrying another session's
  id is ignored, except `SessionStart`. A `SessionStart` with `source: compact` is ignored too.
- **New session id:** a `SessionStart` with a new id (from `/clear` or `/resume`) becomes the
  tab's id. `has_conversation` is kept: it means the tab ever got a prompt.
- **Leaving "needs you":** only a `PostToolUse` or `PostToolUseFailure` for the same tool and
  agent ends it.
- **Answering by typing:** typing into a tab that is in "needs you" sets it to working
  (criterion 64).
- **On exit:** the tab stays as `ended` with a notice.
  - Enter resumes if the tab ever got a prompt; otherwise it starts a new session.
  - If a resume exits within 5 s with no `SessionStart`, the resume failed: Enter retries and `n`
    starts a new session (Q16).

## Restore after restart

Claude tabs come back as `ended`, with their session id and `has_conversation`. Nothing is
started until the user presses Enter (Q12).

## Testing it

`tests/fake-claude/claude` is a Python stand-in that runs the hooks from `--settings` the way
Claude Code does. Commands typed into it drive the events:

- `prompt`, `perm`, `pre`, `post`, `stop`, `note`
- `compact`, `clear`, `other-session-stop`
- `quit`

The test `s4_claude::real_claude_reports_its_state` is ignored by default and runs the real
`claude`.
