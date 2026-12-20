//! Small things every mode uses: awk's numbers, running a program, the clock, JSON text and a plain HTTP POST.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

/// awk's `$n + 0`: the number at the start of the text, 0 if there is none.
pub fn number(s: &str) -> f64 {
    let s = s.trim_start();
    let mut dot = false;
    let end = s
        .char_indices()
        .find(|&(i, c)| {
            let ok = c.is_ascii_digit() || (i == 0 && c == '-') || (c == '.' && !dot);
            dot |= c == '.';
            !ok
        })
        .map_or(s.len(), |(i, _)| i);
    s[..end].parse().unwrap_or(0.0)
}

fn result(o: std::io::Result<Output>) -> (u8, String) {
    match o {
        Ok(o) => (
            o.status.code().map_or(1, |c| c as u8),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// Runs a program: (its exit code, its output). Its error output goes nowhere; one that can't start gives 127.
pub fn run(prog: &str, args: &[&str]) -> (u8, String) {
    let mut c = Command::new(prog);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // No console window of its own (the report runs hidden).
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    result(c.spawn().and_then(Child::wait_with_output))
}

/// Seconds since 1970.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A string as a JSON value, quotes included.
pub fn json_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A number the way the reports write it: whole numbers without decimals, others as they are.
pub fn json_num(x: f64) -> String {
    if x.is_finite() {
        crate::awk_num(x)
    } else {
        "0".into()
    }
}

/// x rounded to one decimal.
pub fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// An http:// address split into (host:port, path).
fn split_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("only http:// addresses: {url}"))?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = if host.contains(':') {
        host.to_string()
    } else {
        format!("{host}:80")
    };
    Ok((host, if path.is_empty() { "/".into() } else { path.into() }))
}

/// One HTTP/1.1 request (http:// only, the home network's hubs): the status code, or why it failed.
pub fn http(method: &str, url: &str, body: Option<&str>, timeout: Duration) -> Result<u16, String> {
    let (host, path) = split_url(url)?;
    let addr = host
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut head = [0u8; 64];
    let n = s.read(&mut head).map_err(|e| e.to_string())?;
    let line = String::from_utf8_lossy(&head[..n]);
    line.split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| "no HTTP answer".into())
}
