package app.wisp

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import java.io.File

class WispApp : Application() {
    lateinit var hub: Hub
        private set

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(KeeperService.CHANNEL, "Running profiles", NotificationManager.IMPORTANCE_LOW),
        )
        val hosts = assets.open("blocked_hosts.txt").bufferedReader().use { it.readText() }
        hub = Hub(this, Profiles(File(filesDir, "profiles")), Rules(hosts), keeper = true)
    }

    @Deprecated("Still delivered on every supported Android version")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        hub.onTrim(level)
    }
}
