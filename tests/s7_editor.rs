//! S7: editing with Vim-like commands. Criteria 51-61. The keys' rules are covered one by one in
//! `src/editor/tests.rs`; these drive the real binary.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use common::*;

fn status(omt: &Omt) -> String {
    omt.row(omt.rows as usize - 1)
}

fn tab_bar(omt: &Omt) -> String {
    omt.row(0)
}

fn wait_status(omt: &Omt, needle: &str) {
    omt.wait_until(3, &format!("status {needle:?}"), |_| {
        status(omt).contains(needle)
    });
}

/// Opens the `n`th entry (from 0) of the work directory's tree.
fn open(omt: &mut Omt, n: usize, name: &str) {
    omt.prefix("e");
    std::thread::sleep(Duration::from_millis(150));
    for _ in 0..n {
        omt.keys(&[b"j"]);
    }
    omt.keys(&[b"\r"]);
    omt.wait_until(3, name, |_| tab_bar(omt).contains(name));
}

fn esc(omt: &mut Omt) {
    omt.keys(&[b"\x1b"]);
}

fn cmd(omt: &mut Omt, c: &str) {
    omt.send(c.as_bytes());
    omt.keys(&[b"\r"]);
}

fn start(env: &Env) -> Omt {
    let omt = Omt::start(env);
    omt.ready();
    omt
}

#[test]
fn c51_modes_in_the_status_line() {
    let env = Env::new();
    std::fs::write(env.work().join("a.txt"), "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    wait_status(&omt, "NORMAL");
    omt.keys(&[b"i"]);
    wait_status(&omt, "INSERT");
    esc(&mut omt);
    wait_status(&omt, "NORMAL");
    omt.keys(&[b"v"]);
    wait_status(&omt, "VISUAL");
    omt.keys(&[b"V"]);
    wait_status(&omt, "V-LINE");
    esc(&mut omt);
    wait_status(&omt, "NORMAL");
}

#[test]
fn c52_c57_editing_and_saving() {
    let env = Env::new();
    let p = env.work().join("a.txt");
    std::fs::write(&p, "one\ntwo\nthree\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"/"]);
    cmd(&mut omt, "thr");
    omt.keys(&[b"d", b"d", b"g", b"g", b"P"]);
    omt.wait_for("1 three", 3);
    omt.keys(&[b"A"]);
    omt.send("!é".as_bytes());
    esc(&mut omt);
    omt.wait_for("1 three!é", 3);
    omt.wait_until(3, "[+]", |_| tab_bar(&omt).contains("a.txt [+]"));
    omt.keys(&[b"/"]);
    cmd(&mut omt, "zzz");
    wait_status(&omt, "not found: zzz");
    omt.keys(&[b":"]);
    cmd(&mut omt, "wat");
    wait_status(&omt, "not an editor command: wat");
    omt.keys(&[b":"]);
    cmd(&mut omt, "w");
    omt.wait_until(3, "saved", |_| !tab_bar(&omt).contains("[+]"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "three!é\none\ntwo\n");
    omt.keys(&[b":"]);
    cmd(&mut omt, "2");
    omt.keys(&[b"x", b"u", b"\x12"]);
    omt.wait_for("2 ne", 3);
}

#[test]
fn c58_bytes_kept_and_failed_writes() {
    let env = Env::new();
    let a = env.work().join("a.txt");
    let b = env.work().join("b.txt");
    std::fs::write(&a, b"a\r\nb").unwrap();
    std::fs::write(&b, b"keep\n").unwrap();
    std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o444)).unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b":"]);
    cmd(&mut omt, "w");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read(&a).unwrap(), b"a\r\nb");
    if std::fs::OpenOptions::new().write(true).open(&b).is_ok() {
        return; // root writes anything
    }
    open(&mut omt, 1, "b.txt");
    omt.keys(&[b"x", b":"]);
    cmd(&mut omt, "w");
    wait_status(
        &omt,
        &format!("cannot write {}: Permission denied", b.display()),
    );
    assert!(tab_bar(&omt).contains("b.txt [+]"));
    assert_eq!(std::fs::read(&b).unwrap(), b"keep\n");
}

