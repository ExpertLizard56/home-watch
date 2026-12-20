# Home Watch

Home Watch is a Home Assistant add-on that checks the services on a home network and is the one place that raises
alerts: from its own checks, from the problem lines other programs write, and from other apps' part lists. It leaves
each notice in Home Assistant, sends it to the phones, and serves a page. Its files are plain files in
`/share/home-watch`, and it is MIT licensed. Machine health (cards, graphs, limits, writers, syslog) left in 0.27.0; tag
`addon-0.26.0` is the last version with it.

`README.md` is for whoever installs it. This file is for whoever changes it.

A Rust port of the add-on (same files, checks and page) is `backstage watch` in the pi-tools repo
(services/backstage/src/watch/); a change to the file formats or check rules belongs in both. `reporters/` is used by both.

## Layout

`addon/` is the add-on: one container on `python:3.13-alpine`, which `addon/Dockerfile` starts as `python -u /watch.py`.
That base image is published for aarch64 and amd64, which is why `config.yaml` can list both without a `build.yaml`
(Home Assistant dropped armv7 in 2025.12).

- `watch.py` — reads the problem lines every minute, sends the alerts, serves the page and the JSON API.
- `problems.py` — the problem lines (`read`) and the machines another program knows (`machines`).
- `services.py` — the service checks from `monitors.json`: the checks themselves, their status and retry rules, the
  event and per-check CSVs, beats.json, uptime/bars/outages, the push codes and self-heal.
- `parts.py` — part health: polls other apps' own part lists (settings.json `part_health`) every round and sends one
  notice when a part turns broken and one when it works again.
- `page.html` — the page: one file, plain SVG, no libraries. Three views (everything, one check, the
  checks editor), routed by the URL fragment (`#check:<id>`, `#checks:`).
- `config.yaml` — the add-on's metadata and its few options (see version bumps), and the
  Dockerfile's `HEALTHCHECK` (`GET /health` on 8790) is how Home Assistant's watchdog restarts a hung add-on. `settings.example.json` and
  `monitors.json` are generic examples; `services.py` copies `monitors.json` into a data folder that has no check list
  yet, and never over one that is already there.
