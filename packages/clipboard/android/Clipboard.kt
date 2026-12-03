package exact.clipboard

import android.app.KeyguardManager
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.AssetFileDescriptor
import android.net.Uri
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.os.Process
import android.os.SystemClock
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.view.View
import android.view.ViewTreeObserver
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.AgentClipboard.utf8Length
import dev.exact.canvas.Cause
import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ExtensionContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.OutputStream
import java.lang.ref.WeakReference
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.SynchronousQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReferenceArray

internal const val MAX_TEXT = 1024 * 1024
internal const val PROVIDER_TIMEOUT_MS = 1500L
internal class OverLimit(message: String) : java.io.IOException(message)
internal class InvalidImage(message: String) : java.io.IOException(message)
internal fun refused(code: String, message: String) = JSONObject().put("error", code).put("message", message)
private fun tooLarge() = refused("DataError", "text/plain is over 1 MiB")
internal fun denied() = refused("NotAllowedError", "clipboard access was denied")
private val main = Handler(Looper.getMainLooper())

// A provider can ignore cancellation during open. Limit how many threads it can keep.
private val workers = ThreadPoolExecutor(0, 4, 10, TimeUnit.SECONDS, SynchronousQueue())

class ClipboardModule(context: ExtensionContext) : ExactExtension(context) {
    private val pending = mutableMapOf<Int, () -> Unit>()
    private val writer = Writer(context)

    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) = call(name, args, null, reply)

    override fun later(name: String, args: JSONObject, preferred: Any?, cause: Cause, reply: (JSONObject) -> Unit) =
        call(name, args, cause.request, reply)

    private fun call(name: String, args: JSONObject, request: Int?, reply: (JSONObject) -> Unit) =
        if (name == "write" || name == "writeText") writer.later(name, args, request, reply) else read(name, request, reply)

    override fun cancel(request: Int) {
        pending.remove(request)?.invoke()
        writer.cancel(request)
    }

    private fun read(name: String, request: Int?, reply: (JSONObject) -> Unit) {
        if (name != "read" && name != "readText") return reply(JSONObject().put("error", "NotSupportedError"))
        val first = name == "readText"
        val activity = context.activity ?: return reply(denied())
        val view = activity.window.decorView
        if (!view.hasWindowFocus()) return reply(denied())
        if (AgentClipboard.active) {
            val text = AgentClipboard.text
            val clip = text?.let { ClipData.newPlainText(null, it) }
            val image = AgentClipboard.image?.takeIf { !first }
                ?: return reply(TextItems(clip, first).answer())
            if (text != null && utf8Length(text) > MAX_TEXT) return reply(tooLarge())
            val complete: (JSONObject) -> Unit = {
                if (request != null) pending.remove(request)
                reply(it)
            }
            val read = AgentRead(context, view, text, image, complete)
            if (request != null) pending[request] = read::cancel
            read.start()
            return
        }
        val clip = try {
            val board = activity.getSystemService(ClipboardManager::class.java)
            fun offered() = board.primaryClipDescription?.let { !first || offersText(it) } == true
            if (!offered()) null else board.primaryClip.also {
                if (it == null && offered()) return reply(denied())
            }
        } catch (_: SecurityException) {
            return reply(denied())
        } catch (_: RuntimeException) {
            return reply(refused("NotReadableError", "could not read the clipboard"))
        }
        if (!view.hasWindowFocus()) return reply(denied())
        if (clip == null) {
            // The clipboard service can see a focus loss before the UI thread receives it.
            main.post {
                val locked = activity.getSystemService(KeyguardManager::class.java).isDeviceLocked
                reply(if (view.hasWindowFocus() && !locked) TextItems(null, first).answer() else denied())
            }
            return
        }
        val complete: (JSONObject) -> Unit = {
            if (request != null) pending.remove(request)
            reply(it)
        }
        if (!first) {
            val read = ItemRead(context, view, clip, complete)
            if (request != null) pending[request] = read::cancel
            read.start()
            return
        }
        val items = TextItems(clip.takeIf { offersText(it.description) }, first)
        if (!items.needsProvider()) return reply(items.answer())
        val read = PendingRead(view, items, complete)
        if (request != null) pending[request] = read::cancel
        read.start(context.application)
    }
}

