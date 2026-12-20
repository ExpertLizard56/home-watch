# Home Watch

A Home Assistant add-on that checks the services on your home network and tells your phone when something is wrong.

It runs its own checks (a ping, a port, a web page, DNS, a backup that should have called in), reads the problems your
other programs write down, shows a page in Home Assistant, and leaves every notice in Home Assistant's notifications and
sends it to your phone. It needs no cloud account and nothing extra installed.

Up to 0.26.0 it also collected each machine's health itself (cards, graphs, limits, system logs). That part is gone:
another program now does that job and Home Watch reads the result. The git tag `addon-0.26.0` is the last version with it.

## What you get

- One place that raises alerts: your own checks, the problems other programs write, and parts of other apps that broke.
- A page for each check, with graphs for a day, a week, a month or a year, % up and its outages.
- Every check's latest results as bars, one per check like Uptime Kuma's (yellow = failed, retries left).
- Home Watch's own log to download: today, 3, 7, 30 days or everything kept.
- A notice at most once a day per problem; a problem that clears can alert again if it comes back.
- A **Checks** screen to add, change, reorder and remove service checks without a restart: ping, TCP port, HTTP, DNS, a
  dynamic-DNS name still matching your public IP, "one of my machines reported lately" (and, given its address, still on
  the network), a note a reporter sends, and push checks (see below). The list is still a plain JSON file if you prefer
  to edit it by hand.
Everything is kept in `/share/home-watch` as plain files: each check's history (12
months kept), the check list, the settings, and a log.

## Install

1. Settings → Add-ons → Add-on Store.
2. The three dots at the top right → **Repositories**, paste `https://github.com/ExpertLizard56/home-watch`, and add it.
3. Install **Home watch** and start it.

It opens from the sidebar as **Home watch**, or at `http://<your-home-assistant>:8790`.

On the add-on's **Info** tab, turn on **Watchdog** (Home Assistant restarts Home Watch if it hangs or crashes) and, if
you want it, **Auto update**.

Home Assistant builds it on the machine it runs on. It fits `aarch64` (64-bit Raspberry Pi) and `amd64` (PCs and VMs).

## First run

**Phone notices.** Every notice is left in Home Assistant's notifications (the bell in the sidebar) and then sent to
every phone: each notify service whose name starts with `mobile_app_`, which is every phone signed in to the Home
Assistant app. Run without Home Assistant, notices only go to Home Watch's log.

To silence the phones for a while, write the time to start again in `/share/phone-quiet-until.txt`, as an ISO time with
a zone:

```
2026-11-16T12:00:00-05:00
```

Until then notices still appear in Home Assistant but no phone gets them. Delete the file to end the quiet early; a
missing file, text that is not a time, or a time with no zone all mean not quiet.

**`/share/home-watch/settings.json`** is where your own names go. Every
key is optional, so a missing file is normal; restart the add-on after editing it.

```json
{
  "problems": "/share/problems",
  "machines_url": "http://192.168.1.10:8774/api/health",
  "allowed_networks": ["192.168.1.", "127."]
}
```

- `problems` is the folder your other programs write their problems in (see "Problems from other programs").
- `machines_url` is where the machine and note checks get the machines from (see "Machine and note checks").
- `allowed_networks` lists the address prefixes allowed to open the page. Push checks don't use it:
  their code is the password, so a job can report from any address, other add-ons included.

**`/share/home-watch/monitors.json`** is the service check list. The page's **Checks** screen (below) is the main way
to change it: it writes the file for you, keeps each check's `id`, and the running checks pick the change up without a
restart. The file is still plain JSON, one check per line, so editing it by hand and restarting works too. On a
hand-edited list the add-on only writes it back to add a missing `id` (and an `app` for a self-heal check that has
none):

```json
[
  {"id": 1, "name": "Router", "group": "Devices", "type": "ping", "host": "192.168.1.1", "every": 60, "retries": 2},
  {"id": 2, "name": "NAS web page", "group": "Services", "type": "http", "url": "http://192.168.1.10/", "every": 60, "retries": 2},
  {"id": 3, "name": "Nightly backup", "group": "Housekeeping", "type": "push", "every": 7200, "retries": 0},
  {"id": 4, "name": "Workstation", "group": "Devices", "type": "machine", "machine": "pc", "host": "192.168.1.30", "quiet": 900, "every": 60, "retries": 2},
  {"id": 5, "name": "Backup result", "group": "Housekeeping", "type": "note", "machine": "pc", "label": "Backup", "bad_text": "failed", "every": 300, "retries": 1}
]
```

