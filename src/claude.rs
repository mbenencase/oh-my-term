//! Claude Code sessions: the command line a Claude tab runs, the `omt hook` command Claude Code
//! runs, the socket that carries its events, and the reducer that turns events into a state.
//! Nothing here writes a file under `~/.claude` or a `.claude/` directory: tracking is passed on
//! the command line and in the environment only.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossbeam_channel::Sender;
use serde_json::Value;

use crate::model::ClaudeTab;
use crate::pty::Spec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeState {
    Started,
    Idle,
    Working,
    NeedsYou,
    Done,
    Ended,
}

impl ClaudeState {
    pub fn label(self) -> &'static str {
        match self {
            ClaudeState::Started => "started",
            ClaudeState::Idle => "idle",
            ClaudeState::Working => "working",
            ClaudeState::NeedsYou => "needs you",
            ClaudeState::Done => "done",
            ClaudeState::Ended => "ended",
        }
    }

    /// Counted on the workspace row: sessions waiting on the user.
    pub fn wants_attention(self) -> bool {
        matches!(self, ClaudeState::NeedsYou | ClaudeState::Done)
    }
}

pub const HOOK_EVENTS: [&str; 11] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
];

const BLOCKING_NOTIFICATIONS: [&str; 4] = [
    "permission_prompt",
    "elicitation_dialog",
    "elicitation_url_dialog",
    "agent_needs_input",
];
const QUESTION_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HookEvent {
    pub name: String,
    pub session_id: Option<String>,
    pub tool_name: Option<String>,
    pub notification_type: Option<String>,
    pub agent_id: Option<String>,
    pub source: Option<String>,
}

impl HookEvent {
    pub fn from_json(v: &Value) -> Option<HookEvent> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Some(HookEvent {
            name: s("hook_event_name")?,
            session_id: s("session_id"),
            tool_name: s("tool_name"),
            notification_type: s("notification_type"),
            agent_id: s("agent_id"),
            source: s("source"),
        })
    }
}

/// Applies one event to a Claude tab. `visible` is whether the tab is on screen.
pub fn reduce(tab: &mut ClaudeTab, ev: &HookEvent, visible: bool) {
    use ClaudeState::*;
    if tab.state == Ended {
        return;
    }
    let tool = ev.tool_name.as_deref();
    if ev.name != "SessionStart"
        && ev
            .session_id
            .as_ref()
            .is_some_and(|id| *id != tab.session_id)
    {
        return;
    }
    let pending = |tab: &mut ClaudeTab| {
        tab.state = NeedsYou;
        tab.pending_tool = tool.map(|t| (t.to_string(), ev.agent_id.clone()));
    };
    match ev.name.as_str() {
        "SessionStart" if ev.source.as_deref() == Some("compact") => {}
        "SessionStart" => {
            if let Some(id) = &ev.session_id
                && *id != tab.session_id
            {
                // /clear or /resume: the tab follows the new id. Whether a new conversation
                // is offered depends on the tab ever having received a prompt (criterion 38).
                tab.session_id = id.clone();
            }
            tab.got_session_start = true;
            tab.state = Idle;
            tab.pending_tool = None;
        }
        "UserPromptSubmit" => {
            tab.has_conversation = true;
            tab.state = Working;
            tab.pending_tool = None;
        }
        "PermissionRequest" => pending(tab),
        "PreToolUse" if tool.is_some_and(|t| QUESTION_TOOLS.contains(&t)) => pending(tab),
        "PreToolUse" => {
            if tab.state != NeedsYou {
                tab.state = Working;
            }
        }
        "Notification" => {
            if ev
                .notification_type
                .as_deref()
                .is_some_and(|t| BLOCKING_NOTIFICATIONS.contains(&t))
            {
                tab.state = NeedsYou;
            }
        }
        "PostToolUse" | "PostToolUseFailure" => {
            let releases = match (&tab.state, &tab.pending_tool) {
                (NeedsYou, Some((t, agent))) => tool == Some(t.as_str()) && ev.agent_id == *agent,
                _ => true,
            };
            if releases {
                tab.state = Working;
                tab.pending_tool = None;
            }
        }
        "Stop" | "StopFailure" | "Interrupt" => {
            tab.state = if visible { Idle } else { Done };
            tab.pending_tool = None;
        }
        _ => {}
    }
}

/// The user typed into the tab's process: a waiting session has its answer.
pub fn answered(tab: &mut ClaudeTab) {
    if tab.state == ClaudeState::NeedsYou {
        tab.state = ClaudeState::Working;
        tab.pending_tool = None;
    }
}

