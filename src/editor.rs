//! The modal editor: a fixed subset of Vim over a `TextBuf`. Pure: keys in, text and an
//! outcome out; reading and writing files is the caller's.

use std::rc::Rc;

use crate::buffer::{Line, TextBuf};
use crate::input::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
        }
    }
}

/// The unnamed register, shared by every file tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Register {
    pub text: Vec<Vec<char>>,
    pub linewise: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    None,
    Write { force: bool },
    Quit { force: bool },
    WriteQuit,
    Reload,
    Message(String),
}

/// Start and end of a selection (line, character), and whether it takes whole lines.
/// The largest count a command takes: a longer one would hold the editor for minutes.
pub const MAX_COUNT: usize = 10_000;

pub type Selection = ((usize, usize), (usize, usize), bool);

#[derive(Clone)]
struct Snap {
    lines: Vec<Line>,
    cy: usize,
    cx: usize,
    version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

pub struct Editor {
    pub buf: TextBuf,
    pub cy: usize,
    pub cx: usize,
    want_x: usize,
    pub mode: Mode,
    anchor: (usize, usize),
    count: Option<usize>,
    op: Option<char>,
    op_count: Option<usize>,
    pending_g: bool,
    /// The count typed before the motion being run, when one was typed (`5G`).
    count_given: Option<usize>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    insert_snap: Option<Snap>,
    version: u64,
    next_version: u64,
    saved_version: u64,
    search: Option<String>,
    /// A command line being typed: ':' or '/' and its text.
    pub cmdline: Option<(char, String)>,
    pub page: usize,
}

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

impl Editor {
    pub fn new(buf: TextBuf) -> Editor {
        Editor {
            buf,
            cy: 0,
            cx: 0,
            want_x: 0,
            mode: Mode::Normal,
            anchor: (0, 0),
            count: None,
            op: None,
            op_count: None,
            pending_g: false,
            count_given: None,
            undo: vec![],
            redo: vec![],
            insert_snap: None,
            version: 0,
            next_version: 1,
            saved_version: 0,
            search: None,
            cmdline: None,
            page: 20,
        }
    }

    pub fn modified(&self) -> bool {
        self.version != self.saved_version
    }

    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    /// Makes the current text count as edited (a recovered buffer).
    pub fn mark_modified(&mut self) {
        self.saved_version = u64::MAX;
    }

    /// Replaces the text with what is on disk now, keeping the cursor's line.
    pub fn reload(&mut self, buf: TextBuf) {
        self.buf = buf;
        self.cy = self.cy.min(self.buf.lines.len() - 1);
        self.clamp();
        self.undo.clear();
        self.redo.clear();
        self.version = self.next_version;
        self.next_version += 1;
        self.saved_version = self.version;
        self.mode = Mode::Normal;
    }

    pub fn text(&self) -> String {
        String::from_utf8(self.buf.to_bytes()).unwrap_or_default()
    }

    pub fn selection(&self) -> Option<Selection> {
        match self.mode {
            Mode::Visual | Mode::VisualLine => {
                let a = self.anchor;
                let b = (self.cy, self.cx);
                let (s, e) = if a <= b { (a, b) } else { (b, a) };
                Some((s, e, self.mode == Mode::VisualLine))
            }
            _ => None,
        }
    }

    fn len(&self, y: usize) -> usize {
        self.buf.line_len(y)
    }

    fn last_line(&self) -> usize {
        self.buf.lines.len() - 1
    }

    fn char_at(&self, y: usize, x: usize) -> Option<char> {
        self.buf.lines.get(y).and_then(|l| l.get(x)).copied()
    }

    fn clamp(&mut self) {
        let max = match self.mode {
            Mode::Insert => self.len(self.cy),
            _ => self.len(self.cy).saturating_sub(1),
        };
        self.cx = self.cx.min(max);
    }

    fn snapshot(&self) -> Snap {
        Snap {
            lines: self.buf.lines.clone(),
            cy: self.cy,
            cx: self.cx,
            version: self.version,
        }
    }

    /// Records the state before an edit as one undo step.
    fn begin_edit(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        self.redo.clear();
        self.version = self.next_version;
        self.next_version += 1;
    }

