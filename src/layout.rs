//! The saved layout: `$XDG_STATE_HOME/oh-my-term/layout.json`, written atomically, owned by one
//! running `omt` at a time through `layout.lock`.

use std::fs::File;
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub version: u32,
    pub active_workspace: usize,
    pub sidebar_visible: bool,
    pub workspaces: Vec<SavedWorkspace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub name: String,
    pub dir: PathBuf,
    pub active_tab: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedTab {
    Shell {
        cwd: PathBuf,
    },
    Claude {
        cwd: PathBuf,
        session_id: String,
        has_conversation: bool,
    },
    File {
        path: PathBuf,
    },
}

/// `$XDG_STATE_HOME/oh-my-term`, or `~/.local/state/oh-my-term`.
pub fn state_dir() -> PathBuf {
    match std::env::var_os("XDG_STATE_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("oh-my-term"),
        _ => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            home.join(".local/state/oh-my-term")
        }
    }
}

/// Holds `layout.lock` for as long as it lives.
pub struct Lock {
    _file: File,
}

/// Takes the lock, or None when another `omt` holds it.
pub fn lock(dir: &Path) -> Option<Lock> {
    std::fs::create_dir_all(dir).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("layout.lock"))
        .ok()?;
    let r = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (r == 0).then_some(Lock { _file: file })
}

pub enum Loaded {
    None,
    Ok(Layout),
    /// The file was unreadable and was renamed to this name.
    SetAside(String),
}

/// Reads the layout; an unreadable one is renamed to `layout.json.bad-<unix seconds>`.
pub fn load(dir: &Path) -> Loaded {
    let path = dir.join("layout.json");
    let Ok(bytes) = std::fs::read(&path) else {
        return Loaded::None;
    };
    match parse(&bytes) {
        Some(l) => Loaded::Ok(l),
        None => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let name = format!("layout.json.bad-{secs}");
            let _ = std::fs::rename(&path, dir.join(&name));
            Loaded::SetAside(name)
        }
    }
}

pub fn parse(bytes: &[u8]) -> Option<Layout> {
    let l: Layout = serde_json::from_slice(bytes).ok()?;
    (l.version == VERSION).then_some(l)
}

/// Writes a temporary file in the same directory, syncs it and renames it over the old one.
pub fn save(dir: &Path, layout: &Layout) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("layout.json.tmp-{}", std::process::id()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(serde_json::to_string_pretty(layout)?.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, dir.join("layout.json"))?;
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Saves on a background thread so the UI never waits on the disk. Only the newest layout
/// waiting to be written is kept; `finish` writes the last one and waits for it.
pub struct Saver {
    tx: Option<crossbeam_channel::Sender<Layout>>,
    done: crossbeam_channel::Receiver<()>,
}

/// How long quitting waits for the last layout to reach the disk. A write cut short leaves the
/// previous layout in place: it goes to a temporary file that is renamed only when complete.
const FINISH_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

impl Saver {
    pub fn new(dir: PathBuf) -> Saver {
        let (tx, rx) = crossbeam_channel::unbounded::<Layout>();
        let (done_tx, done) = crossbeam_channel::bounded::<()>(1);
        let _ = std::thread::Builder::new()
            .name("layout-saver".into())
            .spawn(move || {
                while let Ok(mut l) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        l = newer;
                    }
                    let _ = save(&dir, &l);
                }
                let _ = done_tx.send(());
            });
        Saver { tx: Some(tx), done }
    }

    pub fn save(&self, l: Layout) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(l);
        }
    }

    /// Writes `l` after anything queued, and returns once it is on disk or `FINISH_WAIT` passed.
    pub fn finish(&mut self, l: Layout) {
        self.finish_within(l, FINISH_WAIT);
    }

    pub fn finish_within(&mut self, l: Layout, wait: std::time::Duration) {
        self.save(l);
        self.tx = None;
        let _ = self.done.recv_timeout(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Layout {
        Layout {
            version: 1,
            active_workspace: 1,
            sidebar_visible: true,
            workspaces: vec![
                SavedWorkspace {
                    name: "a".into(),
                    dir: "/a".into(),
                    active_tab: 0,
                    tabs: vec![SavedTab::Shell { cwd: "/a/x".into() }],
                },
                SavedWorkspace {
                    name: "b".into(),
                    dir: "/b".into(),
                    active_tab: 1,
                    tabs: vec![
                        SavedTab::Claude {
                            cwd: "/b".into(),
                            session_id: "s".into(),
                            has_conversation: true,
                        },
                        SavedTab::File {
                            path: "/b/f.rs".into(),
                        },
                    ],
                },
            ],
        }
    }

    #[test]
    fn round_trip_and_literal_shape() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &sample()).unwrap();
        let text = std::fs::read_to_string(dir.path().join("layout.json")).unwrap();
        assert!(text.contains("\"version\": 1"));
        assert!(text.contains("\"kind\": \"claude\""));
        assert!(text.contains("\"has_conversation\": true"));
        match load(dir.path()) {
            Loaded::Ok(l) => assert_eq!(l, sample()),
            _ => panic!("not loaded"),
        }
    }

    #[test]
    fn unreadable_files_are_set_aside() {
        for bad in [
            &b"{not json"[..],
            br#"{"version":2,"active_workspace":0,"sidebar_visible":true,"workspaces":[]}"#,
            br#"{"version":1}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("layout.json"), bad).unwrap();
            match load(dir.path()) {
                Loaded::SetAside(name) => {
                    assert!(name.starts_with("layout.json.bad-"));
                    assert!(dir.path().join(&name).exists());
                    assert!(!dir.path().join("layout.json").exists());
                }
                _ => panic!("not set aside: {}", String::from_utf8_lossy(bad)),
            }
        }
    }

    #[test]
    fn a_failed_write_leaves_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &sample()).unwrap();
        // A temp file left by a process killed before its rename changes nothing.
        std::fs::write(dir.path().join("layout.json.tmp-999"), "{garbage").unwrap();
        assert!(matches!(load(dir.path()), Loaded::Ok(_)));
    }

    #[test]
    fn the_saver_writes_the_last_layout() {
        let dir = tempfile::tempdir().unwrap();
        let mut saver = Saver::new(dir.path().to_path_buf());
        let mut l = sample();
        for i in 0..50 {
            l.active_workspace = i % 2;
            saver.save(l.clone());
        }
        l.active_workspace = 0;
        l.sidebar_visible = false;
        saver.finish_within(l.clone(), std::time::Duration::from_secs(60));
        match load(dir.path()) {
            Loaded::Ok(got) => assert_eq!(got, l),
            _ => panic!("not saved"),
        }
    }

    #[test]
    fn one_lock_holder() {
        let dir = tempfile::tempdir().unwrap();
        let a = lock(dir.path());
        assert!(a.is_some());
        // flock is per open file description: a second open in this process is refused too.
        assert!(lock(dir.path()).is_none());
        drop(a);
        assert!(lock(dir.path()).is_some());
    }
}