/** Stages the session clipboard's PNG into `app:/tmp` off the UI thread under the same single-image-read guard as
 * [ItemRead], cleaning partial files on failure, cancellation or focus loss and preserving `text/plain` when staging
 * fails. */
private class AgentRead(
    private val context: ExtensionContext,
    private val view: View,
    private val text: String?,
    private val image: java.io.File,
    private val reply: (JSONObject) -> Unit,
) : ViewTreeObserver.OnWindowFocusChangeListener, View.OnAttachStateChangeListener {
    private val signal = CancellationSignal()
    private var done = false

    fun start() {
        if (!imageReader.compareAndSet(null, this)) {
            reply(busyImageRead())
            return
        }
        view.viewTreeObserver.addOnWindowFocusChangeListener(this)
        view.addOnAttachStateChangeListener(this)
        val path = "app:/tmp/clipboard-${java.util.UUID.randomUUID()}.png"
        try {
            workers.execute { stage(path) }
        } catch (_: RejectedExecutionException) {
            finish(answer(null), staged = null)
        } catch (e: Throwable) {
            finish(null, staged = null, cancel = true)
            throw e
        }
    }

    fun cancel() = finish(null, staged = null, cancel = true)
    override fun onWindowFocusChanged(focused: Boolean) { if (!focused) finish(denied(), staged = null, cancel = true) }
    override fun onViewDetachedFromWindow(view: View) = finish(denied(), staged = null, cancel = true)
    override fun onViewAttachedToWindow(view: View) {}

    private fun stage(path: String) {
        var opened = false
        var copied = false
        var failure: JSONObject? = null
        try {
            signal.throwIfCanceled()
            if (!dev.exact.canvas.Files.regular(image)) throw java.io.IOException("clipboard image unavailable")
            java.nio.file.Files.newInputStream(image.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS).use { input ->
                opened = true
                context.openWrite(path).use { out ->
                    val buffer = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        signal.throwIfCanceled()
                        val n = input.read(buffer)
                        if (n < 0) break
                        total += n
                        if (total > MAX_IMAGE_BYTES) throw OverLimit("image/png is over 64 MiB")
                        out.write(buffer, 0, n)
                    }
                }
            }
            copied = true
        } catch (e: OverLimit) {
            failure = refused("DataError", e.message!!)
        } catch (_: java.io.IOException) {
            // Drop the unreadable image; keep plain text when present, as a device read does.
        } catch (_: OperationCanceledException) {
            // Stopped by cancellation or focus loss.
        } catch (_: SecurityException) {
            failure = denied()
        } catch (_: RuntimeException) {
            // Drop the unreadable image; keep plain text when present and always post finish so listeners are removed.
        } finally {
            val kept = copied && !signal.isCanceled
            if (!kept && opened) context.removeTree(path)
            if (kept || !signal.isCanceled) {
                val result = failure ?: answer(if (kept) path else null)
                main.post { finish(result, staged = if (kept) path else null) }
            }
        }
    }

    private fun answer(path: String?): JSONObject {
        if (path == null && text == null) return refused("NotReadableError", "could not read clipboard contents")
        val record = JSONObject()
        text?.let { record.put("text/plain", it) }
        path?.let { record.put("image/png", it) }
        return JSONObject().put("exact:answer", JSONArray().put(record))
    }

    private fun finish(answer: JSONObject?, staged: String?, cancel: Boolean = false) {
        if (done) {
            if (staged != null) context.removeTree(staged)
            return
        }
        done = true
        imageReader.compareAndSet(this, null)
        if (view.viewTreeObserver.isAlive) view.viewTreeObserver.removeOnWindowFocusChangeListener(this)
        view.removeOnAttachStateChangeListener(this)
        if (cancel) signal.cancel()
        val allowed = answer != null && view.hasWindowFocus()
        if (!allowed && staged != null) context.removeTree(staged)
        if (answer != null) reply(if (allowed) answer else denied())
    }
}