- `reporters/` — what the other machines run, one Rust program with modes since Dec 20, `homewatch/` (own workspace;
  lib.rs lists the modes): `live.rs` + `report.rs` Linux/OpenWrt (`homewatch MACHINE NAME [--check adguard|mullvad|pi]`;
  Router Tools' homewatch is this crate plus its vpn-sites check through the `Extra` callback), `windows.rs` the PC
  (`homewatch pc`, also `backstage report pc` in Pi Tools), `android.rs` + `jni.rs` the apps' core (`Core.report`: raw
  readings, the last process snapshot, /proc/meminfo and tab-separated facts in; "JSON\nsnapshot" out).
  `android.gradle` builds it into each app (cargo rustc cdylib with the NDK, `-Pabis`). `pc.ps1` is only a shim to
  `homewatch.exe pc` until the PC's task is pointed at the exe. And
  `android-tv/`, Home Watch Reporter, the app for TV boxes (Gradle, Java, no AndroidX; package `io.github.expertlizard56.homewatch.tv`).
  `Report.build` gathers and `Core.report` (Rust) builds the JSON: `Report.COMMAND` (CPU ticks, load, temperature, whole-drive bytes
  read/written, every process's CPU time; the core parses it and works out the busiest programs from `procs.snap` in
  the app's files) runs through `Root` (su, on a rooted box: everything) or else `SelfAdb`, the box's own ADB (no
  sensors or drive counters; thermal service temperature), each only once the person allowed it on the screen
  (Allow root / Allow system access, or Setup `--ez root true`): unasked, the question comes up over whatever is on.
  Plus a `drive-write` problem (cache dir refuses a write), StreamBox Keeper's status (its read-only provider `content://io.github.expertlizard56.streamingboxkeeper.status`,
  rows `name`/`value`) as notes and a `tv-remote` problem; with root, a "Thread" note (`ThreadNet`, from `cmd thread_network ot-ctl`: router state, direct link to the leader, border routing; ends "border routing on" when all is well, which Home Watch's note checks look for; no note on a box without Thread); `Alarm` every 5 minutes with `setExactAndAllowWhileIdle`;
  `Start` after boot and updates; `Setup` (DUMP-protected broadcast) sets it over adb; `MainActivity` is the one screen.
  Checks: Build: `./gradlew :app:assembleDebug` in that folder.
  Its own `versionCode`/`versionName` in `app/build.gradle`, bumped for each APK released; the add-on's version is
  separate. Released as a GitHub release tagged `tv-<version>` with the APK attached; boxes with StreamBox Keeper
  update it from this repo's newest release (it's one of StreamBox Keeper's known apps), so that release must be
  the newest one, with only that one APK.
  `android-phone/`, the same app for phones (package `io.github.expertlizard56.homewatch.phone`, kind "phone"): no SelfAdb or
  Box Keeper; a `battery` fact gives the core metrics battery/charging/temp (battery temperature), a "Battery" note in words and a
  `battery-low` problem (15% or under, unplugged); asks for ACCESS_LOCAL_NETWORK on Android 17+. Same checks; not released
  on GitHub yet (a phone release must not become the newest release while boxes update from it).
- Root files: `README.md`, `LICENSE` and `repository.yaml` (makes this repo addable as an add-on repository).

## How it works

### Problem lines

`settings.json`'s `problems` is a folder; each program writes its own `<part>.jsonl` there, one JSON object per change:

```
{"t": 1797730850, "part": "backups", "key": "nas-full", "state": "problem", "name": "NAS", "msg": "Disk is 93% full"}
{"t": 1797734450, "part": "backups", "key": "nas-full", "state": "cleared"}
{"t": 1797734450, "part": "radios", "key": "zigbee", "state": "hold", "msg": "The USB stick is unplugged"}
```

`state` is `problem` (open, or its text changed), `cleared`, or `hold` (self-heal leaves the app `key` alone for 15 minutes
from `t`; said again while it applies). Open problems are whatever the last line per key says, so a file is the whole
state. A line that does not parse (one still being written) is skipped. Files are re-read only when they change.

### Machines

`machines_url` answers `{"machines": {"<id>": {"name", "last", "problems", "notes"}}}`. Only `machine` and `note`
checks use it. It is asked at most once a minute and the last answer is kept when it fails.

### What a reporter sends

The reporters in `reporters/` post this to another program's `/report`, every 5 minutes. Nothing here
takes it.

```
{machine, name, kind, metrics:{...}, counters:{...}, cpu_ticks:[total, idle], procs:[[name, %], ...],
 writers:[[program, MB], ...], problems:{key: msg},
 notes:{label: text}, hold_heal:{app: why}}
```

Reporters send **raw counters**; the receiver works out the amounts. `problems` is how a reporter raises something the
numbers don't show (a drive reporting bad health, disk errors in a log). `notes` is `{label: text}`, short information
lines, never a problem.

### The data folder

Everything lives in `/share/home-watch` (`HOME_WATCH_DATA` moves it), as plain files:

- `services/<year-month>.csv` — one row per check state change (time, id, status, detail). Uptime and the outage list
  are worked out from these.
- `checks/<year-month>.csv` — one row per check every 5 minutes (id, checks passed, average response ms): the
  response-time graph. Both service folders keep 12 months.
- `beats.json` — the page's bars, Uptime Kuma's heartbeat bar: each check's last 100 results ([time, state, detail,
  ms]; up, pending = failed with retries left (yellow), down, off), written with the checks file every 5 minutes.
- `state.json` — which alerts were sent and when; written when it changes and on SIGTERM.
- `parts.json` — part health's last answer per app and part (broken, reason), so a restart sends nothing twice.
- `log.txt` — the add-on's own log (it also goes to stdout).
- `monitors.json` — the check list (below); `settings.json` — the house's own names and numbers (below).
- `push-codes.json` — the push checks' codes, `{"<check id>": "<code>"}`, written whole at 0600.
- `removed-ids.json` — the ids of checks taken off the Checks screen, so a new check never takes one even though the
  removed check's history rows are gone.

Once a day the add-on drops the months each folder does not keep.

### Settings

`/share/home-watch/settings.json` is read when the add-on starts. Every key is optional; `settings.example.json` shows the shape with
made-up values.

- `problems` — the folder of problem lines; `machines_url` — the machines (both above). Missing = none.
- `allowed_networks` — the address prefixes allowed to open the page (push calls skip it). Default: the private ranges and
  Home Assistant's ingress. A missing or empty list falls back to that default, so a typo cannot lock the page out.
