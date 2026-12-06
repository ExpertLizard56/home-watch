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
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * The phone's report to Home Watch, like the other reporters (README, Reporters): battery level, charging and the
 * charger, the battery's temperature, memory, storage, network bytes and uptime. A phone gives an app no CPU counters,
 * so there are none. The battery goes in the metrics (battery, charging, temp) and in the notes in words; a low battery
 * that isn't plugged in is a problem.
 */
final class Report {

    static final String TAG = "HomeWatch";
    static final int LOW = 15;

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
        Map<String, String> notes = new LinkedHashMap<>();
        Map<String, String> problems = new LinkedHashMap<>();
        Intent b = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (b != null) {
            int level = b.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
            int scale = b.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
            int temp = b.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Integer.MIN_VALUE);
            battery(level < 0 || scale <= 0 ? -1 : Math.round(100f * level / scale),
                    b.getIntExtra(BatteryManager.EXTRA_STATUS, -1), b.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0),
                    temp == Integer.MIN_VALUE ? null : temp / 10.0, metrics, notes, problems);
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
        Map<String, Number> counters = new LinkedHashMap<>();
        counters.put("net_rx_bytes", android.net.TrafficStats.getTotalRxBytes());
        counters.put("net_tx_bytes", android.net.TrafficStats.getTotalTxBytes());
        return body(Settings.machine(context), Settings.name(context), metrics, counters, problems, notes);
    }

    /** The battery (level 0-100 or -1, BatteryManager status and plugged, °C or null) into metrics, notes, problems. */
    static void battery(int level, int status, int plugged, Double tempC, Map<String, Number> metrics,
            Map<String, String> notes, Map<String, String> problems) {
        boolean full = status == BatteryManager.BATTERY_STATUS_FULL;
        boolean charging = full || status == BatteryManager.BATTERY_STATUS_CHARGING;
        String charger = plugged == BatteryManager.BATTERY_PLUGGED_AC ? "charger"
                : plugged == BatteryManager.BATTERY_PLUGGED_USB ? "USB"
                : plugged == BatteryManager.BATTERY_PLUGGED_WIRELESS ? "wireless"
                : plugged == 8 ? "dock" : "";
        if (level >= 0) metrics.put("battery", level);
        metrics.put("charging", charging ? 1 : 0);
        if (tempC != null) metrics.put("temp", tempC);
        String state = full ? "full" : charging ? "charging" : plugged != 0 ? "plugged in, not charging" : "on battery";
        notes.put("Battery", (level >= 0 ? level + "%" : "?") + ", " + state + (charger.isEmpty() ? "" : " (" + charger + ")"));
        if (level >= 0 && level <= LOW && plugged == 0) problems.put("battery-low", "Battery at " + level + "%, not charging");
    }

    /** The report's JSON. */
    static String body(String machine, String name, Map<String, Number> metrics, Map<String, Number> counters,
            Map<String, String> problems, Map<String, String> notes) {
        return "{\"machine\":" + Json.str(machine) + ",\"name\":" + Json.str(name) + ",\"kind\":\"phone\""
                + ",\"metrics\":" + Json.numbers(metrics)
                + ",\"counters\":" + Json.numbers(counters)
                + ",\"problems\":" + Json.strings(problems)
                + ",\"notes\":" + Json.strings(notes) + "}";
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