internal fun offersText(description: ClipDescription?) = description != null &&
        (description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) ||
            description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML) || description.hasMimeType("text/x-moz-url"))

internal class TextItems(private val clip: ClipData?, private val first: Boolean) {
    private val count = clip?.itemCount ?: 0
    private val resolved = AtomicReferenceArray<String?>(count)

    fun needsProvider(): Boolean {
        for (i in 0 until count) {
            val item = clip!!.getItemAt(i)
            if (item.text != null) { if (first) return false }
            else if (item.uri?.scheme == ContentResolver.SCHEME_CONTENT) return true
        }
        return false
    }

    // At the deadline, keep inline strings and any provider text that finished in time, in clipboard order.
    fun answer(provider: ((Uri, Int, Boolean) -> String?)? = null): JSONObject {
        val records = JSONArray()
        var remaining = MAX_TEXT
        var unavailable: JSONObject? = null
        for (i in 0 until count) {
            val item = clip!!.getItemAt(i)
            val value = try {
                item.text?.toString() ?: resolved.get(i) ?: item.uri
                    ?.takeIf { it.scheme == ContentResolver.SCHEME_CONTENT }
                    ?.let { provider?.invoke(it, remaining, i == 0) }
            } catch (_: OverLimit) {
                return tooLarge()
            } catch (e: Exception) {
                unavailable = if (e is SecurityException) denied() else refused("NotReadableError", "could not read clipboard text")
                continue
            } ?: continue
            if (value.length > remaining) return tooLarge()
            remaining -= value.toByteArray().size
            if (remaining < 0) return tooLarge()
            if (item.text == null) resolved.set(i, value)
            if (first) return JSONObject().put("exact:answer", value)
            records.put(JSONObject().put("text/plain", value))
        }
        if (records.length() == 0 && unavailable != null) return unavailable
        return JSONObject().put("exact:answer", if (first) "" else records)
    }
}

private class PendingRead(
    private val view: View, private val items: TextItems, private val reply: (JSONObject) -> Unit,
) : ViewTreeObserver.OnWindowFocusChangeListener, View.OnAttachStateChangeListener {
    private val signal = CancellationSignal()
    private val deadline = SystemClock.uptimeMillis() + PROVIDER_TIMEOUT_MS
    private val timeout = Runnable { finish(items.answer(), cancel = true) }
    private var done = false

    fun start(app: Context) {
        view.viewTreeObserver.addOnWindowFocusChangeListener(this)
        view.addOnAttachStateChangeListener(this)
        main.postAtTime(timeout, deadline)
        try {
            readProviders(app, items, signal, deadline, WeakReference(this))
        } catch (busy: RejectedExecutionException) {
            finish(items.answer { _, _, _ -> throw busy })
        }
    }

    fun cancel() = finish(null, cancel = true)

    override fun onWindowFocusChanged(focused: Boolean) { if (!focused) finish(denied(), cancel = true) }
    override fun onViewDetachedFromWindow(view: View) = finish(denied(), cancel = true)
    override fun onViewAttachedToWindow(view: View) {}

    fun finish(answer: JSONObject?, cancel: Boolean = false) {
        if (done) return
        done = true
        main.removeCallbacks(timeout)
        if (view.viewTreeObserver.isAlive) view.viewTreeObserver.removeOnWindowFocusChangeListener(this)
        view.removeOnAttachStateChangeListener(this)
        if (cancel) signal.cancel()
        if (answer != null) reply(if (view.hasWindowFocus()) answer else denied())
    }
}

private fun readProviders(app: Context, items: TextItems, signal: CancellationSignal, deadline: Long, read: WeakReference<PendingRead>) {
    workers.execute {
        val result = items.answer { uri, remaining, primary ->
            signal.throwIfCanceled()
            if (SystemClock.uptimeMillis() >= deadline) null else try {
                uriText(app, uri, remaining, primary, signal, deadline)
            } catch (e: OperationCanceledException) {
                if (!signal.isCanceled && SystemClock.uptimeMillis() < deadline) throw e
                null
            }
        }
        main.post { read.get()?.finish(result) }
    }
}

