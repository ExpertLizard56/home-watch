//! `homewatch pc`: the report for a Windows PC (and `backstage report pc` on the PC, the same code). A scheduled task
//! runs it every 5 minutes, hidden, with highest privileges (the drives' own health logs and the program trace need
//! them). It sends raw counters to the hub, which works out amounts from the change between reports, plus the drive
//! checks (drive health, wear and temperature, low space, disk errors in Windows' log), the things listed in
//! checks.json that must be running, and which programs wrote the most. If the hub stops taking reports for 30
//! minutes it shows a Windows notice, since phone alerts come from the hub.
//!
//! homewatch pc [--dry] [--hub http://HUB/report] [--checks FILE]
//!   --dry prints the report instead of sending it. The hub's address comes from --hub (or HOMEWATCH_HUB).
//!
//! checks.json (--checks, else "Home watch\checks.json" in the user's local app data; no file = no checks) is a list of
//! {"name": ..., and one of:}
//!   "service": "<name>"                       the Windows service is running
//!   "process": "<name>"                       a process by that name is running (signed-in things)
//!   "task": "<name>", "after": "<process>"    the scheduled task ran since sign-in and ended with 0 (and, with
//!                                             "after", ran after that process last started, for a setting it overwrites)
//!   "url": "<http address>"                   it answers
//!   "share": "<name>", "path": "<folder>"     the file share is there (and points at that folder)
//!   "folder": "<path>", "only": [accounts]    nobody but those accounts is on the folder's permissions
//! Each failing one is a problem "down-<name>". Sign-in things get 10 minutes after sign-in to start.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, FileTimeToLocalFileTime, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, OPEN_EXISTING,
};
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryFilePath, EvtRender, EvtRenderEventXml,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;
use wmi::{Variant, WMIConnection};

use crate::common::{http, json_num, json_str, round1, run, unix_now};

/// .NET ticks (100 ns since year 1) at 1601-01-01, where Windows' FILETIME starts.
const TICKS_1601: i64 = 504_911_232_000_000_000;
/// One second in ticks.
const SECOND: i64 = 10_000_000;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn ft(f: FILETIME) -> i64 {
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

/// A WMI value as a number (WMI gives 64-bit numbers as text).
fn vnum(v: Option<&Variant>) -> Option<f64> {
    match v? {
        Variant::String(s) => s.trim().parse().ok(),
        Variant::I1(x) => Some(*x as f64),
        Variant::I2(x) => Some(*x as f64),
        Variant::I4(x) => Some(*x as f64),
        Variant::I8(x) => Some(*x as f64),
        Variant::UI1(x) => Some(*x as f64),
        Variant::UI2(x) => Some(*x as f64),
        Variant::UI4(x) => Some(*x as f64),
        Variant::UI8(x) => Some(*x as f64),
        Variant::R4(x) => Some(*x as f64),
        Variant::R8(x) => Some(*x),
        Variant::Bool(b) => Some(*b as u8 as f64),
        _ => None,
    }
}

fn vstr(v: Option<&Variant>) -> String {
    match v {
        Some(Variant::String(s)) => s.clone(),
        Some(v) => vnum(Some(v)).map(json_num).unwrap_or_default(),
        None => String::new(),
    }
}

type Row = HashMap<String, Variant>;

fn query(con: &WMIConnection, q: &str) -> Vec<Row> {
    con.raw_query::<Row>(q).unwrap_or_default()
}

/// Days from 1970-01-01 to a date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Local .NET ticks for a local date and time (the snapshot's times, as the PowerShell reporter wrote them).
fn ticks(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, frac_ticks: i64) -> i64 {
    621_355_968_000_000_000 + (days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s) * SECOND + frac_ticks
}

/// A WMI date ("yyyymmddHHMMSS.ffffff+UUU", local time) as local ticks.
fn cim_ticks(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    Some(ticks(n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?, n(15, 21).unwrap_or(0) * 10))
}

fn local(utc_filetime: i64) -> Option<i64> {
    let src = FILETIME { dwLowDateTime: utc_filetime as u32, dwHighDateTime: (utc_filetime >> 32) as u32 };
    let mut out = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    (unsafe { FileTimeToLocalFileTime(&src, &mut out) } != 0).then(|| ft(out) + TICKS_1601)
}

/// An ISO time in UTC ("2026-12-20T10:11:12.1234567Z") as local ticks.
fn utc_iso_local_ticks(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let mut frac = 0i64;
    if s.get(19..20) == Some(".") {
        let digits: String = s[20..].chars().take_while(char::is_ascii_digit).take(7).collect();
        frac = format!("{digits:0<7}").parse().unwrap_or(0);
    }
    let utc = ticks(n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?, frac);
    local(utc - TICKS_1601)
}

/// Local ticks now.
fn now_ticks() -> i64 {
    let since = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    local(since.as_secs() as i64 * SECOND + since.subsec_nanos() as i64 / 100 + 116_444_736_000_000_000).unwrap_or(0)
}

/// Free and total bytes of a drive ("C:\").
fn space(root: &str) -> Option<(f64, f64)> {
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide(root).as_ptr(), &mut free, &mut total, &mut total_free) };
    (ok != 0 && total > 0).then_some((total_free as f64, total as f64))
}