- `heal_script` — the Home Assistant script self-heal calls, with `{app}` filled in per check (default
  `script.home_watch_heal_{app}`). A value with no `{app}` is refused out loud, since it would call one script for every
  app.
- `part_health` — `[{"name": "<app>", "url": "<its part list>"}]`: apps that serve a JSON object with a `parts` (or
  `sources`) list of `{"name", "broken", "reason"}`. Each part that turns broken sends one notice, titled with the app's
  name, `<part>: <reason>`; one more says `<part> is working again`. Nothing repeats while it stays broken; an unsent
  notice is tried again next round; an app that cannot be reached sends nothing (that is a service check's job).

Nothing in `settings.json` is a secret, but it is one house's own list, so it stays out of git — as does the real
`monitors.json`.

### Service checks

`monitors.json` is a plain list, one check per line, read at start. Each check has an `id`: a whole number, unique and
never reused. Everything kept about a check is under that id — its state, history, outages, push code and pushes — so
`name` is only the label shown on the page and used in alert and self-heal text. Renaming a check therefore loses
nothing; changing or reusing its id would. Each check also has optional `group`, a `type`, `every` (seconds between
runs), `retries` (failures in a row before it counts as down) and whatever its type needs:

- `ping` (`host`), `port` (`host`, `port`), `http` (`url`, 200-299 counts; optional `good_text`/`bad_text` the page's
  first 64 KB must or must not hold, read the way a note check reads them), `dns` (`name_to_look_up`, `server`, `port`).
- `dyndns` (`hostname`): asks a public IP-echo service for the network's real address and compares it with what the
  name resolves to. It never touches whatever updates the name. If the echo service itself fails, the check says up —
  a hiccup there must not be reported as a DNS problem.
- `machine` (`machine`): a machine from `machines_url` reported within `quiet` seconds (900 by default) and has no
  problem in its report. An optional `host` makes it ping that address every round the way a `ping` check does, so one
  check covers both questions: down with "Not on the network" when the address does not answer (honouring `retries`),
  down with "On the network, but its reporter stopped sending" when it answers but the report is stale, up when both
  are fine. Its response time is then the ping's; without `host` it only watches the reports.
- `note` (`machine`, `label`, and `good_text` and/or `bad_text`): a note in a machine's report says
  what it should. `label` names the note exactly, and its text is matched as a plain, case-insensitive substring:
  `bad_text` first, so "not answering" can be bad while "answering" is good, then `good_text`. Up when the note is there
  and matches; down otherwise, quoting the note's text (cut to 120 characters), with "No note called <label>" when it is
  missing, or "<machine> hasn't reported for N minutes" when the report is older than the machine check's default 900 s.
- `push`: something else calls `/api/push/<code>?status=up&msg=...`; silence longer than `every` (plus 30 s) is down.

Other fields: `off_ok: true` turns "not answering" into a grey `off` instead of `down`, and it is not counted against
uptime (a device switched off at the wall is normal).
`heal: true` (with `app` naming what to restart) makes the check a candidate for self-heal.

A failing check is `pending` until it has failed `retries` more times in a row, then `down` — the rules Uptime Kuma
uses, along with the push URL shape and the strip. A check only writes a row to `services/` when its state changes, so
uptime is cheap to work out and the file stays small.

The upgrade is automatic on start: a check with no `id` gets the next free number (one past every id the list, the
codes and the stored rows already hold) and `monitors.json` is written back with it, atomically, keeping the order and
every other field. Name-keyed data moves to that check's id in the same start — the code in `push-codes.json`, and the
`id` column of `services/` and `checks/` — so an existing install keeps all its history and every push code. It happens
once: a second start changes nothing. A duplicate id is an error logged by the check's name, and the later check is
skipped, never merged.

### The Checks screen

`GET /api/checks` gives the page every check as the form edits it, the groups in use, the machines that have reported and
whether the request may change anything. The changes themselves are `POST /api/checks/save`, `/remove`, `/move` (by
-1/+1) and `/code` (a new push code); all four are refused unless the request carries Home Assistant's
`X-Remote-User-Id` header, which the Supervisor adds to ingress requests and strips from anything a client sent, so the
add-on's own port can view the list but not change it. `services.validate` checks every field and returns field -> a
sentence for the form; `services.save_check` writes `monitors.json` whole (an edit keeps its id, a new check gets the
next free one) and puts the new list in front of the running checks at once. Removing a check drops its code and its
rows in `services/` and `checks/`, and keeps its number in `removed-ids.json`. An `http` check's `expect` names one exact
status instead of any 200-299. On start, a `heal` check with no `app` gets its name's slug written in as `app`, so a
later rename still calls the same self-heal script. A `note` check's form picks a reported machine, then
suggests that machine's current note labels.

### Push codes

The codes are **not** in `monitors.json`: that list is a plain file anyone may copy or commit, and a code in it would be
a secret in git. They live in `push-codes.json` in the data folder (0600, written whole), which is why replacing the
check list never loses them. A push check with no code gets one made (`secrets.token_hex(16)`) and a log line that
names the check, never the code. A list still carrying a code in a `"token"` field is migrated on load: the code moves
to `push-codes.json` under the check's id and out of the list. A code kept under a name from before ids moves to the id
too. Arriving codes are compared with `hmac.compare_digest`, so neither a wrong code nor the time an answer took says
anything about the right one. A check's own page shows its push path to copy; the path carries the code, not the name.
The Checks screen shows the same path (with a one-line curl example) after saving a push check, and its button makes a
new code, which stops the old path working.

### Notices and self-heal

`send(title, message)` follows the phone-notice rule shared by the three Pi add-ons (Media Hub, Home watch, Home
upkeep). (1) Every notice is left in Home Assistant's notifications: `POST
/core/api/services/persistent_notification/create` through the Supervisor, which is why `config.yaml` has
`homeassistant_api: true`. (2) It then goes to every phone: each `notify` service whose name starts `mobile_app_` (read from `GET /core/api/services`); one
`POST /core/api/services/notify/<name>` per phone, with `title`, `message` and empty `data`. (3) While
`/share/phone-quiet-until.txt` holds an ISO time with a zone still in the future, step 2 is skipped and that is logged
(step 1 still happens); a missing file, bad text or a time without a zone all mean not quiet. (4) A failure is logged,
never raised. Outside Home Assistant (no `SUPERVISOR_TOKEN`) a notice only goes to the log and counts as sent. At most once a day per problem; a problem that clears is forgotten, so it alerts again if it comes back.

Self-heal is off unless the `self_heal` option is on and `self_heal_webhook` is set; it is separate from the phone
notices. On a check that goes down (or comes back up) it posts Uptime Kuma's message shape —
`{"heartbeat": {"status", "msg", "time"}, "monitor": {"name", "type", "script"}, "msg"}` — where `monitor.script` is
`settings.json`'s `heal_script` with the check's `app` filled in (its name made into a slug when it has no `app`), so the
automation behind the webhook can start that script. With the option off, the add-on logs what it would have done. A `hold` problem line puts an app on hold for 15 minutes
(`services.hold`): a held app's check can go down without
self-heal touching it, and the log says why. It is for a program that knows the app cannot work, such as one whose
USB radio stick is unplugged, so self-heal doesn't restart it over and over for nothing.

### The page and its API

`GET /` serves `page.html`; every other GET is one of `/api/status` (the open problems), `/api/services` (each
check, its id, its uptime and its bars, under the key `strips`), `/api/checks` (the Checks screen: every check as the form edits it,
the groups, the machines and whether this request may change anything),
`/api/check?id=&days=`, `/api/outages?days=` and `/api/log/download?days=` (the add-on's own log, 0 = everything). Days are
clamped to 1-366 and the graphs are averaged into about 300 points so a year draws as fast as a day. The port refuses any address that does not start with
one of `allowed_networks`, apart from `/api/push/<code>`, which answers before that gate: its code is the secret, so
another add-on on Home Assistant's internal network (172.30.33.x) or a job anywhere can push without host networking. The page also answers on Home Assistant's ingress, so it can sit in the sidebar.

`GET /health` is the add-on's answer to the Supervisor's watchdog (`config.yaml`): 200 `ok` while the HTTP server
answers and the service-check loop has begun a round within `services.HEALTH_STALE` (300 s), 503 with a short reason
when it has not. It carries no data and no secret, and it answers before the `allowed_networks` gate, so a house that
narrows that list cannot turn the watchdog into a restart loop while the add-on is well.

The Checks screen's four changes are `POST /api/checks/save`, `/remove`, `/move` and `/code`, refused (403) unless the request carries
`X-Remote-User-Id`, the header the Supervisor adds to an ingress request and strips from any copy a client sent; so the
add-on's own port is read-only, and only the signed-in panel can change a check.

## The checks

Who checks what, and why:

- **The reporter** checks what only it can see: on Windows, drive health, any drive under 10% free, disk errors in
  Windows' own log in the last 2 hours and any error the drive itself couldn't correct or a drive warning about itself (an NVMe drive's own health log, else
  Windows' reliability counters); on Linux, space and a drive that refuses a write. Those arrive as `problems`.
  The PC reporter also sends `writers`: the top 10 programs over 1 MB by bytes written since its last report (each
  process's WriteTransferCount against a `pid|start|name|bytes` snapshot, `writers.txt` in its folder; a process new
  since the snapshot counts in full; no snapshot = nothing sent). A process that ended between two reports (a compiler,
  say) comes from a trace session left running, `HomeWatchPrograms` (Windows' Kernel-Process start and end events; the
  end event carries the write total): each report takes the snapshot, then stops the session, starts it again and reads
  its `programs.etl` (64 MB circular, deleted once read), and `Get-EndedWrites` (plain objects in, name -> bytes out, so
  it can be tried without administrator rights) takes off what a snapshot already counted. Without administrator rights
  only the snapshots count, silently. `-Dry` never touches the session.
  The PC reporter also checks the house's must-be-running list, `checks.json` (README; never in this repo, it's
  the house's own), as `down-<name>` problems, and an unreadable list as `checks-file`.
- **The program that takes the reports** checks what needs numbers or history (hot, full, silent) and writes problem lines.
- **The service checks** check everything outside: see above.

## Try a change locally

The add-on runs anywhere Python 3 runs, with the data folder pointed somewhere temporary and the options file at a path
that does not exist (the built-in defaults are then used):

```
cd addon
HOME_WATCH_DATA=<an empty folder> HOME_WATCH_PORT=18790 HOME_WATCH_OPTIONS=none python watch.py
```

Give its `settings.json` a `problems` folder, put a line in a `.jsonl` file there, and open `http://127.0.0.1:18790/`.
`curl http://127.0.0.1:18790/api/status` is the quickest look. A check whose host does not answer (`ping` on Windows, or a
made-up address) fails, as expected.

A reporter can also be run by hand without a hub:
`HOMEWATCH_DRY=1 homewatch test "Test"` and `homewatch pc --dry` print what they would send (HOMEWATCH_ROOT and
HOMEWATCH_NOW fake a Linux machine's files and clock). Checks are built in (`--check NAME`, or `homewatch check NAME`
alone); /etc/homewatch.d is gone. The Android apps: build with `-Pabis=x86_64` and run on an emulator with the hub
pointed at a listener on 10.0.2.2.

## Checking a change

No tests (removed Dec 19). The cheapest proof of a change is the local run above: start
  it on an empty data folder, write a problem line, fetch `/api/status` and `/api/services`.
  `python -m py_compile addon/*.py` catches a file
  that will not even import, and if `page.html`'s script changed, `node --check` the script on its own (it is one
  `<script>` block, and the page has no build step).

## Version bumps

Bump `version` in `addon/config.yaml` in the same commit as any behaviour change. Home Assistant compares that number to
decide whether an update exists, so a change without a bump reaches nobody who already has it installed. Nothing else in
the repo carries a version, and the README needs no edit for a release.

## Credit

Beszel (github.com/henrygd/beszel, MIT): raw counters in the reporters. Uptime Kuma (github.com/louislam/uptime-kuma, MIT): the check types and their retry rules, the push
URL shape, the strip, uptime and outage figures, and the self-heal message shape. The detail is at the top of each module.

## Rules

- Commit with explicit paths.
- End every commit message with a line naming the AI and its model, so a later reader can tell who changed what, e.g.
  `Co-Authored-By: Cline (Claude Sonnet) <noreply@cline.bot>` (Claude adds its own).
- Nothing secret goes in git, and this repo is public: webhook addresses (`self_heal_webhook` is an add-on option, not a
  file), push codes (they live in
  `push-codes.json` in the data folder), and any real address,
  hostname or machine name. The example files — `addon/monitors.json`, `addon/settings.example.json`, the README's
  blocks — stay generic: made-up machine names, a private LAN range, `example.com`.
