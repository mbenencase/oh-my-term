//! What the processes in a tab are doing, read from `/proc`.

use std::path::PathBuf;

/// Every process in the terminal session led by `leader` other than the leader itself:
/// foreground, background and stopped jobs alike. Returns (pid, name), lowest pid first.
pub fn session_jobs(leader: u32) -> Vec<(u32, String)> {
    let mut out = vec![];
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == leader {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        if let Some((name, sid)) = parse_stat(&stat)
            && sid == leader
        {
            out.push((pid, name));
        }
    }
    out.sort();
    out
}

/// The command name and session id from a /proc/<pid>/stat line.
fn parse_stat(stat: &str) -> Option<(String, u32)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat[open + 1..close].to_string();
    // After ")": state ppid pgrp session ...
    let mut f = stat[close + 1..].split_whitespace();
    let _state = f.next()?;
    let _ppid = f.next()?;
    let _pgrp = f.next()?;
    let sid = f.next()?.parse().ok()?;
    Some((name, sid))
}

/// The short name of a process, from /proc.
pub fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// The working directory of a process, from /proc.
pub fn process_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_odd_names() {
        let line = "1234 (my (odd) prog) S 1 1234 999 34816 1234 4194560";
        assert_eq!(parse_stat(line), Some(("my (odd) prog".into(), 999)));
    }
}