`id` is a whole number that identifies the check. Its history, uptime, outages and push code all live under that id, so
the `name` is only the label shown on the page and in alert text: **rename a check as often as you like, but never
change or reuse its `id`**. A check with no `id` gets the next free number on start, and the list is written back with
it; the add-on also moves history and push codes that were kept under the old name to the id, so an upgrade loses
nothing. Two checks with the same `id` is an error: the second one is logged and skipped.

`every` is seconds between runs; `retries` is how many failures in a row make it down. `"off_ok": true` shows a device
that is simply switched off as grey "off" instead of down. 

A `machine` check watches a machine `machines_url` knows: it is down when that machine has not reported for `quiet`
seconds (900 by default) or has a problem in its report. Give it a `host` (the machine's address) and it also pings
that address every round, the way a `ping` check does, so one check covers both questions: is it on the network, and is
its reporter still sending. It is then down with `Not on the network` when the address does not answer, and down with
`On the network, but its reporter stopped sending` when the address answers but the report is stale. Its response time
is the ping time. Without `host` the check only watches the reports.

A `note` check watches a note a machine sends in its report: `label` names the note exactly,
and `good_text` and/or `bad_text` are plain text matched anywhere in it, ignoring case. It is up when the note is there
and holds the good text (if set) and not the bad text (if set); `bad_text` is checked first, so "not answering" can be
down while "answering" is up. The detail quotes the note's text. A note check is down when its machine has not
reported for the machine check's default quiet time (900 s).

An `http` check counts any 200-299 answer as up; add `"expect": 204` (or another code) to require exactly that status.
`"heal": true` with an `"app"` makes the check a candidate for self-heal: Home Assistant runs
`script.home_watch_heal_<app>` when it goes down or comes back. A self-heal check with no `app` gets one made from its
name on start, so renaming it later still calls the same script.

The example list in `addon/monitors.json` in this repository has one of every type.

## The Checks screen

Open **Checks** on the page (the button at the top right of the overview). It is the main way to change the list:

- the checks in the order the page shows them, with their group, type and state, and buttons to move one up or down,
  edit it, or remove it. Removing asks first and deletes that check's stored history too;
- an Add/Edit form that shows only the fields the chosen type uses, each with a one-line hint, and says what is wrong
  next to the field before anything is saved;
- after saving a push check, the URL to call and a one-line `curl` example, with a button to make a new code (the old
  URL then stops working);
- for a machine check, a picker of the machines that have reported (or type an id for one that has not), an optional
  address to ping too, and the quiet time. It is green only when the device answers the ping (if a host is set) **and**
  its reporter has sent within the quiet time;
- for a note check, the same picker of reported machines, the note's exact label (suggested from that machine's current
  notes once it is picked), and the good or bad text to look for. It is green only when the machine has reported lately
  and its note says the right thing;

Changing checks is only allowed from Home Assistant's panel (the sidebar), because that is signed in. Opening the page
on port 8790 still shows everything, but refuses a change. Saving writes `monitors.json` at once and the running checks
pick it up without a restart; the hidden `id` of an edited check is kept, and a new check gets a new one that is never
reused.

## Problems from other programs

Any program on the same machine can raise an alert by adding lines to a file of its own in the `problems` folder,
`<program>.jsonl`, one JSON object per line, one line per change:

```
{"t": 1797730850, "part": "backups", "key": "nas-full", "state": "problem", "name": "NAS", "msg": "Disk is 93% full"}
{"t": 1797734450, "part": "backups", "key": "nas-full", "state": "cleared"}
{"t": 1797734450, "part": "radios", "key": "zigbee", "state": "hold", "msg": "The USB stick is unplugged"}
```

`key` names the problem; a `cleared` line with the same `key` ends it. `name` is the notice's title and `msg` its text. A
`hold` line asks self-heal to leave the app called `key` alone for 15 minutes. Home Watch reads the files every minute,
shows what is open and sends one notice a day per problem.

## Machine and note checks

These need a program that collects the machines' reports. `machines_url` is its address, answering with

