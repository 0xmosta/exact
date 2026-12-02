package exact.clipboard

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.os.TransactionTooLargeException
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Files
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

// @exact/clipboard's writes on Android (LLP 1133.006 D7, expo/exact#1588).
//
// - One item is one ClipData, labelled with the app's name as `copyText` labels it: `newPlainText` for text;
//   `newHtmlText` for HTML, sanitized by ClipboardHtml.kt, with the item's plain text or, where it gives none, the text
//   read from the sanitized HTML (Android's clip needs one: `readText()` then answers it, where Apple answers "").
// - An image is sanitized as on Apple (D1): its PNG header checked, frame 0 decoded (ClipboardPng.kt) and a new PNG
//   written to a file of the host's own (`clipboard/<random>.png` in Files), whose read-only URI the clip carries with
//   the item's text and HTML. Android grants each app that pastes it, and the host serves it without the reader, so a
//   paste works after the process ends. The file stays until a later write lands; Android may empty the cache under
//   storage pressure, and a paste then finds no image.
// - Binder carries the clip in one transaction, whose buffer the process shares with its other calls in flight: 1 MiB of
//   ASCII raised TransactionTooLargeException (LLP 1133.006 D7). After D2's 1 MiB checks, the item's strings are held to
//   [MOST_PARCEL], counted by [parcelWeight]; over it, or when Binder still refuses the clip, the write fails DataError.
// - Sanitizing runs on one worker thread, and decoding shares the read's one decoder. A later write supersedes one still
//   waiting or at work, as does a `copyText` made meanwhile, and only the latest waits its turn; a decode that cannot
//   stop finishes and is thrown away.
// - The write makes no focus check: Android lets an app in the background write the clipboard.
// - Under the agent the write lands on the session's clipboard ([AgentClipboard]), which `copyText` and the reads share,
//   unless `--bind clipboard` or `EXACT_DEVICE=real` asks for the device's.

/** Android's bound on the strings of one clipboard item: the label, the plain text, the HTML and the image's URI, each
 * counted by [parcelWeight]. Headroom under Binder's shared 1 MiB buffer, not a measured limit. */
internal const val MOST_PARCEL = 256 * 1024

/** What [s] costs a parcel: the larger of its UTF-8 bytes (android-35's `ClipData` writes text with `writeString8`)
 * and two bytes for each UTF-16 unit (API 29 writes plain text as UTF-16). A lone surrogate counts as U+FFFD, three
 * bytes, as the web's `TextEncoder` counts it; none counts zero. */
internal fun parcelWeight(s: CharSequence?): Long = if (s == null) 0 else maxOf(utf8Length(s), 2L * s.length)

/** [s]'s length in UTF-8, a lone surrogate counted as U+FFFD. */
internal fun utf8Length(s: CharSequence): Long {
    var n = 0L
    var i = 0
    while (i < s.length) {
        val c = s[i].code
        n += when {
            c < 0x80 -> 1
            c < 0x800 -> 2
            Character.isHighSurrogate(s[i]) && i + 1 < s.length && Character.isLowSurrogate(s[i + 1]) -> { i++; 4 }
            else -> 3
        }
        i++
    }
    return n
}

internal const val OVER_PARCEL = "the clipboard item is over Android's 256 KiB bound"
/** D2's bound on an image given as bytes. */
private const val MOST_BYTES = 2 * 1024 * 1024

/** Writes prepare here, one at a time: sanitizing and decoding wait for the last one. */
internal val writeWorker: java.util.concurrent.ExecutorService =
    java.util.concurrent.Executors.newSingleThreadExecutor { Thread(it, "exact.clipboard.write").apply { isDaemon = true } }
private val ui = Handler(Looper.getMainLooper())

/** An image to write: an `app:/` file, or its bytes. */
private sealed class Source {
    class Path(val path: String) : Source()
    class Bytes(val bytes: ByteArray) : Source()
}

/** What the app asked to write, checked for its shape. */
private class Item(val text: String?, val html: String?, val image: Source?)