/// The bytes received and sent by the physical network adapters that are up.
fn network() -> (f64, f64) {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return (0.0, 0.0);
    }
    let (mut rx, mut tx) = (0.0, 0.0);
    unsafe {
        let n = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
        for r in rows {
            // Bits: 0 a hardware interface, 1 a filter on another, 2 a connector (Get-NetAdapter -Physical).
            let f = r.InterfaceAndOperStatusFlags._bitfield;
            if f & 1 != 0 && f & 2 == 0 && f & 4 != 0 && r.OperStatus == 1 {
                rx += r.InOctets as f64;
                tx += r.OutOctets as f64;
            }
        }
        FreeMibTable(table as *const _);
    }
    (rx, tx)
}

/// An NVMe drive's own health log (page 2), as Windows' disk settings page reads it.
fn nvme_log(disk: &str) -> Option<[u8; 512]> {
    let h = unsafe {
        CreateFileW(
            wide(&format!(r"\\.\PhysicalDrive{disk}")).as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut buf = [0u8; 8 + 40 + 512];
    let mut put = |at: usize, v: u32| buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 50); // StorageDeviceProtocolSpecificProperty, standard query
    put(8, 3); // NVMe
    put(12, 2); // a log page
    put(16, 2); // page 2: SMART / health
    put(24, 40); // the page follows the 40-byte request
    put(28, 512);
    let mut got = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            0x2D1400,
            buf.as_ptr() as *const _,
            buf.len() as u32,
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return None;
    }
    let mut log = [0u8; 512];
    log.copy_from_slice(&buf[48..]);
    Some(log)
}

/// The events an event log query finds, as XML (at most `max`).
fn events(path: &str, query: &str, file: bool, max: usize) -> Vec<String> {
    let flags = if file { EvtQueryFilePath } else { EvtQueryChannelPath };
    let q = unsafe { EvtQuery(0, wide(path).as_ptr(), wide(query).as_ptr(), flags) };
    if q == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut batch: [EVT_HANDLE; 64] = [0; 64];
    while out.len() < max {
        let mut got = 0u32;
        if unsafe { EvtNext(q, batch.len() as u32, batch.as_mut_ptr(), 5000, 0, &mut got) } == 0 {
            break;
        }
        for &e in &batch[..got as usize] {
            if out.len() < max {
                let (mut used, mut props) = (0u32, 0u32);
                unsafe { EvtRender(0, e, EvtRenderEventXml, 0, std::ptr::null_mut(), &mut used, &mut props) };
                let mut buf = vec![0u16; used as usize / 2 + 1];
                let ok = unsafe {
                    EvtRender(
                        0,
                        e,
                        EvtRenderEventXml,
                        (buf.len() * 2) as u32,
                        buf.as_mut_ptr() as *mut _,
                        &mut used,
                        &mut props,
                    )
                };
                if ok != 0 {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    out.push(String::from_utf16_lossy(&buf[..end]));
                }
            }
            unsafe { EvtClose(e) };
        }
    }
    unsafe { EvtClose(q) };
    out
}

/// `<Data Name='NAME'>value</Data>` from an event's XML.
fn data<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    for q in ['\'', '"'] {
        let tag = format!("<Data Name={q}{name}{q}>");
        if let Some(i) = xml.find(&tag) {
            let rest = &xml[i + tag.len()..];
            return rest.find('<').map(|j| &rest[..j]);
        }
    }
    None
}

