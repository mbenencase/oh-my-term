//! Where each key goes. One function decides the single destination of every key and paste
//! from the focus state alone; only the visible tab's process is ever a destination.

use crate::input::{InputEvent, Key, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    NewClaude,
    CloseTab,
    NextTab,
    PrevTab,
    GotoTab(usize),
    Quit,
    ToggleSidebar,
    FocusWorkspaces,
    FocusSessions,
    FocusFiles,
    Scroll,
    Help,
}

/// What has keyboard focus, highest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// A y/n question, a text prompt or the help: takes every key.
    Modal,
    Sidebar,
    Scroll,
    /// The visible tab's content.
    Content(Content),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    /// A shell or Claude tab whose process is running.
    Process,
    /// A Claude tab whose process ended, showing its notice.
    Ended,
    File,
    /// No tab in the workspace.
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Bytes for the visible tab's process.
    Process(Vec<u8>),
    /// A paste for the visible tab's process.
    ProcessPaste(Vec<u8>),
    Command(Command),
    /// The key after `ctrl+b` is not a command.
    Unknown(String),
    /// A key for whatever has focus that is not a process: modal, sidebar, scroll, editor,
    /// ended notice.
    Focused(KeyEvent),
    /// A paste for a focused editor or prompt.
    FocusedPaste(Vec<u8>),
    /// `ctrl+b` was pressed; waiting for the next key.
    Prefix,
    Drop,
    Mouse(crate::hostmodes::Mouse),
}

#[derive(Default)]
pub struct Router {
    prefix: bool,
    /// Keys whose press went to the visible program and whose release is still to come.
    pressed: std::collections::HashSet<String>,
}

impl Router {
    pub fn prefix_pending(&self) -> bool {
        self.prefix
    }

    pub fn route(&mut self, focus: Focus, ev: &InputEvent) -> Route {
        if let InputEvent::Mouse(m) = ev {
            return if focus == Focus::Modal {
                Route::Drop
            } else {
                Route::Mouse(m.clone())
            };
        }
        // A key let go goes only to the program that got it pressed.
        if let InputEvent::Key(k) = ev
            && k.key == Key::Release
        {
            let ours = crate::input::key_id(&k.raw).is_some_and(|id| self.pressed.remove(&id));
            return match focus {
                Focus::Content(Content::Process) if ours && !self.prefix => {
                    Route::Process(k.raw.clone())
                }
                _ => Route::Drop,
            };
        }
        let route = self.route_press(focus, ev);
        match &route {
            Route::Process(raw) => {
                if let Some(id) = crate::input::key_id(raw) {
                    self.pressed.insert(id);
                }
            }
            Route::Command(_) => self.pressed.clear(),
            _ => {}
        }
        route
    }

    fn route_press(&mut self, focus: Focus, ev: &InputEvent) -> Route {
        if focus == Focus::Modal {
            self.prefix = false;
            return match ev {
                InputEvent::Key(k) => Route::Focused(k.clone()),
                InputEvent::Paste(p) => Route::FocusedPaste(p.clone()),
                InputEvent::Mouse(_) => Route::Drop,
            };
        }
        if self.prefix {
            self.prefix = false;
            let InputEvent::Key(k) = ev else {
                return Route::Drop;
            };
            return match command(&k.key) {
                Some(Ok(c)) => Route::Command(c),
                Some(Err(())) => Route::Drop,
                None if k.key == Key::Ctrl('b') => match focus {
                    Focus::Content(Content::Process) => Route::Process(vec![0x02]),
                    _ => Route::Drop,
                },
                None => Route::Unknown(describe(&k.key)),
            };
        }
        match ev {
            InputEvent::Key(k) if k.key == Key::Ctrl('b') => {
                self.prefix = true;
                Route::Prefix
            }
            InputEvent::Key(k) => match focus {
                Focus::Content(Content::Process) => Route::Process(k.raw.clone()),
                Focus::Content(Content::Empty) => Route::Drop,
                _ => Route::Focused(k.clone()),
            },
            InputEvent::Paste(p) => match focus {
                Focus::Content(Content::Process) => Route::ProcessPaste(p.clone()),
                Focus::Content(Content::File) => Route::FocusedPaste(p.clone()),
                _ => Route::Drop,
            },
            InputEvent::Mouse(_) => Route::Drop,
        }
    }
}

/// The command for the key after the prefix; `Err` for Esc, which cancels silently.
fn command(k: &Key) -> Option<Result<Command, ()>> {
    let c = match k {
        Key::Esc => return Some(Err(())),
        Key::Char(c) => *c,
        _ => return None,
    };
    Some(Ok(match c {
        'c' => Command::NewTab,
        'a' => Command::NewClaude,
        'x' => Command::CloseTab,
        'n' => Command::NextTab,
        'p' => Command::PrevTab,
        '1'..='9' => Command::GotoTab(c as usize - '0' as usize),
        'q' => Command::Quit,
        'b' => Command::ToggleSidebar,
        'w' => Command::FocusWorkspaces,
        's' => Command::FocusSessions,
        'e' => Command::FocusFiles,
        '[' => Command::Scroll,
        '?' => Command::Help,
        _ => return None,
    }))
}

pub fn describe(k: &Key) -> String {
    match k {
        Key::Char(c) => c.to_string(),
        Key::Ctrl(c) => format!("ctrl+{c}"),
        Key::Alt(c) => format!("alt+{c}"),
        other => format!("{other:?}").to_lowercase(),
    }
}

