//! The event loop: keys, process output, Claude events and signals in; frames out.

use std::collections::HashMap;
use std::io::{BufWriter, Stdout};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, select, unbounded};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::claude::{self, Received, Restart};
use crate::editor::{Outcome, Register};
use crate::files::Tree;
use crate::fileview::FileView;
use crate::hostmodes::{self, HostModes, Mouse};
use crate::hostterm;
use crate::input::{InputEvent, InputParser, Key, KeyEvent};
use crate::keys::{Command, Content, Focus, Route, Router, describe};
use crate::layout;
use crate::model::{ClaudeTab, Model, Tab, TabId, TabKind, TabStatus, basename};
use crate::pty::{Pty, PtyEvent, Spec, process_cwd, process_name, session_jobs, which};
use crate::recovery;
use crate::term::Screen;
use crate::ui;

const FRAME: Duration = Duration::from_millis(16);
const PTY_BUDGET: Duration = Duration::from_millis(8);
const TICK: Duration = Duration::from_millis(500);

pub struct Proc {
    pub pty: Option<Pty>,
    pub screen: Screen,
    spawned_at: Instant,
}

pub enum Body {
    Proc(Box<Proc>),
    File(FileView),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideList {
    Workspaces,
    Sessions,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideFocus {
    pub list: SideList,
    pub sel: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    CloseTab(TabId),
    Quit,
    CloseWorkspace(usize),
    Recover(TabId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PromptStage {
    WorkspaceDir,
    WorkspaceName(PathBuf),
}

pub enum Modal {
    Question {
        text: String,
        action: Pending,
    },
    Prompt {
        label: String,
        value: String,
        error: Option<String>,
        stage: PromptStage,
    },
    Help,
}

pub struct App {
    pub model: Model,
    pub bodies: HashMap<TabId, Body>,
    pub modal: Option<Modal>,
    pub side_focus: Option<SideFocus>,
    pub scroll_mode: bool,
    router: Router,
    status: Option<String>,
    note: Option<String>,
    titles: HashMap<TabId, String>,
    lock: Option<layout::Lock>,
    saver: Option<layout::Saver>,
    size: (u16, u16),
    pty_tx: Sender<PtyEvent>,
    socket: Option<claude::Socket>,
    omt: PathBuf,
    quit: bool,
    dirty: bool,
    /// The file tree of each workspace directory that was browsed.
    trees: HashMap<PathBuf, Tree>,
    /// The unnamed register, shared by every file tab.
    register: Register,
    ticks: u64,
    recovery_dir: PathBuf,
    /// File tabs whose recovery question is still to be asked.
    to_recover: Vec<TabId>,
    /// The keyboard and mouse modes the host terminal is in.
    host: HostModes,
    host_out: Vec<u8>,
}

/// Appends a line to the file `OMT_TRACE` names, for debugging tests.
fn trace(msg: impl FnOnce() -> String) {
    use std::sync::OnceLock;
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    if let Some(p) = PATH.get_or_init(|| std::env::var_os("OMT_TRACE").map(PathBuf::from))
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
    {
        use std::io::Write;
        let _ = writeln!(f, "{}", msg());
    }
}

pub fn run() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let (pty_tx, pty_rx) = unbounded();
    let (input_tx, input_rx) = unbounded();
    let (hook_tx, hook_rx) = unbounded();
    let (sig_tx, sig_rx) = unbounded();

    let socket = claude::listen(&claude::socket_dir(), hook_tx).ok();
    let state_dir = layout::state_dir();
    let lock = layout::lock(&state_dir);
    hostterm::enter()?;
    trace(|| format!("started pid {}", std::process::id()));
    spawn_input(input_tx, sig_tx.clone());
    spawn_signals(sig_tx)?;

    let mut app = App {
        model: Model::new(basename(&cwd), cwd.clone()),
        bodies: HashMap::new(),
        modal: None,
        side_focus: None,
        scroll_mode: false,
        router: Router::default(),
        status: None,
        note: None,
        titles: HashMap::new(),
        lock: None,
        saver: None,
        size: hostterm::size(),
        pty_tx,
        socket,
        omt: claude::own_path(),
        quit: false,
        dirty: true,
        trees: HashMap::new(),
        register: Register::default(),
        ticks: 0,
        recovery_dir: recovery::dir(&state_dir),
        to_recover: vec![],
        host: HostModes::default(),
        host_out: vec![],
    };
    let loaded = if lock.is_some() {
        layout::load(&state_dir)
    } else {
        app.note =
            Some("another oh-my-term is running - this window's layout will not be saved".into());
        layout::Loaded::None
    };
    if lock.is_some() {
        app.saver = Some(layout::Saver::new(state_dir.clone()));
    }
    app.lock = lock;
    match loaded {
        layout::Loaded::Ok(l) if !l.workspaces.is_empty() => app.restore(l),
        other => {
            if let layout::Loaded::SetAside(name) = other {
                app.status = Some(format!("saved layout was unreadable - kept as {name}"));
            }
            app.model.sidebar_visible = false;
            app.new_shell(cwd);
            app.save_layout();
        }
    }

    app.offer_orphan_recoveries();
    app.ask_next_recovery();

    let backend = CrosstermBackend::new(BufWriter::with_capacity(1 << 16, std::io::stdout()));
    let mut terminal = Terminal::new(backend)?;
    let result = app.event_loop(&mut terminal, &input_rx, &pty_rx, &hook_rx, &sig_rx);
    app.shutdown();
    drop(terminal);
    hostterm::restore();
    result
}

/// Sent on the signal channel when the host terminal's input ends or fails.
pub const INPUT_CLOSED: i32 = -1;

fn spawn_input(tx: Sender<InputEvent>, closed: Sender<i32>) {
    std::thread::Builder::new()
        .name("input".into())
        .spawn(move || {
            let mut parser = InputParser::new();
            let mut buf = [0u8; 8192];
            loop {
                let timeout = if parser.pending() { 25 } else { -1 };
                let mut pfd = libc::pollfd {
                    fd: 0,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut pfd, 1, timeout) };
                if ready == 0 {
                    for ev in parser.flush() {
                        if tx.send(ev).is_err() {
                            return;
                        }
                    }
                    continue;
                }
                if ready < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    let _ = closed.send(INPUT_CLOSED);
                    return;
                }
                let n = unsafe { libc::read(0, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
                if n <= 0 {
                    if n < 0
                        && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                    {
                        continue;
                    }
                    let _ = closed.send(INPUT_CLOSED);
                    return;
                }
                for ev in parser.feed(&buf[..n as usize]) {
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
            }
        })
        .expect("input thread");
}

fn spawn_signals(tx: Sender<i32>) -> Result<()> {
    use signal_hook::consts::{SIGHUP, SIGTERM, SIGWINCH};
    let mut signals = signal_hook::iterator::Signals::new([SIGWINCH, SIGTERM, SIGHUP])?;
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            for s in signals.forever() {
                if tx.send(s).is_err() {
                    return;
                }
            }
        })?;
    Ok(())
}

type Term = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

impl App {
    fn event_loop(
        &mut self,
        terminal: &mut Term,
        input_rx: &Receiver<InputEvent>,
        pty_rx: &Receiver<PtyEvent>,
        hook_rx: &Receiver<Received>,
        sig_rx: &Receiver<i32>,
    ) -> Result<()> {
        let mut last_draw = Instant::now() - FRAME;
        let mut last_tick = Instant::now();
        loop {
            while let Ok(s) = sig_rx.try_recv() {
                self.on_signal(s);
            }
            while let Ok(ev) = input_rx.try_recv() {
                self.on_input(ev);
            }
            while let Ok(r) = hook_rx.try_recv() {
                self.on_hook(r);
            }
            let start = Instant::now();
            while start.elapsed() < PTY_BUDGET {
                match pty_rx.try_recv() {
                    Ok(ev) => self.on_pty(ev),
                    Err(_) => break,
                }
            }
            if last_tick.elapsed() >= TICK {
                last_tick = Instant::now();
                self.tick();
            }
            if self.quit {
                return Ok(());
            }
            self.sync_host();
            if !self.host_out.is_empty() {
                use std::io::Write;
                let out = std::mem::take(&mut self.host_out);
                let w = terminal.backend_mut();
                w.write_all(&out)?;
                w.flush()?;
            }
            if self.dirty && last_draw.elapsed() >= FRAME {
                terminal.draw(|f| ui::draw(f, self))?;
                last_draw = Instant::now();
                self.dirty = false;
            }
            if !pty_rx.is_empty() || !input_rx.is_empty() {
                continue;
            }
            let until_tick = TICK.saturating_sub(last_tick.elapsed());
            let timeout = if self.dirty {
                FRAME.saturating_sub(last_draw.elapsed()).min(until_tick)
            } else {
                until_tick
            };
            select! {
                recv(input_rx) -> ev => if let Ok(ev) = ev { self.on_input(ev) },
                recv(pty_rx) -> ev => if let Ok(ev) = ev { self.on_pty(ev) },
                recv(hook_rx) -> r => if let Ok(r) = r { self.on_hook(r) },
                recv(sig_rx) -> s => if let Ok(s) = s { self.on_signal(s) },
                default(timeout) => {}
            }
        }
    }

    // ---- state seen by the ui ----

    pub fn tab_title(&self, tab: &Tab) -> String {
        match &tab.kind {
            TabKind::Shell => self
                .titles
                .get(&tab.id)
                .cloned()
                .unwrap_or_else(|| "shell".into()),
            TabKind::Claude(_) => "claude".into(),
            TabKind::File(p) => {
                let mut name = basename(p);
                if let Some(Body::File(v)) = self.bodies.get(&tab.id)
                    && v.modified()
                {
                    name.push_str(" [+]");
                }
                name
            }
        }
    }

    pub fn status_text(&self) -> String {
        if self.router.prefix_pending() {
            return "ctrl+b …".into();
        }
        if let Some(s) = &self.status {
            return s.clone();
        }
        if self.scroll_mode
            && let Some(Body::Proc(p)) = self.visible_body()
        {
            let total = p.screen.history();
            let line = total - p.screen.display_offset();
            return format!("scroll {line}/{total}");
        }
        if let Some(Body::File(v)) = self.visible_body() {
            return v.status();
        }
        if let Some(n) = &self.note {
            return n.clone();
        }
        String::new()
    }

    pub fn tree_lines(&self) -> Vec<String> {
        self.trees
            .get(&self.model.ws().dir)
            .map(Tree::lines)
            .unwrap_or_default()
    }

    fn tree_mut(&mut self) -> &mut Tree {
        let dir = self.model.ws().dir.clone();
        self.trees
            .entry(dir.clone())
            .or_insert_with(|| Tree::new(dir))
    }

    fn visible_body(&self) -> Option<&Body> {
        self.model.visible_id().and_then(|id| self.bodies.get(&id))
    }

    fn content_rect(&self) -> ratatui::layout::Rect {
        ui::areas(self.size.0, self.size.1, self.model.sidebar_visible).content
    }

    fn focus(&self) -> Focus {
        if self.modal.is_some() {
            return Focus::Modal;
        }
        if self.side_focus.is_some() {
            return Focus::Sidebar;
        }
        if self.scroll_mode {
            return Focus::Scroll;
        }
        let Some(tab) = self.model.visible() else {
            return Focus::Content(Content::Empty);
        };
        Focus::Content(match (&tab.kind, self.bodies.get(&tab.id)) {
            (TabKind::File(_), _) => Content::File,
            (TabKind::Claude(c), _) if c.state == claude::ClaudeState::Ended => Content::Ended,
            (_, Some(Body::Proc(p))) if p.pty.is_some() => Content::Process,
            _ => Content::Empty,
        })
    }

    // ---- processes ----

    fn spawn(&mut self, id: TabId, spec: &Spec) -> Result<Pty> {
        let r = self.content_rect();
        let pty = Pty::spawn(id, spec, r.width, r.height, self.pty_tx.clone())?;
        Ok(pty)
    }

    fn socket_path(&self) -> String {
        self.socket
            .as_ref()
            .map(|s| s.path.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn new_shell(&mut self, cwd: PathBuf) {
        let id = self.model.add_tab(TabKind::Shell, cwd.clone());
        let spec = self.shell_spec(cwd);
        self.attach_process(id, &spec);
    }

    fn shell_spec(&self, cwd: PathBuf) -> Spec {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into());
        Spec {
            program: shell,
            args: vec![],
            cwd,
            env: vec![("OMT_SOCKET".into(), self.socket_path())],
        }
    }

    fn attach_process(&mut self, id: TabId, spec: &Spec) {
        let r = self.content_rect();
        match self.spawn(id, spec) {
            Ok(pty) => {
                let screen = match self.bodies.remove(&id) {
                    Some(Body::Proc(p)) => p.screen,
                    _ => Screen::new(r.width, r.height),
                };
                self.bodies.insert(
                    id,
                    Body::Proc(Box::new(Proc {
                        pty: Some(pty),
                        screen,
                        spawned_at: Instant::now(),
                    })),
                );
            }
            Err(e) => {
                self.status = Some(format!("{e:#}"));
                self.bodies.entry(id).or_insert_with(|| {
                    Body::Proc(Box::new(Proc {
                        pty: None,
                        screen: Screen::new(r.width, r.height),
                        spawned_at: Instant::now(),
                    }))
                });
            }
        }
        self.dirty = true;
    }

    fn new_claude(&mut self) {
        let Some(claude_bin) = which("claude") else {
            self.status = Some("claude not found on PATH".into());
            return;
        };
        let cwd = self.model.ws().dir.clone();
        let session = claude::new_session_id();
        let id = self.model.add_tab(
            TabKind::Claude(ClaudeTab::new(session.clone())),
            cwd.clone(),
        );
        let spec = claude::spawn_new(
            &claude_bin,
            &self.omt,
            &session,
            &cwd,
            Path::new(&self.socket_path()),
            id,
        );
        self.attach_process(id, &spec);
        self.on_shown();
    }

    fn restart_claude(&mut self, id: TabId, fresh: bool) {
        let Some(claude_bin) = which("claude") else {
            self.status = Some("claude not found on PATH".into());
            return;
        };
        let socket = self.socket_path();
        let omt = self.omt.clone();
        let Some(tab) = self.model.tab_mut(id) else {
            return;
        };
        let cwd = tab.cwd.clone();
        let TabKind::Claude(c) = &mut tab.kind else {
            return;
        };
        let restart = if fresh {
            Restart::New
        } else {
            claude::restart_for(c)
        };
        let spec = match &restart {
            Restart::Resume(sid) => {
                claude::spawn_resume(&claude_bin, &omt, sid, &cwd, Path::new(&socket), id)
            }
            Restart::New => {
                c.session_id = claude::new_session_id();
                claude::spawn_new(
                    &claude_bin,
                    &omt,
                    &c.session_id,
                    &cwd,
                    Path::new(&socket),
                    id,
                )
            }
        };
        let resuming = matches!(restart, Restart::Resume(_));
        *c = ClaudeTab {
            resuming,
            ..ClaudeTab::new(c.session_id.clone())
        };
        c.has_conversation = resuming;
        self.attach_process(id, &spec);
        self.save_layout();
    }

    fn tab_status(&mut self, id: TabId) -> TabStatus {
        let Some(tab) = self.model.tab(id).cloned() else {
            return TabStatus::default();
        };
        let mut s = TabStatus {
            name: self.tab_title(&tab),
            ..Default::default()
        };
        match (&tab.kind, self.bodies.get_mut(&id)) {
            (TabKind::Shell, Some(Body::Proc(p))) => {
                if let Some(pty) = &p.pty {
                    let jobs = pty.pid().map(session_jobs).unwrap_or_default();
                    let fg = pty.foreground_job().and_then(process_name);
                    if let Some(name) = fg.or_else(|| jobs.first().map(|(_, n)| n.clone())) {
                        s.running = true;
                        s.name = name;
                    }
                }
            }
            (TabKind::Claude(_), Some(Body::Proc(p))) => {
                s.running = p.pty.as_mut().is_some_and(|t| t.alive());
            }
            (TabKind::File(path), Some(Body::File(v))) => {
                s.name = basename(path);
                s.unsaved = v.modified();
            }
            _ => {}
        }
        s
    }

    fn close_tab_now(&mut self, id: TabId) {
        if let Some(Body::Proc(mut p)) = self.bodies.remove(&id)
            && let Some(pty) = p.pty.as_mut()
        {
            pty.terminate();
        }
        self.model.remove_tab(id);
        self.titles.remove(&id);
        self.scroll_mode = false;
        self.on_shown();
        self.save_layout();
    }

    fn resize_all(&mut self) {
        let r = self.content_rect();
        for body in self.bodies.values_mut() {
            if let Body::Proc(p) = body
                && p.screen.size() != (r.width, r.height)
            {
                p.screen.resize(r.width, r.height);
                if let Some(pty) = &p.pty {
                    pty.resize(r.width, r.height);
                }
            }
        }
        self.dirty = true;
    }

    /// Called after the visible tab may have changed.
    fn on_shown(&mut self) {
        if let Some(id) = self.model.visible_id()
            && let Some(Body::File(v)) = self.bodies.get_mut(&id)
        {
            v.poll();
        }
        if let Some(id) = self.model.visible_id()
            && let Some(Tab {
                kind: TabKind::Claude(c),
                ..
            }) = self.model.tab_mut(id)
        {
            claude::seen(c);
        }
        self.dirty = true;
    }

    // ---- events ----

    fn on_signal(&mut self, s: i32) {
        trace(|| format!("signal {s}"));
        match s {
            signal_hook::consts::SIGWINCH => {
                self.size = hostterm::size();
                self.resize_all();
            }
            _ => {
                // SIGTERM, SIGHUP, or the terminal is gone: nothing can be asked. Unsaved
                // text is kept before anything else touches the terminal.
                self.write_recoveries();
                self.quit = true;
            }
        }
    }

    fn on_pty(&mut self, ev: PtyEvent) {
        match ev {
            PtyEvent::Output(id, bytes) => {
                let visible = self.model.visible_id() == Some(id);
                if let Some(Body::Proc(p)) = self.bodies.get_mut(&id) {
                    let reply = p.screen.advance(&bytes);
                    if !reply.is_empty()
                        && let Some(pty) = p.pty.as_mut()
                    {
                        pty.write(&reply);
                    }
                    if visible {
                        self.dirty = true;
                    }
                }
            }
            PtyEvent::Closed(id) => self.on_exit(id),
        }
    }

    fn on_exit(&mut self, id: TabId) {
        trace(|| format!("exit tab {id}"));
        let Some(tab) = self.model.tab(id).cloned() else {
            return;
        };
        match tab.kind {
            TabKind::Shell => {
                if let Some(Body::Proc(mut p)) = self.bodies.remove(&id)
                    && let Some(pty) = p.pty.as_mut()
                {
                    pty.terminate();
                }
                self.model.remove_tab(id);
                self.on_shown();
                self.save_layout();
            }
            TabKind::Claude(_) => {
                let mut quick = false;
                if let Some(Body::Proc(p)) = self.bodies.get_mut(&id) {
                    if let Some(mut pty) = p.pty.take() {
                        pty.terminate();
                    }
                    quick = p.spawned_at.elapsed() < Duration::from_secs(5);
                }
                if let Some(Tab {
                    kind: TabKind::Claude(c),
                    ..
                }) = self.model.tab_mut(id)
                {
                    if c.resuming && quick && !c.got_session_start {
                        c.resume_failed = true;
                    }
                    claude::process_exited(c);
                }
                if self.model.visible_id() == Some(id) {
                    self.scroll_mode = false;
                }
                self.dirty = true;
            }
            TabKind::File(_) => {}
        }
    }

    fn on_hook(&mut self, r: Received) {
        trace(|| format!("hook tab {} {:?}", r.tab, r.event));
        let visible = self.model.visible_id() == Some(r.tab);
        let Some(Tab {
            kind: TabKind::Claude(c),
            ..
        }) = self.model.tab_mut(r.tab)
        else {
            return;
        };
        let before = c.session_id.clone();
        claude::reduce(c, &r.event, visible);
        let changed_id = c.session_id != before;
        self.dirty = true;
        if changed_id {
            self.save_layout();
        }
    }

    fn tick(&mut self) {
        self.ticks += 1;
        if self.ticks.is_multiple_of(2) {
            self.poll_files();
        }
        let ids: Vec<TabId> = self
            .model
            .ws()
            .tabs
            .iter()
            .filter(|t| t.kind == TabKind::Shell)
            .map(|t| t.id)
            .collect();
        for id in ids {
            let Some(Body::Proc(p)) = self.bodies.get(&id) else {
                continue;
            };
            let Some(pty) = &p.pty else { continue };
            let pid = pty.foreground_job().or(pty.pid());
            if let Some(name) = pid.and_then(process_name)
                && self.titles.get(&id) != Some(&name)
            {
                self.titles.insert(id, name);
                self.dirty = true;
            }
        }
    }

    /// Looks at the disk for the tree on screen and the visible file; the hidden files are
    /// looked at when shown.
    fn poll_files(&mut self) {
        if self.model.sidebar_visible {
            let dir = self.model.ws().dir.clone();
            if let Some(t) = self.trees.get_mut(&dir)
                && t.refresh()
            {
                if let Some(sf) = &mut self.side_focus
                    && sf.list == SideList::Files
                {
                    sf.sel = sf.sel.min(t.rows.len().saturating_sub(1));
                }
                self.dirty = true;
            }
        }
        for tab in &self.model.ws().tabs {
            if let TabKind::File(_) = tab.kind
                && let Some(Body::File(v)) = self.bodies.get_mut(&tab.id)
                && v.poll()
            {
                self.dirty = true;
            }
        }
    }

    fn on_input(&mut self, ev: InputEvent) {
        let had_status = self.status.take().is_some();
        let focus = self.focus();
        let route = self.router.route(focus, &ev);
        trace(|| format!("input {ev:?} focus {focus:?} route {route:?}"));
        self.dirty = self.dirty
            || had_status
            || !matches!(route, Route::Process(_) | Route::ProcessPaste(_));
        match route {
            Route::Process(bytes) => self.write_visible(&bytes),
            Route::ProcessPaste(p) => {
                let bracketed = matches!(self.visible_body(), Some(Body::Proc(p)) if p.screen.bracketed_paste());
                let mut bytes = vec![];
                if bracketed {
                    bytes.extend_from_slice(b"\x1b[200~");
                }
                bytes.extend_from_slice(&p);
                if bracketed {
                    bytes.extend_from_slice(b"\x1b[201~");
                }
                self.write_visible(&bytes);
            }
            Route::Command(c) => self.command(c),
            Route::Unknown(k) => self.status = Some(format!("unknown key: ctrl+b {k}")),
            Route::Focused(k) => self.focused_key(focus, k),
            Route::FocusedPaste(p) => self.focused_paste(focus, p),
            Route::Mouse(m) => self.mouse(m),
            Route::Prefix | Route::Drop => {}
        }
    }

    /// Puts the host in the keyboard and mouse modes the visible program asked for.
    fn sync_host(&mut self) {
        let child = match self.visible_body() {
            Some(Body::Proc(p)) if p.pty.is_some() => Some(p.screen.modes()),
            _ => None,
        };
        let want = hostmodes::wanted(child);
        if want != self.host {
            trace(|| format!("host modes {:?} -> {want:?}", self.host));
            self.host_out.extend(hostmodes::transition(self.host, want));
            self.host = want;
        }
    }

    /// A host mouse event: to the program when it asked for the mouse, else the wheel scrolls.
    fn mouse(&mut self, m: Mouse) {
        let area = self.content_rect();
        let Some(id) = self.model.visible_id() else {
            return;
        };
        let wheel = m.is_wheel() && m.press && hostmodes::inside(area, m.x, m.y);
        match self.bodies.get_mut(&id) {
            Some(Body::Proc(p)) => {
                let modes = p.screen.modes();
                if modes.mouse > 0 && !self.scroll_mode {
                    if let Some(pty) = p.pty.as_mut()
                        && let Some(bytes) = hostmodes::encode(&m, area, modes)
                    {
                        pty.write(&bytes);
                    }
                    return;
                }
                if wheel {
                    p.screen.scroll(if m.wheel_up() { 3 } else { -3 });
                    self.scroll_mode = p.screen.display_offset() > 0;
                    if self.scroll_mode {
                        self.side_focus = None;
                    }
                    self.dirty = true;
                }
            }
            Some(Body::File(v)) if wheel => {
                let page = area.height as usize;
                let k = if m.wheel_up() { Key::Up } else { Key::Down };
                for _ in 0..3 {
                    v.key(&k, &mut self.register, page);
                }
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn write_visible(&mut self, bytes: &[u8]) {
        let Some(id) = self.model.visible_id() else {
            return;
        };
        if let Some(Tab {
            kind: TabKind::Claude(c),
            ..
        }) = self.model.tab_mut(id)
            && c.state == claude::ClaudeState::NeedsYou
        {
            claude::answered(c);
            self.dirty = true;
        }
        if let Some(Body::Proc(p)) = self.bodies.get_mut(&id) {
            if p.screen.display_offset() != 0 {
                p.screen.scroll_to_bottom();
                self.dirty = true;
            }
            if let Some(pty) = p.pty.as_mut() {
                pty.write(bytes);
            }
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::NewTab => {
                let dir = self.model.ws().dir.clone();
                self.new_shell(dir);
                self.on_shown();
                self.save_layout();
            }
            Command::NewClaude => {
                self.new_claude();
                self.save_layout();
            }
            Command::CloseTab => {
                if let Some(id) = self.model.visible_id() {
                    self.ask_close_tab(id);
                }
            }
            Command::NextTab => self.switch(|m| m.next_tab()),
            Command::PrevTab => self.switch(|m| m.prev_tab()),
            Command::GotoTab(n) => {
                if let Err(e) = self.model.goto_tab(n) {
                    self.status = Some(e);
                } else {
                    self.after_switch();
                }
            }
            Command::Quit => {
                let ids: Vec<TabId> = self
                    .model
                    .workspaces
                    .iter()
                    .flat_map(|w| w.tabs.iter().map(|t| t.id))
                    .collect();
                let all: Vec<TabStatus> = ids.into_iter().map(|id| self.tab_status(id)).collect();
                match crate::model::quit_question(&all) {
                    Some(text) => {
                        self.modal = Some(Modal::Question {
                            text,
                            action: Pending::Quit,
                        })
                    }
                    None => self.quit = true,
                }
            }
            Command::ToggleSidebar => {
                self.model.sidebar_visible = !self.model.sidebar_visible;
                if !self.model.sidebar_visible {
                    self.side_focus = None;
                }
                self.resize_all();
                self.save_layout();
            }
            Command::FocusWorkspaces => self.focus_side(SideList::Workspaces, self.model.active),
            Command::FocusSessions => self.focus_side(SideList::Sessions, 0),
            Command::FocusFiles => {
                let tree = self.tree_mut();
                tree.refresh();
                let sel = tree.sel.min(tree.rows.len().saturating_sub(1));
                self.focus_side(SideList::Files, sel);
            }
            Command::Scroll => {
                if matches!(self.visible_body(), Some(Body::Proc(_))) {
                    self.scroll_mode = true;
                    self.side_focus = None;
                }
            }
            Command::Help => self.modal = Some(Modal::Help),
        }
    }

    fn switch(&mut self, f: impl FnOnce(&mut Model)) {
        f(&mut self.model);
        self.after_switch();
    }

    fn after_switch(&mut self) {
        self.scroll_mode = false;
        self.on_shown();
        self.save_layout();
    }

    fn focus_side(&mut self, list: SideList, sel: usize) {
        if !self.model.sidebar_visible {
            self.model.sidebar_visible = true;
            self.resize_all();
            self.save_layout();
        }
        self.scroll_mode = false;
        self.side_focus = Some(SideFocus { list, sel });
    }

    fn ask_close_tab(&mut self, id: TabId) {
        let s = self.tab_status(id);
        match crate::model::tab_close_question(&s) {
            Some(text) => {
                self.modal = Some(Modal::Question {
                    text,
                    action: Pending::CloseTab(id),
                })
            }
            None => self.close_tab_now(id),
        }
    }

    fn focused_key(&mut self, focus: Focus, k: KeyEvent) {
        match focus {
            Focus::Modal => self.modal_key(k),
            Focus::Sidebar => self.sidebar_key(k),
            Focus::Scroll => self.scroll_key(k),
            Focus::Content(Content::Ended) => {
                let Some(id) = self.model.visible_id() else {
                    return;
                };
                let failed = matches!(self.model.tab(id), Some(Tab { kind: TabKind::Claude(c), .. }) if c.resume_failed);
                match k.key {
                    Key::Enter => self.restart_claude(id, false),
                    Key::Char('n') if failed => self.restart_claude(id, true),
                    _ => {}
                }
            }
            Focus::Content(Content::File) => self.file_key(k),
            _ => {}
        }
    }

    fn file_key(&mut self, k: KeyEvent) {
        let Some(id) = self.model.visible_id() else {
            return;
        };
        let page = self.content_rect().height as usize;
        let Some(Body::File(v)) = self.bodies.get_mut(&id) else {
            return;
        };
        let was_modified = v.modified();
        let out = v.key(&k.key, &mut self.register, page);
        if v.modified() != was_modified {
            // The tab title shows [+].
            self.dirty = true;
        }
        self.file_outcome(id, out);
    }

    fn file_outcome(&mut self, id: TabId, out: Outcome) {
        let Some(Body::File(v)) = self.bodies.get_mut(&id) else {
            return;
        };
        match out {
            Outcome::None => {}
            Outcome::Message(m) => self.status = Some(m),
            Outcome::Write { force } => {
                if let Err(e) = v.write(force) {
                    self.status = Some(e);
                }
            }
            Outcome::Reload => {
                if let Err(e) = v.reload() {
                    self.status = Some(e);
                }
            }
            Outcome::Quit { force } => {
                if v.modified() && !force {
                    self.status = Some("unsaved changes - :w to save, :q! to discard".into());
                } else {
                    self.close_tab_now(id);
                }
            }
            Outcome::WriteQuit => match v.write(false) {
                Ok(()) => self.close_tab_now(id),
                Err(e) => self.status = Some(e),
            },
        }
    }

    /// Opens `path` in a file tab of the active workspace, or shows the tab that holds it, in
    /// whichever workspace that is: one file is never held by two buffers, so no edit can be
    /// lost to the other's save or recovery file.
    fn open_file(&mut self, path: PathBuf) {
        let held = self
            .model
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .find(|t| t.kind == TabKind::File(path.clone()))
            .map(|t| t.id);
        if let Some(id) = held {
            self.model.show_tab(id);
            self.side_focus = None;
            self.after_switch();
            return;
        }
        match FileView::open(&path) {
            Ok(v) => {
                let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                let id = self.model.add_tab(TabKind::File(path.clone()), dir);
                self.bodies.insert(id, Body::File(v));
                self.side_focus = None;
                self.after_switch();
                if recovery::read(&self.recovery_dir, &path).is_some() {
                    self.to_recover.push(id);
                    self.ask_next_recovery();
                }
            }
            Err(e) => self.status = Some(e),
        }
    }

    fn focused_paste(&mut self, focus: Focus, p: Vec<u8>) {
        if focus == Focus::Content(Content::File)
            && let Some(id) = self.model.visible_id()
            && let Some(Body::File(v)) = self.bodies.get_mut(&id)
        {
            v.paste(&String::from_utf8_lossy(&p));
            return;
        }
        if focus == Focus::Modal
            && let Some(Modal::Prompt { value, error, .. }) = &mut self.modal
        {
            let text = String::from_utf8_lossy(&p).replace(['\r', '\n'], "");
            value.push_str(&text);
            *error = None;
        }
    }

    fn modal_key(&mut self, k: KeyEvent) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::Help => {}
            Modal::Question {
                action: Pending::Recover(id),
                text,
            } => match k.key {
                Key::Char('y') => self.answer_recovery(id, true),
                Key::Char('n') => self.answer_recovery(id, false),
                _ => {
                    self.modal = Some(Modal::Question {
                        action: Pending::Recover(id),
                        text,
                    })
                }
            },
            Modal::Question { action, .. } => {
                if k.key == Key::Char('y') {
                    self.confirm(action);
                }
            }
            Modal::Prompt {
                label,
                mut value,
                mut error,
                stage,
            } => match k.key {
                Key::Esc => {}
                Key::Enter => self.prompt_submit(label, value, stage),
                Key::Backspace | Key::Ctrl('h') => {
                    value.pop();
                    error = None;
                    self.modal = Some(Modal::Prompt {
                        label,
                        value,
                        error,
                        stage,
                    });
                }
                Key::Ctrl('u') => {
                    self.modal = Some(Modal::Prompt {
                        label,
                        value: String::new(),
                        error: None,
                        stage,
                    });
                }
                Key::Char(c) => {
                    value.push(c);
                    self.modal = Some(Modal::Prompt {
                        label,
                        value,
                        error: None,
                        stage,
                    });
                }
                _ => {
                    self.modal = Some(Modal::Prompt {
                        label,
                        value,
                        error,
                        stage,
                    })
                }
            },
        }
    }

    fn confirm(&mut self, action: Pending) {
        match action {
            Pending::CloseTab(id) => self.close_tab_now(id),
            Pending::Quit => self.quit = true,
            Pending::CloseWorkspace(i) => self.close_workspace_now(i),
            Pending::Recover(id) => self.answer_recovery(id, true),
        }
    }

    fn prompt_submit(&mut self, label: String, value: String, stage: PromptStage) {
        match stage {
            PromptStage::WorkspaceDir => {
                let base = self.model.ws().dir.clone();
                let dir = resolve_dir(&base, value.trim());
                if !dir.is_dir() {
                    let error = Some(format!("not a directory: {}", value.trim()));
                    self.modal = Some(Modal::Prompt {
                        label,
                        value,
                        error,
                        stage: PromptStage::WorkspaceDir,
                    });
                    return;
                }
                let name = basename(&dir);
                self.modal = Some(Modal::Prompt {
                    label: "Workspace name:".into(),
                    value: name,
                    error: None,
                    stage: PromptStage::WorkspaceName(dir),
                });
            }
            PromptStage::WorkspaceName(dir) => {
                let name = if value.trim().is_empty() {
                    basename(&dir)
                } else {
                    value.trim().to_string()
                };
                self.model.add_workspace(name, dir.clone());
                self.new_shell(dir);
                self.side_focus = None;
                self.after_switch();
            }
        }
    }

    fn sidebar_key(&mut self, k: KeyEvent) {
        let Some(mut sf) = self.side_focus else {
            return;
        };
        let len = match sf.list {
            SideList::Workspaces => self.model.workspaces.len(),
            SideList::Sessions => self.model.claude_tabs().len(),
            SideList::Files => self.tree_lines().len(),
        };
        match k.key {
            Key::Esc => {
                self.side_focus = None;
                return;
            }
            Key::Char('j') | Key::Down => sf.sel = (sf.sel + 1).min(len.saturating_sub(1)),
            Key::Char('k') | Key::Up => sf.sel = sf.sel.saturating_sub(1),
            _ => match sf.list {
                SideList::Workspaces => return self.workspace_key(sf, k),
                SideList::Sessions => {
                    if k.key == Key::Enter {
                        let target = self
                            .model
                            .claude_tabs()
                            .get(sf.sel)
                            .map(|(_, _, t, _)| t.id);
                        if let Some(id) = target {
                            self.model.show_tab(id);
                            self.side_focus = None;
                            self.after_switch();
                        }
                        return;
                    }
                }
                SideList::Files => return self.tree_key(sf, k),
            },
        }
        if sf.list == SideList::Files {
            self.tree_mut().sel = sf.sel;
        }
        self.side_focus = Some(sf);
    }

    fn tree_key(&mut self, mut sf: SideFocus, k: KeyEvent) {
        let tree = self.tree_mut();
        match k.key {
            Key::Char('I') => tree.toggle_ignored(),
            Key::Char('h') | Key::Left => sf.sel = tree.close_or_parent(sf.sel),
            Key::Char('l') | Key::Right | Key::Enter => match tree.entry(sf.sel).cloned() {
                Some(e) if e.is_dir => tree.open_dir(sf.sel),
                Some(e) if k.key == Key::Enter => {
                    tree.sel = sf.sel;
                    return self.open_file(e.path);
                }
                _ => {}
            },
            _ => {}
        }
        let tree = self.tree_mut();
        sf.sel = sf.sel.min(tree.rows.len().saturating_sub(1));
        tree.sel = sf.sel;
        self.side_focus = Some(sf);
    }

    fn workspace_key(&mut self, sf: SideFocus, k: KeyEvent) {
        match k.key {
            Key::Enter => {
                self.model.switch_workspace(sf.sel);
                self.side_focus = None;
                self.after_switch();
            }
            Key::Char('n') => {
                let dir = self.model.ws().dir.to_string_lossy().into_owned();
                self.modal = Some(Modal::Prompt {
                    label: "Workspace directory:".into(),
                    value: dir,
                    error: None,
                    stage: PromptStage::WorkspaceDir,
                });
            }
            Key::Char('x') => {
                if self.model.workspaces.len() <= 1 {
                    self.status = Some("cannot close the last workspace - ctrl+b q quits".into());
                    return;
                }
                let i = sf.sel.min(self.model.workspaces.len() - 1);
                let ids: Vec<TabId> = self.model.workspaces[i].tabs.iter().map(|t| t.id).collect();
                let all: Vec<TabStatus> = ids.into_iter().map(|id| self.tab_status(id)).collect();
                let name = self.model.workspaces[i].name.clone();
                match crate::model::workspace_close_question(&name, &all) {
                    Some(text) => {
                        self.modal = Some(Modal::Question {
                            text,
                            action: Pending::CloseWorkspace(i),
                        })
                    }
                    None => self.close_workspace_now(i),
                }
            }
            _ => {}
        }
    }

    fn close_workspace_now(&mut self, i: usize) {
        match self.model.remove_workspace(i) {
            Ok(ws) => {
                for t in ws.tabs {
                    if let Some(Body::Proc(mut p)) = self.bodies.remove(&t.id)
                        && let Some(pty) = p.pty.as_mut()
                    {
                        pty.terminate();
                    }
                }
                if let Some(sf) = &mut self.side_focus {
                    sf.sel = sf.sel.min(self.model.workspaces.len() - 1);
                }
                self.after_switch();
            }
            Err(e) => self.status = Some(e),
        }
    }

    fn scroll_key(&mut self, k: KeyEvent) {
        let rows = self.content_rect().height as i32;
        let Some(id) = self.model.visible_id() else {
            return;
        };
        let Some(Body::Proc(p)) = self.bodies.get_mut(&id) else {
            return;
        };
        match k.key {
            Key::Char('k') | Key::Up => p.screen.scroll(1),
            Key::Char('j') | Key::Down => p.screen.scroll(-1),
            Key::Ctrl('u') => p.screen.scroll(rows / 2),
            Key::Ctrl('d') => p.screen.scroll(-(rows / 2)),
            Key::Char('g') => p.screen.scroll_to_top(),
            Key::Char('G') => p.screen.scroll_to_bottom(),
            Key::Char('q') | Key::Esc => {
                p.screen.scroll_to_bottom();
                self.scroll_mode = false;
            }
            other => self.status = Some(format!("scroll mode - q leaves ({})", describe(&other))),
        }
    }

    // ---- layout ----

    fn save_layout(&mut self) {
        if let Some(saver) = &self.saver {
            saver.save(self.to_layout());
        }
    }

    /// Writes the layout and waits until it is on disk: on quit and on signals.
    fn save_layout_now(&mut self) {
        let l = self.to_layout();
        if let Some(saver) = self.saver.as_mut() {
            saver.finish(l);
        }
    }

    fn to_layout(&self) -> layout::Layout {
        let workspaces = self
            .model
            .workspaces
            .iter()
            .map(|w| layout::SavedWorkspace {
                name: w.name.clone(),
                dir: w.dir.clone(),
                active_tab: w.active,
                tabs: w
                    .tabs
                    .iter()
                    .map(|t| match &t.kind {
                        TabKind::Shell => {
                            let live = match self.bodies.get(&t.id) {
                                Some(Body::Proc(p)) => p.pty.as_ref().and_then(shell_cwd),
                                _ => None,
                            };
                            layout::SavedTab::Shell {
                                cwd: live.unwrap_or_else(|| t.cwd.clone()),
                            }
                        }
                        TabKind::Claude(c) => layout::SavedTab::Claude {
                            cwd: t.cwd.clone(),
                            session_id: c.session_id.clone(),
                            has_conversation: c.has_conversation,
                        },
                        TabKind::File(p) => layout::SavedTab::File { path: p.clone() },
                    })
                    .collect(),
            })
            .collect();
        layout::Layout {
            version: layout::VERSION,
            active_workspace: self.model.active,
            sidebar_visible: self.model.sidebar_visible,
            workspaces,
        }
    }

    /// Rebuilds workspaces and tabs from a saved layout. Shells start again in their last
    /// directory; Claude tabs come back ended, with no process; files reopen.
    fn restore(&mut self, l: layout::Layout) {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut notes: Vec<String> = vec![];
        let mut workspaces = vec![];
        let mut to_spawn: Vec<(TabId, PathBuf)> = vec![];
        let mut files: Vec<(TabId, PathBuf)> = vec![];
        let mut next: TabId = 1;
        for sw in l.workspaces {
            let mut tabs = vec![];
            let mut active = sw.active_tab;
            for (i, st) in sw.tabs.into_iter().enumerate() {
                let id = next;
                let pick_dir = |saved: &Path, notes: &mut Vec<String>| -> PathBuf {
                    if saved.is_dir() {
                        return saved.to_path_buf();
                    }
                    notes.push(format!("directory gone: {}", saved.display()));
                    if sw.dir.is_dir() {
                        sw.dir.clone()
                    } else {
                        home.clone()
                    }
                };
                let tab = match st {
                    layout::SavedTab::Shell { cwd } => {
                        let cwd = pick_dir(&cwd, &mut notes);
                        to_spawn.push((id, cwd.clone()));
                        Tab {
                            id,
                            kind: TabKind::Shell,
                            cwd,
                        }
                    }
                    layout::SavedTab::Claude {
                        cwd,
                        session_id,
                        has_conversation,
                    } => {
                        let cwd = pick_dir(&cwd, &mut notes);
                        let mut c = ClaudeTab::new(session_id);
                        c.has_conversation = has_conversation;
                        claude::process_exited(&mut c);
                        Tab {
                            id,
                            kind: TabKind::Claude(c),
                            cwd,
                        }
                    }
                    layout::SavedTab::File { path } => {
                        if !path.is_file() {
                            notes.push(format!("file gone: {}", path.display()));
                            if active > tabs.len() && i <= active {
                                active -= 1;
                            }
                            continue;
                        }
                        files.push((id, path.clone()));
                        Tab {
                            id,
                            kind: TabKind::File(path.clone()),
                            cwd: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                        }
                    }
                };
                next += 1;
                tabs.push(tab);
            }
            let active = active.min(tabs.len().saturating_sub(1));
            workspaces.push(crate::model::Workspace {
                name: sw.name,
                dir: sw.dir,
                tabs,
                active,
            });
        }
        self.model = Model::from_workspaces(workspaces, l.active_workspace, l.sidebar_visible);
        let r = self.content_rect();
        for (id, tab) in self
            .model
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().map(|t| (t.id, t)))
        {
            if let TabKind::Claude(_) = tab.kind {
                self.bodies.insert(
                    id,
                    Body::Proc(Box::new(Proc {
                        pty: None,
                        screen: Screen::new(r.width, r.height),
                        spawned_at: Instant::now(),
                    })),
                );
            }
        }
        for (id, cwd) in to_spawn {
            let spec = self.shell_spec(cwd);
            self.attach_process(id, &spec);
        }
        for (id, path) in files {
            self.open_file_body(id, &path);
        }
        if !notes.is_empty() {
            self.status = Some(notes.join("; "));
        }
        self.dirty = true;
    }

    fn open_file_body(&mut self, id: TabId, path: &Path) {
        let v = match FileView::open(path) {
            Ok(v) => v,
            Err(e) => {
                self.status = Some(e);
                FileView::missing(path)
            }
        };
        self.bodies.insert(id, Body::File(v));
        if recovery::read(&self.recovery_dir, path).is_some() {
            self.to_recover.push(id);
        }
    }

    /// Opens a file tab, in the active workspace, for each recovery file whose path no tab
    /// holds; a path with no file behind it opens as an empty buffer.
    fn offer_orphan_recoveries(&mut self) {
        for r in recovery::list(&self.recovery_dir) {
            let held = self
                .model
                .workspaces
                .iter()
                .flat_map(|w| w.tabs.iter())
                .any(|t| t.kind == TabKind::File(r.path.clone()));
            if held {
                continue;
            }
            let v = FileView::open(&r.path).unwrap_or_else(|_| FileView::missing(&r.path));
            let dir = r.path.parent().map(Path::to_path_buf).unwrap_or_default();
            let id = self.model.add_tab(TabKind::File(r.path.clone()), dir);
            self.bodies.insert(id, Body::File(v));
            self.to_recover.push(id);
        }
    }

    /// Asks about the next file tab that has a recovery file, showing that tab.
    fn ask_next_recovery(&mut self) {
        while self.modal.is_none() && !self.to_recover.is_empty() {
            let id = self.to_recover.remove(0);
            let Some(Tab {
                kind: TabKind::File(path),
                ..
            }) = self.model.tab(id).cloned()
            else {
                continue;
            };
            let Some(r) = recovery::read(&self.recovery_dir, &path) else {
                continue;
            };
            self.model.show_tab(id);
            self.side_focus = None;
            self.on_shown();
            self.modal = Some(Modal::Question {
                text: format!(
                    "Recover unsaved changes to {} from {}? (y/n)",
                    basename(&path),
                    r.saved_at
                ),
                action: Pending::Recover(id),
            });
        }
    }

    fn answer_recovery(&mut self, id: TabId, yes: bool) {
        if let Some(Tab {
            kind: TabKind::File(path),
            ..
        }) = self.model.tab(id).cloned()
        {
            if yes
                && let Some(r) = recovery::read(&self.recovery_dir, &path)
                && let Some(Body::File(v)) = self.bodies.get_mut(&id)
            {
                v.recover(&r.content);
            }
            recovery::remove(&self.recovery_dir, &path);
        }
        self.dirty = true;
        self.save_layout();
        self.ask_next_recovery();
    }

    /// Keeps the unsaved text of every file tab in a recovery file.
    fn write_recoveries(&mut self) {
        let at = recovery::now();
        for body in self.bodies.values() {
            if let Body::File(v) = body
                && let Some(bytes) = v.unsaved()
            {
                let text = String::from_utf8_lossy(&bytes);
                let _ = recovery::write(&self.recovery_dir, &v.path, &text, &at);
            }
        }
    }

    fn shutdown(&mut self) {
        self.save_layout_now();
        for body in self.bodies.values_mut() {
            if let Body::Proc(p) = body
                && let Some(pty) = p.pty.as_mut()
            {
                pty.terminate();
            }
        }
    }
}

/// Resolves what the user typed for a directory: `~` is the home directory, a relative path is
/// taken from `base`.
pub fn resolve_dir(base: &Path, typed: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let p = if typed == "~" {
        home
    } else if let Some(rest) = typed.strip_prefix("~/") {
        home.join(rest)
    } else {
        let p = PathBuf::from(typed);
        if p.is_absolute() { p } else { base.join(p) }
    };
    p.canonicalize().unwrap_or(p)
}

/// The directory a shell tab is in now.
pub fn shell_cwd(pty: &Pty) -> Option<PathBuf> {
    pty.pid().and_then(process_cwd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_directories() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let base = std::env::temp_dir();
        assert_eq!(resolve_dir(&base, "~"), home.canonicalize().unwrap());
        assert_eq!(
            resolve_dir(Path::new("/"), "tmp"),
            PathBuf::from("/tmp").canonicalize().unwrap()
        );
    }
}
