//! AdGuard's health for Home watch (/etc/homewatch.d/adguard): is it running and switched on, are its block lists
//! fresh, and is it answering and blocking lookups. Reads AdGuard's own files only (no login).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::common::number;

use crate::{Root, Sys, chomp, fields, parse_utc, utc_stamp};

/// How much of the query log's end is read first (the script read only this, `tail -c 4000000`, and so undercounted a
/// busy hour: about 3.4 MB on Nov 29).
const LOG_TAIL: u64 = 4_000_000;
/// The most read back for the last hour (doubling from `LOG_TAIL` until a line older than the hour turns up).
const LOG_MAX: u64 = 32_000_000;

/// The block lists switched on in the settings: (id, name), the script's awk way.
fn filters(conf: &str) -> Vec<(String, String)> {
    let (mut f, mut on, mut name) = (false, String::new(), String::new());
    let mut v = Vec::new();
    for line in conf.lines() {
        if line.starts_with("filters:") {
            f = true;
            continue;
        }
        if line.starts_with(|c: char| c.is_ascii_lowercase()) {
            f = false;
        }
        if !f {
            continue;
        }
        let mut l = line.to_string();
        if l.contains("enabled:") {
            on = fields(&l).last().unwrap_or(&"").to_string();
        }
        if l.contains("name:") {
            let t = l.trim_start_matches(' ');
            if let Some(r) = t.strip_prefix("name:") {
                l = r.trim_start_matches(' ').to_string();
            }
            name = l.clone();
        }
        if l.contains("id:") && on == "true" {
            v.push((fields(&l).last().unwrap_or(&"").to_string(), name.clone()));
        }
    }
    v
}

/// A file's last `n` bytes (of `len`).
fn last_bytes(f: &mut fs::File, len: u64, n: u64) -> Vec<u8> {
    let mut v = Vec::new();
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(n)));
    let _ = f.read_to_end(&mut v);
    v
}

/// The whole lines of a file's end read from the middle: everything after the first (cut) line.
fn whole_lines(buf: &[u8]) -> &[u8] {
    buf.iter()
        .position(|&c| c == b'\n')
        .map_or(&[], |i| &buf[i + 1..])
}

/// `cut -c7-25`: the time in a query log line.
fn stamp(line: &[u8]) -> &[u8] {
    line.get(6..line.len().min(25)).unwrap_or(&[])
}