internal fun checkTime(signal: CancellationSignal, deadline: Long) {
    signal.throwIfCanceled()
    if (SystemClock.uptimeMillis() >= deadline) throw OperationCanceledException()
}

internal fun readable(app: Context, uri: Uri, image: Boolean = false): Boolean {
    val authority = uri.authority?.substringAfterLast('@') ?: return false
    val owner = app.packageManager.resolveContentProvider(authority, 0)
    if (owner?.applicationInfo?.uid == Process.myUid()) {
        // ClipboardService verifies the copying app can grant each URI before accepting its clip.
        // Only the host's unexported Files provider serves our own pasted images (an app:/ file, or an image this app
        // copied); no other private provider is opened.
        return image && !owner.exported && owner.name == dev.exact.canvas.Files::class.java.name &&
            authority == "${app.packageName}.exact.files" && uri.pathSegments.firstOrNull().let { it == "app" || it == "clipboard" }
    }
    // A foreign clip must not borrow an unrelated read permission held by this app.
    val public = owner != null && owner.exported && owner.readPermission == null && owner.pathPermissions.isNullOrEmpty()
    return public || app.checkUriPermission(uri, Process.myPid(), Process.myUid(), Intent.FLAG_GRANT_READ_URI_PERMISSION) ==
        PackageManager.PERMISSION_GRANTED
}

internal fun uriText(app: Context, uri: Uri, remaining: Int, primary: Boolean, signal: CancellationSignal, deadline: Long): String? {
    if (!readable(app, uri)) return null
    val resolver = app.contentResolver
    checkTime(signal, deadline)
    val type = resolver.getType(uri)
    checkTime(signal, deadline)
    val format = when {
        type == "text/plain" -> "text/plain"
        !resolver.getStreamTypes(uri, "text/plain").isNullOrEmpty() -> "text/plain"
        // Android Chrome exposes the primary item’s coerced string through both plain-text reads.
        primary && type?.startsWith("text/") == true -> "text/*"
        else -> return null
    }
    checkTime(signal, deadline)
    return resolver.openTypedAssetFileDescriptor(uri, format, null, signal)?.use { descriptor ->
        val out = ByteArrayOutputStream()
        copyProvider(descriptor, out, remaining, signal, deadline) { throw OverLimit("text/plain is over 1 MiB") }
        out.toString("UTF-8")
    }
}

internal fun copyProvider(descriptor: AssetFileDescriptor, out: OutputStream, limit: Int,
                          signal: CancellationSignal, deadline: Long, tooLarge: () -> Nothing) {
    descriptor.createInputStream().use { stream ->
        val buffer = ByteArray(32 * 1024)
        val fd = descriptor.fileDescriptor
        // Another reader of a provider pipe can take the bytes between poll and read.
        val mode = Os.fstat(fd).st_mode
        if (OsConstants.S_ISFIFO(mode) || OsConstants.S_ISSOCK(mode)) {
            val flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0)
            Os.fcntlInt(fd, OsConstants.F_SETFL, flags or OsConstants.O_NONBLOCK)
        }
        val poll = arrayOf(StructPollfd().apply { this.fd = fd; events = OsConstants.POLLIN.toShort() })
        var remaining = limit
        while (true) {
            checkTime(signal, deadline)
            val left = deadline - SystemClock.uptimeMillis()
            if (left <= 0) throw OperationCanceledException()
            if (Os.poll(poll, minOf(left, 100).toInt()) == 0) continue
            checkTime(signal, deadline)
            val size = stream.read(buffer, 0, minOf(buffer.size, remaining + 1))
            if (size < 0) break
            if (size > remaining) tooLarge()
            out.write(buffer, 0, size)
            remaining -= size
        }
        checkTime(signal, deadline)
    }
}
