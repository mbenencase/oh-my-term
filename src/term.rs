//! VT emulation for one tab: the grid, the alternate screen and the scrollback.
//! Wraps `alacritty_terminal`; nothing outside this module names it.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as VtColor, NamedColor, Processor, Rgb};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

pub const SCROLLBACK: usize = 10_000;

#[derive(Default)]
struct Sink {
    replies: Vec<u8>,
    title: Option<String>,
}

#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Sink>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut s = self.0.lock().unwrap();
        match event {
            Event::PtyWrite(text) => s.replies.extend_from_slice(text.as_bytes()),
            Event::Title(t) => s.title = Some(t),
            Event::ResetTitle => s.title = None,
            // The bell is never forwarded to the host terminal.
            _ => {}
        }
    }
}

struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Screen {
    term: Term<Listener>,
    parser: Processor,
    listener: Listener,
}

impl Screen {
    pub fn new(cols: u16, rows: u16) -> Self {
        let listener = Listener::default();
        let config = Config {
            scrolling_history: SCROLLBACK,
            kitty_keyboard: true,
            ..Config::default()
        };
        let size = Size {
            cols: cols.max(1) as usize,
            lines: rows.max(1) as usize,
        };
        Self {
            term: Term::new(config, &size, listener.clone()),
            parser: Processor::new(),
            listener,
        }
    }

    /// Feeds process output; returns bytes the terminal must answer back to the process
    /// (cursor position reports, device attributes).
    pub fn advance(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.advance(&mut self.term, bytes);
        std::mem::take(&mut self.listener.0.lock().unwrap().replies)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size {
            cols: cols.max(1) as usize,
            lines: rows.max(1) as usize,
        };
        self.term.resize(size);
    }

    pub fn size(&self) -> (u16, u16) {
        (self.term.columns() as u16, self.term.screen_lines() as u16)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// The keyboard and mouse modes the program asked for.
    pub fn modes(&self) -> crate::hostmodes::ChildModes {
        let m = self.term.mode();
        let mut kitty = 0u8;
        for (bit, flag) in [
            (TermMode::DISAMBIGUATE_ESC_CODES, 1),
            (TermMode::REPORT_EVENT_TYPES, 2),
            (TermMode::REPORT_ALTERNATE_KEYS, 4),
            (TermMode::REPORT_ALL_KEYS_AS_ESC, 8),
            (TermMode::REPORT_ASSOCIATED_TEXT, 16),
        ] {
            if m.contains(bit) {
                kitty |= flag;
            }
        }
        let mouse = if m.contains(TermMode::MOUSE_MOTION) {
            1003
        } else if m.contains(TermMode::MOUSE_DRAG) {
            1002
        } else if m.contains(TermMode::MOUSE_REPORT_CLICK) {
            1000
        } else {
            0
        };
        crate::hostmodes::ChildModes {
            kitty,
            mouse,
            sgr: m.contains(TermMode::SGR_MOUSE),
            utf8: m.contains(TermMode::UTF8_MOUSE),
        }
    }

    pub fn title(&self) -> Option<String> {
        self.listener.0.lock().unwrap().title.clone()
    }

    /// Lines in the scrollback above the screen.
    pub fn history(&self) -> usize {
        self.term.grid().history_size()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_to_top(&mut self) {
        self.term.scroll_display(Scroll::Top);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// The text of one visible row, for tests and the review.
    pub fn row_text(&self, row: usize) -> String {
        let grid = self.term.grid();
        let line = Line(row as i32 - grid.display_offset() as i32);
        let mut s = String::new();
        for col in 0..grid.columns() {
            let cell = &grid[line][Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            s.push(cell.c);
        }
        s.trim_end().to_string()
    }

    /// Cursor position within the screen, when the process shows it and the view is live.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        let grid = self.term.grid();
        if !self.term.mode().contains(TermMode::SHOW_CURSOR) || grid.display_offset() != 0 {
            return None;
        }
        let p = grid.cursor.point;
        Some((p.column.0 as u16, p.line.0 as u16))
    }

    pub fn draw(&self, area: Rect, buf: &mut Buffer) {
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let rows = (area.height as usize).min(grid.screen_lines());
        let cols = (area.width as usize).min(grid.columns());
        for row in 0..rows {
            let line = Line(row as i32 - offset);
            for col in 0..cols {
                let cell = &grid[line][Column(col)];
                let Some(out) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) else {
                    continue;
                };
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    // The right half of a wide character: a blank cell, which ratatui's diff
                    // skips after the wide symbol.
                    out.reset();
                    continue;
                }
                let mut sym = String::new();
                sym.push(if cell.flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    cell.c
                });
                if let Some(zw) = cell.zerowidth() {
                    sym.extend(zw.iter());
                }
                out.set_symbol(&sym);
                out.set_style(cell_style(cell.fg, cell.bg, cell.flags));
            }
        }
    }
}

