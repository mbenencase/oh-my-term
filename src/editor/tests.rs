use super::*;

fn ed(text: &str) -> Editor {
    Editor::new(TextBuf::from_bytes(text.as_bytes()).unwrap())
}

/// Types keys the way they are written in Vim docs: `<esc>`, `<cr>`, `<bs>`, `<c-r>`, `<c-d>`.
fn keys(e: &mut Editor, reg: &mut Register, s: &str) -> Outcome {
    let mut out = Outcome::None;
    let mut rest = s;
    while !rest.is_empty() {
        let (k, n) = if let Some(r) = rest.strip_prefix('<') {
            let end = r.find('>').unwrap();
            let k = match &r[..end] {
                "esc" => Key::Esc,
                "cr" => Key::Enter,
                "bs" => Key::Backspace,
                "tab" => Key::Tab,
                "c-r" => Key::Ctrl('r'),
                "c-d" => Key::Ctrl('d'),
                "c-u" => Key::Ctrl('u'),
                "up" => Key::Up,
                other => panic!("unknown key {other}"),
            };
            (k, end + 2)
        } else {
            let c = rest.chars().next().unwrap();
            (Key::Char(c), c.len_utf8())
        };
        out = e.key(&k, reg);
        rest = &rest[n..];
    }
    out
}

fn run(text: &str, input: &str) -> Editor {
    let mut e = ed(text);
    keys(&mut e, &mut Register::default(), input);
    e
}

fn at(e: &Editor) -> (usize, usize) {
    (e.cy, e.cx)
}

#[test]
fn modes_and_esc() {
    let mut e = ed("abc");
    let mut r = Register::default();
    assert_eq!(e.mode.label(), "NORMAL");
    keys(&mut e, &mut r, "v");
    assert_eq!(e.mode.label(), "VISUAL");
    keys(&mut e, &mut r, "V");
    assert_eq!(e.mode.label(), "V-LINE");
    keys(&mut e, &mut r, "<esc>i");
    assert_eq!(e.mode.label(), "INSERT");
    keys(&mut e, &mut r, "<esc>3d<esc>x");
    assert_eq!(e.text(), "bc", "esc dropped the count and the operator");
}

#[test]
fn motions_from_the_criteria() {
    assert_eq!(at(&run("ab", "lll")), (0, 1), "l stops at the end");
    let long = format!("{}\nshort\n{}", "x".repeat(40), "y".repeat(40));
    let mut e = ed(&long);
    let mut r = Register::default();
    keys(&mut e, &mut r, "30l");
    assert_eq!(at(&e), (0, 30));
    keys(&mut e, &mut r, "j");
    assert_eq!(at(&e), (1, 4), "column 5 counting from 1");
    keys(&mut e, &mut r, "j");
    assert_eq!(at(&e), (2, 30));
    assert_eq!(at(&run("one two\nthree four", "3w")), (1, 6));
    assert_eq!(at(&run("éa", "l")), (0, 1));
    assert_eq!(at(&run("a\nb\nc", "5G")), (2, 0));
    assert_eq!(at(&run("a\nb\nc", "G")), (2, 0));
    assert_eq!(at(&run("a\nb\nc", "Ggg")), (0, 0));
    assert_eq!(at(&run("a\nb\nc", "2gg")), (1, 0));
    assert_eq!(at(&run("  foo bar", "$^")), (0, 2));
    assert_eq!(at(&run("  foo bar", "$0")), (0, 0));
    assert_eq!(at(&run("foo.bar baz", "e")), (0, 2));
    assert_eq!(at(&run("foo.bar baz", "ee")), (0, 3));
    assert_eq!(at(&run("foo bar\nbaz", "Gb")), (0, 4));
    assert_eq!(
        at(&run("foo\n\nbar", "w")),
        (1, 0),
        "an empty line is a word"
    );
    let many: String = (0..100).map(|i| format!("{i}\n")).collect();
    let mut e = ed(&many);
    e.page = 20;
    keys(&mut e, &mut r, "<c-d>");
    assert_eq!(e.cy, 10);
    keys(&mut e, &mut r, "<c-u><c-u>");
    assert_eq!(e.cy, 0);
}

