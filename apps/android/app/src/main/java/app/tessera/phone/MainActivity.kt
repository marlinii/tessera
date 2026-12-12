package app.tessera.phone

import android.Manifest
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.text.format.DateUtils
import android.util.Log
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.work.WorkInfo
import androidx.work.WorkManager
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import uniffi.tessera_mobile.PhoneException
import uniffi.tessera_mobile.isPhoneInvite

/** The one screen: pair, see how sending goes, choose when it happens. */
class MainActivity : ComponentActivity() {
    private val app get() = application as TesseraApp
    private lateinit var settings: Settings

    private lateinit var permissionNote: TextView
    private lateinit var allow: Button
    private lateinit var unpaired: LinearLayout
    private lateinit var pairing: LinearLayout
    private lateinit var scanButton: Button
    private lateinit var pasteButton: Button
    private lateinit var paired: LinearLayout
    private lateinit var library: TextView
    private lateinit var status: TextView
    private lateinit var progress: ProgressBar
    private lateinit var syncNow: Button
    private lateinit var phoneName: EditText

    private val askPhotos =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            refresh()
            if (Access.photos(this) && app.core.library() != null) Schedule.now(this)
        }
    // Android asks one thing at a time: after pairing, photos are asked for
    // once the question about notifications is answered.
    private var photosNext = false
    private val askNotifications =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            if (photosNext) {
                photosNext = false
                photosThenSend()
            }
        }
    private val scan =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            if (result.resultCode == ScanActivity.RESULT_NO_CAMERA) {
                Toast.makeText(this, R.string.camera_unavailable, Toast.LENGTH_LONG).show()
                pasteDialog()
            } else {
                result.data?.getStringExtra(ScanActivity.INVITE)?.let(::pair)
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContentView(R.layout.activity_main)
        settings = Settings(this)
        val root = findViewById<View>(R.id.root)
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }

        permissionNote = findViewById(R.id.permissionNote)
        allow = findViewById(R.id.allow)
        unpaired = findViewById(R.id.unpaired)
        pairing = findViewById(R.id.pairing)
        scanButton = findViewById(R.id.scan)
        pasteButton = findViewById(R.id.paste)
        paired = findViewById(R.id.paired)
        library = findViewById(R.id.library)
        status = findViewById(R.id.status)
        progress = findViewById(R.id.progress)
        syncNow = findViewById(R.id.syncNow)
        phoneName = findViewById(R.id.deviceName)

        allow.setOnClickListener { askPhotos.launch(Access.photoPermissions()) }
        scanButton.setOnClickListener {
            scan.launch(Intent(this, ScanActivity::class.java))
        }
        pasteButton.setOnClickListener { pasteDialog() }
        syncNow.setOnClickListener { Schedule.now(this) }
        findViewById<Button>(R.id.forget).setOnClickListener { forgetDialog() }

        val wifiOnly = findViewById<Switch>(R.id.wifiOnly)
        wifiOnly.isChecked = settings.wifiOnly
        wifiOnly.setOnCheckedChangeListener { _, on ->
            settings.wifiOnly = on
            Schedule.apply(this)
        }
        val chargingOnly = findViewById<Switch>(R.id.chargingOnly)
        chargingOnly.isChecked = settings.chargingOnly
        chargingOnly.setOnCheckedChangeListener { _, on ->
            settings.chargingOnly = on
            Schedule.apply(this)
        }

        phoneName.setText(settings.phoneName)
        phoneName.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_DONE) keepName()
            false
        }
        phoneName.setOnFocusChangeListener { _, focused -> if (!focused) keepName() }

        watchSends()
        // "Last send just now" grows old while the screen is open.
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.RESUMED) {
                while (true) {
                    delay(DateUtils.MINUTE_IN_MILLIS)
                    if (progress.visibility != View.VISIBLE) refresh()
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refresh()
    }

    private fun keepName() {
        settings.phoneName = phoneName.text.toString()
        app.core.setName(settings.phoneName)
    }

    /** How the sends are going, as WorkManager reports them. */
    private fun watchSends() {
        val work = WorkManager.getInstance(this)
        lifecycleScope.launch {
            combine(
                work.getWorkInfosForUniqueWorkFlow(Schedule.NOW),
                work.getWorkInfosForUniqueWorkFlow(Schedule.PERIODIC),
                work.getWorkInfosForUniqueWorkFlow(Schedule.ON_NEW),
            ) { a, b, c -> (a + b + c).firstOrNull { it.state == WorkInfo.State.RUNNING } }
                .collect { running ->
                    if (running == null) {
                        progress.visibility = View.GONE
                        syncNow.isEnabled = true
                        refresh()
                    } else {
                        syncNow.isEnabled = false
                        val p = running.progress
                        val done = p.getLong(SyncWorker.DONE, 0)
                        val total = p.getLong(SyncWorker.TOTAL, 0)
                        progress.visibility = View.VISIBLE
                        progress.isIndeterminate = total == 0L
                        progress.max = total.toInt().coerceAtLeast(1)
                        progress.progress = done.toInt()
                        status.text = when (p.getString(SyncWorker.PHASE)) {
                            "sending" -> "Sending $done of $total…"
                            "looking" -> "Looking for new photos… ($done of $total)"
                            else -> "Starting…"
                        }
                    }
                }
        }
    }

    private fun refresh() {
        // Permissions first: nothing is sent without them.
        when {
            !Access.photos(this) -> note(getString(R.string.photos_needed), ask = true)
            !Access.location(this) -> note(getString(R.string.location_needed), ask = true)
            Access.somePhotos(this) -> note(getString(R.string.photos_some), ask = true)
            else -> note(null, ask = false)
        }

        val lib = app.core.library()
        unpaired.visibility = if (lib == null) View.VISIBLE else View.GONE
        paired.visibility = if (lib == null) View.GONE else View.VISIBLE
        if (lib == null) return
        library.text = getString(R.string.sending_to, lib.name)
        status.text = buildString {
            if (settings.lastSync == 0L) {
                append("Nothing sent yet.")
            } else {
                append("Last send ")
                val ago = System.currentTimeMillis() - settings.lastSync
                append(
                    if (ago < DateUtils.MINUTE_IN_MILLIS) {
                        "just now"
                    } else {
                        DateUtils.getRelativeTimeSpanString(settings.lastSync)
                    },
                )
                append(": ")
                append(if (settings.lastSent == 1L) "1 photo" else "${settings.lastSent} photos")
                if (settings.lastLeft > 0) append(", ${settings.lastLeft} still to go")
                append(".")
            }
            settings.lastMessage?.let { append("\n").append(it) }
        }
    }

    private fun note(text: String?, ask: Boolean) {
        permissionNote.text = text
        permissionNote.visibility = if (text == null) View.GONE else View.VISIBLE
        allow.visibility = if (ask) View.VISIBLE else View.GONE
    }

    private fun pasteDialog() {
        val input = EditText(this).apply {
            hint = "TESSERAPHONE1…"
            minLines = 3
        }
        AlertDialog.Builder(this)
            .setTitle(R.string.paste_title)
            .setView(input)
            .setPositiveButton(R.string.pair) { _, _ -> pair(input.text.toString()) }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun forgetDialog() {
        val name = app.core.library()?.name ?: return
        AlertDialog.Builder(this)
            .setMessage(getString(R.string.forget_confirm, name))
            .setPositiveButton(R.string.forget) { _, _ ->
                Schedule.cancel(this)
                runCatching { app.core.forgetLibrary() }
                refresh()
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun pair(text: String) {
        val code = text.trim()
        if (!isPhoneInvite(code)) {
            val why = if (code.uppercase().startsWith("TESSERA1")) {
                getString(R.string.scan_peer)
            } else {
                "That is not a Tessera pairing code."
            }
            Toast.makeText(this, why, Toast.LENGTH_LONG).show()
            return
        }
        showPairing(true)
        lifecycleScope.launch {
            val started = SystemClock.elapsedRealtime()
            fun took() = "${SystemClock.elapsedRealtime() - started} ms"
            try {
                val lib = app.core.pair(code)
                Log.i(TAG, "paired with ${lib.name} in ${took()}")
                Toast.makeText(this@MainActivity, "Paired with ${lib.name}", Toast.LENGTH_SHORT).show()
                Schedule.apply(this@MainActivity)
                val notifications = Build.VERSION.SDK_INT < 33 ||
                    checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
                    PackageManager.PERMISSION_GRANTED
                if (notifications) {
                    photosThenSend()
                } else {
                    photosNext = true
                    askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
                }
            } catch (e: PhoneException) {
                Log.w(TAG, "pairing failed after ${took()}: ${e::class.simpleName}: ${e.why}")
                val why = when (e) {
                    is PhoneException.Offline -> getString(R.string.pair_offline, e.why)
                    else -> e.why
                }
                Toast.makeText(this@MainActivity, why, Toast.LENGTH_LONG).show()
            } finally {
                showPairing(false)
            }
            refresh()
        }
    }

    /** Send now if the photos can be seen; ask to see them if not. */
    private fun photosThenSend() {
        if (Access.photos(this)) {
            Schedule.now(this)
        } else {
            askPhotos.launch(Access.photoPermissions())
        }
    }

    /** While a pairing is under way: say so, and take no other code. */
    private fun showPairing(on: Boolean) {
        pairing.visibility = if (on) View.VISIBLE else View.GONE
        scanButton.isEnabled = !on
        pasteButton.isEnabled = !on
    }

    private companion object {
        const val TAG = "Tessera"
    }
}
