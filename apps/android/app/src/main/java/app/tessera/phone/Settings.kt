package app.tessera.phone

import android.content.Context
import android.os.Build
import androidx.core.content.edit
import uniffi.tessera_mobile.SyncReport

/** What the owner chose, and what the last send did. Kept on the phone only. */
class Settings(private val context: Context) {
    private val prefs = context.getSharedPreferences("tessera", Context.MODE_PRIVATE)

    /** Send only on an unmetered network (Wi-Fi). On by default. */
    var wifiOnly: Boolean
        get() = prefs.getBoolean("wifi_only", true)
        set(v) = prefs.edit { putBoolean("wifi_only", v) }

    /** Send only while charging. On by default: battery-sane. */
    var chargingOnly: Boolean
        get() = prefs.getBoolean("charging_only", true)
        set(v) = prefs.edit { putBoolean("charging_only", v) }

    /** What the library calls this phone. */
    var phoneName: String
        get() = prefs.getString("phone_name", null) ?: defaultName()
        set(v) = prefs.edit { putString("phone_name", v.trim().ifEmpty { defaultName() }) }

    /** When the last send finished, in ms; 0 when never. */
    val lastSync: Long get() = prefs.getLong("last_sync", 0)

    /** Photos the last send sent. */
    val lastSent: Long get() = prefs.getLong("last_sent", 0)

    /** Photos waiting when the last send stopped. */
    val lastLeft: Long get() = prefs.getLong("last_left", 0)

    /** What the last send had to say, if anything. */
    var lastMessage: String?
        get() = prefs.getString("last_message", null)
        set(v) = prefs.edit { putString("last_message", v) }

    fun remember(report: SyncReport) = prefs.edit {
        putLong("last_sync", System.currentTimeMillis())
        putLong("last_sent", report.sent.toLong())
        putLong("last_left", report.left.toLong())
        putString("last_message", report.message)
    }

    private fun defaultName(): String =
        android.provider.Settings.Global.getString(context.contentResolver, "device_name")
            ?: Build.MODEL
            ?: "Phone"
}
