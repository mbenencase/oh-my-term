//! The file tree of a workspace's directory: what is listed, in what order, and which
//! directories are open.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Entry(Entry),
    Empty,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub kind: RowKind,
}

/// Lists one directory: subdirectories first, then files, each by name without regard to case.
/// `.git` and what the ignore rules exclude are left out unless `show_ignored`; dotfiles stay.
pub fn list(root: &Path, dir: &Path, show_ignored: bool) -> std::io::Result<Vec<Entry>> {
    std::fs::read_dir(dir)?;
    let mut out = vec![];
    if show_ignored {
        for e in std::fs::read_dir(dir)?.flatten() {
            let path = e.path();
            out.push(Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: path.is_dir(),
                path,
            });
        }
    } else {
        let walker = ignore::WalkBuilder::new(dir)
            .max_depth(Some(1))
            .hidden(false)
            .parents(true)
            .git_ignore(true)
            .git_exclude(true)
            .git_global(false)
            .ignore(true)
            .require_git(false)
            .build();
        for e in walker.flatten() {
            if e.depth() == 0 {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let path = e.path().to_path_buf();
            out.push(Entry {
                name,
                is_dir: path.is_dir(),
                path,
            });
        }
        let _ = root;
    }
    sort(&mut out);
    Ok(out)
}

pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub root: PathBuf,
    pub open: BTreeSet<PathBuf>,
    pub show_ignored: bool,
    pub rows: Vec<Row>,
    /// The selected row, kept while focus is elsewhere.
    pub sel: usize,
}

impl Tree {
    pub fn new(root: PathBuf) -> Tree {
        let mut t = Tree {
            root,
            open: BTreeSet::new(),
            show_ignored: false,
            rows: vec![],
            sel: 0,
        };
        t.refresh();
        t
    }

    /// Lists again; returns true when what is shown changed.
    pub fn refresh(&mut self) -> bool {
        let mut rows = vec![];
        self.open.retain(|p| p.is_dir());
        self.walk(&self.root.clone(), 0, &mut rows);
        let changed = rows != self.rows;
        self.rows = rows;
        changed
    }

    fn walk(&self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        match list(&self.root, dir, self.show_ignored) {
            Err(_) => rows.push(Row {
                depth,
                kind: RowKind::Denied,
            }),
            Ok(entries) if entries.is_empty() => rows.push(Row {
                depth,
                kind: RowKind::Empty,
            }),
            Ok(entries) => {
                for e in entries {
                    let open = e.is_dir && self.open.contains(&e.path);
                    let path = e.path.clone();
                    rows.push(Row {
                        depth,
                        kind: RowKind::Entry(e),
                    });
                    if open {
                        self.walk(&path, depth + 1, rows);
                    }
                }
            }
        }
    }

    pub fn entry(&self, i: usize) -> Option<&Entry> {
        match &self.rows.get(i)?.kind {
            RowKind::Entry(e) => Some(e),
            _ => None,
        }
    }

    pub fn toggle_ignored(&mut self) {
        self.show_ignored = !self.show_ignored;
        self.refresh();
    }

    /// Opens the directory at row `i`.
    pub fn open_dir(&mut self, i: usize) {
        if let Some(e) = self.entry(i).filter(|e| e.is_dir).cloned() {
            self.open.insert(e.path);
            self.refresh();
        }
    }

    /// `h`: closes an open directory, or moves to the parent's row. Returns the new selection.
    pub fn close_or_parent(&mut self, i: usize) -> usize {
        if let Some(e) = self.entry(i).cloned() {
            if e.is_dir && self.open.remove(&e.path) {
                self.refresh();
                return i;
            }
        }
        let depth = self.rows.get(i).map_or(0, |r| r.depth);
        if depth == 0 {
            return i;
        }
        (0..i)
            .rev()
            .find(|&j| self.rows[j].depth < depth)
            .unwrap_or(i)
    }

    pub fn lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|r| {
                let pad = "  ".repeat(r.depth);
                match &r.kind {
                    RowKind::Entry(e) if e.is_dir => {
                        let mark = if self.open.contains(&e.path) {
                            "▾"
                        } else {
                            "▸"
                        };
                        format!("{pad}{mark} {}/", e.name)
                    }
                    RowKind::Entry(e) => format!("{pad}  {}", e.name),
                    RowKind::Empty => format!("{pad}  (empty)"),
                    RowKind::Denied => format!("{pad}  (permission denied)"),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(t: &Tree) -> Vec<String> {
        t.lines()
            .iter()
            .map(|l| l.trim().trim_start_matches(['▸', '▾']).trim().to_string())
            .collect()
    }

    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::write(p.join("Zed.txt"), "").unwrap();
        std::fs::write(p.join("alpha.txt"), "").unwrap();
        std::fs::write(p.join(".env"), "").unwrap();
        std::fs::create_dir(p.join("src")).unwrap();
        std::fs::create_dir(p.join("target")).unwrap();
        std::fs::create_dir(p.join(".git")).unwrap();
        std::fs::create_dir(p.join("empty")).unwrap();
        std::fs::write(p.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(p.join("src/b.rs"), "").unwrap();
        std::fs::write(p.join("src/A.rs"), "").unwrap();
        d
    }

    #[test]
    fn order_and_ignore_rules() {
        let d = fixture();
        let mut t = Tree::new(d.path().to_path_buf());
        assert_eq!(
            names(&t),
            [
                "empty/",
                "src/",
                ".env",
                ".gitignore",
                "alpha.txt",
                "Zed.txt"
            ]
        );
        t.toggle_ignored();
        assert_eq!(
            names(&t),
            [
                ".git/",
                "empty/",
                "src/",
                "target/",
                ".env",
                ".gitignore",
                "alpha.txt",
                "Zed.txt"
            ]
        );
    }

    #[test]
    fn open_close_and_parent() {
        let d = fixture();
        let mut t = Tree::new(d.path().to_path_buf());
        t.open_dir(1);
        assert_eq!(names(&t)[1..4], ["src/", "A.rs", "b.rs"]);
        assert_eq!(t.close_or_parent(3), 1);
        assert_eq!(t.close_or_parent(1), 1);
        assert_eq!(names(&t).len(), 6);
        t.open_dir(0);
        assert_eq!(names(&t)[1], "(empty)");
    }

    #[test]
    fn unreadable_directory() {
        let d = fixture();
        let locked = d.path().join("src");
        let mut t = Tree::new(d.path().to_path_buf());
        t.open_dir(1);
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        t.refresh();
        let denied = std::fs::read_dir(&locked).is_err();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if denied {
            assert_eq!(names(&t)[2], "(permission denied)");
        }
    }

    #[test]
    fn refresh_reports_changes() {
        let d = fixture();
        let mut t = Tree::new(d.path().to_path_buf());
        assert!(!t.refresh());
        std::fs::write(d.path().join("new.txt"), "").unwrap();
        assert!(t.refresh());
        assert!(names(&t).contains(&"new.txt".to_string()));
    }
}
