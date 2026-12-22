verified_sha: 5772266af549fd73ab67f792083f53d592c1fada
fix_pass_sha: 5ec75a4ea99b205fb68fb10bad2fd22f8ac4576d

# Review: terminal-core (commits bfc94e3..5772266, working tree clean)

## Verdict

Not yet. The build covers every slice of the request (tabs, workspaces, Claude sessions with live
state, the file tree, the Vim-like editor, layout restore, mirrored keyboard and mouse modes), and
most criteria hold as written. Four problems were confirmed by probes:

- two `Must never` rows are broken: unsaved edits can be lost (findings 3 and 4), and a key typed
  into a prefix command reaches a shell (finding 2);
- the quoted reply Q12 ("Resume on demand") and criterion 38's own example are broken after `/clear`
  (finding 1);
- `cw` does not work as in Vim and deletes text the user did not ask to change (finding 5).

How it was checked: I read the request, every reply in `## Answers` and every criterion against
`src/app.rs`, `model.rs`, `keys.rs`, `input.rs`, `claude.rs`, `editor.rs`, `fileview.rs`,
`buffer.rs`, `recovery.rs`, `layout.rs`, `pty.rs`, `files.rs`, `ui.rs`, `hostmodes.rs`, `main.rs`
and `hostterm.rs`. The probes drove the real `omt` debug binary (built from HEAD with
`cargo build -j2`) in a pty from Python scripts. Each probe used a temporary
HOME/XDG_STATE_HOME/XDG_RUNTIME_DIR under
`/tmp/claude-1000/s/680565674701/scratchpad/review/omtprobe-*`, and the Claude probe used
`tests/fake-claude/claude`. The user's real state and the real `claude` were not touched.
Probes ran one at a time, and no test suite was run.

### Screens

The plan cites no design captures, and `.specs/features/terminal-core/captures/` does not exist.
With no capture to inventory, this review has no capture tables. The visible text that
the criteria fix was checked against `ui.rs` instead (see Notes).

## Findings

1. **Criterion 38 / Q12: after `/clear`, quitting Claude and pressing Enter starts a new
   conversation instead of resuming the id `/clear` created.** `claude::reduce` sets
   `has_conversation = false` on every `SessionStart` that carries a new id, so the tab "forgets"
   the `UserPromptSubmit` it did receive. Criterion 38 says the "start a new one" notice appears
   only IF the tab *never* received a `UserPromptSubmit`, and its example reads "`/clear` in a
   session, then quit Claude, then `enter` -> resumes the id that `/clear` created". The
   repository test passes only because it types a second prompt after `/clear`.
   - Probe `/tmp/claude-1000/s/680565674701/scratchpad/review/p1_clear.py`: `ctrl+b a`, `prompt`
     (UserPromptSubmit), `clear` (SessionEnd + SessionStart with a new id), `quit`, then Enter.
   - Returned: first launch `--session-id 9c3ce1ed-…`; `/clear` id `da90825c-…`; notice shown
     "press Enter to start a new one" (the "resume" notice was not shown); the launch after Enter
     was `['--session-id', '30a4538d-…', '--settings']`, with no `--resume da90825c-…`.

2. **Must never row 4 (keystrokes land in the wrong place): the release of a prefix command's key
   is sent to the tab that the command just showed.** Take a visible program that asked for kitty
   flags with event types (flag 2). The host then reports key releases, and `Router::route` sends
   every release to `Content::Process` whenever no prefix is pending. After `ctrl+b c` the prefix
   is no longer pending and the new shell is visible, so the release of `c` is written to the new
   shell. That shell never asked for the kitty protocol and receives the escape sequence as
   input. The same path carries the release of `enter` pressed in the sessions or workspace list,
   and the release of the key that closes the help.
   - Probe `/tmp/claude-1000/s/680565674701/scratchpad/review/p4_release.py`: the first tab's
     program prints `\e[>3u`, and every tab's program is a `cat` that logs its input. The probe
     sends `\e[98;5u`, `\e[98;5:3u`, `c`, `\e[99;1:3u`, as a kitty host sends `ctrl+b c`.
   - Returned: the host was told `\e[=3;1u` (true); tab 1 received `b''`; tab 2 (the new shell)
     received `b'\x1b[99;1:3u'`.

3. **Must never row 1 (unsaved edits are lost): the same file open in two workspaces keeps only
   one recovery file.** `open_file` looks for an existing tab of the path in the active workspace
   only, so a second workspace opens a second buffer of the same file. `write_recoveries` then
   writes both buffers to the single file `recovery/<sha256 of the path>.json`, and the last
   write wins in `HashMap` order.
   - Probe `/tmp/claude-1000/s/680565674701/scratchpad/review/p5_twotabs.py`: `a.txt` = `base\n`.
     A second workspace with the same directory opens `a.txt` and appends `WS2`. The first
     workspace opens `a.txt` and appends `WS1`. Then `kill -TERM`.
   - Returned: `Quit? 0 running, 2 unsaved` (both buffers counted); recovery files after SIGTERM:
     1, with content `'baseWS2\n'`. The edit `baseWS1` is gone and `a.txt` on disk is still
     `'base\n'`.

