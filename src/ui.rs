//! Draws the tab bar, the sidebar, the content area and the status line from the app's state.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use crate::app::{App, Body, Modal, SideList};
use crate::claude::ClaudeState;
use crate::keys::HELP;
use crate::model::{TabKind, cut_title};

pub const MIN_COLS: u16 = 40;
pub const MIN_ROWS: u16 = 8;
pub const SIDEBAR_WIDTH: u16 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Areas {
    pub tabbar: Rect,
    pub sidebar: Option<Rect>,
    pub content: Rect,
    pub status: Rect,
}

/// Splits the screen. The content area is what every tab's process is sized to.
pub fn areas(cols: u16, rows: u16, sidebar: bool) -> Areas {
    let side_w = if sidebar {
        SIDEBAR_WIDTH.min(cols / 2)
    } else {
        0
    };
    let body_h = rows.saturating_sub(2);
    Areas {
        tabbar: Rect::new(0, 0, cols, 1),
        sidebar: sidebar.then(|| Rect::new(0, 1, side_w, body_h)),
        content: Rect::new(side_w, 1, cols - side_w, body_h),
        status: Rect::new(0, rows.saturating_sub(1), cols, 1),
    }
}

pub fn too_small(cols: u16, rows: u16) -> bool {
    cols < MIN_COLS || rows < MIN_ROWS
}

pub fn state_style(s: ClaudeState) -> (&'static str, Color) {
    match s {
        ClaudeState::Started => ("…", Color::Gray),
        ClaudeState::Idle => ("○", Color::Gray),
        ClaudeState::Working => ("◐", Color::Yellow),
        ClaudeState::NeedsYou => ("●", Color::LightRed),
        ClaudeState::Done => ("✓", Color::LightGreen),
        ClaudeState::Ended => ("✕", Color::DarkGray),
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    if too_small(area.width, area.height) {
        f.render_widget(
            Paragraph::new(format!("terminal too small - need {MIN_COLS}x{MIN_ROWS}")),
            area,
        );
        return;
    }
    let a = areas(area.width, area.height, app.model.sidebar_visible);
    draw_tabbar(f, app, a.tabbar);
    if let Some(side) = a.sidebar {
        draw_sidebar(f, app, side);
    }
    draw_content(f, app, a.content);
    draw_status(f, app, a.status);
    if let Some(m) = &app.modal {
        draw_modal(f, m, area);
    }
}

fn draw_tabbar(f: &mut Frame, app: &App, r: Rect) {
    let ws = app.model.ws();
    let mut spans = vec![];
    for (i, tab) in ws.tabs.iter().enumerate() {
        let title = cut_title(&app.tab_title(tab));
        let mut style = Style::default().fg(Color::Gray);
        if i == ws.active {
            style = Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(format!(" {} {}", i + 1, title), style));
        if let TabKind::Claude(c) = &tab.kind {
            let (mark, color) = state_style(c.state);
            spans.push(Span::styled(format!(" {mark}"), style.fg(color)));
        }
        spans.push(Span::styled(" ", style));
        spans.push(Span::raw("│"));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), r);
}

