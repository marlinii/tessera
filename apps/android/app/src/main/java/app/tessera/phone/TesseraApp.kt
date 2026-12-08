package app.tessera.phone

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.os.Build
import uniffi.tessera_mobile.PhoneCore

/** The app: holds the Rust core for its whole life. */
class TesseraApp : Application() {
    /** The phone's key, its library, what it has sent: all in the core. */
    val core: PhoneCore by lazy {
        PhoneCore(
            filesDir.resolve("tessera").absolutePath,
            Settings(this).phoneName,
            listOf(Build.MANUFACTURER, Build.MODEL)
                .filter { !it.isNullOrBlank() && !it.equals("unknown", ignoreCase = true) }
                .joinToString(" "),
        )
    }

    override fun onCreate() {
        super.onCreate()
        val channel = NotificationChannel(
            SyncWorker.CHANNEL,
            getString(R.string.notification_channel),
            NotificationManager.IMPORTANCE_LOW,
        )
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }
}
