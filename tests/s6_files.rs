//! S6: the file tree and the file view. Criteria 44-50.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;

fn status(omt: &Omt) -> String {
    omt.row(omt.rows as usize - 1)
}

fn tab_bar(omt: &Omt) -> String {
    omt.row(0)
}

/// The rows of the Files box, trimmed of borders and markers.
fn tree(omt: &Omt) -> Vec<String> {
    let text = omt.text();
    let mut rows = vec![];
    let mut inside = false;
    for line in text.lines() {
        let side: String = line.chars().take(30).collect();
        if side.contains("Files") && side.contains('┌') {
            inside = true;
            continue;
        }
        if inside {
            if side.contains('└') {
                break;
            }
            let t = side.trim_matches(|c: char| c == '│' || c.is_whitespace());
            let t = t.trim_start_matches(['▸', '▾']).trim();
            if !t.is_empty() {
                rows.push(t.to_string());
            }
        }
    }
    rows
}

fn wait_tree(omt: &Omt, secs: f64, what: &str, f: impl Fn(&[String]) -> bool) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let t = tree(omt);
        if f(&t) {
            return t;
        }
        if Instant::now() > deadline {
            panic!(
                "timed out waiting for {what}; tree {t:?}; screen:\n{}",
                omt.text()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn fixture(root: &Path) {
    std::fs::write(root.join("Zed.txt"), "zed\n").unwrap();
    std::fs::write(root.join("alpha.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(root.join(".env"), "").unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir(root.join("target")).unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
}

fn start_in(env: &Env) -> Omt {
    let omt = Omt::start(env);
    omt.ready();
    omt
}

fn j(omt: &mut Omt, n: usize) {
    for _ in 0..n {
        omt.keys(&[b"j"]);
    }
}

#[test]
fn c44_order_and_ignored_entries() {
    let env = Env::new();
    fixture(&env.work());
    let mut omt = start_in(&env);
    omt.prefix("e");
    let t = wait_tree(&omt, 3.0, "the tree", |t| !t.is_empty());
    assert_eq!(t, ["src/", ".env", ".gitignore", "alpha.txt", "Zed.txt"]);
    omt.keys(&[b"I"]);
    let t = wait_tree(&omt, 3.0, "ignored entries", |t| t.len() > 5);
    assert_eq!(
        t,
        [
            ".git/",
            "src/",
            "target/",
            ".env",
            ".gitignore",
            "alpha.txt",
            "Zed.txt"
        ]
    );
    omt.keys(&[b"I"]);
    wait_tree(&omt, 3.0, "ignored hidden again", |t| t.len() == 5);
}

#[test]
fn c45_moving_opening_and_closing() {
    let env = Env::new();
    let w = env.work();
    fixture(&w);
    std::fs::create_dir(w.join("empty")).unwrap();
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| {
        t.first().map(String::as_str) == Some("empty/")
    });
    // empty/ -> (empty)
    omt.keys(&[b"l"]);
    wait_tree(&omt, 3.0, "(empty)", |t| {
        t.get(1).map(String::as_str) == Some("(empty)")
    });
    omt.keys(&[b"h"]);
    wait_tree(&omt, 3.0, "closed", |t| {
        t.get(1).map(String::as_str) == Some("src/")
    });
    // src/ opens with enter; h on its file moves to src/, h again closes it.
    j(&mut omt, 1);
    omt.keys(&[b"\r"]);
    wait_tree(&omt, 3.0, "src open", |t| {
        t.get(2).map(String::as_str) == Some("main.rs")
    });
    j(&mut omt, 1);
    omt.keys(&[b"h", b"h"]);
    wait_tree(&omt, 3.0, "src closed", |t| {
        t.get(2).map(String::as_str) == Some(".env")
    });
    // Selection is on src/ (row 1): alpha.txt is 3 rows down.
    j(&mut omt, 3);
    omt.keys(&[b"\r"]);
    omt.wait_until(3, "alpha.txt tab", |_| tab_bar(&omt).contains("alpha.txt"));
    omt.wait_for("1 one", 3);
    assert!(status(&omt).contains("NORMAL"), "{}", status(&omt));
    // Focus is on the file: j moves its cursor, not the tree.
    // Back in the tree, enter on the same file shows its tab instead of a second one.
    omt.prefix("e");
    omt.keys(&[b"\r"]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        tab_bar(&omt).matches("alpha.txt").count(),
        1,
        "{}",
        tab_bar(&omt)
    );
    assert!(!tab_bar(&omt).contains(" 3 "), "{}", tab_bar(&omt));
    // esc returns focus to the tab.
    omt.prefix("e");
    omt.keys(&[b"\x1b"]);
    std::thread::sleep(Duration::from_millis(100));
    omt.keys(&[b"x"]);
    omt.wait_until(3, "x deleted in the file", |_| {
        tab_bar(&omt).contains("alpha.txt [+]")
    });
}

#[test]
fn c45_unreadable_directory() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let w = env.work();
    std::fs::create_dir(w.join("locked")).unwrap();
    std::fs::set_permissions(w.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(w.join("locked")).is_ok() {
        std::fs::set_permissions(w.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
        return; // running as root: nothing is unreadable
    }
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| !t.is_empty());
    omt.keys(&[b"l"]);
    let t = wait_tree(&omt, 3.0, "denied", |t| t.len() > 1);
    std::fs::set_permissions(w.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(t[1], "(permission denied)");
}

#[test]
fn c46_tree_follows_the_disk() {
    let env = Env::new();
    let w = env.work();
    fixture(&w);
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 5);
    omt.keys(&[b"l"]);
    wait_tree(&omt, 3.0, "src open", |t| {
        t.contains(&"main.rs".to_string())
    });
    std::fs::write(w.join("new.txt"), "").unwrap();
    std::fs::write(w.join("src/lib.rs"), "").unwrap();
    wait_tree(&omt, 2.2, "new files", |t| {
        t.contains(&"new.txt".to_string()) && t.contains(&"lib.rs".to_string())
    });
    std::fs::rename(w.join("Zed.txt"), w.join("Yak.txt")).unwrap();
    std::fs::remove_file(w.join("src/lib.rs")).unwrap();
    wait_tree(&omt, 2.2, "rename and delete", |t| {
        t.contains(&"Yak.txt".to_string())
            && !t.contains(&"Zed.txt".to_string())
            && !t.contains(&"lib.rs".to_string())
    });
}

#[test]
fn c47_highlighted_with_line_numbers() {
    let env = Env::new();
    let w = env.work();
    let long = format!("{}END", "x".repeat(200));
    std::fs::write(w.join("main.rs"), format!("fn main() {{}}\n{long}\n")).unwrap();
    std::fs::write(w.join("notes"), "just words\n").unwrap();
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 2);
    omt.keys(&[b"\r"]);
    let t = omt.wait_for("fn main()", 3);
    assert!(t.contains("  1 fn main() {}"), "{t}");
    assert!(status(&omt).contains("NORMAL"));
    // `fn` in another colour than `main`.
    let buf = omt.buffer();
    let (row, line) = t
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("fn main"))
        .unwrap();
    let byte = line.find("fn main").unwrap();
    let col = line[..byte].chars().count() as u16;
    let fn_fg = buf[(col, row as u16)].fg;
    let main_fg = buf[(col + 3, row as u16)].fg;
    assert_ne!(fn_fg, main_fg);
    // The long line is cut at the edge and scrolls with the cursor.
    assert!(!t.contains("END"));
    omt.keys(&[b"j", b"$"]);
    omt.wait_for("xEND", 3);
    // A name with no syntax: plain text, no error.
    omt.prefix("e");
    j(&mut omt, 1);
    omt.keys(&[b"\r"]);
    omt.wait_for("1 just words", 3);
}

#[test]
fn c48_binary_large_and_empty() {
    let env = Env::new();
    let w = env.work();
    std::fs::write(w.join("a.bin"), b"a\0b").unwrap();
    std::fs::File::create(w.join("b.big"))
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    std::fs::write(w.join("c.txt"), b"").unwrap();
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 3);
    omt.keys(&[b"\r"]);
    omt.wait_for("binary file - 3 bytes - not shown", 3);
    omt.keys(&[b"x", b"i", b"q"]);
    assert!(!tab_bar(&omt).contains("[+]"));
    omt.prefix("e");
    j(&mut omt, 1);
    omt.keys(&[b"\r"]);
    omt.wait_for("file too large to open - 10.0 MiB (limit 10 MiB)", 3);
    omt.prefix("e");
    j(&mut omt, 1);
    omt.keys(&[b"\r"]);
    omt.wait_until(3, "c.txt tab", |_| tab_bar(&omt).contains("c.txt"));
    let t = omt.wait_for("  1", 3);
    assert!(!t.contains("  2"), "{t}");
}