    fn restore(&mut self, s: Snap) {
        self.buf.lines = s.lines;
        self.cy = s.cy.min(self.last_line());
        self.cx = s.cx;
        self.version = s.version;
        self.mode = Mode::Normal;
        self.clamp();
    }

    pub fn key(&mut self, k: &Key, reg: &mut Register) -> Outcome {
        if let Some((kind, mut text)) = self.cmdline.take() {
            return match k {
                Key::Esc => Outcome::None,
                Key::Enter => self.run_cmdline(kind, &text),
                Key::Backspace | Key::Ctrl('h') => {
                    if text.pop().is_some() {
                        self.cmdline = Some((kind, text));
                    }
                    Outcome::None
                }
                Key::Char(c) => {
                    text.push(*c);
                    self.cmdline = Some((kind, text));
                    Outcome::None
                }
                _ => {
                    self.cmdline = Some((kind, text));
                    Outcome::None
                }
            };
        }
        match self.mode {
            Mode::Insert => {
                self.insert_key(k);
                Outcome::None
            }
            _ => self.normal_key(k, reg),
        }
    }

    pub fn paste(&mut self, text: &str) {
        if self.mode != Mode::Insert {
            self.begin_edit();
            self.mode = Mode::Insert;
            self.insert_snap = None;
        }
        for c in text.chars() {
            match c {
                '\r' | '\n' => self.split_line(),
                c => self.insert_char(c),
            }
        }
    }

    // ---- insert mode ----

    fn start_insert(&mut self, edit_started: bool) {
        if !edit_started {
            self.begin_edit();
        }
        self.mode = Mode::Insert;
    }

    fn insert_char(&mut self, c: char) {
        let line = Rc::make_mut(&mut self.buf.lines[self.cy]);
        line.insert(self.cx.min(line.len()), c);
        self.cx += 1;
    }

    fn split_line(&mut self) {
        let x = self.cx.min(self.len(self.cy));
        let line = Rc::make_mut(&mut self.buf.lines[self.cy]);
        let rest: Vec<char> = line.split_off(x);
        self.buf.lines.insert(self.cy + 1, Rc::new(rest));
        self.cy += 1;
        self.cx = 0;
    }

    fn insert_key(&mut self, k: &Key) {
        match k {
            Key::Esc => {
                self.mode = Mode::Normal;
                self.cx = self.cx.saturating_sub(1);
                self.clamp();
            }
            Key::Char(c) => self.insert_char(*c),
            Key::Tab => self.insert_char('\t'),
            Key::Enter => self.split_line(),
            Key::Backspace | Key::Ctrl('h') => {
                if self.cx > 0 {
                    let line = Rc::make_mut(&mut self.buf.lines[self.cy]);
                    line.remove(self.cx - 1);
                    self.cx -= 1;
                } else if self.cy > 0 {
                    let cur = self.buf.lines.remove(self.cy);
                    self.cy -= 1;
                    self.cx = self.len(self.cy);
                    Rc::make_mut(&mut self.buf.lines[self.cy]).extend(cur.iter());
                }
            }
            Key::Left => self.cx = self.cx.saturating_sub(1),
            Key::Right => self.cx = (self.cx + 1).min(self.len(self.cy)),
            Key::Up => {
                self.cy = self.cy.saturating_sub(1);
                self.clamp();
            }
            Key::Down => {
                self.cy = (self.cy + 1).min(self.last_line());
                self.clamp();
            }
            Key::Home => self.cx = 0,
            Key::End => self.cx = self.len(self.cy),
            _ => {}
        }
        self.want_x = self.cx;
    }

    // ---- motions ----

    /// Moves one position forward through the text, crossing line ends. None at the end.
    fn fwd(&self, (y, x): (usize, usize)) -> Option<(usize, usize)> {
        if x + 1 < self.len(y) {
            Some((y, x + 1))
        } else if y < self.last_line() {
            Some((y + 1, 0))
        } else {
            None
        }
    }

    fn back(&self, (y, x): (usize, usize)) -> Option<(usize, usize)> {
        if x > 0 {
            Some((y, x - 1))
        } else if y > 0 {
            Some((y - 1, self.len(y - 1).saturating_sub(1)))
        } else {
            None
        }
    }

