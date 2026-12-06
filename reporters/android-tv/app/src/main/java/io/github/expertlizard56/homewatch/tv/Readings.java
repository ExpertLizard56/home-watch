package io.github.expertlizard56.homewatch.tv;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * What the system-side command (COMMAND, run as root or through SelfAdb) prints, read back: the CPU counters, the load,
 * the temperature, the storage's bytes read and written, and every process's CPU time. Each part is optional: the
 * system shell can't read the temperature sensors or the storage counters, root can. Plain Java, so the tests run it.
 */
final class Readings {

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

    long[] ticks;
    Double load;
    Double temp;
    long diskRead = -1, diskWrite = -1;
    /** pid to {CPU ticks, name}. */
    final Map<String, Object[]> procs = new HashMap<>();

    static Readings parse(String out) {
        Readings r = new Readings();
        Map<String, String> names = new HashMap<>();
        Map<String, String[]> stats = new HashMap<>();
        double hottest = 0, service = 0;
        long read = 0, written = 0;
        boolean disks = false;
        for (String line : out.split("\n")) {
            line = line.trim();
            try {
                if (line.startsWith("cpu ")) {
                    r.ticks = Report.cpuTicks(line);
                } else if (line.startsWith("load ")) {
                    r.load = Double.parseDouble(line.substring(5).trim());
                } else if (line.startsWith("tz ")) {
                    long milli = Long.parseLong(line.substring(3).trim());
                    if (milli > 0 && milli < 150000) hottest = Math.max(hottest, milli / 1000.0);
                } else if (line.startsWith("mValue=")) {
                    service = Double.parseDouble(line.substring(7));
                } else if (line.startsWith("disk ")) {
                    String[] f = line.substring(5).trim().split("\\s+");
                    read += Long.parseLong(f[5]) * 512;
                    written += Long.parseLong(f[9]) * 512;
                    disks = true;
                } else if (line.startsWith("name ")) {
                    String[] f = line.substring(5).trim().split("\\s+", 2);
                    if (f.length == 2) names.put(f[0], f[1]);
                } else if (!line.isEmpty() && Character.isDigit(line.charAt(0))) {
                    int open = line.indexOf(" ("), close = line.lastIndexOf(')');
                    if (open > 0 && close > open) {
                        String[] f = line.substring(close + 2).split("\\s+");
                        // utime and stime: fields 14 and 15, the 12th and 13th after the name.
                        if (f.length > 12) stats.put(line.substring(0, open),
                                new String[] {f[11], f[12], line.substring(open + 2, close)});
                    }
                }
            } catch (RuntimeException ignored) {
                // A line cut short or not what was expected: that reading is left out.
            }
        }
        if (hottest > 0) r.temp = Math.round(hottest * 10) / 10.0;
        else if (service > 0) r.temp = service;
        if (disks) {
            r.diskRead = read;
            r.diskWrite = written;
        }
        for (Map.Entry<String, String[]> e : stats.entrySet()) {
            String[] s = e.getValue();
            String name = names.getOrDefault(e.getKey(), s[2]);
            // ps shows kernel threads in brackets; the other reporters show them without.
            if (name.startsWith("[") && name.endsWith("]")) name = name.substring(1, name.length() - 1);
            try {
                r.procs.put(e.getKey(), new Object[] {Long.parseLong(s[0]) + Long.parseLong(s[1]), name});
            } catch (NumberFormatException ignored) {
                // Not a process line after all.
            }
        }
        return r;
    }

    /**
     * Each program's share of the CPU since the last report (all cores = 100%, like the hub's "cpu"), busiest first,
     * the same as the Linux reporter: a process that was there last time with the same name counts what it used since,
     * a new one all it used. Empty without an earlier snapshot (or after a reboot).
     */
    static List<Object[]> share(Map<String, Object[]> now, long total, Map<String, Object[]> before, long totalBefore) {
        List<Object[]> out = new ArrayList<>();
        if (totalBefore <= 0 || total <= totalBefore) return out;
        Map<String, Long> use = new LinkedHashMap<>();
        for (Map.Entry<String, Object[]> e : now.entrySet()) {
            long t = (Long) e.getValue()[0];
            String name = (String) e.getValue()[1];
            Object[] prev = before.get(e.getKey());
            long d = prev != null && name.equals(prev[1]) ? t - (Long) prev[0] : t;
            use.merge(name, Math.max(d, 0), Long::sum);
        }
        for (Map.Entry<String, Long> e : use.entrySet())
            out.add(new Object[] {e.getKey(), Math.round(1000.0 * e.getValue() / (total - totalBefore)) / 10.0});
        out.sort((a, b) -> Double.compare((Double) b[1], (Double) a[1]));
        return out;
    }

    /** The snapshot kept for next time: the total ticks, then "pid ticks name" a line. */
    static String snapshot(Map<String, Object[]> procs, long total) {
        StringBuilder s = new StringBuilder().append(total).append('\n');
        for (Map.Entry<String, Object[]> e : procs.entrySet())
            s.append(e.getKey()).append(' ').append(e.getValue()[0]).append(' ').append(e.getValue()[1]).append('\n');
        return s.toString();
    }

    /** Reads a snapshot back into procs; returns its total ticks, 0 if there's none. */
    static long fromSnapshot(String text, Map<String, Object[]> procs) {
        String[] lines = text.split("\n");
        long total;
        try {
            total = Long.parseLong(lines[0].trim());
        } catch (RuntimeException e) {
            return 0;
        }
        for (int i = 1; i < lines.length; i++) {
            String[] f = lines[i].split(" ", 3);
            if (f.length < 3) continue;
            try {
                procs.put(f[0], new Object[] {Long.parseLong(f[1]), f[2]});
            } catch (NumberFormatException ignored) {
                // A damaged line is left out.
            }
        }
        return total;
    }
}
