# Home Watch reporters

Small reporters that tell a home server how each machine is doing: CPU, memory, temperature, storage, drive health,
network and the busiest programs, every 5 minutes, plus any problems the machine itself can see. One Rust program
does it all, with a mode for each kind of machine: Windows PCs, Linux machines and OpenWrt routers, and two Android
apps (TV boxes and phones) that use the same program as their core. No cloud account, nothing else to install.

Up to Dec 2026 this repo was also a Home Assistant add-on that ran the checks and sent the alerts. That add-on is
retired; the git tag `addon-0.27.1` is its last version.

## How to run them

They send a machine's raw counters as JSON every 5 minutes to a program of yours that takes them at `/report`
(the format is below). In the examples, `server.local:8080` stands for that program's address.

A report can also carry `notes`, short `{label: text}` lines for whoever shows the machine (a backup's last run,
say). They are information only, never a problem or an alert, and each report replaces them.

Every reporter is one Rust program, `reporters/homewatch/` (`cargo build --release` there; for a router or access point
cross-build it, for example `cargo zigbuild --release --target aarch64-unknown-linux-musl`). Its modes:
`homewatch pc` on Windows, `homewatch MACHINE NAME` on Linux and OpenWrt, and the Android apps' core (built into each
app by Gradle). The program's own workspace has no other members, so it can also be used from another Rust program by
path: `homewatch::windows::main`, `homewatch::live::main` (with a callback for checks of your own).

### Windows: `homewatch pc`

Copy `homewatch.exe` somewhere permanent, then create a scheduled task from an administrator Command Prompt, every 5 minutes:

```bat
schtasks /Create /TN "Home watch report" /SC MINUTE /MO 5 /RU SYSTEM /TR "conhost.exe --headless C:\Tools\homewatch.exe pc --hub http://server.local:8080/report"
```

Running it as `SYSTEM` means no password is stored, and it is what lets it read the drive's wear and temperature;
as a normal user those two numbers stay empty and everything else still works. It reports as machine `pc`, name
`This PC`. It also does the PC's own drive checks: drive health, any drive under 10% free,
disk errors in Windows' log and errors the drive itself couldn't correct. Each report also says which programs wrote
the most since the last one (top 10 over 1 MB, from each process's bytes written; it keeps a small snapshot,
`writers.txt`, next to `checks.json`): the receiving program can show the day's top writers, an alert for a day of heavy writing names
them, and a program that keeps writing far more than usual gets an alert of its own.

To count programs that ended between two reports too, such as compilers, it keeps a small Windows trace running,
called `HomeWatchPrograms`. It records program starts and ends in `programs.etl`, next to `writers.txt`, never more than
64 MB; each report reads it and starts it afresh. It needs administrator rights (`SYSTEM` has them): without them those
programs are left out and everything else still works. `logman stop HomeWatchPrograms -ets` stops it; the next report
starts it again, so remove the scheduled task first to stop it for good.

`homewatch pc --dry` prints what it would send instead of sending it. If the
hub stops taking reports for 30 minutes, the PC shows a Windows notice of its own.

