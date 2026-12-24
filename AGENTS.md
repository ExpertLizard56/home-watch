# Home Watch reporters

What the machines run to report their health, every 5 minutes, to a program that takes it at `/report` (the format
is in README.md). `README.md` is for whoever installs them; this file is for whoever changes them. The Home Assistant
add-on that used to live here is retired (tag `addon-0.27.1` is its last code).

## Layout

- `reporters/` — one Rust program with modes since Dec 20, `homewatch/` (own workspace;
  lib.rs lists the modes): `live.rs` + `report.rs` Linux/OpenWrt (`homewatch MACHINE NAME [--check adguard|mullvad|pi]`;
  Router Tools' homewatch is this crate plus its vpn-sites check through the `Extra` callback), `windows.rs` the PC
  (`homewatch pc`, also `backstage report pc` in Backstage), `android.rs` + `jni.rs` the apps' core (`Core.report`: raw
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
  rows `name`/`value`) as notes and a `tv-remote` problem, and its TV rows (tvOn, tvShowing, tvShowingName, tvChangedAt, tvVolume) as a "TV" note and the report's `tv` object (on, showing, name, at, volume), which the Pi's Boxes page reads; `TvChanged` sends a report as soon as Keeper says the TV changed (Keeper's explicit `…streamingboxkeeper.TV_CHANGED` broadcast, at most one report in 10 s, and a change inside that gap gets one late report at its end, so the last change always arrives); with root, a "Thread" note (`ThreadNet`, from `cmd thread_network ot-ctl`: router state, direct link to the leader, border routing; ends "border routing on" when all is well, which the receiving side's note checks look for; no note on a box without Thread); `Alarm` every 5 minutes with `setExactAndAllowWhileIdle`;
  `Start` after boot and updates; `Setup` (DUMP-protected broadcast) sets it over adb; `MainActivity` is the one screen.
  Build: `./gradlew :app:assembleRelease` in that folder.
  Its own `versionCode`/`versionName` in `app/build.gradle`, bumped for each APK released. Released as a GitHub release tagged `tv-<version>` with the APK attached; boxes with StreamBox Keeper
  update it from this repo's newest release (it's one of StreamBox Keeper's known apps), so that release must be
  the newest one, with only that one APK.
  `android-phone/`, the same app for phones (package `io.github.expertlizard56.homewatch.phone`, kind "phone"): no SelfAdb or
  Box Keeper; a `battery` fact gives the core metrics battery/charging/temp (battery temperature), a "Battery" note in words and a
  `battery-low` problem (15% or under, unplugged); asks for ACCESS_LOCAL_NETWORK on Android 17+. Not released
  on GitHub yet (a phone release must not become the newest release while boxes update from it).
- Root files: `README.md`, `LICENSE`.

## Checking a change

No tests. Run it: `HOMEWATCH_DRY=1 homewatch test "Test"` (Linux; HOMEWATCH_ROOT and HOMEWATCH_NOW fake a machine's
files and clock) and `homewatch pc --dry` (Windows) print what they would send. The Android apps: build with
`-Pabis=x86_64`, run on an emulator, point the hub at a listener on 10.0.2.2 and read what arrives.

## Versions

The crate's `version` in `reporters/homewatch/Cargo.toml`; each app's `versionCode`/`versionName` in its
`app/build.gradle`, raised for every APK released.

## Rules

- Commit with explicit paths.
- End every commit message with a line naming the AI and its model, so a later reader can tell who changed what, e.g.
  `Co-Authored-By: Cline (Claude Sonnet) <noreply@cline.bot>` (Claude adds its own).
- Nothing secret goes in git, and this repo is public: no real address, hostname or machine name, and never the apps'
  `keystore.properties` or `local.properties`. Examples stay generic: made-up machine names, a private LAN range.
