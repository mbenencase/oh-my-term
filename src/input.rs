//! Decodes the bytes the host terminal sends into keys and pastes, keeping each key's raw bytes
//! so that a key forwarded to a tab's process reaches it unchanged.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// A control character typed as ctrl+<letter>, lower-case letter.
    Ctrl(char),
    Alt(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Insert,
    /// A key let go, reported by the kitty keyboard protocol. Only a program that asked for it
    /// gets it.
    Release,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Key(KeyEvent),
    /// Text between bracketed-paste markers, markers removed.
    Paste(Vec<u8>),
    Mouse(crate::hostmodes::Mouse),
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

#[derive(Default)]
pub struct InputParser {
    buf: Vec<u8>,
    in_paste: bool,
    paste: Vec<u8>,
}

enum Step {
    Event(InputEvent, usize),
    StartPaste(usize),
    Incomplete,
}

impl InputParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when the buffer holds the start of a sequence that more bytes may complete,
    /// such as a lone ESC. The caller waits briefly, then calls `flush`.
    pub fn pending(&self) -> bool {
        !self.buf.is_empty() && !self.in_paste
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<InputEvent> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            if self.in_paste {
                if let Some(pos) = find(&self.buf, PASTE_END) {
                    self.paste.extend_from_slice(&self.buf[..pos]);
                    self.buf.drain(..pos + PASTE_END.len());
                    self.in_paste = false;
                    out.push(InputEvent::Paste(std::mem::take(&mut self.paste)));
                    continue;
                }
                // Keep a tail that could be the start of the end marker.
                let keep = PASTE_END.len() - 1;
                if self.buf.len() > keep {
                    let n = self.buf.len() - keep;
                    self.paste.extend_from_slice(&self.buf[..n]);
                    self.buf.drain(..n);
                }
                return out;
            }
            if self.buf.is_empty() {
                return out;
            }
            match decode(&self.buf) {
                Step::Event(ev, n) => {
                    self.buf.drain(..n);
                    out.push(ev);
                }
                Step::StartPaste(n) => {
                    self.buf.drain(..n);
                    self.in_paste = true;
                }
                Step::Incomplete => return out,
            }
        }
    }

    /// Called when no more bytes arrived after a pending sequence: whatever is buffered is
    /// decoded as typed - a lone ESC becomes the Esc key.
    pub fn flush(&mut self) -> Vec<InputEvent> {
        let mut out = Vec::new();
        while !self.buf.is_empty() && !self.in_paste {
            if self.buf[0] == 0x1b {
                out.push(key(Key::Esc, &[0x1b]));
                self.buf.drain(..1);
                let rest = std::mem::take(&mut self.buf);
                out.extend(self.feed(&rest));
            } else {
                // An incomplete UTF-8 sequence: pass the bytes on as they are.
                let raw = std::mem::take(&mut self.buf);
                out.push(key(Key::Other, &raw));
            }
        }
        out
    }
}