fn event_id(xml: &str) -> Option<u32> {
    let rest = &xml[xml.find("<EventID")?..];
    let a = rest.find('>')? + 1;
    let b = rest.find("</EventID>")?;
    rest.get(a..b)?.trim().parse().ok()
}

/// A process the writer count knows: its id, start (local ticks), name and bytes written.
struct Proc {
    id: u64,
    start: i64,
    name: String,
    bytes: f64,
}

fn by_id(list: &[Proc]) -> HashMap<u64, Vec<&Proc>> {
    let mut m: HashMap<u64, Vec<&Proc>> = HashMap::new();
    for p in list {
        m.entry(p.id).or_default().push(p);
    }
    m
}

/// The one with this id started closest to `start`, within a second (Windows reuses process ids).
fn find<'a>(m: &HashMap<u64, Vec<&'a Proc>>, id: u64, start: i64) -> Option<&'a Proc> {
    let mut best = None;
    let mut gap = SECOND + 1;
    for p in m.get(&id).into_iter().flatten() {
        let off = (p.start - start).abs();
        if off < gap {
            best = Some(*p);
            gap = off;
        }
    }
    best
}

fn clean(name: &str) -> String {
    let n = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name);
    n.replace('|', "")
}

/// Name -> bytes the ended processes wrote that no report counted yet: each one's total, less its bytes in the
/// snapshot just taken (`now`), else in the last report's (`was`). An end event's name is cut short, so it comes last.
fn ended_writes(ended: &[Proc], started: &[Proc], now: &[Proc], was: &[Proc]) -> HashMap<String, f64> {
    let (now, was, started) = (by_id(now), by_id(was), by_id(started));
    let mut sums: HashMap<String, f64> = HashMap::new();
    for e in ended {
        let seen = find(&now, e.id, e.start).or_else(|| find(&was, e.id, e.start));
        let grew = e.bytes - seen.map_or(0.0, |s| s.bytes);
        if grew <= 0.0 {
            continue;
        }
        let name = match seen {
            Some(s) => s.name.clone(),
            None => match find(&started, e.id, e.start).filter(|o| !o.name.is_empty()) {
                Some(o) => o.name.rsplit('\\').next().unwrap_or("").to_string(),
                None => e.name.clone(),
            },
        };
        *sums.entry(clean(&name)).or_default() += grew;
    }
    sums
}

/// The trace's start (1) and end (2) events: (ended, started). Fields go by name: their order differs between
/// Windows versions.
fn program_events(path: &Path) -> (Vec<Proc>, Vec<Proc>) {
    let (mut ended, mut started) = (Vec::new(), Vec::new());
    for x in events(&path.to_string_lossy(), "*[System[(EventID=1 or EventID=2)]]", true, usize::MAX) {
        let (Some(id), Some(created)) = (data(&x, "ProcessID"), data(&x, "CreateTime")) else {
            continue;
        };
        let (Ok(id), Some(start)) = (id.trim().parse::<u64>(), utc_iso_local_ticks(created.trim())) else {
            continue;
        };
        let name = data(&x, "ImageName").unwrap_or("").to_string();
        match event_id(&x) {
            Some(1) => started.push(Proc { id, start, name, bytes: 0.0 }),
            Some(2) => {
                if let Some(kb) = data(&x, "WriteTransferKiloBytes").and_then(|k| k.trim().parse::<f64>().ok()) {
                    ended.push(Proc { id, start, name, bytes: kb * 1024.0 });
                }
            }
            _ => {}
        }
    }
    (ended, started)
}