#[test]
fn insert_places() {
    assert_eq!(run("abc", "ix<esc>").text(), "xabc");
    assert_eq!(
        run("abc", "$ax<esc>").text(),
        "abcx",
        "a at the end appends"
    );
    assert_eq!(run("  abc", "$Ix<esc>").text(), "  xabc");
    assert_eq!(run("abc", "Ax<esc>").text(), "abcx");
    assert_eq!(
        run("a\nb", "jox<esc>").text(),
        "a\nb\nx",
        "o on the last line"
    );
    assert_eq!(run("a\nb", "jOx<esc>").text(), "a\nx\nb");
    assert_eq!(
        run("ab\ncd", "ji<bs><esc>").text(),
        "abcd",
        "backspace at column 0 joins"
    );
    assert_eq!(run("ab", "a<cr><tab>x<esc>").text(), "a\n\txb");
    assert_eq!(run("ab\ncd", "jA<up>X<esc>").text(), "abX\ncd");
    let e = run("abc", "$a<esc>");
    assert_eq!(at(&e), (0, 2), "esc steps back one");
}

#[test]
fn operators_from_the_criteria() {
    assert_eq!(
        run("foo bar\nbaz", "wdw").text(),
        "foo \nbaz",
        "dw keeps the line break"
    );
    assert_eq!(run("a\nb\nc", "j3dd").text(), "a");
    assert_eq!(run("only", "dd").text(), "");
    assert_eq!(run("only", "dd").buf.lines.len(), 1);
    assert_eq!(run("a\nb", "yyp").text(), "a\na\nb");
    assert_eq!(run("foo bar", "ywp").text(), "ffoo oo bar");
    assert_eq!(run("abc", "ihello<esc>u").text(), "abc");
    assert_eq!(run("abc", "u").text(), "abc");
    assert!(!run("abc", "uQZ").modified());
    assert_eq!(run("foo bar baz", "d2w").text(), "baz");
    assert_eq!(run("foo bar baz", "2dw").text(), "baz");
    assert_eq!(run("foo bar", "cwX<esc>").text(), "X bar");
    assert_eq!(
        run("ab cd", "lcwX<esc>").text(),
        "aX cd",
        "cw on a word's last letter"
    );
    assert_eq!(run("ab cd ef", "c2wX<esc>").text(), "X ef");
    assert_eq!(
        run("ab  cd", "lllcwX<esc>").text(),
        "ab Xcd",
        "cw on a blank, like dw"
    );
    assert_eq!(run("foo bar", "wD").text(), "foo ");
    assert_eq!(run("foo bar", "wCx<esc>").text(), "foo x");
    assert_eq!(run("abc", "2x").text(), "c");
    assert_eq!(run("a\n  b\nc", "J").text(), "a b\nc");
    assert_eq!(run("a\nb\nc", "3J").text(), "a b c");
    assert_eq!(run("a\nb", "yyjP").text(), "a\na\nb");
    assert_eq!(run("a\nb", "ddu<c-r>").text(), "b");
    assert_eq!(run("a\nb\nc", "dj").text(), "c");
    assert_eq!(run("a\nb\nc", "Gdk").text(), "a");
    assert_eq!(run("a\nb\nc", "dG").text(), "");
    assert_eq!(run("a\nb\nc", "Gdgg").text(), "");
    assert_eq!(run("foo bar", "$d0").text(), "r");
    assert_eq!(run("foo bar", "d$").text(), "");
    assert_eq!(run("foo bar", "de").text(), " bar");
    assert_eq!(run("foo bar", "$db").text(), "foo r");
    assert_eq!(run("abc", "dl").text(), "bc");
    assert_eq!(run("abc", "$dh").text(), "ac");
    assert_eq!(run("a\nb", "ccx<esc>").text(), "x\nb");
    let mut e = ed("abc\ndef");
    let mut r = Register::default();
    keys(&mut e, &mut r, "yy");
    let mut other = ed("x");
    keys(&mut other, &mut r, "p");
    assert_eq!(other.text(), "x\nabc", "the register is shared");
}