fn draw_sidebar(f: &mut Frame, app: &App, r: Rect) {
    let focus = app.side_focus.map(|s| s.list);
    let sel = app.side_focus.map(|s| s.sel).unwrap_or(usize::MAX);
    let third = (r.height / 3).max(3);
    let ws_h = (app.model.workspaces.len() as u16 + 2).clamp(3, third);
    let sessions = app.model.claude_tabs();
    let ss_h = (sessions.len().max(2) as u16 + 2).clamp(3, third.max(4));
    let ws_r = Rect::new(r.x, r.y, r.width, ws_h.min(r.height));
    let ss_r = Rect::new(
        r.x,
        r.y + ws_r.height,
        r.width,
        ss_h.min(r.height - ws_r.height),
    );
    let fl_r = Rect::new(
        r.x,
        ss_r.y + ss_r.height,
        r.width,
        r.height - ws_r.height - ss_r.height,
    );

    let block = |title: &str, focused: bool| {
        let style = if focused {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        Block::default()
            .borders(Borders::ALL)
            .border_style(style)
            .title(title.to_string())
    };
    let row_style = |i: usize, list: SideList| {
        if focus == Some(list) && i == sel {
            Style::default().fg(Color::Black).bg(Color::Cyan)
        } else {
            Style::default()
        }
    };

    let ws_lines: Vec<Line> = app
        .model
        .workspaces
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let attention = w
                .tabs
                .iter()
                .filter(|t| matches!(&t.kind, TabKind::Claude(c) if c.state.wants_attention()))
                .count();
            let cur = if i == app.model.active { "▸" } else { " " };
            let mut spans = vec![Span::styled(
                format!("{cur}{} ({})", w.name, w.tabs.len()),
                row_style(i, SideList::Workspaces),
            )];
            if attention > 0 {
                spans.push(Span::styled(
                    format!(" ●{attention}"),
                    Style::default().fg(Color::LightRed),
                ));
            }
            Line::from(spans)
        })
        .collect();
    f.render_widget(
        Paragraph::new(scrolled(
            ws_lines,
            sel_for(focus, SideList::Workspaces, sel),
            ws_r.height,
        ))
        .block(block("Workspaces", focus == Some(SideList::Workspaces))),
        ws_r,
    );

    let ss_lines: Vec<Line> = if sessions.is_empty() {
        vec![Line::styled(
            "No Claude sessions - ctrl+b a starts one",
            Style::default().fg(Color::DarkGray),
        )]
    } else {
        sessions
            .iter()
            .enumerate()
            .map(|(i, (w, t, _, c))| {
                let (mark, color) = state_style(c.state);
                Line::from(vec![
                    Span::styled(format!("{mark} "), Style::default().fg(color)),
                    Span::styled(
                        format!(
                            "{} #{} {}",
                            app.model.workspaces[*w].name,
                            t + 1,
                            c.state.label()
                        ),
                        row_style(i, SideList::Sessions).fg(color),
                    ),
                ])
            })
            .collect()
    };
    f.render_widget(
        Paragraph::new(scrolled(
            ss_lines,
            sel_for(focus, SideList::Sessions, sel),
            ss_r.height,
        ))
        .wrap(Wrap { trim: false })
        .block(block("Claude", focus == Some(SideList::Sessions))),
        ss_r,
    );

    let fl_lines: Vec<Line> = app
        .tree_lines()
        .into_iter()
        .enumerate()
        .map(|(i, l)| Line::styled(l, row_style(i, SideList::Files)))
        .collect();
    if fl_r.height > 0 {
        f.render_widget(
            Paragraph::new(scrolled(
                fl_lines,
                sel_for(focus, SideList::Files, sel),
                fl_r.height,
            ))
            .block(block("Files", focus == Some(SideList::Files))),
            fl_r,
        );
    }
}

fn sel_for(focus: Option<SideList>, list: SideList, sel: usize) -> usize {
    if focus == Some(list) { sel } else { 0 }
}

/// Keeps the selected row inside a bordered box of `height` rows.
fn scrolled(lines: Vec<Line<'static>>, sel: usize, height: u16) -> Vec<Line<'static>> {
    let inner = height.saturating_sub(2) as usize;
    if inner == 0 || sel < inner {
        return lines;
    }
    lines.into_iter().skip(sel + 1 - inner).collect()
}

fn draw_content(f: &mut Frame, app: &App, r: Rect) {
    let Some(tab) = app.model.visible() else {
        f.render_widget(
            Paragraph::new("No tabs - ctrl+b c shell · ctrl+b a Claude · ctrl+b e files")
                .style(Style::default().fg(Color::DarkGray)),
            r,
        );
        return;
    };
    match app.bodies.get(&tab.id) {
        Some(Body::Proc(p)) => {
            p.screen.draw(r, f.buffer_mut());
            if let TabKind::Claude(c) = &tab.kind
                && c.state == ClaudeState::Ended
                && r.height > 0
            {
                let text = crate::claude::ended_notice(c);
                let w = r.width.max(1) as usize;
                let rows = (text.chars().count().div_ceil(w) as u16).clamp(1, r.height);
                let notice = Rect::new(r.x, r.y + r.height - rows, r.width, rows);
                f.render_widget(Clear, notice);
                f.render_widget(
                    Paragraph::new(text)
                        .wrap(Wrap { trim: false })
                        .style(Style::default().fg(Color::Black).bg(Color::Yellow)),
                    notice,
                );
                return;
            }
            if app.modal.is_none()
                && app.side_focus.is_none()
                && !app.scroll_mode
                && let Some((x, y)) = p.screen.cursor()
                && x < r.width
                && y < r.height
            {
                f.set_cursor_position((r.x + x, r.y + y));
            }
        }
        Some(Body::File(v)) => {
            let cursor = v.draw(r, f.buffer_mut());
            if app.modal.is_none()
                && app.side_focus.is_none()
                && let Some(c) = cursor
            {
                f.set_cursor_position(c);
            }
        }
        None => {}
    }
}

fn draw_status(f: &mut Frame, app: &App, r: Rect) {
    let right = format!(" {} ", app.model.ws().name);
    let left = app.status_text();
    let width = r.width as usize;
    let left_w = width.saturating_sub(right.chars().count());
    let left: String = left.chars().take(left_w).collect();
    let pad = left_w.saturating_sub(left.chars().count());
    let line = Line::from(vec![
        Span::raw(left),
        Span::raw(" ".repeat(pad)),
        Span::styled(right, Style::default().fg(Color::Black).bg(Color::Cyan)),
    ]);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(Color::Black)),
        r,
    );
}

