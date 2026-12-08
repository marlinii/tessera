package app.tessera.phone

import android.content.Context
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.work.CoroutineWorker
import androidx.work.ForegroundInfo
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import uniffi.tessera_mobile.PhoneException
import uniffi.tessera_mobile.Progress

/**
 * One send: list the photos, let the core send what the library lacks.
 * Run by WorkManager when the owner's conditions hold (Schedule), or now
 * when they ask. Stopped by the system, it is resumed next time from the
 * last chunk the library acknowledged.
 */
class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {

    override suspend fun getForegroundInfo(): ForegroundInfo = foreground(0, 0)

    override suspend fun doWork(): Result {
        val app = applicationContext as TesseraApp
        // A send started by new photos re-arms the watch for the next ones.
        if (tags.contains(Schedule.TAG_NEW)) Schedule.watchForNewPhotos(app, again = true)
        val core = app.core
        if (core.library() == null || !Access.photos(app)) return Result.success()
        // Asked for by the owner: say so in a notification, and keep going
        // past the usual ten minutes. Refused in the background on newer
        // Androids, which is fine: it then runs as ordinary work.
        if (tags.contains(Schedule.TAG_NOW)) runCatching { setForeground(foreground(0, 0)) }

        val settings = Settings(app)
        // mDNS: the library is found on the home network by multicast,
        // which Android drops unless an app holds this.
        val multicast = app.applicationContext.getSystemService(WifiManager::class.java)
            ?.createMulticastLock("tessera-find-library")
            ?.apply {
                setReferenceCounted(false)
                acquire()
            }
        try {
            core.setName(settings.phoneName)
            val gallery = Gallery(app)
            val report = core.sync(gallery.list(), gallery, Reporter())
            settings.remember(report)
            // Cut off before the end by the network: try again soon.
            return if (report.stopped && report.left > 0uL && report.message != null) {
                Result.retry()
            } else {
                Result.success()
            }
        } catch (e: PhoneException.NotPaired) {
            settings.lastMessage = app.getString(R.string.not_paired)
            Schedule.cancel(app)
            return Result.success()
        } catch (e: PhoneException.Offline) {
            settings.lastMessage = e.message
            return Result.retry()
        } catch (e: PhoneException.Busy) {
            return Result.success()
        } catch (e: PhoneException) {
            settings.lastMessage = e.message
            return Result.failure()
        } finally {
            multicast?.release()
        }
    }

    /** Progress from the core, on its own thread, passed on to whoever watches. */
    private inner class Reporter : Progress {
        override fun onProgress(phase: String, done: ULong, total: ULong, current: String) {
            setProgressAsync(
                workDataOf(
                    PHASE to phase,
                    DONE to done.toLong(),
                    TOTAL to total.toLong(),
                    CURRENT to current,
                ),
            )
        }
    }

    private fun foreground(done: Int, total: Int): ForegroundInfo {
        val notification = NotificationCompat.Builder(applicationContext, CHANNEL)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(applicationContext.getString(R.string.notification_title))
            .setOngoing(true)
            .setSilent(true)
            .setProgress(total, done, total == 0)
            .build()
        return if (Build.VERSION.SDK_INT >= 29) {
            ForegroundInfo(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            ForegroundInfo(NOTIFICATION, notification)
        }
    }

    companion object {
        const val CHANNEL = "sync"
        const val NOTIFICATION = 1
        const val PHASE = "phase"
        const val DONE = "done"
        const val TOTAL = "total"
        const val CURRENT = "current"
    }
}
