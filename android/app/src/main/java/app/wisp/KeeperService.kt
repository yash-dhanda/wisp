package app.wisp

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/**
 * Keeps wisp's process, and so every awake page, running while the app is closed or the screen is
 * off: a foreground service with a notification and a partial wake lock. Runs only while at least
 * one profile is awake. The wake lock costs battery; "Sleep all" in the notification stops it.
 */
class KeeperService : Service() {
    companion object {
        const val CHANNEL = "running"
        private const val ID = 1
        private const val SLEEP_ALL = "app.wisp.SLEEP_ALL"
        private const val AWAKE = "awake"

        fun update(context: Context, awake: Int) {
            val intent = Intent(context, KeeperService::class.java).putExtra(AWAKE, awake)
            if (awake == 0) { context.stopService(intent); return }
            runCatching { context.startForegroundService(intent) } // refused while wisp is in the background: the running one stays
        }
    }

    private var wake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val hub = (application as WispApp).hub
        if (intent?.action == SLEEP_ALL) { hub.sleepAll(); hub.active()?.let { hub.sleep(it) } }
        val awake = hub.state.value.live.size
        if (awake == 0) { stopSelf(); return START_NOT_STICKY }
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, ID, notification(awake), type)
        if (wake == null) {
            wake = (getSystemService(POWER_SERVICE) as PowerManager)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wisp:keeper").apply { setReferenceCounted(false); acquire() }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() { wake?.release(); wake = null; super.onDestroy() }

    private fun notification(awake: Int): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val sleep = PendingIntent.getService(
            this, 1, Intent(this, KeeperService::class.java).setAction(SLEEP_ALL), PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_wisp)
            .setContentTitle("wisp: $awake profile${if (awake == 1) "" else "s"} running")
            .setContentText("Pages keep running in the background. Tap to open.")
            .setContentIntent(open)
            .addAction(0, "Sleep all", sleep)
            .setOngoing(true)
            .setSilent(true)
            .build()
    }
}
