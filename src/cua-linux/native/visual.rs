//! Verify the lifetime and executable of a running process.
use std::fs;

pub fn process(pid: u32) -> Option<(u64, String)> {
    let read = || {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()?
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse::<u64>()
            .ok()
    };
    let start = read()?;
    let exe = fs::read_link(format!("/proc/{pid}/exe"))
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    (read()? == start).then_some((start, exe))
}
