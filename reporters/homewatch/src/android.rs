//! The Android apps' report (TV boxes and phones), built here from what the app reads; the app (Java) only gathers
//! the readings Android alone can give and sends the result. Same rules as the Linux report: the CPU ticks, memory,
//! drives and every program's CPU share come from the same parsers (report.rs).
//!
//! `readings`: what the TV app's system-side command printed (root or the box's own ADB; None without either): /proc/stat's
//! cpu line, "load N", "tz MILLIDEGREES" per sensor, the thermal service's "mValue=N", "disk " + /proc/diskstats lines,
//! "name PID NAME" from ps, and the /proc/PID/stat lines. `snapshot`: the last report's process snapshot.
//! `facts`: one per line, tab-separated:
//!   space FREE_BYTES TOTAL_BYTES | uptime_ms N | net RX TX | nowrite | keeper NAME VALUE (StreamBox Keeper's status;
//!   tvOn/tvShowing/tvShowingName/tvChangedAt/tvVolume become a TV note and the report's "tv" object)
//!   battery LEVEL STATUS PLUGGED [TEMP_C] | note LABEL TEXT | problem KEY TEXT

use std::collections::HashMap;

use crate::common::{json_num, json_str, number, round1};
use crate::report::{cpu_text, disk_text, mem_text, proc_line, share};

/// StreamBox Keeper's status names, and the note label each gets.
const KEEPER_NOTES: [(&str, &str); 5] = [
    ("version", "Box Keeper"),
    ("lastTidy", "Last cleanup"),
    ("lastRestart", "Last restart"),
    ("lastAppUpdate", "Last app update"),
    ("tvRemote", "TV remote"),
];

/// A battery this low and not plugged in is a problem.
const LOW: i64 = 15;

/// What the TV app's command printed, read back.
struct Readings {
    ticks: String,
    load: Option<f64>,
    temp: Option<f64>,
    disk: Option<String>,
    procs: Vec<(String, String, f64)>,
}

