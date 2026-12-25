# What omt writes to disk

Only these locations. Never `~/.claude` or `.claude/` (AD-004).

| Path | What | Written |
| --- | --- | --- |
| `$XDG_STATE_HOME/oh-my-term/layout.json` (default `~/.local/state/oh-my-term/`) | workspaces and tabs | on every structural change, on a background thread; atomically (temp file, fsync, rename, dir fsync) |
| `.../oh-my-term/layout.lock` | flock held by the running instance | at start |
| `.../oh-my-term/layout.json.bad-<secs>` | an unreadable layout, set aside | at start, when parsing fails |
| `.../oh-my-term/recovery/<sha256 of path>.json` | unsaved text of one file (dir 0700, file 0600) | on SIGHUP, SIGTERM or input EOF |
| `$XDG_RUNTIME_DIR/oh-my-term/<pid>.sock` | hook socket (dir 0700, socket 0600) | while running |
| the files you `:w` | your edits | on `:w` |

## `layout.json` (version 1, `deny_unknown_fields`)

```json
{
  "version": 1,
  "active_workspace": 0,
  "sidebar_visible": true,
  "workspaces": [
    { "name": "proj", "dir": "/home/me/proj", "active_tab": 1,
      "tabs": [
        { "kind": "shell",  "cwd": "/home/me/proj/src" },
        { "kind": "claude", "cwd": "/home/me/proj", "session_id": "<uuid>", "has_conversation": true },
        { "kind": "file",   "path": "/home/me/proj/README.md" }
      ] }
  ]
}
```

**Changing this shape is a one-way door:** existing users' files must still load. Bump
`version`, and keep reading the old one.

**Restore rules:**
- A shell restarts in its saved cwd, or in the workspace dir if that cwd is gone ("directory gone").
- A Claude tab comes back as `ended`.
- A file tab whose file is gone is dropped ("file gone").

**A second instance** can't take the lock, starts empty, says "another oh-my-term is running -
this window's layout will not be saved", and never writes. Judge F5: any lock failure currently
shows that message.

**Quitting** waits at most 2 s for the final layout write; see [decisions.md](decisions.md).

## Recovery file

```json
{ "version": 1, "path": "/abs/path", "saved_at": "2026-12-21 14:03:05", "content": "..." }
```