/// "programs.etl", or with a number Windows added ("programs_000001.etl").
fn trace_file(name: &str) -> bool {
    let n = name.to_lowercase();
    n.strip_prefix("programs")
        .and_then(|r| r.strip_suffix(".etl"))
        .is_some_and(|m| {
            m.is_empty()
                || m.strip_prefix('_')
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Stops the trace, starts it again and returns the file it had recorded, or None if it wasn't running (the first run,
/// a restart, no administrator rights): a file left from before is then deleted unread. To stop it for good:
/// logman stop HomeWatchPrograms -ets
fn restart_trace(folder: &Path) -> Option<PathBuf> {
    let logman = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
        .join(r"System32\logman.exe")
        .to_string_lossy()
        .into_owned();
    let file = folder.join("programs.etl");
    let read = folder.join("programs-read.etl");
    let _ = fs::remove_file(&read);
    let ran = run(&logman, &["stop", "HomeWatchPrograms", "-ets"]).0 == 0;
    let mut files: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| trace_file(&e.file_name().to_string_lossy()))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    if ran && let Some((_, newest)) = files.first() {
        let _ = fs::rename(newest, &read);
    }
    for (_, f) in &files {
        let _ = fs::remove_file(f);
    }
    let f = file.to_string_lossy();
    run(
        &logman,
        &[
            "start", "HomeWatchPrograms", "-p", "Microsoft-Windows-Kernel-Process", "0x10", "4", "-o", &f, "-mode",
            "Circular", "-max", "64", "-ets",
        ],
    );
    read.exists().then_some(read)
}

/// Which programs wrote the most since the last report, as the JSON list's inside: the top 10 over 1 MB, by name.
/// Each process's bytes written (WriteTransferCount: files, pipes and the network) against the last report's
/// snapshot (one "pid|start|name|bytes" line each); a process started since counts in full. No snapshot yet (the
/// first run) = nothing, as everything since boot would count. A process that ended since the last report is found
/// in the program trace (see restart_trace), whose end event carries its write total.
fn writers(procs: &[Row], snap_file: &Path, dry: bool, folder: &Path) -> String {
    let first = !snap_file.exists();
    let mut was = Vec::new();
    let mut before: HashMap<(u64, i64), f64> = HashMap::new();
    if !first {
        for line in fs::read_to_string(snap_file).unwrap_or_default().lines() {
            let f: Vec<&str> = line.split('|').collect();
            if f.len() != 4 {
                continue;
            }
            let (Ok(id), Ok(start)) = (f[0].parse(), f[1].parse()) else {
                continue;
            };
            let bytes = f[3].trim().parse().unwrap_or(0.0);
            before.insert((id, start), bytes);
            was.push(Proc { id, start, name: f[2].into(), bytes });
        }
    }
    let mut by_name: HashMap<String, f64> = HashMap::new();
    let mut now = Vec::new();
    let mut lines = String::new();
    for p in procs {
        let id = vnum(p.get("ProcessId")).unwrap_or(0.0) as u64;
        let start = cim_ticks(&vstr(p.get("CreationDate"))).unwrap_or(0);
        let bytes = vnum(p.get("WriteTransferCount")).unwrap_or(0.0);
        let name = clean(&vstr(p.get("Name")));
        lines.push_str(&format!("{id}|{start}|{name}|{}\r\n", json_num(bytes)));
        let grew = match before.get(&(id, start)) {
            None => bytes,
            Some(&old) if bytes >= old => bytes - old,
            Some(_) => 0.0,
        };
        if grew > 0.0 {
            *by_name.entry(name.clone()).or_default() += grew;
        }
        now.push(Proc { id, start, name, bytes });
    }
    let tmp = snap_file.with_extension("txt.tmp");
    if fs::write(&tmp, lines)
        .and_then(|_| fs::rename(&tmp, snap_file))
        .is_err()
    {
        let _ = fs::remove_file(&tmp);
    }
    if !dry {
        // After the snapshot, so a process that ends in between is in both and nothing is missed.
        if let Some(trace) = restart_trace(folder) {
            if !first {
                let (ended, started) = program_events(&trace);
                for (k, v) in ended_writes(&ended, &started, &now, &was) {
                    *by_name.entry(k).or_default() += v;
                }
            }
            let _ = fs::remove_file(&trace);
        }
    }
    if first {
        return String::new();
    }
    let mut top: Vec<(String, f64)> = by_name.into_iter().filter(|(_, v)| *v > 1e6).collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.iter()
        .take(10)
        .map(|(k, v)| format!("[{},{}]", json_str(k), json_num(round1(v / 1e6))))
        .collect::<Vec<_>>()
        .join(",")
}

fn csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// A scheduled task's last run (local ticks; 0 if it never ran) and result, from schtasks (dates month first).
fn task_info(name: &str) -> Option<(i64, i64)> {
    let (code, out) = run("schtasks", &["/query", "/tn", name, "/v", "/fo", "csv"]);
    if code != 0 {
        return None;
    }
    let mut rows = out.lines().filter(|l| !l.trim().is_empty());
    let head = csv(rows.next()?);
    let row = csv(rows.next()?);
    let col = |n: &str| {
        head.iter()
            .position(|h| h == n)
            .and_then(|i| row.get(i))
            .cloned()
            .unwrap_or_default()
    };
    let result = col("Last Result").trim().parse().unwrap_or(0);
    // "12/20/2026 7:05:00 AM"; one that never ran shows "11/30/1999 12:00:00 AM" or "N/A".
    let when = col("Last Run Time");
    let p: Vec<&str> = when.split([' ', '/', ':']).filter(|s| !s.is_empty()).collect();
    let n = |i: usize| p.get(i).and_then(|s| s.parse::<i64>().ok());
    let last = match (n(0), n(1), n(2), n(3), n(4), n(5)) {
        (Some(mo), Some(d), Some(y), Some(h), Some(mi), Some(s)) => {
            let half = p.get(6).map(|x| x.to_ascii_uppercase());
            let h = match half.as_deref() {
                Some("PM") if h < 12 => h + 12,
                Some("AM") if h == 12 => 0,
                _ => h,
            };
            ticks(y, mo, d, h, mi, s, 0)
        }
        _ => 0,
    };
    Some((last, result))
}

/// The accounts on a folder's permissions, from icacls.
fn folder_accounts(path: &str) -> Result<Vec<String>, String> {
    let (code, out) = run("icacls", &[path]);
    if code != 0 {
        return Err(format!("icacls can't read {path}"));
    }
    let mut who: Vec<String> = Vec::new();
    for (i, line) in out.lines().enumerate() {
        let l = if i == 0 { line.get(path.len()..).unwrap_or("") } else { line }.trim();
        if let Some(j) = l.find(":(") {
            let w = l[..j].to_string();
            if !who.contains(&w) {
                who.push(w);
            }
        }
    }
    Ok(who)
}

/// Why one check fails (None: fine, or not its time yet). `procs`: (name without .exe, start in local ticks).
fn check(
    k: &serde_json::Value,
    procs: &[(String, i64)],
    con: &WMIConnection,
    booted: bool,
    settled: bool,
    sign_in: Option<i64>,
) -> Result<Option<String>, String> {
    let s = |n: &str| k.get(n).and_then(|v| v.as_str()).map(str::to_string);
    let latest = |n: &str| {
        procs.iter()
            .filter(|(p, _)| p.eq_ignore_ascii_case(n))
            .map(|(_, t)| *t)
            .max()
    };
    let quote = |v: &str| v.replace('\\', "\\\\").replace('\'', "\\'");
    if let Some(svc) = s("service") {
        if !booted {
            return Ok(None);
        }
        let rows = query(con, &format!("SELECT State FROM Win32_Service WHERE Name='{}'", quote(&svc)));
        return Ok(match rows.first() {
            None => Some("service missing".into()),
            Some(r) => {
                let state = vstr(r.get("State")).replace(' ', "");
                (state != "Running").then(|| format!("service {state}"))
            }
        });
    }
    if let Some(p) = s("process") {
        return Ok((settled && latest(&p).is_none()).then(|| "not running".into()));
    }
    if let Some(t) = s("task") {
        if !settled {
            return Ok(None);
        }
        let after = s("after").and_then(|a| latest(&a).map(|at| (a, at)));
        return Ok(match task_info(&t) {
            None => Some("its task is missing".into()),
            Some((last, _)) if sign_in.is_some_and(|si| last < si) => Some("its task didn't run after sign-in".into()),
            Some((last, _)) if after.as_ref().is_some_and(|(_, at)| *at > last) => {
                Some(format!("{} started after its task ran", after.map(|a| a.0).unwrap_or_default()))
            }
            Some((_, r)) if r != 0 && r != 267009 => Some(format!("its task ended with code {r}")),
            _ => None,
        });
    }
    if let Some(u) = s("url") {
        if !booted {
            return Ok(None);
        }
        return Ok(match http("GET", &u, None, Duration::from_secs(15)) {
            Ok(c) if c < 400 => None,
            Ok(c) => Some(format!("not answering (HTTP {c})")),
            Err(e) => Some(format!("not answering ({e})")),
        });
    }
    if let Some(sh) = s("share") {
        if !booted {
            return Ok(None);
        }
        let rows = query(con, &format!("SELECT Path FROM Win32_Share WHERE Name='{}'", quote(&sh)));
        return Ok(match rows.first() {
            None => Some("the share is gone (or file sharing is off)".into()),
            Some(r) => {
                let p = vstr(r.get("Path"));
                s("path")
                    .filter(|want| !want.eq_ignore_ascii_case(&p))
                    .map(|_| format!("the share points at {p}"))
            }
        });
    }
    if let Some(f) = s("folder") {
        let only: Vec<String> = k
            .get("only")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect())
            .unwrap_or_default();
        let other: Vec<String> = folder_accounts(&f)?
            .into_iter()
            .filter(|w| {
                let w = w.to_lowercase();
                !only.iter().any(|o| w == *o || w.ends_with(&format!("\\{o}")))
            })
            .collect();
        return Ok((!other.is_empty()).then(|| format!("also has {} on it", other.join(", "))));
    }
    Ok(None)
}

/// Shows a Windows notice that the hub isn't answering (since `since`, Unix seconds).
fn tell(since: u64) {
    let script = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
         $x = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
         $t = $x.GetElementsByTagName('text'); \
         $t.Item(0).AppendChild($x.CreateTextNode('The hub is not answering')) | Out-Null; \
         $at = [DateTimeOffset]::FromUnixTimeSeconds({since}).LocalDateTime.ToString('h:mm tt'); \
         $t.Item(1).AppendChild($x.CreateTextNode(\"Home watch hasn't reached it since $at. Phone alerts and Home Assistant may be down.\")) | Out-Null; \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show([Windows.UI.Notifications.ToastNotification]::new($x))"
    );
    run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]);
}

