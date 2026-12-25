//! A file tab: the editor over a file's text, how it is drawn, and how it follows the file on
//! disk.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

use crate::buffer::{self, Load, TextBuf};
use crate::editor::{Editor, Outcome, Register};
use crate::highlight::Highlighter;
use crate::input::Key;

pub const TAB_WIDTH: usize = 4;

pub enum Content {
    Text(Box<Text>),
    /// Shown instead of the text: a binary or too large file. Accepts no edit.
    Notice(String),
}

pub struct Text {
    pub ed: Editor,
    hl: RefCell<Highlighter>,
    top: Cell<usize>,
    left: Cell<usize>,
}

/// What identifies the file's state on disk cheaply, to know when to read it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    ino: u64,
}

pub struct FileView {
    pub path: PathBuf,
    pub content: Content,
    /// Hash of what was last read from or written to the file.
    disk: [u8; 32],
    stamp: Option<Stamp>,
    pub deleted: bool,
    /// The file changed on disk while the buffer had edits.
    pub conflict: bool,
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path)?;
    Ok(Stamp {
        modified: m.modified().ok(),
        len: m.len(),
        ino: m.ino(),
    })
}

/// The system's error without Rust's "(os error N)" suffix.
pub fn os_error(e: &std::io::Error) -> String {
    let s = e.to_string();
    match s.find(" (os error") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

fn notice(load: &Load) -> Option<String> {
    match load {
        Load::Text(_) => None,
        Load::Binary(n) => Some(format!("binary file - {n} bytes - not shown")),
        Load::TooLarge(n) => Some(format!(
            "file too large to open - {} (limit 10 MiB)",
            buffer::human_size(*n)
        )),
    }
}

impl FileView {
    pub fn open(path: &Path) -> Result<FileView, String> {
        let (load, hash) = buffer::load(path)
            .map_err(|e| format!("cannot open {}: {}", path.display(), os_error(&e)))?;
        let mut v = FileView {
            path: path.to_path_buf(),
            content: Content::Notice(String::new()),
            disk: hash,
            stamp: stamp(path).ok(),
            deleted: false,
            conflict: false,
        };
        v.set_content(load);
        Ok(v)
    }

    /// A tab for a path that holds no file yet (a recovered file that was deleted).
    pub fn missing(path: &Path) -> FileView {
        let mut v = FileView {
            path: path.to_path_buf(),
            content: Content::Notice(String::new()),
            disk: buffer::hash(b"\x00missing"),
            stamp: None,
            deleted: true,
            conflict: false,
        };
        v.set_content(Load::Text(TextBuf::empty()));
        v
    }

    fn set_content(&mut self, load: Load) {
        self.content = match notice(&load) {
            Some(n) => Content::Notice(n),
            None => {
                let Load::Text(t) = load else { unreachable!() };
                let first: String = t.lines[0].iter().collect();
                let hl = Highlighter::for_path(&self.path, &first);
                Content::Text(Box::new(Text {
                    ed: Editor::new(t),
                    hl: RefCell::new(hl),
                    top: Cell::new(0),
                    left: Cell::new(0),
                }))
            }
        };
    }

    pub fn editor(&self) -> Option<&Editor> {
        match &self.content {
            Content::Text(t) => Some(&t.ed),
            Content::Notice(_) => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        match &mut self.content {
            Content::Text(t) => Some(&mut t.ed),
            Content::Notice(_) => None,
        }
    }

    pub fn modified(&self) -> bool {
        self.editor().is_some_and(|e| e.modified())
    }

    /// The status line for this tab: mode, or the command being typed, and what is wrong with
    /// the file on disk.
    pub fn status(&self) -> String {
        let Some(ed) = self.editor() else {
            return String::new();
        };
        if let Some((k, text)) = &ed.cmdline {
            return format!("{k}{text}");
        }
        let mut s = ed.mode.label().to_string();
        if self.deleted {
            s.push_str("  file deleted on disk");
        } else if self.conflict {
            s.push_str("  file changed on disk");
        }
        s
    }

    pub fn key(&mut self, k: &Key, reg: &mut Register, page: usize) -> Outcome {
        let Content::Text(t) = &mut self.content else {
            return Outcome::None;
        };
        t.ed.page = page.max(2);
        let before = t.ed.buf.lines.clone();
        let out = t.ed.key(k, reg);
        if let Some(first) = first_change(&before, &t.ed.buf.lines) {
            t.hl.borrow_mut().invalidate(first);
        }
        out
    }

    pub fn paste(&mut self, text: &str) {
        let Content::Text(t) = &mut self.content else {
            return;
        };
        let y = t.ed.cy;
        t.ed.paste(text);
        t.hl.borrow_mut().invalidate(y);
    }

    /// Checks the file on disk; returns true when what is shown changed.
    pub fn poll(&mut self) -> bool {
        let now = match stamp(&self.path) {
            Ok(s) => s,
            Err(_) => {
                let changed = !self.deleted;
                self.deleted = true;
                self.stamp = None;
                return changed;
            }
        };
        let was_deleted = self.deleted;
        self.deleted = false;
        if Some(now) == self.stamp {
            return was_deleted;
        }
        self.stamp = Some(now);
        let Ok((load, hash)) = buffer::load(&self.path) else {
            return was_deleted;
        };
        if hash == self.disk {
            let changed = self.conflict || was_deleted;
            self.conflict = false;
            return changed;
        }
        if self.modified() {
            self.conflict = true;
            return true;
        }
        self.disk = hash;
        self.conflict = false;
        self.reload_with(load);
        true
    }

    fn reload_with(&mut self, load: Load) {
        match (&mut self.content, load) {
            (Content::Text(t), Load::Text(buf)) => {
                t.ed.reload(buf);
                t.hl.borrow_mut().invalidate(0);
            }
            (_, load) => self.set_content(load),
        }
    }

    /// Puts recovered text in the buffer, marked as unsaved.
    pub fn recover(&mut self, text: &str) {
        let buf = TextBuf::from_bytes(text.as_bytes()).unwrap_or_else(TextBuf::empty);
        if !matches!(self.content, Content::Text(_)) {
            self.set_content(Load::Text(TextBuf::empty()));
        }
        if let Content::Text(t) = &mut self.content {
            t.ed.reload(buf);
            t.ed.mark_modified();
            t.hl.borrow_mut().invalidate(0);
        }
    }

    /// The buffer's bytes, when it has unsaved edits.
    pub fn unsaved(&self) -> Option<Vec<u8>> {
        self.editor()
            .filter(|e| e.modified())
            .map(|e| e.buf.to_bytes())
    }

    /// `:e!`: drop the edits and load the file as it is now.
    pub fn reload(&mut self) -> Result<(), String> {
        let (load, hash) = buffer::load(&self.path)
            .map_err(|e| format!("cannot open {}: {}", self.path.display(), os_error(&e)))?;
        self.disk = hash;
        self.stamp = stamp(&self.path).ok();
        self.conflict = false;
        self.deleted = false;
        self.reload_with(load);
        Ok(())
    }

    /// Writes the buffer to the file. Refuses when the file changed since it was read, unless
    /// `force`. The file keeps its permission bits and a symlink stays a symlink.
    pub fn write(&mut self, force: bool) -> Result<(), String> {
        let Content::Text(t) = &self.content else {
            return Ok(());
        };
        if !force {
            match std::fs::read(&self.path) {
                Ok(now) if buffer::hash(&now) != self.disk => {
                    self.conflict = true;
                    return Err("file changed on disk - :w! to overwrite, :e! to reload".into());
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "cannot write {}: {}",
                        self.path.display(),
                        os_error(&e)
                    ));
                }
                _ => {}
            }
        }
        let bytes = t.ed.buf.to_bytes();
        write_in_place(&self.path, &bytes)
            .map_err(|e| format!("cannot write {}: {}", self.path.display(), os_error(&e)))?;
        self.disk = buffer::hash(&bytes);
        self.stamp = stamp(&self.path).ok();
        self.conflict = false;
        self.deleted = false;
        if let Content::Text(t) = &mut self.content {
            t.ed.mark_saved();
        }
        Ok(())
    }

    /// Draws the text with line numbers; returns where the cursor is on screen.
    pub fn draw(&self, area: Rect, buf: &mut Buffer) -> Option<(u16, u16)> {
        if area.width == 0 || area.height == 0 {
            return None;
        }
        let t = match &self.content {
            Content::Notice(n) => {
                buf.set_stringn(
                    area.x + 1,
                    area.y,
                    n,
                    area.width.saturating_sub(1) as usize,
                    Style::default().fg(Color::Yellow),
                );
                return None;
            }
            Content::Text(t) => t,
        };
        let ed = &t.ed;
        let lines = &ed.buf.lines;
        let h = area.height as usize;
        let gutter = lines.len().to_string().len().max(3);
        let text_x = area.x + gutter as u16 + 1;
        let w = (area.width as usize).saturating_sub(gutter + 1);
        if w == 0 {
            return None;
        }
        // Keep the cursor in view.
        let mut top = t.top.get();
        if ed.cy < top {
            top = ed.cy;
        } else if ed.cy >= top + h {
            top = ed.cy + 1 - h;
        }
        top = top.min(lines.len().saturating_sub(1));
        t.top.set(top);
        let cursor_col = display_col(&lines[ed.cy], ed.cx);
        let mut left = t.left.get();
        if cursor_col < left {
            left = cursor_col;
        } else if cursor_col >= left + w {
            left = cursor_col + 1 - w;
        }
        t.left.set(left);

        let end = (top + h).min(lines.len());
        let spans = t.hl.borrow_mut().spans(lines, top, end);
        let sel = ed.selection();
        let num_style = Style::default().fg(Color::DarkGray);
        for (row, y) in (top..end).enumerate() {
            let sy = area.y + row as u16;
            let num = format!("{:>gutter$} ", y + 1);
            let ns = if y == ed.cy {
                Style::default().fg(Color::Yellow)
            } else {
                num_style
            };
            buf.set_stringn(area.x, sy, &num, gutter + 1, ns);
            let mut col = 0usize;
            let mut x_idx = 0usize;
            'line: for (color, piece) in &spans[row] {
                for c in piece.chars() {
                    let cw = char_width(c, col);
                    let selected = sel.is_some_and(|(s, e, linewise)| {
                        if linewise {
                            y >= s.0 && y <= e.0
                        } else {
                            (y, x_idx) >= s && (y, x_idx) <= e
                        }
                    });
                    let mut style = Style::default().fg(*color);
                    if selected {
                        style = style.add_modifier(Modifier::REVERSED);
                    }
                    if col + cw > left + w {
                        break 'line;
                    }
                    if col >= left {
                        let sx = text_x + (col - left) as u16;
                        if c == '\t' {
                            buf.set_stringn(sx, sy, " ".repeat(cw), cw, style);
                        } else if c.is_control() {
                            buf.set_stringn(sx, sy, "?", 1, style);
                        } else {
                            buf.set_stringn(sx, sy, c.to_string(), cw, style);
                        }
                    } else if col + cw > left {
                        // A wide character cut by the left edge.
                        buf.set_stringn(text_x, sy, " ".repeat(col + cw - left), w, style);
                    }
                    col += cw;
                    x_idx += 1;
                }
            }
            // An empty selected line still shows that it is selected.
            if sel.is_some_and(|(s, e, lw)| {
                lines[y].is_empty() && y >= s.0 && y <= e.0 && (lw || s.0 <= y)
            }) && left == 0
            {
                buf[(text_x, sy)].set_style(Style::default().add_modifier(Modifier::REVERSED));
            }
        }
        if ed.cmdline.is_some() {
            return None;
        }
        Some((
            text_x + (cursor_col - left) as u16,
            area.y + (ed.cy - top) as u16,
        ))
    }
}

