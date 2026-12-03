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
import androidx.core.app.NotificationManagerCompat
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
        @Volatile private var running = false
        @Volatile private var starting = false // startForegroundService sent, onStartCommand not run yet

        fun update(context: Context, awake: Int) {
            val intent = Intent(context, KeeperService::class.java)
            when {
                awake == 0 -> if (!starting) { running = false; context.stopService(intent) } // else onStartCommand sees 0 and stops itself
                // Already running: refresh the notification in place; startForegroundService is refused from the background.
                running -> runCatching { NotificationManagerCompat.from(context).notify(ID, notification(context, awake)) }
                else -> runCatching { context.startForegroundService(intent); starting = true } // refused while wisp is in the background
            }
        }

        private fun notification(context: Context, awake: Int): Notification {
            val open = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
            val sleep = PendingIntent.getService(
                context, 1, Intent(context, KeeperService::class.java).setAction(SLEEP_ALL), PendingIntent.FLAG_IMMUTABLE,
            )
            return NotificationCompat.Builder(context, CHANNEL)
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

    private var wake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val hub = (application as WispApp).hub
        if (intent?.action == SLEEP_ALL) hub.sleepEverything() // the user is stopping background running: pinned and active too
        running = true; starting = false
        val awake = hub.state.value.live.size
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, ID, notification(this, awake), type) // always first: Android kills a started service that skips it
        if (awake == 0) { running = false; stopSelf(); return START_NOT_STICKY }
        if (wake == null) {
            wake = (getSystemService(POWER_SERVICE) as PowerManager)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wisp:keeper").apply { setReferenceCounted(false); acquire() }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() { running = false; starting = false; wake?.release(); wake = null; super.onDestroy() }
}
