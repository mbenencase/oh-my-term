//! Workspaces, tabs and focus, and the rules for when a close asks first.
//! No terminal and no process here: callers pass what is running in.

use std::path::{Path, PathBuf};

use crate::claude::ClaudeState;

pub type TabId = u64;

#[derive(Debug, Clone, PartialEq)]
pub enum TabKind {
    Shell,
    Claude(ClaudeTab),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeTab {
    pub session_id: String,
    /// The session received a prompt: there is a conversation to resume.
    pub has_conversation: bool,
    pub state: ClaudeState,
    /// The tool and agent a `needs you` state waits on.
    pub pending_tool: Option<(String, Option<String>)>,
    /// The last spawn was a resume.
    pub resuming: bool,
    /// The resumed process could not resume (criterion 38).
    pub resume_failed: bool,
    pub got_session_start: bool,
}

impl ClaudeTab {
    pub fn new(session_id: String) -> Self {
        Self {
            session_id,
            has_conversation: false,
            state: ClaudeState::Started,
            pending_tool: None,
            resuming: false,
            resume_failed: false,
            got_session_start: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: TabId,
    pub kind: TabKind,
    /// For shell and Claude tabs, the directory the process started in, then the last one seen.
    pub cwd: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workspace {
    pub name: String,
    pub dir: PathBuf,
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Workspace {
    pub fn visible(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub workspaces: Vec<Workspace>,
    pub active: usize,
    pub sidebar_visible: bool,
    next_id: TabId,
}

impl Model {
    pub fn new(name: String, dir: PathBuf) -> Self {
        Model {
            workspaces: vec![Workspace {
                name,
                dir,
                tabs: vec![],
                active: 0,
            }],
            active: 0,
            sidebar_visible: true,
            next_id: 1,
        }
    }

    pub fn from_workspaces(
        workspaces: Vec<Workspace>,
        active: usize,
        sidebar_visible: bool,
    ) -> Self {
        let next_id = workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().map(|t| t.id))
            .max()
            .unwrap_or(0)
            + 1;
        let active = active.min(workspaces.len().saturating_sub(1));
        Model {
            workspaces,
            active,
            sidebar_visible,
            next_id,
        }
    }

    pub fn alloc_id(&mut self) -> TabId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn ws(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    pub fn ws_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.active]
    }

    pub fn visible(&self) -> Option<&Tab> {
        self.ws().visible()
    }

    pub fn visible_id(&self) -> Option<TabId> {
        self.visible().map(|t| t.id)
    }

    /// Appends a tab after the last one of the active workspace and shows it.
    pub fn add_tab(&mut self, kind: TabKind, cwd: PathBuf) -> TabId {
        let id = self.alloc_id();
        let ws = self.ws_mut();
        ws.tabs.push(Tab { id, kind, cwd });
        ws.active = ws.tabs.len() - 1;
        id
    }

    pub fn locate(&self, id: TabId) -> Option<(usize, usize)> {
        self.workspaces
            .iter()
            .enumerate()
            .find_map(|(w, ws)| ws.tabs.iter().position(|t| t.id == id).map(|t| (w, t)))
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.locate(id).map(|(w, t)| &self.workspaces[w].tabs[t])
    }

    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        let (w, t) = self.locate(id)?;
        Some(&mut self.workspaces[w].tabs[t])
    }

    /// Removes a tab; its workspace then shows the tab that was on its left, or the new first.
    pub fn remove_tab(&mut self, id: TabId) -> Option<Tab> {
        let (w, t) = self.locate(id)?;
        let ws = &mut self.workspaces[w];
        let tab = ws.tabs.remove(t);
        if ws.active > t || (ws.active == t && t > 0) {
            ws.active -= 1;
        }
        if ws.active >= ws.tabs.len() {
            ws.active = ws.tabs.len().saturating_sub(1);
        }
        Some(tab)
    }

    pub fn next_tab(&mut self) {
        let ws = self.ws_mut();
        if !ws.tabs.is_empty() {
            ws.active = (ws.active + 1) % ws.tabs.len();
        }
    }

    pub fn prev_tab(&mut self) {
        let ws = self.ws_mut();
        if !ws.tabs.is_empty() {
            ws.active = (ws.active + ws.tabs.len() - 1) % ws.tabs.len();
        }
    }

    /// Shows the tab at a position counted from 1.
    pub fn goto_tab(&mut self, n: usize) -> Result<(), String> {
        let ws = self.ws_mut();
        if n == 0 || n > ws.tabs.len() {
            return Err(format!("no tab {n}"));
        }
        ws.active = n - 1;
        Ok(())
    }

    pub fn show_tab(&mut self, id: TabId) {
        if let Some((w, t)) = self.locate(id) {
            self.active = w;
            self.workspaces[w].active = t;
        }
    }

    pub fn add_workspace(&mut self, name: String, dir: PathBuf) -> usize {
        self.workspaces.push(Workspace {
            name,
            dir,
            tabs: vec![],
            active: 0,
        });
        self.active = self.workspaces.len() - 1;
        self.active
    }

    pub fn switch_workspace(&mut self, i: usize) {
        if i < self.workspaces.len() {
            self.active = i;
        }
    }

    /// Removes a workspace; the last one is refused.
    pub fn remove_workspace(&mut self, i: usize) -> Result<Workspace, String> {
        if self.workspaces.len() <= 1 {
            return Err("cannot close the last workspace - ctrl+b q quits".into());
        }
        let ws = self.workspaces.remove(i);
        if self.active > i || self.active >= self.workspaces.len() {
            self.active = self.active.saturating_sub(1);
        }
        Ok(ws)
    }

    /// Every Claude tab, by workspace order then tab order.
    pub fn claude_tabs(&self) -> Vec<(usize, usize, &Tab, &ClaudeTab)> {
        let mut out = vec![];
        for (w, ws) in self.workspaces.iter().enumerate() {
            for (t, tab) in ws.tabs.iter().enumerate() {
                if let TabKind::Claude(c) = &tab.kind {
                    out.push((w, t, tab, c));
                }
            }
        }
        out
    }
}

/// What a tab holds right now, as the caller observed it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabStatus {
    pub name: String,
    pub running: bool,
    pub unsaved: bool,
}

/// The question to ask before closing one tab, or none.
pub fn tab_close_question(s: &TabStatus) -> Option<String> {
    if s.unsaved {
        Some(format!("Discard unsaved changes to {}? (y/n)", s.name))
    } else if s.running {
        Some(format!("Close tab? {} is still running (y/n)", s.name))
    } else {
        None
    }
}

fn counts(all: &[TabStatus]) -> (usize, usize) {
    (
        all.iter().filter(|s| s.running).count(),
        all.iter().filter(|s| s.unsaved).count(),
    )
}

pub fn quit_question(all: &[TabStatus]) -> Option<String> {
    let (r, u) = counts(all);
    (r + u > 0).then(|| format!("Quit? {r} running, {u} unsaved (y/n)"))
}

pub fn workspace_close_question(name: &str, all: &[TabStatus]) -> Option<String> {
    let (r, u) = counts(all);
    (r + u > 0).then(|| format!("Close workspace {name}? {r} running, {u} unsaved (y/n)"))
}

/// Cuts a title longer than 20 characters with an ellipsis.
pub fn cut_title(s: &str) -> String {
    if s.chars().count() > 20 {
        let mut t: String = s.chars().take(19).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    }
}

pub fn basename(dir: &Path) -> String {
    dir.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_with(n: usize) -> Model {
        let mut m = Model::new("w".into(), "/tmp".into());
        for _ in 0..n {
            m.add_tab(TabKind::Shell, "/tmp".into());
        }
        m
    }

    #[test]
    fn new_tab_goes_last_and_is_shown() {
        let mut m = model_with(2);
        m.goto_tab(1).unwrap();
        let id = m.add_tab(TabKind::Shell, "/tmp".into());
        assert_eq!(m.ws().tabs.last().unwrap().id, id);
        assert_eq!(m.visible_id(), Some(id));
    }

    #[test]
    fn next_and_prev_wrap() {
        let mut m = model_with(3);
        m.next_tab();
        assert_eq!(m.ws().active, 0);
        m.prev_tab();
        assert_eq!(m.ws().active, 2);
    }

    #[test]
    fn goto_missing_tab_changes_nothing() {
        let mut m = model_with(2);
        assert_eq!(m.goto_tab(5), Err("no tab 5".into()));
        assert_eq!(m.ws().active, 1);
        m.goto_tab(1).unwrap();
        assert_eq!(m.ws().active, 0);
    }

    #[test]
    fn closing_shows_left_neighbour_or_new_first() {
        let mut m = model_with(3);
        let ids: Vec<_> = m.ws().tabs.iter().map(|t| t.id).collect();
        m.goto_tab(2).unwrap();
        m.remove_tab(ids[1]);
        assert_eq!(m.visible_id(), Some(ids[0]));
        m.goto_tab(1).unwrap();
        m.remove_tab(ids[0]);
        assert_eq!(m.visible_id(), Some(ids[2]));
        m.remove_tab(ids[2]);
        assert_eq!(m.visible_id(), None);
        assert_eq!(m.workspaces.len(), 1);
    }

    #[test]
    fn closing_a_hidden_tab_keeps_the_visible_one() {
        let mut m = model_with(3);
        let ids: Vec<_> = m.ws().tabs.iter().map(|t| t.id).collect();
        m.remove_tab(ids[0]);
        assert_eq!(m.visible_id(), Some(ids[2]));
    }

    #[test]
    fn last_workspace_cannot_close() {
        let mut m = model_with(1);
        assert_eq!(
            m.remove_workspace(0).unwrap_err(),
            "cannot close the last workspace - ctrl+b q quits"
        );
        m.add_workspace("b".into(), "/".into());
        assert!(m.remove_workspace(1).is_ok());
        assert_eq!(m.active, 0);
    }

    #[test]
    fn close_questions() {
        let idle = TabStatus {
            name: "bash".into(),
            running: false,
            unsaved: false,
        };
        assert_eq!(tab_close_question(&idle), None);
        let busy = TabStatus {
            name: "sleep".into(),
            running: true,
            unsaved: false,
        };
        assert_eq!(
            tab_close_question(&busy).unwrap(),
            "Close tab? sleep is still running (y/n)"
        );
        let dirty = TabStatus {
            name: "a.txt".into(),
            running: false,
            unsaved: true,
        };
        assert_eq!(
            tab_close_question(&dirty).unwrap(),
            "Discard unsaved changes to a.txt? (y/n)"
        );
        let all = vec![
            busy.clone(),
            TabStatus {
                name: "claude".into(),
                running: true,
                unsaved: false,
            },
            dirty,
        ];
        assert_eq!(
            quit_question(&all).unwrap(),
            "Quit? 2 running, 1 unsaved (y/n)"
        );
        assert_eq!(quit_question(std::slice::from_ref(&idle)), None);
        assert_eq!(
            workspace_close_question("w", &[busy]).unwrap(),
            "Close workspace w? 1 running, 0 unsaved (y/n)"
        );
    }

    #[test]
    fn titles_are_cut_at_20() {
        assert_eq!(cut_title("12345678901234567890"), "12345678901234567890");
        assert_eq!(cut_title("123456789012345678901"), "1234567890123456789…");
    }
}
