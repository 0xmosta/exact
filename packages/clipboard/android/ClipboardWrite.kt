package exact.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.os.TransactionTooLargeException
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.ExtensionContext
import org.json.JSONArray
import org.json.JSONObject

// @exact/clipboard's writes on Android (LLP 1133.006 D7, expo/exact#1588).
//
// - One item is one ClipData: `newPlainText` for text, with the app's label, as `copyText` writes it.
// - Binder carries the clip in one transaction, whose buffer the process shares with its other calls in flight: 1 MiB of
//   ASCII raised TransactionTooLargeException (LLP 1133.006 D7). After D2's 1 MiB checks, the item's strings are held to
//   [MOST_PARCEL], counted by [parcelWeight]; over it, or when Binder still refuses the clip, the write fails DataError.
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

internal const val OVER_PARCEL = "the clipboard item is over Android's 256 KiB bound"

/** The writes of one module: answered on the main thread, in call order. */
internal class Writer(private val context: ExtensionContext) {
    private val app = context.application
    private var writes = 0

    private fun say(line: String) = context.log("clipboard: $line")

    /** A refusal as the binding rejects it, journaled. */
    private fun refusal(code: String, message: String): JSONObject {
        say("write refused: $code ($message)")
        return refused(code, message)
    }

    fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) {
        val data = args.opt("data")
        when (name) {
            "write" -> write(data as? JSONArray ?: return reply(refusal("TypeError", "write takes a list of ClipboardItem")), reply)
            "writeText" -> {
                val text = data as? String ?: return reply(refusal("TypeError", "writeText takes a string"))
                write(JSONArray().put(JSONObject().put("text/plain", text)), reply)
            }
        }
    }

    private fun write(items: JSONArray, reply: (JSONObject) -> Unit) {
        // Chrome resolves an empty write and leaves the clipboard as it was.
        if (items.length() == 0) return reply(JSONObject())
        if (items.length() > 1) return reply(refusal("NotAllowedError", "Support for multiple ClipboardItems is not implemented."))
        val record = items.opt(0) as? JSONObject
        if (record == null || record.length() == 0) return reply(refusal("TypeError", "a ClipboardItem has at least one type"))
        record.keys().asSequence().sorted().firstOrNull { it != "text/plain" }?.let {
            return reply(refusal("NotAllowedError", "Type $it not supported on write."))
        }
        val text = record.opt("text/plain") as? String ?: return reply(refusal("TypeError", "text/plain is a string"))
        if (utf8Length(text) > MAX_TEXT) return reply(refusal("DataError", "text/plain is over 1 MiB"))
        reply(land(text))
    }

    /** The app's name, which `copyText` labels its clip with too. */
    private fun label(): CharSequence = app.applicationInfo.loadLabel(app.packageManager)

    /** The clipboard written now, and what state discloses of the write. */
    private fun land(text: String): JSONObject {
        val label = label()
        if (parcelWeight(label) + parcelWeight(text) > MOST_PARCEL) return refusal("DataError", OVER_PARCEL)
        val clip = ClipData.newPlainText(label, text)
        val agent = AgentClipboard.active
        if (agent) AgentClipboard.put(text)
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
        val description = clip.description
        val shown = JSONObject()
            .put("types", JSONArray().put("text/plain"))
            .put("pasteboard", if (agent) "memory" else "ClipboardManager")
            .put("platformTypes", JSONArray((0 until description.mimeTypeCount).map(description::getMimeType)))
            .put("text", text.take(200).let { if (it.lastOrNull()?.isHighSurrogate() == true) it.dropLast(1) else it })
        say("wrote text/plain (${utf8Length(text)} bytes)")
        // The agent's view of the module (`state.extensions.clipboard.implementation`, LLP 1133.006 §7 item 3).
        context.state(JSONObject().put("writes", writes).put("lastWrite", shown))
        return JSONObject()
    }
}
