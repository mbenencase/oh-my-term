//! Which keyboard and mouse modes the host terminal is put in for the visible tab, and how a
//! host mouse event is passed on to the tab's program.
//!
//! The host always reports clicks and the wheel (1000) in SGR encoding (1006), so that the wheel
//! can scroll a tab whose program asked for no mouse. Drag (1002) and motion (1003) reports and
//! the kitty keyboard flags follow what the visible program asked for.

use ratatui::layout::Rect;

/// What a tab's program asked for, as its screen recorded it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChildModes {
    /// Kitty keyboard protocol flags.
    pub kitty: u8,
    /// 0 (none), 1000 (clicks), 1002 (drag) or 1003 (any motion).
    pub mouse: u16,
    pub sgr: bool,
    pub utf8: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostModes {
    pub kitty: u8,
    /// 1000, 1002 or 1003.
    pub mouse: u16,
}

impl Default for HostModes {
    fn default() -> Self {
        HostModes {
            kitty: 0,
            mouse: 1000,
        }
    }
}

/// Turned on when `omt` starts, off when it leaves.
pub const ENTER: &[u8] = b"\x1b[?1000h\x1b[?1006h";
pub const LEAVE: &[u8] = b"\x1b[=0;1u\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1006l";

/// The host modes for the visible tab; `None` when no shell or Claude program is visible.
pub fn wanted(child: Option<ChildModes>) -> HostModes {
    match child {
        Some(c) => HostModes {
            kitty: c.kitty,
            mouse: c.mouse.max(1000),
        },
        None => HostModes::default(),
    }
}

/// The bytes that move the host from `from` to `to`.
pub fn transition(from: HostModes, to: HostModes) -> Vec<u8> {
    let mut out = vec![];
    if from.kitty != to.kitty {
        out.extend(format!("\x1b[={};1u", to.kitty).bytes());
    }
    if from.mouse != to.mouse {
        // Terminals keep one mouse tracking mode: turning one off may leave none, so the
        // wanted one is always turned on again.
        if from.mouse > 1000 {
            out.extend(format!("\x1b[?{}l", from.mouse).bytes());
        }
        out.extend(format!("\x1b[?{}h", to.mouse).bytes());
    }
    out
}

/// A mouse event as the host reported it in SGR encoding, at 0-based host cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mouse {
    /// The SGR button value: low bits the button, +4 shift, +8 alt, +16 ctrl, +32 motion,
    /// +64 wheel.
    pub button: u16,
    pub x: u16,
    pub y: u16,
    pub press: bool,
}

impl Mouse {
    pub fn is_wheel(&self) -> bool {
        self.button & 64 != 0
    }

    /// For a wheel event: true when it rolls up.
    pub fn wheel_up(&self) -> bool {
        self.button & 3 == 0
    }

    fn is_motion(&self) -> bool {
        self.button & 32 != 0
    }
}

pub fn inside(area: Rect, x: u16, y: u16) -> bool {
    x >= area.x && x < area.x + area.width && y >= area.y && y < area.y + area.height
}

/// What the program gets for a host mouse event over its content `area`; None when it gets
/// nothing: it asked for no mouse, the event is outside, or it is motion it did not ask for.
pub fn encode(ev: &Mouse, area: Rect, child: ChildModes) -> Option<Vec<u8>> {
    if child.mouse == 0 || !inside(area, ev.x, ev.y) {
        return None;
    }
    if ev.is_motion() {
        let held = ev.button & 3 != 3;
        let wanted = child.mouse == 1003 || (child.mouse == 1002 && held);
        if !wanted {
            return None;
        }
    }
    let x = (ev.x - area.x) as u32 + 1;
    let y = (ev.y - area.y) as u32 + 1;
    if child.sgr {
        let end = if ev.press { 'M' } else { 'm' };
        return Some(format!("\x1b[<{};{x};{y}{end}", ev.button).into_bytes());
    }
    // X10-style: a release has no button number, the wheel has no release.
    if !ev.press && ev.is_wheel() {
        return None;
    }
    let cb = if ev.press {
        ev.button as u32
    } else {
        (ev.button as u32 & !3) | 3
    };
    let mut out = b"\x1b[M".to_vec();
    out.push((32 + cb) as u8);
    for v in [x, y] {
        let code = 32 + v;
        if child.utf8 {
            let c = char::from_u32(code)?;
            let mut b = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        } else if code <= 255 {
            out.push(code as u8);
        } else {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 31,
        y: 1,
        width: 69,
        height: 28,
    };

    fn click(x: u16, y: u16) -> Mouse {
        Mouse {
            button: 0,
            x,
            y,
            press: true,
        }
    }

    #[test]
    fn host_follows_the_visible_program() {
        let claude = ChildModes {
            kitty: 1,
            mouse: 1002,
            sgr: true,
            utf8: false,
        };
        let to = wanted(Some(claude));
        assert_eq!(
            to,
            HostModes {
                kitty: 1,
                mouse: 1002
            }
        );
        assert_eq!(
            transition(HostModes::default(), to),
            b"\x1b[=1;1u\x1b[?1002h"
        );
        let shell = wanted(Some(ChildModes::default()));
        assert_eq!(transition(to, shell), b"\x1b[=0;1u\x1b[?1002l\x1b[?1000h");
        assert_eq!(wanted(None), HostModes::default());
        assert!(transition(shell, shell).is_empty());
    }

    #[test]
    fn sgr_relative_to_the_content() {
        let c = ChildModes {
            mouse: 1000,
            sgr: true,
            ..Default::default()
        };
        assert_eq!(encode(&click(31, 1), AREA, c).unwrap(), b"\x1b[<0;1;1M");
        let up = Mouse {
            press: false,
            ..click(40, 5)
        };
        assert_eq!(encode(&up, AREA, c).unwrap(), b"\x1b[<0;10;5m");
        assert_eq!(encode(&click(30, 5), AREA, c), None, "over the sidebar");
        assert_eq!(encode(&click(40, 0), AREA, c), None, "over the tab bar");
        assert_eq!(
            encode(&click(40, 29), AREA, c),
            None,
            "over the status line"
        );
        assert_eq!(encode(&click(40, 5), AREA, ChildModes::default()), None);
    }

    #[test]
    fn x10_and_utf8() {
        let c = ChildModes {
            mouse: 1000,
            ..Default::default()
        };
        assert_eq!(
            encode(&click(31, 1), AREA, c).unwrap(),
            b"\x1b[M\x20\x21\x21"
        );
        let up = Mouse {
            press: false,
            ..click(31, 1)
        };
        assert_eq!(encode(&up, AREA, c).unwrap(), b"\x1b[M\x23\x21\x21");
        let area = Rect::new(0, 0, 400, 10);
        assert_eq!(encode(&click(300, 0), area, c), None, "too far for X10");
        let u = ChildModes { utf8: true, ..c };
        let got = encode(&click(300, 0), area, u).unwrap();
        assert_eq!(got, "\x1b[M\u{20}\u{14d}\u{21}".as_bytes());
    }

    #[test]
    fn motion_only_when_asked() {
        let drag = Mouse {
            button: 32,
            ..click(40, 5)
        };
        let hover = Mouse {
            button: 35,
            ..click(40, 5)
        };
        let sgr = |mouse| ChildModes {
            mouse,
            sgr: true,
            ..Default::default()
        };
        assert_eq!(encode(&drag, AREA, sgr(1000)), None);
        assert!(encode(&drag, AREA, sgr(1002)).is_some());
        assert_eq!(encode(&hover, AREA, sgr(1002)), None);
        assert!(encode(&hover, AREA, sgr(1003)).is_some());
    }
}