#[test]
fn c49_follows_the_file_on_disk() {
    let env = Env::new();
    let w = env.work();
    std::fs::write(w.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 1);
    omt.keys(&[b"\r"]);
    omt.wait_for("3 three", 3);
    omt.keys(&[b"G"]);
    std::fs::write(w.join("a.txt"), "one\nTWO\n").unwrap();
    let start = Instant::now();
    omt.wait_for("2 TWO", 3);
    assert!(
        start.elapsed() < Duration::from_millis(2200),
        "{:?}",
        start.elapsed()
    );
    assert!(!omt.text().contains("three"));
    // The cursor is on the last line: `x` deletes there.
    omt.keys(&[b"x"]);
    omt.wait_for("2 WO", 3);
    omt.keys(&[b"u"]);
    omt.wait_for("2 TWO", 3);
    std::fs::remove_file(w.join("a.txt")).unwrap();
    omt.wait_until(3, "deleted note", |_| {
        status(&omt).contains("file deleted on disk")
    });
    assert!(omt.text().contains("2 TWO"));
}

#[test]
fn c50_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let w = env.work();
    let p = w.join("secret.txt");
    std::fs::write(&p, "x").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&p).is_ok() {
        return; // root
    }
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 1);
    omt.keys(&[b"\r"]);
    let want = format!("cannot open {}: Permission denied", p.display());
    omt.wait_until(3, "the error", |_| status(&omt).contains(&want));
    assert!(!tab_bar(&omt).contains("secret.txt"));
}

