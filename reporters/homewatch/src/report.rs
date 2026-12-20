//! The report: raw counters for the hub (it works out amounts from the change between reports), the machine's
//! numbers, every program's CPU share since the last report, and the /etc/homewatch.d checks' problems and notes.

use std::collections::HashMap;
use std::fs;

use crate::common::number;

use crate::{Root, Sys, awk_num, fields};

/// The environment settings the report reads.
pub struct Env {
    /// HOMEWATCH_DRY: print the report instead of sending it.
    pub dry: bool,
    /// HOMEWATCH_HUB: where to send it.
    pub hub: Option<String>,
}

fn read(root: &Root, abs: &str) -> String {
    fs::read_to_string(root.p(abs)).unwrap_or_default()
}

/// Sorted names in a folder (the shell's glob order); none if it can't be read.
fn list(root: &Root, abs: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root.p(abs))
        .map(|d| {
            d.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// "total,idle+iowait" from the first `cpu ` line of /proc/stat.
fn cpu(root: &Root) -> String {
    cpu_text(&read(root, "/proc/stat"))
}

/// "total,idle+iowait" from /proc/stat's text (its first `cpu ` line); "" if there is none.
pub fn cpu_text(stat: &str) -> String {
    stat.lines()
        .find(|l| l.starts_with("cpu "))
        .map(|l| {
            let f = fields(l);
            let t: f64 = f[1..].iter().map(|x| number(x)).sum();
            let g = |i: usize| f.get(i).map_or(0.0, |x| number(x));
            format!("{},{}", awk_num(t), awk_num(g(4) + g(5)))
        })
        .unwrap_or_default()
}

fn mem(root: &Root) -> String {
    mem_text(&read(root, "/proc/meminfo"))
}

/// `"mem":N[,"swap":N]` from /proc/meminfo's text; "" without a total.
pub fn mem_text(meminfo: &str) -> String {
    let (mut t, mut a, mut st, mut sf) = (0.0, 0.0, 0.0, 0.0);
    for l in meminfo.lines() {
        let v = || fields(l).get(1).map_or(0.0, |x| number(x));
        if l.starts_with("MemTotal") {
            t = v();
        } else if l.starts_with("MemAvailable") {
            a = v();
        } else if l.starts_with("SwapTotal") {
            st = v();
        } else if l.starts_with("SwapFree") {
            sf = v();
        }
    }
    if t == 0.0 {
        return String::new(); // awk stops on the division by zero
    }
    let mut s = format!("\"mem\":{:.1}", (t - a) * 100.0 / t);
    if st > 0.0 {
        s.push_str(&format!(",\"swap\":{:.1}", (st - sf) * 100.0 / st));
    }
    s
}

/// A /proc/PID/stat line: (pid, name without quotes or backslashes, user + system ticks).
pub fn proc_line(l: &str) -> Option<(String, String, f64)> {
    let o = l.find('(')?;
    let c = l.rfind(')').filter(|&c| c > o)?;
    let pid = l[..o.saturating_sub(1)].to_string();
    let name: String = l[o + 1..c]
        .chars()
        .filter(|&ch| ch != '"' && ch != '\\')
        .collect();
    let rest = l.get(c + 2..).unwrap_or("");
    let f = fields(rest);
    let g = |i: usize| f.get(i).map_or(0.0, |x| number(x));
    Some((pid, name, g(11) + g(12)))
}

/// Each program's share of all the CPU time since the last report, busiest first, as the JSON list's inside.
/// The process times are kept in /tmp/.homewatch-procs between reports.
fn procs(root: &Root, total: &str) -> String {
    let snap = root.p("/tmp/.homewatch-procs");
    let old = fs::read_to_string(&snap).ok();
    let mut now: Vec<(String, String, f64)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for dir in list(root, "/proc") {
        if !dir.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(root.p(&format!("/proc/{dir}/stat"))) else {
            continue;
        };
        for l in text.lines() {
            if let Some(p) = proc_line(l) {
                match seen.get(&p.0) {
                    Some(&i) => now[i] = p,
                    None => {
                        seen.insert(p.0.clone(), now.len());
                        now.push(p);
                    }
                }
            }
        }
    }
    let (list, s) = share(&now, old.as_deref(), total);
    // Kept for the next report, written whole then renamed so a report never reads half a file. (The shell script
    // read and wrote it in one busybox awk, which can't write a file it has open: it was only ever written once.)
    let tmp = root.p("/tmp/.homewatch-procs.new");
    if fs::write(&tmp, s)
        .and_then(|_| fs::rename(&tmp, &snap))
        .is_err()
    {
        let _ = fs::remove_file(&tmp);
    }
    list
}

/// Each program's share of all the CPU time since the last snapshot (`old`: the total ticks, then "pid ticks name" a
/// line), busiest first, as the JSON list's inside; and the snapshot to keep for next time. The processes are
/// (pid, name, user + system ticks); a process there last time with the same name counts what it used since, a new one
/// all it used. Nothing without an earlier snapshot. Shared by the Linux machines and the Android apps.
pub fn share(now: &[(String, String, f64)], old: Option<&str>, total: &str) -> (String, String) {
    let mut s = format!("{total}\n");
    for (pid, name, t) in now {
        s.push_str(&format!("{pid} {} {name}\n", awk_num(*t)));
    }
    let mut pt = String::new();
    let mut prev: HashMap<String, (f64, String)> = HashMap::new();
    if let Some(text) = old {
        let mut lines = text.lines();
        pt = lines.next().unwrap_or("").to_string();
        for line in lines {
            let a = fields(line);
            let (p, t) = (
                a.first().copied().unwrap_or(""),
                a.get(1).copied().unwrap_or(""),
            );
            let name = line.get(p.len() + t.len() + 2..).unwrap_or("").to_string();
            prev.insert(p.to_string(), (number(t), name));
        }
    }
    if old.is_none() {
        return (String::new(), s);
    }
    let (pt, total) = (number(&pt), number(total));
    if pt == 0.0 || total <= pt {
        return (String::new(), s);
    }
    let mut use_: Vec<(String, f64)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (pid, name, t) in now {
        let d = match prev.get(pid) {
            Some((pv, pn)) if pn == name => t - pv,
            _ => *t,
        };
        let i = *at.entry(name.clone()).or_insert_with(|| {
            use_.push((name.clone(), 0.0));
            use_.len() - 1
        });
        if d > 0.0 {
            use_[i].1 += d;
        }
    }
    use_.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let d = total - pt;
    let list = use_
        .iter()
        .map(|(k, u)| format!("[{},{:.1}]", crate::common::json_str(k), 100.0 * u / d))
        .collect::<Vec<_>>()
        .join(",");
    (list, s)
}

/// The hottest sensor in C, from 0 to 150.
fn temp(root: &Root) -> String {
    let mut files = Vec::new();
    for d in list(root, "/sys/class/hwmon")
        .into_iter()
        .filter(|d| d.starts_with("hwmon"))
    {
        let dir = format!("/sys/class/hwmon/{d}");
        for f in list(root, &dir) {
            if f.starts_with("temp") && f.ends_with("_input") {
                files.push(format!("{dir}/{f}"));
            }
        }
    }
    for d in list(root, "/sys/class/thermal")
        .into_iter()
        .filter(|d| d.starts_with("thermal_zone"))
    {
        files.push(format!("/sys/class/thermal/{d}/temp"));
    }
    let mut m = 0.0f64;
    for f in files {
        for l in read(root, &f).lines() {
            let Some(v) = fields(l).first().and_then(|x| x.parse::<f64>().ok()) else {
                continue;
            };
            if v > 0.0 && v < 150000.0 && v > m {
                m = v;
            }
        }
    }
    if m != 0.0 {
        format!("{:.1}", m / 1000.0)
    } else {
        String::new()
    }
}

/// `"disk_used_pct":N,"disk_free_gb":N` from df's second line.
fn space(sys: &mut dyn Sys, mount: &str) -> String {
    let (_, out) = sys.run("df", &["-P", mount]);
    let Some(l) = out.lines().nth(1) else {
        return String::new();
    };
    let f = fields(l);
    let used = f.get(4).copied().unwrap_or("").replacen('%', "", 1);
    let avail = f.get(3).map_or(0.0, |x| number(x));
    format!(
        "\"disk_used_pct\":{used},\"disk_free_gb\":{:.1}",
        avail / 1048576.0
    )
}

/// sda, vda, nvme0n1, mmcblk0: whole drives, not partitions.
pub fn whole_drive(n: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let letter = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase();
    if let Some(r) = n.strip_prefix("sd").or_else(|| n.strip_prefix("vd")) {
        return letter(r);
    }
    if let Some(r) = n.strip_prefix("nvme") {
        return r
            .split_once('n')
            .is_some_and(|(a, b)| digits(a) && digits(b));
    }
    n.strip_prefix("mmcblk").is_some_and(digits)
}

fn disk(root: &Root) -> String {
    disk_text(&read(root, "/proc/diskstats"))
        .unwrap_or_else(|| "\"disk_read_bytes\":0,\"disk_write_bytes\":0".into())
}

/// `"disk_read_bytes":N,"disk_write_bytes":N` over the whole drives in /proc/diskstats' text; None if it lists none.
pub fn disk_text(diskstats: &str) -> Option<String> {
    let (mut r, mut w, mut any) = (0.0, 0.0, false);
    for l in diskstats.lines() {
        let f = fields(l);
        if f.get(2).is_some_and(|n| whole_drive(n)) {
            let g = |i: usize| f.get(i).map_or(0.0, |x| number(x));
            r += g(5);
            w += g(9);
            any = true;
        }
    }
    any.then(|| format!(
        "\"disk_read_bytes\":{:.0},\"disk_write_bytes\":{:.0}",
        r * 512.0,
        w * 512.0
    ))
}

/// sed -n 's/.*"l3_device": "\(.*\)".*/\1/p' (greedy, so the last such key and the last quote after it).
fn l3_device(out: &str) -> String {
    const KEY: &str = "\"l3_device\": \"";
    let mut found = Vec::new();
    for l in out.lines() {
        let mut end = l.len();
        while let Some(k) = l[..end].rfind(KEY) {
            let rest = &l[k + KEY.len()..];
            if let Some(q) = rest.rfind('"') {
                found.push(&rest[..q]);
                break;
            }
            end = k + KEY.len() - 1;
        }
    }
    found.join("\n")
}

/// awk -F'[: ]+' fields: separators run together; a line starting with one has an empty first field.
fn net_fields(l: &str) -> Vec<&str> {
    let mut v = Vec::new();
    let mut start = 0;
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b':' || b[i] == b' ' {
            v.push(&l[start..i]);
            while i < b.len() && (b[i] == b':' || b[i] == b' ') {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    v.push(&l[start..]);
    v
}

fn net(root: &Root, dev: &str) -> String {
    let (mut rx, mut tx) = (0.0, 0.0);
    for l in read(root, "/proc/net/dev").lines().skip(2) {
        let f = net_fields(l);
        let i = if f[0].is_empty() { 1 } else { 0 };
        let n = f.get(i).copied().unwrap_or("");
        let port = ["eth", "en", "wl"].iter().any(|p| n.starts_with(p));
        if (!dev.is_empty() && n == dev) || (dev.is_empty() && port) {
            let g = |j: usize| f.get(j).map_or(0.0, |x| number(x));
            rx += g(i + 1);
            tx += g(i + 9);
        }
    }
    format!("\"net_rx_bytes\":{rx:.0},\"net_tx_bytes\":{tx:.0}")
}

fn wifi(sys: &mut dyn Sys) -> String {
    if !sys.exists("iw") {
        return String::new();
    }
    let (_, dev) = sys.run("iw", &["dev"]);
    let names: Vec<String> = dev
        .lines()
        .filter(|l| l.contains("Interface"))
        .filter_map(|l| fields(l).get(1).map(|s| s.to_string()))
        .collect();
    let mut n = 0;
    for i in names {
        let (_, out) = sys.run("iw", &["dev", &i, "station", "dump"]);
        n += out.lines().filter(|l| l.starts_with("Station")).count();
    }
    format!(",\"wifi_clients\":{n}")
}

fn drive_temp(sys: &mut dyn Sys, root: &Root) -> String {
    if !sys.exists("smartctl") {
        return String::new();
    }
    for d in ["/dev/sda", "/dev/nvme0"] {
        let p = root.p(d);
        if !p.exists() {
            continue;
        }
        let (_, out) = sys.run("smartctl", &["-A", &p.to_string_lossy()]);
        let mut t = "";
        for l in out.lines() {
            let f = fields(l);
            if l.contains("Temperature_Celsius") || l.contains("Airflow_Temperature") {
                t = f.get(9).copied().unwrap_or("");
                break;
            }
            if l.starts_with("Temperature:") {
                t = f.get(1).copied().unwrap_or("");
                break;
            }
        }
        if !t.is_empty() {
            return format!(",\"drive_temp\":{t}");
        }
    }
    String::new()
}

/// One check's output as (problems, notes) JSON members, made JSON-safe the script's way: backslashes dropped,
/// double quotes made single, tabs made spaces.
pub(crate) fn check_lines(out: &str) -> (String, String) {
    let clean: String = out
        .chars()
        .filter(|&c| c != '\\')
        .map(|c| match c {
            '"' => '\'',
            '\t' => ' ',
            c => c,
        })
        .collect();
    let (mut p, mut n) = (String::new(), String::new());
    for line in clean.split('\n') {
        let mut line = line.to_string();
        let f = fields(&line);
        if f.first() == Some(&"problem") && f.len() > 2 {
            let k = f[1].to_string();
            if let Some(rest) = strip_problem(&line) {
                line = rest.to_string();
            }
            p.push_str(&format!(
                "{}\"{k}\":\"{line}\"",
                if p.is_empty() { "" } else { "," }
            ));
        }
        // awk re-splits the line after the problem rule's sub(), so the note rule sees what's left.
        if fields(&line).first() == Some(&"note") && line.contains(": ") {
            let mut l = line.as_str();
            if let Some(r) = l.strip_prefix("note") {
                let t = r.trim_start_matches(' ');
                if t.len() < r.len() {
                    l = t;
                }
            }
            let i = l.find(": ").unwrap();
            n.push_str(&format!(
                "{}\"{}\":\"{}\"",
                if n.is_empty() { "" } else { "," },
                &l[..i],
                &l[i + 2..]
            ));
        }
    }
    (p, n)
}

/// sub(/^problem +[^ ]+ +/, ""): what's left, or None where the pattern doesn't match.
fn strip_problem(l: &str) -> Option<&str> {
    let r = l.strip_prefix("problem")?;
    let t = r.trim_start_matches(' ');
    if t.len() == r.len() {
        return None;
    }
    let k = t.find(' ')?;
    if k == 0 {
        return None;
    }
    let after = &t[k..];
    Some(after.trim_start_matches(' '))
}

pub fn report(
    sys: &mut dyn Sys,
    root: &Root,
    args: &[String],
    env: &Env,
    out: &mut String,
    extra: crate::Extra,
) -> u8 {
    let Some(machine) = args.first().filter(|m| !m.is_empty()) else {
        eprintln!("homewatch: machine missing: homewatch MACHINE [NAME]");
        return 2;
    };
    let name = args
        .get(1)
        .filter(|n| !n.is_empty() && !n.starts_with("--"))
        .unwrap_or(machine);
    // `--check NAME` (any number): built-in checks run in this same program, like /etc/homewatch.d's scripts.
    let builtin: Vec<&String> = args
        .windows(2)
        .filter(|w| w[0] == "--check")
        .map(|w| &w[1])
        .collect();

    let cpu = cpu(root);
    let mem = mem(root);
    let load = read(root, "/proc/loadavg")
        .lines()
        .next()
        .map_or("", |l| l.split(' ').next().unwrap_or(""))
        .to_string();
    let total = cpu.split(',').next().unwrap_or("").to_string();
    let procs = procs(root, &total);
    let up = read(root, "/proc/uptime")
        .lines()
        .next()
        .map(|l| {
            format!(
                "{:.1}",
                fields(l).first().map_or(0.0, |x| number(x)) / 3600.0
            )
        })
        .unwrap_or_default();
    let temp = temp(root);

    let overlay = root.p("/overlay").is_dir() && read(root, "/proc/mounts").contains(" /overlay ");
    let mount = if overlay { "/overlay" } else { "/" };
    let space = space(sys, mount);
    let disk = disk(root);

    let mut dev = String::new();
    if sys.exists("ifstatus") {
        dev = l3_device(&sys.run("ifstatus", &["wan"]).1);
    }
    if dev.is_empty() && root.p("/sys/class/net/br-lan").is_dir() {
        dev = "br-lan".into();
    }
    let net = net(root, &dev);
    let wifi = wifi(sys);
    let dtemp = drive_temp(sys, root);

    let mut problems = String::new();
    if mount == "/" {
        let f = root.p("/var/tmp/.homewatch");
        if fs::write(&f, "ok\n").is_err() {
            problems = "\"drive-write\":\"The drive is refusing writes. It may be failing\"".into();
        } else {
            let _ = fs::remove_file(&f);
        }
    }
    let mut notes = String::new();
    let mut outputs = Vec::new();
    for c in builtin {
        let mut o = String::new();
        if crate::check(sys, root, c, &mut o, extra).is_none() {
            eprintln!("homewatch: no check called {c}");
        }
        outputs.push(o);
    }
    for x in list(root, "/etc/homewatch.d") {
        let path = root.p(&format!("/etc/homewatch.d/{x}"));
        if sys.executable(&path) {
            outputs.push(sys.run_file(&path));
        }
    }
    for o in outputs {
        let (p, n) = check_lines(&o);
        for (all, one) in [(&mut problems, p), (&mut notes, n)] {
            if !one.is_empty() {
                if !all.is_empty() {
                    all.push(',');
                }
                all.push_str(&one);
            }
        }
    }

    let temp = if temp.is_empty() {
        String::new()
    } else {
        format!(",\"temp\":{temp}")
    };
    let body = format!(
        "{{\"machine\":\"{machine}\",\"name\":\"{name}\",\"kind\":\"linux\",\"cpu_ticks\":[{cpu}],\n\
         \"metrics\":{{{mem},\"load\":{load},\"uptime_h\":{up}{temp},{space}{wifi}{dtemp}}},\n\
         \"counters\":{{{disk},{net}}},\"procs\":[{procs}],\"problems\":{{{problems}}},\"notes\":{{{notes}}}}}"
    );
    if env.dry {
        out.push_str(&body);
        out.push('\n');
        return 0;
    }
    let Some(hub) = env.hub.as_deref().filter(|h| !h.is_empty()) else {
        eprintln!(
            "homewatch: HOMEWATCH_HUB is not set: set it to the hub report address, e.g. http://hub:8790/report"
        );
        return 2;
    };
    if sys.exists("curl") {
        let ct = "Content-Type: application/json";
        sys.run("curl", &["-s", "-m", "20", "-H", ct, "-d", &body, hub])
            .0
    } else {
        let data = format!("--post-data={body}");
        sys.run(
            "wget",
            &[
                "-q",
                "-T",
                "20",
                "-O",
                "/dev/null",
                "--header=Content-Type: application/json",
                &data,
                hub,
            ],
        )
        .0
    }
}
