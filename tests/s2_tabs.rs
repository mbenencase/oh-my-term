//! S2: tabs. Criteria 11-22.

mod common;

use std::time::{Duration, Instant};

use common::*;

fn tabbar(omt: &Omt) -> String {
    omt.row(0)
}

fn status(omt: &Omt) -> String {
    omt.row(omt.rows as usize - 1)
}

#[test]
fn c11_c13_open_switch_and_wrap() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("export T=one");
    omt.prefix("c");
    omt.wait_for(" 2 bash", 5);
    omt.ready();
    omt.prefix("c");
    omt.wait_for(" 3 bash", 5);
    omt.ready();
    omt.line("echo tab3-$T.");
    omt.wait_for("tab3-.", 5);
    omt.prefix("n"); // wraps to 1
    omt.line("echo here-$T.");
    omt.wait_for("here-one.", 5);
    omt.prefix("p"); // wraps to 3
    omt.wait_for("tab3-.", 5);
    omt.prefix("1");
    omt.wait_for("here-one.", 5);
    omt.prefix("7");
    omt.wait_until(3, "no tab 7", |_| status(&omt).starts_with("no tab 7"));
}

#[test]
fn c12_titles_follow_the_foreground_process() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.wait_until(3, "bash title", |_| tabbar(&omt).contains(" 1 bash"));
    omt.line("sleep 5");
    omt.wait_until(3, "sleep title", |_| tabbar(&omt).contains(" 1 sleep"));
}

#[test]
fn c14_c16_c17_closing_tabs() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("export T=first");
    omt.prefix("c");
    omt.ready();
    omt.prefix("c");
    omt.ready();
    omt.prefix("2");
    omt.prefix("x"); // idle: closes without asking, shows the left one
    omt.line("echo now-$T.");
    omt.wait_for("now-first.", 5);
    assert!(!tabbar(&omt).contains(" 3 "), "{}", tabbar(&omt));
    // A shell that exits closes its tab.
    omt.prefix("2");
    omt.line("exit");
    omt.wait_until(5, "tab closed", |_| !tabbar(&omt).contains(" 2 "));
    // The last tab: the workspace stays, with the hint.
    omt.prefix("x");
    omt.wait_for(
        "No tabs - ctrl+b c shell · ctrl+b a Claude · ctrl+b e files",
        5,
    );
    omt.prefix("c");
    omt.ready();
}

#[test]
fn c15_running_work_asks_first() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("sleep 100");
    std::thread::sleep(Duration::from_millis(300));
    omt.prefix("x");
    omt.wait_for("Close tab? sleep is still running (y/n)", 5);
    omt.send(b"n");
    omt.wait_gone("Close tab?", 3);
    assert!(tabbar(&omt).contains(" 1 "));
    omt.send(b"\x03");
    // A background job at the prompt still asks.
    omt.line("sleep 99 &");
    std::thread::sleep(Duration::from_millis(300));
    omt.prefix("x");
    omt.wait_for("Close tab? sleep is still running (y/n)", 5);
    omt.send(b"y");
    omt.wait_for("No tabs", 5);
    // A stopped job asks too.
    omt.prefix("c");
    omt.ready();
    omt.line("sleep 98");
    std::thread::sleep(Duration::from_millis(300));
    omt.send(b"\x1a");
    std::thread::sleep(Duration::from_millis(300));
    omt.prefix("x");
    omt.wait_for("Close tab? sleep is still running (y/n)", 5);
}

#[test]
fn c18_quit_counts_running_work_everywhere() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("sleep 100");
    omt.prefix("c");
    omt.ready();
    omt.line("sleep 101 &");
    std::thread::sleep(Duration::from_millis(400));
    omt.prefix("q");
    omt.wait_for("Quit? 2 running, 0 unsaved (y/n)", 5);
    omt.send(b"x");
    omt.wait_gone("Quit?", 3);
    omt.prefix("q");
    omt.wait_for("Quit?", 5);
    omt.send(b"y");
    assert_eq!(omt.wait_exit(5), 0);
}

#[test]
fn c19_scrollback_mode() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("seq 1 500");
    omt.wait_for("500", 5);
    omt.prefix("[");
    omt.wait_until(3, "scroll status", |_| status(&omt).starts_with("scroll "));
    omt.send(b"g");
    omt.wait_until(3, "oldest line", |t| t.lines().any(|l| l.trim() == "1"));
    // Keys do not reach the shell while scrolling.
    omt.send(b"q");
    omt.wait_gone("scroll ", 3);
    omt.line("echo back");
    omt.wait_for("back", 5);
    omt.prefix("[");
    omt.send(b"k");
    omt.send(b"echo leak\r");
    std::thread::sleep(Duration::from_millis(300));
    omt.send(b"\x1b");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!omt.text().contains("leak\n"), "{}", omt.text());
}

#[test]
#[ignore = "budget test: run with --release -- --ignored"]
fn c20_flood_drains_and_keys_stay_live() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.prefix("c");
    omt.ready();
    omt.line("clear; echo TAB-TWO-MARK");
    omt.wait_for("TAB-TWO-MARK", 5);
    omt.prefix("1");
    omt.wait_gone("TAB-TWO-MARK", 5);
    // 75 MB of random bytes is 100 MB of base64 text.
    omt.line("head -c 75000000 /dev/urandom | base64 -w 200; echo FLOOD-DONE-$((1+1))");
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(1000));
    assert!(
        !omt.text().lines().any(|l| l.trim() == "FLOOD-DONE-2"),
        "the flood ended before the key was sent"
    );
    let k = Instant::now();
    omt.send(b"\x02n");
    omt.wait_for("TAB-TWO-MARK", 2);
    let latency = k.elapsed();
    let back = Instant::now();
    omt.prefix("1");
    omt.wait_until(30, "flood end", |t| {
        t.lines().any(|l| l.trim() == "FLOOD-DONE-2")
    });
    let took = start.elapsed();
    eprintln!(
        "latency {latency:?} took {took:?} after switch back {:?}",
        back.elapsed()
    );
    assert!(
        latency < Duration::from_millis(100),
        "key answered after {latency:?}"
    );
    assert!(took < Duration::from_secs(5), "flood took {took:?}");
}

#[test]
fn c21_unknown_keys_and_help() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.prefix("z");
    omt.wait_until(3, "unknown key", |_| {
        status(&omt).starts_with("unknown key: ctrl+b z")
    });
    omt.prefix("?");
    omt.wait_for("new Claude session", 3);
    omt.send(b"j");
    omt.wait_gone("new Claude session", 3);
    omt.send(b"\x02\x1b");
    std::thread::sleep(Duration::from_millis(200));
    omt.line("echo fine");
    omt.wait_for("fine", 3);
    assert!(
        !omt.text().contains("jecho"),
        "help's key leaked:\n{}",
        omt.text()
    );
}

#[test]
fn c22_a_question_swallows_typing() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("sleep 100");
    std::thread::sleep(Duration::from_millis(300));
    omt.prefix("x");
    omt.wait_for("Close tab?", 3);
    omt.send(b"touch leaked\r");
    std::thread::sleep(Duration::from_millis(300));
    omt.send(b"\x03");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!env.work().join("leaked").exists());
}
