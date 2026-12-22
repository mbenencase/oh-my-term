# Input, keys and host modes

## The prefix (AD-005)

Every omt command is `ctrl+b` followed by one key. No other key is ever taken from a tab's
program. `ctrl+b ctrl+b` sends a literal `ctrl+b` to the program, and `ctrl+b esc` cancels.

| Keys | Command |
| --- | --- |
| `c` / `a` / `x` | new shell / new Claude session / close tab (asks when work is running or unsaved) |
| `n` / `p` / `1`-`9` | next / previous / go to tab |
| `b` | show or hide the sidebar |
| `w` | workspaces list (j/k, enter switch, n new, x close) |
| `s` | Claude sessions list (enter jumps to the tab) |
| `e` | file tree (j/k, l/h, enter, I shows ignored entries, esc back) |
| `[` | scroll mode (j/k, ctrl+u/d, g/G, q) |
| `?` | help |
| `q` | quit (asks when anything is running or unsaved) |

The table lives in `keys.rs` (`command()` and `HELP`); a test checks that only the `Process`
focus ever produces bytes for a PTY.

## Parsing (`input.rs`)

- **Raw bytes are kept.** Every `KeyEvent` keeps the exact bytes it came from, so keys forwarded
  to a program arrive unchanged.
- **Kitty keys (`CSI code[:shifted];mods[:event] u`)** are decoded so omt understands them.
  `ctrl+b` arrives as `\x1b[98;5u`. Event type 3 becomes `Key::Release` for any final byte,
  including arrows: `CSI 1;1:3A`.
- **SGR mouse (`CSI < b;x;y M/m`)** becomes `InputEvent::Mouse` with 0-based cells.
- **Bracketed paste** becomes one `Paste` event, even when split across reads. It is wrapped in
  the paste markers again only if the program enabled bracketed paste itself.

## Host modes (`hostmodes.rs`, S8)

The host terminal is put in whatever the visible tab's program asked for. omt reads those modes
from the tab's `Screen::modes()`.

- **Kitty flags:** set on the host with `CSI = flags ; 1 u`, and back to 0 when that tab is hidden
  or omt leaves. WezTerm needs `enable_kitty_keyboard = true` for this to have any effect.
- **Mouse:** clicks and the wheel (`?1000h`, SGR `?1006h`) are always on. `?1002`/`?1003` (drag
  and motion) are on only while the program asks for them. Turning one tracking mode off
  re-enables the wanted one, because terminals keep a single tracking mode.
- **Mouse events** over the content area go to a program that asked for them, translated to its
  coordinates and its encoding (SGR, X10 or UTF-8). Events outside the content area are dropped.
  A program that asked for no mouse gets nothing; the wheel scrolls its scrollback (scroll mode)
  instead.
- **Releases:** `Router` remembers which keys' presses went to the program. A release is
  forwarded only for those, and never while the prefix is pending.

## Things that bit before

- A lone ESC must wait 25 ms before it is taken as Esc; ESC can begin an escape sequence.
- When a bash test sends multibyte characters, the locale must be UTF-8 (`LANG=C.UTF-8`).