/// The tab became visible: a finished turn has been seen.
pub fn seen(tab: &mut ClaudeTab) {
    if tab.state == ClaudeState::Done {
        tab.state = ClaudeState::Idle;
    }
}

pub fn process_exited(tab: &mut ClaudeTab) {
    tab.state = ClaudeState::Ended;
    tab.pending_tool = None;
}

/// What pressing Enter on an ended tab starts, and the notice it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Restart {
    Resume(String),
    New,
}

/// What Enter starts. After a failed resume Enter retries it; `n` starts a new session.
pub fn restart_for(tab: &ClaudeTab) -> Restart {
    if !tab.has_conversation && !tab.resume_failed {
        Restart::New
    } else {
        Restart::Resume(tab.session_id.clone())
    }
}

pub fn ended_notice(tab: &ClaudeTab) -> &'static str {
    if tab.resume_failed {
        "Claude could not resume this session (it may be running in the background) - Enter retries, n starts a new one"
    } else if !tab.has_conversation {
        "Claude session ended - press Enter to start a new one"
    } else {
        "Claude session ended - press Enter to resume"
    }
}

/// The path of the running binary, without the ` (deleted)` the kernel appends once the file
/// was replaced by a rebuild.
pub fn own_path() -> PathBuf {
    let p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("omt"));
    match p.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// True when a socket path accepts a connection: an `omt` is running behind it.
pub fn socket_alive(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

/// The inline settings that register `omt hook` for every tracked event.
pub fn hook_settings(omt: &Path) -> String {
    let entry = serde_json::json!([{ "hooks": [{
        "type": "command",
        "command": omt.to_string_lossy(),
        "args": ["hook"],
        "timeout": 2,
        "onFailure": "continue",
    }] }]);
    let mut hooks = serde_json::Map::new();
    for e in HOOK_EVENTS {
        hooks.insert(e.to_string(), entry.clone());
    }
    serde_json::json!({ "hooks": hooks }).to_string()
}

pub fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The command a Claude tab runs.
pub fn spawn_resume(
    claude: &Path,
    omt: &Path,
    id: &str,
    cwd: &Path,
    socket: &Path,
    tab: u64,
) -> Spec {
    let args = vec![
        "--resume".to_string(),
        id.to_string(),
        "--settings".to_string(),
        hook_settings(omt),
    ];
    spec(claude, args, cwd, socket, tab)
}

pub fn spawn_new(
    claude: &Path,
    omt: &Path,
    session_id: &str,
    cwd: &Path,
    socket: &Path,
    tab: u64,
) -> Spec {
    let args = vec![
        "--session-id".to_string(),
        session_id.to_string(),
        "--settings".to_string(),
        hook_settings(omt),
    ];
    spec(claude, args, cwd, socket, tab)
}

fn spec(claude: &Path, args: Vec<String>, cwd: &Path, socket: &Path, tab: u64) -> Spec {
    Spec {
        program: claude.to_string_lossy().into_owned(),
        args,
        cwd: cwd.to_path_buf(),
        env: vec![
            ("OMT_SOCKET".into(), socket.to_string_lossy().into_owned()),
            ("OMT_TAB".into(), tab.to_string()),
        ],
    }
}

/// `$XDG_RUNTIME_DIR/oh-my-term`, or `/tmp/oh-my-term-<uid>` without it.
pub fn socket_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("oh-my-term"),
        _ => PathBuf::from(format!("/tmp/oh-my-term-{}", unsafe { libc::getuid() })),
    }
}

pub struct Socket {
    pub path: PathBuf,
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A line received from `omt hook`: the tab it names and the event.
pub struct Received {
    pub tab: u64,
    pub event: HookEvent,
}

/// Parses one socket line; anything malformed is None.
pub fn parse_line(line: &str) -> Option<Received> {
    let v: Value = serde_json::from_str(line).ok()?;
    let tab = v.get("tab")?.as_str()?.parse().ok()?;
    let event = HookEvent::from_json(v.get("event")?)?;
    Some(Received { tab, event })
}

/// Opens the socket in a `0700` directory with mode `0600`, and serves it on a thread.
pub fn listen(dir: &Path, tx: Sender<Received>) -> std::io::Result<Socket> {
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let path = dir.join(format!("{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new()
        .name("hook-socket".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let reader = BufReader::new(stream.take(1 << 20));
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(r) = parse_line(&line) {
                            let _ = tx.send(r);
                        }
                    }
                });
            }
        })?;
    Ok(Socket { path })
}

