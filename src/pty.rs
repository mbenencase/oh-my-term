//! One PTY per shell or Claude tab. A reader thread per PTY hands its output on as events.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use crossbeam_channel::Sender;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

#[cfg(not(target_os = "macos"))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(not(target_os = "macos"))]
pub use linux::{process_cwd, process_name, session_jobs};
#[cfg(target_os = "macos")]
pub use macos::{process_cwd, process_name, session_jobs};

pub type TabId = u64;

pub enum PtyEvent {
    Output(TabId, Vec<u8>),
    /// The reader reached end of file: the process and every holder of the slave are gone.
    Closed(TabId),
}

pub struct Spec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    pid: Option<u32>,
}

impl Pty {
    pub fn spawn(
        id: TabId,
        spec: &Spec,
        cols: u16,
        rows: u16,
        tx: Sender<PtyEvent>,
    ) -> Result<Pty> {
        let system = native_pty_system();
        let pair = system
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("openpty")?;
        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("spawn {}", spec.program))?;
        drop(pair.slave);
        let pid = child.process_id();
        let mut reader = pair.master.try_clone_reader().context("pty reader")?;
        let writer = pair.master.take_writer().context("pty writer")?;
        std::thread::Builder::new()
            .name(format!("pty-{id}"))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if tx.send(PtyEvent::Output(id, buf[..n].to_vec())).is_err() {
                                return;
                            }
                        }
                    }
                }
                let _ = tx.send(PtyEvent::Closed(id));
            })?;
        Ok(Pty {
            master: pair.master,
            writer,
            child,
            pid,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// True while the spawned process has not exited.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The foreground process group of the terminal, when it is not the spawned process itself:
    /// a job the shell is running. Returns its pid.
    pub fn foreground_job(&self) -> Option<u32> {
        let leader = self.master.process_group_leader()?;
        let own = self.pid? as i32;
        (leader > 0 && leader != own).then_some(leader as u32)
    }

    /// Ends the process: SIGHUP to its process group, as a closing terminal would, then
    /// SIGKILL if it is still there.
    pub fn terminate(&mut self) {
        if let Some(pid) = self.pid {
            unsafe {
                libc::kill(-(pid as i32), libc::SIGHUP);
                libc::kill(pid as i32, libc::SIGHUP);
            }
        }
        for _ in 0..20 {
            if !self.alive() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Finds a program on PATH, as a shell would.
pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_a_live_process() {
        let me = std::process::id();
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(process_cwd(me), Some(cwd));
        assert!(process_name(me).is_some_and(|n| !n.is_empty()));
    }

    #[test]
    fn session_jobs_lists_the_others_in_the_session() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let leader = unsafe { libc::getsid(0) } as u32;
        let jobs = session_jobs(leader);
        let _ = child.kill();
        let _ = child.wait();
        assert!(jobs.contains(&(child.id(), "sleep".into())), "{jobs:?}");
        assert!(jobs.iter().all(|(pid, _)| *pid != leader));
    }

    /// Another user's process (`sudo ...`) is running work too, so it must have a name.
    #[test]
    fn names_a_process_of_another_user() {
        assert!(process_name(1).is_some_and(|n| !n.is_empty()));
    }
}
