//! homewatch: a Linux machine's report (homewatch MACHINE [NAME]), one check (homewatch check NAME), or on Windows a
//! PC's report (homewatch pc). See lib.rs. Test mode for Linux: HOMEWATCH_ROOT holds a fake machine's files and
//! HOMEWATCH_NOW stands in for the clock.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.first().is_some_and(|a| a == "pc") {
        return ExitCode::from(homewatch::windows::main(&args[1..]) as u8);
    }
    ExitCode::from(homewatch::live::main(&args, &homewatch::no_extra))
}