    /// The class at a position; an empty line counts as its own word.
    fn cls(&self, p: (usize, usize)) -> u8 {
        match self.char_at(p.0, p.1) {
            Some(c) => class(c),
            None => 3,
        }
    }

    fn word_start_fwd(&self, from: (usize, usize)) -> (usize, usize) {
        let start = self.cls(from);
        let mut p = from;
        // Leave the current word.
        if start == 1 || start == 2 {
            loop {
                match self.fwd(p) {
                    Some(n) if n.0 == p.0 && self.cls(n) == start => p = n,
                    Some(n) => {
                        p = n;
                        break;
                    }
                    None => return (p.0, self.len(p.0)),
                }
            }
        } else {
            match self.fwd(p) {
                Some(n) => p = n,
                None => return (p.0, self.len(p.0)),
            }
        }
        // Skip blanks; an empty line stops.
        loop {
            match self.cls(p) {
                0 => match self.fwd(p) {
                    Some(n) => p = n,
                    None => return (p.0, self.len(p.0)),
                },
                _ => return p,
            }
        }
    }

    /// The last character of the word under the cursor.
    fn word_end_here(&self, from: (usize, usize)) -> (usize, usize) {
        let c = self.cls(from);
        let mut p = from;
        while let Some(n) = self.fwd(p) {
            if n.0 != p.0 || self.cls(n) != c {
                break;
            }
            p = n;
        }
        p
    }

