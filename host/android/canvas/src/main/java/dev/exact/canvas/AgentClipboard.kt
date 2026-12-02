package dev.exact.canvas

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context

/** The Android session lives for the process. Contract copy and the package's reads and writes share its private clipboard. */
object AgentClipboard {
    val active: Boolean get() = agentCarried() && Native.underAgent("clipboard") && android.system.Os.getenv("EXACT_DEVICE") != "real"
    var text: String? = null
        private set
    /** Sanitized HTML a package write left beside [text]. */
    var html: String? = null
        private set
    /** The sanitized PNG a package write left beside [text], in the host's clipboard directory (Files). */
    var image: java.io.File? = null
        private set

    /** Counts `copyText` calls. A package write that was waiting when one ran does not land over it. */
    @Volatile var copies = 0L
        private set

    internal fun copy(context: Context, label: CharSequence?, value: String) {
        copies++
        val private = active
        if (private) put(value, null, null)
        else context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, value))
        // The copy replaced any image a package write left on that clipboard.
        Files.dropClipboardImages(context, null, private)
    }

    /** What a package write leaves on the session's clipboard, in place of what was there. */
    fun put(text: String?, html: String?, image: java.io.File?) {
        this.text = text
        this.html = html
        this.image = image
    }
}
