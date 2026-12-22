//! S4: Claude Code sessions. Criteria 29-38 and 64, against a stand-in `claude` that runs the
//! hooks omt passes it exactly as Claude Code does.

mod common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use serde_json::Value;

fn fake_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake-claude")
}

fn start(env: &Env) -> Omt {
    let path = format!(
        "{}:{}",
        fake_dir().display(),
        std::env::var("PATH").unwrap()
    );
    let log = env.path("claude.log").to_string_lossy().into_owned();
    let fail = env.path("fail-resume").to_string_lossy().into_owned();
    let omt = Omt::start_with(
        env,
        Opts {
            env: vec![
                ("PATH", path),
                ("FAKE_CLAUDE_LOG", log),
                ("FAKE_CLAUDE_FAIL_RESUME", fail),
            ],
            ..Default::default()
        },
    );
    omt.ready();
    omt
}

fn launches(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(env.path("claude.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn wait_launches(env: &Env, n: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let l = launches(env);
        if l.len() >= n {
            std::thread::sleep(Duration::from_millis(300));
            return l;
        }
        if Instant::now() > deadline {
            let _ = std::fs::copy(
                env.path("trace.log"),
                "/tmp/claude-1000/s/680565674701/scratchpad/fail-trace.log",
            );
            panic!("only {} of {n} launches", l.len());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs `omt hook` by hand from the visible shell tab, as Claude Code would for tab `tab`.
fn fire(omt: &mut Omt, tab: u64, json: &str) {
    omt.line(&format!(
        "echo '{json}' | OMT_TAB={tab} {} hook; echo fired-$((40+2))",
        bin()
    ));
    omt.wait_until(5, "fired", |t| t.contains("fired-42"));
    omt.line("clear");
    std::thread::sleep(Duration::from_millis(150));
}

fn arg<'a>(launch: &'a Value, name: &str) -> Option<&'a str> {
    let argv = launch["argv"].as_array().unwrap();
    let i = argv.iter().position(|a| a == name)?;
    argv[i + 1].as_str()
}

/// Opens the sessions list and returns its text.
fn sessions(omt: &mut Omt) -> String {
    omt.prefix("s");
    let t = omt.text();
    omt.send(b"\x1b");
    std::thread::sleep(Duration::from_millis(60));
    t
}

fn claude_cmd(omt: &mut Omt, cmd: &str) {
    omt.line(cmd);
    omt.wait_for(&format!("ok {}", cmd.split_whitespace().next().unwrap()), 5);
    std::thread::sleep(Duration::from_millis(100));
}

fn wait_state(omt: &mut Omt, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let t = sessions(omt);
        if t.contains(needle) {
            return;
        }
        if Instant::now() > deadline {
            panic!("no {needle:?} in sessions:\n{t}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn c29_starts_claude_with_tracking_on_the_command_line() {
    let env = Env::new();
    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    let l = &launches(&env)[0];
    let sid = arg(l, "--session-id").unwrap();
    let parsed = uuid::Uuid::parse_str(sid).unwrap();
    assert_eq!(parsed.get_version_num(), 4);
    let settings: Value = serde_json::from_str(arg(l, "--settings").unwrap()).unwrap();
    for e in oh_my_term::claude::HOOK_EVENTS {
        let h = &settings["hooks"][e][0]["hooks"][0];
        assert_eq!(h["command"], bin(), "{e}");
        assert_eq!(h["args"], serde_json::json!(["hook"]));
        assert_eq!(h["timeout"], 2);
    }
    assert_eq!(l["OMT_TAB"], "2");
    assert_eq!(l["cwd"], env.work().to_string_lossy().as_ref());
    assert!(omt.row(0).contains(" 2 claude"), "{}", omt.row(0));
    wait_state(&mut omt, "work #2 idle");
}

#[test]
fn c30_no_claude_on_path() {
    let env = Env::new();
    let bin_dir = env.path("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    for tool in ["bash", "sleep", "env", "stty", "cat"] {
        if let Ok(p) = which(tool) {
            std::os::unix::fs::symlink(p, bin_dir.join(tool)).unwrap();
        }
    }
    let mut omt = Omt::start_with(
        &env,
        Opts {
            env: vec![("PATH", bin_dir.to_string_lossy().into())],
            ..Default::default()
        },
    );
    omt.ready();
    omt.prefix("a");
    omt.wait_for("claude not found on PATH", 3);
    assert!(!omt.row(0).contains(" 2 "), "{}", omt.row(0));
}

fn which(tool: &str) -> Result<PathBuf, ()> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(tool))
        .find(|p| p.exists())
        .ok_or(())
}

fn hash_tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(hash_tree(&p));
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn c31_never_writes_claude_files() {
    let env = Env::new();
    let home_claude = env.path("home/.claude");
    std::fs::create_dir_all(&home_claude).unwrap();
    std::fs::write(home_claude.join("settings.json"), "{\"x\":1}").unwrap();
    std::fs::write(env.path("home/.claude.json"), "{}").unwrap();
    std::fs::create_dir_all(env.work().join(".claude")).unwrap();
    std::fs::write(env.work().join(".claude/settings.local.json"), "{}").unwrap();
    let before = (
        hash_tree(&home_claude),
        std::fs::read(env.path("home/.claude.json")).unwrap(),
        hash_tree(&env.work().join(".claude")),
    );

    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    claude_cmd(&mut omt, "prompt");
    omt.line("quit");
    omt.wait_for("press Enter to resume", 5);
    omt.send(b"\r");
    omt.wait_for("fake claude ready", 5);
    omt.prefix("x");
    omt.wait_for("Close tab?", 3);
    omt.send(b"y");
    omt.prefix("q");
    omt.wait_exit(5);
    let after = (
        hash_tree(&home_claude),
        std::fs::read(env.path("home/.claude.json")).unwrap(),
        hash_tree(&env.work().join(".claude")),
    );
    assert_eq!(before, after);
}

#[test]
fn c32_c34_c64_states_follow_the_events() {
    let env = Env::new();
    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    wait_state(&mut omt, "#2 idle");
    let sid = arg(&launches(&env)[0], "--session-id").unwrap().to_string();
    let ev = |name: &str, extra: &str| {
        format!("{{\"session_id\":\"{sid}\",\"hook_event_name\":\"{name}\"{extra}}}")
    };
    // Drive the Claude tab's events from the shell tab, so no key reaches the Claude tab.
    omt.prefix("1");
    omt.ready();
    fire(&mut omt, 2, &ev("UserPromptSubmit", ""));
    wait_state(&mut omt, "#2 working");
    fire(
        &mut omt,
        2,
        &ev(
            "PermissionRequest",
            ",\"tool_name\":\"Bash\",\"agent_id\":\"a1\"",
        ),
    );
    wait_state(&mut omt, "#2 needs you");
    assert!(omt.text().contains("work (2) ●1"), "{}", omt.text());
    assert!(omt.row(0).contains("●"), "{}", omt.row(0));
    fire(
        &mut omt,
        2,
        &ev("PostToolUse", ",\"tool_name\":\"Bash\",\"agent_id\":\"a2\""),
    );
    wait_state(&mut omt, "#2 needs you");
    fire(
        &mut omt,
        2,
        &ev("PostToolUse", ",\"tool_name\":\"Read\",\"agent_id\":\"a1\""),
    );
    wait_state(&mut omt, "#2 needs you");
    fire(
        &mut omt,
        2,
        &ev("PreToolUse", ",\"tool_name\":\"Bash\",\"agent_id\":\"a1\""),
    );
    wait_state(&mut omt, "#2 needs you");
    fire(
        &mut omt,
        2,
        &ev("PostToolUse", ",\"tool_name\":\"Bash\",\"agent_id\":\"a1\""),
    );
    wait_state(&mut omt, "#2 working");
    fire(&mut omt, 2, &ev("SessionStart", ",\"source\":\"compact\""));
    wait_state(&mut omt, "#2 working");
    fire(
        &mut omt,
        2,
        "{\"session_id\":\"other\",\"hook_event_name\":\"Stop\"}",
    );
    wait_state(&mut omt, "#2 working");
    fire(
        &mut omt,
        2,
        &ev("Notification", ",\"notification_type\":\"idle_prompt\""),
    );
    wait_state(&mut omt, "#2 working");
    fire(
        &mut omt,
        2,
        &ev("PreToolUse", ",\"tool_name\":\"AskUserQuestion\""),
    );
    wait_state(&mut omt, "#2 needs you");
    // Criterion 64: a key typed into the waiting tab is the answer.
    omt.prefix("2");
    wait_state(&mut omt, "#2 needs you");
    omt.send(b"1");
    wait_state(&mut omt, "#2 working");
    // Stop while the tab is visible: idle.
    omt.prefix("1");
    fire(
        &mut omt,
        2,
        &ev(
            "Notification",
            ",\"notification_type\":\"permission_prompt\"",
        ),
    );
    wait_state(&mut omt, "#2 needs you");
    fire(&mut omt, 2, &ev("Interrupt", ""));
    wait_state(&mut omt, "#2 done");
}

#[test]
fn c32_hidden_stop_is_done() {
    let env = Env::new();
    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    // Fire Stop from a hidden tab by running the hook by hand from tab 1.
    let sid = arg(&launches(&env)[0], "--session-id").unwrap().to_string();
    omt.prefix("1");
    omt.ready();
    let payload = format!("{{\"session_id\":\"{sid}\",\"hook_event_name\":\"Stop\"}}");
    omt.line(&format!("echo '{payload}' | OMT_TAB=2 {} hook", bin()));
    wait_state(&mut omt, "#2 done");
    assert!(omt.row(0).contains("✓"), "{}", omt.row(0));
    omt.prefix("2");
    wait_state(&mut omt, "#2 idle");
    // No BEL ever reaches the host terminal.
    omt.prefix("1");
    omt.line("printf '\\a'; echo rang");
    omt.wait_for("rang", 3);
    assert!(!omt.raw().contains(&0x07), "BEL forwarded");
}

#[test]
fn c33_sessions_list_jumps() {
    let env = Env::new();
    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    omt.prefix("1");
    omt.ready();
    omt.prefix("s");
    omt.wait_for("work #2", 3);
    omt.send(b"\r");
    omt.wait_for("fake claude ready", 3);
    claude_cmd(&mut omt, "prompt");
}

#[test]
fn c35_hook_is_silent_and_quick_on_every_path() {
    let env = Env::new();
    let run = |envs: Vec<(&str, String)>, stdin: &[u8]| {
        let t = Instant::now();
        let mut c = Command::new(bin())
            .arg("hook")
            .env_clear()
            .envs(envs)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(stdin).unwrap();
        let out = c.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    };
    let ev = br#"{"hook_event_name":"Stop","session_id":"s"}"#;
    run(vec![], ev);
    run(
        vec![
            (
                "OMT_SOCKET",
                env.path("run/gone.sock").to_string_lossy().into(),
            ),
            ("OMT_TAB", "2".into()),
        ],
        ev,
    );
    run(
        vec![
            (
                "OMT_SOCKET",
                env.path("run/gone.sock").to_string_lossy().into(),
            ),
            ("OMT_TAB", "2".into()),
        ],
        b"not json",
    );
    let sock = env.path("run/deaf.sock");
    let _l = UnixListener::bind(&sock).unwrap();
    run(
        vec![
            ("OMT_SOCKET", sock.to_string_lossy().into()),
            ("OMT_TAB", "2".into()),
        ],
        ev,
    );
}

#[test]
fn c36_socket_is_private_and_drops_junk() {
    let env = Env::new();
    let mut omt = start(&env);
    let dir = env.path("run/oh-my-term");
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let sock = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // A Stop naming the shell tab, a missing tab and junk change nothing and crash nothing.
    let mut s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
    s.write_all(b"garbage\n{\"tab\":\"1\",\"event\":{\"hook_event_name\":\"Stop\"}}\n{\"tab\":\"99\",\"event\":{\"hook_event_name\":\"Stop\"}}\n")
        .unwrap();
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
    omt.line("echo alive");
    omt.wait_for("alive", 3);
    omt.prefix("q");
    omt.wait_exit(5);
    assert!(!sock.exists(), "socket left behind");
}

#[test]
fn c37_c38_ended_tabs_resume() {
    let env = Env::new();
    let mut omt = start(&env);
    omt.prefix("a");
    omt.wait_for("fake claude ready", 5);
    let first = arg(&launches(&env)[0], "--session-id").unwrap().to_string();
    // Never prompted: Enter starts a new one.
    omt.line("quit");
    wait_trace(&env, "exit tab 2", 1);
    omt.wait_for("Claude session ended - press Enter to start a new one", 5);
    omt.send(b"x");
    std::thread::sleep(Duration::from_millis(100));
    omt.send(b"\r");
    let second = arg(&wait_launches(&env, 2)[1], "--session-id")
        .unwrap()
        .to_string();
    assert_ne!(first, second);
    // Prompted, then /clear: resume targets the id /clear created.
    claude_cmd(&mut omt, "prompt");
    omt.line("clear");
    let t = omt.wait_for("cleared ", 5);
    let cleared = t
        .lines()
        .find_map(|l| l.trim().strip_prefix("cleared "))
        .unwrap()
        .to_string();
    // No prompt after /clear: the tab did receive one, so the new id is resumed.
    wait_trace(&env, &format!("Some(\"{cleared}\")"), 1);
    omt.line("quit");
    wait_trace(&env, "exit tab 2", 2);
    omt.wait_for("Claude session ended - press Enter to resume", 5);
    omt.send(b"\r");
    assert_eq!(
        arg(&wait_launches(&env, 3)[2], "--resume"),
        Some(cleared.as_str())
    );
    // A resume that fails keeps the id: Enter retries, n starts a new one.
    omt.line("quit");
    wait_trace(&env, "exit tab 2", 3);
    omt.wait_for("press Enter to resume", 5);
    std::fs::write(env.path("fail-resume"), "").unwrap();
    omt.send(b"\r");
    wait_launches(&env, 4);
    wait_trace(&env, "exit tab 2", 4);
    let t = omt.wait_for("Claude could not resume this session", 5);
    assert!(
        t.replace('\n', " ")
            .contains("(it may be running in the background) - Enter retries, n starts a new one"),
        "{t}"
    );
    omt.send(b"\r");
    assert_eq!(
        arg(&wait_launches(&env, 5)[4], "--resume"),
        Some(cleared.as_str())
    );
    wait_trace(&env, "exit tab 2", 5);
    omt.wait_for("could not resume", 5);
    std::fs::remove_file(env.path("fail-resume")).unwrap();
    omt.send(b"n");
    let fresh = arg(&wait_launches(&env, 6)[5], "--session-id")
        .unwrap()
        .to_string();
    assert_ne!(fresh, cleared);
}

/// Against the real Claude Code, with the user's own sign-in. Run by hand:
/// `cargo test --test s4_claude real_claude -- --ignored --nocapture`
#[test]
#[ignore = "uses the real claude and the user's account"]
fn real_claude_reports_its_state() {
    let env = Env::new();
    let home = std::env::var("HOME").unwrap();
    let mut omt = Omt::start_with(
        &env,
        Opts {
            cols: 140,
            rows: 40,
            cwd: Some(Path::new(env!("CARGO_MANIFEST_DIR"))),
            env: vec![("HOME", home)],
        },
    );
    omt.ready();
    omt.prefix("a");
    omt.prefix("b");
    // Accept whatever startup dialog appears, then wait for the first hook.
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let t = omt.text();
        if t.contains("#2 idle") {
            break;
        }
        if t.contains("External imports") {
            omt.send(b"\x1b");
        }
        assert!(Instant::now() < deadline, "never idle:\n{t}");
        std::thread::sleep(Duration::from_millis(1000));
    }
    omt.send(b"Reply with the single word: pong");
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(1000));
        if omt.text().contains("#2 working") {
            break;
        }
        omt.send(b"\r");
    }
    eprintln!(
        "raw tail: {:?}",
        String::from_utf8_lossy(&omt.raw()[omt.raw().len().saturating_sub(300)..])
    );
    omt.wait_until(30, "working", |t| t.contains("#2 working"));
    omt.wait_until(90, "idle after the turn", |t| {
        t.contains("#2 idle") && t.contains("pong")
    });
    eprintln!("{}", omt.text());
}