    fn word_end_fwd(&self, from: (usize, usize)) -> (usize, usize) {
        let Some(mut p) = self.fwd(from) else {
            return from;
        };
        while matches!(self.cls(p), 0 | 3) {
            match self.fwd(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = self.cls(p);
        while let Some(n) = self.fwd(p) {
            if n.0 != p.0 || self.cls(n) != c {
                break;
            }
            p = n;
        }
        p
    }

    fn word_start_back(&self, from: (usize, usize)) -> (usize, usize) {
        let Some(mut p) = self.back(from) else {
            return from;
        };
        loop {
            match self.cls(p) {
                0 => match self.back(p) {
                    Some(n) => p = n,
                    None => return p,
                },
                3 if p != from => return p,
                3 => match self.back(p) {
                    Some(n) => p = n,
                    None => return p,
                },
                _ => break,
            }
        }
        let c = self.cls(p);
        while let Some(n) = self.back(p) {
            if n.0 != p.0 || self.cls(n) != c {
                break;
            }
            p = n;
        }
        p
    }

    fn first_non_blank(&self, y: usize) -> usize {
        self.buf.lines[y]
            .iter()
            .position(|c| !c.is_whitespace())
            .unwrap_or(0)
    }

    /// Where a motion key goes, and how an operator treats it. None when the key is no motion.
    fn motion(
        &mut self,
        k: &Key,
        n: usize,
        for_op: Option<char>,
    ) -> Option<((usize, usize), Kind, bool)> {
        let (y, x) = (self.cy, self.cx);
        let last = self.last_line();
        let mut keep_col = false;
        let r = match k {
            Key::Char('h') | Key::Left | Key::Backspace => {
                ((y, x.saturating_sub(n)), Kind::Exclusive)
            }
            Key::Char('l') | Key::Right | Key::Char(' ') => {
                let max = if for_op.is_some() {
                    self.len(y)
                } else {
                    self.len(y).saturating_sub(1)
                };
                ((y, (x + n).min(max)), Kind::Exclusive)
            }
            Key::Char('j') | Key::Down => {
                keep_col = true;
                ((y + n).min(last), x).pipe(|p| (p, Kind::Linewise))
            }
            Key::Char('k') | Key::Up => {
                keep_col = true;
                ((y.saturating_sub(n), x), Kind::Linewise)
            }
            Key::Ctrl('d') => {
                keep_col = true;
                (((y + self.page / 2 * n).min(last), x), Kind::Linewise)
            }
            Key::Ctrl('u') => {
                keep_col = true;
                ((y.saturating_sub(self.page / 2 * n), x), Kind::Linewise)
            }
            Key::Char('0') | Key::Home => ((y, 0), Kind::Exclusive),
            Key::Char('^') => ((y, self.first_non_blank(y)), Kind::Exclusive),
            Key::Char('$') | Key::End => {
                let ty = (y + n - 1).min(last);
                ((ty, self.len(ty).saturating_sub(1)), Kind::Inclusive)
            }
            Key::Char('w') => {
                let mut p = (y, x);
                for i in 0..n {
                    let next = self.word_start_fwd(p);
                    if next == p {
                        break;
                    }
                    // An operator stops at the end of the line the last word is on.
                    if for_op.is_some() && i == n - 1 && next.0 > p.0 {
                        p = (p.0, self.len(p.0));
                        break;
                    }
                    p = next;
                }
                if for_op.is_none() && p.1 >= self.len(p.0) && self.len(p.0) > 0 {
                    p.1 = self.len(p.0) - 1;
                }
                (p, Kind::Exclusive)
            }
            Key::Char('e') => {
                let mut p = (y, x);
                for _ in 0..n {
                    let next = self.word_end_fwd(p);
                    if next == p {
                        break;
                    }
                    p = next;
                }
                (p, Kind::Inclusive)
            }
            Key::Char('b') => {
                let mut p = (y, x);
                for _ in 0..n {
                    let next = self.word_start_back(p);
                    if next == p {
                        break;
                    }
                    p = next;
                }
                (p, Kind::Exclusive)
            }
            Key::Char('G') => {
                let ty = self
                    .count_given
                    .map(|c| c.saturating_sub(1).min(last))
                    .unwrap_or(last);
                ((ty, self.first_non_blank(ty)), Kind::Linewise)
            }
            _ => return None,
        };
        Some((r.0, r.1, keep_col))
    }

    // ---- normal and visual mode ----

    fn normal_key(&mut self, k: &Key, reg: &mut Register) -> Outcome {
        if let Key::Char(c @ '0'..='9') = k
            && (*c != '0' || self.count.is_some())
        {
            let d = *c as usize - '0' as usize;
            self.count =
                Some((self.count.unwrap_or(0).saturating_mul(10).saturating_add(d)).min(MAX_COUNT));
            return Outcome::None;
        }
        if *k == Key::Esc {
            self.count = None;
            self.op = None;
            self.op_count = None;
            self.pending_g = false;
            if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                self.mode = Mode::Normal;
                self.clamp();
            }
            return Outcome::None;
        }
        // `gg` and `<n>G`.
        if self.pending_g {
            self.pending_g = false;
            if *k == Key::Char('g') {
                let target = self
                    .count
                    .take()
                    .map(|c| c.saturating_sub(1).min(self.last_line()))
                    .unwrap_or(0);
                let to = (target, self.first_non_blank(target));
                return self.apply_motion(to, Kind::Linewise, false, reg);
            }
            self.op = None;
            return Outcome::None;
        }
        if *k == Key::Char('g') {
            self.pending_g = true;
            return Outcome::None;
        }
        let given = self.count.is_some() || self.op_count.is_some();
        let n = (self.count.take().unwrap_or(1) * self.op_count.take().unwrap_or(1)).min(MAX_COUNT);
        self.count_given = given.then_some(n);
        if let Some(op) = self.op {
            // Doubled operator: dd, cc, yy.
            if *k == Key::Char(op) {
                self.op = None;
                let end = (self.cy + n - 1).min(self.last_line());
                return self.operate(op, (self.cy, 0), (end, 0), Kind::Linewise, reg);
            }
            // `cw` on a word changes to the end of that word (with a count, of the nth word),
            // like `ce` but never past the word under the cursor; on a blank it acts like `dw`.
            if op == 'c' && *k == Key::Char('w') && self.cls((self.cy, self.cx)) != 0 {
                self.op = None;
                let mut p = self.word_end_here((self.cy, self.cx));
                for _ in 1..n {
                    let next = self.word_end_fwd(p);
                    if next == p {
                        break;
                    }
                    p = next;
                }
                return self.operate(op, (self.cy, self.cx), p, Kind::Inclusive, reg);
            }
            if let Some((to, kind, _)) = self.motion(k, n, Some(op)) {
                self.op = None;
                return self.operate(op, (self.cy, self.cx), to, kind, reg);
            }
            self.op = None;
            return Outcome::None;
        }
        if let Some((to, kind, keep_col)) = self.motion(k, n, None) {
            return self.apply_motion(to, kind, keep_col, reg);
        }
        let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine);
        match k {
            Key::Char(op @ ('d' | 'c' | 'y')) if visual => {
                let (s, e, line) = self.selection().unwrap();
                let kind = if line {
                    Kind::Linewise
                } else {
                    Kind::Inclusive
                };
                self.mode = Mode::Normal;
                self.cy = s.0;
                self.cx = s.1;
                self.operate(*op, s, e, kind, reg)
            }
            Key::Char('x') if visual => self.normal_key(&Key::Char('d'), reg),
            Key::Char(op @ ('d' | 'c' | 'y')) => {
                self.op = Some(*op);
                self.op_count = self.count_given;
                Outcome::None
            }
            Key::Char('v') => {
                self.toggle_visual(Mode::Visual);
                Outcome::None
            }
            Key::Char('V') => {
                self.toggle_visual(Mode::VisualLine);
                Outcome::None
            }
            _ if visual => Outcome::None,
            Key::Char('i') => {
                self.start_insert(false);
                Outcome::None
            }
            Key::Char('a') => {
                self.start_insert(false);
                self.cx = (self.cx + 1).min(self.len(self.cy));
                Outcome::None
            }
            Key::Char('I') => {
                self.start_insert(false);
                self.cx = self.first_non_blank(self.cy);
                Outcome::None
            }
            Key::Char('A') => {
                self.start_insert(false);
                self.cx = self.len(self.cy);
                Outcome::None
            }
            Key::Char('o') => {
                self.start_insert(false);
                self.buf.lines.insert(self.cy + 1, Rc::new(vec![]));
                self.cy += 1;
                self.cx = 0;
                Outcome::None
            }
            Key::Char('O') => {
                self.start_insert(false);
                self.buf.lines.insert(self.cy, Rc::new(vec![]));
                self.cx = 0;
                Outcome::None
            }
            Key::Char('x') | Key::Delete => {
                if self.len(self.cy) == 0 {
                    return Outcome::None;
                }
                let end = (self.cx + n).min(self.len(self.cy));
                self.operate(
                    'd',
                    (self.cy, self.cx),
                    (self.cy, end),
                    Kind::Exclusive,
                    reg,
                )
            }
            Key::Char('D') => {
                let (to, _, _) = self.motion(&Key::Char('$'), n, Some('d')).unwrap();
                self.operate('d', (self.cy, self.cx), to, Kind::Inclusive, reg)
            }
            Key::Char('C') => {
                let (to, _, _) = self.motion(&Key::Char('$'), n, Some('c')).unwrap();
                self.operate('c', (self.cy, self.cx), to, Kind::Inclusive, reg)
            }
            Key::Char('J') => {
                self.join(n.max(2));
                Outcome::None
            }
            Key::Char('p') => {
                self.put(reg, true, n);
                Outcome::None
            }
            Key::Char('P') => {
                self.put(reg, false, n);
                Outcome::None
            }
            Key::Char('u') => {
                for _ in 0..n {
                    let Some(s) = self.undo.pop() else { break };
                    let cur = self.snapshot();
                    self.redo.push(cur);
                    self.restore(s);
                }
                Outcome::None
            }
            Key::Ctrl('r') => {
                for _ in 0..n {
                    let Some(s) = self.redo.pop() else { break };
                    let cur = self.snapshot();
                    self.undo.push(cur);
                    self.restore(s);
                }
                Outcome::None
            }
            Key::Char(':') => {
                self.cmdline = Some((':', String::new()));
                Outcome::None
            }
            Key::Char('/') => {
                self.cmdline = Some(('/', String::new()));
                Outcome::None
            }
            Key::Char('n') => self.find(true),
            Key::Char('N') => self.find(false),
            _ => Outcome::None,
        }
    }

