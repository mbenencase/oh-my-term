//! Recovery files (door 3): the unsaved text of a file tab, kept when `omt` is ended by a signal
//! or loses its terminal. One file per edited path at
//! `$XDG_STATE_HOME/oh-my-term/recovery/<sha256 of the path>.json`.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    pub version: u32,
    pub path: PathBuf,
    pub saved_at: String,
    pub content: String,
}

pub fn dir(state_dir: &Path) -> PathBuf {
    state_dir.join("recovery")
}

fn file_for(dir: &Path, path: &Path) -> PathBuf {
    let h = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{hex}.json"))
}

/// Local time as `2026-12-21 14:03:05`.
pub fn now() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let n = libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            c"%Y-%m-%d %H:%M:%S".as_ptr(),
            &tm,
        );
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

pub fn write(dir: &Path, path: &Path, content: &str, saved_at: &str) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let r = Recovery {
        version: VERSION,
        path: path.to_path_buf(),
        saved_at: saved_at.to_string(),
        content: content.to_string(),
    };
    let target = file_for(dir, path);
    let tmp = target.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(serde_json::to_string(&r)?.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, &target)
}

pub fn read(dir: &Path, path: &Path) -> Option<Recovery> {
    let r: Recovery = serde_json::from_slice(&std::fs::read(file_for(dir, path)).ok()?).ok()?;
    (r.version == VERSION && r.path == path).then_some(r)
}

pub fn remove(dir: &Path, path: &Path) {
    let _ = std::fs::remove_file(file_for(dir, path));
}

/// Every readable recovery file, oldest path first by name.
pub fn list(dir: &Path) -> Vec<Recovery> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<Recovery> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Recovery>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|r| r.version == VERSION)
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_modes_and_removal() {
        let d = tempfile::tempdir().unwrap();
        let rd = dir(d.path());
        let p = Path::new("/x/a.txt");
        write(&rd, p, "edited\n", "2026-12-21 10:00:00").unwrap();
        let r = read(&rd, p).unwrap();
        assert_eq!(r.content, "edited\n");
        assert_eq!(r.saved_at, "2026-12-21 10:00:00");
        assert_eq!(
            std::fs::metadata(&rd).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let f = std::fs::read_dir(&rd)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["path"], "/x/a.txt");
        assert_eq!(list(&rd).len(), 1);
        remove(&rd, p);
        assert!(read(&rd, p).is_none());
        assert!(list(&rd).is_empty());
    }

    #[test]
    fn time_format() {
        let t = now();
        assert_eq!(t.len(), 19, "{t}");
        assert_eq!(&t[4..5], "-");
    }
}
