package exact.clipboard

import android.app.Activity
import android.content.ClipboardManager
import android.content.pm.ProviderInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import android.os.Looper
import android.os.ParcelFileDescriptor
import dev.exact.canvas.AgentClipboard
import dev.exact.canvas.Cause
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Extensions
import dev.exact.canvas.Files
import dev.exact.canvas.Native
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowContentResolver
import org.robolectric.shadows.ShadowParcelFileDescriptor
import android.system.ErrnoException
import android.system.OsConstants
import android.system.StructStat
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileNotFoundException
import java.util.concurrent.TimeUnit

/** The Android image write (LLP 1133.006 D1, D7, expo/exact#1588): a sanitized PNG in a `clipboard/<random>.png` file of
 * the host's, the clip's read-only URI, and each refusal. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [29, 34], manifest = Config.NONE,
    shadows = [AndroidPngWriteTest.AppFiles::class, AndroidPngWriteTest.Descriptors::class, AndroidPngWriteTest.Opens::class, AndroidWriteTest.Board::class])
class AndroidPngWriteTest {
    /** The reader's `app:/` files, below a directory of the test's. */
    @Implements(Native::class, isInAndroidSdk = false)
    class AppFiles {
        companion object {
            var root: File? = null
            var agent = false
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = agent
            @JvmStatic @Implementation fun appRoot(index: Int) = File(root, listOf("data", "cache", "tmp")[index]).path
            @JvmStatic @Implementation fun openApp(path: String): ParcelFileDescriptor? {
                val f = File(root, path.removePrefix("app:/"))
                return if (Files.regular(f)) ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY) else null
            }
            @JvmStatic @Implementation fun openAppWrite(path: String, mode: Int): ParcelFileDescriptor? {
                val f = File(root, path.removePrefix("app:/")).also { it.parentFile!!.mkdirs() }
                return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_CREATE or
                    ParcelFileDescriptor.MODE_TRUNCATE)
            }
        }
    }

    /** `Os.open`, `fstat` and `close` on real files, which Robolectric's `fstat` does not describe: `O_NOFOLLOW` refuses a
     * symbolic link with ELOOP, as the kernel does. Any other descriptor reads as no file of a known kind. */
    @Implements(android.system.Os::class)
    class Opens {
        companion object {
            var agent = false
            @JvmStatic @Implementation fun getenv(name: String): String? = if (agent && name == "EXACT_AGENT") "1" else null
            val opened = HashMap<java.io.FileDescriptor, Pair<File, java.io.RandomAccessFile>>()
            @JvmStatic @Implementation fun open(path: String, flags: Int, mode: Int): java.io.FileDescriptor {
                val f = File(path)
                if (flags and OsConstants.O_NOFOLLOW != 0 && java.nio.file.Files.isSymbolicLink(f.toPath())) throw ErrnoException("open", OsConstants.ELOOP)
                if (!f.exists()) throw ErrnoException("open", OsConstants.ENOENT)
                val input = java.io.RandomAccessFile(f, "r")
                return input.fd.also { opened[it] = f to input }
            }
            @JvmStatic @Implementation fun fstat(fd: java.io.FileDescriptor): StructStat {
                val f = opened[fd]?.first
                val kind = if (f == null) 0 else if (f.isFile) OsConstants.S_IFREG else OsConstants.S_IFDIR
                return StructStat(0, 0, kind, 1, 0, 0, 0, f?.length() ?: 0, 0, 0, 0, 4096, 0)
            }
            @JvmStatic @Implementation fun close(fd: java.io.FileDescriptor) { opened.remove(fd)?.second?.close() }
            @JvmStatic @Implementation fun poll(fds: Array<android.system.StructPollfd>, timeout: Int): Int = fds.size
        }
    }

    /** `ParcelFileDescriptor.dup` of a descriptor [Opens] opened: the same file, opened again for reading. */
    @Implements(ParcelFileDescriptor::class)
    class Descriptors : ShadowParcelFileDescriptor() {
        companion object {
            @Suppress("ACCIDENTAL_OVERRIDE")
            @JvmStatic @Implementation fun dup(fd: java.io.FileDescriptor): ParcelFileDescriptor =
                ParcelFileDescriptor.open(Opens.opened.getValue(fd).first, ParcelFileDescriptor.MODE_READ_ONLY)
        }
    }

    private val window = Robolectric.buildActivity(Activity::class.java).setup()
    private val activity = window.get()
    private val board = activity.getSystemService(ClipboardManager::class.java)
    private val root = File(activity.cacheDir, "app-root").also { AppFiles.root = it; File(it, "tmp").mkdirs() }
    private val module = ClipboardModule(ExtensionContext(activity.applicationContext, "clipboard"))
    private val authority = "${activity.packageName}.exact.files"
    private val files = Files()

    init {
        Extensions.front = { activity }
        window.windowFocusChanged(true)
        val info = ProviderInfo().apply {
            packageName = activity.packageName
            name = Files::class.java.name
            applicationInfo = activity.applicationInfo
            authority = this@AndroidPngWriteTest.authority
        }
        shadowOf(activity.packageManager).addOrUpdateProvider(info)
        files.attachInfo(activity, info)
        ShadowContentResolver.registerProviderInternal(authority, files)
    }

    @After fun leave() {
        Extensions.front = { null }
        AppFiles.agent = false
        Opens.agent = false
        // removeTree, which never follows a link a test left at either directory's name.
        Files.removeTree(Files.clipboard(activity))
        Files.removeTree(Files.clipboard(activity, private = true))
        Files.removeTree(File(activity.cacheDir, "outside"))
        root.deleteRecursively()
    }

    private fun <T> settle(answer: () -> T?): T {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (System.nanoTime() < end) {
            shadowOf(Looper.getMainLooper()).idle()
            answer()?.let { return it }
            Thread.sleep(5)
        }
        throw AssertionError("no answer")
    }

    private fun call(name: String, item: JSONObject? = null, request: Int? = null): JSONObject {
        var result: JSONObject? = null
        val args = if (item == null) JSONObject() else JSONObject().put("data", JSONArray().put(item))
        module.later(name, args, null, Cause("app", request = request)) { result = it }
        return settle { result }
    }

    private fun send(request: Int, item: JSONObject, answers: MutableMap<Int, JSONObject>) =
        module.later("write", JSONObject().put("data", JSONArray().put(item)), null, Cause("app", request = request)) { answers[request] = it }

    private fun refusal(answer: JSONObject) = "${answer.optString("error")}: ${answer.optString("message")}"
    private fun bytes(b64: String) = JSONObject().put("base64", b64)
    private fun copies() = Files.clipboard(activity).listFiles().orEmpty().map { it.name }.sorted()
    private fun clipUri() = board.primaryClip?.getItemAt(0)?.uri
    private fun file(name: String, b64: String) = "app:/tmp/$name".also { File(root, "tmp/$name").writeBytes(java.util.Base64.getDecoder().decode(b64)) }

    @Test fun pngBytesLandAsANewSanitizedPngBehindAReadOnlyUri() {
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        val uri = clipUri()!!
        assertTrue(uri.toString(), Regex("content://${Regex.escape(authority)}/clipboard/[0-9a-f-]{36}\\.png").matches(uri.toString()))
        assertEquals(listOf("image/png"), (0 until board.primaryClipDescription!!.mimeTypeCount).map(board.primaryClipDescription!!::getMimeType))
        assertEquals(listOf(uri.lastPathSegment), copies())
        val written = File(Files.clipboard(activity), uri.lastPathSegment!!).readBytes()
        // The fixture's tEXt chunk is not carried.
        assertFalse(String(written, Charsets.ISO_8859_1).contains("tEXt"))
        val bitmap = BitmapFactory.decodeByteArray(written, 0, written.size)
        assertEquals(8, bitmap.width)
        assertEquals(Color.RED, bitmap.getPixel(3, 3))
        assertEquals("image/png", files.getType(uri))
    }

    @Test fun aPathTextAndHtmlLandAsOneItemAndReadBack() {
        val item = JSONObject().put("image/png", file("red.png", RED)).put("text/plain", "caption").put("text/html", "<b>bold</b>")
        assertEquals("{}", call("write", item).toString())
        val clip = board.primaryClip!!
        assertEquals(listOf("image/png", "text/html", "text/plain"), (0 until clip.description.mimeTypeCount).map(clip.description::getMimeType))
        assertEquals("caption", clip.getItemAt(0).text.toString())
        assertEquals("<b>bold</b>", clip.getItemAt(0).htmlText)
        val read = call("read").getJSONArray("exact:answer").getJSONObject(0)
        assertEquals("caption", read.getString("text/plain"))
        val pasted = File(root, read.getString("image/png").removePrefix("app:/"))
        assertEquals(8, BitmapFactory.decodeFile(pasted.path).width)
        assertEquals("caption", call("readText").getString("exact:answer"))
    }

    @Test fun eachImageRefusalNamesWhy() {
        val jpeg = ByteArrayOutputStream().also { Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray()
        val cases = listOf(
            bytes(java.util.Base64.getEncoder().encodeToString(jpeg)) to "DataError: not a PNG",
            bytes(HUGE_HEADER) to "DataError: not a PNG",
            bytes(BIG) to "DataError: too large: 9000×9000 is over 64,000,000 pixels",
            // A chunk cut short is no PNG on Apple too; a whole one with damaged data does not decode.
            bytes(RED.substring(0, 60)) to "DataError: not a PNG",
            bytes(damaged()) to "DataError: not a PNG: it does not decode",
            bytes(java.util.Base64.getEncoder().encodeToString(ByteArray(2 * 1024 * 1024 + 1))) to "DataError: image/png is over 2 MiB as bytes: pass an app:/ path",
            bytes("@@@") to "TypeError: image/png is an app:/ path or bytes",
            7 to "TypeError: image/png is an app:/ path or bytes",
            "app:/tmp/none.png" to "NotFoundError: no file at app:/tmp/none.png",
        )
        for ((value, want) in cases) assertEquals(value.toString().take(40), want, refusal(call("write", JSONObject().put("image/png", value))))
        assertNull(clipUri())
        assertEquals(emptyList<String>(), copies())
    }

    @Test fun aFailedReplacementKeepsTheImageAndALandedWriteRemovesIt() {
        call("write", JSONObject().put("image/png", bytes(RED)))
        val first = clipUri()!!
        assertEquals("DataError: not a PNG", refusal(call("write", JSONObject().put("image/png", bytes(HUGE_HEADER)))))
        assertEquals(first, clipUri())
        assertEquals(listOf(first.lastPathSegment), copies())
        files.openFile(first, "r").close()
        call("write", JSONObject().put("image/png", bytes(APNG)))
        val second = clipUri()!!
        assertEquals(listOf(second.lastPathSegment), copies())
        try { files.openFile(first, "r"); throw AssertionError("the replaced image still opens") } catch (_: FileNotFoundException) {}
        assertEquals("{}", call("write", JSONObject().put("text/plain", "words")).toString())
        assertEquals(emptyList<String>(), copies())
    }

    @Test fun aLinkAtEitherClipboardDirectoryIsReplacedNotFollowed() {
        for (private in listOf(false, true)) {
            AppFiles.agent = private
            Opens.agent = private
            val outside = File(activity.cacheDir, "outside").also { Files.removeTree(it); it.mkdirs() }
            val victim = File(outside, "victim.png").also { it.writeBytes(byteArrayOf(1)) }
            val dir = Files.clipboard(activity, private)
            Files.removeTree(dir)
            java.nio.file.Files.createSymbolicLink(dir.toPath(), outside.toPath())
            assertEquals("{}", call("write", JSONObject().put("text/plain", "words")).toString())
            assertTrue("$private: the victim stays", victim.exists())
            assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
            assertTrue("$private: a directory of its own", java.nio.file.Files.isDirectory(dir.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS))
            assertEquals("$private: nothing written through the link", listOf("victim.png"), outside.list()!!.toList())
            assertEquals(1, dir.list()!!.size)
            if (!private) files.openFile(clipUri()!!, "r").close()
        }
    }

    @Test fun anImageRenamedIntoPlaceButNotPublishedIsRemoved() {
        call("write", JSONObject().put("image/png", bytes(RED)))
        val first = clipUri()!!
        val hash = imageHash
        imageHash = { throw java.io.IOException("the hash could not read it") }
        try {
            val answer = call("write", JSONObject().put("image/png", bytes(APNG)))
            assertEquals("UnknownError", answer.getString("error"))
        } finally {
            imageHash = hash
        }
        // The renamed PNG is gone; the clip and its image are the earlier write's.
        assertEquals(first, clipUri())
        assertEquals(listOf(first.lastPathSegment), copies())
    }

    @Test fun contractCopyTextRemovesAnImageItReplaced() {
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        AgentClipboard.copy(activity, "fixture", "replacement")
        assertEquals("replacement", board.primaryClip!!.getItemAt(0).text)
        assertEquals("clipboard file retained after replacement", emptyList<String>(), copies())
    }

    @Test fun privateClipboardWriteKeepsTheFileBehindTheRealClipboard() {
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        val first = clipUri()!!
        files.openFile(first, "r").close()
        AppFiles.agent = true
        Opens.agent = true
        assertEquals("{}", call("write", JSONObject().put("text/plain", "private")).toString())
        assertEquals("private", AgentClipboard.text)
        assertEquals(first, clipUri())
        files.openFile(first, "r").close()
    }

    @Test fun aWriteCancelledOrSupersededWhileItWaitsToDecodeLeavesNothing() {
        call("write", JSONObject().put("text/plain", "kept"))
        val answers = mutableMapOf<Int, JSONObject>()
        decoder.acquire()
        try {
            send(9, JSONObject().put("image/png", bytes(RED)), answers)
            // The worker has read the image and waits for the decoder when the call is let go.
            val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
            while (!decoder.hasQueuedThreads() && System.nanoTime() < end) Thread.sleep(5)
            assertTrue("the worker reached the decoder", decoder.hasQueuedThreads())
            module.cancel(9)
            assertEquals("AbortError: the call was let go", refusal(answers.getValue(9)))
            send(10, JSONObject().put("image/png", bytes(APNG)), answers)
            send(11, JSONObject().put("text/plain", "later"), answers)
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("AbortError: a later write superseded it", refusal(answers.getValue(10)))
            assertEquals("{}", answers.getValue(11).toString())
        } finally {
            decoder.release()
        }
        writeWorker.submit {}.get(10, TimeUnit.SECONDS)
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("the worker left the decoder", !decoder.hasQueuedThreads())
        assertEquals("later", board.primaryClip!!.getItemAt(0).text.toString())
        assertEquals(emptyList<String>(), copies())
    }

    @Test fun theClipboardKindOpensOnlyItsOwnFilesAndOnlyForReading() {
        call("write", JSONObject().put("image/png", bytes(RED)))
        val uri = clipUri()!!
        val name = uri.lastPathSegment!!
        files.openFile(uri, "r").close()
        for (mode in listOf("w", "rw", "rwt", "wa")) {
            try { files.openFile(uri, mode).close(); throw AssertionError("$mode opened") } catch (_: SecurityException) {}
        }
        val tmp = File(root, "tmp/x.png").also { it.writeBytes(byteArrayOf(1)) }
        val link = File(Files.clipboard(activity), "00000000-0000-0000-0000-000000000000.png")
        java.nio.file.Files.createSymbolicLink(link.toPath(), tmp.toPath())
        for (path in listOf("clipboard/../app/tmp/x.png", "clipboard/a/$name", "clipboard/a%2F$name", "clipboard/${name.removeSuffix(".png")}.txt",
                "clipboard/${link.name}", "clipboard/", "clipboard")) {
            val bad = Uri.parse("content://$authority/$path")
            try { files.openFile(bad, "r").close(); throw AssertionError("$path opened") } catch (_: FileNotFoundException) {}
        }
        val row = files.query(uri, null, null, null, null).apply { moveToFirst() }
        assertEquals(name, row.getString(0))
        assertEquals(File(Files.clipboard(activity), name).length(), row.getLong(1))
    }

    /** [RED] with its image data's bytes inverted, its chunks and their lengths whole. */
    private fun damaged(): String {
        val png = java.util.Base64.getDecoder().decode(RED)
        val at = String(png, Charsets.ISO_8859_1).indexOf("IDAT") + 4
        for (i in at until at + 17) png[i] = (png[i].toInt() xor 0xff).toByte()
        return java.util.Base64.getEncoder().encodeToString(png)
    }

    private companion object {
        // packages/clipboard/test/fixture/app.ts: an 8×8 red PNG with a tEXt chunk, an APNG whose default image is not
        // its frame 0, a header of 9000×9000 pixels, and 33 bytes of a header past 2³¹−1 on each side.
        const val RED = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAKHRFWHRDb21tZW50AG1ldGFkYXRhIGEgc2FuaXRpemVkIHdyaXRlIGRyb3BzdXr2SAAAABFJREFUeNpj+M/AgBUxDC0JACj/P8HOd8hPAAAAAElFTkSuQmCC"
        const val APNG = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAACGFjVEwAAAACAAAAAPONk3AAAAARSURBVHjaY/jPwIAVMQwtCQAo/z/BznfITwAAABpmY1RMAAAAAAAAAAgAAAAIAAAAAAAAAAAAAQAKAADyTrpiAAAAFGZkQVQAAAABeNpjYPjPgB0NLQkA6TA/wSwJCQUAAAAaZmNUTAAAAAIAAAAIAAAACAAAAAAAAAAAAAEACgAAH9hpiwAAABRmZEFUAAAAA3jaY2Bg+I8DDSkJAKlwP8EZfwA/AAAAAElFTkSuQmCC"
        const val BIG = "iVBORw0KGgoAAAANSUhEUgAAIygAACMoCAIAAADit+XtAAAAC0lEQVR4nGNggAEAAAoAAX+AdF4AAAAASUVORK5CYII="
        const val HUGE_HEADER = "iVBORw0KGgoAAAANSUhEUv//////////CAIAAABdlLlp"
    }
}