fn char_width(c: char, col: usize) -> usize {
    if c == '\t' {
        TAB_WIDTH - col % TAB_WIDTH
    } else {
        c.width().unwrap_or(1).max(1)
    }
}

/// The screen column where character `x` of a line starts.
pub fn display_col(line: &[char], x: usize) -> usize {
    let mut col = 0;
    for &c in line.iter().take(x) {
        col += char_width(c, col);
    }
    col
}

fn first_change(a: &[buffer::Line], b: &[buffer::Line]) -> Option<usize> {
    let n = a.len().min(b.len());
    for i in 0..n {
        if !std::rc::Rc::ptr_eq(&a[i], &b[i]) && a[i] != b[i] {
            return Some(i);
        }
    }
    (a.len() != b.len()).then_some(n)
}

/// Replaces the file's content through its path: a symlink is followed and stays a link, the
/// file keeps its inode and its permission bits. The content goes to a temporary file in the same
/// directory first, so a failed write leaves the old content in place.
fn write_in_place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let existing = std::fs::metadata(&target).ok();
    let Some(meta) = existing else {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        f.write_all(bytes)?;
        return f.sync_all();
    };
    if meta.permissions().readonly() {
        // Fail the way the system would, before anything is touched.
        std::fs::OpenOptions::new().write(true).open(&target)?;
    }
    let dir = target.parent().unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.omt-{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        f.set_permissions(meta.permissions())?;
        {
            use std::os::unix::fs::MetadataExt;
            let _ = std::os::unix::fs::fchown(&f, Some(meta.uid()), Some(meta.gid()));
        }
        std::fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        // The directory may refuse new files while the file itself is writable: write it directly.
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&target)?;
        f.write_all(bytes)?;
        return f.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns() {
        let l: Vec<char> = "\ta日b".chars().collect();
        assert_eq!(display_col(&l, 1), 4);
        assert_eq!(display_col(&l, 2), 5);
        assert_eq!(display_col(&l, 3), 7);
    }

    #[test]
    fn write_keeps_bytes_mode_and_links() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real.txt");
        std::fs::write(&real, b"a\r\nb").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = d.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut v = FileView::open(&link).unwrap();
        v.write(false).unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"a\r\nb");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn write_refuses_a_changed_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        std::fs::write(&p, b"abc").unwrap();
        let mut v = FileView::open(&p).unwrap();
        std::fs::write(&p, b"xyz").unwrap();
        let err = v.write(false).unwrap_err();
        assert_eq!(
            err,
            "file changed on disk - :w! to overwrite, :e! to reload"
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"xyz");
        v.write(true).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abc");
    }

    #[test]
    fn notices() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bin");
        std::fs::write(&p, b"a\0b").unwrap();
        let v = FileView::open(&p).unwrap();
        assert!(
            matches!(&v.content, Content::Notice(n) if n == "binary file - 3 bytes - not shown")
        );
        let e = FileView::open(&d.path().join("nope")).err().unwrap();
        assert!(
            e.starts_with("cannot open ") && e.ends_with(": No such file or directory"),
            "{e}"
        );
    }
}
