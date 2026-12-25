//! S1: a shell in a tab. Criteria 1-10.

mod common;

use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use ratatui::style::Color;

#[test]
fn c1_one_workspace_one_shell_in_the_current_directory() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    // Status line names the workspace after the directory's basename.
    assert!(
        omt.row(omt.rows as usize - 1).ends_with("work"),
        "{}",
        omt.text()
    );
    omt.line("pwd");
    omt.wait_for(&env.work().to_string_lossy(), 5);
    omt.line("echo $0");
    omt.wait_for("bash", 5);
}

#[test]
fn c2_keys_reach_the_shell_unchanged_except_the_prefix() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("sleep 30");
    std::thread::sleep(Duration::from_millis(300));
    omt.send(b"\x03");
    omt.line("echo after-int");
    omt.wait_for("after-int", 5);
    // ctrl+b ctrl+b sends one 0x02 to the process.
    omt.line("od -An -c");
    std::thread::sleep(Duration::from_millis(300));
    omt.keys(&[b"\x02", b"\x02", b"\r", b"\x04"]);
    omt.wait_for("002", 5);
    if cfg!(target_os = "macos") {
        return; // its bash 3.2 has no bracketed paste
    }
    // A bracketed paste of three lines arrives as one paste: bash with bracketed paste on
    // does not run them until Enter.
    omt.send(b"\x1b[200~echo p1\recho p2\recho p3\x1b[201~");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !omt.text().contains("\np1"),
        "pasted lines ran:\n{}",
        omt.text()
    );
}

#[test]
fn c3_colours_wide_chars_and_alternate_screen() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("clear; printf '\\e[38;2;255;0;0mRED\\e[0m 日本\\n'");
    let t = omt.wait_for("RED 日本", 5);
    let row = t.lines().position(|l| l.starts_with("RED 日本")).unwrap();
    let buf = omt.buffer();
    assert_eq!(buf[(0, row as u16)].fg, Color::Rgb(255, 0, 0));
    assert_eq!(buf[(4, row as u16)].symbol(), "日");
    assert_eq!(buf[(6, row as u16)].symbol(), "本");
    omt.line("printf '\\e[?1049h\\e[2J\\e[HFULL%sSCREEN' X; sleep 1; printf '\\e[?1049l'");
    omt.wait_for("FULLXSCREEN", 5);
    omt.wait_until(5, "the earlier screen back", |t| {
        t.contains("RED 日本") && !t.contains("FULLXSCREEN")
    });
}

#[test]
fn c4_pty_matches_the_content_area_after_resize_and_sidebar() {
    let env = Env::new();
    let mut omt = Omt::start_with(
        &env,
        Opts {
            cols: 80,
            rows: 24,
            ..Default::default()
        },
    );
    omt.ready();
    omt.line("clear; stty size");
    omt.wait_for("22 80", 5);
    omt.resize(120, 40);
    std::thread::sleep(Duration::from_millis(200));
    omt.line("clear; stty size");
    omt.wait_for("38 120", 5);
    omt.prefix("b");
    omt.line("clear; stty size");
    omt.wait_for("38 90", 5);
}

#[test]
fn c5_too_small_keeps_processes() {
    let env = Env::new();
    let mut omt = Omt::start_with(
        &env,
        Opts {
            cols: 80,
            rows: 24,
            ..Default::default()
        },
    );
    omt.ready();
    omt.line("sleep 2; echo survived");
    omt.resize(30, 6);
    omt.wait_for("terminal too small - need 40x8", 5);
    std::thread::sleep(Duration::from_millis(2500));
    omt.resize(80, 24);
    omt.wait_for("survived", 5);
}

#[test]
fn c6_quit_restores_and_exits_zero() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.prefix("q");
    assert_eq!(omt.wait_exit(5), 0);
    let raw = omt.raw();
    let tail = &raw[raw.len().saturating_sub(64)..];
    let s = String::from_utf8_lossy(tail);
    assert!(
        s.contains("\x1b[?1049l") && s.contains("\x1b[?25h"),
        "{s:?}"
    );
}

#[test]
fn c7_sigterm_restores_the_terminal() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    unsafe { libc::kill(omt.pid(), libc::SIGTERM) };
    omt.wait_exit(5);
    let raw = omt.raw();
    let s = String::from_utf8_lossy(&raw[raw.len().saturating_sub(64)..]).into_owned();
    assert!(s.contains("\x1b[?1049l"), "{s:?}");
}

#[test]
#[ignore = "budget test: run with --release -- --ignored"]
fn c8_first_frame_within_100ms() {
    let env = Env::new();
    let start = Instant::now();
    let omt = Omt::start(&env);
    omt.wait_until(2, "first frame", |t| t.contains("work"));
    let took = start.elapsed();
    assert!(
        took < Duration::from_millis(100),
        "first frame after {took:?}"
    );
}

#[test]
fn c9_idle_writes_nothing() {
    let env = Env::new();
    let omt = Omt::start(&env);
    omt.ready();
    std::thread::sleep(Duration::from_millis(1200));
    let before = omt.raw_len();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(omt.raw_len(), before, "omt wrote while idle");
}

#[test]
fn c10_refuses_without_a_terminal_and_inside_itself() {
    let out = Command::new(bin()).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "omt: not a terminal\n"
    );

    let out = Command::new(bin()).arg("--frobnicate").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("usage: omt"));

    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("omt {}\n", env!("CARGO_PKG_VERSION"))
    );

    let out = Command::new(bin()).arg("--help").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("usage: omt"));

    // Inside a live omt: refused. With a stale OMT_SOCKET: starts.
    let env = Env::new();
    let sock = env.path("run/live.sock");
    let _listener = UnixListener::bind(&sock).unwrap();
    let mut inside = Omt::start_with(
        &env,
        Opts {
            env: vec![("OMT_SOCKET", sock.to_string_lossy().into())],
            ..Default::default()
        },
    );
    assert_eq!(inside.wait_exit(5), 1);
    std::thread::sleep(Duration::from_millis(100));
    assert!(String::from_utf8_lossy(&inside.raw()).contains("omt: already inside oh-my-term"));

    let stale = env.path("run/stale.sock");
    let mut ok = Omt::start_with(
        &env,
        Opts {
            env: vec![("OMT_SOCKET", stale.to_string_lossy().into())],
            ..Default::default()
        },
    );
    ok.ready();
    ok.prefix("q");
    assert_eq!(ok.wait_exit(5), 0);
}
