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
                // exit 0: the commands' own exit codes (a process gone mid-read makes cat fail) aren't su's answer,
                // so only su itself refusing gives a non-zero exit (lost root after one read like that, until 0.3.1).
                in.write((command + "\nexit 0\n").getBytes(StandardCharsets.UTF_8));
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
        Settings.prefs(context).edit().putBoolean("rootAccess", ok).putInt("rootRefused", 0).apply();
        return ok;
    }

    /** Whether root worked last time, without asking. */
    static boolean knownAllowed(Context context) {
        return Settings.prefs(context).getBoolean("rootAccess", false);
    }

    /** Root worked: a later refusal starts counting from zero again. */
    static void worked(Context context) {
        if (Settings.prefs(context).getInt("rootRefused", 0) != 0) Settings.prefs(context).edit().putInt("rootRefused", 0).apply();
    }

    /**
     * su refused: forgets root after 3 refusals in a row (taken away in the root app, or the box was unrooted), so one
     * odd answer doesn't stop the readings until someone presses the button again.
     */
    static void lost(Context context) {
        int refused = Settings.prefs(context).getInt("rootRefused", 0) + 1;
        Settings.prefs(context).edit().putInt("rootRefused", refused).putBoolean("rootAccess", refused < 3).apply();
    }
}
