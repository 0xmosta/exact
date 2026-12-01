package exact.recording

import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import dev.exact.canvas.TestAppFiles
import java.io.File
import java.io.IOException
import java.nio.file.Files as JFiles
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers

/** A stop ends the take's file whatever the encoder holds: with every input buffer queued and none drained, the end
 * of the stream waits for the drain to free one, and the stop returns. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE)
class EncoderEndTest {
    @Test fun aPressExpiringWhileTheOutputOpensLeavesThePriorFile() {
        val directory = File(RuntimeEnvironment.getApplication().filesDir, "takes").apply { deleteRecursively(); mkdirs() }
        val file = File(directory, "previous.wav").apply { writeText("previous") }
        assertThrows(dev.exact.canvas.TrackError::class.java) {
            RecordingModule.Encoder(TestAppFiles.directory(directory), "previous.wav", "app:/data/takes/previous.wav", Form.WAV, 48000, 0.0, null) {
                throw dev.exact.canvas.TrackError("NotAllowedError")
            }
        }
        assertEquals("previous", file.readText())
        assertEquals(listOf(file), directory.listFiles()!!.toList())
        val encoder = RecordingModule.Encoder(TestAppFiles.directory(directory), "previous.wav", "app:/data/takes/previous.wav", Form.WAV, 48000, 0.0, null) {}
        encoder.write(shortArrayOf(12))
        val size = encoder.finish()
        assertEquals(46L, size)
        assertEquals(46L, file.length())
    }

    @Test fun aStopWithEveryInputBufferFullStillEndsTheStream() {
        val directory = File(RuntimeEnvironment.getApplication().filesDir, "takes").apply { deleteRecursively(); mkdirs() }
        val form = Form(MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4, MediaFormat.MIMETYPE_AUDIO_AAC, null)
        val encoder = RecordingModule.Encoder(TestAppFiles.directory(directory), "full.m4a", "app:/data/takes/full.m4a", form, 48000, 0.0, null)
        val codec = ReflectionHelpers.getField<MediaCodec>(encoder, "codec")
        var queued = 0
        while (true) {
            val index = codec.dequeueInputBuffer(0)
            if (index < 0) break
            codec.queueInputBuffer(index, 0, 2, queued * 1000L, 0)
            queued++
        }
        assertTrue("the case under test: no input buffer is free", queued > 0)

        var failure: Throwable? = null
        val stop = Thread { try { encoder.finish() } catch (e: Throwable) { failure = e } }.apply { isDaemon = true; start() }
        stop.join(10_000)
        assertFalse("the stop returned", stop.isAlive)
        assertNull(failure)
    }

    /** Neither WAV nor MediaMuxer encoders follow a symlink planted at the output leaf. */
    @Test fun wavAndMuxerRefuseSymlinkTarget() {
        val directory = File(RuntimeEnvironment.getApplication().filesDir, "takes-link").apply { deleteRecursively(); mkdirs() }
        val victim = File(RuntimeEnvironment.getApplication().filesDir, "takes-victim.bin").apply { writeText("victim") }
        try {
            JFiles.createSymbolicLink(File(directory, "linked.wav").toPath(), victim.toPath())
            JFiles.createSymbolicLink(File(directory, "linked.m4a").toPath(), victim.toPath())

            assertThrows(IOException::class.java) {
                RecordingModule.Encoder(TestAppFiles.directory(directory), "linked.wav", "app:/data/takes/linked.wav", Form.WAV, 48000, 0.0, null)
            }
            val aac = Form(MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4, MediaFormat.MIMETYPE_AUDIO_AAC, null)
            assertThrows(IOException::class.java) {
                RecordingModule.Encoder(TestAppFiles.directory(directory), "linked.m4a", "app:/data/takes/linked.m4a", aac, 48000, 0.0, null)
            }
            assertEquals("victim", victim.readText())
        } finally {
            directory.deleteRecursively()
            victim.delete()
        }
    }

    /** WAV writes and final header rewrite operate over the held file descriptor, unaffected if the parent path is
     * replaced by a symlink mid-take. */
    @Test fun wavEncoderStaysPinnedAfterParentSwappedForSymlink() {
        val directory = File(RuntimeEnvironment.getApplication().filesDir, "takes-wav").apply { deleteRecursively(); mkdirs() }
        val moved = File(RuntimeEnvironment.getApplication().filesDir, "takes-wav-moved").apply { deleteRecursively() }
        val victimDir = File(RuntimeEnvironment.getApplication().filesDir, "takes-wav-victim").apply { deleteRecursively(); mkdirs() }
        try {
            val held = TestAppFiles.LocalDirectory(directory)
            val encoder = RecordingModule.Encoder(held, "pinned.wav", "app:/data/takes/pinned.wav", Form.WAV, 48000, 0.0, null)
            encoder.write(shortArrayOf(1, 2, 3))
            assertTrue(directory.renameTo(moved))
            held.trackMoved(moved)
            JFiles.createSymbolicLink(directory.toPath(), victimDir.toPath())
            val size = encoder.finish()
            assertEquals(50L, size)
            assertEquals(50L, File(moved, "pinned.wav").length())
            assertTrue(victimDir.listFiles().orEmpty().isEmpty())
        } finally {
            directory.deleteRecursively()
            moved.deleteRecursively()
            victimDir.deleteRecursively()
        }
    }
}
