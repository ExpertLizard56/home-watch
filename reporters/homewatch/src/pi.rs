//! The Pi's own checks, for Home watch (/etc/homewatch.d/pi on the Pi): containers Docker keeps restarting, SD card
//! errors in the kernel log since it started, and eMMC wear when it boots from eMMC. Port of Home Watch's addon/pi.py
//! problems (Dec 18); free space and the write probe are in the report itself, the day's writes are judged by the hub.

use std::fs;

use crate::{Root, Sys, chomp, fields};

/// A container Docker restarted on its own this many times in this many seconds is crash-looping.
const CRASH_WINDOW: u64 = 1800;
const CRASH_TIMES: i64 = 3;
/// What RestartCount each container had at each check, for the window above ("name time count" lines; /run is
/// emptied at boot, as RestartCount is when a container is made again).
const STATE: &str = "/run/homewatch-restarts";

pub fn check(sys: &mut dyn Sys, root: &Root, out: &mut String) -> u8 {
    let now = sys.now();
    if let Some(now_counts) = restart_counts(sys) {
        let prev = fs::read_to_string(root.p(STATE)).unwrap_or_default();
        let (state, loops) = crash_loops(&prev, now, &now_counts);
        let _ = fs::write(root.p(STATE), state);
        for (name, rose) in loops {
            out.push_str(&format!(
                "problem crash-{name} {name} keeps crashing: Docker restarted it {rose} times in the last 30 minutes\n"
            ));
        }
    }
    let (code, log) = sys.run("dmesg", &[]);
    if code == 0 {
        let n = log.lines().filter(|l| card_error(l)).count();
        if n > 0 {
            out.push_str(&format!(
                "problem card-errors {n} SD card errors since its last restart. Check backups and consider replacing the card\n"
            ));
        }
    }
    if let Some(msg) = wear(root) {
        out.push_str(&format!("problem card-wear {msg}\n"));
    }
    0
}

/// Each container's name and Docker's RestartCount (restarts its restart policy made, not ones asked for).
fn restart_counts(sys: &mut dyn Sys) -> Option<Vec<(String, i64)>> {
    let (code, ids) = sys.run("docker", &["ps", "-aq"]);
    if code != 0 {
        return None;
    }
    let ids = fields(&ids);
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let mut args = vec!["inspect", "--format", "{{.Name}} {{.RestartCount}}"];
    args.extend(ids);
    let (code, text) = sys.run("docker", &args);
    if code != 0 {
        return None;
    }
    Some(
        chomp(&text)
            .lines()
            .filter_map(|l| {
                let f = fields(l);
                Some((
                    f.first()?.trim_start_matches('/').to_string(),
                    f.get(1)?.parse().ok()?,
                ))
            })
            .collect(),
    )
}

/// The new state file and the containers whose RestartCount rose CRASH_TIMES or more within CRASH_WINDOW. Old
/// readings drop out of the window, and so do ones above today's count (the container was made again).
fn crash_loops(prev: &str, now: u64, counts: &[(String, i64)]) -> (String, Vec<(String, i64)>) {
    let mut state = String::new();
    let mut loops = Vec::new();
    for (name, count) in counts {
        let mut first = *count;
        for l in prev.lines() {
            let f = fields(l);
            let (Some(n), Some(t), Some(c)) = (
                f.first(),
                f.get(1).and_then(|t| t.parse::<u64>().ok()),
                f.get(2),
            ) else {
                continue;
            };
            let Ok(c) = c.parse::<i64>() else { continue };
            if n == name && now.saturating_sub(t) <= CRASH_WINDOW && c <= *count {
                first = first.min(c);
                state.push_str(&format!("{n} {t} {c}\n"));
            }
        }
        state.push_str(&format!("{name} {now} {count}\n"));
        if count - first >= CRASH_TIMES {
            loops.push((name.clone(), count - first));
        }
    }
    (state, loops)
}

/// pi.py's CARD_ERRORS, case ignored: mmc<digit>...error|timeout|fail, I/O error, EXT4-fs error, remount...read-only.
fn card_error(line: &str) -> bool {
    let l = line.to_lowercase();
    let after = |word: &str, then: &[&str]| {
        l.match_indices(word).any(|(i, _)| {
            let rest = &l[i + word.len()..];
            then.iter().any(|t| rest.contains(t))
        })
    };
    let mmc = l.match_indices("mmc").any(|(i, _)| {
        let rest = &l[i + 3..];
        rest.starts_with(|c: char| c.is_ascii_digit())
            && ["error", "timeout", "fail"]
                .iter()
                .any(|t| rest.contains(t))
    });
    mmc || l.contains("i/o error")
        || l.contains("ext4-fs error")
        || after("remount", &["read-only"])
}

/// eMMC wear the way Beszel reads it: pre_eol_info 1 normal, 2 warning, 3 urgent; life_time 0x01-0x0B = 0-100%+ used.
/// None on an SD card (no wear report).
fn wear(root: &Root) -> Option<String> {
    let base = "/sys/block/mmcblk0/device";
    let hex = |s: &str| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let pre = fs::read_to_string(root.p(&format!("{base}/pre_eol_info")))
        .ok()
        .and_then(|s| hex(&s));
    let life = fs::read_to_string(root.p(&format!("{base}/life_time"))).unwrap_or_default();
    let used = fields(&life)
        .iter()
        .filter_map(|x| hex(x))
        .max()
        .filter(|&u| u > 0)
        .map(|u| (u.min(11) - 1) * 10);
    match (pre, used) {
        (Some(p), _) if p >= 2 => Some(format!(
            "The card says it's {}",
            if p == 2 {
                "nearly worn out"
            } else {
                "worn out"
            }
        )),
        (_, Some(u)) if u >= 90 => Some(format!("The card says {u}% of its life is used")),
        _ => None,
    }
}
