//! The Mullvad tunnel for VPN sites, for Home watch (/etc/homewatch.d/mullvad): which server, and a problem when
//! it's down or just failed over. Switched off (from the Network hub's page): just says so.

use std::fs;

use crate::{Root, Sys, arith, chomp, fields};

pub fn check(sys: &mut dyn Sys, root: &Root, out: &mut String) -> u8 {
    if root.p("/etc/vpn-sites/off").is_file() {
        out.push_str("note Mullvad: switched off (VPN sites go out normally)\n");
        return 0;
    }
    let (_, srv) = sys.run("uci", &["-q", "get", "network.mullvad_peer.description"]);
    let srv = chomp(&srv);
    let (_, wg) = sys.run("wg", &["show", "mullvad", "latest-handshakes"]);
    let hs = wg
        .split('\n')
        .next()
        .and_then(|l| fields(l).get(1).copied())
        .unwrap_or("");
    let now = sys.now() as i64;
    let Ok(h) = arith(if hs.is_empty() { "0" } else { hs }) else {
        return 2;
    };
    if hs.is_empty() || hs == "0" || now - h > 300 {
        out.push_str(&format!(
            "problem mullvad-down Mullvad isn't connected (server {srv}): VPN sites won't open until it is\n"
        ));
    } else {
        out.push_str(&format!("note Mullvad: {srv} (Chicago), connected\n"));
    }
    let f = root.p("/etc/vpn-sites/mullvad/last-switch");
    if f.is_file() {
        let text = fs::read_to_string(&f).unwrap_or_default();
        // read -r t old new: the first line's first two words, then the rest.
        let line = text
            .split('\n')
            .next()
            .unwrap_or("")
            .trim_matches([' ', '\t']);
        let (t, rest) = line.split_once([' ', '\t']).unwrap_or((line, ""));
        let rest = rest.trim_start_matches([' ', '\t']);
        let (old, new) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
        let new = new.trim_start_matches([' ', '\t']);
        let Ok(t) = arith(t) else {
            return 2;
        };
        if now - t < 900 {
            out.push_str(&format!(
                "problem mullvad-switched Mullvad server {old} stopped answering; the router switched to {new}\n"
            ));
        }
    }
    0
}
