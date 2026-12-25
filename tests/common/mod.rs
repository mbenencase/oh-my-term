//! Drives the real `omt` binary through a PTY and reads its screen back through the same VT
//! emulator the app uses.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oh_my_term::term::Screen;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub struct Env {
    pub root: tempfile::TempDir,
}

impl Drop for Env {
    fn drop(&mut self) {
        if std::thread::panicking()
            && let Ok(dir) = std::env::var("OMT_KEEP_TRACES")
        {
            let name = std::thread::current()
                .name()
                .unwrap_or("test")
                .replace("::", "-");
            let _ = std::fs::copy(self.path("trace.log"), format!("{dir}/{name}.trace"));
        }
    }
}

impl Env {
    pub fn new() -> Self {
        // macOS's own temp directory has a path too long for the status row.
        let root = if cfg!(target_os = "macos") {
            tempfile::tempdir_in("/tmp").unwrap()
        } else {
            tempfile::tempdir().unwrap()
        };
        for d in ["home", "state", "run", "work"] {
            std::fs::create_dir_all(root.path().join(d)).unwrap();
        }
        Env { root }
    }
    pub fn path(&self, p: &str) -> PathBuf {
        self.root.path().join(p)
    }
    pub fn work(&self) -> PathBuf {
        self.path("work").canonicalize().unwrap()
    }
    pub fn state(&self) -> PathBuf {
        self.path("state")
    }
}

/// Waits until the trace log holds at least `n` lines containing `needle`.
pub fn wait_trace(env: &Env, needle: &str, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let count = std::fs::read_to_string(env.path("trace.log"))
            .unwrap_or_default()
            .matches(needle)
            .count();
        if count >= n {
            std::thread::sleep(Duration::from_millis(100));
            return;
        }
        assert!(
            Instant::now() < deadline,
            "trace has {count} of {n} {needle:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub struct Omt {
    pub master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    screen: Arc<Mutex<Screen>>,
    raw: Arc<Mutex<Vec<u8>>>,
    pub cols: u16,
    pub rows: u16,
}

pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_omt")
}

pub struct Opts<'a> {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<&'a Path>,
    pub env: Vec<(&'a str, String)>,
}

impl Default for Opts<'_> {
    fn default() -> Self {
        Opts {
            cols: 100,
            rows: 30,
            cwd: None,
            env: vec![],
        }
    }
}

impl Omt {
    pub fn start(env: &Env) -> Omt {
        Self::start_with(env, Opts::default())
    }

    pub fn start_with(env: &Env, o: Opts) -> Omt {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: o.rows,
                cols: o.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut cmd = CommandBuilder::new(bin());
        let cwd = o.cwd.map(Path::to_path_buf).unwrap_or_else(|| env.work());
        cmd.cwd(cwd);
        cmd.env_clear();
        cmd.env("PATH", std::env::var("PATH").unwrap());
        cmd.env("HOME", env.path("home"));
        cmd.env("XDG_STATE_HOME", env.path("state"));
        cmd.env("XDG_RUNTIME_DIR", env.path("run"));
        cmd.env("SHELL", "/bin/bash");
        cmd.env("TERM", "xterm-256color");
        cmd.env("LANG", "C.UTF-8");
        cmd.env("PS1", "$ ");
        cmd.env("BASH_ENV", "");
        cmd.env("INPUTRC", "/dev/null");
        cmd.env("OMT_TRACE", env.path("trace.log"));
        for (k, v) in o.env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let screen = Arc::new(Mutex::new(Screen::new(o.cols, o.rows)));
        let raw = Arc::new(Mutex::new(Vec::new()));
        let (s2, r2) = (screen.clone(), raw.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                s2.lock().unwrap().advance(&buf[..n]);
                r2.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Omt {
            master: pair.master,
            writer,
            child,
            screen,
            raw,
            cols: o.cols,
            rows: o.rows,
        }
    }

    pub fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    /// Sends each byte group with a pause, so separate keys are read as separate keys.
    pub fn keys(&mut self, groups: &[&[u8]]) {
        for g in groups {
            self.send(g);
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    pub fn prefix(&mut self, key: &str) {
        self.send(b"\x02");
        std::thread::sleep(Duration::from_millis(40));
        self.send(key.as_bytes());
        std::thread::sleep(Duration::from_millis(80));
    }

    pub fn line(&mut self, cmd: &str) {
        self.send(cmd.as_bytes());
        self.send(b"\r");
    }

    pub fn text(&self) -> String {
        let s = self.screen.lock().unwrap();
        (0..self.rows as usize)
            .map(|r| s.row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn row(&self, r: usize) -> String {
        self.screen.lock().unwrap().row_text(r)
    }

    pub fn buffer(&self) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, self.cols, self.rows));
        self.screen
            .lock()
            .unwrap()
            .draw(Rect::new(0, 0, self.cols, self.rows), &mut buf);
        buf
    }

    /// The keyboard and mouse modes omt put the host terminal in.
    pub fn host_modes(&self) -> oh_my_term::hostmodes::ChildModes {
        self.screen.lock().unwrap().modes()
    }

    pub fn raw_len(&self) -> usize {
        self.raw.lock().unwrap().len()
    }

    pub fn raw(&self) -> Vec<u8> {
        self.raw.lock().unwrap().clone()
    }

    pub fn wait_for(&self, needle: &str, secs: u64) -> String {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let t = self.text();
            if t.contains(needle) {
                return t;
            }
            if Instant::now() > deadline {
                panic!(
                    "timed out waiting for {needle:?}; threads: {}; screen:\n{t}",
                    self.threads()
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait_until(&self, secs: u64, what: &str, f: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let t = self.text();
            if f(&t) {
                return t;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for {what}; screen:\n{t}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait_gone(&self, needle: &str, secs: u64) {
        self.wait_until(secs, &format!("{needle:?} to disappear"), |t| {
            !t.contains(needle)
        });
    }

    /// Waits for the process to exit; returns its exit code.
    pub fn wait_exit(&mut self, secs: u64) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(st) = self.child.try_wait().unwrap() {
                return st.exit_code();
            }
            if Instant::now() > deadline {
                panic!(
                    "omt did not exit; threads: {}; screen:\n{}",
                    self.threads(),
                    self.text()
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Each thread of omt with what it is blocked in, for timeouts.
    pub fn threads(&self) -> String {
        let pid = self.pid();
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/task")) {
            for e in rd.flatten() {
                let p = e.path();
                let comm = std::fs::read_to_string(p.join("comm")).unwrap_or_default();
                let wchan = std::fs::read_to_string(p.join("wchan")).unwrap_or_default();
                let stat = std::fs::read_to_string(p.join("stat")).unwrap_or_default();
                let state = stat
                    .rsplit(')')
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                out.push(format!("{}={}:{}", comm.trim(), state, wchan));
            }
        }
        out.join(" ")
    }

    pub fn pid(&self) -> i32 {
        self.child.process_id().unwrap() as i32
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        self.screen.lock().unwrap().resize(cols, rows);
        self.cols = cols;
        self.rows = rows;
    }

    /// Waits for the shell prompt in the content area.
    pub fn ready(&self) {
        self.wait_for("$", 10);
        std::thread::sleep(Duration::from_millis(150));
    }
}

impl Drop for Omt {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