/// Sends the report; after 30 minutes of failures, one Windows notice.
fn send(hub: &str, json: &str, folder: &Path) {
    let fail = folder.join("Hub not answering since.txt");
    if matches!(http("POST", hub, Some(json), Duration::from_secs(20)), Ok(c) if c < 400) {
        let _ = fs::remove_file(&fail);
        return;
    }
    // Unix seconds (an older ISO time reads as unreadable, and it starts over).
    let since = match fs::read_to_string(&fail).ok().and_then(|t| t.trim().parse::<u64>().ok()) {
        Some(s) => s,
        None => {
            let n = unix_now();
            let _ = fs::write(&fail, n.to_string());
            n
        }
    };
    let told = folder.join("Told about the hub.txt");
    let told_since = fs::metadata(&told)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .is_some_and(|d| d.as_secs() > since);
    if unix_now().saturating_sub(since) >= 30 * 60 && !told_since {
        tell(since);
        let _ = fs::write(&told, unix_now().to_string());
    }
}

/// `homewatch pc ARGS`: the exit code.
pub fn main(args: &[String]) -> i32 {
    let (mut dry, mut hub, mut checks) = (false, std::env::var("HOMEWATCH_HUB").ok(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry" | "-Dry" => dry = true,
            "--hub" | "-Hub" => hub = it.next().cloned(),
            "--checks" | "-Checks" => checks = it.next().map(PathBuf::from),
            _ => {
                eprintln!("usage: pc [--dry] [--hub http://HUB/report] [--checks FILE]");
                return 2;
            }
        }
    }
    let hub = hub.filter(|h| !h.is_empty());
    if !dry && hub.is_none() {
        eprintln!("Home watch reporter: no hub address. Pass --hub http://hub:8790/report (or set HOMEWATCH_HUB).");
        return 2;
    }
    let folder = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Home watch");
    let _ = fs::create_dir_all(&folder);
    let json = report(dry, checks.unwrap_or_else(|| folder.join("checks.json")), &folder);
    match hub.filter(|_| !dry) {
        Some(h) => send(&h, &json, &folder),
        None => println!("{json}"),
    }
    0
}

