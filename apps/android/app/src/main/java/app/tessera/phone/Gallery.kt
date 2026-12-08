package app.tessera.phone

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import androidx.core.content.ContextCompat
import uniffi.tessera_mobile.LocalPhoto
import uniffi.tessera_mobile.PhotoSource

/**
 * The phone's photos, as Android's MediaStore lists them — and opened for
 * the core as file descriptors it reads and closes itself.
 */
class Gallery(private val context: Context) : PhotoSource {
    /** Every photo the app may see, newest first. */
    fun list(): List<LocalPhoto> {
        val projection = arrayOf(
            MediaStore.Images.Media._ID,
            MediaStore.Images.Media.DISPLAY_NAME,
            MediaStore.Images.Media.SIZE,
            MediaStore.Images.Media.DATE_MODIFIED,
            MediaStore.Images.Media.DATE_TAKEN,
        )
        val photos = ArrayList<LocalPhoto>()
        context.contentResolver.query(
            images(),
            projection,
            null,
            null,
            "${MediaStore.Images.Media.DATE_MODIFIED} DESC",
        )?.use { c ->
            val id = c.getColumnIndexOrThrow(MediaStore.Images.Media._ID)
            val name = c.getColumnIndexOrThrow(MediaStore.Images.Media.DISPLAY_NAME)
            val size = c.getColumnIndexOrThrow(MediaStore.Images.Media.SIZE)
            val modified = c.getColumnIndexOrThrow(MediaStore.Images.Media.DATE_MODIFIED)
            val taken = c.getColumnIndexOrThrow(MediaStore.Images.Media.DATE_TAKEN)
            while (c.moveToNext()) {
                val bytes = c.getLong(size)
                if (bytes <= 0) continue
                photos += LocalPhoto(
                    key = c.getLong(id).toString(),
                    name = c.getString(name) ?: "photo",
                    size = bytes.toULong(),
                    // MediaStore keeps this one in seconds.
                    modified = c.getLong(modified) * 1000,
                    taken = if (c.isNull(taken)) 0 else c.getLong(taken),
                )
            }
        }
        return photos
    }

    /**
     * The photo `key`, the original: with ACCESS_MEDIA_LOCATION Android
     * hands over the file as it is; without it, a copy with the location
     * taken out, which is not the photo the owner took.
     */
    override fun open(key: String): Int {
        val id = key.toLongOrNull() ?: return -1
        var uri = ContentUris.withAppendedId(images(), id)
        if (Build.VERSION.SDK_INT >= 29 && Access.location(context)) {
            uri = MediaStore.setRequireOriginal(uri)
        }
        return try {
            context.contentResolver.openFileDescriptor(uri, "r")?.detachFd() ?: -1
        } catch (e: Exception) {
            -1
        }
    }

    companion object {
        /** All the phone's photos, on every volume. */
        fun images(): Uri =
            if (Build.VERSION.SDK_INT >= 29) {
                MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)
            } else {
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI
            }
    }
}

/** What the app has been allowed to see. */
object Access {
    private fun granted(context: Context, permission: String) =
        ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

    /** What to ask for to see the photos, their originals included. */
    fun photoPermissions(): Array<String> = when {
        Build.VERSION.SDK_INT >= 34 -> arrayOf(
            Manifest.permission.READ_MEDIA_IMAGES,
            Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
            Manifest.permission.ACCESS_MEDIA_LOCATION,
        )
        Build.VERSION.SDK_INT >= 33 -> arrayOf(
            Manifest.permission.READ_MEDIA_IMAGES,
            Manifest.permission.ACCESS_MEDIA_LOCATION,
        )
        Build.VERSION.SDK_INT >= 29 -> arrayOf(
            Manifest.permission.READ_EXTERNAL_STORAGE,
            Manifest.permission.ACCESS_MEDIA_LOCATION,
        )
        else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
    }

    /** Every photo. */
    fun allPhotos(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= 33) {
            granted(context, Manifest.permission.READ_MEDIA_IMAGES)
        } else {
            granted(context, Manifest.permission.READ_EXTERNAL_STORAGE)
        }

    /** Only the photos the owner picked (Android 14 and later). */
    fun somePhotos(context: Context): Boolean =
        Build.VERSION.SDK_INT >= 34 && !allPhotos(context) &&
            granted(context, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)

    fun photos(context: Context): Boolean = allPhotos(context) || somePhotos(context)

    /** The originals, location included. */
    fun location(context: Context): Boolean =
        Build.VERSION.SDK_INT < 29 || granted(context, Manifest.permission.ACCESS_MEDIA_LOCATION)
}
