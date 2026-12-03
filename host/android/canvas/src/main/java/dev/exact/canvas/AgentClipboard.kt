package dev.exact.canvas

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Parcel
import java.io.File

/** The Android session lives for the process. Contract copy and the package's reads and writes share its private clipboard. */
object AgentClipboard {
    /** Headroom below Binder's shared 1 MiB buffer. */
    const val MAX_WRITE_BYTES = 256 * 1024

    val active: Boolean get() = agentCarried() && Native.underAgent("clipboard") && android.system.Os.getenv("EXACT_DEVICE") != "real"
    internal var clip: ClipData? = null
        private set
    val text: String? get() = clip?.getItemAt(0)?.text?.toString()
    /** The sanitized PNG a package write left beside [text], in the host's clipboard directory (Files). */
    var image: File? = null
        private set

    @Volatile private var order = 0L

    /** A later local write supersedes an earlier call even when the later write fails (LLP 1133.006 D2). */
    @Synchronized fun beginWrite(): Long = ++order

    fun isCurrentWrite(ticket: Long): Boolean = order == ticket

    /** Data code can reserve its order while the UI thread prepares to publish. Check at the point of publication. */
    @Synchronized fun <T> publish(ticket: Long, write: () -> T): T {
        if (!isCurrentWrite(ticket)) throw android.os.OperationCanceledException()
        return write()
    }

    /** Binder can carry either UTF-8 or UTF-16. An unpaired surrogate weighs three UTF-8 bytes as U+FFFD. */
    fun parcelWeight(text: CharSequence?): Long = if (text == null) 0 else maxOf(utf8Length(text), 2L * text.length)

    fun utf8Length(text: CharSequence): Long {
        var bytes = 0L
        var i = 0
        while (i < text.length) {
            val c = text[i++]
            bytes += when {
                c.code < 0x80 -> 1
                c.code < 0x800 -> 2
                c.isHighSurrogate() && i < text.length && text[i].isLowSurrogate() -> { i++; 4 }
                else -> 3
            }
        }
        return bytes
    }

    internal fun copy(context: Context, label: CharSequence?, value: CharSequence) {
        beginWrite()
        val clip = ClipData.newPlainText(label, value)
        if (active) write(clip, null)
        else context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
    }

    internal fun copyField(value: CharSequence): Boolean {
        if (value.length > MAX_WRITE_BYTES / 2 || parcelWeight(value) > MAX_WRITE_BYTES) return false
        val clip = ClipData.newPlainText(null, value)
        val parcel = Parcel.obtain()
        try {
            clip.writeToParcel(parcel, 0)
            if (parcel.dataSize() > MAX_WRITE_BYTES) return false
        } finally {
            parcel.recycle()
        }
        write(clip, null)
        return true
    }

    /** What a package write leaves on the session's clipboard, in place of what was there. */
    fun write(clip: ClipData?, image: File?) {
        val replaced = this.image
        this.clip = clip
        this.image = image
        if (replaced != image) replaced?.let(Files::removeTree)
    }
}
