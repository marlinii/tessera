package app.tessera.phone

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Size
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import uniffi.tessera_mobile.isPhoneInvite
import uniffi.tessera_mobile.readQr

/**
 * Scans the pairing code off the library's Phones screen. The camera's
 * frames are read by the Rust core (`readQr`): no camera-vendor library,
 * nothing leaves the phone.
 */
class ScanActivity : ComponentActivity() {
    private lateinit var executor: ExecutorService
    private lateinit var hint: TextView
    private val found = AtomicBoolean(false)

    private val askCamera =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (granted) {
                start()
            } else {
                Toast.makeText(this, R.string.camera_needed, Toast.LENGTH_LONG).show()
                finish()
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContentView(R.layout.activity_scan)
        hint = findViewById(R.id.hint)
        // Edge to edge: the hint stays above the navigation bar.
        val pad = hint.paddingBottom
        ViewCompat.setOnApplyWindowInsetsListener(hint) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            v.setPadding(v.paddingLeft, v.paddingTop, v.paddingRight, pad + bars.bottom)
            insets
        }
        executor = Executors.newSingleThreadExecutor()
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            start()
        } else {
            askCamera.launch(Manifest.permission.CAMERA)
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        executor.shutdown()
    }

    private fun start() {
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            try {
                bind(future.get())
            } catch (e: Exception) {
                // CameraX will not start when the system lists no camera it can
                // open — a tablet whose camera driver is missing, say, though
                // the hardware says it has one. Paste instead of a crash.
                setResult(RESULT_NO_CAMERA)
                finish()
            }
        }, ContextCompat.getMainExecutor(this))
    }

    private fun bind(provider: ProcessCameraProvider) {
        // The back camera, or the front one on a device with only that.
        val camera = listOf(CameraSelector.DEFAULT_BACK_CAMERA, CameraSelector.DEFAULT_FRONT_CAMERA)
            .firstOrNull { provider.hasCamera(it) }
            ?: throw IllegalStateException("no camera")
        val preview = Preview.Builder().build().also {
            it.setSurfaceProvider(findViewById<PreviewView>(R.id.preview).surfaceProvider)
        }
        val analysis = ImageAnalysis.Builder()
            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
            .setResolutionSelector(
                ResolutionSelector.Builder()
                    .setResolutionStrategy(
                        ResolutionStrategy(
                            Size(1280, 720),
                            ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
                        ),
                    )
                    .build(),
            )
            .build()
        analysis.setAnalyzer(executor) { image -> image.use { read(it) } }
        provider.unbindAll()
        provider.bindToLifecycle(this, camera, preview, analysis)
    }

    /** One frame's brightness — the Y plane — handed to the core to read. */
    private fun read(image: ImageProxy) {
        if (found.get()) return
        val plane = image.planes[0]
        val width = image.width
        val height = image.height
        val stride = plane.rowStride
        val buffer = plane.buffer
        val luma = ByteArray(width * height)
        if (stride == width) {
            buffer.rewind()
            buffer.get(luma, 0, minOf(luma.size, buffer.remaining()))
        } else {
            for (row in 0 until height) {
                buffer.position(row * stride)
                buffer.get(luma, row * width, width)
            }
        }
        val text = readQr(luma, width.toUInt(), height.toUInt()) ?: return
        if (isPhoneInvite(text)) {
            if (found.compareAndSet(false, true)) {
                runOnUiThread {
                    setResult(RESULT_OK, Intent().putExtra(INVITE, text))
                    finish()
                }
            }
        } else if (text.uppercase().startsWith("TESSERA1")) {
            runOnUiThread { hint.setText(R.string.scan_peer) }
        }
    }

    companion object {
        const val INVITE = "invite"

        /** No camera could be started: the code has to be pasted. */
        const val RESULT_NO_CAMERA = RESULT_FIRST_USER
    }
}