#[test]
fn visual() {
    assert_eq!(run("abcdef", "lvld").text(), "adef");
    assert_eq!(run("a\nb\nc", "Vjd").text(), "c");
    assert_eq!(run("a\nb\nc", "jVky").mode, Mode::Normal);
    let e = run("abcdef", "lvlcX<esc>");
    assert_eq!(e.text(), "aXdef");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(run("abcdef", "lvlc").mode, Mode::Insert);
    assert_eq!(run("ab\ncd", "lvjd").text(), "a");
}

#[test]
fn search() {
    let mut e = ed("foo\nbar foo\nFoo");
    let mut r = Register::default();
    keys(&mut e, &mut r, "/foo<cr>");
    assert_eq!(at(&e), (1, 4));
    keys(&mut e, &mut r, "n");
    assert_eq!(at(&e), (0, 0), "wraps; case-sensitive");
    keys(&mut e, &mut r, "N");
    assert_eq!(at(&e), (1, 4));
    let out = keys(&mut e, &mut r, "/zzz<cr>");
    assert_eq!(out, Outcome::Message("not found: zzz".into()));
    assert_eq!(at(&e), (1, 4));
}

#[test]
fn commands() {
    let mut e = ed("a\nb\nc");
    let mut r = Register::default();
    assert_eq!(
        keys(&mut e, &mut r, ":w<cr>"),
        Outcome::Write { force: false }
    );
    assert_eq!(
        keys(&mut e, &mut r, ":w!<cr>"),
        Outcome::Write { force: true }
    );
    assert_eq!(
        keys(&mut e, &mut r, ":q<cr>"),
        Outcome::Quit { force: false }
    );
    assert_eq!(
        keys(&mut e, &mut r, ":q!<cr>"),
        Outcome::Quit { force: true }
    );
    assert_eq!(keys(&mut e, &mut r, ":wq<cr>"), Outcome::WriteQuit);
    assert_eq!(keys(&mut e, &mut r, ":x<cr>"), Outcome::WriteQuit);
    assert_eq!(keys(&mut e, &mut r, ":e!<cr>"), Outcome::Reload);
    keys(&mut e, &mut r, ":3<cr>");
    assert_eq!(e.cy, 2);
    assert_eq!(
        keys(&mut e, &mut r, ":wat<cr>"),
        Outcome::Message("not an editor command: wat".into())
    );
    assert_eq!(e.text(), "a\nb\nc");
    keys(&mut e, &mut r, ":ab<bs><esc>");
    assert!(e.cmdline.is_none());
}

#[test]
fn huge_counts_return_at_once() {
    let start = std::time::Instant::now();
    for keys_typed in [
        "99999999999999999999w",
        "99999999999999999999b",
        "99999999999999999999e",
        "x99999999999999999999u",
        "99999999999999999999<c-r>",
        "yy99999p",
        "99999999999999999999dd",
        "99999999999999999999G",
    ] {
        let e = run("one two\nthree four\nfive", keys_typed);
        assert!(e.buf.lines.len() <= 3 * (MAX_COUNT + 1), "{keys_typed}");
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn modified_and_saved() {
    let mut e = ed("a");
    let mut r = Register::default();
    keys(&mut e, &mut r, "x");
    assert!(e.modified());
    keys(&mut e, &mut r, "u");
    assert!(!e.modified(), "undo back to the saved text");
    keys(&mut e, &mut r, "x");
    e.mark_saved();
    assert!(!e.modified());
    keys(&mut e, &mut r, "u");
    assert!(e.modified());
}
