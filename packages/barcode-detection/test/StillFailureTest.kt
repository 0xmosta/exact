package exact.barcodedetection

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.os.Looper
import com.google.mlkit.vision.barcode.BarcodeScanner
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.common.InputImage
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Native
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadow.api.Shadow
import java.io.File
import java.lang.reflect.Proxy
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [StillFailureTest.Host::class])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class StillFailureTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun appFile(path: String) = path
        }
    }

    @Implements(ImageDecoder::class)
    class Decoder {
        companion object {
            var allocated: Bitmap? = null
            @JvmStatic @Implementation fun decodeBitmap(
                source: ImageDecoder.Source,
                listener: ImageDecoder.OnHeaderDecodedListener,
            ): Bitmap = allocated ?: throw OutOfMemoryError("large photo")
        }
    }

    @Implements(InputImage::class, isInAndroidSdk = false)
    class Images {
        companion object {
            var decoded: Bitmap? = null
            @JvmStatic @Implementation fun fromBitmap(bitmap: Bitmap, rotation: Int): InputImage {
                decoded = bitmap
                return Shadow.newInstanceOf(InputImage::class.java)
            }
        }
    }

    @Implements(BarcodeScanning::class, isInAndroidSdk = false)
    class FailingScanner {
        companion object {
            var closed = 0
            @JvmStatic @Implementation fun getClient(options: BarcodeScannerOptions): BarcodeScanner =
                Proxy.newProxyInstance(BarcodeScanner::class.java.classLoader, arrayOf(BarcodeScanner::class.java)) { _, method, _ ->
                    when (method.name) {
                        "process" -> throw OutOfMemoryError("scan photo")
                        "close" -> { closed++; null }
                        else -> null
                    }
                } as BarcodeScanner
        }
    }

    private fun runStill(file: File): JSONObject {
        val app = RuntimeEnvironment.getApplication()
        val module = BarcodeDetectionModule(ExtensionContext(app, "barcode-detection"))
        val answers = ArrayList<JSONObject>()
        try {
            module.later("detectBarcodes", JSONObject().put("image", file.path)) { answers += it }
            module.work.shutdown()
            assertTrue(module.work.awaitTermination(10, TimeUnit.SECONDS))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals(1, answers.size)
            return answers.single()
        } finally { module.destroy {} }
    }

    @Test
    @Config(shadows = [Decoder::class])
    fun decodingAnErrorStillRepliesExactlyOnce() {
        val file = File.createTempFile("barcode-oom", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        try {
            val answer = runStill(file)
            assertEquals("OperationError", answer.getString("error"))
            assertEquals("large photo", answer.getString("message"))
        } finally { file.delete() }
    }

    @Test
    @Config(shadows = [Decoder::class])
    fun zeroDimensionsRecycleAnyAllocatedBitmapAndFailDecode() {
        val file = File.createTempFile("barcode-zero", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        val bitmap = Bitmap.createBitmap(80, 40, Bitmap.Config.ARGB_8888)
        Decoder.allocated = bitmap
        try {
            val answer = runStill(file)
            assertEquals("InvalidStateError", answer.getString("error"))
            assertEquals("decode", answer.getString("message"))
            assertTrue(bitmap.isRecycled)
        } finally { Decoder.allocated = null; bitmap.recycle(); file.delete() }
    }

    @Test
    @Config(shadows = [Images::class, FailingScanner::class])
    fun anErrorAfterDecodingRecyclesTheAllocatedBitmapAndClosesTheScanner() {
        Images.decoded = null
        FailingScanner.closed = 0
        val file = File.createTempFile("barcode-scan-oom", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        val source = Bitmap.createBitmap(80, 40, Bitmap.Config.ARGB_8888)
        try {
            file.outputStream().use { source.compress(Bitmap.CompressFormat.JPEG, 100, it) }
            val answer = runStill(file)
            assertEquals("OperationError", answer.getString("error"))
            assertEquals("scan photo", answer.getString("message"))
            assertTrue(requireNotNull(Images.decoded).isRecycled)
            assertEquals(1, FailingScanner.closed)
        } finally { source.recycle(); file.delete() }
    }
}
