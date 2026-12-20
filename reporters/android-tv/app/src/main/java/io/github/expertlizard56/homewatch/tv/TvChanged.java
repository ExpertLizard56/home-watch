package io.github.expertlizard56.homewatch.tv;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;

/**
 * StreamBox Keeper saw the TV change (on, off, another input): report now, so the hub's Boxes page shows it at once
 * instead of at the next 5-minute report. At most one such report in 10 seconds.
 */
public class TvChanged extends BroadcastReceiver {

    private static final long GAP_MS = 10_000;
    private static long last;

    @Override
    public void onReceive(Context context, Intent intent) {
        long now = SystemClock.elapsedRealtime();
        synchronized (TvChanged.class) {
            if (last != 0 && now - last < GAP_MS) return;
            last = now;
        }
        PendingResult pending = goAsync();
        Alarm.run(context.getApplicationContext(), pending::finish);
    }
}