fn draw_modal(f: &mut Frame, m: &Modal, area: Rect) {
    let lines: Vec<String> = match m {
        Modal::Question { text, .. } => vec![text.clone()],
        Modal::Prompt {
            label,
            value,
            error,
            ..
        } => {
            let mut v = vec![format!("{label} {value}")];
            if let Some(e) = error {
                v.push(e.clone());
            }
            v
        }
        Modal::Help => HELP.iter().map(|(k, d)| format!("{k:<16} {d}")).collect(),
    };
    let w =
        (lines.iter().map(|l| l.chars().count()).max().unwrap_or(10) as u16 + 4).min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    f.render_widget(Clear, r);
    let text: Vec<Line> = lines.into_iter().map(Line::from).collect();
    f.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow)),
        ),
        r,
    );
    if let Modal::Prompt { label, value, .. } = m {
        let x = r.x + 1 + (label.chars().count() + 1 + value.chars().count()) as u16;
        if x < r.x + r.width - 1 {
            f.set_cursor_position((x, r.y + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_takes_what_the_sidebar_leaves() {
        let a = areas(80, 24, false);
        assert_eq!((a.content.width, a.content.height), (80, 22));
        let b = areas(80, 24, true);
        assert_eq!((b.content.width, b.content.height), (50, 22));
        assert_eq!(b.sidebar.unwrap().width, 30);
        let c = areas(200, 50, true);
        assert_eq!((c.content.width, c.content.height), (170, 48));
    }

    #[test]
    fn small_screens() {
        assert!(too_small(39, 24));
        assert!(too_small(80, 7));
        assert!(!too_small(40, 8));
    }
}

#[cfg(test)]
mod wide_redraw {
    use crate::term::Screen;
    use ratatui::backend::CrosstermBackend;
    use ratatui::layout::Rect;
    use ratatui::{Terminal, TerminalOptions, Viewport};

    /// Draws frames through the real crossterm backend into bytes and reads them back with a
    /// VT emulator, as a host terminal would.
    fn host_row(frames: &[&[u8]]) -> String {
        let area = Rect::new(0, 0, 20, 2);
        #[derive(Clone, Default)]
        struct Shared(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
        impl std::io::Write for Shared {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let out = Shared::default();
        let backend = CrosstermBackend::new(out.clone());
        let mut t = Terminal::with_options(
            backend,
            TerminalOptions {
                viewport: Viewport::Fixed(area),
            },
        )
        .unwrap();
        let mut s = Screen::new(20, 2);
        for f in frames {
            s.advance(f);
            t.draw(|fr| s.draw(fr.area(), fr.buffer_mut())).unwrap();
        }
        drop(t);
        let bytes = out.0.borrow().clone();
        let mut host = Screen::new(20, 2);
        host.advance(&bytes);
        host.row_text(0)
    }

    #[test]
    fn wide_chars_over_old_text() {
        let row = host_row(&[
            b"To run a command",
            "\x1b[H\x1b[2KRED \u{65e5}\u{672c}".as_bytes(),
        ]);
        assert_eq!(row, "RED \u{65e5}\u{672c}");
    }

    #[test]
    fn wide_chars_split_across_frames() {
        let row = host_row(&["RED \u{65e5}".as_bytes(), "\u{672c}".as_bytes()]);
        assert_eq!(row, "RED \u{65e5}\u{672c}");
    }
}
