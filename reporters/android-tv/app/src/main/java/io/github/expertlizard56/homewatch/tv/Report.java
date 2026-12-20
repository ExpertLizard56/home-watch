package io.github.expertlizard56.homewatch.tv;

import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.os.StatFs;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * The box's report to Home Watch, like the other reporters (README, Reporters): CPU ticks, load, memory, swap,
 * temperature, storage space and bytes read and written, network bytes, uptime and the busiest programs, as raw counters
 * the hub works the amounts out from, and whether the storage still takes writes. The CPU, load, temperature and
 * programs need root (Root) or the system shell (SelfAdb; no storage counters, a coarser temperature), and the same call
 * lets the app use the network for a minute while the box is in deep sleep; until one is allowed on the screen, the
 * report goes without those. When StreamBox Keeper is
 * installed, what its screen shows goes in the notes (its version, last cleanup, restart and app update, the TV
 * remote), and a TV remote problem goes in the problems. On a box with Thread, the "Thread" note says how its border
 * router is doing (ThreadNet).
 */
final class Report {

    static final String TAG = "HomeWatch";
    private static final Uri BOX_KEEPER = Uri.parse("content://io.github.expertlizard56.streamingboxkeeper.status");
    /** StreamBox Keeper's status names, and the note label each one gets. */
    private static final String[][] BOX_KEEPER_NOTES = {{"version", "Box Keeper"}, {"lastTidy", "Last cleanup"},
            {"lastRestart", "Last restart"}, {"lastAppUpdate", "Last app update"}, {"tvRemote", "TV remote"}};

    private Report() {
    }

    /** Builds and sends the report; returns what happened, in words, and saves it for the screen. Blocks. */
    static String send(Context context) {
        String url = Settings.reportUrl(Settings.hub(context));
        String result;
        if (url.isEmpty()) {
            result = "Not sent: set the hub's address.";
        } else {
            try {
                int code = post(url, build(context));
                result = code == 200 ? "Sent." : "The hub answered " + code + ".";
            } catch (Exception e) {
                result = "Not sent: " + e.getMessage();
            }
        }
        Log.i(TAG, result);
        Settings.prefs(context).edit().putLong("lastAt", System.currentTimeMillis()).putString("lastResult", result).apply();
        return result;
    }

    static String build(Context context) throws Exception {
        Map<String, Number> metrics = new LinkedHashMap<>();
        Map<String, Number> counters = new LinkedHashMap<>();
        Map<String, String> problems = new LinkedHashMap<>();
        Readings r = system(context);
        long[] ticks = r == null ? null : r.ticks;
        List<Object[]> procs = new ArrayList<>();
        if (r != null) {
            if (r.load != null) metrics.put("load", r.load);
            if (r.temp != null) metrics.put("temp", r.temp);
            if (r.diskRead >= 0) {
                counters.put("disk_read_bytes", r.diskRead);
                counters.put("disk_write_bytes", r.diskWrite);
            }
            if (ticks != null && !r.procs.isEmpty()) procs = procShare(context, r, ticks[0]);
        }
        long memTotal = 0, memAvail = 0, swapTotal = 0, swapFree = 0;
        for (String line : Files.readAllLines(new File("/proc/meminfo").toPath())) {
            String[] f = line.split("\\s+");
            if (f.length < 2) continue;
            long kb = Long.parseLong(f[1]);
            switch (f[0]) {
                case "MemTotal:": memTotal = kb; break;
                case "MemAvailable:": memAvail = kb; break;
                case "SwapTotal:": swapTotal = kb; break;
                case "SwapFree:": swapFree = kb; break;
                default: break;
            }
        }
        if (memTotal > 0) metrics.put("mem", Math.round(1000.0 * (memTotal - memAvail) / memTotal) / 10.0);
        if (swapTotal > 0) metrics.put("swap", Math.round(1000.0 * (swapTotal - swapFree) / swapTotal) / 10.0);
        StatFs data = new StatFs(Environment.getDataDirectory().getPath());
        double free = data.getAvailableBytes(), size = data.getTotalBytes();
        metrics.put("disk_used_pct", Math.round(1000 * (1 - free / size)) / 10.0);
        metrics.put("disk_free_gb", Math.round(free / 1e8) / 10.0);
        metrics.put("uptime_h", Math.round(SystemClock.elapsedRealtime() / 360000.0) / 10.0);
        counters.put("net_rx_bytes", android.net.TrafficStats.getTotalRxBytes());
        counters.put("net_tx_bytes", android.net.TrafficStats.getTotalTxBytes());
        if (!takesWrites(context)) problems.put("drive-write", "The box's storage is refusing writes. It may be failing");
        Map<String, String> notes = new LinkedHashMap<>();
        boxKeeper(boxKeeperStatus(context), notes, problems);
        String thread = ThreadNet.note(context);
        if (thread != null) notes.put(ThreadNet.LABEL, thread);
        return body(Settings.machine(context), Settings.name(context), ticks, metrics, counters, procs, problems, notes);
    }

