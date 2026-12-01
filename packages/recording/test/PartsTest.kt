package exact.recording

import android.content.Context
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.ParcelFileDescriptor
import dev.exact.canvas.AppDirectory
import dev.exact.canvas.AppFiles
import dev.exact.canvas.TestAppFiles
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.file.Files as JFiles
import org.junit.After
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/** A take that survives its process (LLP 1133.033 D5): recovery makes MP4s of the parts a dead process left, and never
 * touches one this process is still writing. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE)
class PartsTest {
    private val app = RuntimeEnvironment.getApplication()
    private val root = File(app.filesDir, "parts-app")
    private val dir = File(root, "data/takes")
    private val lines = ArrayList<String>()

    @After fun tearDown() {
        root.deleteRecursively()
        app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE).edit().clear().commit()
    }

    private fun openParent(path: String): Pair<AppDirectory, String>? {
        val (parent, leaf) = AppFiles.split(path) ?: return null
        val opened = TestAppFiles.openAppDir(root, parent, create = false, replace = false) ?: return null
        return opened to leaf
    }

    /** AAC-LC at 44.1 kHz, mono: the encoder's `csd-0`. */
    private fun writer(leaf: String, appDir: AppDirectory = TestAppFiles.directory(dir.apply { mkdirs() })) =
        PartWriter(app, appDir, leaf, "app:/data/takes/$leaf").also {
            it.configure(MediaFormat().apply { setByteBuffer("csd-0", ByteBuffer.wrap(byteArrayOf(0x12, 0x08))) })
        }

    /** Recovery that runs late, after this process's first take began, leaves that take to finish whole. */
    @Test fun recoveryLeavesATakeUnderWay() {
        val file = File(dir, "live.m4a")
        val part = File(dir, "live.m4a.part")
        val w = writer("live.m4a")
        w.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
        recoverParts(app, ::openParent) { lines += it }
        assertEquals(emptyList<String>(), lines)
        assertTrue("the take's part is still there", part.exists())
        assertFalse(file.exists())

        w.write(ByteBuffer.wrap(byteArrayOf(3, 4)), 2)
        w.finish()
        assertTrue(file.exists())
        assertFalse(part.exists())
    }

    /** A part a process that died left is made an MP4 while this process records another take. */
    @Test fun recoveryMakesADeadProcessesPartAnMp4() {
        val leftKey = "app:/data/takes/left.m4a"
        val left = File(dir, "left.m4a")
        val dead = writer("left.m4a")
        dead.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
        dead.close()
        // The process that wrote it is gone: the ledger names another owner.
        app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE).edit().putString(leftKey, "gone").commit()
        val live = writer("live.m4a")
        live.write(ByteBuffer.wrap(byteArrayOf(3, 4)), 2)

        recoverParts(app, ::openParent) { lines += it }
        assertEquals(listOf("recording: recovered $leftKey"), lines)
        assertTrue(left.exists())
        assertFalse(File(dir, "left.m4a.part").exists())
        assertTrue(File(dir, "live.m4a.part").exists())
        live.finish()
    }

    /** Stopping before any AAC frame was emitted fails finish() and clears the ledger once the empty part is deleted. */
    @Test fun finishWithZeroFramesThrowsAndClearsLedger() {
        val key = "app:/data/takes/empty.m4a"
        val file = File(dir, "empty.m4a")
        val w = writer("empty.m4a")
        assertThrows(IOException::class.java) { w.finish() }
        assertFalse(file.exists())
        assertFalse(File(dir, "empty.m4a.part").exists())
        val owners = app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE).all
        assertFalse("empty part must not remain in ledger", key in owners)
    }

    /** A rename failure fails finish(), preserves the part and its ledger entry, and leaves recovery intact. */
    @Test fun finishWhenRenameFailsThrowsAndKeepsPartInLedger() {
        val key = "app:/data/takes/blocked.m4a"
        val file = File(dir, "blocked.m4a")
        val part = File(dir, "blocked.m4a.part")
        val w = writer("blocked.m4a")
        w.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
        // A directory at the destination is refused by descriptor-relative rename.
        assertTrue(file.mkdirs())
        File(file, "blocker").writeText("keep")
        assertThrows(IOException::class.java) { w.finish() }
        assertTrue("part must survive a failed rename", part.exists())
        assertFalse("temp mux file is cleaned up", File(dir, "blocked.m4a.mp4.tmp").exists())
        val prefs = app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE)
        assertTrue("ledger keeps the part for recovery", key in prefs.all)

        // Once the destination is clear and another process recovers, the saved part becomes an MP4.
        file.deleteRecursively()
        prefs.edit().putString(key, "gone").commit()
        recoverParts(app, ::openParent) { lines += it }
        assertEquals(listOf("recording: recovered $key"), lines)
        assertTrue(file.isFile)
        assertFalse(part.exists())
    }

    /** When writeSampleData or stop fails and MediaMuxer.release() throws IllegalStateException from its started
     * state, mux() still deletes `<file>.mp4.tmp` and propagates the original failure unmasked. */
    @Test fun muxFailureDeletesTempAndKeepsOriginalErrorWhenReleaseThrows() {
        for (failIn in listOf("write", "stop")) {
            val leaf = "fail-$failIn.m4a"
            val file = File(dir, leaf)
            val part = File(dir, "$leaf.part")
            val appDir = TestAppFiles.directory(dir.apply { mkdirs() })
            val w = writer(leaf, appDir)
            w.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
            w.close()
            var released = false
            val open: (ParcelFileDescriptor) -> SampleMuxer = { pfd ->
                FileOutputStream(pfd.fileDescriptor).write(byteArrayOf(0, 1))
                object : SampleMuxer {
                    override fun addTrack(format: MediaFormat) = 0
                    override fun start() {}
                    override fun writeSampleData(trackIndex: Int, byteBuf: ByteBuffer, bufferInfo: MediaCodec.BufferInfo) {
                        if (failIn == "write") throw IOException("write failed")
                    }
                    override fun stop() {
                        if (failIn == "stop") throw IllegalStateException("stop failed")
                    }
                    override fun release() {
                        released = true
                        throw IllegalStateException("muxer still started")
                    }
                }
            }
            if (failIn == "write") {
                val error = assertThrows(IOException::class.java) { mux(appDir, leaf, open) }
                assertEquals("write failed", error.message)
            } else {
                val error = assertThrows(IllegalStateException::class.java) { mux(appDir, leaf, open) }
                assertEquals("stop failed", error.message)
            }
            assertTrue("release was called for $failIn failure", released)
            assertFalse("temp mux file is deleted on $failIn failure", File(dir, "$leaf.mp4.tmp").exists())
            assertTrue("part is preserved on $failIn failure", part.exists())
            assertFalse("target MP4 is not created on $failIn failure", file.exists())
        }
    }

    /** A symlink planted at `<leaf>.mp4.tmp`, `<leaf>`, or `<leaf>.part` is never followed by mux(). */
    @Test fun muxRefusesSymlinkAtTmpTargetOrPart() {
        val outside = File(app.filesDir, "parts-victim").apply { deleteRecursively(); mkdirs() }
        val victim = File(outside, "victim.bin").apply { writeText("victim") }
        try {
            dir.mkdirs()
            val appDir = TestAppFiles.directory(dir)

            // 1. Symlink at `<leaf>.mp4.tmp`.
            val w1 = writer("tmp-link.m4a", appDir)
            w1.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
            w1.close()
            JFiles.createSymbolicLink(File(dir, "tmp-link.m4a.mp4.tmp").toPath(), victim.toPath())
            assertNull(mux(appDir, "tmp-link.m4a"))
            assertEquals("victim", victim.readText())
            assertFalse(File(dir, "tmp-link.m4a").exists())

            // 2. Symlink at `<leaf>`.
            val w2 = writer("dst-link.m4a", appDir)
            w2.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
            w2.close()
            JFiles.createSymbolicLink(File(dir, "dst-link.m4a").toPath(), victim.toPath())
            assertNull(mux(appDir, "dst-link.m4a"))
            assertEquals("victim", victim.readText())
            assertFalse(File(dir, "dst-link.m4a.mp4.tmp").exists())

            // 3. Symlink at `<leaf>.part`.
            val fakePart = File(outside, "fake.part").apply { writeBytes(File(dir, "tmp-link.m4a.part").readBytes()) }
            JFiles.createSymbolicLink(File(dir, "part-link.m4a.part").toPath(), fakePart.toPath())
            assertNull(mux(appDir, "part-link.m4a"))
            assertFalse(File(dir, "part-link.m4a").exists())
        } finally {
            outside.deleteRecursively()
        }
    }

    /** PartWriter holds its parent AppDirectory across finish(): swapping the parent path for a symlink mid-take
     * leaves all writes and the final MP4 pinned to the original directory inode, never touching the symlink target. */
    @Test fun partWriterStaysPinnedWhenParentIsSwappedForASymlink() {
        val moved = File(app.filesDir, "parts-moved").apply { deleteRecursively() }
        val victimDir = File(app.filesDir, "parts-victim-dir").apply { deleteRecursively(); mkdirs() }
        try {
            dir.mkdirs()
            val held = TestAppFiles.LocalDirectory(dir)
            val w = writer("pinned.m4a", held)
            w.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)

            // Move the original directory aside and plant a symlink at its old path.
            assertTrue(dir.renameTo(moved))
            held.trackMoved(moved)
            JFiles.createSymbolicLink(dir.toPath(), victimDir.toPath())

            w.write(ByteBuffer.wrap(byteArrayOf(3, 4)), 2)
            val size = w.finish()
            assertTrue(size > 0L)
            assertTrue("MP4 landed in the original directory inode", File(moved, "pinned.m4a").isFile)
            assertFalse(File(moved, "pinned.m4a.part").exists())
            assertTrue("nothing was written through the swapped parent symlink", victimDir.listFiles().orEmpty().isEmpty())
        } finally {
            moved.deleteRecursively()
            victimDir.deleteRecursively()
        }
    }

    /** Dead-process recovery walks from the app root and refuses a parent directory replaced by a symlink. */
    @Test fun recoveryRefusesSymlinkedParentDirectory() {
        val outside = File(app.filesDir, "parts-recover-outside").apply { deleteRecursively(); mkdirs() }
        try {
            dir.mkdirs()
            val w = writer("escaped.m4a")
            w.write(ByteBuffer.wrap(byteArrayOf(1, 2)), 2)
            w.close()
            File(dir, "escaped.m4a.part").copyTo(File(outside, "escaped.m4a.part"))
            dir.deleteRecursively()
            JFiles.createSymbolicLink(dir.toPath(), outside.toPath())
            app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE).edit()
                .putString("app:/data/takes/escaped.m4a", "gone").commit()

            recoverParts(app, ::openParent) { lines += it }
            assertEquals(emptyList<String>(), lines)
            assertFalse("must not mux inside symlinked parent", File(outside, "escaped.m4a").exists())
        } finally {
            outside.deleteRecursively()
        }
    }
}
