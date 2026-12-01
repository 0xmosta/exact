// ML Kit's bundled detector for stills and non-consuming camera scans (LLP 1133.027 D4, D5, D14).
package exact.barcodedetection

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.os.Handler
import android.os.Looper
import android.util.Base64
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.barcode.BarcodeScanner
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.common.InputImage
import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.TrackError
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import kotlin.math.max

class BarcodeDetectionModule(context: ExtensionContext) : ExactExtension(context) {
    internal val work = Executors.newSingleThreadExecutor { Thread(it, "exact.barcode-detection") }
    internal val main = Handler(Looper.getMainLooper())
    private val scans = HashMap<String, Scan>()
    private val groups = HashMap<String, MutableMap<String, Double>>()
    private val stills = ArrayDeque<JSONObject>()

    internal fun say(line: String) = context.log("barcode-detection: $line")

    internal fun disclose() {
        if (!context.agent) return
        val active = scans.toSortedMap().flatMap { (key, scan) ->
            groups[key].orEmpty().values.distinct().sorted().map(scan::disclosure)
        }
        context.state(JSONObject().put("scans", JSONArray(active)).put("stills", JSONArray(stills.toList())))
    }

    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) {
        when (name) {
            "getSupportedFormats" -> reply(supported())
            "detectBarcodes" -> still(args, reply)
            "detectedBarcodes" -> scan(args, reply)
            else -> reply(JSONObject().put("error", "NotSupportedError"))
        }
    }

    // Formats (D1, D11)

    companion object {
        // Cap the decoded bitmap's longer side so a 50 MP still (8160×6120, ~190.5 MiB ARGB)
        // stays within a ~16 MiB bound (<= 2048×2048) while keeping barcode bars above ML Kit's
        // recommended resolution (LLP 1133.027 D4).
        const val DECODE_SIDE = 2048

        /** The power of two the decoder samples by so the longer side is at most [DECODE_SIDE]. */
        internal fun sampleSize(width: Int, height: Int): Int {
            if (width <= 0 || height <= 0) return 1
            val longest = max(width, height).toLong()
            var sample = 1
            while (longest > DECODE_SIDE.toLong() * sample) sample *= 2
            return sample
        }

        val formats = listOf("aztec", "code_128", "code_39", "code_93", "codabar", "data_matrix", "ean_13", "ean_8", "itf", "pdf417", "qr_code", "upc_a", "upc_e")

        private val byName = mapOf(
            "aztec" to Barcode.FORMAT_AZTEC, "code_128" to Barcode.FORMAT_CODE_128, "code_39" to Barcode.FORMAT_CODE_39,
            "code_93" to Barcode.FORMAT_CODE_93, "codabar" to Barcode.FORMAT_CODABAR, "data_matrix" to Barcode.FORMAT_DATA_MATRIX,
            "ean_13" to Barcode.FORMAT_EAN_13, "ean_8" to Barcode.FORMAT_EAN_8, "itf" to Barcode.FORMAT_ITF,
            "pdf417" to Barcode.FORMAT_PDF417, "qr_code" to Barcode.FORMAT_QR_CODE, "upc_a" to Barcode.FORMAT_UPC_A,
            "upc_e" to Barcode.FORMAT_UPC_E,
        )

        /** The web's name for an ML Kit format, or `unknown`. */
        fun format(f: Int): String = byName.entries.firstOrNull { it.value == f }?.key ?: "unknown"

        private val valueTypes = mapOf(
            Barcode.TYPE_CONTACT_INFO to "contact_info", Barcode.TYPE_EMAIL to "email", Barcode.TYPE_ISBN to "isbn",
            Barcode.TYPE_PHONE to "phone", Barcode.TYPE_PRODUCT to "product", Barcode.TYPE_SMS to "sms",
            Barcode.TYPE_TEXT to "text", Barcode.TYPE_URL to "url", Barcode.TYPE_WIFI to "wifi", Barcode.TYPE_GEO to "geo",
            Barcode.TYPE_CALENDAR_EVENT to "calendar_event", Barcode.TYPE_DRIVER_LICENSE to "driver_license",
        )

        fun supported(): JSONObject = JSONObject().put("formats", JSONArray(formats)).put("tracks", true)
            .put("android", JSONObject().put("bundled", true))

        /** The formats asked: null for all; or D2's `TypeError` as the error. */
        fun asked(value: Any?): Pair<Set<String>?, JSONObject?> {
            if (value == null || value == JSONObject.NULL) return null to null
            val list = (value as? JSONArray)?.let { a -> (0 until a.length()).map { a.optString(it) } }
            if (list == null || list.isEmpty() || !list.all(formats::contains)) {
                return null to JSONObject().put("error", "TypeError").put("message", "formats name D1's barcode formats")
            }
            return list.toSet() to null
        }

        /** Ask both UPC shapes whenever either is requested, before normalising and filtering (D11). */
        fun requestedFormats(keep: Set<String>?): List<Int>? = keep?.let {
            if ("upc_a" in it || "ean_13" in it) it + setOf("upc_a", "ean_13") else it
        }?.mapNotNull(byName::get)

        fun scanner(keep: Set<String>?): BarcodeScanner {
            val want = requestedFormats(keep)
            val options = BarcodeScannerOptions.Builder()
            if (want.isNullOrEmpty()) options.setBarcodeFormats(Barcode.FORMAT_ALL_FORMATS)
            else options.setBarcodeFormats(want.first(), *want.drop(1).toIntArray())
            return BarcodeScanning.getClient(options.build())
        }

        /** One ML Kit barcode, in the upright image's pixels, its corners clockwise from the top left. */
        fun shape(b: Barcode): JSONObject = shape(b, 1.0, 1.0, 0, 0)

        /**
         * One ML Kit barcode scaled from decoded upright pixels into [width]×[height] natural upright space.
         * Axes scale independently because the decoder rounds each sampled dimension.
         */
        internal fun shape(b: Barcode, sx: Double, sy: Double, width: Int, height: Int): JSONObject {
            val box = b.boundingBox
            val scaled = sx != 1.0 || sy != 1.0
            val rect = if (box == null) {
                JSONObject().put("x", 0).put("y", 0).put("width", 0).put("height", 0)
            } else if (!scaled) {
                JSONObject().put("x", box.left).put("y", box.top)
                    .put("width", box.width()).put("height", box.height())
            } else {
                val maxX = width.toDouble()
                val maxY = height.toDouble()
                val left = (box.left * sx).coerceIn(0.0, maxX)
                val top = (box.top * sy).coerceIn(0.0, maxY)
                val right = (box.right * sx).coerceIn(left, maxX)
                val bottom = (box.bottom * sy).coerceIn(top, maxY)
                JSONObject().put("x", left).put("y", top)
                    .put("width", right - left).put("height", bottom - top)
            }
            val corners = JSONArray((b.cornerPoints ?: emptyArray()).map { p ->
                if (!scaled) JSONObject().put("x", p.x).put("y", p.y)
                else JSONObject().put("x", (p.x * sx).coerceIn(0.0, width.toDouble()))
                    .put("y", (p.y * sy).coerceIn(0.0, height.toDouble()))
            })
            val android = JSONObject().put("valueType", valueTypes[b.valueType] ?: "unknown")
            b.rawBytes?.let { android.put("rawBytes", Base64.encodeToString(it, Base64.NO_WRAP)) }
            return JSONObject()
                .put("rawValue", b.rawValue ?: "")
                .put("format", format(b.format))
                .put("boundingBox", rect)
                .put("cornerPoints", corners)
                .put("android", android)
        }

        /** D11: one UPC-A answered as the formats asked name it, and only formats asked kept. */
        fun normalised(found: List<JSONObject>, keep: Set<String>?): List<JSONObject> = found.mapNotNull { r ->
            var format = r.optString("format", "unknown")
            var raw = r.optString("rawValue")
            val digits = raw.isNotEmpty() && raw.all { it in '0'..'9' }
            if (digits && ((format == "upc_a" && raw.length == 12) || (format == "ean_13" && raw.length == 13 && raw.startsWith("0")))) {
                val twelve = if (format == "upc_a") raw else raw.drop(1)
                if (keep == null || "upc_a" in keep) { format = "upc_a"; raw = twelve } else { format = "ean_13"; raw = "0$twelve" }
            }
            if (keep != null && format !in keep) return@mapNotNull null
            JSONObject(r.toString()).put("format", format).put("rawValue", raw)
        }
    }

    // Stills (D4)

    internal data class Decoded(val bitmap: Bitmap, val width: Int, val height: Int)

    private class InvalidImage : Exception()

    private fun still(args: JSONObject, reply: (JSONObject) -> Unit) {
        val (keep, refused) = asked(args.opt("formats"))
        if (refused != null) return reply(refused)
        val path = args.optString("image")
        val file = context.fileToRead(path) ?: return reply(JSONObject().put("error", "NotFoundError"))
        work.execute {
            val answer = try {
                val decoded = upright(ImageDecoder.createSource(file))
                if (decoded == null) JSONObject().put("error", "InvalidStateError").put("message", "decode")
                else {
                    val (image, width, height) = decoded
                    try {
                        val sx = width.toDouble() / image.width
                        val sy = height.toDouble() / image.height
                        val client = scanner(keep)
                        try {
                            val found = Tasks.await(client.process(InputImage.fromBitmap(image, 0)))
                                .map { shape(it, sx, sy, width, height) }
                            JSONObject().put("barcodes", JSONArray(normalised(found, keep)))
                                .put("width", width).put("height", height)
                        } finally { client.close() }
                    } finally { image.recycle() }
                }
            } catch (e: FileNotFoundException) {
                if (!file.isFile) JSONObject().put("error", "NotFoundError") else failure(e)
            } catch (e: Throwable) {
                failure(e)
            }
            main.post {
                answer.optJSONArray("barcodes")?.let {
                    say("$path: ${it.length()} found")
                    if (context.agent) {
                        stills.addLast(JSONObject().put("path", path).put("count", it.length()))
                        if (stills.size > 16) stills.removeFirst()
                        disclose()
                    }
                }
                reply(answer)
            }
        }
    }

    private fun failure(e: Throwable): JSONObject {
        val cause = if (e is ExecutionException) e.cause ?: e else e
        return JSONObject().put("error", "OperationError").put("message", cause.message ?: "ML Kit failed")
    }

    /** The header and upright software ARGB_8888 bitmap from one decode, sampled to keep memory bounded. */
    internal fun upright(source: ImageDecoder.Source): Decoded? {
        var width = 0
        var height = 0
        val bitmap = try {
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                width = info.size.width
                height = info.size.height
                if (width <= 0 || height <= 0) throw InvalidImage()
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                decoder.setTargetSampleSize(sampleSize(width, height))
            }
        } catch (e: FileNotFoundException) {
            throw e
        } catch (_: InvalidImage) {
            return null
        } catch (_: IOException) {
            return null
        }
        if (width <= 0 || height <= 0 || bitmap.width <= 0 || bitmap.height <= 0) {
            bitmap.recycle()
            return null
        }
        val argb = if (bitmap.config == Bitmap.Config.ARGB_8888) bitmap else {
            try {
                bitmap.copy(Bitmap.Config.ARGB_8888, false) ?: return null
            } finally {
                bitmap.recycle()
            }
        }
        return Decoded(argb, width, height)
    }

    // Live scans (D5)

    private fun scan(args: JSONObject, reply: (JSONObject) -> Unit) {
        val (keep, refused) = asked(args.opt("formats"))
        if (refused != null) return reply(refused)
        val track = args.optString("track")
        // No track yet (an app's state before its camera opens) is a scan with nothing to read.
        if (track.isEmpty()) {
            return reply(JSONObject().put("state", "idle").put("barcodes", JSONArray()).put("seen", JSONArray())
                .put("frame", 0).put("width", 0).put("height", 0))
        }
        val entry = context.tracks.lookup(track)
            ?: return reply(JSONObject().put("error", "NotFoundError").put("message", "the session holds no track $track"))
        if (entry.kind != "video") return reply(JSONObject().put("error", "NotSupportedError").put("message", "$track is not a video track"))
        val key = Scan.key(track, keep)
        if (scans[key] == null) {
            val s = Scan(this, track, keep)
            try { s.start() } catch (e: Exception) {
                s.stop()
                return reply(JSONObject().put("error", (e as? TrackError)?.code ?: "OperationError").put("message", e.message))
            }
            scans[key] = s
            say("scan $key: observing $track")
        }
        val interval = maxOf(50.0, args.optDouble("interval", 100.0))
        if (groups.getOrPut(key) { HashMap() }.put(argumentGroup(args), interval) == null) disclose()
        scans[key]?.analyse(reply)
    }

    override fun release(name: String, args: JSONObject) {
        if (name != "detectedBarcodes") return
        val track = args.optString("track").ifEmpty { return }
        val key = Scan.key(track, asked(args.opt("formats")).first)
        val active = groups[key] ?: return
        active.remove(argumentGroup(args))
        if (active.isEmpty()) end(key, "released") else disclose()
    }

    // Object property order is immaterial; the original array order and interval identify a runner group.
    private fun argumentGroup(value: Any?): String = when (value) {
        is JSONObject -> value.keys().asSequence().toList().sorted().joinToString(",", "{", "}") {
            JSONObject.quote(it) + ":" + argumentGroup(value.opt(it))
        }
        is JSONArray -> (0 until value.length()).joinToString(",", "[", "]") { argumentGroup(value.opt(it)) }
        is String -> JSONObject.quote(value)
        else -> value?.toString() ?: "null"
    }

    override fun orientation(angle: Int) { scans.values.forEach { it.orientation(angle) } }

    override fun release(name: String) {
        if (name == "detectedBarcodes") scans.keys.toList().forEach { end(it, "released") }
    }

    private fun end(key: String, why: String) {
        groups.remove(key)
        val s = scans.remove(key) ?: return
        s.stop()
        say("scan $key: $why")
        disclose()
    }

    override fun destroy(done: () -> Unit) {
        scans.keys.toList().forEach { end(it, "the session ended") }
        work.shutdown()
        done()
    }
}