```json
{"machines": {"nas": {"name": "NAS", "last": 1797730850, "problems": {}, "notes": {"Backup": "finished 02:10"}}}}
```

`last` is when the machine last reported, in seconds since 1970. Without `machines_url` every other check still works.

## Reporters

These send a machine's raw counters as JSON every 5 minutes to a program of yours that takes them at `/report`. Since
0.27.0 that is no longer Home Watch itself. In the examples, `homeassistant.local:8790` stands for that program's address.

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
schtasks /Create /TN "Home watch report" /SC MINUTE /MO 5 /RU SYSTEM /TR "conhost.exe --headless C:\Tools\homewatch.exe pc --hub http://homeassistant.local:8790/report"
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
*/5 * * * * root HOMEWATCH_HUB=http://homeassistant.local:8790/report /usr/local/bin/homewatch laptop "Laptop"
```

On OpenWrt, copy it to `/usr/bin/homewatch`, add the same line (without the `root`) to root's crontab with
`crontab -e`, and add `/usr/bin/homewatch` to `/etc/sysupgrade.conf` so a firmware update keeps it. It also sends each
program's share of the CPU, from `/proc`. `--check adguard`, `--check mullvad` and `--check pi` add built-in checks
(AdGuard Home's lists and lookups, a Mullvad WireGuard tunnel, a Raspberry Pi's power and throttling); `homewatch check
NAME` runs one on its own.

### Android TV boxes: `reporters/android-tv/`

An app called Home Watch Reporter for Google TV and Android TV boxes (Android 9 or newer). Install the APK from this repo's
releases (with a sideloading app such as Downloader, or `adb install`), open it, and type the hub's address
(`http://homeassistant.local:8790`) and the name the box should have on the hub. It reports every 5 minutes, also
while the box sleeps, and starts again by itself after a restart: memory, swap, storage, network bytes and uptime.

For the CPU and the temperature it needs the box's own system access: turn on network debugging (Settings > System >
Developer options), press **Allow system access** in the app, and answer the box's "Allow USB debugging?" with
*Always allow*. Without it the rest still goes. If
[StreamBox Keeper](https://github.com/ExpertLizard56/streambox-keeper) is on the box, what its screen shows
goes in the notes (its last cleanup, restart and app update, the TV remote), and a TV remote that stops answering is a
problem.

A box can also be set from a computer, without its remote:
`adb shell am broadcast -a io.github.expertlizard56.homewatch.tv.SET -n io.github.expertlizard56.homewatch.tv/.Setup --es hub http://homeassistant.local:8790 --es name "Living room box"`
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

## Push checks

For something that cannot be pinged but can run a command: a nightly backup that should check in, a cron job on a
machine without a reporter.

```json
{"id": 3, "name": "Nightly backup", "group": "Housekeeping", "type": "push", "every": 7200, "retries": 0}
```

Add it on the Checks screen (or in the file, then restart), and copy the push path it shows. Call it when the job
finishes, from anywhere on your home network:

```sh
curl "http://homeassistant.local:8790/api/push/<code>?status=up&msg=backup%20done"
```

No news for longer than `every` seconds (plus a 30-second grace) makes the check down; send `status=down` to report a
failure. The codes are made when a push check is added and kept in `/share/home-watch/push-codes.json` under each
check's id, not in `monitors.json`; the Checks screen and the check's own page both show the push path to copy. The path
carries the code, not the name, so renaming the check does not change it, and the Checks screen can make a new code.

## What it needs

- Home Assistant OS or Home Assistant Supervised: Home Watch is an add-on, and it keeps its files in the `share` folder.
  Home Assistant Container has no add-ons.
- Host networking, so other devices can reach port 8790. Only the private address ranges may open the page by default (`allowed_networks` in `settings.json`); a push check's call is let in by its code instead.
- No internet access of its own. It only makes the connections your checks ask for, and leaves its notices in Home
  Assistant.

## Credit

The reporters send raw counters, the way [Beszel](https://github.com/henrygd/beszel) (MIT) does. The check
types, their retry rules, the strip, uptime and outage figures, and the push URL shape follow
[Uptime Kuma](https://github.com/louislam/uptime-kuma) (MIT). Details are at the top of `addon/watch.py`.

## Licence

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 ExpertLizard56.