fn key(k: Key, raw: &[u8]) -> InputEvent {
    InputEvent::Key(KeyEvent {
        key: k,
        raw: raw.to_vec(),
    })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn decode(b: &[u8]) -> Step {
    let c = b[0];
    if c == 0x1b {
        if b.len() < 2 {
            return Step::Incomplete;
        }
        match b[1] {
            b'[' => decode_csi(b),
            b'O' => {
                if b.len() < 3 {
                    return Step::Incomplete;
                }
                let k = match b[2] {
                    b'A' => Key::Up,
                    b'B' => Key::Down,
                    b'C' => Key::Right,
                    b'D' => Key::Left,
                    b'H' => Key::Home,
                    b'F' => Key::End,
                    _ => Key::Other,
                };
                Step::Event(key(k, &b[..3]), 3)
            }
            0x1b => Step::Event(key(Key::Esc, &b[..1]), 1),
            _ => match decode_plain(&b[1..]) {
                Step::Event(InputEvent::Key(inner), n) => {
                    let k = match inner.key {
                        Key::Char(ch) => Key::Alt(ch),
                        _ => Key::Other,
                    };
                    Step::Event(key(k, &b[..n + 1]), n + 1)
                }
                Step::Incomplete => Step::Incomplete,
                _ => Step::Event(key(Key::Esc, &b[..1]), 1),
            },
        }
    } else {
        decode_plain(b)
    }
}

fn decode_csi(b: &[u8]) -> Step {
    // ESC [ params intermediates final(0x40..=0x7e)
    let mut i = 2;
    while i < b.len() {
        let x = b[i];
        if (0x40..=0x7e).contains(&x) {
            let raw = &b[..=i];
            let params = &b[2..i];
            if raw == PASTE_START {
                return Step::StartPaste(i + 1);
            }
            if params.first() == Some(&b'<') && (x == b'M' || x == b'm') {
                return match sgr_mouse(&params[1..], x == b'M') {
                    Some(m) => Step::Event(InputEvent::Mouse(m), i + 1),
                    None => Step::Event(key(Key::Other, raw), i + 1),
                };
            }
            if x == b'u' {
                return Step::Event(key(kitty_key(params), raw), i + 1);
            }
            // The kitty protocol reports a release of any key as event type 3 after the
            // modifiers: `CSI 1;1:3A`.
            let released = std::str::from_utf8(params)
                .ok()
                .and_then(|p| p.split(';').nth(1))
                .and_then(|m| m.split(':').nth(1))
                == Some("3");
            if released {
                return Step::Event(key(Key::Release, raw), i + 1);
            }
            let first: Option<u32> = std::str::from_utf8(params)
                .ok()
                .and_then(|p| p.split(';').next())
                .and_then(|p| p.parse().ok());
            let k = match x {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                b'Z' => Key::BackTab,
                b'~' => match first {
                    Some(1) | Some(7) => Key::Home,
                    Some(4) | Some(8) => Key::End,
                    Some(2) => Key::Insert,
                    Some(3) => Key::Delete,
                    Some(5) => Key::PageUp,
                    Some(6) => Key::PageDown,
                    _ => Key::Other,
                },
                _ => Key::Other,
            };
            return Step::Event(key(k, raw), i + 1);
        }
        if !(0x20..=0x3f).contains(&x) {
            // Not a valid CSI: treat the ESC alone as a key.
            return Step::Event(key(Key::Esc, &b[..1]), 1);
        }
        i += 1;
    }
    Step::Incomplete
}

fn sgr_mouse(params: &[u8], press: bool) -> Option<crate::hostmodes::Mouse> {
    let s = std::str::from_utf8(params).ok()?;
    let mut it = s.split(';').map(|p| p.parse::<u16>().ok());
    let (button, x, y) = (it.next()??, it.next()??, it.next()??);
    Some(crate::hostmodes::Mouse {
        button,
        x: x.saturating_sub(1),
        y: y.saturating_sub(1),
        press,
    })
}

/// A key in the kitty keyboard protocol: `CSI code[:shifted[:base]] ; mods[:event] ; text u`.
fn kitty_key(params: &[u8]) -> Key {
    let Ok(s) = std::str::from_utf8(params) else {
        return Key::Other;
    };
    let mut fields = s.split(';');
    let mut codes = fields.next().unwrap_or("").split(':');
    let Some(code) = codes.next().and_then(|c| c.parse::<u32>().ok()) else {
        return Key::Other;
    };
    let shifted = codes.next().and_then(|c| c.parse::<u32>().ok());
    let mut m = fields.next().unwrap_or("1").split(':');
    let mods = m
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1)
        .saturating_sub(1);
    if m.next() == Some("3") {
        return Key::Release;
    }
    let (shift, alt, ctrl) = (mods & 1 != 0, mods & 2 != 0, mods & 4 != 0);
    match code {
        27 => return Key::Esc,
        13 => return Key::Enter,
        9 if shift => return Key::BackTab,
        9 => return Key::Tab,
        127 => return Key::Backspace,
        _ => {}
    }
    let Some(base) = char::from_u32(code).filter(|c| !c.is_control() && code < 57344) else {
        return Key::Other;
    };
    if ctrl && !alt {
        return match base {
            'a'..='z' => Key::Ctrl(base),
            ' ' => Key::Ctrl(' '),
            _ => Key::Other,
        };
    }
    let c = if shift {
        shifted
            .and_then(char::from_u32)
            .unwrap_or_else(|| base.to_ascii_uppercase())
    } else {
        base
    };
    if alt { Key::Alt(c) } else { Key::Char(c) }
}

/// Which physical key a press or release is, so a release can be matched to its press.
pub fn key_id(raw: &[u8]) -> Option<String> {
    match raw {
        [0x1b, b'[', rest @ .., f] => {
            let params = std::str::from_utf8(rest).ok()?;
            let first = params.split(';').next().unwrap_or("");
            let first = first.split(':').next().unwrap_or("");
            if *f == b'u' {
                Some(format!("u{first}"))
            } else {
                let n = if first.is_empty() { "1" } else { first };
                Some(format!("{}{n}", *f as char))
            }
        }
        [0x1b, b'O', f] => Some(format!("{}1", *f as char)),
        [0x1b] => Some("u27".into()),
        [0x1b, rest @ ..] => key_id(rest),
        [c @ 0x01..=0x1a] if *c != b'\r' && *c != b'\t' => Some(format!("u{}", b'a' + c - 1)),
        _ => {
            let s = std::str::from_utf8(raw).ok()?;
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            let code = match c {
                '\r' => 13,
                '\x7f' => 127,
                c => c.to_lowercase().next().unwrap_or(c) as u32,
            };
            Some(format!("u{code}"))
        }
    }
}

