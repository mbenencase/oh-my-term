//! S8: keys and mouse as the visible tab asked. Criteria 62-63.

mod common;

use std::time::{Duration, Instant};

use common::*;
use oh_my_term::hostmodes::ChildModes;

fn wait_host(omt: &Omt, what: &str, f: impl Fn(ChildModes) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f(omt.host_modes()) {
        if Instant::now() > deadline {
            panic!(
                "timed out waiting for host {what}: {:?}; screen:\n{}",
                omt.host_modes(),
                omt.text()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// ctrl+b as the kitty keyboard protocol sends it.
fn kitty_prefix(omt: &mut Omt, key: &str) {
    omt.send(b"\x1b[98;5u");
    std::thread::sleep(Duration::from_millis(40));
    omt.send(key.as_bytes());
    std::thread::sleep(Duration::from_millis(80));
}

#[test]
fn c62_keyboard_flags_follow_the_visible_tab() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    wait_host(&omt, "mouse on", |m| {
        m.mouse == 1000 && m.sgr && m.kitty == 0
    });
    omt.line("printf '\\e[>1u'; cat -v");
    wait_host(&omt, "kitty flags 1", |m| m.kitty == 1);
    omt.send(b"\x1b[13;2u");
    omt.send(b"\r");
    omt.wait_for("^[[13;2u", 3);
    kitty_prefix(&mut omt, "c");
    omt.wait_until(3, "tab 2", |_| omt.row(0).contains(" 2 "));
    wait_host(&omt, "plain keys", |m| m.kitty == 0);
    kitty_prefix(&mut omt, "1");
    wait_host(&omt, "kitty flags 1 again", |m| m.kitty == 1);
    // The program turns them off.
    omt.send(b"\x03");
    omt.line("printf '\\e[<u'");
    wait_host(&omt, "plain keys", |m| m.kitty == 0);
    omt.prefix("q");
    omt.wait_exit(5);
    assert_eq!(omt.host_modes(), ChildModes::default(), "host given back");
}

#[test]
fn c63_mouse_goes_to_a_program_that_asked() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("printf '\\e[?1000h\\e[?1006h'; cat -v");
    std::thread::sleep(Duration::from_millis(300));
    // Row 5, column 10 on the host; the tab bar takes row 1, so the program sees row 4.
    omt.send(b"\x1b[<0;10;5M");
    omt.send(b"\r");
    omt.wait_for("^[[<0;10;4M", 3);
    // Over the tab bar: nothing.
    omt.send(b"\x1b[<0;10;1Mz\r");
    omt.wait_for("z", 3);
    let t = omt.text();
    assert!(!t.contains(";10;1M") && !t.contains(";10;0M"), "{t}");
    omt.send(b"\x03");
    omt.line("printf '\\e[?1002h'");
    wait_host(&omt, "drag reports", |m| m.mouse == 1002);
    omt.line("printf '\\e[?1002l\\e[?1000l'");
    wait_host(&omt, "clicks only", |m| m.mouse == 1000);
}

#[test]
fn c63_wheel_scrolls_a_program_that_did_not_ask() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("seq 1 300; echo SEQ-$((1+1))");
    omt.wait_for("SEQ-2", 5);
    let before = omt.text();
    omt.send(b"\x1b[<64;10;5M");
    let status = |omt: &Omt| omt.row(omt.rows as usize - 1);
    omt.wait_until(3, "scroll mode", |_| status(&omt).contains("scroll "));
    omt.send(b"\x1b[<65;10;5M");
    omt.wait_until(3, "back at the bottom", |_| {
        !status(&omt).contains("scroll ")
    });
    std::thread::sleep(Duration::from_millis(200));
    // No key reached the shell: its line is as it was.
    assert_eq!(omt.text(), before);
}
