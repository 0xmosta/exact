package exact.textdetection

import android.content.ComponentCallbacks2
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
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.Text
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.TextRecognizer
import com.google.mlkit.vision.text.TextRecognizerOptionsInterface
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
import org.robolectric.util.ReflectionHelpers
import java.io.File
import java.lang.reflect.Proxy
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [TextDetectionTest.Host::class,
    TextDetectionTest.Recognition::class, TextDetectionTest.Images::class])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class TextDetectionTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            var agent = false
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = agent
            @JvmStatic @Implementation fun appFile(path: String) = path
            @JvmStatic @Implementation fun extensionLog(name: String, line: String) {}
        }
    }

    @Implements(TextRecognition::class, isInAndroidSdk = false)
    class Recognition {
        companion object {
            var made = 0
            var closed = 0
            var processed = 0
            var failure: Exception? = null
            var creationFailure = false
            var result: Text? = null
            var bitmap: Bitmap? = null
            var corners = emptyList<Int>()
            var size = emptyList<Int>()
            @JvmStatic @Implementation fun getClient(options: TextRecognizerOptionsInterface): TextRecognizer {
                made++
                if (creationFailure) throw IllegalStateException("cannot load model")
                return Proxy.newProxyInstance(TextRecognizer::class.java.classLoader, arrayOf(TextRecognizer::class.java)) { _, method, args ->
                    when (method.name) {
                        "process" -> {
                            processed++
                            val image = args!![0] as InputImage
                            assertEquals(0, image.rotationDegrees)
                            bitmap = image.bitmapInternal
                            val pixels = requireNotNull(bitmap)
                            size = listOf(pixels.width, pixels.height)
                            val dx = minOf(10, (pixels.width - 1) / 2)
                            val dy = minOf(10, (pixels.height - 1) / 2)
                            corners = listOf(pixels.getPixel(dx, dy), pixels.getPixel(pixels.width - 1 - dx, dy),
                                pixels.getPixel(pixels.width - 1 - dx, pixels.height - 1 - dy), pixels.getPixel(dx, pixels.height - 1 - dy))
                            failure?.let { Tasks.forException<Text>(it) } ?: Tasks.forResult(requireNotNull(result))
                        }
                        "close" -> { closed++; null }
                        else -> null
                    }
                } as TextRecognizer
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

    private lateinit var module: TextDetectionModule
    private lateinit var file: File
    @Before fun setUp() {
        Host.agent = false
        Recognition.made = 0; Recognition.closed = 0; Recognition.processed = 0
        Recognition.failure = null; Recognition.creationFailure = false; Recognition.bitmap = null
        Recognition.corners = emptyList(); Recognition.size = emptyList()
        Recognition.result = result(emptyList())
        module = TextDetectionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "text-detection"))
        file = File.createTempFile("text-detection", ".jpg", RuntimeEnvironment.getApplication().cacheDir)
        val bitmap = Bitmap.createBitmap(80, 40, Bitmap.Config.ARGB_8888)
        for (y in 0 until 40) for (x in 0 until 80) {
            bitmap.setPixel(x, y, if (y < 20) { if (x < 40) Color.RED else Color.GREEN }
                else { if (x < 40) Color.YELLOW else Color.BLUE })
        }
        file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 100, it) }
        bitmap.recycle()
    }
    @After fun tearDown() {
        TextDetectionModule.optionsHatch = null
        module.destroy {}
        assertTrue(module.work.awaitTermination(10, TimeUnit.SECONDS))
        shadowOf(Looper.getMainLooper()).idle()
        file.delete()
    }

    private fun result(lines: List<List<Pair<String, String>>>): Text = Text("", lines.map { values ->
        val box = Rect(12, 24, 52, 44)
        val points = listOf(Point(12, 24), Point(52, 24), Point(50, 44), Point(10, 44))
        Text.TextBlock("", box, points, "und", null, values.map { (value, language) ->
            Text.Line(value, box, points, language, null, emptyList<Text.Element>(), 1f, 0f)
        })
    })
    private fun call(name: String = "detectText", args: JSONObject = JSONObject().put("image", file.path)): JSONObject {
        val answers = ArrayList<JSONObject>()
        module.later(name, args) { answers += it }
        module.work.submit {}.get(10, TimeUnit.SECONDS)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals("one reply", 1, answers.size)
        return answers.single()
    }

    @Test fun availabilityNeedsNoModelAndMatchesRequestedLatinLanguages() {
        val defaults = call("textDetectorAvailability", JSONObject())
        assertEquals("available", defaults.getString("availability"))
        assertFalse(defaults.has("reason"))
        assertEquals("Latn", defaults.getJSONObject("android").getString("script"))
        val languages = defaults.getJSONArray("languages")
        assertTrue((0 until languages.length()).map(languages::getString).containsAll(listOf("en", "fr", "sr-Latn", "ace", "cy")))
        for (value in listOf(JSONArray("[\"en-US\",\"FR_ca\",\"en\",\"sr-Latn-BA\"]"), JSONArray())) {
            val answer = call("textDetectorAvailability", JSONObject().put("languages", value))
            assertEquals("available", answer.getString("availability"))
            assertEquals(if (value.length() == 0) "[]" else "[\"en\",\"fr\",\"sr-Latn\"]", answer.getJSONArray("languages").toString())
        }
        assertEquals(0, Recognition.made)
        assertEquals("de", TextDetectionModule.match("de-1901"))
        assertEquals("NotSupportedError", call("textDetectorAvailabilitySync").getString("error"))
    }

    @Test fun unsupportedLanguagesRefuseAvailabilityAndDetectionBeforeReadingAFile() {
        for (tag in listOf("ja", "zh-TW", "hi", "ru", "sr-Cyrl", "en-Cyrl", "zz")) {
            val args = JSONObject().put("languages", JSONArray().put("en").put(tag)).put("image", "absent")
            val available = call("textDetectorAvailability", args)
            assertEquals("unavailable", available.getString("availability"))
            assertEquals("unsupported-options", available.getString("reason"))
            assertEquals(0, available.getJSONArray("languages").length())
            assertEquals("NotSupportedError", call(args = args).getString("error"))
        }
        assertEquals(0, Recognition.made)
    }

    private val unsupportedScripts = listOf("sr", "sr-RS", "sr-BA", "sr-ME", "ms-zsm-Arab")

    @Test fun unsupportedScriptsRefuseAvailability() {
        val answers = unsupportedScripts.map { tag ->
            val answer = call("textDetectorAvailability", JSONObject().put("languages", JSONArray().put("en").put(tag)))
            listOf(tag, TextDetectionModule.match(tag), answer.getString("availability"),
                answer.optString("reason"), answer.getJSONArray("languages").toString())
        }
        assertEquals(unsupportedScripts.map { listOf(it, null, "unavailable", "unsupported-options", "[]") }, answers)
        assertEquals(0, Recognition.made)
    }

    @Test fun unsupportedScriptsRefuseDetection() {
        val answers = unsupportedScripts.map { tag ->
            tag to call(args = JSONObject().put("image", file.path).put("languages", JSONArray().put(tag))).optString("error")
        }
        assertEquals(unsupportedScripts.map { it to "NotSupportedError" }, answers)
        assertEquals(0, Recognition.processed)
    }

    @Test fun explicitLatinAndPrivateUseSubtagsKeepTheirSupportedLanguage() {
        for ((tag, language) in listOf("sr-Latn-RS" to "sr-Latn", "ms-zsm-Latn" to "ms", "en-x-Arab" to "en")) {
            assertEquals(tag, language, TextDetectionModule.match(tag))
            val args = JSONObject().put("image", file.path).put("languages", JSONArray().put(tag))
            val answer = call("textDetectorAvailability", args)
            assertEquals(tag, "available", answer.getString("availability"))
            assertEquals(tag, JSONArray().put(language).toString(), answer.getJSONArray("languages").toString())
            assertFalse(tag, call(args = args).has("error"))
        }
        assertEquals(3, Recognition.processed)
    }

    @Test fun detectionFlattensLinesInPlatformOrderAndKeepsPixelGeometryAndLanguage() {
        Recognition.result = result(listOf(listOf("First line" to "en", "Deuxième" to "fr"), listOf("Third" to "und")))
        val answer = call(args = JSONObject().put("image", file.path).put("languages", JSONArray("[\"en-US\",\"fr\"]")))
        assertEquals(80, answer.getInt("width")); assertEquals(40, answer.getInt("height"))
        val texts = answer.getJSONArray("texts")
        assertEquals(listOf("First line", "Deuxième", "Third"), (0..2).map { texts.getJSONObject(it).getString("rawValue") })
        assertEquals(listOf("en", "fr", "und"), (0..2).map { texts.getJSONObject(it).getJSONObject("android").getString("recognizedLanguage") })
        val line = texts.getJSONObject(0)
        val box = line.getJSONObject("boundingBox")
        assertEquals(listOf(12, 24, 40, 20), listOf("x", "y", "width", "height").map(box::getInt))
        assertEquals(listOf(12, 52, 50, 10), (0..3).map { line.getJSONArray("cornerPoints").getJSONObject(it).getInt("x") })
        assertTrue(requireNotNull(Recognition.bitmap).isRecycled)
    }

    @Test fun emptyDetectionIsASuccess() {
        val answer = call()
        assertEquals(0, answer.getJSONArray("texts").length())
        assertEquals(80, answer.getInt("width"))
        assertEquals(40, answer.getInt("height"))
    }

    @Test fun missingAndUndecodableFilesDoNotReachTheRecognizer() {
        assertEquals("NotFoundError", call(args = JSONObject().put("image", file.path + ".missing")).getString("error"))
        file.writeText("not an image")
        val answer = call()
        assertEquals("InvalidStateError", answer.getString("error"))
        assertEquals("decode", answer.getString("message"))
        assertEquals(0, Recognition.made)
    }

    @Test fun creationAndProcessingFailuresReplyOnceAndReleaseTheImage() {
        Recognition.creationFailure = true
        assertEquals("OperationError", call().getString("error"))
        Recognition.creationFailure = false
        Recognition.failure = IllegalStateException("recognition failed")
        val answer = call()
        assertEquals("OperationError", answer.getString("error"))
        assertEquals("recognition failed", answer.getString("message"))
        assertTrue(requireNotNull(Recognition.bitmap).isRecycled)
    }

    @Test fun everyExifOrientationReachesRecognitionUpright() {
        // Source corners clockwise from top left: red, green, blue, yellow.
        val expected = listOf(
            listOf(Color.RED, Color.GREEN, Color.BLUE, Color.YELLOW),
            listOf(Color.GREEN, Color.RED, Color.YELLOW, Color.BLUE),
            listOf(Color.BLUE, Color.YELLOW, Color.RED, Color.GREEN),
            listOf(Color.YELLOW, Color.BLUE, Color.GREEN, Color.RED),
            listOf(Color.RED, Color.YELLOW, Color.BLUE, Color.GREEN),
            listOf(Color.YELLOW, Color.RED, Color.GREEN, Color.BLUE),
            listOf(Color.BLUE, Color.GREEN, Color.RED, Color.YELLOW),
            listOf(Color.GREEN, Color.BLUE, Color.YELLOW, Color.RED),
        )
        for (orientation in 1..8) {
            ExifInterface(file.path).apply { setAttribute(ExifInterface.TAG_ORIENTATION, orientation.toString()); saveAttributes() }
            val answer = call()
            val size = if (orientation >= 5) listOf(40, 80) else listOf(80, 40)
            assertEquals(size, listOf(answer.getInt("width"), answer.getInt("height")))
            assertEquals(size, Recognition.size)
            for ((corner, color) in expected[orientation - 1].withIndex()) {
                val actual = Recognition.corners[corner]
                // JPEG compression can change a channel slightly, even away from an edge.
                for (channel in listOf(Color::red, Color::green, Color::blue)) {
                    assertTrue("orientation $orientation corner $corner: expected $color, got $actual",
                        kotlin.math.abs(channel(color) - channel(actual)) <= 8)
                }
            }
        }
    }

    @Test fun theClientIsReusedUntilMemoryPressure() {
        var hatches = 0
        TextDetectionModule.optionsHatch = { assertSame(Looper.getMainLooper(), Looper.myLooper()); hatches++ }
        call(); call()
        assertEquals(1, Recognition.made)
        assertTrue(hatches > 0)
        val memory = ReflectionHelpers.getField<ComponentCallbacks2>(module, "memory")
        memory.onLowMemory()
        module.work.submit {}.get(10, TimeUnit.SECONDS)
        assertEquals(1, Recognition.closed)
        call()
        assertEquals(2, Recognition.made)
        assertEquals(3, Recognition.processed)
    }

    @Test fun theAgentRunsRecognitionWithoutCallingAHatch() {
        module.destroy {}
        assertTrue(module.work.awaitTermination(10, TimeUnit.SECONDS))
        Host.agent = true
        module = TextDetectionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "text-detection"))
        TextDetectionModule.optionsHatch = { throw AssertionError("agent called the hatch") }
        assertEquals(0, call().getJSONArray("texts").length())
        assertEquals(1, Recognition.processed)
    }

    /** Writes a valid baseline JPEG of arbitrary size with four colored quadrants without allocating a full bitmap. */
    private fun writeQuadrantJpeg(destination: File, width: Int, height: Int) {
        val dc = arrayOf(
            intArrayOf(-416, -344, 1016),  // top-left: RED
            intArrayOf(176, -672, -856),   // top-right: GREEN
            intArrayOf(784, -1024, 160),   // bottom-left: YELLOW
            intArrayOf(-792, 1016, -168),  // bottom-right: BLUE
        )
        java.io.BufferedOutputStream(destination.outputStream(), 65536).use { out ->
            fun bytes(vararg values: Int) { for (v in values) out.write(v) }
            bytes(0xFF, 0xD8)
            bytes(0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00)
            bytes(0xFF, 0xDB, 0x00, 0x43, 0x00)
            repeat(64) { out.write(1) }
            bytes(0xFF, 0xC0, 0x00, 0x11, 0x08, height ushr 8, height and 0xFF, width ushr 8, width and 0xFF, 0x03,
                0x01, 0x11, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00)
            // DC table 0: category 0 -> 0 (1 bit); categories 1..11 -> 10000..11010 (5 bits).
            bytes(0xFF, 0xC4, 0x00, 0x1F, 0x00, 1, 0, 0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)
            // AC table 0: EOB (0x00) -> 0 (1 bit).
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
                            putBits(0, 2) // DC cat 0 (0) + AC EOB (0)
                        } else {
                            val abs = if (diff < 0) -diff else diff
                            val cat = 32 - Integer.numberOfLeadingZeros(abs)
                            putBits(15 + cat, 5)
                            putBits(if (diff > 0) diff else diff + (1 shl cat) - 1, cat)
                            putBits(0, 1) // AC EOB
                        }
                    }
                }
            }
            if (bitCount > 0) putBits((1 shl (8 - bitCount)) - 1, 8 - bitCount)
            bytes(0xFF, 0xD9)
        }
    }

    @Test fun largeStillDecodesBoundedAndScalesCoordinatesBackToNaturalUprightPixels() {
        assertEquals(1, TextDetectionModule.sampleSize(0, 0))
        assertEquals(1, TextDetectionModule.sampleSize(-1, 4000))
        assertEquals(1, TextDetectionModule.sampleSize(2048, 2048))
        assertEquals(2, TextDetectionModule.sampleSize(2049, 100))
        assertEquals(2, TextDetectionModule.sampleSize(4096, 3072))
        assertEquals(4, TextDetectionModule.sampleSize(8160, 6120))
        assertEquals(4, TextDetectionModule.sampleSize(6120, 8160))
        assertEquals(16, TextDetectionModule.sampleSize(20000, 200))
        assertEquals(1 shl 20, TextDetectionModule.sampleSize(Int.MAX_VALUE, Int.MAX_VALUE))

        // 50 MP photo (8160x6120): decodes at sampleSize=4 -> 2040x1530 (~11.9 MiB instead of 190.5 MiB).
        writeQuadrantJpeg(file, 8160, 6120)
        val box = Rect(100, 50, 300, 250)
        val corners = listOf(Point(100, 50), Point(300, 50), Point(295, 250), Point(95, 250))
        Recognition.result = Text("", listOf(Text.TextBlock("", box, corners, "en", null, listOf(
            Text.Line("Scaled line", box, corners, "en", null, emptyList<Text.Element>(), 1f, 0f)
        ))))
        val answer = call()
        assertEquals(listOf(8160, 6120), listOf(answer.getInt("width"), answer.getInt("height")))
        assertTrue("decoded bitmap must stay bounded: ${Recognition.size}", Recognition.size.all { it in 1..2048 })
        assertEquals(listOf(2040, 1530), Recognition.size)
        val line = answer.getJSONArray("texts").getJSONObject(0)
        val scaledBox = line.getJSONObject("boundingBox")
        assertEquals(listOf(400.0, 200.0, 800.0, 800.0), listOf("x", "y", "width", "height").map(scaledBox::getDouble))
        val pts = line.getJSONArray("cornerPoints")
        assertEquals(listOf(400.0, 1200.0, 1180.0, 380.0), (0..3).map { pts.getJSONObject(it).getDouble("x") })
        assertEquals(listOf(200.0, 200.0, 1000.0, 1000.0), (0..3).map { pts.getJSONObject(it).getDouble("y") })
        assertTrue(requireNotNull(Recognition.bitmap).isRecycled)

        // Same 8160x6120 photo with EXIF orientation 6 (90° CW): upright 6120x8160, decoded 1530x2040.
        ExifInterface(file.path).apply { setAttribute(ExifInterface.TAG_ORIENTATION, "6"); saveAttributes() }
        val edgeBox = Rect(-4, 100, 1534, 2044)
        val edgePts = listOf(Point(-4, 100), Point(1534, 100), Point(1534, 2044), Point(-4, 2044))
        Recognition.result = Text("", listOf(Text.TextBlock("", edgeBox, edgePts, "en", null, listOf(
            Text.Line("Rotated line", edgeBox, edgePts, "en", null, emptyList<Text.Element>(), 1f, 0f)
        ))))
        val rotated = call()
        assertEquals(listOf(6120, 8160), listOf(rotated.getInt("width"), rotated.getInt("height")))
        assertEquals(listOf(1530, 2040), Recognition.size)
        // Orientation 6 rotates corners clockwise from top-left: YELLOW, RED, GREEN, BLUE.
        for ((index, expected) in listOf(Color.YELLOW, Color.RED, Color.GREEN, Color.BLUE).withIndex()) {
            for (channel in listOf<(Int) -> Int>(Color::red, Color::green, Color::blue)) {
                assertTrue("rotated corner $index", kotlin.math.abs(channel(expected) - channel(Recognition.corners[index])) <= 8)
            }
        }
        val clampedLine = rotated.getJSONArray("texts").getJSONObject(0)
        val clampedBox = clampedLine.getJSONObject("boundingBox")
        assertEquals(listOf(0.0, 400.0, 6120.0, 7760.0), listOf("x", "y", "width", "height").map(clampedBox::getDouble))
        val clampedPts = clampedLine.getJSONArray("cornerPoints")
        assertEquals(listOf(0.0, 6120.0, 6120.0, 0.0), (0..3).map { clampedPts.getJSONObject(it).getDouble("x") })
        assertEquals(listOf(400.0, 400.0, 8160.0, 8160.0), (0..3).map { clampedPts.getJSONObject(it).getDouble("y") })

        // Odd dimensions (4095x3073): each axis scales independently for decoder rounding.
        writeQuadrantJpeg(file, 4095, 3073)
        Recognition.result = Text("", listOf(Text.TextBlock("", box, corners, "en", null, listOf(
            Text.Line("Odd line", box, corners, "en", null, emptyList<Text.Element>(), 1f, 0f)
        ))))
        val odd = call()
        assertEquals(listOf(4095, 3073), listOf(odd.getInt("width"), odd.getInt("height")))
        assertTrue(Recognition.size.all { it in 1..2048 })
        val sx = 4095.0 / Recognition.size[0]
        val sy = 3073.0 / Recognition.size[1]
        val oddBox = odd.getJSONArray("texts").getJSONObject(0).getJSONObject("boundingBox")
        assertEquals(100 * sx, oddBox.getDouble("x"), 1e-6)
        assertEquals(50 * sy, oddBox.getDouble("y"), 1e-6)
        assertEquals(200 * sx, oddBox.getDouble("width"), 1e-6)
        assertEquals(200 * sy, oddBox.getDouble("height"), 1e-6)

        // Extreme aspect ratio (20000x200): stays strictly bounded and scales back.
        writeQuadrantJpeg(file, 20000, 200)
        Recognition.result = result(emptyList())
        val wide = call()
        assertEquals(listOf(20000, 200), listOf(wide.getInt("width"), wide.getInt("height")))
        assertTrue("extreme aspect ratio must stay bounded: ${Recognition.size}", Recognition.size.all { it in 1..2048 })
    }

    @Test fun emptyTruncatedAndReplacedStillsAreHandledSafely() {
        file.writeBytes(ByteArray(0))
        val empty = call()
        assertEquals("InvalidStateError", empty.getString("error"))
        assertEquals("decode", empty.getString("message"))

        writeQuadrantJpeg(file, 80, 40)
        val full = file.readBytes()
        file.writeBytes(full.copyOf(32))
        val truncated = call()
        assertEquals("InvalidStateError", truncated.getString("error"))
        assertEquals("decode", truncated.getString("message"))
        assertEquals(0, Recognition.made)

        writeQuadrantJpeg(file, 80, 40)
        ExifInterface(file.path).apply { setAttribute(ExifInterface.TAG_ORIENTATION, "6"); saveAttributes() }
        var opened = 0
        val source = ImageDecoder.createSource {
            opened++
            val fd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val replacement = File.createTempFile("text-replaced", ".jpg", file.parentFile)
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
        val vanished = File(file.parentFile, "text-vanished-${System.nanoTime()}.jpg")
        assertThrows(java.io.FileNotFoundException::class.java) {
            module.upright(ImageDecoder.createSource(vanished))
        }
    }
}