fn cell_style(fg: VtColor, bg: VtColor, flags: Flags) -> Style {
    let mut style = Style::default().fg(color(fg)).bg(color(bg));
    let mut m = Modifier::empty();
    if flags.contains(Flags::BOLD) {
        m |= Modifier::BOLD;
    }
    if flags.contains(Flags::DIM) {
        m |= Modifier::DIM;
    }
    if flags.contains(Flags::ITALIC) {
        m |= Modifier::ITALIC;
    }
    if flags.intersects(Flags::ALL_UNDERLINES) {
        m |= Modifier::UNDERLINED;
    }
    if flags.contains(Flags::INVERSE) {
        m |= Modifier::REVERSED;
    }
    if flags.contains(Flags::STRIKEOUT) {
        m |= Modifier::CROSSED_OUT;
    }
    style = style.add_modifier(m);
    style
}

fn color(c: VtColor) -> Color {
    match c {
        VtColor::Spec(Rgb { r, g, b }) => Color::Rgb(r, g, b),
        VtColor::Indexed(i) => Color::Indexed(i),
        VtColor::Named(n) => named(n),
    }
}

fn named(n: NamedColor) -> Color {
    use NamedColor::*;
    match n {
        Black | DimBlack => Color::Black,
        Red | DimRed => Color::Red,
        Green | DimGreen => Color::Green,
        Yellow | DimYellow => Color::Yellow,
        Blue | DimBlue => Color::Blue,
        Magenta | DimMagenta => Color::Magenta,
        Cyan | DimCyan => Color::Cyan,
        White | DimWhite => Color::Gray,
        BrightBlack => Color::DarkGray,
        BrightRed => Color::LightRed,
        BrightGreen => Color::LightGreen,
        BrightYellow => Color::LightYellow,
        BrightBlue => Color::LightBlue,
        BrightMagenta => Color::LightMagenta,
        BrightCyan => Color::LightCyan,
        BrightWhite => Color::White,
        _ => Color::Reset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truecolor_and_wide_chars() {
        let mut s = Screen::new(20, 4);
        s.advance("\x1b[38;2;255;0;0mred\x1b[0m\r\n日本".as_bytes());
        assert_eq!(s.row_text(0), "red");
        assert_eq!(s.row_text(1), "日本");
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 4));
        s.draw(Rect::new(0, 0, 20, 4), &mut buf);
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(255, 0, 0));
        assert_eq!(buf[(0, 1)].symbol(), "日");
        assert_eq!(buf[(2, 1)].symbol(), "本");
        assert_eq!(buf[(1, 1)].symbol(), " ");
    }

    #[test]
    fn alternate_screen_restores_previous_screen() {
        let mut s = Screen::new(20, 4);
        s.advance(b"prompt$ ");
        s.advance(b"\x1b[?1049h\x1b[2J\x1b[Hfull screen");
        assert_eq!(s.row_text(0), "full screen");
        s.advance(b"\x1b[?1049l");
        assert_eq!(s.row_text(0), "prompt$");
    }

    #[test]
    fn scrollback_is_kept_and_capped() {
        let mut s = Screen::new(10, 3);
        for i in 0..(SCROLLBACK + 50) {
            s.advance(format!("{i}\r\n").as_bytes());
        }
        assert_eq!(s.history(), SCROLLBACK);
    }

    #[test]
    fn cursor_position_report_is_answered() {
        let mut s = Screen::new(10, 3);
        let reply = s.advance(b"ab\x1b[6n");
        assert_eq!(reply, b"\x1b[1;3R");
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn parse_speed() {
        let line: Vec<u8> = (0..200)
            .map(|i| b'A' + (i % 26) as u8)
            .chain(*b"\r\n")
            .collect();
        let chunk: Vec<u8> = line.iter().cycle().take(4096).copied().collect();
        let mut s = super::Screen::new(170, 48);
        let t = std::time::Instant::now();
        for _ in 0..(100_000_000 / 4096) {
            s.advance(&chunk);
        }
        eprintln!("100MB parsed in {:?}", t.elapsed());
    }
}

#[cfg(test)]
mod modes {
    #[test]
    fn records_what_the_program_asked() {
        let mut s = super::Screen::new(20, 3);
        assert_eq!(s.modes(), Default::default());
        let reply = s.advance(b"\x1b[>5u\x1b[?1002h\x1b[?1006h\x1b[?u");
        let m = s.modes();
        assert_eq!((m.kitty, m.mouse, m.sgr, m.utf8), (5, 1002, true, false));
        assert_eq!(reply, b"\x1b[?5u", "the flags query is answered");
        s.advance(b"\x1b[<u\x1b[?1002l");
        assert_eq!(
            s.modes(),
            crate::hostmodes::ChildModes {
                sgr: true,
                ..Default::default()
            }
        );
    }
}

#[cfg(test)]
mod split_utf8 {
    #[test]
    fn a_character_split_across_reads_is_kept() {
        let bytes = "RED 日本\r\nnext".as_bytes();
        for cut in 1..bytes.len() {
            let mut s = super::Screen::new(20, 3);
            s.advance(&bytes[..cut]);
            s.advance(&bytes[cut..]);
            assert_eq!(s.row_text(0), "RED 日本", "cut at {cut}");
        }
    }
}