fn decode_plain(b: &[u8]) -> Step {
    let c = b[0];
    let k = match c {
        b'\r' => Key::Enter,
        b'\t' => Key::Tab,
        0x7f => Key::Backspace,
        0x00 => Key::Ctrl(' '),
        0x01..=0x1a => Key::Ctrl((b'a' + c - 1) as char),
        0x1b..=0x1f => Key::Other,
        _ => {
            let len = match c {
                0x00..=0x7f => 1,
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => 1,
            };
            if b.len() < len {
                return Step::Incomplete;
            }
            return match std::str::from_utf8(&b[..len])
                .ok()
                .and_then(|s| s.chars().next())
            {
                Some(ch) => Step::Event(key(Key::Char(ch), &b[..len]), len),
                None => Step::Event(key(Key::Other, &b[..1]), 1),
            };
        }
    };
    Step::Event(key(k, &b[..1]), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kitty_keys() {
        let mut p = InputParser::new();
        let k = keys(&p.feed(b"\x1b[98;5u\x1b[13;2u\x1b[27u\x1b[97u\x1b[97;2u\x1b[97:65;2u\x1b[98;5:3u\x1b[120;3u\x1b[9;2u"));
        assert_eq!(
            k,
            [
                Key::Ctrl('b'),
                Key::Enter,
                Key::Esc,
                Key::Char('a'),
                Key::Char('A'),
                Key::Char('A'),
                Key::Release,
                Key::Alt('x'),
                Key::BackTab,
            ]
        );
        let evs = p.feed(b"\x1b[13;2u");
        assert!(matches!(&evs[0], InputEvent::Key(k) if k.raw == b"\x1b[13;2u"));
    }

    #[test]
    fn releases_match_their_press() {
        let mut p = InputParser::new();
        assert_eq!(
            keys(&p.feed(b"\x1b[1;1:3A\x1b[3;1:3~")),
            [Key::Release, Key::Release]
        );
        for (press, release) in [
            (&b"c"[..], &b"\x1b[99;1:3u"[..]),
            (b"C", b"\x1b[99:67;2:3u"),
            (b"\r", b"\x1b[13;1:3u"),
            (b"\x1b[A", b"\x1b[1;1:3A"),
            (b"\x1bOA", b"\x1b[1;1:3A"),
            (b"\x1b[3~", b"\x1b[3;1:3~"),
            (b"\x03", b"\x1b[99;5:3u"),
            (b"\x1b[13;2u", b"\x1b[13;2:3u"),
            ("é".as_bytes(), b"\x1b[233;1:3u"),
        ] {
            assert_eq!(key_id(press), key_id(release), "{press:?}");
            assert!(key_id(press).is_some());
        }
        assert_ne!(key_id(b"c"), key_id(b"\x1b[100;1:3u"));
    }

    #[test]
    fn sgr_mouse_events() {
        let mut p = InputParser::new();
        let evs = p.feed(b"\x1b[<0;10;5M\x1b[<64;1;1m");
        assert_eq!(
            evs,
            [
                InputEvent::Mouse(crate::hostmodes::Mouse {
                    button: 0,
                    x: 9,
                    y: 4,
                    press: true
                }),
                InputEvent::Mouse(crate::hostmodes::Mouse {
                    button: 64,
                    x: 0,
                    y: 0,
                    press: false
                }),
            ]
        );
    }

    fn keys(evs: &[InputEvent]) -> Vec<Key> {
        evs.iter()
            .filter_map(|e| match e {
                InputEvent::Key(k) => Some(k.key.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn plain_and_control_keys() {
        let mut p = InputParser::new();
        let ev = p.feed(b"a\x02\r\x7f\x03");
        assert_eq!(
            keys(&ev),
            vec![
                Key::Char('a'),
                Key::Ctrl('b'),
                Key::Enter,
                Key::Backspace,
                Key::Ctrl('c')
            ]
        );
    }

    #[test]
    fn raw_bytes_are_kept() {
        let mut p = InputParser::new();
        let ev = p.feed(b"\x1b[1;5A");
        assert_eq!(ev, vec![key(Key::Up, b"\x1b[1;5A")]);
    }

    #[test]
    fn utf8_split_across_reads() {
        let mut p = InputParser::new();
        let bytes = "é".as_bytes();
        assert!(p.feed(&bytes[..1]).is_empty());
        assert_eq!(keys(&p.feed(&bytes[1..])), vec![Key::Char('é')]);
    }

    #[test]
    fn lone_esc_waits_then_flushes() {
        let mut p = InputParser::new();
        assert!(p.feed(b"\x1b").is_empty());
        assert!(p.pending());
        assert_eq!(keys(&p.flush()), vec![Key::Esc]);
        assert!(!p.pending());
    }

    #[test]
    fn alt_and_arrows() {
        let mut p = InputParser::new();
        let ev = p.feed(b"\x1bx\x1b[D\x1bOA\x1b[3~");
        assert_eq!(
            keys(&ev),
            vec![Key::Alt('x'), Key::Left, Key::Up, Key::Delete]
        );
    }

    #[test]
    fn bracketed_paste_is_one_event_even_when_split() {
        let mut p = InputParser::new();
        let mut ev = p.feed(b"\x1b[200~ls\rpwd\r");
        ev.extend(p.feed(b"echo hi\r\x1b[20"));
        ev.extend(p.feed(b"1~x"));
        assert_eq!(
            ev,
            vec![
                InputEvent::Paste(b"ls\rpwd\recho hi\r".to_vec()),
                key(Key::Char('x'), b"x")
            ]
        );
    }
}