fn report(dry: bool, checks_file: PathBuf, folder: &Path) -> String {
    let mut metrics: Vec<(&str, f64)> = Vec::new();
    let mut problems: Vec<(String, String)> = Vec::new();

    // CPU busy/idle ticks since boot, like Linux's /proc/stat (GetSystemTimes: kernel time includes idle).
    let z = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (z(), z(), z());
    unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    let (idle, busy) = (ft(idle), ft(kernel) + ft(user));

    let mut ms: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut ms) } != 0 && ms.ullTotalPhys > 0 {
        metrics.push(("mem", round1(100.0 * (1.0 - ms.ullAvailPhys as f64 / ms.ullTotalPhys as f64))));
    }
    let up_ms = unsafe { GetTickCount64() };
    metrics.push(("uptime_h", round1(up_ms as f64 / 3.6e6)));
    if let Some((free, size)) = space("C:\\") {
        metrics.push(("disk_used_pct", round1(100.0 * (1.0 - free / size))));
        metrics.push(("disk_free_gb", round1(free / GB)));
    }
    let (code, gpu) = run(
        "nvidia-smi",
        &["--query-gpu=temperature.gpu,utilization.gpu,power.draw", "--format=csv,noheader,nounits"],
    );
    if code == 0
        && let Some(l) = gpu.lines().next()
    {
        let g: Vec<f64> = l.split(',').map(|x| x.trim().parse().unwrap_or(0.0)).collect();
        if g.len() >= 3 {
            metrics.extend([("gpu_temp", g[0]), ("gpu_use", g[1]), ("gpu_power", g[2])]);
        }
    }

    let con = WMIConnection::new().ok();
    let storage = WMIConnection::with_namespace_path("ROOT\\Microsoft\\Windows\\Storage").ok();
    let perf = con
        .as_ref()
        .map(|c| {
            query(
                c,
                "SELECT DiskReadBytesPersec, DiskWriteBytesPersec FROM Win32_PerfRawData_PerfDisk_PhysicalDisk WHERE Name='_Total'",
            )
        })
        .unwrap_or_default();
    let disk = perf.first();
    let (rx, tx) = network();

    // Drive checks: drive health, under 10% free, disk errors in Windows' log in the last 2 hours.
    let disks = storage
        .as_ref()
        .map(|c| query(c, "SELECT DeviceId, FriendlyName, HealthStatus, BusType FROM MSFT_PhysicalDisk"))
        .unwrap_or_default();
    for d in &disks {
        let status = match vnum(d.get("HealthStatus")).unwrap_or(0.0) as u32 {
            0 => continue,
            1 => "Warning",
            2 => "Unhealthy",
            _ => "Unknown",
        };
        problems.push((
            format!("health-{}", vstr(d.get("DeviceId"))),
            format!("{} reports {status}", vstr(d.get("FriendlyName"))),
        ));
    }
    let drives = unsafe { GetLogicalDrives() };
    for i in 0..26u8 {
        let letter = (b'A' + i) as char;
        let root = format!("{letter}:\\");
        if drives & (1 << i) == 0 || unsafe { GetDriveTypeW(wide(&root).as_ptr()) } != 3 {
            continue;
        }
        if let Some((free, size)) = space(&root)
            && size > GB
            && free / size < 0.10
        {
            problems.push((
                format!("space-{letter}"),
                format!("{letter}: is under 10% free ({} GB left)", (free / GB).round()),
            ));
        }
    }
    let errors = events(
        "System",
        "*[System[Provider[@Name='disk' or @Name='Ntfs' or @Name='stornvme'] and (Level=1 or Level=2) and TimeCreated[timediff(@SystemTime) <= 7200000]]]",
        false,
        20,
    );
    if !errors.is_empty() {
        problems.push((
            "disk-errors".into(),
            format!("{} disk errors in Windows' log in the last 2 hours", errors.len()),
        ));
    }

    // Drive wear, temperature and uncorrected errors. NVMe drives: their own health log, since Windows' Wear counter
    // is often blank for them. Other drives: Windows' reliability counters.
    let (mut temps, mut wear): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut counters: Option<Vec<Row>> = None;
    for d in &disks {
        let id = vstr(d.get("DeviceId"));
        let nvme = vnum(d.get("BusType")) == Some(17.0);
        if let Some(log) = nvme.then(|| nvme_log(&id)).flatten() {
            temps.push(u16::from_le_bytes([log[1], log[2]]) as f64 - 273.0);
            wear.push(log[5] as f64);
            let media = u64::from_le_bytes(log[160..168].try_into().unwrap_or_default());
            if media > 0 {
                problems.push((
                    format!("drive-errors-{id}"),
                    format!("Drive {id} has {media} errors it couldn't correct. Back it up."),
                ));
            }
            if log[0] & 0x0D != 0 {
                problems.push((
                    format!("drive-warning-{id}"),
                    format!("Drive {id} is warning about itself (spare space low, unreliable or read-only). Back it up."),
                ));
            }
            continue;
        }
        let all = counters.get_or_insert_with(|| {
            storage
                .as_ref()
                .map(|c| {
                    query(
                        c,
                        "SELECT DeviceId, Temperature, Wear, ReadErrorsUncorrected, WriteErrorsUncorrected FROM MSFT_StorageReliabilityCounter",
                    )
                })
                .unwrap_or_default()
        });
        if let Some(r) = all.iter().find(|r| vstr(r.get("DeviceId")) == id) {
            if let Some(t) = vnum(r.get("Temperature")).filter(|t| *t > 0.0) {
                temps.push(t);
            }
            if let Some(w) = vnum(r.get("Wear")) {
                wear.push(w);
            }
            let bad = vnum(r.get("ReadErrorsUncorrected")).unwrap_or(0.0)
                + vnum(r.get("WriteErrorsUncorrected")).unwrap_or(0.0);
            if bad > 0.0 {
                problems.push((
                    format!("drive-errors-{id}"),
                    format!("Drive {id} has {bad} errors it couldn't correct. Back it up."),
                ));
            }
        }
    }
    if let Some(t) = temps.into_iter().reduce(f64::max) {
        metrics.push(("drive_temp", t));
    }
    if let Some(w) = wear.into_iter().reduce(f64::max) {
        metrics.push(("drive_wear", w)); // the hub's drive_wear limit decides
    }

    let procs = con
        .as_ref()
        .map(|c| query(c, "SELECT ProcessId, Name, CreationDate, WriteTransferCount FROM Win32_Process"))
        .unwrap_or_default();

    // Things that must be running (see the top).
    if checks_file.exists() {
        let names: Vec<(String, i64)> = procs
            .iter()
            .map(|p| (clean(&vstr(p.get("Name"))), cim_ticks(&vstr(p.get("CreationDate"))).unwrap_or(0)))
            .collect();
        let sign_in = names
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("explorer"))
            .map(|(_, t)| *t)
            .min();
        let settled = sign_in.is_some_and(|s| now_ticks() - s >= 600 * SECOND);
        let booted = up_ms >= 600_000;
        let list = fs::read(&checks_file).map_err(|e| e.to_string()).and_then(|b| {
            let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
            serde_json::from_slice::<serde_json::Value>(b).map_err(|e| e.to_string())
        });
        match list {
            Err(e) => problems.push(("checks-file".into(), format!("checks.json can't be read: {e}"))),
            Ok(v) => {
                let items = match v {
                    serde_json::Value::Array(a) => a,
                    other => vec![other],
                };
                for k in &items {
                    let name = k.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    let why = match con.as_ref() {
                        Some(c) => check(k, &names, c, booted, settled, sign_in)
                            .unwrap_or_else(|e| Some(format!("couldn't check: {e}"))),
                        None => Some("couldn't check: Windows' management service isn't answering".into()),
                    };
                    if let Some(w) = why {
                        problems.push((format!("down-{name}"), format!("{name}: {w}")));
                    }
                }
            }
        }
    }

    // -Dry keeps its own snapshot, so a test run doesn't take amounts from the real reports, and never touches the trace.
    let snap = if dry {
        std::env::temp_dir().join("home-watch-writers-dry.txt")
    } else {
        folder.join("writers.txt")
    };
    let writers = writers(&procs, &snap, dry, folder);

    let obj = |items: Vec<String>| format!("{{{}}}", items.join(","));
    let m = metrics
        .iter()
        .map(|(k, v)| format!("\"{k}\":{}", json_num(*v)))
        .collect();
    let c = [
        ("disk_read_bytes", disk.and_then(|d| vnum(d.get("DiskReadBytesPersec"))).unwrap_or(0.0)),
        ("disk_write_bytes", disk.and_then(|d| vnum(d.get("DiskWriteBytesPersec"))).unwrap_or(0.0)),
        ("net_rx_bytes", rx),
        ("net_tx_bytes", tx),
    ]
    .iter()
    .map(|(k, v)| format!("\"{k}\":{}", json_num(*v)))
    .collect();
    let p = problems
        .iter()
        .map(|(k, v)| format!("{}:{}", json_str(k), json_str(v)))
        .collect();
    format!(
        "{{\"machine\":\"pc\",\"name\":\"This PC\",\"kind\":\"windows\",\"cpu_ticks\":[{busy},{idle}],\"metrics\":{},\"counters\":{},\"writers\":[{writers}],\"problems\":{}}}",
        obj(m),
        obj(c),
        obj(p)
    )
}
