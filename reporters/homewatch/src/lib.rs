//! homewatch: every Home watch reporter in one code base, one mode per kind of machine.
//!   homewatch MACHINE [NAME] [--check NAME]...   a Linux machine's report (HOMEWATCH_DRY=1 prints it, else it goes to
//!                                HOMEWATCH_HUB), with the built-in checks named run inside it
//!   homewatch check adguard|mullvad|pi           one check, as Home watch lines
//!   homewatch pc [--dry] [--hub URL] [--checks FILE]   a Windows PC's report (windows.rs)
//!   the Android apps (TV boxes, phones): android.rs builds their report from what the app reads (JNI in jni.rs)
//! A program that embeds it (the router's homewatch, with its VPN site check) passes its own checks as `extra`.

use std::path::{Path, PathBuf};

pub mod adguard;
pub mod android;
pub mod common;
pub mod live;
#[cfg(target_os = "android")]
mod jni;
pub mod mullvad;
pub mod pi;
pub mod report;
#[cfg(windows)]
pub mod windows;

/// Checks a program adds to the built-in ones (by name; None if it has none by that name).
pub type Extra<'a> = &'a dyn Fn(&mut dyn Sys, &Root, &str, &mut String) -> Option<u8>;

/// No extra checks.
pub fn no_extra(_: &mut dyn Sys, _: &Root, _: &str, _: &mut String) -> Option<u8> {
    None
}

/// What the tools need from the machine besides its files, so the tests can stand in for it.
pub trait Sys {
    /// Runs a program and gives (its exit code, its output). Its error output goes nowhere.
    fn run(&mut self, prog: &str, args: &[&str]) -> (u8, String);
    /// The shell's `command -v PROG`: is it on PATH?
    fn exists(&self, prog: &str) -> bool;
    /// `[ -x PATH ]`.
    fn executable(&self, path: &Path) -> bool;
    /// Runs an executable file with no arguments; its output (error output goes nowhere).
    fn run_file(&mut self, path: &Path) -> String;
    /// Unix time.
    fn now(&self) -> u64;
}

/// Where the machine's files are: "" on the machine itself, a folder holding a fake one in tests.
pub struct Root(pub String);

impl Root {
    /// An absolute path ("/proc/stat") inside the root.
    pub fn p(&self, abs: &str) -> PathBuf {
        PathBuf::from(format!("{}{abs}", self.0))
    }
}

/// awk's default field split (runs of spaces, tabs and newlines; none empty).
pub fn fields(s: &str) -> Vec<&str> {
    s.split([' ', '\t', '\n'])
        .filter(|f| !f.is_empty())
        .collect()
}

/// The shell's `$(...)`: trailing newlines dropped.
pub fn chomp(s: &str) -> &str {
    s.trim_end_matches('\n')
}

/// A whole number the way awk prints one (no decimals when it has none).
pub fn awk_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// The shell's `$(( ... ))` reading a value: a number, or a variable name (unset here, so 0); anything else stops
/// the script (Err).
pub(crate) fn arith(s: &str) -> Result<i64, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().map_err(|_| ());
    }
    let mut b = s.bytes();
    let first = b.next().unwrap();
    if (first.is_ascii_alphabetic() || first == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Ok(0);
    }
    Err(())
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's days_from_civil).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `date -u -d @SECS +%Y-%m-%dT%H:%M:%S`.
pub(crate) fn utc_stamp(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let s = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// `date -u -d "YYYY-MM-DD hh:mm[:ss]" +%s` (busybox also takes a date alone); None where date would fail.
pub(crate) fn parse_utc(s: &str) -> Option<i64> {
    let (date, time) = match s.split_once(' ') {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let num = |t: &str, len: usize| -> Option<i64> {
        (t.len() == len && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok())?
    };
    let mut d = date.split('-');
    let (y, m, day) = (num(d.next()?, 4)?, num(d.next()?, 2)?, num(d.next()?, 2)?);
    if d.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let (mut hh, mut mm, mut ss) = (0, 0, 0);
    if let Some(t) = time {
        let mut p = t.split(':');
        hh = num(p.next()?, 2)?;
        mm = num(p.next()?, 2)?;
        if let Some(x) = p.next() {
            ss = num(x, 2)?;
        }
        if p.next().is_some() || hh > 23 || mm > 59 || ss > 60 {
            return None;
        }
    }
    Some(days_from_civil(y, m, day) * 86400 + hh * 3600 + mm * 60 + ss)
}

/// `homewatch ARGS`: the report, or `check NAME`. Output goes to `out`; the result is the exit code.
pub fn run(
    sys: &mut dyn Sys,
    root: &Root,
    args: &[String],
    env: &report::Env,
    out: &mut String,
    extra: Extra,
) -> u8 {
    match args {
        [c, name] if c == "check" => check(sys, root, name, out, extra).unwrap_or_else(|| {
            eprintln!("homewatch: no check called {name}");
            2
        }),
        _ => report::report(sys, root, args, env, out, extra),
    }
}

/// A built-in check by name, its lines into `out`; None if there's no such check.
pub fn check(sys: &mut dyn Sys, root: &Root, name: &str, out: &mut String, extra: Extra) -> Option<u8> {
    Some(match name {
        "adguard" => adguard::check(sys, root, out),
        "mullvad" => mullvad::check(sys, root, out),
        "pi" => pi::check(sys, root, out),
        _ => return extra(sys, root, name, out),
    })
}
