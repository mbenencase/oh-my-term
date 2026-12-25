//! Syntax highlighting chosen by file name, computed lazily for the lines on screen. Parser
//! states are kept every `STEP` lines so a jump or an edit re-parses at most `STEP` lines
//! before the ones drawn.

use std::path::Path;
use std::sync::OnceLock;

use ratatui::style::Color;
use syntect::highlighting::{
    HighlightIterator, HighlightState, Highlighter as SynHighlighter, Theme, ThemeSet,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

use crate::buffer::Line;

const STEP: usize = 64;

fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    static T: OnceLock<Theme> = OnceLock::new();
    T.get_or_init(|| {
        let mut set = ThemeSet::load_defaults();
        set.themes.remove("base16-ocean.dark").unwrap_or_default()
    })
}

pub struct Highlighter {
    syntax: &'static SyntaxReference,
    /// State at the start of line `k * STEP`.
    checkpoints: Vec<(ParseState, HighlightState)>,
}

pub type Spans = Vec<(Color, String)>;

impl Highlighter {
    pub fn for_path(path: &Path, first_line: &str) -> Highlighter {
        let ss = syntaxes();
        let syntax = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(|e| ss.find_syntax_by_extension(e))
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| ss.find_syntax_by_extension(n))
            })
            .or_else(|| ss.find_syntax_by_first_line(first_line))
            .unwrap_or_else(|| ss.find_syntax_plain_text());
        Highlighter {
            syntax,
            checkpoints: vec![],
        }
    }

    pub fn is_plain(&self) -> bool {
        self.syntax.name == "Plain Text"
    }

    /// Forget what was parsed from `line` on.
    pub fn invalidate(&mut self, line: usize) {
        self.checkpoints.truncate(line / STEP + 1);
    }

    /// Coloured pieces of lines `start..end`.
    pub fn spans(&mut self, lines: &[Line], start: usize, end: usize) -> Vec<Spans> {
        let end = end.min(lines.len());
        if start >= end {
            return vec![];
        }
        let ss = syntaxes();
        let hl = SynHighlighter::new(theme());
        if self.checkpoints.is_empty() {
            self.checkpoints.push((
                ParseState::new(self.syntax),
                HighlightState::new(&hl, ScopeStack::new()),
            ));
        }
        let want = start / STEP;
        while self.checkpoints.len() <= want {
            let k = self.checkpoints.len() - 1;
            let (mut ps, mut hs) = self.checkpoints[k].clone();
            for line in &lines[k * STEP..((k + 1) * STEP).min(lines.len())] {
                let text = line_text(line);
                if let Ok(ops) = ps.parse_line(&text, ss) {
                    for _ in HighlightIterator::new(&mut hs, &ops, &text, &hl) {}
                }
            }
            self.checkpoints.push((ps, hs));
        }
        let (mut ps, mut hs) = self.checkpoints[want].clone();
        let mut out = vec![];
        for (i, line) in lines.iter().enumerate().take(end).skip(want * STEP) {
            let text = line_text(line);
            let ops = ps.parse_line(&text, ss).unwrap_or_default();
            let pieces: Spans = HighlightIterator::new(&mut hs, &ops, &text, &hl)
                .map(|(style, s)| {
                    let c = style.foreground;
                    (
                        Color::Rgb(c.r, c.g, c.b),
                        s.trim_end_matches('\n').to_string(),
                    )
                })
                .filter(|(_, s)| !s.is_empty())
                .collect();
            if (i + 1) % STEP == 0 && self.checkpoints.len() == (i + 1) / STEP {
                self.checkpoints.push((ps.clone(), hs.clone()));
            }
            if i >= start {
                out.push(pieces);
            }
        }
        out
    }
}

fn line_text(line: &Line) -> String {
    let mut s: String = line.iter().collect();
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn lines(src: &str) -> Vec<Line> {
        src.lines().map(|l| Rc::new(l.chars().collect())).collect()
    }

    #[test]
    fn rust_keywords_get_their_own_colour() {
        let src = lines("fn main() {}");
        let mut h = Highlighter::for_path(Path::new("main.rs"), "fn main() {}");
        let spans = &h.spans(&src, 0, 1)[0];
        let fn_color = spans.iter().find(|(_, s)| s == "fn").unwrap().0;
        let name_color = spans.iter().find(|(_, s)| s.contains("main")).unwrap().0;
        assert_ne!(fn_color, name_color);
    }

    #[test]
    fn unknown_names_are_plain() {
        let h = Highlighter::for_path(Path::new("notes"), "hello");
        assert!(h.is_plain());
    }

    #[test]
    fn far_lines_match_a_full_parse() {
        let mut src = String::new();
        for i in 0..300 {
            src.push_str(&format!("let x{i} = \"s\"; // c\n"));
        }
        let ls = lines(&src);
        let mut far = Highlighter::for_path(Path::new("a.rs"), "");
        let jumped = far.spans(&ls, 250, 252);
        let mut full = Highlighter::for_path(Path::new("a.rs"), "");
        let all = full.spans(&ls, 0, 300);
        assert_eq!(jumped[0], all[250]);
        far.invalidate(10);
        assert_eq!(far.spans(&ls, 250, 251)[0], all[250]);
    }
}