    fn toggle_visual(&mut self, m: Mode) {
        if self.mode == m {
            self.mode = Mode::Normal;
        } else {
            if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                self.anchor = (self.cy, self.cx);
            }
            self.mode = m;
        }
    }

    fn apply_motion(
        &mut self,
        to: (usize, usize),
        kind: Kind,
        keep_col: bool,
        reg: &mut Register,
    ) -> Outcome {
        if let Some(op) = self.op.take() {
            return self.operate(op, (self.cy, self.cx), to, kind, reg);
        }
        self.cy = to.0;
        if keep_col {
            self.cx = self.want_x;
        } else {
            self.cx = to.1;
        }
        self.clamp();
        if !keep_col {
            self.want_x = self.cx;
        }
        Outcome::None
    }

    /// Applies an operator from `a` to `b`.
    fn operate(
        &mut self,
        op: char,
        a: (usize, usize),
        b: (usize, usize),
        kind: Kind,
        reg: &mut Register,
    ) -> Outcome {
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        if kind == Kind::Linewise {
            let lines: Vec<Vec<char>> = self.buf.lines[s.0..=e.0]
                .iter()
                .map(|l| l.to_vec())
                .collect();
            *reg = Register {
                text: lines,
                linewise: true,
            };
            match op {
                'y' => {
                    self.cy = s.0;
                    self.clamp();
                }
                'd' => {
                    self.begin_edit();
                    self.buf.lines.drain(s.0..=e.0);
                    if self.buf.lines.is_empty() {
                        self.buf.lines.push(Rc::new(vec![]));
                    }
                    self.cy = s.0.min(self.last_line());
                    self.cx = self.first_non_blank(self.cy);
                }
                _ => {
                    self.begin_edit();
                    self.buf.lines.drain(s.0 + 1..=e.0);
                    self.buf.lines[s.0] = Rc::new(vec![]);
                    self.cy = s.0;
                    self.cx = 0;
                    self.start_insert(true);
                }
            }
            return Outcome::None;
        }
        // Characterwise: end exclusive after this.
        let mut end = e;
        if kind == Kind::Inclusive {
            end.1 = (end.1 + 1).min(self.len(end.0));
        }
        let text = self.extract(s, end);
        if text.iter().all(|l| l.is_empty()) && text.len() == 1 && op != 'c' {
            return Outcome::None;
        }
        *reg = Register {
            text,
            linewise: false,
        };
        match op {
            'y' => {
                self.cy = s.0;
                self.cx = s.1;
                self.clamp();
            }
            _ => {
                self.begin_edit();
                self.remove(s, end);
                self.cy = s.0;
                self.cx = s.1;
                if op == 'c' {
                    self.start_insert(true);
                } else {
                    self.clamp();
                }
            }
        }
        self.want_x = self.cx;
        Outcome::None
    }

