# File tree, file view and editor

Criteria 44-61 in `plan.md` are the spec. What is deliberately left out of the editor is in the
plan's "Out of scope": text objects, `.`, macros, marks, named registers, regex search, `:s`,
`:e <file>`, clipboard, configuration.

## File tree (`files.rs`, S6)

- **Root:** the active workspace's directory. One `Tree` per directory is kept in `App::trees`,
  remembering open directories and the selection.
- **Order:** directories first, then files, each sorted by name ignoring case.
- **What's hidden:** `.git` and whatever the ignore rules exclude, using the `ignore` crate with
  `require_git(false)`. Dotfiles are shown; `I` toggles ignored entries.
- **Special rows:** `(empty)` for an empty directory, `(permission denied)` for one that can't be
  read.
- **Updates:** the tree is re-listed every second while the sidebar is visible. This is polling,
  not inotify, so it works on any filesystem.
- **Opening a file:** Enter opens it in a file tab of the active workspace. If any workspace
  already holds that file, its tab is shown instead.

## File view (`fileview.rs`, `buffer.rs`, `highlight.rs`)

- **Loading:** `buffer::load` refuses files over 10 MiB, and shows files that aren't UTF-8 or
  contain NUL as `binary file - N bytes - not shown`. Neither can be edited.
- **Byte-exact text:** `TextBuf` keeps CRLF and a missing final newline, so a file opened and
  saved with no edit is byte-identical.
- **Drawing:** line numbers, syntax colours from syntect (theme `base16-ocean.dark`, chosen by
  file name), long lines cut and scrolled sideways, a tab drawn 4 wide.
- **Following the disk:** every second the visible file's stat is checked, and the file is re-read
  and hashed only if it changed.
  - No unsaved edits: the new content is loaded.
  - Unsaved edits: `conflict`, shown as `file changed on disk`.
  - Gone: `file deleted on disk`, and the text is kept.

## Editor (`editor.rs`, pure)

- **Modes:** NORMAL, INSERT, VISUAL and V-LINE, shown in the status line.
- **Motions:** `h j k l w b e 0 ^ $ gg G <n>G ctrl+d ctrl+u`, with counts. Counts are capped at
  `MAX_COUNT` (10,000).
- **Operators:** `d c y` combine with every motion. Also `dd cc yy D C x p P J u ctrl+r`.
- **Register:** one unnamed register (`App::register`), shared by all file tabs.
- **Undo:** one undo step per command, or per whole stay in INSERT. `u` back to the saved text
  clears `[+]`.
- **Search:** `/text` is an exact, case-sensitive match that wraps around the end; `n` and `N`
  repeat it.
- **`:` commands:** `:w :w! :q :q! :wq :x :e! :<n>`. Anything else shows
  `not an editor command: X`.
- **Pure core:** the editor returns an `Outcome` (Write, Quit, Reload, Message), and `App`
  performs it.

## Saving (`FileView::write`)

1. Unless the save is `:w!`, re-read the file. If its content hash differs from what was last
   read or written, refuse with `file changed on disk - :w! to overwrite, :e! to reload`.
2. `write_in_place`:
   - resolve symlinks, so a link stays a link;
   - write a temp file next to the target and fsync it;
   - copy the mode and owner, then rename it over the target.

   A read-only file fails with `cannot write <path>: Permission denied`, and the buffer stays
   modified.

Known gaps:
- Judge F2: when the temp file can't be used, the fallback truncates the target and writes
  directly, which can empty the file on a failing write.
- Hard links are broken by the rename.

## Closing and recovery

- **Closing:** `:q` with edits refuses (`unsaved changes - :w to save, :q! to discard`).
  `ctrl+b x` asks `Discard unsaved changes to <name>? (y/n)`.
- **Recovery:** on SIGHUP, SIGTERM or input EOF, every modified buffer goes to a recovery file
  (see [persistence.md](persistence.md)) before anything touches the terminal.
- **Next launch:** a file with a recovery file asks
  `Recover unsaved changes to <name> from <time>? (y/n)`. `y` loads it as modified; `n` keeps the
  disk text. Both delete the recovery file.
  - A recovery file whose path no tab holds gets a tab opened for it.
  - If the file was deleted, the tab opens as an empty buffer with that path.