fn readings(out: &str) -> Readings {
    let mut names: HashMap<String, String> = HashMap::new();
    let (mut stat, mut disks) = (String::new(), String::new());
    let mut r = Readings { ticks: String::new(), load: None, temp: None, disk: None, procs: Vec::new() };
    let (mut hottest, mut service) = (0.0f64, 0.0f64);
    for line in out.lines().map(str::trim) {
        if line.starts_with("cpu ") {
            r.ticks = cpu_text(line);
        } else if let Some(v) = line.strip_prefix("load ") {
            r.load = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("tz ") {
            if let Ok(milli) = v.trim().parse::<f64>()
                && milli > 0.0
                && milli < 150_000.0
            {
                hottest = hottest.max(milli / 1000.0);
            }
        } else if let Some(v) = line.strip_prefix("mValue=") {
            service = v.parse().unwrap_or(0.0);
        } else if let Some(v) = line.strip_prefix("disk ") {
            disks.push_str(v);
            disks.push('\n');
        } else if let Some(v) = line.strip_prefix("name ") {
            if let Some((pid, name)) = v.trim().split_once(char::is_whitespace) {
                names.insert(pid.into(), name.trim().into());
            }
        } else if line.starts_with(|c: char| c.is_ascii_digit()) {
            stat.push_str(line);
            stat.push('\n');
        }
    }
    if hottest > 0.0 {
        r.temp = Some(round1(hottest));
    } else if service > 0.0 {
        r.temp = Some(service);
    }
    if !disks.is_empty() {
        r.disk = disk_text(&disks);
    }
    for l in stat.lines() {
        if let Some((pid, comm, t)) = proc_line(l) {
            // ps gives the full name (stat's is cut at 15 letters); kernel threads in brackets, shown without.
            let mut name = names.get(&pid).cloned().unwrap_or(comm);
            if name.len() > 1 && name.starts_with('[') && name.ends_with(']') {
                name = name[1..name.len() - 1].to_string();
            }
            r.procs.push((pid, name, t));
        }
    }
    r
}

fn push(list: &mut String, item: String) {
    if !list.is_empty() {
        list.push(',');
    }
    list.push_str(&item);
}

/// The report's JSON and the process snapshot to keep (None when there were no process readings). `mode` is "tv" (an
/// Android TV box, kind "android") or "phone".
pub fn report(
    mode: &str,
    machine: &str,
    name: &str,
    readings_out: Option<&str>,
    snapshot: Option<&str>,
    meminfo: &str,
    facts: &str,
) -> (String, Option<String>) {
    let (mut metrics, mut counters, mut problems, mut notes) =
        (String::new(), String::new(), String::new(), String::new());
    let num = |k: &str, v: f64| format!("{}:{}", json_str(k), json_num(v));
    let text = |k: &str, v: &str| format!("{}:{}", json_str(k), json_str(v));
    let mut ticks = String::new();
    let mut procs = String::new();
    let mut keep = None;
    if let Some(out) = readings_out {
        let r = readings(out);
        if let Some(l) = r.load {
            push(&mut metrics, num("load", l));
        }
        if let Some(t) = r.temp {
            push(&mut metrics, num("temp", t));
        }
        if let Some(d) = r.disk {
            push(&mut counters, d);
        }
        if !r.ticks.is_empty() && !r.procs.is_empty() {
            let total = r.ticks.split(',').next().unwrap_or("").to_string();
            let (list, snap) = share(&r.procs, snapshot, &total);
            procs = list;
            keep = Some(snap);
        }
        ticks = r.ticks;
    }
    let mut keeper: HashMap<String, String> = HashMap::new();
    let mut extra_notes = Vec::new();
    for line in facts.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        match g(0) {
            "battery" => {
                let (level, status, plugged) = (number(g(1)) as i64, number(g(2)) as i64, number(g(3)) as i64);
                // BatteryManager: status 2 charging, 5 full; plugged 1 charger, 2 USB, 4 wireless, 8 dock.
                let full = status == 5;
                let charging = full || status == 2;
                let charger = match plugged {
                    1 => " (charger)",
                    2 => " (USB)",
                    4 => " (wireless)",
                    8 => " (dock)",
                    _ => "",
                };
                if level >= 0 {
                    push(&mut metrics, num("battery", level as f64));
                }
                push(&mut metrics, num("charging", if charging { 1.0 } else { 0.0 }));
                if !g(4).is_empty() {
                    push(&mut metrics, num("temp", number(g(4))));
                }
                let state = if full {
                    "full"
                } else if charging {
                    "charging"
                } else if plugged != 0 {
                    "plugged in, not charging"
                } else {
                    "on battery"
                };
                let lv = if level >= 0 { format!("{level}%") } else { "?".into() };
                extra_notes.push(("Battery".to_string(), format!("{lv}, {state}{charger}")));
                if level >= 0 && level <= LOW && plugged == 0 {
                    push(&mut problems, text("battery-low", &format!("Battery at {level}%, not charging")));
                }
            }
            "space" => {
                let (free, size) = (number(g(1)), number(g(2)));
                if size > 0.0 {
                    push(&mut metrics, num("disk_used_pct", round1(100.0 * (1.0 - free / size))));
                    push(&mut metrics, num("disk_free_gb", round1(free / 1e9)));
                }
            }
            "uptime_ms" => push(&mut metrics, num("uptime_h", round1(number(g(1)) / 3.6e6))),
            "net" => {
                push(&mut counters, num("net_rx_bytes", number(g(1))));
                push(&mut counters, num("net_tx_bytes", number(g(2))));
            }
            "nowrite" => push(
                &mut problems,
                text("drive-write", "The box's storage is refusing writes. It may be failing"),
            ),
            "keeper" => {
                keeper.insert(g(1).into(), g(2).into());
            }
            "note" => extra_notes.push((g(1).into(), g(2).into())),
            "problem" => push(&mut problems, text(g(1), g(2))),
            _ => {}
        }
    }
    let mem = mem_text(meminfo);
    if !mem.is_empty() {
        push(&mut metrics, mem);
    }
    for (k, label) in KEEPER_NOTES {
        if let Some(v) = keeper.get(k).filter(|v| !v.is_empty()) {
            push(&mut notes, text(label, v));
        }
    }
    // What the TV is doing, as Keeper saw it settle: a note for people, and a "tv" object for the Boxes page.
    let mut tv = String::new();
    if let Some(on) = keeper.get("tvOn").filter(|v| !v.is_empty()) {
        let get = |k: &str| keeper.get(k).cloned().unwrap_or_default();
        let (showing, shown, at) = (get("tvShowing"), get("tvShowingName"), get("tvChangedAt"));
        let words = match on.as_str() {
            "1" if !shown.is_empty() => format!("on, showing {shown}"),
            "1" => "on".to_string(),
            "0" => "off".to_string(),
            _ => "not answering".to_string(),
        };
        push(&mut notes, text("TV", &words));
        tv = format!(
            ",\"tv\":{{\"on\":{},\"showing\":{},\"name\":{},\"at\":{},\"volume\":{}}}",
            match on.as_str() {
                "1" => "true",
                "0" => "false",
                _ => "null",
            },
            json_str(&showing),
            json_str(&shown),
            at.parse::<u64>().map(|ms| ms / 1000).unwrap_or(0),
            match get("tvVolume").as_str() {
                "1" => "true",
                "0" => "false",
                _ => "null",
            }
        );
    }
    if let Some(p) = keeper.get("tvRemoteProblem").filter(|v| !v.is_empty()) {
        push(&mut problems, text("tv-remote", p));
    }
    for (k, v) in extra_notes {
        push(&mut notes, text(&k, &v));
    }
    let kind = if mode == "phone" { "phone" } else { "android" };
    let mut body = format!(
        "{{\"machine\":{},\"name\":{},\"kind\":\"{kind}\"",
        json_str(machine),
        json_str(name)
    );
    if !ticks.is_empty() {
        body.push_str(&format!(",\"cpu_ticks\":[{ticks}]"));
    }
    body.push_str(&format!(",\"metrics\":{{{metrics}}},\"counters\":{{{counters}}}"));
    if !procs.is_empty() {
        body.push_str(&format!(",\"procs\":[{procs}]"));
    }
    body.push_str(&tv);
    body.push_str(&format!(",\"problems\":{{{problems}}},\"notes\":{{{notes}}}}}"));
    (body, keep)
}
