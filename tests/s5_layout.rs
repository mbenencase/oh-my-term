//! S5: the layout comes back. Criteria 39-43.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use serde_json::Value;

fn layout_file(env: &Env) -> PathBuf {
    env.state().join("oh-my-term/layout.json")
}

/// The saved layout; it is written off the UI thread, so it may take a moment to appear.
fn layout(env: &Env) -> Value {
    serde_json::from_slice(&saved(env)).unwrap()
}

fn saved(env: &Env) -> Vec<u8> {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match std::fs::read(layout_file(env)) {
            Ok(b) => return b,
            Err(e) if std::time::Instant::now() > deadline => panic!("no layout saved: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn status(omt: &Omt) -> String {
    omt.row(omt.rows as usize - 1)
}

fn fake_path() -> String {
    format!(
        "{}/tests/fake-claude:{}",
        env!("CARGO_MANIFEST_DIR"),
        std::env::var("PATH").unwrap()
    )
}

#[test]
fn c39_c40_quit_and_come_back() {
    let env = Env::new();
    std::fs::create_dir_all(env.path("home/proj")).unwrap();
    let log = env.path("claude.log");
    let opts = || Opts {
        env: vec![
            ("PATH", fake_path()),
            ("FAKE_CLAUDE_LOG", log.to_string_lossy().into_owned()),
        ],
        ..Default::default()
    };
    let mut omt = Omt::start_with(&env, opts());
    omt.ready();
    omt.line("cd /tmp");
    omt.prefix("c");
    omt.wait_until(3, "saved two tabs", |_| {
        layout(&env)["workspaces"][0]["tabs"]
            .as_array()
            .unwrap()
            .len()
            == 2
    });
    omt.ready();
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    omt.line("prompt");
    omt.wait_for("ok prompt", 5);
    omt.prefix("1");
    omt.prefix("b");
    omt.prefix("q");
    omt.wait_for("Quit? 1 running", 3);
    omt.send(b"y");
    omt.wait_exit(5);
    let saved = layout(&env);
    assert_eq!(saved["version"], 1);
    let tmp = std::path::Path::new("/tmp").canonicalize().unwrap(); // a symlink on macOS
    assert_eq!(
        saved["workspaces"][0]["tabs"][0]["cwd"],
        tmp.to_str().unwrap()
    );
    assert_eq!(saved["workspaces"][0]["tabs"][2]["kind"], "claude");
    assert_eq!(saved["workspaces"][0]["tabs"][2]["has_conversation"], true);
    assert_eq!(saved["workspaces"][0]["active_tab"], 0);
    assert_eq!(saved["sidebar_visible"], true);
    let launches_before = std::fs::read_to_string(&log).unwrap().lines().count();

    let mut omt = Omt::start_with(&env, opts());
    omt.ready();
    let t = omt.wait_for("Workspaces", 3);
    assert!(t.contains("work (3)"), "{t}");
    omt.line("pwd");
    omt.wait_for(&format!("│{}\n", tmp.display()), 5);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        launches_before,
        "claude started at launch"
    );
    omt.prefix("3");
    omt.wait_for("Claude session ended - press Enter to resume", 3);
    omt.send(b"\r");
    omt.wait_for("fake claude ready", 5);
    let last: Value = serde_json::from_str(
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    let argv: Vec<&str> = last["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(argv[0], "--resume");
    assert_eq!(argv[1], saved["workspaces"][0]["tabs"][2]["session_id"]);
}

#[test]
fn c40_gone_directories_and_files() {
    let env = Env::new();
    let dir = env.state().join("oh-my-term");
    std::fs::create_dir_all(&dir).unwrap();
    let work = env.work();
    let l = serde_json::json!({
        "version": 1, "active_workspace": 0, "sidebar_visible": false,
        "workspaces": [{ "name": "w", "dir": work, "active_tab": 0, "tabs": [
            { "kind": "shell", "cwd": "/no/such/dir" },
            { "kind": "file", "path": "/no/such/file.rs" }
        ]}]
    });
    std::fs::write(dir.join("layout.json"), l.to_string()).unwrap();
    let mut omt = Omt::start(&env);
    omt.ready();
    let s = status(&omt);
    assert!(
        s.contains("directory gone: /no/such/dir") && s.contains("file gone: /no/such/file.rs"),
        "{s}"
    );
    omt.line("pwd");
    omt.wait_for(&work.to_string_lossy(), 5);
    assert!(!omt.row(0).contains(" 2 "), "{}", omt.row(0));
}

#[test]
fn c41_unreadable_layout_is_set_aside() {
    let env = Env::new();
    let dir = env.state().join("oh-my-term");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("layout.json"), "{oops").unwrap();
    let omt = Omt::start(&env);
    omt.ready();
    let s = status(&omt);
    assert!(
        s.starts_with("saved layout was unreadable - kept as layout.json.bad-"),
        "{s}"
    );
    let kept: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("layout.json.bad-")
        })
        .collect();
    assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "{oops");
}

#[test]
fn c42_second_instance_never_saves() {
    let env = Env::new();
    let mut first = Omt::start(&env);
    first.ready();
    let before = saved(&env);
    let mut second = Omt::start(&env);
    second.ready();
    assert!(
        status(&second)
            .starts_with("another oh-my-term is running - this window's layout will not be saved"),
        "{}",
        status(&second)
    );
    second.prefix("c");
    second.ready();
    second.prefix("q");
    second.wait_exit(5);
    assert_eq!(std::fs::read(layout_file(&env)).unwrap(), before);
    first.prefix("q");
    first.wait_exit(5);
}

#[test]
fn c43_sighup_saves_without_asking() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("cd /usr");
    omt.line("sleep 100");
    std::thread::sleep(Duration::from_millis(300));
    unsafe { libc::kill(omt.pid(), libc::SIGHUP) };
    omt.wait_exit(5);
    assert_eq!(layout(&env)["workspaces"][0]["tabs"][0]["cwd"], "/usr");
}
