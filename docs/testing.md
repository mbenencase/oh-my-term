# Testing

## Run tests one at a time

The development machine is weak. Never run the suite in parallel:

```bash
cargo test -j2 -- --test-threads=1                     # everything (~1-2 min)
cargo test -j2 --test s7_editor -- --test-threads=1    # one slice
cargo test -j2 --lib editor -- --test-threads=1        # unit tests of one module
cargo test --release -j2 -- --ignored --test-threads=1 c8 c20   # speed budgets (release only)
cargo test -j2 --test s4_claude -- --ignored real_claude        # needs the real `claude`
```

Before committing, run:

```bash
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Layout of the tests

- **Unit tests** sit next to the code (`#[cfg(test)]`), plus `src/editor/tests.rs`. Every pure
  rule (AD-006) is tested here.
- **End-to-end tests** live in `tests/sN_*.rs`, one file per slice, named after criteria
  (`c45_...`). They drive the real `omt` binary through a PTY.

## The harness (`tests/common/mod.rs`)

- **Isolation:** `Env::new()` creates a temp root with `home`, `state`, `run` and `work`
  directories.
- **Starting omt:** `Omt::start(&env)` / `start_with(&env, Opts { cols, rows, cwd, env })` runs
  `omt` in a 100x30 PTY. The environment is cleared, and HOME, XDG_STATE_HOME, XDG_RUNTIME_DIR,
  SHELL=/bin/bash, TERM, `LANG=C.UTF-8`, `PS1='$ '` and `OMT_TRACE=<env>/trace.log` are set.
- **Reading what omt drew:** the harness reads omt's output into its own `Screen`, the same VT
  emulator omt uses, so tests read the screen as a user would.
  - `text()`, `row(n)`, `buffer()` give cells with colours.
  - `host_modes()` gives the kitty and mouse modes omt set on the host.
- **Input:** `send(bytes)`, `keys(&[groups])` (pauses between keys), `prefix("c")`, `line("cmd")`.
- **Waits:** `wait_for(text, secs)`, `wait_until(secs, what, f)`, `wait_gone`, `wait_exit`,
  `ready()` (waits for `$`).
  - A timeout prints omt's threads and what each is blocked in (`/proc/<pid>/task/*/wchan`,
    Linux only).
- **Trace:** `wait_trace(&env, needle, n)` waits on omt's own trace log. Use it instead of the
  screen when the screen can be stale.
- **Keeping traces:** `OMT_KEEP_TRACES=<dir>` keeps the trace of every failing test.

## Lessons from flaky tests

- **Markers must not match the typed command line.** Print `FLOOD-DONE-$((1+1))` and wait for
  `FLOOD-DONE-2`.
- **Async writes need polling.** The layout is written off the UI thread; tests poll for
  `layout.json`.
- **Wait for a question to close** before asserting what follows it.
- **Slow disk:** on WSL2 under load, fsync can stall for seconds. That's why the layout saver is
  async and the exit wait is bounded.
- **Use a real VT reader for wide characters.** ratatui's `TestBackend` mis-reports them; the
  tests in `ui::wide_redraw` read the bytes back through a VT emulator.

## Speed budgets (release build)

- First frame within 100 ms (c8). On macOS the first run after a build fails: the system scans a
  new binary the first time it starts (~250 ms). Run the test binary again.
- A 100 MB flood drained in about 3 s, with keys still answered (c20).