#[test]
fn c59_changed_on_disk_while_edited() {
    let env = Env::new();
    let p = env.work().join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"x"]);
    omt.wait_for("1 bc", 3);
    // Same length, other text: the content is compared, not the time and size.
    std::fs::write(&p, "xyz\n").unwrap();
    wait_status(&omt, "file changed on disk");
    assert!(omt.text().contains("1 bc"), "not reloaded");
    omt.keys(&[b":"]);
    cmd(&mut omt, "w");
    wait_status(
        &omt,
        "file changed on disk - :w! to overwrite, :e! to reload",
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "xyz\n");
    omt.keys(&[b":"]);
    cmd(&mut omt, "w!");
    omt.wait_until(3, "saved", |_| !tab_bar(&omt).contains("[+]"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "bc\n");
    // :e! drops the edits.
    omt.keys(&[b"x"]);
    std::fs::write(&p, "new\n").unwrap();
    wait_status(&omt, "file changed on disk");
    omt.keys(&[b":"]);
    cmd(&mut omt, "e!");
    omt.wait_for("1 new", 3);
    assert!(!tab_bar(&omt).contains("[+]"));
}

#[test]
fn c60_quitting_with_unsaved_edits() {
    let env = Env::new();
    let p = env.work().join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"x", b":"]);
    cmd(&mut omt, "q");
    wait_status(&omt, "unsaved changes - :w to save, :q! to discard");
    omt.prefix("x");
    omt.wait_for("Discard unsaved changes to a.txt? (y/n)", 3);
    omt.keys(&[b"n"]);
    omt.wait_gone("Discard unsaved", 3);
    assert!(tab_bar(&omt).contains("a.txt"));
    omt.keys(&[b":"]);
    cmd(&mut omt, "q!");
    omt.wait_until(3, "tab closed", |_| !tab_bar(&omt).contains("a.txt"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "abc\n");
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"x", b":"]);
    cmd(&mut omt, "wq");
    omt.wait_until(3, "tab closed", |_| !tab_bar(&omt).contains("a.txt"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "bc\n");
}

fn recovery_files(env: &Env) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(env.state().join("oh-my-term/recovery"))
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn hangup(omt: &mut Omt) {
    unsafe { libc::kill(omt.pid(), libc::SIGHUP) };
    omt.wait_exit(5);
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn c61_recover_after_a_hangup() {
    let env = Env::new();
    let p = env.work().join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"A"]);
    omt.send(b"-edited");
    esc(&mut omt);
    omt.wait_for("abc-edited", 3);
    hangup(&mut omt);
    let files = recovery_files(&env);
    assert_eq!(files.len(), 1);
    assert_eq!(mode(&env.state().join("oh-my-term/recovery")), 0o700);
    assert_eq!(mode(&files[0]), 0o600);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "abc\n");

    let mut omt = Omt::start(&env);
    let t = omt.wait_for("Recover unsaved changes to a.txt from ", 5);
    assert!(t.contains("? (y/n)"), "{t}");
    omt.keys(&[b"y"]);
    omt.wait_for("1 abc-edited", 3);
    assert!(tab_bar(&omt).contains("a.txt [+]"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "abc\n");
    assert!(recovery_files(&env).is_empty());
    omt.keys(&[b":"]);
    cmd(&mut omt, "q!");
}

#[test]
fn c61_no_keeps_the_disk_text() {
    let env = Env::new();
    let p = env.work().join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "a.txt");
    omt.keys(&[b"x"]);
    omt.wait_for("1 bc", 3);
    hangup(&mut omt);
    let mut omt = Omt::start(&env);
    omt.wait_for("Recover unsaved changes to a.txt", 5);
    omt.keys(&[b"n"]);
    omt.wait_gone("Recover unsaved", 3);
    omt.wait_for("1 abc", 3);
    assert!(!tab_bar(&omt).contains("[+]"));
    assert!(recovery_files(&env).is_empty());
}

#[test]
fn c61_recovery_for_a_file_no_tab_holds() {
    let env = Env::new();
    let p = env.work().join("gone.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut omt = start(&env);
    open(&mut omt, 0, "gone.txt");
    omt.keys(&[b"x"]);
    omt.wait_for("1 bc", 3);
    hangup(&mut omt);
    // No layout brings the tab back, and the file is gone.
    std::fs::remove_file(env.state().join("oh-my-term/layout.json")).unwrap();
    std::fs::remove_file(&p).unwrap();
    let mut omt = Omt::start(&env);
    omt.wait_for("Recover unsaved changes to gone.txt from ", 5);
    assert!(tab_bar(&omt).contains("gone.txt"));
    omt.keys(&[b"y"]);
    omt.wait_for("1 bc", 3);
    omt.keys(&[b":"]);
    cmd(&mut omt, "w");
    omt.wait_until(3, "saved", |_| !tab_bar(&omt).contains("[+]"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "bc\n");
}