    /**
     * The system-side readings: through root when it was allowed (everything), else through the box's own ADB when
     * that was allowed (no temperature sensors or storage counters, the thermal service's temperature instead), else
     * none. Both only once allowed from the screen: unasked, their questions would come up over whatever is on.
     */
    static Readings system(Context context) {
        String command = String.format(Locale.ROOT, Readings.COMMAND, context.getPackageName());
        if (Root.knownAllowed(context)) try {
            Readings found = Readings.parse(Root.shell(command));
            Root.worked(context);
            return found;
        } catch (Exception e) {
            Log.w(TAG, "root didn't answer: " + e.getMessage());
            // Refused now (taken away in the root app, or unrooted): stop asking until the button is pressed again.
            if (e.getMessage() != null && e.getMessage().startsWith("su refused")) Root.lost(context);
        }
        if (SelfAdb.knownAllowed(context)) try {
            return Readings.parse(SelfAdb.shell(context, command));
        } catch (Exception e) {
            Log.w(TAG, "report without CPU and temperature: " + e);
        }
        return null;
    }

    /** Each program's share of the CPU since the last report, and keeps this report's numbers for the next one. */
    private static List<Object[]> procShare(Context context, Readings r, long total) {
        File snap = new File(context.getFilesDir(), "procs.snap");
        Map<String, Object[]> before = new HashMap<>();
        long totalBefore = 0;
        try {
            if (snap.exists()) totalBefore = Readings.fromSnapshot(
                    new String(Files.readAllBytes(snap.toPath()), StandardCharsets.UTF_8), before);
            Files.write(snap.toPath(), Readings.snapshot(r.procs, total).getBytes(StandardCharsets.UTF_8));
        } catch (Exception e) {
            Log.w(TAG, "process snapshot: " + e);
        }
        return Readings.share(r.procs, total, before, totalBefore);
    }

    /** Whether the box's storage still takes a small write, like the Linux reporter's drive check. */
    static boolean takesWrites(Context context) {
        File probe = new File(context.getCacheDir(), ".homewatch");
        try {
            Files.write(probe.toPath(), "ok".getBytes(StandardCharsets.UTF_8));
            return probe.delete();
        } catch (Exception e) {
            return false;
        }
    }

    /** The report's JSON. */
    static String body(String machine, String name, long[] ticks, Map<String, Number> metrics,
            Map<String, Number> counters, List<Object[]> procs, Map<String, String> problems, Map<String, String> notes) {
        return "{\"machine\":" + Json.str(machine) + ",\"name\":" + Json.str(name) + ",\"kind\":\"android\""
                + (ticks == null ? "" : ",\"cpu_ticks\":[" + ticks[0] + "," + ticks[1] + "]")
                + ",\"metrics\":" + Json.numbers(metrics)
                + ",\"counters\":" + Json.numbers(counters)
                + (procs.isEmpty() ? "" : ",\"procs\":" + Json.procs(procs))
                + ",\"problems\":" + Json.strings(problems)
                + ",\"notes\":" + Json.strings(notes) + "}";
    }

    /** /proc/stat's first line to {all ticks, idle + iowait ticks}; null if it isn't one. */
    static long[] cpuTicks(String line) {
        String[] f = line.trim().split("\\s+");
        if (f.length < 6 || !"cpu".equals(f[0])) return null;
        long total = 0;
        for (int i = 1; i < f.length; i++) total += Long.parseLong(f[i]);
        return new long[] {total, Long.parseLong(f[4]) + Long.parseLong(f[5])};
    }

    /** StreamBox Keeper's status rows into notes, and its TV remote problem (if any) into problems. */
    static void boxKeeper(Map<String, String> status, Map<String, String> notes, Map<String, String> problems) {
        if (status.isEmpty()) return;
        for (String[] n : BOX_KEEPER_NOTES) {
            String value = status.get(n[0]);
            if (value != null && !value.isEmpty()) notes.put(n[1], value);
        }
        String problem = status.get("tvRemoteProblem");
        if (problem != null && !problem.isEmpty()) problems.put("tv-remote", problem);
    }

    /** StreamBox Keeper's status (its StatusProvider), name to value; empty if it isn't installed or says nothing. */
    static Map<String, String> boxKeeperStatus(Context context) {
        Map<String, String> status = new LinkedHashMap<>();
        try (Cursor rows = context.getContentResolver().query(BOX_KEEPER, null, null, null, null)) {
            while (rows != null && rows.moveToNext()) status.put(rows.getString(0), rows.getString(1));
        } catch (Exception e) {
            Log.i(TAG, "no StreamBox Keeper status: " + e.getMessage());
        }
        return status;
    }

    private static int post(String url, String body) throws Exception {
        HttpURLConnection http = (HttpURLConnection) new URL(url).openConnection();
        http.setConnectTimeout(10000);
        http.setReadTimeout(10000);
        http.setDoOutput(true);
        http.setRequestProperty("Content-Type", "application/json");
        byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
        http.setFixedLengthStreamingMode(bytes.length);
        try (OutputStream out = http.getOutputStream()) {
            out.write(bytes);
        }
        int code = http.getResponseCode();
        http.disconnect();
        return code;
    }
}
