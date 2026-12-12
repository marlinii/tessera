package app.tessera.phone

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import java.time.Duration
import java.util.concurrent.TimeUnit

/**
 * When the phone sends: on the owner's conditions (Wi-Fi and charging by
 * default), every few hours, and soon after new photos are taken; or now,
 * when they ask.
 */
object Schedule {
    const val PERIODIC = "tessera-sync"
    const val ON_NEW = "tessera-new-photos"
    const val NOW = "tessera-sync-now"
    const val TAG_NEW = "new-photos"
    const val TAG_NOW = "now"

    private fun conditions(context: Context): Constraints.Builder {
        val settings = Settings(context)
        return Constraints.Builder()
            .setRequiredNetworkType(if (settings.wifiOnly) NetworkType.UNMETERED else NetworkType.CONNECTED)
            .setRequiresCharging(settings.chargingOnly)
            .setRequiresBatteryNotLow(true)
    }

    /** Set up the sends, or change them after the owner changed a setting. */
    fun apply(context: Context) {
        val periodic = PeriodicWorkRequestBuilder<SyncWorker>(6, TimeUnit.HOURS)
            .setConstraints(conditions(context).build())
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.MINUTES)
            .build()
        WorkManager.getInstance(context)
            .enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.UPDATE, periodic)
        watchForNewPhotos(context, again = false)
    }

    /**
     * A send that waits for new photos (and the owner's conditions). It
     * fires once; the send it starts sets the next one, queued after
     * itself so it does not cancel the send that set it.
     */
    fun watchForNewPhotos(context: Context, again: Boolean) {
        val request = OneTimeWorkRequestBuilder<SyncWorker>()
            .setConstraints(
                conditions(context)
                    .addContentUriTrigger(Gallery.images(), true)
                    .setTriggerContentUpdateDelay(Duration.ofMinutes(1))
                    .setTriggerContentMaxDelay(Duration.ofMinutes(15))
                    .build(),
            )
            .addTag(TAG_NEW)
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(
            ON_NEW,
            if (again) ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.REPLACE,
            request,
        )
    }

    /**
     * Send now: any network, whatever the battery, because the owner asked. In
     * place of an earlier "now" still waiting to try again; the button that
     * asks is off while a send runs.
     */
    fun now(context: Context) {
        val request = OneTimeWorkRequestBuilder<SyncWorker>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
            .addTag(TAG_NOW)
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(NOW, ExistingWorkPolicy.REPLACE, request)
    }

    /** No more sends: the library is forgotten, or unpaired this phone. */
    fun cancel(context: Context) {
        val work = WorkManager.getInstance(context)
        listOf(PERIODIC, ON_NEW, NOW).forEach { work.cancelUniqueWork(it) }
    }
}
