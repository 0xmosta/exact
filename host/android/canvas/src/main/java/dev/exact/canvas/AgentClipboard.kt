package dev.exact.canvas

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import java.io.File

/** The Android session lives for the process. Contract copy and the package's reads and writes share its private clipboard. */
object AgentClipboard {
    val active: Boolean get() = agentCarried() && Native.underAgent("clipboard") && android.system.Os.getenv("EXACT_DEVICE") != "real"
    var text: String? = null
        private set
    var changeCount: Long = 0L
        private set
    /** Sanitized HTML a package write left beside [text]. */
    var html: String? = null
        private set
    /** Sanitized PNG a package write left in `cacheDir/exact.clipboard.session`. */
    var image: File? = null
        private set

    /** Counts `copyText` calls. A package write that was waiting when one ran does not land over it. */
    @Volatile var copies = 0L
        private set

    internal fun copy(context: Context, label: CharSequence?, value: String) {
        copies++
        if (active) put(value, null, null)
        else context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, value))
    }

    /** What a package write leaves on the session's clipboard, in place of what was there. */
    fun put(text: String?, html: String?, image: File? = null) {
        val previous = this.image
        this.text = text
        this.html = html
        this.image = image
        if (previous != null && previous != image) previous.delete()
        changeCount++
    }
}