/// One file is held by one tab even across workspaces, so two buffers can never overwrite each
/// other's saves or recovery file.
#[test]
fn c45_a_file_open_in_another_workspace_is_shown_there() {
    let env = Env::new();
    std::fs::write(env.work().join("a.txt"), "base\n").unwrap();
    let mut omt = start_in(&env);
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 1);
    omt.keys(&[b"\r"]);
    omt.wait_until(3, "a.txt tab", |_| tab_bar(&omt).contains("a.txt"));
    // A second workspace on the same directory, named "two".
    omt.prefix("w");
    omt.keys(&[b"n"]);
    omt.wait_for("Workspace directory:", 3);
    omt.keys(&[b"\r"]);
    omt.wait_for("Workspace name:", 3);
    omt.keys(&[b"\x15"]);
    omt.send(b"two");
    omt.keys(&[b"\r"]);
    omt.wait_until(3, "workspace two", |_| status(&omt).ends_with(" two"));
    omt.wait_until(3, "its shell", |_| !tab_bar(&omt).contains("a.txt"));
    omt.prefix("e");
    wait_tree(&omt, 3.0, "the tree", |t| t.len() == 1);
    omt.keys(&[b"\r"]);
    omt.wait_until(3, "back in work", |_| status(&omt).ends_with(" work"));
    assert_eq!(
        tab_bar(&omt).matches("a.txt").count(),
        1,
        "{}",
        tab_bar(&omt)
    );
    omt.prefix("w");
    std::thread::sleep(Duration::from_millis(200));
    let t = omt.text();
    assert!(t.contains("work (2)") && t.contains("two (1)"), "{t}");
}
