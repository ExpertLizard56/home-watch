package io.github.expertlizard56.homewatch.phone;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.BatteryManager;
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

/**
 * The phone's report to Home Watch, like the other reporters (README, Reporters; built by the shared Rust core, Core): battery level, charging and the
 * charger, the battery's temperature, memory, storage, network bytes and uptime. A phone gives an app no CPU counters,
 * so there are none. The battery goes in the metrics (battery, charging, temp) and in the notes in words; a low battery
 * that isn't plugged in is a problem.
 */
final class Report {

    static final String TAG = "HomeWatch";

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

    /** The report's JSON, built by the Rust core (Core) from /proc/meminfo and the facts only Android gives. */
    static String build(Context context) throws Exception {
        StringBuilder facts = new StringBuilder();
        Intent b = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (b != null) {
            int level = b.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
            int scale = b.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
            int temp = b.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Integer.MIN_VALUE);
            fact(facts, "battery", level < 0 || scale <= 0 ? -1 : Math.round(100f * level / scale),
                    b.getIntExtra(BatteryManager.EXTRA_STATUS, -1), b.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0),
                    temp == Integer.MIN_VALUE ? "" : String.valueOf(temp / 10.0));
        }
        StatFs data = new StatFs(Environment.getDataDirectory().getPath());
        fact(facts, "space", data.getAvailableBytes(), data.getTotalBytes());
        fact(facts, "uptime_ms", SystemClock.elapsedRealtime());
        fact(facts, "net", android.net.TrafficStats.getTotalRxBytes(), android.net.TrafficStats.getTotalTxBytes());
        String meminfo = new String(Files.readAllBytes(new File("/proc/meminfo").toPath()), StandardCharsets.UTF_8);
        String out = Core.report("phone", Settings.machine(context), Settings.name(context), null, null, meminfo,
                facts.toString());
        return out.substring(0, out.indexOf('\n'));
    }

    /** One fact line: the name, then each value, tab-separated (tabs and line breaks in a value become spaces). */
    static void fact(StringBuilder facts, String name, Object... values) {
        facts.append(name);
        for (Object v : values) facts.append('\t').append(String.valueOf(v).replaceAll("[\t\r\n]", " "));
        facts.append('\n');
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
