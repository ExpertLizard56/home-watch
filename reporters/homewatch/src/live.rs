//! The real machine for the Linux modes (Sys), and the program's start: what an embedding program's main calls too.

use std::io::Write;
use std::path::Path;

use crate::{Extra, Root, Sys, report::Env, run};

pub struct Live {
    pub now: Option<u64>,
}

impl Sys for Live {
    fn run(&mut self, prog: &str, args: &[&str]) -> (u8, String) {
        crate::common::run(prog, args)
    }

    fn exists(&self, prog: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| self.executable(&d.join(prog))))
    }

    fn executable(&self, path: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            path.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            path.is_file()
        }
    }

    fn run_file(&mut self, path: &Path) -> String {
        crate::common::run(&path.to_string_lossy(), &[]).1
    }

    fn now(&self) -> u64 {
        self.now.unwrap_or_else(crate::common::unix_now)
    }
}

/// `homewatch ARGS` on a Linux machine, settings from the environment (HOMEWATCH_DRY, HOMEWATCH_HUB, and for tests
/// HOMEWATCH_ROOT and HOMEWATCH_NOW); the exit code.
pub fn main(args: &[String], extra: Extra) -> u8 {
    let root = Root(std::env::var("HOMEWATCH_ROOT").unwrap_or_default());
    let mut sys = Live {
        now: std::env::var("HOMEWATCH_NOW")
            .ok()
            .and_then(|n| n.parse().ok()),
    };
    let env = Env {
        dry: std::env::var_os("HOMEWATCH_DRY").is_some_and(|v| !v.is_empty()),
        hub: std::env::var("HOMEWATCH_HUB").ok(),
    };
    let mut out = String::new();
    let code = run(&mut sys, &root, args, &env, &mut out, extra);
    let _ = std::io::stdout().write_all(out.as_bytes());
    code
}