    fn extract(&self, s: (usize, usize), e: (usize, usize)) -> Vec<Vec<char>> {
        if s.0 == e.0 {
            let l = &self.buf.lines[s.0];
            return vec![l[s.1.min(l.len())..e.1.min(l.len())].to_vec()];
        }
        let mut out = vec![self.buf.lines[s.0][s.1.min(self.len(s.0))..].to_vec()];
        for y in s.0 + 1..e.0 {
            out.push(self.buf.lines[y].to_vec());
        }
        out.push(self.buf.lines[e.0][..e.1.min(self.len(e.0))].to_vec());
        out
    }

    fn remove(&mut self, s: (usize, usize), e: (usize, usize)) {
        let tail: Vec<char> = self.buf.lines[e.0][e.1.min(self.len(e.0))..].to_vec();
        let head = Rc::make_mut(&mut self.buf.lines[s.0]);
        head.truncate(s.1.min(head.len()));
        head.extend(tail);
        if e.0 > s.0 {
            self.buf.lines.drain(s.0 + 1..=e.0);
        }
    }

    fn put(&mut self, reg: &Register, after: bool, n: usize) {
        if reg.text.is_empty() {
            return;
        }
        self.begin_edit();
        if reg.linewise {
            let at = if after { self.cy + 1 } else { self.cy };
            let mut lines = vec![];
            for _ in 0..n {
                lines.extend(reg.text.iter().map(|l| Rc::new(l.clone())));
            }
            self.buf.lines.splice(at..at, lines);
            self.cy = at;
            self.cx = self.first_non_blank(at);
            return;
        }
        let x = if after && self.len(self.cy) > 0 {
            self.cx + 1
        } else {
            self.cx
        };
        let mut text: Vec<Vec<char>> = vec![];
        for _ in 0..n {
            for (i, l) in reg.text.iter().enumerate() {
                if i == 0 && !text.is_empty() {
                    text.last_mut().unwrap().extend(l.iter());
                } else {
                    text.push(l.clone());
                }
            }
        }
        let line = Rc::make_mut(&mut self.buf.lines[self.cy]);
        let tail: Vec<char> = line.split_off(x.min(line.len()));
        if text.len() == 1 {
            line.extend(text[0].iter());
            let end = line.len();
            line.extend(tail);
            self.cx = end.saturating_sub(1);
        } else {
            line.extend(text[0].iter());
            let mut rest: Vec<Line> = text[1..].iter().map(|l| Rc::new(l.clone())).collect();
            Rc::make_mut(rest.last_mut().unwrap()).extend(tail);
            let at = self.cy + 1;
            self.buf.lines.splice(at..at, rest);
            self.cx = x;
        }
        self.clamp();
    }

