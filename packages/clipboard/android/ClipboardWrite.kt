package exact.clipboard

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.os.TransactionTooLargeException
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.AgentClipboard.MAX_WRITE_BYTES
import dev.exact.canvas.AgentClipboard.parcelWeight
import dev.exact.canvas.AgentClipboard.utf8Length
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Files
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.file.LinkOption.NOFOLLOW_LINKS
import java.nio.file.Files as Disk
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

// @exact/clipboard's writes on Android (LLP 1133.006 D7, expo/exact#1588).
//
// - One item is one ClipData, labelled with the app's name as `copyText` labels it: `newPlainText` for text;
//   `newHtmlText` for HTML, sanitized by ClipboardHtml.kt, with the item's plain text or, where it gives none, the text
//   read from the sanitized HTML (Android's clip needs one: `readText()` then answers it, where Apple answers "").
// - An image is sanitized as on Apple (D1): its PNG header checked, frame 0 decoded (ClipboardPng.kt) and a new PNG
//   written to a file of the host's own (`clipboard/<random>.png` in Files), whose read-only URI the clip carries with
//   the item's text and HTML. Android grants each app that pastes it, and the host serves it without the reader, so a
//   paste works after the process ends. The host evicts the oldest PNGs to bound its cache.
// - Binder carries the clip in one transaction, whose buffer the process shares with its other calls in flight: 1 MiB of
//   ASCII raised TransactionTooLargeException (LLP 1133.006 D7). After D2's 1 MiB checks, the item's strings are held to
//   [MAX_WRITE_BYTES], counted by [parcelWeight]; over it, or when Binder still refuses the clip, the write fails DataError.
// - Sanitizing runs on one worker thread, and decoding shares the read's one decoder. A later write supersedes one still
//   waiting or at work, as does a `copyText`, text-selection copy or text-field copy/cut made while it prepares, and
//   only the latest waits its turn; a decode that cannot stop finishes and is thrown away.
// - The write makes no focus check: Android lets an app in the background write the clipboard.
// - Under the agent the write lands on the session's clipboard ([AgentClipboard]), which `copyText` and the reads share,
//   unless `--bind clipboard` or `EXACT_DEVICE=real` asks for the device's.

internal const val OVER_PARCEL = "the clipboard item is over Android's 256 KiB bound"
/** D2's bound on an image given as bytes. */
private const val MOST_BYTES = 2 * 1024 * 1024

/** Writes prepare here, one at a time: sanitizing and decoding wait for the last one. */
internal val writeWorker: java.util.concurrent.ThreadPoolExecutor =
    java.util.concurrent.ThreadPoolExecutor(
        1, 1, 10, TimeUnit.SECONDS, java.util.concurrent.LinkedBlockingQueue(),
    ) { Thread(it, "exact.clipboard.write").apply { isDaemon = true } }.apply { allowCoreThreadTimeOut(true) }
private val ui = Handler(Looper.getMainLooper())

// Only writeWorker opens this directory. The first open reclaims files left by a process killed during preparation.
private var stagingDirectory: File? = null
private fun staging(app: Context): File {
    val dir = File(app.cacheDir, "exact.clipboard.write")
    val path = dir.toPath()
    if (stagingDirectory != dir) {
        Files.removeTree(dir)
        Disk.createDirectory(path)
        stagingDirectory = dir
    } else if (!Disk.exists(path, NOFOLLOW_LINKS)) {
        Disk.createDirectory(path)
    }
    if (!Disk.isDirectory(path, NOFOLLOW_LINKS)) throw IOException("could not open the clipboard write staging directory")
    return dir
}

/** An image to write: an `app:/` file, or its bytes. */
private sealed class Source {
    class Path(val path: String) : Source()
    class Bytes(val bytes: ByteArray) : Source()
}

/** What the app asked to write, checked for its shape. */
private class Item(val text: String?, val html: String?, val image: Source?)

/** A sanitized image in its clipboard file. */
private class Png(val file: File, val width: Long, val height: Long, val bytes: Long, val sha256: String)