4. **Must never row 1, criterion 43: a large count before a motion freezes `omt`, and SIGTERM can
   then no longer save the unsaved text.** `normal_key` saturates the count at `usize::MAX`, and
   `motion` runs `for i in 0..n { word_start_fwd(..) }` (the same unbounded loop is in `b`, `e`, `u`,
   `ctrl+r`; `p` and `P` build `n` copies). The UI thread never returns. Signals reach it only
   through the main loop's channel, so `write_recoveries` never runs and only SIGKILL ends the
   process.
   - Probe `/tmp/claude-1000/s/680565674701/scratchpad/review/p3_count.py`: open `a.txt`
     (`one two\n`), `A` `XYZ` `esc` (an unsaved edit), type `99999999999999999999w`, press
     `ctrl+b c`, wait 2 s, then `kill -TERM`, wait 4 s, then `kill -KILL`.
   - Returned: 0 bytes drawn in the 2 s after `ctrl+b c`; still running 4 s after SIGTERM;
     recovery files: none; after SIGKILL `a.txt` is still `'one two\n'` and the edit `XYZ` is lost.
     This ran on the debug build. The loop has no bound in release either.

5. **Criterion 54 ("`c` combines with every motion … as in Vim"): `cw` on the last character of a
   word also deletes the next word.** `cw` is mapped to `ce`, and `word_end_fwd` always moves
   forward first. Vim's `cw` stops at the end of the current word.
   - Probe `/tmp/claude-1000/s/680565674701/scratchpad/review/p2_cw.py`: `a.txt` = `ab cd\n`, keys
     `l` `c` `w` `X` `esc` `:w` Enter.
   - Returned: `'aX\n'` on disk (Vim gives `'aX cd\n'`).

## Notes

- `ui.rs` `draw_content`: at 80x24 with the sidebar shown, the content area is 50 columns. The
  criterion 17 text `No tabs - ctrl+b c shell · ctrl+b a Claude · ctrl+b e files` is 59 characters,
  is not wrapped, and is cut after "ctrl+b a Claude · ctrl". The plan says every screen holds at
  80x24.
- `fileview::write_in_place` treats "read-only" as `permissions().readonly()` (no write bit at
  all). A file the user cannot write (for example owned by root, mode 0644) in a directory the user
  can write is replaced by rename and is not refused. Criterion 58 expects `Permission denied`.
  Not probed: making a file owned by another user needs root.
- `write_in_place` falls back to truncate-then-write when the temp file or the rename fails. A write
  error after the truncate leaves the file emptied, against criterion 58's "keep its previous
  content".
- `:w` replaces the file by rename. Hard links to the file are cut, and the doc comment's claim that
  "the file keeps its inode" is wrong.
- `i` then `esc` with no typing records an undo step and bumps the version. The buffer then shows ` [+]`, and `:q` refuses although the text is unchanged.
  Vim treats it as unmodified.
- `J` strips the current line's trailing whitespace before joining. Vim keeps it.
- `:x` always writes. Vim writes only when the buffer is modified. On an unmodified buffer whose
  file changed on disk, `:x` refuses and the tab stays open.
- A bracketed paste in NORMAL mode switches the editor to INSERT and inserts there. The behaviour is
  not specified.
- A conflicted buffer that is undone back to the saved text is clean but is not reloaded, because
  the stamp is already recorded. Criterion 49 ("no unsaved edit -> show the new content") is not met
  until `:e!`.
- `hook_settings` puts `"onFailure": "continue"` on the hook entry. In Claude Code 2.1.354,
  `onFailure` is read on hook *matchers* (strings in the binary: "a hook matcher's onFailure isn't
  \"continue\" or \"block\""). The key is not in the plan. The real-claude test is `#[ignore]`d,
  and I did not run it.
- The plan's evidence records a `Notification(permission_prompt)` about 6 s after a
  `PermissionRequest`. If it still arrives after the user approved within that window, criterion
  32 sends the tab back to `needs you` while Claude works. This follows the spec as written, and I
  did not observe it.
- The tab titles of shell tabs (`tick`) and file polling (`poll_files`) cover only the active
  workspace. Hidden workspaces' titles are stale until they are shown.
- `layout::lock` returns None on any error, including an unwritable state directory. That case is
  then reported as "another oh-my-term is running".
- Without `XDG_RUNTIME_DIR`, the socket directory is `/tmp/oh-my-term-<uid>`. If it already exists
  and belongs to someone else, `listen` fails silently, and Claude tabs then stay `started` forever
  with no message.
- After SIGHUP, dropping the ratatui `Terminal` shows the cursor on a closed tty, and its error path
  `eprintln!`s, which can panic. This happens after the recovery and layout writes, so no data is
  at stake.
- Criteria 8 and 20 (time budgets) were not measured in this review.
- `tests/s4_claude.rs` `wait_launches` copies a trace to a hard-coded scratch path outside the repo
  on failure.
