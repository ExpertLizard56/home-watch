# Old entry point, kept so a scheduled task made for the PowerShell reporter keeps working: the report is now
# `homewatch pc` (homewatch\src\windows.rs). Build it with `cargo build --release` in homewatch\, then point the
# task at homewatch.exe pc --hub ... and delete this file.
& (Join-Path $PSScriptRoot 'homewatch\target\release\homewatch.exe') pc @args
exit $LASTEXITCODE