/** A sanitized image in its clipboard file. */
private class Png(val copy: Files.Capture, val width: Long, val height: Long, val bytes: Long, val sha256: String)

/** What lands: the plain text (the item's, else read from its HTML), the sanitized HTML and the image. */
private class Prepared(val text: String?, val html: String?, val png: Png?) {
    fun discard() { png?.let { Files.removeTree(it.copy.file) } }
}

private class Refusal(val code: String, override val message: String) : Exception(message)

/** [body]'s answer; where it throws, [file], renamed into place but named by no clip yet, is removed first. */
internal fun <T> removedOnFailure(file: File, body: () -> T): T = try {
    body()
} catch (e: Throwable) {
    Files.removeTree(file)
    throw e
}

/** How a written image is hashed for `lastWrite`; a test makes it fail. */
internal var imageHash: (File) -> String = ::sha256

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
    /** The number of the latest write: one still at work whose number is older lands nothing. */
    private var latest = 0
    /** The write the app still awaits. */
    private var inFlight: Write? = null
    /** The latest write that waits for the worker; the one it replaced was answered when it was superseded. */
    private val waiting = AtomicReference<Write?>()

    private inner class Write(val number: Int, val request: Int?, val item: Item, val reply: (JSONObject) -> Unit) {
        /** `copyText` calls before this one: a copy made while it waited lands last, as it was made last. */
        val copies = AgentClipboard.copies
        /** Whether it lands on the agent session's own clipboard, whose images are kept apart from the device's. */
        val private = AgentClipboard.active
        val signal = CancellationSignal()
    }

    private fun say(line: String) = context.log("clipboard: $line")

    /** A refusal as the binding rejects it, journaled. */
    private fun refusal(code: String, message: String): JSONObject {
        say("write refused: $code ($message)")
        return refused(code, message)
    }

    fun later(name: String, args: JSONObject, request: Int?, reply: (JSONObject) -> Unit) {
        val data = args.opt("data")
        when (name) {
            "write" -> write(data as? JSONArray ?: return reply(refusal("TypeError", "write takes a list of ClipboardItem")), request, reply)
            "writeText" -> {
                val text = data as? String ?: return reply(refusal("TypeError", "writeText takes a string"))
                write(JSONArray().put(JSONObject().put("text/plain", text)), request, reply)
            }
        }
    }

    /** The send numbered [request] was let go: its write lands nothing. */
    fun cancel(request: Int) {
        val w = inFlight ?: return
        if (w.request != request) return
        latest++
        inFlight = null
        w.signal.cancel()
        w.reply(refusal("AbortError", "the call was let go"))
    }

    private fun write(items: JSONArray, request: Int?, reply: (JSONObject) -> Unit) {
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
        if (html == null && image == null && parcelWeight(label()) + parcelWeight(text) > MOST_PARCEL)
            return reply(refusal("DataError", OVER_PARCEL))
        // This write supersedes any not yet landed (D2).
        val w = Write(++latest, request, Item(text, html, image), reply)
        inFlight?.let {
            it.signal.cancel()
            it.reply(refusal("AbortError", "a later write superseded it"))
        }
        inFlight = w
        if (html == null && image == null) return finish(w, Result.success(Prepared(text, null, null)))
        waiting.set(w)
        writeWorker.execute(::work)
    }

    /** The worker's turn: the latest waiting write, prepared, answered on the main thread. */
    private fun work() {
        val w = waiting.getAndSet(null) ?: return
        if (w.signal.isCanceled) return
        val result = runCatching { prepare(w.item, w.signal, w.private) }
        ui.post { finish(w, result) }
    }

    private fun prepare(item: Item, signal: CancellationSignal, private: Boolean): Prepared {
        val clean = item.html?.let { html ->
            val clean = try { sanitizeHtml(html) { signal.throwIfCanceled() } } catch (e: HtmlRefusal) { throw Refusal("NotAllowedError", "could not sanitize text/html: ${e.message}") }
            if (utf8Length(clean.html) > MAX_TEXT) throw Refusal("DataError", "sanitized text/html is over 1 MiB")
            clean
        }
        // An item's own plain text wins over the text read from its HTML.
        return Prepared(item.text ?: clean?.text, clean?.html, item.image?.let { png(it, signal, private) })
    }

    /** [source] as a new PNG of its pixels (frame 0 of an animation) in a clipboard file, or why not, with Apple's
     * messages. */
    private fun png(source: Source, signal: CancellationSignal, private: Boolean): Png {
        val copy = File.createTempFile("clipboard-source-", null, app.cacheDir)
        try {
            when (source) {
                is Source.Bytes -> copy.writeBytes(source.bytes)
                is Source.Path -> snapshot(source.path, copy, signal)
            }
            val (width, height) = header(copy)
            // One full-size bitmap at a time, the read's too; a cancelled write stops waiting.
            while (!decoder.tryAcquire(100, TimeUnit.MILLISECONDS)) signal.throwIfCanceled()
            val png = try {
                sanitizedPNG(copy, app.cacheDir, MAX_IMAGE_BYTES, signal, Long.MAX_VALUE)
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
                signal.throwIfCanceled()
                val clip = Files.clipboardImage(app, private) ?: throw Refusal("UnknownError", "could not store the clipboard image")
                if (!png.renameTo(clip.file)) {
                    Files.removeTree(clip.file)
                    throw Refusal("UnknownError", "could not store the clipboard image")
                }
                return removedOnFailure(clip.file) { Png(clip, width, height, clip.file.length(), imageHash(clip.file)) }
            } finally {
                png.delete()
            }
        } finally {
            copy.delete()
        }
    }

    /** The `app:/` file at [path] opened once, so what is checked is what is read: a regular file (`openRead` opens no
     * other), at most 64 MiB by its size and by what is read of it, copied to [copy]. */
    private fun snapshot(path: String, copy: File, signal: CancellationSignal) {
        val descriptor = context.openRead(path) ?: throw Refusal("NotFoundError", "no file at $path")
        descriptor.use {
            val tooLarge = Refusal("DataError", "too large: $path is over 64 MiB")
            if (it.statSize > MAX_IMAGE_BYTES) throw tooLarge
            FileInputStream(it.fileDescriptor).use { input ->
                Files.output(copy).use { out ->
                    val buffer = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        signal.throwIfCanceled()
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
        if (inFlight !== w || latest != w.number) return ready?.discard() ?: Unit
        inFlight = null
        val answer = result.fold({
            if (AgentClipboard.copies != w.copies) { it.discard(); refusal("AbortError", "a later write superseded it") }
            else land(w.item, it, w.private)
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
    private fun land(item: Item, ready: Prepared, private: Boolean): JSONObject {
        val label = label()
        val (text, html, png) = Triple(ready.text, ready.html, ready.png)
        val uri = png?.copy?.uri
        if (parcelWeight(label) + parcelWeight(text) + parcelWeight(html) + parcelWeight(uri?.toString()) > MOST_PARCEL) {
            ready.discard()
            return refusal("DataError", OVER_PARCEL)
        }
        val clip = when {
            uri != null -> ClipData(ClipDescription(label, listOfNotNull("image/png", html?.let { "text/html" }, text?.let { "text/plain" }).toTypedArray()),
                ClipData.Item(text, html, null, uri))
            html != null -> ClipData.newHtmlText(label, text, html)
            else -> ClipData.newPlainText(label, text)
        }
        val agent = private
        if (agent) AgentClipboard.put(text, html, png?.copy?.file)
        else try {
            app.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        } catch (e: RuntimeException) {
            ready.discard()
            return when {
                e is SecurityException -> refusal("NotAllowedError", "clipboard access was denied")
                // ClipboardManager rethrows Binder's RemoteException as the cause of a RuntimeException.
                generateSequence(e as Throwable) { it.cause }.any { it is TransactionTooLargeException } ->
                    refusal("DataError", "the clipboard item is too large for Binder")
                else -> refusal("UnknownError", "could not write the clipboard item")
            }
        }
        // The clipboard holds this item now, so an image an earlier write left is no longer pasted.
        Files.dropClipboardImages(app, png?.copy?.file, agent)
        writes++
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
