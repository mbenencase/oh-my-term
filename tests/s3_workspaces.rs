//! S3: workspaces and the sidebar. Criteria 23-28.

mod common;

use std::time::Duration;

use common::*;

fn status(omt: &Omt) -> String {
    omt.row(omt.rows as usize - 1)
}

/// Creates a workspace through the sidebar: directory, then name.
fn new_workspace(omt: &mut Omt, dir: &str, name: Option<&str>) {
    omt.prefix("w");
    omt.send(b"n");
    omt.wait_for("Workspace directory:", 3);
    omt.send(b"\x15"); // ctrl+u clears the prefilled value
    omt.send(dir.as_bytes());
    omt.send(b"\r");
    omt.wait_for("Workspace name:", 3);
    if let Some(n) = name {
        omt.send(b"\x15");
        omt.send(n.as_bytes());
    }
    omt.send(b"\r");
    omt.wait_gone("Workspace name:", 3);
}

#[test]
fn c23_sidebar_toggles_and_lists() {
    let env = Env::new();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.prefix("b");
    let t = omt.wait_for("Workspaces", 3);
    assert!(t.contains("work (1)"), "{t}");
    assert!(
        t.contains("No Claude sessions - ctrl+b") && t.contains("a starts one"),
        "{t}"
    );
    assert!(t.contains("Files"), "{t}");
    omt.prefix("b");
    omt.wait_gone("Workspaces", 3);
}

#[test]
fn c24_c25_c26_create_and_switch_workspaces() {
    let env = Env::new();
    std::fs::create_dir_all(env.path("home/proj")).unwrap();
    std::fs::create_dir_all(env.path("home/proj/sub")).unwrap();
    let mut omt = Omt::start(&env);
    omt.ready();
    omt.line("export W=first");
    omt.line("(sleep 1; echo LATE-$((2+2))) &");

    // `~/proj` with the default name.
    new_workspace(&mut omt, "~/proj", None);
    omt.ready();
    omt.line("pwd");
    omt.wait_for(
        &format!(
            "{}/home/proj",
            env.root.path().canonicalize().unwrap().display()
        ),
        5,
    );
    assert!(status(&omt).ends_with("proj"), "{}", status(&omt));

    // A relative path, a custom name.
    omt.prefix("w");
    omt.send(b"\x1b");
    omt.prefix("1"); // stay put
    new_workspace(&mut omt, "sub", Some("custom"));
    omt.line("pwd");
    omt.wait_for("home/proj/sub", 5);
    omt.ready();
    assert!(status(&omt).ends_with("custom"), "{}", status(&omt));

    // A path that is not a directory keeps the prompt open.
    omt.prefix("w");
    omt.send(b"n");
    omt.wait_for("Workspace directory:", 3);
    omt.send(b"\x15/nope/x\r");
    omt.wait_for("not a directory: /nope/x", 3);
    omt.send(b"\x1b");
    omt.wait_gone("Workspace directory:", 3);

    // Switch back to the first: its tab, and its background output kept flowing.
    omt.prefix("w");
    omt.send(b"k");
    omt.send(b"k");
    omt.send(b"\r");
    std::thread::sleep(Duration::from_millis(1500));
    omt.line("echo $W.");
    omt.wait_for("first.", 5);
    omt.wait_for("LATE-4", 5);
    // Workspaces listed in creation order.
    let t = omt.text();
    let (a, b, c) = (
        t.find("work (1)").unwrap(),
        t.find("proj (1)").unwrap(),
        t.find("custom (1)").unwrap(),
    );
    assert!(a < b && b < c, "{t}");
}

#[test]
fn c27_closing_workspaces() {
    let env = Env::new();
    std::fs::create_dir_all(env.path("home/proj")).unwrap();
    let mut omt = Omt::start(&env);
    omt.ready();
    // The only workspace cannot close.
    omt.prefix("w");
    omt.send(b"x");
    omt.wait_until(3, "refusal", |_| {
        status(&omt).starts_with("cannot close the last workspace - ctrl+b q quits")
    });
    omt.send(b"\x1b");
    new_workspace(&mut omt, "~/proj", None);
    omt.ready();
    omt.line("sleep 100");
    std::thread::sleep(Duration::from_millis(300));
    omt.prefix("w");
    omt.send(b"x");
    omt.wait_for("Close workspace proj? 1 running, 0 unsaved (y/n)", 3);
    omt.send(b"n");
    omt.wait_gone("Close workspace", 3);
    assert!(omt.text().contains("proj (1)"));
    omt.prefix("w");
    omt.send(b"x");
    omt.wait_for("Close workspace proj?", 3);
    omt.send(b"y");
    omt.wait_gone("proj (1)", 3);
    assert!(status(&omt).ends_with("work"), "{}", status(&omt));
}
