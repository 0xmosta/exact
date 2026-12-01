// ML Kit's bundled Latin recognizer on still images (LLP 1133.027 D2, D4, D6, D14).
package exact.textdetection

import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.os.Handler
import android.os.Looper
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.Text
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.TextRecognizer
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ExtensionContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileNotFoundException
import java.io.IOException
import java.util.Locale
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import kotlin.math.max

class TextDetectionModule(context: ExtensionContext) : ExactExtension(context) {
    internal val work = Executors.newSingleThreadExecutor { Thread(it, "exact.text-detection") }
    private val main = Handler(Looper.getMainLooper())
    private var recognizer: TextRecognizer? = null // Owned by work, including its disposal.
    private var watchingMemory = false
    private val memory = object : ComponentCallbacks2 {
        override fun onConfigurationChanged(configuration: Configuration) {}
        override fun onLowMemory() = discard()
        override fun onTrimMemory(level: Int) {
            if (level != ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) discard()
        }
        private fun discard() { work.execute { recognizer?.close(); recognizer = null } }
    }

    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) {
        when (name) {
            "textDetectorAvailability" -> reply(availability(args.opt("languages")))
            "detectText" -> still(args, reply)
            else -> reply(JSONObject().put("error", "NotSupportedError"))
        }
    }

    companion object {
        // Cap the decoded bitmap's longer side so a 50 MP still (8160×6120, ~190.5 MiB ARGB)
        // stays within a ~16 MiB bound (<= 2048×2048) while keeping printed characters well above
        // ML Kit's recommended 24 px height (LLP 1133.027 D4).
        const val DECODE_SIDE = 2048

        /** The power of two the decoder samples by so the longer side is at most [DECODE_SIDE]. */
        internal fun sampleSize(width: Int, height: Int): Int {
            if (width <= 0 || height <= 0) return 1
            val longest = max(width, height).toLong()
            var sample = 1
            while (longest > DECODE_SIDE.toLong() * sample) sample *= 2
            return sample
        }

        /** On main, before a client is made; under the agent no hatch is called (D13). */
        var optionsHatch: ((TextRecognizerOptions.Builder) -> Unit)? = null

        // Latin entries in ML Kit's supported, experimental and mapped language tables; regional
        // aliases map to their base language. No language model is selected by a requested tag.
        // https://developers.google.com/ml-kit/vision/text-recognition/v2/languages
        val supported = ("af sq ca hr cs da nl en et fil tl fi fr de hu is id it lv lt ms no pl pt ro sr-Latn sk sl es sv tr vi " +
            "az eu bs ceb eo gl ht ga jv la mt sw uz cy zu " +
            "ace ach ada ak alg arn ast ath ay ban bm bnt btk bem bik bi br cho cr mus dak dua efi ee fo fj fon ff gaa lg gay gil " +
            "got gn ha haw hz hil iba ig ilo kab kac kl kam kr kha ki rw kg kos kj ln nds loz lu luo mad mg man gv mi mh men " +
            "enm gmh min moh lol nah nv ng niu nd nso ny nyn tog nzi oc oj ang fro goh non pro pam pag pap qu rm rom rn sm sg " +
            "sco gd sn son st su ss ty tem to ts tn tk ve fy wo xh yo zap").split(" ")

        internal fun match(tag: String): String? {
            val parts = tag.replace('_', '-').split('-').toMutableList()
            // Truncation must not turn an explicitly non-Latin request into a Latin one.
            // RFC 5646 §2.1: up to three extlangs may precede the script after a 2–3-letter language.
            // https://www.rfc-editor.org/rfc/rfc5646.html#section-2.1
            fun letters(part: String, length: Int) = part.length == length && part.all { it in 'A'..'Z' || it in 'a'..'z' }
            val extlangs = if (parts.first().length in 2..3) parts.drop(1).take(3).takeWhile { letters(it, 3) }.size else 0
            val script = parts.getOrNull(1 + extlangs)?.takeIf { letters(it, 4) }
            if (script != null && !script.equals("Latn", true)) return null
            while (parts.isNotEmpty()) {
                val candidate = parts.joinToString("-").lowercase(Locale.ROOT)
                supported.firstOrNull { it.lowercase(Locale.ROOT) == candidate }
                    ?.let { return it }
                parts.removeAt(parts.lastIndex)
            }
            return null
        }

        internal fun languages(value: Any?): Pair<List<String>, String?> {
            if (value == null || value == JSONObject.NULL) return supported to null
            val asked = value as? JSONArray ?: return emptyList<String>() to value.toString()
            val matched = ArrayList<String>()
            for (i in 0 until asked.length()) {
                val tag = asked.optString(i)
                val hit = match(tag) ?: return emptyList<String>() to tag
                if (hit !in matched) matched += hit
            }
            return matched to null
        }

        internal fun availability(value: Any?): JSONObject {
            val (matched, unmatched) = languages(value)
            val answer = JSONObject().put("availability", if (unmatched == null) "available" else "unavailable")
                .put("languages", JSONArray(matched)).put("android", JSONObject().put("script", "Latn"))
            if (unmatched != null) answer.put("reason", "unsupported-options")
            return answer
        }

        // ML Kit already gives pixel boxes and clockwise corners from top left. Keep its block/line
        // order and BCP 47 language, including `und` when unknown; do not sort a multi-column page by y.
        // https://developers.google.com/ml-kit/vision/text-recognition/v2/android#4.-extract-text-from-blocks-of-recognized-text
        // https://developers.google.com/android/reference/com/google/mlkit/vision/text/Text.Line
        internal fun shape(line: Text.Line): JSONObject = shape(line, 1.0, 1.0, 0, 0)

        /**
         * One ML Kit line scaled from decoded upright pixels into [width]×[height] natural upright space.
         * Axes scale independently because the decoder rounds each sampled dimension.
         */
        internal fun shape(line: Text.Line, sx: Double, sy: Double, width: Int, height: Int): JSONObject {
            val box = line.boundingBox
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
            val corners = JSONArray((line.cornerPoints ?: emptyArray()).map { p ->
                if (!scaled) JSONObject().put("x", p.x).put("y", p.y)
                else JSONObject().put("x", (p.x * sx).coerceIn(0.0, width.toDouble()))
                    .put("y", (p.y * sy).coerceIn(0.0, height.toDouble()))
            })
            return JSONObject().put("rawValue", line.text)
                .put("boundingBox", rect)
                .put("cornerPoints", corners)
                .put("android", JSONObject().put("recognizedLanguage", line.recognizedLanguage))
        }
    }

    internal data class Decoded(val bitmap: Bitmap, val width: Int, val height: Int)

    private class InvalidImage : Exception()

    private fun still(args: JSONObject, reply: (JSONObject) -> Unit) {
        val (_, unmatched) = languages(args.opt("languages"))
        if (unmatched != null) return reply(JSONObject().put("error", "NotSupportedError").put("message", "ML Kit's Latin recognizer reads no $unmatched"))
        val path = args.optString("image")
        val file = context.fileToRead(path) ?: return reply(JSONObject().put("error", "NotFoundError"))
        val options = TextRecognizerOptions.Builder()
        try {
            if (!context.agent) optionsHatch?.invoke(options)
        } catch (e: Exception) {
            return reply(JSONObject().put("error", "OperationError").put("message", e.message))
        }
        if (!watchingMemory) {
            context.application.registerComponentCallbacks(memory)
            watchingMemory = true
        }
        work.execute {
            val answer = try {
                val decoded = upright(ImageDecoder.createSource(file))
                if (decoded == null) JSONObject().put("error", "InvalidStateError").put("message", "decode")
                else {
                    val (image, width, height) = decoded
                    try {
                        val sx = width.toDouble() / image.width
                        val sy = height.toDouble() / image.height
                        val client = recognizer ?: TextRecognition.getClient(options.build()).also { recognizer = it }
                        val found = Tasks.await(client.process(InputImage.fromBitmap(image, 0)))
                        JSONObject().put("texts", JSONArray(found.textBlocks.flatMap { it.lines }.map { shape(it, sx, sy, width, height) }))
                            .put("width", width).put("height", height)
                    } finally { image.recycle() }
                }
            } catch (e: FileNotFoundException) {
                if (!file.isFile) JSONObject().put("error", "NotFoundError") else failure(e)
            } catch (e: Throwable) {
                failure(e)
            }
            main.post {
                answer.optJSONArray("texts")?.let { context.log("text-detection: $path: ${it.length()} lines") }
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

    override fun destroy(done: () -> Unit) {
        if (watchingMemory) context.application.unregisterComponentCallbacks(memory)
        work.execute { recognizer?.close(); recognizer = null; main.post { done() } }
        work.shutdown()
    }
}