/// `omt hook`: forwards the event on stdin to `OMT_SOCKET`; silent, exit 0, within 1 s.
pub fn run_hook() -> ! {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(900));
        std::process::exit(0);
    });
    let (Some(sock), Some(tab)) = (
        std::env::var_os("OMT_SOCKET"),
        std::env::var("OMT_TAB").ok(),
    ) else {
        std::process::exit(0);
    };
    let mut input = Vec::new();
    let _ = std::io::stdin().take(4 << 20).read_to_end(&mut input);
    if let Some(line) = hook_line(&tab, &input)
        && let Ok(mut s) = UnixStream::connect(sock)
    {
        let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
        let _ = s.write_all(line.as_bytes());
    }
    std::process::exit(0);
}

/// The line `omt hook` sends, or None when stdin is not a JSON object.
pub fn hook_line(tab: &str, input: &[u8]) -> Option<String> {
    let event: Value = serde_json::from_slice(input).ok()?;
    event
        .is_object()
        .then(|| format!("{}\n", serde_json::json!({ "tab": tab, "event": event })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ClaudeState::*;

    fn ev(name: &str) -> HookEvent {
        HookEvent {
            name: name.into(),
            ..Default::default()
        }
    }
    fn tool(name: &str, t: &str) -> HookEvent {
        HookEvent {
            name: name.into(),
            tool_name: Some(t.into()),
            ..Default::default()
        }
    }
    fn note(t: &str) -> HookEvent {
        HookEvent {
            name: "Notification".into(),
            notification_type: Some(t.into()),
            ..Default::default()
        }
    }
    fn tab() -> ClaudeTab {
        ClaudeTab::new("a".into())
    }

    #[test]
    fn a_new_id_after_a_prompt_is_resumed() {
        let mut t = tab();
        reduce(&mut t, &ev("SessionStart"), true);
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        reduce(&mut t, &ev("Stop"), true);
        let mut clear = ev("SessionStart");
        clear.session_id = Some("b".into());
        clear.source = Some("clear".into());
        reduce(&mut t, &clear, true);
        assert_eq!(t.session_id, "b");
        process_exited(&mut t);
        assert_eq!(restart_for(&t), Restart::Resume("b".into()));
        assert_eq!(
            ended_notice(&t),
            "Claude session ended - press Enter to resume"
        );
    }

    #[test]
    fn basic_turn() {
        let mut t = tab();
        assert_eq!(t.state, Started);
        reduce(&mut t, &ev("SessionStart"), true);
        assert_eq!(t.state, Idle);
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        assert_eq!(t.state, Working);
        assert!(t.has_conversation);
        reduce(&mut t, &tool("PreToolUse", "Read"), true);
        assert_eq!(t.state, Working);
        reduce(&mut t, &ev("Stop"), true);
        assert_eq!(t.state, Idle);
    }

    #[test]
    fn other_agents_same_tool_does_not_release() {
        let mut t = tab();
        let mut req = tool("PermissionRequest", "Bash");
        req.agent_id = Some("a".into());
        reduce(&mut t, &req, true);
        let mut post = tool("PostToolUse", "Bash");
        post.agent_id = Some("b".into());
        reduce(&mut t, &post, true);
        assert_eq!(t.state, NeedsYou);
        post.agent_id = Some("a".into());
        reduce(&mut t, &post, true);
        assert_eq!(t.state, Working);
    }

    #[test]
    fn typing_answers_and_compaction_and_other_sessions_are_ignored() {
        let mut t = tab();
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        reduce(
            &mut t,
            &HookEvent {
                name: "SessionStart".into(),
                source: Some("compact".into()),
                ..Default::default()
            },
            true,
        );
        assert_eq!(t.state, Working);
        reduce(
            &mut t,
            &HookEvent {
                name: "Stop".into(),
                session_id: Some("zzz".into()),
                ..Default::default()
            },
            true,
        );
        assert_eq!(t.state, Working);
        reduce(&mut t, &tool("PermissionRequest", "Bash"), true);
        answered(&mut t);
        assert_eq!(t.state, Working);
        answered(&mut t);
        assert_eq!(t.state, Working);
    }

    #[test]
    fn permission_waits_for_its_own_tool() {
        let mut t = tab();
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        reduce(&mut t, &tool("PermissionRequest", "Bash"), true);
        assert_eq!(t.state, NeedsYou);
        reduce(&mut t, &tool("PreToolUse", "Bash"), true);
        assert_eq!(t.state, NeedsYou);
        reduce(&mut t, &tool("PostToolUse", "Read"), true);
        assert_eq!(t.state, NeedsYou);
        reduce(&mut t, &tool("PostToolUse", "Bash"), true);
        assert_eq!(t.state, Working);
    }

    #[test]
    fn question_tools_and_notifications_need_you() {
        let mut t = tab();
        reduce(&mut t, &tool("PreToolUse", "AskUserQuestion"), true);
        assert_eq!(t.state, NeedsYou);
        reduce(&mut t, &tool("PostToolUse", "AskUserQuestion"), true);
        assert_eq!(t.state, Working);
        reduce(&mut t, &note("idle_prompt"), true);
        assert_eq!(t.state, Working);
        reduce(&mut t, &note("elicitation_dialog"), true);
        assert_eq!(t.state, NeedsYou);
        reduce(&mut t, &tool("PostToolUseFailure", "Bash"), true);
        assert_eq!(t.state, Working);
        for n in [
            "permission_prompt",
            "elicitation_url_dialog",
            "agent_needs_input",
        ] {
            let mut t = tab();
            reduce(&mut t, &note(n), true);
            assert_eq!(t.state, NeedsYou, "{n}");
        }
        let mut t = tab();
        reduce(&mut t, &tool("PreToolUse", "ExitPlanMode"), true);
        assert_eq!(t.state, NeedsYou);
    }

    #[test]
    fn interrupt_after_permission_is_idle() {
        let mut t = tab();
        reduce(&mut t, &tool("PermissionRequest", "Bash"), true);
        reduce(&mut t, &ev("Interrupt"), true);
        assert_eq!(t.state, Idle);
    }

    #[test]
    fn hidden_stop_is_done_until_seen() {
        let mut t = tab();
        reduce(&mut t, &ev("UserPromptSubmit"), false);
        reduce(&mut t, &ev("StopFailure"), false);
        assert_eq!(t.state, Done);
        seen(&mut t);
        assert_eq!(t.state, Idle);
    }

    #[test]
    fn unknown_and_session_end_change_nothing() {
        let mut t = tab();
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        reduce(&mut t, &ev("SessionEnd"), true);
        reduce(&mut t, &ev("Whatever"), true);
        assert_eq!(t.state, Working);
        process_exited(&mut t);
        assert_eq!(t.state, Ended);
        reduce(&mut t, &ev("SessionStart"), true);
        assert_eq!(t.state, Ended);
    }

    #[test]
    fn no_event_stays_started() {
        let t = tab();
        assert_eq!(t.state, Started);
    }

    #[test]
    fn clear_moves_the_resume_target() {
        let mut t = tab();
        reduce(
            &mut t,
            &HookEvent {
                name: "SessionStart".into(),
                session_id: Some("a".into()),
                ..Default::default()
            },
            true,
        );
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        assert_eq!(restart_for(&t), Restart::Resume("a".into()));
        reduce(
            &mut t,
            &HookEvent {
                name: "SessionStart".into(),
                session_id: Some("b".into()),
                ..Default::default()
            },
            true,
        );
        assert_eq!(t.session_id, "b");
        reduce(&mut t, &ev("UserPromptSubmit"), true);
        process_exited(&mut t);
        assert_eq!(restart_for(&t), Restart::Resume("b".into()));
        assert_eq!(
            ended_notice(&t),
            "Claude session ended - press Enter to resume"
        );
    }

    #[test]
    fn never_prompted_starts_new() {
        let mut t = tab();
        process_exited(&mut t);
        assert_eq!(restart_for(&t), Restart::New);
        assert_eq!(
            ended_notice(&t),
            "Claude session ended - press Enter to start a new one"
        );
        t.has_conversation = true;
        t.resume_failed = true;
        assert_eq!(restart_for(&t), Restart::Resume("a".into()));
        assert_eq!(
            ended_notice(&t),
            "Claude could not resume this session (it may be running in the background) - Enter retries, n starts a new one"
        );
    }

    #[test]
    fn settings_register_every_event_with_a_quoted_path() {
        let s = hook_settings(Path::new("/opt/my (apps)/omt"));
        let v: Value = serde_json::from_str(&s).unwrap();
        for e in HOOK_EVENTS {
            let h = &v["hooks"][e][0]["hooks"][0];
            assert_eq!(h["command"], "/opt/my (apps)/omt");
            assert_eq!(h["args"], serde_json::json!(["hook"]));
            assert_eq!(h["timeout"], 2);
        }
    }

    #[test]
    fn socket_lines() {
        assert!(parse_line("not json").is_none());
        assert!(parse_line(r#"{"tab":"x","event":{"hook_event_name":"Stop"}}"#).is_none());
        let r = parse_line(r#"{"tab":"7","event":{"hook_event_name":"Stop","session_id":"s"}}"#)
            .unwrap();
        assert_eq!(r.tab, 7);
        assert_eq!(r.event.name, "Stop");
        assert!(hook_line("7", b"garbage").is_none());
        let line = hook_line("7", br#"{"hook_event_name":"Stop"}"#).unwrap();
        assert!(parse_line(line.trim_end()).is_some());
    }
}
