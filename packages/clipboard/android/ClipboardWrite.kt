package exact.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.os.TransactionTooLargeException
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.ExtensionContext
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicReference

// @exact/clipboard's writes on Android (LLP 1133.006 D7, expo/exact#1588).
//
// - One item is one ClipData: `newPlainText` for text, with the app's label, as `copyText` writes it; `newHtmlText` for
//   HTML, sanitized by ClipboardHtml.kt, with the item's plain text or, where it gives none, the text read from the
//   sanitized HTML (Android's clip needs one: `readText()` then answers it, where Apple answers "").
// - Binder carries the clip in one transaction, whose buffer the process shares with its other calls in flight: 1 MiB of
//   ASCII raised TransactionTooLargeException (LLP 1133.006 D7). After D2's 1 MiB checks, the item's strings are held to
//   [MOST_PARCEL], counted by [parcelWeight]; over it, or when Binder still refuses the clip, the write fails DataError.
// - Sanitizing runs on one worker thread. A later write supersedes one still waiting or at work, as does a
//   `copyText` made meanwhile, and only the latest waits its turn.
// - The write makes no focus check: Android lets an app in the background write the clipboard.
// - Under the agent the write lands on the session's clipboard ([AgentClipboard]), which `copyText` and the reads share,
//   unless `--bind clipboard` or `EXACT_DEVICE=real` asks for the device's.

/** Android's bound on the strings of one clipboard item: the label, the plain text and, as later writes add them, the
 * HTML and the image's URI, each counted by [parcelWeight]. Headroom under Binder's shared 1 MiB buffer, not a measured
 * limit. */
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

/** The types Android writes: `image/png` waits for expo/exact#1588 part 3. The `writeSupport` answer gives them. */
internal val WRITE_TYPES = listOf("text/plain", "text/html")

internal const val OVER_PARCEL = "the clipboard item is over Android's 256 KiB bound"

/** Writes prepare here, one at a time: sanitizing waits for the last one. */
internal val writeWorker: java.util.concurrent.ExecutorService =
    java.util.concurrent.Executors.newSingleThreadExecutor { Thread(it, "exact.clipboard.write").apply { isDaemon = true } }
private val ui = Handler(Looper.getMainLooper())

/** What the app asked to write, checked for its shape. */
private class Item(val text: String?, val html: String?)

/** What lands: the plain text (the item's, else read from its HTML) and the sanitized HTML. */
private class Prepared(val text: String, val html: String?)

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
        record.keys().asSequence().sorted().firstOrNull { it !in WRITE_TYPES }?.let {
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
        if (html == null && parcelWeight(label()) + parcelWeight(text) > MOST_PARCEL) return reply(refusal("DataError", OVER_PARCEL))
        // This write supersedes any not yet landed (D2).
        val w = Write(++latest, request, Item(text, html), reply)
        inFlight?.let {
            it.signal.cancel()
            it.reply(refusal("AbortError", "a later write superseded it"))
        }
        inFlight = w
        if (html == null) return finish(w, Result.success(Prepared(text!!, null)))
        waiting.set(w)
        writeWorker.execute(::work)
    }

    /** The worker's turn: the latest waiting write, sanitized, answered on the main thread. */
    private fun work() {
        val w = waiting.getAndSet(null) ?: return
        if (w.signal.isCanceled) return
        val result = runCatching { prepare(w.item, w.signal) }
        ui.post { finish(w, result) }
    }

    private fun prepare(item: Item, signal: CancellationSignal): Prepared {
        val html = item.html ?: return Prepared(item.text!!, null)
        // The tokenizer checks between links, so a cancelled or superseded write stops there.
        val clean = try { sanitizeHtml(html) { signal.throwIfCanceled() } } catch (e: HtmlRefusal) { throw Refusal("NotAllowedError", "could not sanitize text/html: ${e.message}") }
        if (utf8Length(clean.html) > MAX_TEXT) throw Refusal("DataError", "sanitized text/html is over 1 MiB")
        // An item's own plain text wins over the text read from its HTML.
        return Prepared(item.text ?: clean.text, clean.html)
    }

    private class Refusal(val code: String, override val message: String) : Exception(message)

    private fun finish(w: Write, result: Result<Prepared>) {
        if (inFlight !== w || latest != w.number) return
        inFlight = null
        val answer = result.fold({
            if (AgentClipboard.copies != w.copies) refusal("AbortError", "a later write superseded it")
            else land(w.item, it)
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
    private fun land(item: Item, ready: Prepared): JSONObject {
        val label = label()
        val (text, html) = ready.text to ready.html
        if (parcelWeight(label) + parcelWeight(text) + parcelWeight(html) > MOST_PARCEL) return refusal("DataError", OVER_PARCEL)
        val clip = if (html != null) ClipData.newHtmlText(label, text, html) else ClipData.newPlainText(label, text)
        val agent = AgentClipboard.active
        if (agent) AgentClipboard.put(text, html)
        else try {
            app.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        } catch (e: SecurityException) {
            return refusal("NotAllowedError", "clipboard access was denied")
        } catch (e: RuntimeException) {
            // ClipboardManager rethrows Binder's RemoteException as the cause of a RuntimeException.
            return if (generateSequence(e as Throwable) { it.cause }.any { it is TransactionTooLargeException })
                refusal("DataError", "the clipboard item is too large for Binder")
            else refusal("UnknownError", "could not write the clipboard item")
        }
        writes++
        val types = listOfNotNull(item.text?.let { "text/plain" }, item.html?.let { "text/html" })
        val description = clip.description
        val shown = JSONObject()
            .put("types", JSONArray(types))
            .put("pasteboard", if (agent) "memory" else "ClipboardManager")
            .put("platformTypes", JSONArray((0 until description.mimeTypeCount).map(description::getMimeType)))
            .put("text", text.take(200).let { if (it.lastOrNull()?.isHighSurrogate() == true) it.dropLast(1) else it })
        if (html == null) say("wrote text/plain (${utf8Length(text)} bytes)") else say("wrote ${types.joinToString(" and ")}")
        // The agent's view of the module (`state.extensions.clipboard.implementation`, LLP 1133.006 §7 item 3).
        context.state(JSONObject().put("writes", writes).put("lastWrite", shown))
        return JSONObject()
    }
}