pub const HELP: &[(&str, &str)] = &[
    ("ctrl+b c", "new shell tab"),
    ("ctrl+b a", "new Claude session"),
    ("ctrl+b x", "close tab"),
    ("ctrl+b n / p", "next / previous tab"),
    ("ctrl+b 1-9", "go to tab"),
    ("ctrl+b b", "show / hide sidebar"),
    ("ctrl+b w", "workspaces (j/k, enter, n new, x close)"),
    ("ctrl+b s", "Claude sessions"),
    ("ctrl+b e", "files (j/k, l/h, enter, I ignored)"),
    ("ctrl+b [", "scroll back (j/k, ctrl+u/d, g/G, q)"),
    ("ctrl+b ctrl+b", "send ctrl+b to the tab"),
    ("ctrl+b ?", "this help"),
    ("ctrl+b q", "quit"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InputParser;

    fn evs(bytes: &[u8]) -> Vec<InputEvent> {
        let mut p = InputParser::new();
        let mut v = p.feed(bytes);
        v.extend(p.flush());
        v
    }

    fn route_all(focus: Focus, bytes: &[u8]) -> Vec<Route> {
        let mut r = Router::default();
        evs(bytes).iter().map(|e| r.route(focus, e)).collect()
    }

    const PROC: Focus = Focus::Content(Content::Process);

    #[test]
    fn kitty_prefix_and_releases() {
        // ctrl+b pressed and let go, then c pressed and let go.
        let routes = route_all(PROC, b"\x1b[98;5u\x1b[98;5:3uc\x1b[99;1:3u\x1b[13;2u");
        assert_eq!(routes[0], Route::Prefix);
        assert_eq!(routes[1], Route::Drop, "a release while the prefix waits");
        assert_eq!(routes[2], Route::Command(Command::NewTab));
        assert_eq!(
            routes[3],
            Route::Drop,
            "c went to the command, so does its release"
        );
        assert_eq!(routes[4], Route::Process(b"\x1b[13;2u".to_vec()));
        // A key typed into the program: its release follows it, once.
        let typed = route_all(PROC, b"x\x1b[120;1:3u\x1b[120;1:3u");
        assert_eq!(
            typed,
            vec![
                Route::Process(b"x".to_vec()),
                Route::Process(b"\x1b[120;1:3u".to_vec()),
                Route::Drop
            ]
        );
        let file = route_all(Focus::Content(Content::File), b"\x1b[106;1:3u");
        assert_eq!(file, vec![Route::Drop]);
    }

    #[test]
    fn mouse_routes() {
        let m = b"\x1b[<0;1;1M";
        assert!(matches!(route_all(PROC, m)[0], Route::Mouse(_)));
        assert_eq!(route_all(Focus::Modal, m), vec![Route::Drop]);
    }

    #[test]
    fn process_gets_keys_unchanged() {
        let routes = route_all(PROC, b"l\x03\x1b[A");
        assert_eq!(
            routes,
            vec![
                Route::Process(b"l".to_vec()),
                Route::Process(vec![3]),
                Route::Process(b"\x1b[A".to_vec())
            ]
        );
    }

    #[test]
    fn prefix_commands() {
        assert_eq!(
            route_all(PROC, b"\x02c"),
            vec![Route::Prefix, Route::Command(Command::NewTab)]
        );
        assert_eq!(
            route_all(PROC, b"\x023"),
            vec![Route::Prefix, Route::Command(Command::GotoTab(3))]
        );
        assert_eq!(
            route_all(PROC, b"\x02\x02"),
            vec![Route::Prefix, Route::Process(vec![0x02])]
        );
        assert_eq!(
            route_all(PROC, b"\x02z"),
            vec![Route::Prefix, Route::Unknown("z".into())]
        );
        assert_eq!(
            route_all(PROC, b"\x02\x1b"),
            vec![Route::Prefix, Route::Drop]
        );
    }

    #[test]
    fn modal_takes_everything() {
        let routes = route_all(Focus::Modal, b"rm -rf x\r\x02");
        assert!(routes.iter().all(|r| matches!(r, Route::Focused(_))));
    }

    #[test]
    fn nothing_but_the_process_route_reaches_a_process() {
        for focus in [
            Focus::Modal,
            Focus::Sidebar,
            Focus::Scroll,
            Focus::Content(Content::Ended),
            Focus::Content(Content::File),
            Focus::Content(Content::Empty),
        ] {
            let mut r = Router::default();
            for e in evs(b"ls\r\x1b[200~paste\x1b[201~\x02\x02") {
                let route = r.route(focus, &e);
                assert!(
                    !matches!(route, Route::Process(_) | Route::ProcessPaste(_)),
                    "{focus:?} sent {route:?} to a process"
                );
            }
        }
    }

    #[test]
    fn paste_destinations() {
        assert_eq!(
            route_all(PROC, b"\x1b[200~a\rb\x1b[201~"),
            vec![Route::ProcessPaste(b"a\rb".to_vec())]
        );
        assert_eq!(
            route_all(Focus::Sidebar, b"\x1b[200~a\x1b[201~"),
            vec![Route::Drop]
        );
        assert_eq!(
            route_all(Focus::Content(Content::File), b"\x1b[200~a\x1b[201~"),
            vec![Route::FocusedPaste(b"a".to_vec())]
        );
    }
}
