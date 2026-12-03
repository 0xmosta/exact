package exact.clipboard

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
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
import org.robolectric.shadow.api.Shadow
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
            var failWriteAfterPartialBytes = false
            var wroteOnMainThread: Boolean? = null
            var onOpenWrite: ((String) -> Unit)? = null
            var onRemoveTree: ((String) -> Unit)? = null
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = agent
            @JvmStatic @Implementation fun appRoot(index: Int) = File(root, listOf("data", "cache", "tmp")[index]).path
            @JvmStatic @Implementation fun openApp(path: String): ParcelFileDescriptor? {
                val f = File(root, path.removePrefix("app:/"))
                return if (Files.regular(f)) ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY) else null
            }
            @JvmStatic @Implementation fun openAppWrite(path: String, mode: Int): ParcelFileDescriptor? {
                wroteOnMainThread = Looper.myLooper() == Looper.getMainLooper()
                val f = File(root, path.removePrefix("app:/")).also { it.parentFile!!.mkdirs() }
                if (failWriteAfterPartialBytes) {
                    f.writeBytes(ByteArray(16) { it.toByte() })
                    // A read-only descriptor fails on the first write(), simulating a mid-copy IOException after partial output.
                    return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY)
                }
                val descriptor = ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_CREATE or
                    ParcelFileDescriptor.MODE_TRUNCATE)
                onOpenWrite?.invoke(path)
                return descriptor
            }
            @JvmStatic @Implementation fun removeAppTree(path: String): Boolean {
                val f = File(root, path.removePrefix("app:/"))
                val existed = f.exists()
                if (existed) Files.removeTree(f)
                onRemoveTree?.invoke(path)
                return existed && !f.exists()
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
        AppFiles.failWriteAfterPartialBytes = false
        AppFiles.wroteOnMainThread = null
        AppFiles.onOpenWrite = null
        AppFiles.onRemoveTree = null
        Opens.agent = false
        AndroidWriteTest.Board.ignoreWrite = false
        AndroidWriteTest.Board.hideReads = false
        AgentClipboard.write(null, null)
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
        val staging = File(activity.cacheDir, "exact.clipboard.write")
        val abandoned = File(staging, "clipboard-source-abandoned.tmp")
        staging.mkdirs()
        abandoned.writeText("a snapshot left by the previous process")
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        assertEquals(emptyList<String>(), staging.list().orEmpty().toList())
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

    @Test fun aFailedReplacementAndLaterTextKeepTheImage() {
        call("write", JSONObject().put("image/png", bytes(RED)))
        val first = clipUri()!!
        assertEquals("DataError: not a PNG", refusal(call("write", JSONObject().put("image/png", bytes(HUGE_HEADER)))))
        assertEquals(first, clipUri())
        assertEquals(listOf(first.lastPathSegment), copies())
        files.openFile(first, "r").close()
        AndroidWriteTest.Board.failure = SecurityException("clipboard denied")
        assertEquals("NotAllowedError", call("write", JSONObject().put("image/png", bytes(APNG))).optString("error"))
        assertEquals(first, clipUri())
        assertEquals(listOf(first.lastPathSegment), copies())

        // An AppOps no-op returns normally. It must leave the previous URI usable.
        AndroidWriteTest.Board.ignoreWrite = true
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(APNG))).toString())
        assertEquals(first, clipUri())
        files.openFile(first, "r").close()
        assertEquals(2, copies().size)
        AndroidWriteTest.Board.ignoreWrite = false
        AgentClipboard.copy(activity, "fixture", "replacement")
        assertEquals("replacement", board.primaryClip!!.getItemAt(0).text)
        files.openFile(first, "r").close()
        assertEquals(2, copies().size)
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

    @Test fun publishedImagesEvictTheOldestAtTheEntryAndByteBounds() {
        val dir = Files.clipboard(activity)
        val uris = (0..Files.MAX_CLIPBOARD_IMAGES).map {
            assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
            clipUri()!!
        }
        assertEquals(uris.drop(1).map { it.lastPathSegment }.sortedBy { it }, copies())

        // Sparse files let this exercise the byte cap without decoding large bitmaps.
        for (uri in uris.takeLast(2)) {
            val file = File(dir, uri.lastPathSegment!!)
            val modified = java.nio.file.Files.getLastModifiedTime(file.toPath())
            java.io.RandomAccessFile(file, "rw").use { it.setLength(Files.MAX_CLIPBOARD_BYTES / 2) }
            java.nio.file.Files.setLastModifiedTime(file.toPath(), modified)
        }
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        assertEquals(listOf(uris.last().lastPathSegment, clipUri()!!.lastPathSegment).sortedBy { it }, copies())
    }

    @Test fun ownFilesProviderImagesCanHaveAUserQualifiedAuthority() {
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        val uri = clipUri()!!
        for (path in listOf(uri.encodedPath, "/app/tmp/image.png")) {
            val qualified = Uri.parse("content://0@$authority$path")
            assertTrue(qualified.toString(), readable(activity, qualified, image = true))
            assertFalse(readable(activity, qualified))
        }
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

    @Test fun agentReadStagesOffMainThreadCleansPartialFilesAndPreservesCaptionOnIoFailure() {
        AppFiles.agent = true
        Opens.agent = true
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED)).put("text/plain", "caption")).toString())
        // Happy path stages off the main thread.
        AppFiles.wroteOnMainThread = null
        val ok = call("read").getJSONArray("exact:answer").getJSONObject(0)
        assertEquals("caption", ok.getString("text/plain"))
        assertTrue(ok.getString("image/png").startsWith("app:/tmp/clipboard-"))
        assertEquals("agent image staging ran on the main thread", false, AppFiles.wroteOnMainThread)
        File(root, "tmp").listFiles().orEmpty().forEach(Files::removeTree)

        // Mid-copy IOException with caption: removes the partial file and keeps text/plain.
        AppFiles.failWriteAfterPartialBytes = true
        val kept = call("read").getJSONArray("exact:answer")
        assertEquals(1, kept.length())
        assertEquals("caption", kept.getJSONObject(0).getString("text/plain"))
        assertFalse(kept.getJSONObject(0).has("image/png"))
        assertEquals("partial file remained after caption-preserving read", emptyList<String>(),
            File(root, "tmp").listFiles().orEmpty().map { it.name })

        // Mid-copy IOException when image is the only content: removes the partial file and rejects NotReadableError.
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        assertEquals("NotReadableError: could not read clipboard contents", refusal(call("read")))
        assertEquals("partial file remained after image-only read failure", emptyList<String>(),
            File(root, "tmp").listFiles().orEmpty().map { it.name })
    }

    @Test fun cancellingOrLosingFocusDuringAgentImageReadRemovesTheStagedFile() {
        AppFiles.agent = true
        Opens.agent = true
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED)).put("text/plain", "caption")).toString())

        for (loseFocus in listOf(false, true)) {
            window.windowFocusChanged(true)
            val entered = java.util.concurrent.CountDownLatch(1)
            val release = java.util.concurrent.CountDownLatch(1)
            val removed = java.util.concurrent.CountDownLatch(1)
            AppFiles.onOpenWrite = {
                entered.countDown()
                release.await(10, TimeUnit.SECONDS)
            }
            AppFiles.onRemoveTree = { removed.countDown() }
            val replies = mutableListOf<JSONObject>()
            try {
                module.later("read", JSONObject(), null, Cause("app", request = 55), replies::add)
                assertTrue("staging entered worker", entered.await(5, TimeUnit.SECONDS))
                assertEquals(1, File(root, "tmp").listFiles().orEmpty().size)
                if (loseFocus) window.windowFocusChanged(false) else module.cancel(55)
            } finally {
                release.countDown()
                AppFiles.onOpenWrite = null
            }
            assertTrue("staged file was removed (loseFocus=$loseFocus)", removed.await(5, TimeUnit.SECONDS))
            AppFiles.onRemoveTree = null
            shadowOf(Looper.getMainLooper()).idle()
            if (loseFocus) assertEquals("NotAllowedError", replies.single().getString("error"))
            else assertTrue("cancelled read should not reply", replies.isEmpty())
            assertEquals("staged file leaked (loseFocus=$loseFocus)", emptyList<String>(),
                File(root, "tmp").listFiles().orEmpty().map { it.name })
        }
    }

    @Test fun overlappingAgentImageReadsRejectTheSecondAndReleaseGuardOnEveryExit() {
        AppFiles.agent = true
        Opens.agent = true
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED)).put("text/plain", "caption")).toString())

        for (mode in listOf("complete", "cancel", "focus")) {
            window.windowFocusChanged(true)
            File(root, "tmp").listFiles().orEmpty().forEach(Files::removeTree)
            val entered = java.util.concurrent.CountDownLatch(1)
            val release = java.util.concurrent.CountDownLatch(1)
            val removed = java.util.concurrent.CountDownLatch(1)
            AppFiles.onOpenWrite = {
                entered.countDown()
                release.await(10, TimeUnit.SECONDS)
            }
            AppFiles.onRemoveTree = { removed.countDown() }
            val firstReplies = mutableListOf<JSONObject>()
            val secondReplies = mutableListOf<JSONObject>()
            try {
                module.later("read", JSONObject(), null, Cause("app", request = 65), firstReplies::add)
                assertTrue("$mode: first staging entered worker", entered.await(5, TimeUnit.SECONDS))
                // Overlapping read() must reject immediately without staging a second PNG.
                module.later("read", JSONObject(), null, Cause("app", request = 66), secondReplies::add)
                assertEquals("$mode: second read rejected", "NotReadableError: another clipboard image read is in progress",
                    refusal(secondReplies.single()))
                assertEquals("$mode: only one staged file created", 1, File(root, "tmp").listFiles().orEmpty().size)
                // Plain-text readText() is not blocked by an image read.
                assertEquals("caption", call("readText").getString("exact:answer"))
                when (mode) {
                    "cancel" -> module.cancel(65)
                    "focus" -> window.windowFocusChanged(false)
                }
            } finally {
                release.countDown()
                AppFiles.onOpenWrite = null
            }
            when (mode) {
                "complete" -> {
                    val ok = settle { firstReplies.firstOrNull() }.getJSONArray("exact:answer").getJSONObject(0)
                    assertEquals("caption", ok.getString("text/plain"))
                    assertTrue(ok.getString("image/png").startsWith("app:/tmp/clipboard-"))
                }
                "cancel" -> {
                    assertTrue("cancel removed file", removed.await(5, TimeUnit.SECONDS))
                    shadowOf(Looper.getMainLooper()).idle()
                    assertTrue("cancelled read should not reply", firstReplies.isEmpty())
                }
                "focus" -> {
                    assertTrue("focus loss removed file", removed.await(5, TimeUnit.SECONDS))
                    shadowOf(Looper.getMainLooper()).idle()
                    assertEquals("NotAllowedError", firstReplies.single().getString("error"))
                }
            }
            AppFiles.onRemoveTree = null
            // Guard must be released after every exit so a later read succeeds.
            window.windowFocusChanged(true)
            val after = call("read").getJSONArray("exact:answer").getJSONObject(0)
            assertEquals("$mode: follow-up read succeeded", "caption", after.getString("text/plain"))
            assertTrue(after.getString("image/png").startsWith("app:/tmp/clipboard-"))
        }
    }

    @Test fun missingAgentImageFileRejectsImageOnlyAndPreservesCaption() {
        AppFiles.agent = true
        Opens.agent = true
        // Image-only agent write whose cached file is evicted must fail NotReadableError, not resolve to [].
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        assertTrue(AgentClipboard.image!!.delete())
        assertEquals("NotReadableError: could not read clipboard contents", refusal(call("read")))
        assertEquals("", call("readText").getString("exact:answer"))

        // Image + text agent write whose cached file is evicted must still return its caption.
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED)).put("text/plain", "caption")).toString())
        assertTrue(AgentClipboard.image!!.delete())
        val items = call("read").getJSONArray("exact:answer")
        assertEquals(1, items.length())
        assertEquals("caption", items.getJSONObject(0).getString("text/plain"))
        assertFalse(items.getJSONObject(0).has("image/png"))

        // A later valid write still reads back (guard was released on missing-file failures).
        assertEquals("{}", call("write", JSONObject().put("image/png", bytes(RED))).toString())
        assertTrue(call("read").getJSONArray("exact:answer").getJSONObject(0).getString("image/png").startsWith("app:/tmp/clipboard-"))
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