    fn join(&mut self, n: usize) {
        if self.cy >= self.last_line() {
            return;
        }
        self.begin_edit();
        for _ in 1..n {
            if self.cy >= self.last_line() {
                break;
            }
            let next = self.buf.lines.remove(self.cy + 1);
            let trimmed: Vec<char> = next
                .iter()
                .copied()
                .skip_while(|c| c.is_whitespace())
                .collect();
            let line = Rc::make_mut(&mut self.buf.lines[self.cy]);
            while line.last().is_some_and(|c| c.is_whitespace()) {
                line.pop();
            }
            let join_at = line.len();
            if !trimmed.is_empty() && !line.is_empty() {
                line.push(' ');
            }
            line.extend(trimmed);
            self.cx = join_at;
        }
        self.clamp();
    }

    fn find(&mut self, forward: bool) -> Outcome {
        let Some(needle) = self.search.clone() else {
            return Outcome::None;
        };
        let pat: Vec<char> = needle.chars().collect();
        let total = self.buf.lines.len();
        let matches_at =
            |l: &[char], x: usize| l.len() >= x + pat.len() && l[x..x + pat.len()] == pat[..];
        // Walk lines from the cursor, wrapping around once.
        for step in 0..=total {
            let y = if forward {
                (self.cy + step) % total
            } else {
                (self.cy + total * 2 - step) % total
            };
            let l = &self.buf.lines[y];
            let xs: Vec<usize> = (0..l.len()).filter(|&x| matches_at(l, x)).collect();
            let hit = if forward {
                xs.into_iter().find(|&x| {
                    step > 0 && step < total || x > self.cx || (step == total && x <= self.cx)
                })
            } else {
                xs.into_iter().rev().find(|&x| {
                    step > 0 && step < total || x < self.cx || (step == total && x >= self.cx)
                })
            };
            if let Some(x) = hit {
                self.cy = y;
                self.cx = x;
                self.want_x = x;
                return Outcome::None;
            }
        }
        Outcome::Message(format!("not found: {needle}"))
    }

    fn run_cmdline(&mut self, kind: char, text: &str) -> Outcome {
        if kind == '/' {
            if text.is_empty() {
                return Outcome::None;
            }
            self.search = Some(text.to_string());
            return self.find(true);
        }
        match text {
            "w" => Outcome::Write { force: false },
            "w!" => Outcome::Write { force: true },
            "q" => Outcome::Quit { force: false },
            "q!" => Outcome::Quit { force: true },
            "wq" | "x" => Outcome::WriteQuit,
            "e!" => Outcome::Reload,
            t if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) => {
                let n: usize = t.parse().unwrap_or(1);
                self.cy = n.saturating_sub(1).min(self.last_line());
                self.cx = self.first_non_blank(self.cy);
                self.want_x = self.cx;
                Outcome::None
            }
            t => Outcome::Message(format!("not an editor command: {t}")),
        }
    }
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

#[cfg(test)]
mod tests;
