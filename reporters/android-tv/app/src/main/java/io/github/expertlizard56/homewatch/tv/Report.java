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
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;

/**
 * The box's report to Home Watch, like the other reporters (README, Reporters; the report itself is built by the
 * shared Rust core, Core): CPU ticks, load, memory, swap,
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

    /**
     * Prints the readings, one per line: /proc/stat's cpu line, "load", "tz" (each sensor, millidegrees), thermal
     * service's "mValue=" (when no sensor can be read), "disk" (whole drives from /proc/diskstats), "name" (pid and
     * process name) and each process's /proc/<pid>/stat line. %s is this app's package, given a minute of network
     * while the box is in deep sleep.
     */
    static final String COMMAND = "cmd deviceidle tempwhitelist -d 60000 %s >/dev/null 2>&1\n"
            + "head -1 /proc/stat\n"
            + "echo \"load $(cut -d' ' -f1 /proc/loadavg)\"\n"
            + "for f in /sys/class/thermal/thermal_zone*/temp; do echo \"tz $(cat $f 2>/dev/null)\"; done\n"
            + "dumpsys thermalservice 2>/dev/null | grep -m1 -o 'mValue=[0-9.]*'\n"
            + "grep -E ' (mmcblk[0-9]+|sd[a-z]|nvme[0-9]+n[0-9]+) ' /proc/diskstats 2>/dev/null | sed 's/^/disk /'\n"
            + "ps -A -o PID=,NAME= 2>/dev/null | sed 's/^ */name /'\n"
            + "cat /proc/[0-9]*/stat 2>/dev/null\n";

    /**
     * The report's JSON, built by the Rust core (Core) from what's read here: the system-side readings (none without
     * root or the box's own ADB), /proc/meminfo, and the facts only Android gives, one per line, tab-separated.
     */
    static String build(Context context) throws Exception {
        StringBuilder facts = new StringBuilder();
        StatFs data = new StatFs(Environment.getDataDirectory().getPath());
        fact(facts, "space", data.getAvailableBytes(), data.getTotalBytes());
        fact(facts, "uptime_ms", SystemClock.elapsedRealtime());
        fact(facts, "net", android.net.TrafficStats.getTotalRxBytes(), android.net.TrafficStats.getTotalTxBytes());
        if (!takesWrites(context)) fact(facts, "nowrite");
        for (Map.Entry<String, String> e : boxKeeperStatus(context).entrySet()) fact(facts, "keeper", e.getKey(), e.getValue());
        String thread = ThreadNet.note(context);
        if (thread != null) fact(facts, "note", ThreadNet.LABEL, thread);
        File snap = new File(context.getFilesDir(), "procs.snap");
        String before = snap.exists() ? new String(Files.readAllBytes(snap.toPath()), StandardCharsets.UTF_8) : null;
        String meminfo = new String(Files.readAllBytes(new File("/proc/meminfo").toPath()), StandardCharsets.UTF_8);
        String out = Core.report("tv", Settings.machine(context), Settings.name(context), system(context), before,
                meminfo, facts.toString());
        int cut = out.indexOf('\n');
        String keep = out.substring(cut + 1);
        if (!keep.isEmpty()) try {
            Files.write(snap.toPath(), keep.getBytes(StandardCharsets.UTF_8));
        } catch (Exception e) {
            Log.w(TAG, "process snapshot: " + e);
        }
        return out.substring(0, cut);
    }

    /** One fact line: the name, then each value, tab-separated (tabs and line breaks in a value become spaces). */
    static void fact(StringBuilder facts, String name, Object... values) {
        facts.append(name);
        for (Object v : values) facts.append('\t').append(String.valueOf(v).replaceAll("[\t\r\n]", " "));
        facts.append('\n');
    }

    /**
     * What the system-side command printed: through root when it was allowed (everything), else through the box's
     * own ADB when that was allowed (no temperature sensors or storage counters, the thermal service's temperature
     * instead), else null. Both only once allowed from the screen: unasked, their questions would come up over
     * whatever is on.
     */
    static String system(Context context) {
        String command = String.format(Locale.ROOT, COMMAND, context.getPackageName());
        if (Root.knownAllowed(context)) try {
            String found = Root.shell(command);
            Root.worked(context);
            return found;
        } catch (Exception e) {
            Log.w(TAG, "root didn't answer: " + e.getMessage());
            // Refused now (taken away in the root app, or unrooted): stop asking until the button is pressed again.
            if (e.getMessage() != null && e.getMessage().startsWith("su refused")) Root.lost(context);
        }
        if (SelfAdb.knownAllowed(context)) try {
            return SelfAdb.shell(context, command);
        } catch (Exception e) {
            Log.w(TAG, "report without CPU and temperature: " + e);
        }
        return null;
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
