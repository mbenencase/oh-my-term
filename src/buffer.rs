//! A file's text as lines, read and written back byte for byte: line endings (LF or CRLF) and
//! the presence of a final newline are kept as found.

use std::path::Path;
use std::rc::Rc;

use sha2::{Digest, Sha256};

pub const MAX_SIZE: u64 = 10 * 1024 * 1024;

pub type Line = Rc<Vec<char>>;

#[derive(Debug, Clone, PartialEq)]
pub struct TextBuf {
    pub lines: Vec<Line>,
    pub crlf: bool,
    pub final_newline: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Load {
    Text(TextBuf),
    Binary(u64),
    TooLarge(u64),
}

impl TextBuf {
    pub fn empty() -> Self {
        TextBuf {
            lines: vec![Rc::new(vec![])],
            crlf: false,
            final_newline: false,
        }
    }

    /// Text from bytes; None when the bytes are not UTF-8 or hold a NUL.
    pub fn from_bytes(bytes: &[u8]) -> Option<TextBuf> {
        if bytes.contains(&0) {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        if text.is_empty() {
            return Some(TextBuf::empty());
        }
        let mut pieces: Vec<&str> = text.split('\n').collect();
        let final_newline = text.ends_with('\n');
        if final_newline {
            pieces.pop();
        }
        let terminated = if final_newline {
            pieces.len()
        } else {
            pieces.len() - 1
        };
        let crlf = terminated > 0 && pieces[..terminated].iter().all(|l| l.ends_with('\r'));
        let lines = pieces
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let l = if crlf && i < terminated {
                    &l[..l.len() - 1]
                } else {
                    l
                };
                Rc::new(l.chars().collect())
            })
            .collect();
        Some(TextBuf {
            lines,
            crlf,
            final_newline,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut out = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            out.extend(l.iter());
            if i + 1 < self.lines.len() || self.final_newline {
                out.push_str(eol);
            }
        }
        out.into_bytes()
    }

    pub fn line_len(&self, i: usize) -> usize {
        self.lines.get(i).map_or(0, |l| l.len())
    }
}

pub fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Reads a file behind its guards: size first, then content.
pub fn load(path: &Path) -> std::io::Result<(Load, [u8; 32])> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_SIZE {
        return Ok((Load::TooLarge(meta.len()), [0; 32]));
    }
    let bytes = std::fs::read(path)?;
    let h = hash(&bytes);
    Ok(match TextBuf::from_bytes(&bytes) {
        Some(t) => (Load::Text(t), h),
        None => (Load::Binary(bytes.len() as u64), h),
    })
}

/// "1.2 MiB", "512 bytes".
pub fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(s: &[u8]) {
        let t = TextBuf::from_bytes(s).unwrap();
        assert_eq!(t.to_bytes(), s, "{:?}", String::from_utf8_lossy(s));
    }

    #[test]
    fn bytes_survive_unchanged() {
        for s in [
            &b""[..],
            b"a",
            b"a\n",
            b"a\nb",
            b"a\r\nb\r\n",
            b"a\r\nb",
            b"a\r\nb\n",
            b"\n\n",
            b"x\r",
            "é日本\n".as_bytes(),
        ] {
            round_trip(s);
        }
    }

    #[test]
    fn lines_and_endings() {
        let t = TextBuf::from_bytes(b"a\r\nbc\r\n").unwrap();
        assert!(t.crlf && t.final_newline);
        assert_eq!(t.lines.len(), 2);
        assert_eq!(t.line_len(1), 2);
        let e = TextBuf::from_bytes(b"").unwrap();
        assert_eq!(e.lines.len(), 1);
        assert_eq!(e.line_len(0), 0);
    }

    #[test]
    fn binary_is_refused() {
        assert!(TextBuf::from_bytes(b"a\0b").is_none());
        assert!(TextBuf::from_bytes(&[0xff, 0xfe]).is_none());
    }

    #[test]
    fn size_guard() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big");
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(MAX_SIZE + 1).unwrap();
        assert_eq!(load(&p).unwrap().0, Load::TooLarge(MAX_SIZE + 1));
        assert_eq!(human_size(MAX_SIZE + 1), "10.0 MiB");
        assert_eq!(human_size(12), "12 bytes");
    }
}
