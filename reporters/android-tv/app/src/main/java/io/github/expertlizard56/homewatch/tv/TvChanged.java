package io.github.expertlizard56.homewatch.tv;

import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;

/**
 * StreamBox Keeper saw the TV change (on, off, another input): report now, so the hub's Boxes page shows it at once
 * instead of at the next 5-minute report. At most one such report in 10 seconds; a change inside that gap is sent
 * when the gap ends (an alarm back to this class), so the last change always gets there.
 */
public class TvChanged extends BroadcastReceiver {

    private static final long GAP_MS = 10_000;
    private static final String LATE = "late";
    private static long last;
    private static boolean lateSet;

    @Override
    public void onReceive(Context context, Intent intent) {
        Context app = context.getApplicationContext();
        long now = SystemClock.elapsedRealtime();
        synchronized (TvChanged.class) {
            if (intent.getBooleanExtra(LATE, false)) lateSet = false;
            if (last != 0 && now - last < GAP_MS) {
                if (!lateSet) {
                    lateSet = true;
                    PendingIntent again = PendingIntent.getBroadcast(app, 1, new Intent(app, TvChanged.class).putExtra(LATE, true),
                            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
                    app.getSystemService(AlarmManager.class).setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP,
                            last + GAP_MS + 500, again);
                }
                return;
            }
            last = now;
        }
        PendingResult pending = goAsync();
        Alarm.run(app, pending::finish);
    }
}