pub fn check(sys: &mut dyn Sys, root: &Root, out: &mut String) -> u8 {
    let conf_path = root.p("/etc/adguardhome/adguardhome.yaml");
    let (rc, w) = sys.run("uci", &["-q", "get", "adguardhome.config.work_dir"]);
    let work = if rc == 0 {
        chomp(&w).to_string()
    } else {
        root.p("/tmp/adguardhome").to_string_lossy().into_owned()
    };
    let data = format!("{work}/data");
    let (rc, pid) = sys.run("pidof", &["AdGuardHome"]);
    if rc != 0 {
        out.push_str("problem adguard-down AdGuard isn't running\n");
        return 0;
    }
    let pid = chomp(&pid);
    // Seconds AdGuard has been running (lists download in the first minute after a start).
    let uptime = fs::read_to_string(root.p("/proc/uptime")).unwrap_or_default();
    let up: i64 = uptime
        .lines()
        .next()
        .unwrap_or("")
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .parse()
        .unwrap_or(0);
    let stat = fs::read_to_string(root.p(&format!("/proc/{pid}/stat"))).unwrap_or_default();
    let started = (fields(&stat).get(21).map_or(0.0, |x| number(x)) / 100.0) as i64;
    let age = up - started;

    let conf = fs::read_to_string(&conf_path).unwrap_or_default();
    if conf
        .lines()
        .any(|l| l.starts_with("  protection_enabled: false"))
    {
        out.push_str("problem adguard-off AdGuard's protection is switched off\n");
    }
    if conf
        .lines()
        .any(|l| l.starts_with("  filtering_enabled: false"))
    {
        out.push_str("problem adguard-filter-off AdGuard's block lists are switched off\n");
    }

    // Block lists: each one switched on should have a file updated within 3 update rounds, with rules in it.
    let hours = conf
        .lines()
        .find(|l| l.contains("filters_update_interval:"))
        .and_then(|l| fields(l).get(1).map(|s| s.to_string()))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "24".into());
    let hours_n: i64 = hours.parse().unwrap_or(0);
    let now = sys.now() as i64;
    let (mut count, mut stale, mut newest, mut oldest) = (0, String::new(), 999999i64, 0i64);
    for (id, name) in filters(&conf) {
        count += 1;
        let file = Path::new(&data).join("filters").join(format!("{id}.txt"));
        let meta = fs::metadata(&file).ok().filter(|m| m.len() > 0);
        let Some(meta) = meta else {
            if age > 600 {
                stale.push_str(&format!(", {name} (never downloaded)"));
            }
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        let h = (now - mtime) / 3600;
        newest = newest.min(h);
        oldest = oldest.max(h);
        if h >= hours_n * 3 {
            stale.push_str(&format!(", {name} ({h} h old)"));
        } else if meta.len() < 1000 {
            stale.push_str(&format!(", {name} (no rules)"));
        }
    }
    if !stale.is_empty() {
        out.push_str(&format!(
            "problem adguard-lists Block lists not updating: {}\n",
            &stale[2..]
        ));
    }
    if count > 0 && newest < 999999 {
        out.push_str(&format!(
            "note Block lists: {count} on, updated {newest}-{oldest} h ago (every {hours} h)\n"
        ));
    }

    // Lookups: the hour of the query log up to its newest line (AdGuard writes the log in batches).
    let log = Path::new(&data).join("querylog.json");
    if fs::metadata(&log).is_ok_and(|m| m.len() > 0) {
        let len = fs::metadata(&log).map_or(0, |m| m.len());
        let Ok(mut f) = fs::File::open(&log) else {
            return 0;
        };
        let mut win = LOG_TAIL.min(len);
        let mut recent = last_bytes(&mut f, len, win);
        // The last line (a final newline ends it rather than starting an empty one).
        let mut last_line: &[u8] = recent.strip_suffix(b"\n").unwrap_or(&recent);
        if let Some(i) = last_line.iter().rposition(|&b| b == b'\n') {
            last_line = &last_line[i + 1..];
        }
        let last = String::from_utf8_lossy(stamp(last_line)).replace('T', " ");
        let lastsec = parse_utc(chomp(&last)).unwrap_or(now);
        let from = utc_stamp(lastsec - 3600);
        // Back until the first whole line is older than the hour (or the start, or LOG_MAX).
        while win < len.min(LOG_MAX) {
            let first = whole_lines(&recent)
                .split(|&c| c == b'\n')
                .next()
                .unwrap_or(&[]);
            if stamp(first) < from.as_bytes() {
                break;
            }
            win = (win * 2).min(len).min(LOG_MAX);
            recent = last_bytes(&mut f, len, win);
        }
        let body = if win >= len {
            &recent[..]
        } else {
            whole_lines(&recent)
        };
        let mut e = body.len();
        while e > 0 && body[e - 1] == b'\n' {
            e -= 1;
        }
        let (mut n, mut b) = (0i64, 0i64);
        for line in body[..e].split(|&c| c == b'\n') {
            if stamp(line) >= from.as_bytes() {
                n += 1;
                if line.windows(17).any(|w| w == b"\"IsFiltered\":true") {
                    b += 1;
                }
            }
        }
        let pct = if n != 0 { 100 * b / n } else { 0 };
        out.push_str(&format!(
            "note DNS lookups, last hour: {n}, {b} blocked ({pct}%)\n"
        ));
        let gap = (now - lastsec) / 3600;
        if gap >= 3 {
            out.push_str(&format!(
                "problem adguard-quiet AdGuard has logged no lookups for {gap} hours\n"
            ));
        } else if n >= 300 && b == 0 {
            out.push_str("problem adguard-noblock AdGuard blocked nothing in the last hour: the block lists may be broken\n");
        }
    } else if age > 3600 {
        out.push_str("problem adguard-quiet AdGuard has logged no lookups since it started\n");
    }
    0
}