/** What lands: the plain text (the item's, else read from its HTML), the sanitized HTML and the image. */
private class Prepared(val text: String?, val html: String?, val png: Png?) {
    fun discard() { png?.let { Files.removeTree(it.file) } }
}

private class Refusal(val code: String, override val message: String) : Exception(message)

private fun sha256(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    FileInputStream(file).use { input ->
        val buffer = ByteArray(64 * 1024)
        while (true) { val n = input.read(buffer); if (n < 0) break; digest.update(buffer, 0, n) }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}

/** The writes of one module, in call order (LLP 1133.006 D2): a later write supersedes one not yet landed, which fails
 * AbortError, and only the latest waits its turn at the worker. Answered on the main thread. */
internal class Writer(private val context: ExtensionContext) {
    private val app = context.application
    private var writes = 0
    /** The write the app still awaits. */
    private var inFlight: Write? = null
    /** Guards [waiting] and [scheduled] so at most one worker runnable is queued at a time. */
    private val lock = Any()
    /** The latest write that waits for the worker; the one it replaced was answered when it was superseded. */
    private var waiting: Write? = null
    /** Whether a worker runnable is already queued to pick up [waiting]. */
    private var scheduled = false

    private inner class Write(val order: Long, val request: Int?, val item: Item, val reply: (JSONObject) -> Unit) {
        val private = AgentClipboard.active
        val target = context.activity ?: app
        val device = deviceId(target)
        val board = if (private) null else target.getSystemService(ClipboardManager::class.java)
        val signal = CancellationSignal()
    }

    private fun deviceId(context: Context) = if (Build.VERSION.SDK_INT >= 34) context.deviceId else 0

    private fun say(line: String) = context.log("clipboard: $line")

    /** A refusal as the binding rejects it, journaled. */
    private fun refusal(code: String, message: String): JSONObject {
        say("write refused: $code ($message)")
        return refused(code, message)
    }

    fun later(name: String, args: JSONObject, request: Int?, reply: (JSONObject) -> Unit) {
        val order = if (args.has("exact:clipboardOrder")) {
            val reserved = args.optString("exact:clipboardOrder").toLongOrNull()
            if (reserved == null || !AgentClipboard.isCurrentWrite(reserved))
                return reply(refusal("AbortError", "a later write superseded it"))
            reserved
        } else AgentClipboard.beginWrite()
        val data = args.opt("data")
        when (name) {
            "write" -> write(order, data as? JSONArray ?: return reply(refusal("TypeError", "write takes a list of ClipboardItem")), request, reply)
            "writeText" -> {
                val text = data as? String ?: return reply(refusal("TypeError", "writeText takes a string"))
                write(order, JSONArray().put(JSONObject().put("text/plain", text)), request, reply)
            }
        }
    }

    /** The send numbered [request] was let go: its write lands nothing. */
    fun cancel(request: Int) {
        val w = inFlight ?: return
        if (w.request != request) return
        inFlight = null
        synchronized(lock) { if (waiting === w) waiting = null }
        w.signal.cancel()
        w.reply(refusal("AbortError", "the call was let go"))
    }

    private fun write(order: Long, items: JSONArray, request: Int?, reply: (JSONObject) -> Unit) {
        // Chrome resolves an empty write and leaves the clipboard as it was.
        if (items.length() == 0) return reply(JSONObject())
        if (items.length() > 1) return reply(refusal("NotAllowedError", "Support for multiple ClipboardItems is not implemented."))
        val record = items.opt(0) as? JSONObject
        if (record == null || record.length() == 0) return reply(refusal("TypeError", "a ClipboardItem has at least one type"))
        record.keys().asSequence().sorted().firstOrNull { it !in TYPES }?.let {
            return reply(refusal("NotAllowedError", "Type $it not supported on write."))
        }
        var text: String? = null
        if (record.has("text/plain")) {
            text = record.opt("text/plain") as? String ?: return reply(refusal("TypeError", "text/plain is a string"))
            if (utf8Length(text) > MAX_TEXT) return reply(refusal("DataError", "text/plain is over 1 MiB"))
        }
        var html: String? = null
        if (record.has("text/html")) {
            html = record.opt("text/html") as? String ?: return reply(refusal("TypeError", "text/html is a string"))
            if (utf8Length(html) > MAX_TEXT) return reply(refusal("DataError", "text/html is over 1 MiB"))
        }
        val image = when (val value = record.opt("image/png")) {
            null -> null
            is String -> Source.Path(value)
            is JSONObject -> {
                val bytes = (value.opt("base64") as? String)?.let {
                    try { java.util.Base64.getDecoder().decode(it) } catch (_: IllegalArgumentException) { null }
                } ?: return reply(refusal("TypeError", "image/png is an app:/ path or bytes"))
                if (bytes.size > MOST_BYTES) return reply(refusal("DataError", "image/png is over 2 MiB as bytes: pass an app:/ path"))
                Source.Bytes(bytes)
            }
            else -> return reply(refusal("TypeError", "image/png is an app:/ path or bytes"))
        }
        if (html == null && image == null && parcelWeight(label()) + parcelWeight(text) > MAX_WRITE_BYTES)
            return reply(refusal("DataError", OVER_PARCEL))
        // This write supersedes any not yet landed (D2).
        val w = try {
            Write(order, request, Item(text, html, image), reply)
        } catch (_: SecurityException) {
            return reply(refusal("NotAllowedError", "clipboard access was denied"))
        } catch (_: RuntimeException) {
            return reply(refusal("UnknownError", "could not open the clipboard"))
        }
        inFlight?.let {
            it.signal.cancel()
            it.reply(refusal("AbortError", "a later write superseded it"))
        }
        inFlight = w
        if (html == null && image == null) {
            synchronized(lock) { waiting = null }
            return finish(w, Result.success(Prepared(text, null, null)))
        }
        val enqueue = synchronized(lock) {
            waiting = w
            if (scheduled) false else { scheduled = true; true }
        }
        if (enqueue) try {
            writeWorker.execute(::work)
        } catch (e: RuntimeException) {
            synchronized(lock) { scheduled = false; if (waiting === w) waiting = null }
            finish(w, Result.failure(e))
        }
    }

    /** The worker's turn: the latest waiting write, prepared, answered on the main thread. */
    private fun work() {
        val w = synchronized(lock) {
            scheduled = false
            waiting.also { waiting = null }
        } ?: return
        if (w.signal.isCanceled) return
        val result = if (!AgentClipboard.isCurrentWrite(w.order)) Result.failure(OperationCanceledException())
            else runCatching { prepare(w.item, w.signal, w.order) }
        ui.post { finish(w, result) }
    }

    private fun checkLive(signal: CancellationSignal, order: Long) {
        signal.throwIfCanceled()
        if (!AgentClipboard.isCurrentWrite(order)) throw OperationCanceledException()
    }

    private fun prepare(item: Item, signal: CancellationSignal, order: Long): Prepared {
        val clean = item.html?.let { html ->
            val clean = try { sanitizeHtml(html) { checkLive(signal, order) } } catch (e: HtmlRefusal) { throw Refusal("NotAllowedError", "could not sanitize text/html: ${e.message}") }
            if (utf8Length(clean.html) > MAX_TEXT) throw Refusal("DataError", "sanitized text/html is over 1 MiB")
            clean
        }
        // An item's own plain text wins over the text read from its HTML.
        return Prepared(item.text ?: clean?.text, clean?.html, item.image?.let { png(it, signal, order) })
    }

    /** [source] as a new PNG of its pixels (frame 0 of an animation) in a clipboard file, or why not, with Apple's
     * messages. */
    private fun png(source: Source, signal: CancellationSignal, order: Long): Png {
        val dir = staging(app)
        val copy = File.createTempFile("clipboard-source-", null, dir)
        try {
            when (source) {
                is Source.Bytes -> copy.writeBytes(source.bytes)
                is Source.Path -> snapshot(source.path, copy, signal, order)
            }
            val (width, height) = header(copy)
            // One full-size bitmap at a time, the read's too; a cancelled or superseded write stops waiting.
            while (!decoder.tryAcquire(100, TimeUnit.MILLISECONDS)) checkLive(signal, order)
            val png = try {
                sanitizedPNG(copy, dir, MAX_IMAGE_BYTES, signal, Long.MAX_VALUE)
            } catch (e: InvalidImage) {
                throw Refusal("DataError", when {
                    e.message == "invalid PNG animation" -> "not a PNG"
                    e.message?.startsWith("insufficient memory") == true -> "too large: not enough memory to decode $width×$height"
                    else -> "not a PNG: it does not decode"
                })
            } catch (e: OverLimit) {
                throw Refusal("DataError", if (e.message?.contains("pixels") == true) "too large: $width×$height is over 64,000,000 pixels" else e.message!!)
            } finally {
                decoder.release()
            }
            try {
                checkLive(signal, order)
                return Png(png, width, height, png.length(), sha256(png))
            } catch (e: Throwable) {
                Files.removeTree(png)
                throw e
            }
        } finally {
            Disk.deleteIfExists(copy.toPath())
        }
    }

    /** The `app:/` file at [path] opened once, so what is checked is what is read: a regular file (`openRead` opens no
     * other), at most 64 MiB by its size and by what is read of it, copied to [copy]. */
    private fun snapshot(path: String, copy: File, signal: CancellationSignal, order: Long) {
        val descriptor = context.openRead(path) ?: throw Refusal("NotFoundError", "no file at $path")
        descriptor.use {
            val tooLarge = Refusal("DataError", "too large: $path is over 64 MiB")
            if (it.statSize > MAX_IMAGE_BYTES) throw tooLarge
            FileInputStream(it.fileDescriptor).use { input ->
                Files.output(copy).use { out ->
                    val buffer = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        checkLive(signal, order)
                        val n = input.read(buffer)
                        if (n < 0) break
                        total += n
                        if (total > MAX_IMAGE_BYTES) throw tooLarge
                        out.write(buffer, 0, n)
                    }
                }
            }
        }
    }

    /** The size [file]'s PNG header declares, held to D2's pixel bound before anything is decoded. */
    private fun header(file: File): Pair<Long, Long> {
        val head = ByteArray(24)
        val read = RandomAccessFile(file, "r").use { input -> var n = 0; while (n < 24) { val r = input.read(head, n, 24 - n); if (r < 0) break; n += r }; n }
        val notPng = Refusal("DataError", "not a PNG")
        if (read < 24 || !head.copyOfRange(0, 8).contentEquals(SIGNATURE) || String(head, 12, 4, Charsets.ISO_8859_1) != "IHDR") throw notPng
        val side = { at: Int -> (0 until 4).fold(0L) { v, i -> v shl 8 or (head[at + i].toLong() and 0xff) } }
        val (width, height) = side(16) to side(20)
        // A side past the PNG specification's 2³¹ − 1 is no PNG.
        if (width == 0L || height == 0L || width > Int.MAX_VALUE || height > Int.MAX_VALUE) throw notPng
        if (width * height > 64_000_000L) throw Refusal("DataError", "too large: $width×$height is over 64,000,000 pixels")
        return width to height
    }

    private fun finish(w: Write, result: Result<Prepared>) {
        val ready = result.getOrNull()
        if (inFlight !== w) return ready?.discard() ?: Unit
        inFlight = null
        val answer = if (!AgentClipboard.isCurrentWrite(w.order)) {
            ready?.discard()
            refusal("AbortError", "a later write superseded it")
        } else result.fold({
            land(w, it)
        }, { e ->
            when (e) {
                is Refusal -> refusal(e.code, e.message)
                is OperationCanceledException -> refusal("AbortError", "a later write superseded it")
                else -> refusal("UnknownError", "could not write the clipboard item: $e")
            }
        })
        w.reply(answer)
    }

    /** The app's name, which `copyText` labels its clip with too. */
    private fun label(): CharSequence = app.applicationInfo.loadLabel(app.packageManager)

    /** The clipboard written now, and what state discloses of the write. */
    private fun land(w: Write, ready: Prepared): JSONObject {
        val label = label()
        val (text, html, png) = Triple(ready.text, ready.html, ready.png)
        val agent = w.private
        if (!agent && deviceId(w.target) != w.device) {
            ready.discard()
            return refusal("AbortError", "the window moved to a different clipboard")
        }
        val weight = parcelWeight(label) + parcelWeight(text) + parcelWeight(html)
        fun publish(stored: Files.Capture?): ClipData {
            val uri = stored?.uri
            if (weight + parcelWeight(uri?.toString()) > MAX_WRITE_BYTES) throw Refusal("DataError", OVER_PARCEL)
            val textClip = if (html != null) ClipData.newHtmlText(label, text, html) else text?.let { ClipData.newPlainText(label, it) }
            val clip = if (uri == null) checkNotNull(textClip) else {
                val types = listOfNotNull("image/png", html?.let { "text/html" }, text?.let { "text/plain" })
                ClipData(ClipDescription(label, types.toTypedArray()), ClipData.Item(text, html, null, uri))
            }
            if (agent) AgentClipboard.write(textClip, stored?.file)
            else checkNotNull(w.board).setPrimaryClip(clip)
            return clip
        }
        val clip = try {
            if (weight > MAX_WRITE_BYTES) throw Refusal("DataError", OVER_PARCEL)
            AgentClipboard.publish(w.order) {
                if (png == null) publish(null) else Files.clipboardImage(w.target, agent, png.file, ::publish)
            }
        } catch (e: Refusal) {
            return refusal(e.code, e.message)
        } catch (e: Exception) {
            return when {
                e is OperationCanceledException -> refusal("AbortError", "a later write superseded it")
                e is SecurityException -> refusal("NotAllowedError", "clipboard access was denied")
                // ClipboardManager rethrows Binder's RemoteException as the cause of a RuntimeException.
                generateSequence(e as Throwable) { it.cause }.take(8).any { it is TransactionTooLargeException } ->
                    refusal("DataError", "the clipboard item is too large for Binder")
                e is java.io.IOException -> refusal("UnknownError", "could not store the clipboard image: ${e.message}")
                else -> refusal("UnknownError", "could not write the clipboard item")
            }
        } finally {
            ready.discard()
        }
        writes++
        val item = w.item
        val types = listOfNotNull(item.text?.let { "text/plain" }, item.html?.let { "text/html" }, png?.let { "image/png" })
        val description = clip.description
        val shown = JSONObject()
            .put("types", JSONArray(types))
            .put("pasteboard", if (agent) "memory" else "ClipboardManager")
            .put("platformTypes", JSONArray((0 until description.mimeTypeCount).map(description::getMimeType)))
        text?.let { shown.put("text", it.take(200).let { t -> if (t.lastOrNull()?.isHighSurrogate() == true) t.dropLast(1) else t }) }
        if (png != null) {
            shown.put("image", JSONObject().put("width", png.width).put("height", png.height).put("bytes", png.bytes).put("sha256", png.sha256))
            say("wrote image/png ${png.width}×${png.height} (${"%,d".format(java.util.Locale.ROOT, png.bytes)} bytes)" +
                types.filter { it != "image/png" }.joinToString("") { " and $it" })
        } else if (html == null) say("wrote text/plain (${utf8Length(text!!)} bytes)")
        else say("wrote ${types.joinToString(" and ")}")
        // The agent's view of the module (`state.extensions.clipboard.implementation`, LLP 1133.006 §7 item 3).
        context.state(JSONObject().put("writes", writes).put("lastWrite", shown))
        return JSONObject()
    }

    private companion object {
        val TYPES = setOf("text/plain", "text/html", "image/png")
        val SIGNATURE = byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)
    }
}
