package exact.barcodedetection

import android.content.res.AssetFileDescriptor
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.ImageDecoder
import android.graphics.Point
import android.graphics.Rect
import android.media.ExifInterface
import android.os.Looper
import android.os.ParcelFileDescriptor
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.barcode.BarcodeScanner
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.barcode.common.internal.BarcodeSource
import com.google.mlkit.vision.common.InputImage
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Native
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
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
@Config(sdk = [31], manifest = Config.NONE, shadows = [BarcodeDetectionTest.Host::class,
    BarcodeDetectionTest.Scanning::class, BarcodeDetectionTest.Images::class])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class BarcodeDetectionTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = true
            @JvmStatic @Implementation fun appFile(path: String) = path
            @JvmStatic @Implementation fun changed(topic: String) {}
            @JvmStatic @Implementation fun now() = 125.0
        }
    }

    @Implements(BarcodeScanning::class, isInAndroidSdk = false)
    class Scanning {
        companion object {
            var made = 0
            var closed = 0
            var result: List<Barcode> = emptyList()
            var bitmap: Bitmap? = null
            var size = emptyList<Int>()
            var corners = emptyList<Int>()
            @JvmStatic @Implementation fun getClient(options: BarcodeScannerOptions): BarcodeScanner {
                made++
                return Proxy.newProxyInstance(BarcodeScanner::class.java.classLoader, arrayOf(BarcodeScanner::class.java)) { _, method, args ->
                    when (method.name) {
                        "process" -> {
                            val image = args!![0] as InputImage
                            assertEquals(0, image.rotationDegrees)
                            val pixels = requireNotNull(Shadow.extract<Images>(image).bitmap)
                            bitmap = pixels
                            size = listOf(pixels.width, pixels.height)
                            val dx = minOf(10, (pixels.width - 1) / 2)
                            val dy = minOf(10, (pixels.height - 1) / 2)
                            corners = listOf(
                                pixels.getPixel(dx, dy),
                                pixels.getPixel(pixels.width - 1 - dx, dy),
                                pixels.getPixel(dx, pixels.height - 1 - dy),
                                pixels.getPixel(pixels.width - 1 - dx, pixels.height - 1 - dy),
                            )
                            Tasks.forResult(result)
                        }
                        "close" -> { closed++; null }
                        else -> null
                    }
                } as BarcodeScanner
            }
        }
    }

    @Implements(InputImage::class, isInAndroidSdk = false)
    class Images {
        var bitmap: Bitmap? = null
        @Implementation fun getBitmapInternal() = bitmap
        @Implementation fun getRotationDegrees() = 0
        companion object {
            @JvmStatic @Implementation fun fromBitmap(bitmap: Bitmap, rotation: Int): InputImage {
                assertEquals(0, rotation)
                return Shadow.newInstanceOf(InputImage::class.java).also { Shadow.extract<Images>(it).bitmap = bitmap }
            }
        }
    }

    private lateinit var module: BarcodeDetectionModule
    @Before fun setUp() {
        Scanning.made = 0; Scanning.closed = 0; Scanning.result = emptyList()
        Scanning.bitmap = null; Scanning.size = emptyList(); Scanning.corners = emptyList()
        module = BarcodeDetectionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "barcode-detection"))
    }
    @After fun tearDown() {
        module.destroy {}
        assertTrue(module.work.awaitTermination(10, TimeUnit.SECONDS))
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun call(name: String, args: JSONObject = JSONObject()): JSONObject {
        var result: JSONObject? = null
        module.later(name, args) { result = it }
        return requireNotNull(result)
    }

    @Test fun androidHasABundledDetectorForEveryDeclaredFormat() {
        val answer = call("getSupportedFormats")
        assertTrue(answer.getBoolean("tracks"))
        assertTrue(answer.getJSONObject("android").getBoolean("bundled"))
        val formats = answer.getJSONArray("formats")
        assertEquals(setOf("aztec", "code_128", "code_39", "code_93", "codabar", "data_matrix", "ean_13", "ean_8",
            "itf", "pdf417", "qr_code", "upc_a", "upc_e"), (0 until formats.length()).map { formats.getString(it) }.toSet())
    }

    @Test fun synchronousFormatsAreUnsupportedOffApple() {
        assertEquals("NotSupportedError", call("getSupportedFormatsSync").getString("error"))
    }

    @Test fun formatsValidateAndBothUpcShapesAreRequestedTogether() {
        for (bad in listOf(JSONArray(), JSONArray().put("unknown"), JSONArray().put(4), "qr_code")) {
            assertEquals("TypeError", BarcodeDetectionModule.asked(bad).second!!.getString("error"))
        }
        assertNull(BarcodeDetectionModule.asked(JSONObject.NULL).second)
        assertNull(BarcodeDetectionModule.requestedFormats(null))
        for (name in listOf("upc_a", "ean_13")) {
            assertEquals(setOf(Barcode.FORMAT_UPC_A, Barcode.FORMAT_EAN_13), BarcodeDetectionModule.requestedFormats(setOf(name))!!.toSet())
        }
        for (name in BarcodeDetectionModule.formats) {
            assertTrue(BarcodeDetectionModule.requestedFormats(setOf(name))!!.any { BarcodeDetectionModule.format(it) == name })
        }
        assertEquals("unknown", BarcodeDetectionModule.format(Barcode.FORMAT_UNKNOWN))
    }

    @Test fun upcResultsNormaliseBeforeFilteringWithoutLosingTheirGeometry() {
        for ((format, value) in listOf("upc_a" to "012345678905", "ean_13" to "0012345678905")) {
            for (keep in listOf(null, setOf("upc_a"), setOf("ean_13"), setOf("qr_code"))) {
                val code = JSONObject().put("format", format).put("rawValue", value).put("boundingBox", JSONObject().put("x", 8))
                val found = BarcodeDetectionModule.normalised(listOf(code), keep)
                if (keep == setOf("qr_code")) assertTrue(found.isEmpty()) else {
                    assertEquals(if (keep == setOf("ean_13")) "ean_13" else "upc_a", found.single().getString("format"))
                    assertEquals(if (keep == setOf("ean_13")) "0012345678905" else "012345678905", found.single().getString("rawValue"))
                    assertEquals(8, found.single().getJSONObject("boundingBox").getInt("x"))
                    assertEquals(format, code.getString("format"))
                    assertEquals(value, code.getString("rawValue"))
                }
            }
        }
        val isbn = JSONObject().put("format", "ean_13").put("rawValue", "9780747532743")
        assertTrue(BarcodeDetectionModule.normalised(listOf(isbn), setOf("upc_a")).isEmpty())
    }

    @Test fun barcodeShapeKeepsUprightPixelsAndBinaryPayload() {
        val source = Proxy.newProxyInstance(BarcodeSource::class.java.classLoader, arrayOf(BarcodeSource::class.java)) { _, method, _ ->
            when (method.name) {
                "getFormat" -> Barcode.FORMAT_PDF417
                "getValueType" -> Barcode.TYPE_DRIVER_LICENSE
                "getRawValue" -> "fixture"
                "getRawBytes" -> byteArrayOf(0, 1, -1)
                "getBoundingBox" -> Rect(12, 24, 52, 44)
                "getCornerPoints" -> arrayOf(Point(12, 24), Point(52, 24), Point(52, 44), Point(12, 44))
                else -> null
            }
        } as BarcodeSource
        val shape = BarcodeDetectionModule.shape(Barcode(source))
        assertEquals("fixture", shape.getString("rawValue"))
        assertEquals("pdf417", shape.getString("format"))
        val box = shape.getJSONObject("boundingBox")
        assertEquals(listOf(12, 24, 40, 20), listOf("x", "y", "width", "height").map(box::getInt))
        assertEquals(listOf(12, 52, 52, 12), (0..3).map { shape.getJSONArray("cornerPoints").getJSONObject(it).getInt("x") })
        assertEquals("AAH/", shape.getJSONObject("android").getString("rawBytes"))
        assertEquals("driver_license", shape.getJSONObject("android").getString("valueType"))
    }

    @Test fun emptyUnknownAndNonVideoTracksHaveTheDeclaredAnswers() {
        assertEquals("idle", call("detectedBarcodes").getString("state"))
        assertEquals("NotFoundError", call("detectedBarcodes", JSONObject().put("track", "absent")).getString("error"))
        module.context.tracks.add(dev.exact.canvas.TrackEntry("audio-test", "audio"))
        try {
            assertEquals("NotSupportedError", call("detectedBarcodes", JSONObject().put("track", "audio-test")).getString("error"))
        } finally { module.context.tracks.remove("audio-test") }
        assertEquals("NotFoundError", call("detectBarcodes", JSONObject().put("image", "app:/absent.jpg")).getString("error"))
    }

    @Test fun releasingAScanRemovesOnlyItsObserverAndDestroyRemovesTheRest() {
        val observers = LinkedHashSet<dev.exact.canvas.TrackConsumer>()
        val owner = object : dev.exact.canvas.TrackOwner {
            override fun subscribe(id: String, consumer: dev.exact.canvas.TrackConsumer, start: Boolean, cause: dev.exact.canvas.Cause): () -> Unit =
                throw AssertionError("A barcode scan must never consume the track")
            override fun observe(id: String, observer: dev.exact.canvas.TrackConsumer): () -> Unit {
                observers += observer
                observer.liveVideo(null)
                return { observers -= observer }
            }
        }
        module.context.tracks.add(dev.exact.canvas.TrackEntry("scan-test", "video", owner = owner))
        try {
            val qr = JSONObject().put("track", "scan-test").put("formats", JSONArray().put("qr_code"))
            val pdf = JSONObject().put("track", "scan-test").put("formats", JSONArray().put("pdf417"))
            assertEquals("idle", call("detectedBarcodes", qr).getString("state"))
            call("detectedBarcodes", qr)
            call("detectedBarcodes", pdf)
            assertEquals(2, observers.size)
            module.release("detectedBarcodes", qr)
            assertEquals(1, observers.size)
            module.destroy {}
            assertTrue(observers.isEmpty())
        } finally { module.context.tracks.remove("scan-test") }
    }

    @Test fun aStillIsDecodedUprightForEveryExifOrientation() {
        val file = java.io.File.createTempFile("barcode-orientation", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        val bitmap = Bitmap.createBitmap(80, 40, Bitmap.Config.ARGB_8888)
        val colors = listOf(Color.RED, Color.GREEN, Color.BLUE, Color.YELLOW)
        for (y in 0 until 40) for (x in 0 until 80) bitmap.setPixel(x, y, colors[(if (y < 20) 0 else 2) + (if (x < 40) 0 else 1)])
        // Source corner indices in upright top-left, top-right, bottom-left, bottom-right order.
        val corners = listOf(listOf(0, 1, 2, 3), listOf(1, 0, 3, 2), listOf(3, 2, 1, 0), listOf(2, 3, 0, 1),
            listOf(0, 2, 1, 3), listOf(2, 0, 3, 1), listOf(3, 1, 2, 0), listOf(1, 3, 0, 2))
        try {
            file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 100, it) }
            for (orientation in 1..8) {
                ExifInterface(file.path).apply {
                    setAttribute(ExifInterface.TAG_ORIENTATION, orientation.toString()); saveAttributes()
                }
                val decoded = requireNotNull(module.upright(ImageDecoder.createSource(file)))
                assertEquals(if (orientation >= 5) 40 else 80, decoded.width)
                assertEquals(if (orientation >= 5) 80 else 40, decoded.height)
                assertEquals(decoded.width, decoded.bitmap.width)
                assertEquals(decoded.height, decoded.bitmap.height)
                val positions = listOf(10 to 10, decoded.bitmap.width - 11 to 10, 10 to decoded.bitmap.height - 11,
                    decoded.bitmap.width - 11 to decoded.bitmap.height - 11)
                for ((corner, point) in positions.withIndex()) {
                    val pixel = decoded.bitmap.getPixel(point.first, point.second)
                    val expected = colors[corners[orientation - 1][corner]]
                    for (channel in listOf<(Int) -> Int>(Color::red, Color::green, Color::blue)) {
                        assertEquals("orientation $orientation corner $corner", channel(expected).toDouble(), channel(pixel).toDouble(), 8.0)
                    }
                }
                decoded.bitmap.recycle()
            }
            file.writeText("not an image")
            assertNull(module.upright(ImageDecoder.createSource(file)))
        } finally { bitmap.recycle(); file.delete() }
    }

    private fun detectStill(args: JSONObject): JSONObject {
        val answers = ArrayList<JSONObject>()
        module.later("detectBarcodes", args) { answers += it }
        module.work.submit {}.get(10, TimeUnit.SECONDS)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals("one reply", 1, answers.size)
        return answers.single()
    }

    private fun barcode(format: Int, rawValue: String, box: Rect, corners: Array<Point>): Barcode {
        val source = Proxy.newProxyInstance(BarcodeSource::class.java.classLoader, arrayOf(BarcodeSource::class.java)) { _, method, _ ->
            when (method.name) {
                "getFormat" -> format
                "getValueType" -> Barcode.TYPE_TEXT
                "getRawValue" -> rawValue
                "getBoundingBox" -> box
                "getCornerPoints" -> corners
                else -> null
            }
        } as BarcodeSource
        return Barcode(source)
    }

    /** Writes a valid baseline JPEG of arbitrary size with four colored quadrants without allocating a full bitmap. */
    private fun writeQuadrantJpeg(destination: File, width: Int, height: Int) {
        val dc = arrayOf(
            intArrayOf(-416, -344, 1016),  // top-left: RED
            intArrayOf(176, -672, -856),   // top-right: GREEN
            intArrayOf(-792, 1016, -168),  // bottom-left: BLUE
            intArrayOf(784, -1024, 160),   // bottom-right: YELLOW
        )
        java.io.BufferedOutputStream(destination.outputStream(), 65536).use { out ->
            fun bytes(vararg values: Int) { for (v in values) out.write(v) }
            bytes(0xFF, 0xD8)
            bytes(0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00)
            bytes(0xFF, 0xDB, 0x00, 0x43, 0x00)
            repeat(64) { out.write(1) }
            bytes(0xFF, 0xC0, 0x00, 0x11, 0x08, height ushr 8, height and 0xFF, width ushr 8, width and 0xFF, 0x03,
                0x01, 0x11, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00)
            bytes(0xFF, 0xC4, 0x00, 0x1F, 0x00, 1, 0, 0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)
            bytes(0xFF, 0xC4, 0x00, 0x14, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
            bytes(0xFF, 0xDA, 0x00, 0x0C, 0x03, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x00, 0x3F, 0x00)
            var bitBuf = 0
            var bitCount = 0
            fun putBits(bits: Int, count: Int) {
                bitBuf = (bitBuf shl count) or (bits and ((1 shl count) - 1))
                bitCount += count
                while (bitCount >= 8) {
                    bitCount -= 8
                    val b = (bitBuf ushr bitCount) and 0xFF
                    out.write(b)
                    if (b == 0xFF) out.write(0)
                }
            }
            val prev = IntArray(3)
            val cols = (width + 7) / 8
            val rows = (height + 7) / 8
            for (by in 0 until rows) {
                val top = by * 8 < height / 2
                for (bx in 0 until cols) {
                    val q = (if (top) 0 else 2) + (if (bx * 8 < width / 2) 0 else 1)
                    val target = dc[q]
                    for (c in 0..2) {
                        val diff = target[c] - prev[c]
                        prev[c] = target[c]
                        if (diff == 0) {
                            putBits(0, 2)
                        } else {
                            val abs = if (diff < 0) -diff else diff
                            val cat = 32 - Integer.numberOfLeadingZeros(abs)
                            putBits(15 + cat, 5)
                            putBits(if (diff > 0) diff else diff + (1 shl cat) - 1, cat)
                            putBits(0, 1)
                        }
                    }
                }
            }
            if (bitCount > 0) putBits((1 shl (8 - bitCount)) - 1, 8 - bitCount)
            bytes(0xFF, 0xD9)
        }
    }

    @Test fun largeStillDecodesBoundedAndScalesCoordinatesBackToNaturalUprightPixels() {
        assertEquals(1, BarcodeDetectionModule.sampleSize(0, 0))
        assertEquals(1, BarcodeDetectionModule.sampleSize(-1, 4000))
        assertEquals(1, BarcodeDetectionModule.sampleSize(2048, 2048))
        assertEquals(2, BarcodeDetectionModule.sampleSize(2049, 100))
        assertEquals(2, BarcodeDetectionModule.sampleSize(4096, 3072))
        assertEquals(4, BarcodeDetectionModule.sampleSize(8160, 6120))
        assertEquals(4, BarcodeDetectionModule.sampleSize(6120, 8160))
        assertEquals(16, BarcodeDetectionModule.sampleSize(20000, 200))
        assertEquals(1 shl 20, BarcodeDetectionModule.sampleSize(Int.MAX_VALUE, Int.MAX_VALUE))

        val file = File.createTempFile("barcode-large", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        try {
            // 50 MP photo (8160x6120): decodes at sampleSize=4 -> 2040x1530 (~11.9 MiB instead of 190.5 MiB).
            writeQuadrantJpeg(file, 8160, 6120)
            Scanning.result = listOf(barcode(
                Barcode.FORMAT_QR_CODE, "https://exact.dev",
                Rect(100, 50, 300, 250),
                arrayOf(Point(100, 50), Point(300, 50), Point(300, 250), Point(100, 250)),
            ))
            val answer = detectStill(JSONObject().put("image", file.path))
            assertEquals(listOf(8160, 6120), listOf(answer.getInt("width"), answer.getInt("height")))
            assertTrue("decoded bitmap must stay bounded: ${Scanning.size}", Scanning.size.all { it in 1..2048 })
            assertEquals(listOf(2040, 1530), Scanning.size)
            val found = answer.getJSONArray("barcodes").getJSONObject(0)
            val box = found.getJSONObject("boundingBox")
            assertEquals(listOf(400.0, 200.0, 800.0, 800.0), listOf("x", "y", "width", "height").map(box::getDouble))
            val pts = found.getJSONArray("cornerPoints")
            assertEquals(listOf(400.0, 1200.0, 1200.0, 400.0), (0..3).map { pts.getJSONObject(it).getDouble("x") })
            assertEquals(listOf(200.0, 200.0, 1000.0, 1000.0), (0..3).map { pts.getJSONObject(it).getDouble("y") })
            assertTrue(requireNotNull(Scanning.bitmap).isRecycled)

            // Same 8160x6120 photo with EXIF orientation 6 (90° CW): upright 6120x8160, decoded 1530x2040.
            ExifInterface(file.path).apply { setAttribute(ExifInterface.TAG_ORIENTATION, "6"); saveAttributes() }
            Scanning.result = listOf(barcode(
                Barcode.FORMAT_QR_CODE, "rotated",
                Rect(-5, 100, 1535, 2045),
                arrayOf(Point(-5, 100), Point(1535, 100), Point(1535, 2045), Point(-5, 2045)),
            ))
            val rotated = detectStill(JSONObject().put("image", file.path))
            assertEquals(listOf(6120, 8160), listOf(rotated.getInt("width"), rotated.getInt("height")))
            assertEquals(listOf(1530, 2040), Scanning.size)
            // Orientation 6 rotates corners (TL=BLUE, TR=RED, BL=YELLOW, BR=GREEN).
            val expectedCorners = listOf(Color.BLUE, Color.RED, Color.YELLOW, Color.GREEN)
            for ((index, expected) in expectedCorners.withIndex()) {
                for (channel in listOf<(Int) -> Int>(Color::red, Color::green, Color::blue)) {
                    assertEquals("rotated corner $index", channel(expected).toDouble(), channel(Scanning.corners[index]).toDouble(), 8.0)
                }
            }
            val clamped = rotated.getJSONArray("barcodes").getJSONObject(0)
            val clampedBox = clamped.getJSONObject("boundingBox")
            assertEquals(listOf(0.0, 400.0, 6120.0, 7760.0), listOf("x", "y", "width", "height").map(clampedBox::getDouble))
            val clampedPts = clamped.getJSONArray("cornerPoints")
            assertEquals(listOf(0.0, 6120.0, 6120.0, 0.0), (0..3).map { clampedPts.getJSONObject(it).getDouble("x") })
            assertEquals(listOf(400.0, 400.0, 8160.0, 8160.0), (0..3).map { clampedPts.getJSONObject(it).getDouble("y") })

            // Odd dimensions (4095x3073): each axis scales independently for decoder rounding.
            writeQuadrantJpeg(file, 4095, 3073)
            Scanning.result = listOf(barcode(
                Barcode.FORMAT_EAN_13, "9780747532743",
                Rect(100, 50, 300, 250),
                arrayOf(Point(100, 50), Point(300, 50), Point(300, 250), Point(100, 250)),
            ))
            val odd = detectStill(JSONObject().put("image", file.path))
            assertEquals(listOf(4095, 3073), listOf(odd.getInt("width"), odd.getInt("height")))
            assertTrue(Scanning.size.all { it in 1..2048 })
            val sx = 4095.0 / Scanning.size[0]
            val sy = 3073.0 / Scanning.size[1]
            val oddBox = odd.getJSONArray("barcodes").getJSONObject(0).getJSONObject("boundingBox")
            assertEquals(100 * sx, oddBox.getDouble("x"), 1e-6)
            assertEquals(50 * sy, oddBox.getDouble("y"), 1e-6)
            assertEquals(200 * sx, oddBox.getDouble("width"), 1e-6)
            assertEquals(200 * sy, oddBox.getDouble("height"), 1e-6)

            // Extreme aspect ratio (20000x200): stays strictly bounded and scales back.
            writeQuadrantJpeg(file, 20000, 200)
            Scanning.result = listOf(barcode(
                Barcode.FORMAT_CODE_128, "wide",
                Rect(10, 2, 110, 10),
                arrayOf(Point(10, 2), Point(110, 2), Point(110, 10), Point(10, 10)),
            ))
            val wide = detectStill(JSONObject().put("image", file.path))
            assertEquals(listOf(20000, 200), listOf(wide.getInt("width"), wide.getInt("height")))
            assertTrue("extreme aspect ratio must stay bounded: ${Scanning.size}", Scanning.size.all { it in 1..2048 })

            // Non-oversized still (80x40): sampleSize=1, exact unscaled integer geometry.
            writeQuadrantJpeg(file, 80, 40)
            Scanning.result = listOf(barcode(
                Barcode.FORMAT_QR_CODE, "small",
                Rect(12, 8, 52, 28),
                arrayOf(Point(12, 8), Point(52, 8), Point(52, 28), Point(12, 28)),
            ))
            val small = detectStill(JSONObject().put("image", file.path))
            assertEquals(listOf(80, 40), Scanning.size)
            val smallBox = small.getJSONArray("barcodes").getJSONObject(0).getJSONObject("boundingBox")
            assertEquals(listOf(12, 8, 40, 20), listOf("x", "y", "width", "height").map(smallBox::getInt))
            assertEquals(5, Scanning.closed)
        } finally { file.delete() }
    }

    @Test fun emptyTruncatedAndReplacedStillsAreHandledSafely() {
        val file = File.createTempFile("barcode-edge", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        try {
            // Empty 0-byte file and truncated JPEG fail cleanly as InvalidStateError: decode without creating a scanner.
            file.writeBytes(ByteArray(0))
            val empty = detectStill(JSONObject().put("image", file.path))
            assertEquals("InvalidStateError", empty.getString("error"))
            assertEquals("decode", empty.getString("message"))

            writeQuadrantJpeg(file, 80, 40)
            val full = file.readBytes()
            file.writeBytes(full.copyOf(32))
            val truncated = detectStill(JSONObject().put("image", file.path))
            assertEquals("InvalidStateError", truncated.getString("error"))
            assertEquals("decode", truncated.getString("message"))
            assertEquals(0, Scanning.made)

            // Replacing the path during open still decodes the opened file's header and pixels atomically.
            writeQuadrantJpeg(file, 80, 40)
            ExifInterface(file.path).apply { setAttribute(ExifInterface.TAG_ORIENTATION, "6"); saveAttributes() }
            var opened = 0
            val source = ImageDecoder.createSource {
                opened++
                val fd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
                val replacement = File.createTempFile("barcode-replaced", ".jpg", file.parentFile)
                writeQuadrantJpeg(replacement, 240, 160)
                assertTrue(replacement.renameTo(file))
                AssetFileDescriptor(fd, 0, AssetFileDescriptor.UNKNOWN_LENGTH)
            }
            val decoded = requireNotNull(module.upright(source))
            try {
                assertEquals(1, opened)
                assertEquals(listOf(40, 80, 40, 80), listOf(decoded.width, decoded.height, decoded.bitmap.width, decoded.bitmap.height))
            } finally { decoded.bitmap.recycle() }

            // A file that vanishes before decode propagates FileNotFoundException so still() answers NotFoundError.
            val vanished = File(file.parentFile, "barcode-vanished-${System.nanoTime()}.jpg")
            assertThrows(java.io.FileNotFoundException::class.java) {
                module.upright(ImageDecoder.createSource(vanished))
            }
        } finally { file.delete() }
    }
}
