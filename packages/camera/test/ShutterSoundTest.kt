package exact.camera

import android.graphics.Bitmap
import android.media.MediaActionSound
import android.os.Build
import android.os.ParcelFileDescriptor
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import dev.exact.canvas.Cause
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.Native
import dev.exact.canvas.TestAppFiles
import dev.exact.canvas.TrackConsumer
import dev.exact.canvas.TrackEntry
import dev.exact.canvas.TrackOwner
import dev.exact.canvas.VideoSource
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files as JFiles
import java.util.concurrent.Executor

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31, 32, 33], manifest = Config.NONE,
    shadows = [ShutterSoundTest.Host::class, ShutterSoundTest.Sound::class, ShutterSoundTest.Capture::class])
class ShutterSoundTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            lateinit var root: File
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun underAgent(name: String) = false
            @JvmStatic @Implementation fun appFile(path: String): String? =
                TestAppFiles.resolveChecked(root, path, createDirs = false)?.path
            @JvmStatic @Implementation fun openAppWrite(path: String, mode: Int): ParcelFileDescriptor? =
                TestAppFiles.openAppWrite(root, path, mode)
        }
    }

    @Implements(MediaActionSound::class)
    class Sound {
        companion object {
            var required = false
            var queries = 0
            val played = ArrayList<Int>()
            @JvmStatic @Implementation(minSdk = 33) fun mustPlayShutterSound(): Boolean {
                queries++
                return required
            }
        }
        @Implementation fun load(name: Int) {}
        @Implementation fun play(name: Int) { played += name }
    }

    /** Stops at CameraX's boundary: no device is opened, but the real takePhoto path must reach it. */
    @Implements(ImageCapture::class, isInAndroidSdk = false)
    class Capture {
        companion object {
            var shots = 0
            var lastOptions: ImageCapture.OutputFileOptions? = null
            var onTake: ((ImageCapture.OutputFileOptions, ImageCapture.OnImageSavedCallback) -> Unit)? = null
        }
        @Implementation fun takePicture(options: ImageCapture.OutputFileOptions, executor: Executor,
            callback: ImageCapture.OnImageSavedCallback) {
            shots++
            lastOptions = options
            onTake?.let { return it(options, callback) }
            callback.onError(ImageCaptureException(ImageCapture.ERROR_CAPTURE_FAILED, "test capture", null))
        }
    }

    private class Source : VideoSource {
        override val camera: Any? = null
        override fun add(useCase: Any) {}
        override fun attach(useCase: Any) = true
        override fun remove(useCase: Any) {}
        override fun <T : Any> shared(key: String, make: () -> T): T = make()
        override fun apply(constraints: JSONObject) {}
    }

    @Before fun reset() {
        Host.root = File(RuntimeEnvironment.getApplication().cacheDir, "shutter-app").apply {
            deleteRecursively(); mkdirs()
        }
        Sound.required = false
        Sound.queries = 0
        Sound.played.clear()
        Capture.shots = 0
        Capture.lastOptions = null
        Capture.onTake = null
    }

    @After fun leave() {
        ExtensionContext(RuntimeEnvironment.getApplication(), "camera").tracks.remove("video")
        Host.root.deleteRecursively()
    }

    private fun setupTrack(context: ExtensionContext, onLease: (Int) -> Unit = {}) {
        var leases = 0
        val owner = object : TrackOwner {
            override fun subscribe(id: String, consumer: TrackConsumer, start: Boolean, cause: Cause): () -> Unit {
                leases++; onLease(leases)
                return { leases--; onLease(leases) }
            }
        }
        context.tracks.add(TrackEntry("video", "video", owner = owner).apply {
            state = { JSONObject().put("readyState", "live").put("enabled", true).put("muted", false) }
            video = { Source() }
        })
    }

    private fun take(shutterSound: Boolean? = null) {
        val context = ExtensionContext(RuntimeEnvironment.getApplication(), "camera")
        var leases = 0
        setupTrack(context) { leases = it }
        val args = JSONObject().put("track", "video")
        shutterSound?.let { args.put("android", JSONObject().put("shutterSound", it)) }
        var answer: JSONObject? = null
        CameraModule(context).later("takePhoto", args, null, Cause("app")) { answer = it }
        assertEquals(1, Capture.shots)
        assertEquals("UnknownError", answer?.optString("error"))
        assertEquals(0, leases)
    }

    @Test fun suppressionNeedsThePlatformsPermission() {
        take(false)
        assertEquals(if (Build.VERSION.SDK_INT < 33) listOf(MediaActionSound.SHUTTER_CLICK) else emptyList<Int>(), Sound.played)
        assertEquals(if (Build.VERSION.SDK_INT < 33) 0 else 1, Sound.queries)
    }

    @Test fun aRegionalRequirementKeepsTheSound() {
        Sound.required = true
        take(false)
        assertEquals(listOf(MediaActionSound.SHUTTER_CLICK), Sound.played)
        assertEquals(if (Build.VERSION.SDK_INT < 33) 0 else 1, Sound.queries)
    }

    @Test fun theDefaultAndAnExplicitSoundNeedNoMandateQuery() {
        take()
        assertEquals(listOf(MediaActionSound.SHUTTER_CLICK), Sound.played)
        assertEquals(0, Sound.queries)
        Capture.shots = 0
        take(true)
        assertEquals(listOf(MediaActionSound.SHUTTER_CLICK, MediaActionSound.SHUTTER_CLICK), Sound.played)
        assertEquals(0, Sound.queries)
    }

    /** CameraX receives a pre-opened OutputStream (never a File path), and metadata is read back from that held
     * descriptor even if the path is swapped for a symbolic link before onImageSaved runs. */
    @Test fun takePhotoHandsCameraXAnOutputStreamAndInspectsTheHeldDescriptor() {
        val context = ExtensionContext(RuntimeEnvironment.getApplication(), "camera")
        setupTrack(context)
        val outside = File(RuntimeEnvironment.getApplication().cacheDir, "outside-photo.jpg").apply { writeText("victim") }
        val jpeg = ByteArrayOutputStream().also {
            Bitmap.createBitmap(40, 30, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it)
        }.toByteArray()
        Capture.onTake = { options, callback ->
            assertNull("CameraX must receive an OutputStream, not a File path", options.file)
            val stream = requireNotNull(options.outputStream)
            stream.write(jpeg)
            stream.close()
            // Swap the path on disk for a symlink to an outside file before CameraX finishes saving.
            val written = File(Host.root, "tmp/camera/shot.jpg")
            assertTrue(written.delete())
            JFiles.createSymbolicLink(written.toPath(), outside.toPath())
            val results = org.robolectric.util.ReflectionHelpers.callConstructor(
                ImageCapture.OutputFileResults::class.java,
                org.robolectric.util.ReflectionHelpers.ClassParameter.from(android.net.Uri::class.java, null),
            )
            callback.onImageSaved(results)
        }
        try {
            var answer: JSONObject? = null
            CameraModule(context).later("takePhoto", JSONObject().put("track", "video").put("path", "app:/tmp/camera/shot.jpg"),
                null, Cause("app")) { answer = it }
            val result = requireNotNull(answer)
            assertEquals("app:/tmp/camera/shot.jpg", result.getString("path"))
            assertEquals("image/jpeg", result.getString("type"))
            assertEquals(jpeg.size.toLong(), result.getLong("size"))
            assertEquals(40, result.getInt("width"))
            assertEquals(30, result.getInt("height"))
            assertEquals("victim", outside.readText())
        } finally {
            outside.delete()
        }
    }

    /** A symlink planted at the photo target or at a parent directory is refused before playing the shutter sound or
     * calling CameraX. */
    @Test fun takePhotoRefusesSymlinkTargetOrParentBeforeShutter() {
        val context = ExtensionContext(RuntimeEnvironment.getApplication(), "camera")
        setupTrack(context)
        val outsideDir = File(RuntimeEnvironment.getApplication().cacheDir, "outside-camera-dir").apply { deleteRecursively(); mkdirs() }
        val outsideFile = File(outsideDir, "victim.jpg").apply { writeText("victim") }
        try {
            val cameraDir = File(Host.root, "tmp/camera").apply { mkdirs() }
            JFiles.createSymbolicLink(File(cameraDir, "linked.jpg").toPath(), outsideFile.toPath())
            JFiles.createSymbolicLink(File(Host.root, "tmp/escape").toPath(), outsideDir.toPath())

            for (badPath in listOf("app:/tmp/camera/linked.jpg", "app:/tmp/escape/shot.jpg")) {
                var answer: JSONObject? = null
                CameraModule(context).later("takePhoto", JSONObject().put("track", "video").put("path", badPath),
                    null, Cause("app")) { answer = it }
                assertEquals("UnknownError", answer?.optString("error"))
            }
            assertEquals(0, Capture.shots)
            assertTrue(Sound.played.isEmpty())
            assertEquals("victim", outsideFile.readText())
            assertFalse(File(outsideDir, "shot.jpg").exists())
        } finally {
            outsideDir.deleteRecursively()
        }
    }
}
