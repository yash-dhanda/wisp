package app.wisp

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import java.io.File

class WispApp : Application() {
    lateinit var hub: Hub
        private set
    internal lateinit var rules: Rules
        private set

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(KeeperService.CHANNEL, "Running profiles", NotificationManager.IMPORTANCE_LOW),
        )
        val hosts = assets.open("blocked_hosts.txt").bufferedReader().use { it.readText() }
        rules = Rules(hosts)
        // The big list takes a moment to read: wisp starts with the short one and does not wait.
        Thread({
            runCatching { rules.more = HostSet.read(assets.open("adlist.txt")) }.onFailure { android.util.Log.w("wisp", "the big ad list", it) }
        }, "wisp-adlist").apply { isDaemon = true; start() }
        hub = Hub(this, Profiles(File(filesDir, "profiles")), rules, keeper = true)
    }

    @Deprecated("Still delivered on every supported Android version")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        hub.onTrim(level)
    }
}
