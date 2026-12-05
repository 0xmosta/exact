package dev.exact.canvas

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import android.view.View
import android.widget.FrameLayout
import androidx.window.WindowSdkExtensions
import androidx.window.WindowSdkExtensionsDecorator
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker
import androidx.window.layout.WindowInfoTrackerDecorator
import androidx.window.layout.WindowLayoutInfo
import kotlinx.coroutines.flow.MutableSharedFlow
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowChoreographer
import org.robolectric.util.ReflectionHelpers
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [HeadlessLaunchTest.Host::class, HeadlessLaunchTest.Environment::class])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class HeadlessLaunchTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            /** What the host was told of its boot, its locations and its frames, in order. */
            val told = CopyOnWriteArrayList<String>()
            val windowFolds = CopyOnWriteArrayList<List<Int>>()
            var windowGeometry = emptyList<Int>()
            val environment = HashMap<String, String>()
            val widgetEvents = CopyOnWriteArrayList<String>()
            @JvmStatic @Implementation fun environment(bytes: ByteArray) {
                String(bytes, Charsets.UTF_8).split('\u0000').filter { '=' in it }.forEach {
                    environment[it.substringBefore('=')] = it.substringAfter('=')
                }
                turns += "environment"
                widgetEvents += "environment"
            }
            @JvmStatic @Implementation fun setWidgetStateDir(dir: String) {
                widgetEvents += "setWidgetStateDir"
            }
            var storeDrainResult: () -> Boolean = { true }
            @JvmStatic @Implementation fun storeDrain(ms: Int): Boolean {
                widgetEvents += "storeDrain"
                return storeDrainResult()
            }
            /** The host's boot, what it was told of the page, its turns with no reader and its data module's
             * activation, in the order its thread made them. */
            val turns = CopyOnWriteArrayList<String>()
            var pageHidden = false
            var bootResult = true
            var bootEntered: CountDownLatch? = null
            var releaseBoot: CountDownLatch? = null
            var paint: IntArray? = null
            var chrome: IntArray? = null

            fun rectangle(color: Int, top: Float = 8f): IntArray =
                intArrayOf(2, color, 8f.toBits(), top.toBits(), 16f.toBits(), 8f.toBits()) + IntArray(8)

            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun start(width: Int, height: Int, scale: Float, dir: String, store: String, live: Boolean): Boolean {
                told += "start"
                turns += "start"
                bootEntered?.countDown()
                releaseBoot?.let { check(it.await(5, TimeUnit.SECONDS)) { "boot was not released" } }
                return bootResult
            }
            @JvmStatic @Implementation fun hidden(hidden: Boolean, eligible: Boolean) {
                pageHidden = hidden
                turns += "hidden $hidden $eligible"
            }
            @JvmStatic @Implementation fun agent(line: ByteArray): ByteArray {
                val prefer = JSONObject(String(line, Charsets.UTF_8))
                pageHidden = prefer.getJSONObject("page").getString("visibility-state") == "hidden"
                return "{}".toByteArray()
            }
            @JvmStatic @Implementation fun launch(href: String) { told += "launch $href" }
            @JvmStatic @Implementation fun launchShare(request: String) { told += "launchShare $request" }
            @JvmStatic @Implementation fun open(href: String) { told += "open $href" }
            @JvmStatic @Implementation fun share(request: String) { told += "share $request" }
            @JvmStatic @Implementation fun window(width: Int, height: Int, scale: Float, insets: IntArray) {
                windowFolds += insets.drop(16)
                windowGeometry = listOf(width, height, insets[0])
                if (insets[0] == 16) {
                    // The software canvas uses the stream's coordinates inside the root's clip.
                    paint = rectangle(Color.BLUE, top = 24f)
                    chrome = intArrayOf(0, 16, width, height - 16, Color.TRANSPARENT, 0)
                }
            }
            @JvmStatic @Implementation fun frame(vsync: Boolean): IntArray? {
                told += "frame"
                return paint.also { paint = null }
            }
            @JvmStatic @Implementation fun pendingPictures(): IntArray? = null
            @JvmStatic @Implementation fun chrome(): IntArray? = chrome.also { chrome = null }
            @JvmStatic @Implementation fun drew(): Boolean { turns += "drew"; return false }
            @JvmStatic @Implementation fun dataActive(unshown: Boolean): Int { turns += "dataActive $unshown"; return 1 }
            @JvmStatic @Implementation fun fds() = IntArray(0)
            var backTargets = intArrayOf(1, 1, 1)
                set(value) { field = value; if (subscribed) Native.requestBack(value) }
            private var subscribed = false
            @JvmStatic @Implementation fun hostedBack(on: Boolean): Boolean {
                subscribed = on
                if (on) Native.requestBack(backTargets)
                return true
            }
            var beforeBack: (() -> Unit)? = null
            @JvmStatic @Implementation fun back(kind: Int, id: Int): Int {
                beforeBack?.also { beforeBack = null }?.invoke()
                turns += "back $kind $id"
                return if (kind == 0 || kind == backTargets[1]) 1 else -1
            }
            @JvmStatic @Implementation fun backProgress(kind: Int, id: Int, phase: Int, progress: Float, edge: Int): Boolean {
                turns += "preview $kind $id $phase"
                return true
            }
            @JvmStatic @Implementation fun background(applying: Boolean): Double { turns += "background"; return -1.0 }
            @JvmStatic @Implementation fun nextDue() = -1.0
        }
    }

    @Implements(android.system.Os::class)
    class Environment {
        companion object {
            val values = HashMap<String, String?>()
            @JvmStatic @Implementation fun environ(): Array<String> = values.map { "${it.key}=${it.value}" }.toTypedArray()
            @JvmStatic @Implementation fun setenv(name: String, value: String?, overwrite: Boolean) {
                if (overwrite || name !in values) values[name] = value
            }
        }
    }

    // Robolectric's manifest-free Activity has no display context until its window is attached.
    class Reader : ExactActivity() {
        override fun getDisplay(): android.view.Display =
            getSystemService(android.hardware.display.DisplayManager::class.java).getDisplay(0)
    }

    private val main = shadowOf(Looper.getMainLooper())
    private val made = ArrayList<org.robolectric.android.controller.ActivityController<Reader>>()
    private var savedTimeZone: java.util.TimeZone? = null

    @Before fun setup() {
        savedTimeZone = java.util.TimeZone.getDefault()
        Host.told.clear(); Host.turns.clear(); Host.windowFolds.clear(); Host.environment.clear(); Host.widgetEvents.clear(); Host.storeDrainResult = { true }; Environment.values.clear()
        WidgetNotify.resetForTests()
        Host.pageHidden = false; Host.bootResult = true; Host.bootEntered = null; Host.releaseBoot = null
        Host.paint = null; Host.chrome = null
        Exact.owner = null; Exact.reader = null; Exact.live = false; Exact.unshown = false
        ReflectionHelpers.setStaticField(Exact::class.java, "pageHidden", null)
    }

    @After fun finish() {
        made.forEach { it.pause().stop().destroy() }
        Exact.owner?.let { owner ->
            val thread = Owner::class.java.getDeclaredField("thread").apply { isAccessible = true }.get(owner) as LooperThread
            thread.quitSafely(); thread.join(5000)
        }
        Exact.owner = null; Exact.reader = null; Exact.live = false; Exact.unshown = false
        ReflectionHelpers.setStaticField(Exact::class.java, "pageHidden", null)
        savedTimeZone?.let { java.util.TimeZone.setDefault(it) }
    }

    /** The host's thread has done what it was asked so far, and the main thread what that posted. */
    private fun settle() = repeat(3) { main.idle(); Exact.owner?.ask { }; main.idle() }

    /** A process a platform callback started: its host boots with no activity, and its session is ready. */
    private fun headless() {
        var ready: Boolean? = null
        Headless.session(RuntimeEnvironment.getApplication()) { ready = it }
        settle()
        assertEquals(true, ready)
        assertEquals(listOf("start"), Host.told)
        assertNull(Environment.values["EXACT_LAUNCH_URL"])
    }

    private fun start(intent: Intent): org.robolectric.android.controller.ActivityController<Reader> {
        // warmlaunch=0: the GPU warm-up draws through Robolectric's graphics, which run the test JVM out of heap.
        val controller = Robolectric.buildActivity(Reader::class.java, intent.putExtra("splashfade", "1").putExtra("warmlaunch", "0"))
        made += controller
        return controller.create().start().resume()
    }

    private fun activity(intent: Intent) {
        start(intent)
        settle()
    }

    private fun visibilityReports() = Host.turns.filter { it.startsWith("hidden ") }

    @Test fun layoutUsesTheRootSizeWhenMetricsStillDescribeAnotherSize() {
        val controller = start(Intent(Intent.ACTION_MAIN))
        val root = ReflectionHelpers.getField<Root>(controller.get(), "root")
        root.layout(0, 0, 357, 113)
        Exact.owner?.ask { }
        assertEquals(listOf(357, 113), Host.windowGeometry.take(2))
    }

    @Test @Config(sdk = [29]) fun theFirstReaderKeepsDispatchedInsetsThroughAnUnattachedLayout() {
        val intent = Intent(Intent.ACTION_MAIN).putExtra("warmlaunch", "0")
        val controller = Robolectric.buildActivity(Reader::class.java, intent).create()
        val root = ReflectionHelpers.getField<Root>(controller.get(), "root")
        try {
            root.dispatchApplyWindowInsets(android.view.WindowInsets.Builder()
                .setSystemWindowInsets(android.graphics.Insets.of(0, 17, 0, 0)).build())
            root.layout(0, 0, 200, 300)
            Exact.owner?.ask { }
            assertEquals(listOf(200, 300, 17), Host.windowGeometry)
        } finally { made += controller.start().resume() }
    }

    @Test fun aStreamOnlyFoldSurvivesPauseAndTracksTheWindowWhileStopped() = resumeFold(5)
    @Test fun resumeReadsTheCurrentFoldEvenWithoutAFlowEmission() = resumeFold(9)

    private fun resumeFold(extension: Int) {
        val empty = WindowLayoutInfo(emptyList())
        var current = empty
        val events = MutableSharedFlow<WindowLayoutInfo>(extraBufferCapacity = 1)
        WindowSdkExtensions.overrideDecorator(object : WindowSdkExtensionsDecorator {
            override fun decorate(windowSdkExtensions: WindowSdkExtensions) = object : WindowSdkExtensions() {
                override val extensionVersion = extension
            }
        })
        WindowInfoTracker.overrideDecorator(object : WindowInfoTrackerDecorator {
            override fun decorate(tracker: WindowInfoTracker) = object : WindowInfoTracker by tracker {
                override fun windowLayoutInfo(activity: Activity) = events
                override fun getCurrentWindowLayoutInfo(context: android.content.Context) = current
            }
        })
        try {
            val app = RuntimeEnvironment.getApplication()
            shadowOf(app.packageManager).setSystemFeature(android.content.pm.PackageManager.FEATURE_SENSOR_HINGE_ANGLE, true)
            val controller = start(Intent(Intent.ACTION_MAIN))
            settle()
            val bounds = controller.get().windowManager.currentWindowMetrics.bounds
            val x = bounds.width() / 2
            val book = WindowLayoutInfo(listOf(object : FoldingFeature {
                override val bounds = Rect(x, 0, x, bounds.height())
                override val orientation = FoldingFeature.Orientation.VERTICAL
                override val state = FoldingFeature.State.HALF_OPENED
                override val isSeparating = true
                override val occlusionType = FoldingFeature.OcclusionType.NONE
            }))
            current = book
            assertTrue(events.tryEmit(book))
            settle()
            assertEquals(listOf(2, 1, x, x), Host.windowFolds.last())
            controller.pause()
            if (extension >= 9) current = empty
            controller.resume()
            settle()
            assertEquals(if (extension >= 9) listOf(1, 0, 0, 0) else listOf(2, 1, x, x), Host.windowFolds.last())
            controller.pause().stop()
            val before = Host.windowFolds.size
            current = if (extension >= 9) book else empty
            if (extension < 9) assertTrue(events.tryEmit(current))
            settle()
            assertEquals(before, Host.windowFolds.size)
            controller.restart().resume()
            settle()
            assertEquals(if (extension >= 9) listOf(2, 1, x, x) else listOf(1, 0, 0, 0), Host.windowFolds.last())
        } finally {
            WindowInfoTracker.reset()
            WindowSdkExtensions.reset()
        }
    }

    @Test fun aColdActivitySendsNoVisibilityNotification() {
        activity(Intent(Intent.ACTION_MAIN))
        assertEquals(emptyList<String>(), visibilityReports())
    }

    @Test fun anActivityMakesAHeadlessHostVisible() {
        headless()
        activity(Intent(Intent.ACTION_MAIN))
        assertEquals(listOf("hidden true false", "hidden false true"), visibilityReports())
    }

    @Test fun aReplacementActivityMakesThePageVisibleAfterAnAgentHidIt() {
        activity(Intent(Intent.ACTION_MAIN))
        val owner = checkNotNull(Exact.owner)
        owner.sync { Native.agent("""{"op":"prefer","page":{"visibility-state":"hidden"}}""".toByteArray()) }
        assertTrue(owner.ask { Host.pageHidden })

        activity(Intent(Intent.ACTION_MAIN))

        assertEquals(listOf("hidden false true"), visibilityReports())
        assertFalse(owner.ask { Host.pageHidden })
    }

    @Test fun aColdCompletionStillBelongsToItsReaderAfterRestart() {
        val controller = start(Intent(Intent.ACTION_MAIN))
        val owner = checkNotNull(Exact.owner)
        fun reader() = ReflectionHelpers.getField<ExactView>(controller.get(), "view")
        fun started(view: ExactView) = ReflectionHelpers.getField<Boolean>(view, "started")
        val cold = reader()
        assertTrue(cold.booting)
        withMainSyncBarrier {
            controller.pause().stop().restart().resume()
            val resumed = reader()
            assertTrue(cold !== resumed)
            assertFalse("restart does not hold drawing", resumed.booting)
            owner.ask { }
            main.idle()
            assertTrue("the asynchronous completion reaches the cold reader", started(cold))
            assertFalse("the restarted reader waits for its own completion", started(resumed))
        }
        assertTrue(started(reader()))
    }

    @Test fun chromeAfterTheFirstDrawStaysInOrderEvenWhenBootSentNone() {
        val controller = start(Intent(Intent.ACTION_MAIN).putExtra("warm", "0"))
        settle()
        val view = ReflectionHelpers.getField<ExactView>(controller.get(), "view")
        val bitmap = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
        try {
            view.layout(0, 0, 64, 64)
            view.draw(Canvas(bitmap))
            main.idle()
            assertTrue("the reader drew", "drew" in Host.turns)
            val owner = checkNotNull(Exact.owner)
            withMainSyncBarrier {
                owner.sync { Host.chrome = intArrayOf(0, 4, 64, 60, Color.TRANSPARENT, 0) }
                main.idle()
                assertEquals("later chrome waits for the traversal", 0,
                    (view.layoutParams as FrameLayout.LayoutParams).topMargin)
            }
            assertEquals(4, (view.layoutParams as FrameLayout.LayoutParams).topMargin)
        } finally {
            Exact.owner?.ask { Host.chrome = null }
            bitmap.recycle()
        }
    }

    @Test fun theWindowWaitsForASuccessfulBoot() = drawsAfterBoot(ok = true)

    @Test fun aBootInsetCorrectionIsAppliedOnTheFirstDraw() = drawsAfterBoot(ok = true, insetCorrection = true)

    @Test @Config(sdk = [29]) fun anInsetLearnedDuringLayoutIsAppliedBeforeTheFirstDraw() =
        drawsAfterBoot(ok = true, insetCorrection = true, insetDuringLayout = true)

    @Test fun theWindowDrawsAfterAFailedBoot() = drawsAfterBoot(ok = false)

    private fun drawsAfterBoot(ok: Boolean, insetCorrection: Boolean = false, insetDuringLayout: Boolean = false) {
        val entered = CountDownLatch(1)
        val release = CountDownLatch(1)
        Host.bootEntered = entered
        Host.releaseBoot = release
        Host.bootResult = ok
        if (ok) Host.paint = Host.rectangle(Color.RED)
        if (insetCorrection) Host.chrome = intArrayOf(0, 0, 64, 64, Color.TRANSPARENT, 0)
        val controller = Robolectric.buildActivity(Activity::class.java).setup()
        val bitmap = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
        val wasPaused = ShadowChoreographer.isPaused()
        ShadowChoreographer.setPaused(true)
        try {
            val activity = controller.get()
            activity.intent.putExtra("warm", "0")
            val owner = Owner(false, false, 0) { "0" }.also { Exact.owner = it }
            val view = ExactView(activity, false) {}.apply { this.owner = owner }
            fun tellInset() = owner.window(64, 64, 1f, IntArray(16).apply { this[0] = 16 })
            var reportInset = false
            val root = object : FrameLayout(activity) {
                override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
                    super.onLayout(changed, left, top, right, bottom)
                    if (reportInset) { reportInset = false; tellInset() }
                }
            }
            root.addView(view, FrameLayout.LayoutParams(64, 64))
            owner.chrome = { c ->
                view.layoutParams = FrameLayout.LayoutParams(c[2], c[3]).apply { topMargin = c[1] }
            }
            owner.window(64, 64, 1f, IntArray(16))
            view.booting = owner.boot(64, 64, 1f, "", "", false, done = view::ownerStarted)
            assertTrue("native startup entered", entered.await(5, TimeUnit.SECONDS))
            activity.setContentView(root)
            assertTrue(view.isAttachedToWindow)
            fun traverse(): Boolean {
                val size = View.MeasureSpec.makeMeasureSpec(64, View.MeasureSpec.EXACTLY)
                root.measure(size, size)
                root.layout(0, 0, 64, 64)
                if (root.viewTreeObserver.dispatchOnPreDraw()) return false
                root.draw(Canvas(bitmap))
                return true
            }
            assertFalse("the window waits for the owner", traverse())

            withMainSyncBarrier {
                if (insetCorrection && !insetDuringLayout) tellInset()
                release.countDown()
                owner.ask { }
                main.idle()
                if (insetDuringLayout) {
                    assertFalse("boot completed before layout", view.booting)
                    reportInset = true
                    assertFalse("layout learned a new inset, so the window waits for its chrome", traverse())
                    assertFalse("layout told the owner about the inset", reportInset)
                    owner.ask { }
                    main.idle()
                }
                assertTrue("boot completion lets the window draw through the barrier", traverse())
                assertEquals("the first frame uses the current page margin", if (insetCorrection) 16 else 0, view.top)
                val color = if (insetCorrection) Color.BLUE else if (ok) Color.RED else Color.TRANSPARENT
                assertEquals("the first frame replays the owner's paint", color, bitmap.getPixel(12, view.top + 12))
                assertEquals(Color.TRANSPARENT, bitmap.getPixel(12, view.top + 20))
            }
            assertEquals("the host draws content only after a successful boot", ok, "drew" in Host.turns)
        } finally {
            release.countDown()
            Exact.owner?.ask { Host.paint = null; Host.chrome = null }
            controller.pause().stop().destroy()
            ShadowChoreographer.setPaused(wasPaused)
            bitmap.recycle()
        }
    }

    /** What the host was told once the activity's reader adopted it ([Native.start] again), up to its first frame. */
    private fun beforeTheFirstFrame(): List<String> {
        assertEquals(listOf("start", "start"), Host.told.take(2))
        return Host.told.drop(2).takeWhile { it != "frame" }
    }

    @Test fun theNativeEnvironmentIsTransferredBeforeAHeadlessBoot() {
        headless()
        assertEquals(Environment.values["XDG_CACHE_HOME"], Host.environment["XDG_CACHE_HOME"])
        assertEquals(Environment.values["TMPDIR"], Host.environment["TMPDIR"])
        assertTrue(Host.turns.indexOf("environment") in 0 until Host.turns.indexOf("start"))
    }

    @Test fun aLoopSelectionBelongsToOneInstallAndDrivesCanOverrideIt() {
        val app = RuntimeEnvironment.getApplication()
        val saved = "http://127.0.0.1:8765/"
        val other = "http://127.0.0.1:9123/"
        val select = Intent().setClassName(app, "dev.exact.app.DevLoop").putExtra("x_dev_plan", saved)
        assertEquals(saved, DevLoop.atLaunch(app, select))
        assertEquals(saved, DevLoop.atLaunch(app, null))
        assertEquals(saved, DevLoop.atLaunch(app, Intent(Intent.ACTION_MAIN)))
        assertEquals(other, DevLoop.atLaunch(app, Intent().putExtra("x_dev_plan", other)))
        assertNull(DevLoop.atLaunch(app, Intent().putExtra("x_agent", "1")))
        assertNull(DevLoop.atLaunch(app, Intent().putExtra("x_plan", "/fixture")))
        assertEquals(saved, DevLoop.atLaunch(app, Intent().setClassName(app, "dev.exact.app.Notify")))
        val prefs = app.getSharedPreferences("exact.devLoop", android.content.Context.MODE_PRIVATE)
        prefs.edit().putLong("installed", -2).commit()
        assertNull(DevLoop.atLaunch(app, Intent(Intent.ACTION_MAIN)))
    }

    private fun development(on: Boolean) {
        val app = RuntimeEnvironment.getApplication()
        // With Android resources, ApplicationInfo is a copy; Setup reads the package manager's manifest metadata.
        val info = shadowOf(app.packageManager).getInternalMutablePackageInfo(app.packageName).applicationInfo!!
        info.metaData = Bundle().apply { putBoolean("dev.exact.development", on) }
    }

    @Test fun aDriverLaunchTransfersItsEnvironmentBeforeBoot() {
        development(true)
        val stored = """[["pace","\"2:15\""]]"""
        activity(Intent(Intent.ACTION_MAIN).putExtra("x_agent", "1")
            .putExtra("x_agent_storage", "a=b é").putExtra("x_agent_stored", stored)
            .putExtra("x_agent_epoch", "1234"))
        assertEquals("1", Host.environment["EXACT_AGENT"])
        assertEquals("a=b é", Host.environment["EXACT_AGENT_STORAGE"])
        assertEquals(stored, Host.environment["EXACT_AGENT_STORED"])
        assertEquals("1234", Host.environment["EXACT_AGENT_EPOCH"])
        assertEquals("UTC", Host.environment["TZ"])
        assertEquals("UTC", java.util.TimeZone.getDefault().id)
        assertTrue(Host.turns.indexOf("environment") in 0 until Host.turns.indexOf("start"))
    }

    @Test fun aDriverLaunchAppliesExplicitAgentTimeZoneBeforeBoot() {
        development(true)
        activity(Intent(Intent.ACTION_MAIN).putExtra("x_agent", "1")
            .putExtra("x_agent_time_zone", "America/Los_Angeles"))
        assertEquals("America/Los_Angeles", Host.environment["EXACT_AGENT_TIME_ZONE"])
        assertEquals("America/Los_Angeles", Host.environment["TZ"])
        assertEquals("America/Los_Angeles", java.util.TimeZone.getDefault().id)
    }

    @Test fun aProductionLaunchDoesNotTransferDriverExtras() {
        development(false)
        activity(Intent(Intent.ACTION_MAIN).putExtra("x_agent", "1").putExtra("x_agent_storage", "private"))
        assertFalse(Host.environment.containsKey("EXACT_AGENT"))
        assertFalse(Host.environment.containsKey("EXACT_AGENT_STORAGE"))
        assertEquals(Environment.values["XDG_CACHE_HOME"], Host.environment["XDG_CACHE_HOME"])
    }

    @Test fun aHostBootedWithNoActivityIsHiddenBeforeItsFirstTurnAndItsDataModule() {
        headless()
        // What the thread asked before its host existed, no host heard.
        val booted = Host.turns.dropWhile { it != "start" }
        // A resource that reads the page as the module activates, or a task of the first turn, finds it hidden and
        // not eligible to execute.
        assertEquals(listOf("start", "hidden true false"), booted.take(2))
        assertEquals(setOf("background", "dataActive true"), booted.drop(2).toSet())
    }

    @Test fun theFirstActivitysUrlIsTheLaunchLocation() {
        headless()
        val url = "https://app.test/item/42"
        activity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        assertEquals("the URL is the launch location before a reader takes a frame", listOf("launch $url"), beforeTheFirstFrame())
        assertFalse(Host.told.any { it.startsWith("open ") })
        assertNull("the environment is read once, at the boot", Environment.values["EXACT_LAUNCH_URL"])
        // An activity made again is given its URL as the running app's.
        val next = "https://app.test/item/43"
        activity(Intent(Intent.ACTION_VIEW, Uri.parse(next)))
        assertEquals(listOf("launch $url", "open $next"), Host.told.filter { it.startsWith("launch") || it.startsWith("open") })
    }

    private fun push(vararg data: Pair<String, String>) = Intent(Intent.ACTION_MAIN).apply {
        putExtra("google.message_id", "expo-42")
        data.forEach { (key, value) -> putExtra(key, value) }
    }

    @Test fun anExpoPushTapSetsTheColdLaunchLocation() {
        activity(push("experienceId" to "@owner/app", "body" to """{"navigate":"/urgencies"}"""))
        assertEquals("/urgencies", Host.environment["EXACT_LAUNCH_URL"])
        assertFalse(Host.told.any { it.startsWith("open ") })
    }

    @Test fun anExpoPushTapLaunchesOverAHeadlessHost() {
        headless()
        activity(push("scopeKey" to "@owner/app", "body" to """{"navigate":"/urgencies"}"""))
        assertEquals(listOf("launch /urgencies"), beforeTheFirstFrame())
    }

    @Test fun aWarmPushTapReadsOnlyTheSendersNavigate() {
        activity(Intent(Intent.ACTION_MAIN))
        val body = """{"id":"alert-42","navigate":"/urgencies"}"""
        val cases = listOf(
            push("experienceId" to "@owner/app", "body" to body) to "/urgencies",
            push("scopeKey" to "@owner/app", "body" to body) to "/urgencies",
            push("navigate" to "/top", "scopeKey" to "@owner/app", "body" to body) to "/top",
            push("navigate" to "/direct") to "/direct",
            push("body" to body) to null,
            push("projectId" to "project", "body" to body) to null,
            push("scopeKey" to "@owner/app") to null,
            push("navigate" to "", "scopeKey" to "@owner/app", "body" to body) to null,
            push("navigate" to " ", "scopeKey" to "@owner/app", "body" to body) to null,
            push("scopeKey" to "@owner/app", "body" to body).also { it.removeExtra("google.message_id") } to null,
        ) + listOf("not JSON", "[]", "{}", """{"navigate":42}""", """{"navigate":null}""",
            """{"navigate":""}""", """{"navigate":"  "}""").map {
            push("experienceId" to "@owner/app", "body" to it) to null
        }
        for ((intent, location) in cases) {
            Host.told.clear()
            made.single().newIntent(intent)
            settle()
            assertEquals(intent.extras.toString(), listOfNotNull(location?.let { "open $it" }),
                Host.told.filter { it.startsWith("open ") })
        }
    }

    @Test fun theFirstActivitysShareIsTheLaunchLocation() {
        headless()
        val target = "{\"action\":\"/share\",\"params\":{\"text\":\"text\"}}"
        val app = RuntimeEnvironment.getApplication()
        shadowOf(app.packageManager).addOrUpdateActivity(android.content.pm.ActivityInfo().apply {
            packageName = app.packageName; name = Reader::class.java.name
            metaData = Bundle().apply { putString("dev.exact.share_target", target) }
        })
        activity(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "a note"))
        val given = beforeTheFirstFrame().single()
        assertTrue(given, given.startsWith("launchShare "))
        val request = JSONObject(given.removePrefix("launchShare "))
        assertEquals("/share", request.getJSONObject("target").getString("action"))
        assertEquals("a note", request.getJSONObject("share").getString("text"))
        assertFalse(Host.told.any { it.startsWith("share ") })
    }

    @Test fun aLauncherStartOverAHeadlessHostGivesNoLocation() {
        headless()
        activity(Intent(Intent.ACTION_MAIN))
        assertTrue(beforeTheFirstFrame().isEmpty())
        assertTrue(Host.told.none { it.startsWith("launch") || it.startsWith("open") || it.startsWith("share") })
    }

    @Test fun widgetWatchStartsOnlyAfterNativeEnvironmentAndRepairsOrphanedWriteMarkers() {
        WidgetNotify.resetForTests()
        val app = RuntimeEnvironment.getApplication()
        val awm = app.getSystemService(android.appwidget.AppWidgetManager::class.java)
        val stubProvider = android.appwidget.AppWidgetProviderInfo().apply {
            provider = android.content.ComponentName(app.packageName, "dev.exact.app.ExactWidget0")
        }
        shadowOf(awm).addInstalledProvidersForProfile(null, stubProvider)
        shadowOf(awm).addInstalledProvidersForProfile(android.os.Process.myUserHandle(), stubProvider)
        shadowOf(awm).addBoundWidget(91, stubProvider)
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        val writePending = java.io.File(dir, "store-write-pending")
        val drainPending = java.io.File(dir, "store-drain-pending")
        val appRev = java.io.File(dir, "app-revision")
        val lastBroadcastRev = java.io.File(dir, "last-broadcast-revision")
        writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
        try {
            // 1. Setup.environment sets EXACT_WIDGET_STATE_DIR without invoking Native or WidgetNotify watch.
            drainPending.writeText("leftover")
            Setup.environment(app)
            assertEquals(dir.absolutePath, Environment.values["EXACT_WIDGET_STATE_DIR"])
            assertTrue("Setup.environment must not invoke Native before Native.environment", Host.widgetEvents.isEmpty())

            // 2. Cold headless boot runs Native.environment BEFORE Native.setWidgetStateDir (and any storeDrain).
            headless()
            WidgetNotify.awaitWatchIdleForTests()
            val envIdx = Host.widgetEvents.indexOf("environment")
            val dirIdx = Host.widgetEvents.indexOf("setWidgetStateDir")
            assertTrue("Native.environment must run before setWidgetStateDir: ${Host.widgetEvents}", envIdx >= 0 && dirIdx > envIdx)

            // 3. Cold orphan-write repair reconciles orphaned store-write-pending or 0-byte app-revision without store-drain-pending.
            drainPending.delete()
            writePending.writeText("crashed-write")
            Host.widgetEvents.clear()
            WidgetNotify.reconcileDrainPending(app, includeOrphanWriteRepair = false)
            assertFalse("live non-orphan reconcile skips store-write-pending alone", "storeDrain" in Host.widgetEvents)
            WidgetNotify.reconcileDrainPending(app, includeOrphanWriteRepair = true)
            assertTrue("cold orphan-write repair drains orphaned store-write-pending", "storeDrain" in Host.widgetEvents)

            writePending.delete()
            appRev.writeText("")
            Host.widgetEvents.clear()
            WidgetNotify.reconcileDrainPending(app, includeOrphanWriteRepair = true)
            assertTrue("cold orphan-write repair drains stranded 0-byte app-revision", "storeDrain" in Host.widgetEvents)

            // 4. Cold watcher startup wakes placed widgets when app-revision was not yet broadcast (post-sign-out crash).
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete()
            appRev.writeText("rev-after-signout")
            lastBroadcastRev.writeText("rev-before-signout")
            val shadowApp = shadowOf(app)
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertTrue(
                "cold watcher startup must wake widgets when app-revision differs from last-broadcast-revision",
                shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE },
            )
            assertEquals("rev-after-signout", lastBroadcastRev.readText().trim())

            // 5. Cold start with leftover store-write-pending immediately broadcasts fail-closed wake, retries on
            //    timeout, and completes orphan repair via onOwnerReady even after all startup drain retries exhaust.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.writeText("orphan-after-slow-boot")
            appRev.writeText("rev-before-orphan")
            lastBroadcastRev.writeText("rev-before-orphan")
            var drainAttempts = 0
            Host.storeDrainResult = {
                drainAttempts++
                if (drainAttempts <= 5) {
                    false
                } else {
                    // Simulate Rust drain_clean removing the orphaned marker and advancing app-revision once boot settles.
                    writePending.delete()
                    appRev.writeText("rev-repaired")
                    true
                }
            }
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals("first drain attempt timed out during boot", 1, drainAttempts)
            assertTrue("orphan marker remains until drain succeeds", writePending.exists())
            assertTrue(
                "cold start with pending marker must wake widgets immediately to fail closed",
                shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE },
            )
            assertEquals("rev-before-orphan", lastBroadcastRev.readText().trim())
            // Exhaust all 4 exponential-backoff retries while owner boot is still busy.
            main.idleFor(java.time.Duration.ofSeconds(35))
            assertEquals("initial attempt plus 4 startup retries run while owner is busy", 5, drainAttempts)
            assertTrue("orphan marker still present while boot timed out", writePending.exists())
            shadowApp.clearBroadcastIntents()
            // Once Owner.boot finishes, onOwnerReady immediately runs orphan repair and broadcasts the repaired revision.
            WidgetNotify.onOwnerReady(app)
            main.idle()
            assertEquals("onOwnerReady must still complete orphan repair after startup retries exhausted", 6, drainAttempts)
            assertFalse(writePending.exists())
            assertEquals("rev-repaired", lastBroadcastRev.readText().trim())
            assertTrue(shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE })

            // 6. Transient broadcast failure at startup retries in-process until the unbroadcast revision is delivered.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete()
            appRev.writeText("rev-retry-broadcast")
            lastBroadcastRev.writeText("rev-old")
            var sendAttempts = 0
            val flakyCtx = object : android.content.ContextWrapper(app) {
                override fun getApplicationContext(): android.content.Context = this
                override fun sendBroadcast(intent: android.content.Intent?) {
                    if (intent?.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE) {
                        sendAttempts++
                        if (sendAttempts == 1) throw SecurityException("transient IPC failure")
                    }
                    super.sendBroadcast(intent)
                }
            }
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(flakyCtx)
            main.idle()
            assertEquals("initial broadcast failed transiently", 1, sendAttempts)
            assertEquals("last-broadcast-revision must not advance on failed send", "rev-old", lastBroadcastRev.readText().trim())
            main.idleFor(java.time.Duration.ofSeconds(3))
            assertEquals("in-process retry must resend unbroadcast startup revision", 2, sendAttempts)
            assertEquals("rev-retry-broadcast", lastBroadcastRev.readText().trim())
            assertTrue(shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE })

            // 7. Null AppWidgetManager during Native.setupWidgetState stays fail-safe for widget APKs on widget-capable
            //    devices (retrying once manager recovers), while widgetless APKs / non-widget devices stay disabled.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete()
            val lastBroadcastGen = java.io.File(dir, "last-broadcast-generation").apply { delete() }
            val genFile = java.io.File(dir, "generation.json").apply { delete() }
            appRev.writeText("rev-after-null-awm")
            lastBroadcastRev.writeText("rev-before-null-awm")
            var awmAvailable = false
            val flakyAwmCtx = object : android.content.ContextWrapper(app) {
                override fun getApplicationContext(): android.content.Context = this
                override fun getSystemService(name: String): Any? =
                    if (name == android.content.Context.APPWIDGET_SERVICE && !awmAvailable) null else super.getSystemService(name)
            }
            shadowOf(app.packageManager).setSystemFeature(android.content.pm.PackageManager.FEATURE_APP_WIDGETS, false)
            assertFalse("device without FEATURE_APP_WIDGETS must not enable widgets when AppWidgetManager is null", WidgetNotify.hasWidgets(flakyAwmCtx))
            shadowOf(app.packageManager).setSystemFeature(android.content.pm.PackageManager.FEATURE_APP_WIDGETS, true)
            assertFalse("widgetless APK with no provider receiver must not enable widgets when AppWidgetManager is null", WidgetNotify.hasWidgets(flakyAwmCtx))
            val updateIntent = android.content.Intent(android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                .setPackage(app.packageName)
            shadowOf(app.packageManager).addResolveInfoForIntent(
                updateIntent,
                android.content.pm.ResolveInfo().apply {
                    activityInfo = android.content.pm.ActivityInfo().apply {
                        packageName = app.packageName
                        name = "dev.exact.app.NonWidgetReceiver"
                    }
                },
            )
            assertFalse("receiver without android.appwidget.provider metadata must not enable widgets", WidgetNotify.hasWidgets(flakyAwmCtx))
            shadowOf(app.packageManager).addResolveInfoForIntent(
                updateIntent,
                android.content.pm.ResolveInfo().apply {
                    activityInfo = android.content.pm.ActivityInfo().apply {
                        packageName = app.packageName
                        name = "dev.exact.app.ExactWidget0"
                        metaData = android.os.Bundle().apply {
                            putInt(android.appwidget.AppWidgetManager.META_DATA_APPWIDGET_PROVIDER, 1)
                        }
                    }
                },
            )
            assertTrue("receiver with android.appwidget.provider metadata enables widgets fail-safe", WidgetNotify.hasWidgets(flakyAwmCtx))
            shadowApp.clearBroadcastIntents()
            Native.setupWidgetState(flakyAwmCtx)
            main.idle()
            assertEquals("last-broadcast-revision stays unchanged while AppWidgetManager is null", "rev-before-null-awm", lastBroadcastRev.readText().trim())
            awmAvailable = true
            main.idleFor(java.time.Duration.ofSeconds(3))
            assertEquals("watcher retry delivers unbroadcast revision once AppWidgetManager recovers", "rev-after-null-awm", lastBroadcastRev.readText().trim())
            assertTrue(shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE })

            // 8. OTA-only generation publish and rollback retry when broadcast transiently fails even if app-revision is unchanged.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            genFile.writeText("""{"rel":"entries/ota-1","cohort":"c1"}""")
            lastBroadcastRev.writeText("rev-after-null-awm")
            lastBroadcastGen.delete()
            var otaSendAttempts = 0
            val flakyOtaCtx = object : android.content.ContextWrapper(app) {
                override fun getApplicationContext(): android.content.Context = this
                override fun sendBroadcast(intent: android.content.Intent?) {
                    if (intent?.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE) {
                        otaSendAttempts++
                        if (otaSendAttempts == 1) throw SecurityException("transient OTA IPC failure")
                    }
                    super.sendBroadcast(intent)
                }
            }
            WidgetNotify.configureForExtension(flakyOtaCtx)
            main.idle()
            assertEquals(1, otaSendAttempts)
            assertEquals("failed OTA broadcast must mark last-broadcast-generation pending", "pending", lastBroadcastGen.readText().trim())
            main.idleFor(java.time.Duration.ofSeconds(3))
            assertEquals("OTA-only startup broadcast must retry even when app-revision matches", 2, otaSendAttempts)
            val genATag = lastBroadcastGen.readText().trim()
            assertTrue(genATag.startsWith("ota:"))
            // Partial broadcast to gen B marks last-broadcast-generation "pending" BEFORE sending, so a rollback to A
            // that also fails transiently still retries instead of falsely matching stale A.
            genFile.writeText("""{"rel":"entries/ota-2","cohort":"c1"}""")
            otaSendAttempts = 0
            val failGenBCtx = object : android.content.ContextWrapper(app) {
                override fun getApplicationContext(): android.content.Context = this
                override fun sendBroadcast(intent: android.content.Intent?) {
                    if (intent?.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE) {
                        otaSendAttempts++
                        throw SecurityException("partial B send failed")
                    }
                    super.sendBroadcast(intent)
                }
            }
            assertFalse(WidgetNotify.broadcastUpdate(failGenBCtx, refreshPreviews = false))
            assertEquals("partial OTA switch must invalidate last-broadcast-generation to pending", "pending", lastBroadcastGen.readText().trim())
            // Roll back to gen A: because recorded gen is "pending" (not genATag), watcher still broadcasts and recovers.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            genFile.writeText("""{"rel":"entries/ota-1","cohort":"c1"}""")
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals(genATag, lastBroadcastGen.readText().trim())
            assertTrue(shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE })
            // Roll back generation.json to embedded without touching app-revision: watcher wakes on restart and records "embedded".
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            genFile.delete()
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals("embedded", lastBroadcastGen.readText().trim())
            assertTrue(shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE })
            lastBroadcastGen.delete()

            // 9. Failed store-drain-pending revision write returns false so orphan repair retries cleanly once disk recovers.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            Host.storeDrainResult = { true }
            Host.widgetEvents.clear()
            drainPending.writeText("drain-tok-1")
            appRev.delete()
            appRev.mkdirs() // Block writing replacement app-revision file.
            try {
                assertFalse("failed replacement revision write must report retryable false", WidgetNotify.reconcileDrainPending(app, includeOrphanWriteRepair = true))
                assertTrue("storeDrain must have run and returned true before snapshotFailed triggered", "storeDrain" in Host.widgetEvents)
                assertTrue("store-drain-pending stays on disk while write failed", drainPending.exists())
            } finally {
                appRev.deleteRecursively()
            }
            assertTrue("once unblocked, reconcileDrainPending succeeds and clears store-drain-pending", WidgetNotify.reconcileDrainPending(app, includeOrphanWriteRepair = true))
            assertFalse(drainPending.exists())

            // 10. Fast-boot race where onOwnerReady fires mid-drain still clears orphanRepairNeeded once repair finishes.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.writeText("fast-boot-orphan")
            Host.storeDrainResult = {
                WidgetNotify.onOwnerReady(app)
                writePending.delete()
                appRev.writeText("rev-fast-boot-repaired")
                true
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertFalse(writePending.exists())
            // Subsequent live write + onOwnerReady must not treat the new live write as an orphan.
            writePending.writeText("live-write")
            Host.widgetEvents.clear()
            Host.storeDrainResult = { true }
            WidgetNotify.onOwnerReady(app)
            main.idle()
            assertFalse("cleared orphanRepairNeeded must not re-drain later live store-write-pending", "storeDrain" in Host.widgetEvents)

            // 11. Persistent store-drain-pending delete failure stays strictly bounded at 5 attempts with 0 spurious
            //     broadcasts across Timing A and Timing B; native truncation on attempt 5 stays bounded at 5; and
            //     store-write-pending clearing after attempt 5 fails still reconciles the remaining drain marker.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            drainPending.writeText("stuck-drain-tok")
            var stuckAttempts = 0
            Host.storeDrainResult = { stuckAttempts++; true }
            WidgetNotify.deleteDrainPendingOverride = {
                WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "app-revision")
                false
            }
            shadowApp.clearBroadcastIntents()
            WidgetNotify.configureForExtension(app)
            main.idle()
            val initialStuckBroadcasts = shadowApp.broadcastIntents.size
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals("failed store-drain-pending delete stays strictly bounded at 5 attempts (Timing A)", 5, stuckAttempts)
            assertEquals("no spurious app-revision broadcasts while store-drain-pending persists", initialStuckBroadcasts, shadowApp.broadcastIntents.size)
            WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "app-revision")
            main.idleFor(java.time.Duration.ofSeconds(35))
            assertEquals("late app-revision event stays bounded at 5 attempts (Timing B)", 5, stuckAttempts)

            // Native truncation occurring only on attempt 5 (attempts 1-4 timed out before truncating) stays bounded at 5,
            // and clearing store-write-pending right after attempt 5 fails still triggers a fresh reconcile.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            drainPending.writeText("native-5th-drain")
            writePending.writeText("native-5th-write")
            var nativeAttempts = 0
            Host.storeDrainResult = {
                nativeAttempts++
                if (nativeAttempts == 5) {
                    writePending.writeText("")
                    appRev.writeText("")
                    WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.CLOSE_WRITE, "app-revision")
                    false
                } else if (nativeAttempts == 6) {
                    true
                } else {
                    false
                }
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals("native truncation on attempt 5 must not start attempt 6", 5, nativeAttempts)
            writePending.delete()
            WidgetNotify.deleteDrainPendingOverride = { file ->
                val deleted = file.delete()
                if (deleted) {
                    writePending.writeText("live-write-during-delete")
                    WidgetNotify.configureForExtension(app)
                    WidgetNotify.onOwnerReady(app)
                }
                deleted
            }
            try {
                WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.DELETE, "store-write-pending")
                main.idle()
            } finally {
                WidgetNotify.deleteDrainPendingOverride = null
            }
            assertEquals("clearing store-write-pending after exhaustion must reconcile remaining drain marker", 6, nativeAttempts)
            assertFalse(drainPending.exists())
            assertTrue("live write created immediately after drain delete remains untouched", writePending.exists())
            WidgetNotify.configureForExtension(app)
            WidgetNotify.onOwnerReady(app)
            main.idle()
            assertEquals("settled drain must clear orphan repair even when a live write begins before finally", 6, nativeAttempts)
            writePending.delete()

            // Lone cold store-drain-pending timeout followed by deletion and a new live store-write-pending must
            // NOT let the delayed retry drain the live write; same for 0-byte app-revision cleared while waiting,
            // cold orphan store-write-pending replaced by a new inode / deleted with non-empty app-revision, or
            // revoked allowOrphanWriteRepair predicate.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            drainPending.writeText("lone-cold-drain")
            appRev.writeText("rev-clean-a")
            var loneAttempts = 0
            Host.storeDrainResult = { loneAttempts++; false }
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals("initial attempt runs for lone cold drain marker", 1, loneAttempts)
            drainPending.delete()
            writePending.writeText("live-write-after-lone-drain")
            WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.DELETE, "store-drain-pending")
            main.idleFor(java.time.Duration.ofSeconds(35))
            WidgetNotify.configureForExtension(app)
            WidgetNotify.onOwnerReady(app)
            main.idle()
            assertEquals("delayed retry after lone cold drain cleared must never drain a live write", 1, loneAttempts)
            writePending.delete()

            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            appRev.writeText("")
            var zeroRevAttempts = 0
            Host.storeDrainResult = { zeroRevAttempts++; false }
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals(1, zeroRevAttempts)
            appRev.writeText("rev-repaired-clean")
            WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "app-revision")
            writePending.writeText("live-after-zero-rev")
            main.idleFor(java.time.Duration.ofSeconds(35))
            assertEquals("waiting retry after 0-byte app-revision cleared must not drain live write", 1, zeroRevAttempts)
            writePending.delete()

            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            writePending.writeText("old-cold-orphan-zero")
            appRev.writeText("")
            var replacedZeroAttempts = 0
            Host.storeDrainResult = {
                replacedZeroAttempts++
                if (replacedZeroAttempts >= 2) {
                    appRev.writeText("rev-after-deferred-zero")
                    true
                } else {
                    false
                }
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals(1, replacedZeroAttempts)
            assertTrue("cold orphan fd must be pinned", WidgetNotify.isOrphanWritePinnedForTests())
            val liveTmp = java.io.File(dir, ".store-write-pending.live.tmp").apply { writeText("new-live-write") }
            assertTrue(liveTmp.renameTo(writePending))
            main.idleFor(java.time.Duration.ofSeconds(35))
            WidgetNotify.configureForExtension(app)
            WidgetNotify.onOwnerReady(app)
            main.idle()
            assertEquals("zero-byte app-revision must defer repair while replacement live write is present", 1, replacedZeroAttempts)
            assertFalse("pinned fd must close once mismatch is observed", WidgetNotify.isOrphanWritePinnedForTests())
            writePending.delete()
            WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.DELETE, "store-write-pending")
            main.idle()
            assertEquals("deferred zero-byte app-revision repair runs once live write clears", 2, replacedZeroAttempts)

            // Unlink + immediate recreate before DELETE: fd pin stays open across unlink and closes on mismatch.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            writePending.writeText("old-cold-unlink")
            appRev.writeText("rev-non-empty")
            var unlinkAttempts = 0
            Host.storeDrainResult = { unlinkAttempts++; false }
            WidgetNotify.configureForExtension(app)
            main.idle()
            assertEquals(1, unlinkAttempts)
            assertTrue("pin active before unlink", WidgetNotify.isOrphanWritePinnedForTests())
            writePending.delete()
            assertTrue("pin stays open across unlink before mismatch/DELETE", WidgetNotify.isOrphanWritePinnedForTests())
            writePending.writeText("live-after-unlink")
            main.idleFor(java.time.Duration.ofSeconds(35))
            assertEquals("unlink+recreate before DELETE must not drain live write", 1, unlinkAttempts)
            assertFalse("pin closed once mismatch observed", WidgetNotify.isOrphanWritePinnedForTests())

            // Unrelated search-index-write-pending MOVED_TO during Attempt 5 must NOT advance reconcileWriteEpoch
            // or restart an exhausted store-drain-pending retry cycle.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            val searchPending = java.io.File(dir, "search-index-write-pending").apply { delete() }
            drainPending.writeText("search-exhaust-drain")
            var searchExhaustAttempts = 0
            Host.storeDrainResult = {
                searchExhaustAttempts++
                if (searchExhaustAttempts == 5) {
                    searchPending.writeText("idx-1")
                    WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "search-index-write-pending")
                    searchPending.delete()
                }
                false
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals("unrelated search-index-write-pending must not restart exhausted native drain", 5, searchExhaustAttempts)
            searchPending.delete()
            drainPending.delete()
            writePending.writeText("still-on-disk")

            Host.widgetEvents.clear()
            assertTrue(
                WidgetNotify.reconcileDrainPending(
                    app,
                    includeOrphanWriteRepair = true,
                    allowOrphanWriteRepair = { false },
                ),
            )
            assertFalse("revoked allowOrphanWriteRepair must skip drainDirect", "storeDrain" in Host.widgetEvents)
            writePending.delete()

            // Mirror-image Attempt 5 races: write starting via MOVED_TO during Attempt 5 settles after finally (A) or before finally (B).
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            drainPending.writeText("mirror-drain-a")
            var mirrorA = 0
            Host.storeDrainResult = {
                mirrorA++
                when (mirrorA) {
                    5 -> {
                        writePending.writeText("inflight-a")
                        WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "store-write-pending")
                        false
                    }
                    6 -> true
                    else -> false
                }
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals(5, mirrorA)
            writePending.delete()
            WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.DELETE, "store-write-pending")
            main.idle()
            assertEquals("settling write started during Attempt 5 must reconcile remaining drain marker (Subcase A)", 6, mirrorA)
            assertFalse(drainPending.exists())

            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            drainPending.writeText("mirror-drain-b")
            var mirrorB = 0
            Host.storeDrainResult = {
                mirrorB++
                when (mirrorB) {
                    5 -> {
                        writePending.writeText("inflight-b")
                        WidgetNotify.handleFileEvent(app, dir, android.os.FileObserver.MOVED_TO, "store-write-pending")
                        writePending.delete()
                        false
                    }
                    6 -> true
                    else -> false
                }
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals("write starting and finishing during Attempt 5 must trigger follow-up reconcile (Subcase B)", 6, mirrorB)
            assertFalse(drainPending.exists())

            // 12. WidgetNotify.now dispatches synchronously (not queued on watchHandler behind reconcile work).
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            shadowApp.clearBroadcastIntents()
            WidgetNotify.now(app, drained = null, refreshPreviews = false)
            assertTrue(
                "WidgetNotify.now must dispatch ACTION_APPWIDGET_UPDATE synchronously before main.idle()",
                shadowApp.broadcastIntents.any { it.action == android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE },
            )

            // 13. Observer invalidation (DELETE_SELF / MOVE_SELF / IN_IGNORED) must close the underlying orphan fd
            //     synchronously without re-pinning a replacement dir's live write marker, and must clear exhausted
            //     reconcile state so a replacement z:0 directory still reconciles.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            writePending.writeText("old-dir-orphan")
            appRev.writeText("rev-non-empty")
            var moveSelfPinAttempts = 0
            Host.storeDrainResult = { moveSelfPinAttempts++; false }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals(5, moveSelfPinAttempts)
            val capturedFd = WidgetNotify.orphanWriteDescriptorForTests()
            assertNotNull("cold-start orphan must hold an open FileDescriptor", capturedFd)
            assertTrue("captured orphan FileDescriptor must be valid before invalidation", capturedFd!!.valid())
            assertTrue("cold-start orphan fd pin must be active before invalidation", WidgetNotify.isOrphanWritePinnedForTests())
            // Keep writePending on disk so only handleObserverInvalidated's synchronous closeOrphanWritePinLocked()
            // can close the underlying FileDescriptor before main.idle() runs.
            WidgetNotify.handleObserverInvalidated(app, dir)
            assertFalse("observer invalidation must close underlying FileDescriptor immediately", capturedFd.valid())
            assertFalse("observer invalidation must clear orphan pin immediately", WidgetNotify.isOrphanWritePinnedForTests())
            main.idle()
            assertEquals("observer invalidation must never drain replacement dir write marker", 5, moveSelfPinAttempts)

            // Same-key z:0 -> z:0 across replacement directory must reset exhaustion and reconcile.
            WidgetNotify.resetForTests()
            WidgetNotify.testHandlerOverride = android.os.Handler(Looper.getMainLooper())
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            appRev.writeText("")
            var z0Attempts = 0
            Host.storeDrainResult = {
                z0Attempts++
                if (z0Attempts >= 6) {
                    appRev.writeText("rev-after-z0-move-self")
                    true
                } else {
                    false
                }
            }
            WidgetNotify.configureForExtension(app)
            main.idle()
            main.idleFor(java.time.Duration.ofSeconds(60))
            assertEquals("old-directory z:0 exhausts after 5 attempts", 5, z0Attempts)
            WidgetNotify.handleObserverInvalidated(app, dir)
            main.idle()
            assertEquals("replacement z:0 directory must clear exhaustion and run attempt 6", 6, z0Attempts)
            assertEquals("rev-after-z0-move-self", appRev.readText().trim())
        } finally {
            WidgetNotify.resetForTests()
            writePending.delete(); drainPending.delete(); appRev.delete(); lastBroadcastRev.delete()
            java.io.File(dir, "last-broadcast-generation").delete(); java.io.File(dir, "generation.json").delete()
        }
    }
}
