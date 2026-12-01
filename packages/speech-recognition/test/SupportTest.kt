package exact.speechrecognition

import android.os.Looper
import android.speech.RecognitionSupport
import android.speech.SpeechRecognizer
import dev.exact.canvas.AppDirectory
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Native
import dev.exact.canvas.TestAppFiles
import java.io.File
import java.nio.file.Files as JFiles
import java.util.concurrent.ExecutorService
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadow.api.Shadow
import org.robolectric.shadows.ShadowSpeechRecognizer
import org.robolectric.util.ReflectionHelpers
import org.robolectric.util.ReflectionHelpers.ClassParameter

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33], manifest = Config.NONE, shadows = [SupportTest.Host::class])
class SupportTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            lateinit var root: File
            var lastOpenedDir: TestAppFiles.LocalDirectory? = null
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = false
            @JvmStatic @Implementation fun now() = 0.0
            @JvmStatic @Implementation fun changed(topic: String) {}
            @JvmStatic @Implementation fun appFile(path: String): String? =
                TestAppFiles.resolveChecked(root, path, createDirs = false)?.path
            @JvmStatic @Implementation fun openAppDir(path: String, create: Boolean, replace: Boolean): AppDirectory? =
                TestAppFiles.openAppDir(root, path, create, replace)?.also {
                    lastOpenedDir = it as? TestAppFiles.LocalDirectory
                }
        }
    }

    @Before fun setUp() {
        Host.root = File(RuntimeEnvironment.getApplication().cacheDir, "speech-app").apply { deleteRecursively(); mkdirs() }
        Host.lastOpenedDir = null
    }

    @After fun tearDown() {
        Host.root.deleteRecursively()
    }

    private fun threads() = Thread.getAllStackTraces().keys.filter { it.isAlive }.toSet()

    /** Each availability check is answered on main, and none leaves a thread behind. */
    @Test fun aSupportCheckLeavesNoThread() {
        val module = SpeechRecognitionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "speech-recognition"))
        val before = threads()
        var answered = 0
        repeat(3) {
            ReflectionHelpers.callInstanceMethod<Unit>(module, "support",
                ClassParameter.from(JSONObject::class.java, JSONObject()),
                ClassParameter.from(Function1::class.java, { s: RecognitionSupport? -> if (s != null) answered++ }))
            Shadow.extract<ShadowSpeechRecognizer>(ShadowSpeechRecognizer.getLatestSpeechRecognizer())
                .triggerSupportResult(RecognitionSupport.Builder().build())
            shadowOf(Looper.getMainLooper()).idle()
        }
        assertEquals(3, answered)
        assertEquals("threads left behind", emptySet<Thread>(), threads() - before)
    }

    /** A running recognition's transcript stays pinned to the AppDirectory opened in prepareTranscript(): swapping
     * the transcript directory path for a symlink mid-recognition redirects no writes into the symlink target. */
    @Test fun transcriptWritesStayPinnedWhenDirectoryIsSwappedForASymlink() {
        val module = SpeechRecognitionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "speech-recognition"))
        val r = Recognition(module, "rec-1", "microphone", JSONObject(), false)
        r.transcript = "app:/tmp/transcript"
        val transcriptPath = File(Host.root, "tmp/transcript").apply { mkdirs() }
        File(transcriptPath, "stale.jsonl").writeText("stale")

        r.prepareTranscript()
        val writer = ReflectionHelpers.getField<ExecutorService>(r, "writer")
        writer.submit {}.get(5, TimeUnit.SECONDS)
        val held = requireNotNull(Host.lastOpenedDir)
        assertFalse("prepareTranscript emptied stale files", File(transcriptPath, "stale.jsonl").exists())

        val moved = File(RuntimeEnvironment.getApplication().cacheDir, "speech-moved").apply { deleteRecursively() }
        val victim = File(RuntimeEnvironment.getApplication().cacheDir, "speech-victim").apply { deleteRecursively(); mkdirs() }
        try {
            // Move the original transcript directory aside and plant a symlink at its old path.
            assertTrue(transcriptPath.renameTo(moved))
            held.trackMoved(moved)
            JFiles.createSymbolicLink(transcriptPath.toPath(), victim.toPath())

            r.final(listOf("hello world" to 0.9), 0.0, 500.0)
            r.finish(null)
            assertTrue(writer.awaitTermination(5, TimeUnit.SECONDS))
            shadowOf(Looper.getMainLooper()).idle()

            val jsonl = File(moved, "00000.jsonl")
            assertTrue("final result landed in original transcript inode", jsonl.isFile)
            assertTrue(jsonl.readText().contains("hello world"))
            assertTrue("nothing was written through the swapped symlink", victim.listFiles().orEmpty().isEmpty())
        } finally {
            moved.deleteRecursively()
            victim.deleteRecursively()
        }
    }

    /** Replacing a transcript directory refuses an existing symlink without deleting or writing through it. */
    @Test fun transcriptPrepareRefusesExistingSymlink() {
        val module = SpeechRecognitionModule(ExtensionContext(RuntimeEnvironment.getApplication(), "speech-recognition"))
        val victim = File(RuntimeEnvironment.getApplication().cacheDir, "speech-victim-2").apply { deleteRecursively(); mkdirs() }
        val keep = File(victim, "keep.txt").apply { writeText("keep") }
        try {
            File(Host.root, "tmp").mkdirs()
            JFiles.createSymbolicLink(File(Host.root, "tmp/linked-transcript").toPath(), victim.toPath())
            val r = Recognition(module, "rec-2", "microphone", JSONObject(), false)
            r.transcript = "app:/tmp/linked-transcript"
            r.prepareTranscript()
            r.final(listOf("ignored" to 0.9), 0.0, 500.0)
            r.finish(null)
            val writer = ReflectionHelpers.getField<ExecutorService>(r, "writer")
            assertTrue(writer.awaitTermination(5, TimeUnit.SECONDS))
            shadowOf(Looper.getMainLooper()).idle()

            assertNull(Host.lastOpenedDir)
            assertEquals("keep", keep.readText())
            assertFalse(File(victim, "00000.jsonl").exists())
        } finally {
            victim.deleteRecursively()
        }
    }
}
