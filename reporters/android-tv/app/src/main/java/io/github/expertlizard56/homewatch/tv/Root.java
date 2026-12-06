package io.github.expertlizard56.homewatch.tv;

import android.content.Context;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * Root (su, from Magisk or the like) on a rooted box: everything SelfAdb gives and what the system shell can't read
 * either, the temperature sensors and the storage's read and write counters. Asked only when the person pressed the
 * button (or Setup was told to): the root app asks on the screen, and asking every 5 minutes unanswered would put its
 * question up over whatever is on. Every call gives up after 15 seconds.
 */
final class Root {

    private static final long SECONDS = 15;

    private Root() {
    }

    /** Runs a shell command as root and returns its output; throws if there's no su, it was refused, or it hangs. */
    static String shell(String command) throws Exception {
        Process su = new ProcessBuilder("su").redirectErrorStream(true).start();
        try {
            try (OutputStream in = su.getOutputStream()) {
                in.write((command + "\nexit\n").getBytes(StandardCharsets.UTF_8));
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            Thread reader = new Thread(() -> {
                try (InputStream s = su.getInputStream()) {
                    byte[] buf = new byte[8192];
                    for (int n; (n = s.read(buf)) > 0; ) out.write(buf, 0, n);
                } catch (Exception ignored) {
                    // The process ended or was stopped; what was read is kept.
                }
            }, "root-out");
            reader.setDaemon(true);
            reader.start();
            if (!su.waitFor(SECONDS, TimeUnit.SECONDS)) throw new Exception("su took longer than " + SECONDS + " s");
            reader.join(2000);
            if (su.exitValue() != 0) throw new Exception("su refused (exit " + su.exitValue() + ")");
            return out.toString("UTF-8");
        } finally {
            su.destroy();
        }
    }

    /** True if root works now; the first time the root app asks on the screen. Saves the answer. Blocks. */
    static boolean allowed(Context context) {
        boolean ok;
        try {
            String[] lines = shell("id -u").trim().split("\n");
            ok = "0".equals(lines[lines.length - 1].trim());
        } catch (Exception e) {
            ok = false;
        }
        Settings.prefs(context).edit().putBoolean("rootAccess", ok).apply();
        return ok;
    }

    /** Whether root worked last time, without asking. */
    static boolean knownAllowed(Context context) {
        return Settings.prefs(context).getBoolean("rootAccess", false);
    }

    /** Forgets root after it stopped working (taken away in the root app, or the box was unrooted). */
    static void lost(Context context) {
        Settings.prefs(context).edit().putBoolean("rootAccess", false).apply();
    }
}