**Things that must be running.** Put a `checks.json` in `%LOCALAPPDATA%\Home watch\` of the account the task runs
as (or pass `--checks <path>`); each entry that fails becomes an alert `down-<name>`. A missing file means no checks.

```json
[
  {"name": "SSH server", "service": "sshd"},
  {"name": "HDR switcher", "process": "AutoActions"},
  {"name": "GPU undervolt", "task": "GPU undervolt cap", "after": "MSIAfterburner"},
  {"name": "Dashboard", "url": "http://127.0.0.1:3000/"},
  {"name": "File share", "share": "Shared", "path": "C:\\Shared"},
  {"name": ".ssh permissions", "folder": "C:\\Users\\me\\.ssh", "only": ["SYSTEM", "Administrators", "me"]}
]
```

Each entry has a `name` and one of `service`, `process`, `task`, `url`, `share` or `folder`. `task` = it ran since sign-in and ended well (and after the `after` process started, if given); `folder` = nobody
outside `only` has any access to it. Services, URLs and shares get 10 minutes after boot, processes and tasks 10
minutes after sign-in, before they count as down.

### Linux and OpenWrt: `homewatch MACHINE NAME`

```sh
install -m 755 homewatch /usr/local/bin/homewatch
```

Then run it every 5 minutes from cron. On a normal Linux machine, `/etc/cron.d/home-watch`:

```
*/5 * * * * root HOMEWATCH_HUB=http://server.local:8080/report /usr/local/bin/homewatch laptop "Laptop"
```

On OpenWrt, copy it to `/usr/bin/homewatch`, add the same line (without the `root`) to root's crontab with
`crontab -e`, and add `/usr/bin/homewatch` to `/etc/sysupgrade.conf` so a firmware update keeps it. It also sends each
program's share of the CPU, from `/proc`. `--check adguard`, `--check mullvad` and `--check pi` add built-in checks
(AdGuard Home's lists and lookups, a Mullvad WireGuard tunnel, a Raspberry Pi's power and throttling); `homewatch check
NAME` runs one on its own.

### Android TV boxes: `reporters/android-tv/`

An app called Home Watch Reporter for Google TV and Android TV boxes (Android 9 or newer). Install the APK from this repo's
releases (with a sideloading app such as Downloader, or `adb install`), open it, and type the hub's address
(`http://server.local:8080`) and the name the box should have on the hub. It reports every 5 minutes, also
while the box sleeps, and starts again by itself after a restart: memory, swap, storage, network bytes and uptime.

For the CPU and the temperature it needs the box's own system access: turn on network debugging (Settings > System >
Developer options), press **Allow system access** in the app, and answer the box's "Allow USB debugging?" with
*Always allow*. Without it the rest still goes. If
[StreamBox Keeper](https://github.com/ExpertLizard56/streambox-keeper) is on the box, what its screen shows
goes in the notes (its last cleanup, restart and app update, the TV remote), and a TV remote that stops answering is a
problem.

A box can also be set from a computer, without its remote:
`adb shell am broadcast -a io.github.expertlizard56.homewatch.tv.SET -n io.github.expertlizard56.homewatch.tv/.Setup --es hub http://server.local:8080 --es name "Living room box"`
(`--es machine living-room-box` to choose the id too; by default it comes from the name the box had first).

### Android phones: `reporters/android-phone/`

The same app for a phone (package `io.github.expertlizard56.homewatch.phone`): battery level, charging and the charger,
the battery's temperature, memory, storage, network bytes and uptime. A low battery that isn't plugged in is a problem.
Set it on its screen or with the same `adb shell am broadcast` as the TV app, with `phone` in place of `tv`.

Both apps keep only the Android side in Java (reading what Android alone gives, the alarm, the screen); the report itself
is built by the Rust program's core, `libhomewatch.so`, which Gradle builds with the NDK (`-Pabis=x86` for an emulator).

The Linux and Windows modes can be run by hand to see what they send:
`HOMEWATCH_DRY=1 homewatch test "Test"` and `homewatch pc --dry`.

The hub's address has no default. Without `--hub`/`HOMEWATCH_HUB` the reporter says so and stops, rather than guessing.

## What a reporter sends

```
{machine, name, kind, metrics:{...}, counters:{...}, cpu_ticks:[total, idle], procs:[[name, %], ...],
 writers:[[program, MB], ...], problems:{key: msg}, notes:{label: text}}
```

Reporters send **raw counters** (bytes, CPU ticks); the receiver works out the amounts between two reports. `problems`
is how a reporter raises something the numbers don't show (a drive reporting bad health, disk errors in a log).
`kind` is `linux`, `windows`, `android` or `phone`.

## Credit

The reporters send raw counters, the way [Beszel](https://github.com/henrygd/beszel) (MIT) does.

## Licence

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 ExpertLizard56.
