package dev.exact.widgets

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.os.Bundle
import android.util.SizeF
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.RadioButton
import android.widget.RemoteViews
import android.widget.TextView
import java.io.File
import java.nio.file.Files
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class WidgetsTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val storeDir = File(context.noBackupFilesDir, "exact-widgets")

    @After
    fun tearDown() {
        Row.testRows = null
        File(context.filesDir, "exact-content-index.json").delete()
        storeDir.deleteRecursively()
    }

    @Test
    fun a_far_countdown_is_approached_by_halves_and_a_near_one_alarmed_at_its_instant() {
        val instant = 15 * 60_000.0
        // Each alarm runs on time, or as late as Android allows an inexact one: three quarters of its lead.
        for (late in listOf(0.0, 0.75)) {
            var now = 0.0
            var wakes = 0
            while (true) {
                val at = Widgets.approach(instant, now)
                if (at == instant) break
                now = at + late * (at - now)
                assertTrue("still before the instant", now < instant)
                wakes++
            }
            assertTrue("the last alarm's lead is a minute or less", instant - now <= 60_000.0)
            assertTrue("$wakes wakes", wakes in 1..4)
        }
        assertEquals(instant, Widgets.approach(instant, instant - 30_000.0), 0.0)
        assertEquals(Double.POSITIVE_INFINITY, Widgets.approach(Double.POSITIVE_INFINITY, 0.0), 0.0)
    }

    @Test
    fun restore_remaps_overlapping_shifts_cycles_and_unconfigured_slots_in_parallel() {
        val provider = Provider()

        // Overlapping shift: [2, 3] -> [3, 4] must not overwrite 3 or chain 2 into 4.
        Store.configure(context, 2, JSONObject("""{"station":"Palo Alto"}"""))
        Store.configure(context, 3, JSONObject("""{"station":"San Jose"}"""))
        provider.onRestored(context, intArrayOf(2, 3), intArrayOf(3, 4))
        Widgets.awaitWorkerIdleForTests()
        assertNull(Store.configuration(context, 2))
        assertEquals("""{"station":"Palo Alto"}""", Store.configuration(context, 3))
        assertEquals("""{"station":"San Jose"}""", Store.configuration(context, 4))
        assertTrue(storeDir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })

        // Cycle: [3, 4] -> [4, 3] swaps configurations without clobbering either side.
        provider.onRestored(context, intArrayOf(3, 4), intArrayOf(4, 3))
        Widgets.awaitWorkerIdleForTests()
        assertEquals("""{"station":"San Jose"}""", Store.configuration(context, 3))
        assertEquals("""{"station":"Palo Alto"}""", Store.configuration(context, 4))

        // Unconfigured source in an overlapping shift clears any stale file at its target and never chains.
        storeDir.deleteRecursively()
        Store.configure(context, 2, JSONObject("""{"station":"Sunnyvale"}"""))
        Store.configure(context, 4, JSONObject("""{"station":"Stale"}"""))
        provider.onRestored(context, intArrayOf(2, 3), intArrayOf(3, 4))
        Widgets.awaitWorkerIdleForTests()
        assertNull(Store.configuration(context, 2))
        assertEquals("""{"station":"Sunnyvale"}""", Store.configuration(context, 3))
        assertNull(Store.configuration(context, 4))

        // Three-cycle with an unconfigured slot and a preserved identity entry.
        storeDir.deleteRecursively()
        Store.configure(context, 1, JSONObject("""{"station":"A"}"""))
        Store.configure(context, 3, JSONObject("""{"station":"C"}"""))
        Store.configure(context, 9, JSONObject("""{"station":"Keep"}"""))
        provider.onRestored(context, intArrayOf(1, 2, 3, 9), intArrayOf(2, 3, 1, 9))
        Widgets.awaitWorkerIdleForTests()
        assertEquals("""{"station":"C"}""", Store.configuration(context, 1))
        assertEquals("""{"station":"A"}""", Store.configuration(context, 2))
        assertNull(Store.configuration(context, 3))
        assertEquals("""{"station":"Keep"}""", Store.configuration(context, 9))
        assertTrue(storeDir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })
    }

    @Test
    fun changes_schedules_wakes_for_interval_progress() {
        val node = Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":12,"progress":{
            "value":0,"max":1,"start":100000,"end":1100000,"color":{"m":0,"a":100}}}"""))
        // Before start: wakes right at start.
        assertEquals(100_000.0, Widgets.changes(node, 50_000.0)!!, 0.0)
        // Mid-interval (1000s span => 50s step): wakes 50s ahead.
        assertEquals(250_000.0, Widgets.changes(node, 200_000.0)!!, 0.0)
        // Near end: clamps to exact end instant.
        assertEquals(1_100_000.0, Widgets.changes(node, 1_080_000.0)!!, 0.0)
        // Past end: no further alarms.
        assertNull(Widgets.changes(node, 1_200_000.0))
    }

    @Test
    fun inflate_within_budget_steps_down_bitmap_scale_when_parcel_exceeds_limit() {
        val links = object : Links {
            private fun intent(code: Int) = PendingIntent.getActivity(context, code, Intent(Intent.ACTION_MAIN), PendingIntent.FLAG_IMMUTABLE)
            override fun open() = intent(0)
            override fun link(href: String, index: Int) = intent(1 + index)
        }
        val grad = """{"kind":"linear","x0":0,"y0":0,"x1":200,"y1":200,"repeat":false,"stops":[
            {"at":0,"color":{"l":-16776961,"d":-16776961}},{"at":1,"color":{"l":-65536,"d":-65536}}]}"""
        val root = Node.parse(JSONObject("""{"x":0,"y":0,"w":200,"h":200,"gradients":[$grad]}"""))
        val full = Inflater(context, links, 0.0, 0L, bitmapScale = 2f).widget(root, Widgets.INSET)
        val fullBytes = Widgets.parcelBytes(full)
        val small = Inflater(context, links, 0.0, 0L, bitmapScale = 0.5f).widget(root, Widgets.INSET)
        val smallBytes = Widgets.parcelBytes(small)
        assertTrue("smaller scale reduces parcel ($smallBytes < $fullBytes)", smallBytes < fullBytes)
        val fitted = Widgets.inflateWithinBudget(
            context, links, 0.0, 0L, null, listOf(SizeF(232f, 232f)), listOf(root), maxBytes = smallBytes + 128,
        )
        assertNotNull(fitted)
        assertTrue(Widgets.parcelBytes(fitted!!) <= smallBytes + 128)

        // Multi-size bitmap budget shares one byte cap across all variants even when parcel bytes are huge-limit.
        val multiSizes = listOf(SizeF(232f, 232f), SizeF(332f, 232f), SizeF(232f, 332f))
        val multiRoots = List(3) { root }
        val bounded = Widgets.inflateWithinBudget(
            context, links, 0.0, 0L, null, multiSizes, multiRoots, maxBytes = Int.MAX_VALUE, maxBitmapBytes = 160_000L,
        )
        assertNotNull(bounded)
    }

    @Test
    fun store_caches_timelines_per_config_evicts_past_eight_and_expires_on_store_write() {
        val store = Store(context, "next-trains")
        val genKey = Store.generationKey(null)
        val t1 = Timeline.admit("""[{"date":1000,"props":{"s":"a"}}]""")
        val t2 = Timeline.admit("""[{"date":2000,"props":{"s":"b"}}]""")

        val k1 = Store.configKey("""{"station":"SF"}""")
        val k2 = Store.configKey("""{"station":"SJ"}""")
        val initRev = Store.storeGeneration(context)!!
        assertTrue("missing app-revision initializes a non-empty revision", initRev.isNotEmpty())
        store.keep(k1, genKey, initRev, t1, 10_000.0)
        store.keep(k2, genKey, initRev, t2, 20_000.0)
        assertEquals("a", JSONObject(store.timeline(k1, genKey, initRev)!!.current(1000.0).props).getString("s"))
        assertEquals("b", JSONObject(store.timeline(k2, genKey, initRev)!!.current(2000.0).props).getString("s"))

        // Advancing app-revision immediately expires and deletes older timelines.
        File(storeDir, "app-revision").writeText("rev-1")
        assertEquals("rev-1", Store.storeGeneration(context))
        assertNull(store.timeline(k1, genKey, "rev-1"))
        assertNull(store.timeline(k2, genKey, "rev-1"))

        // Blank/corrupt app-revision or any pending write/drain/search-index marker returns null and refuses cached reuse.
        store.keep(k1, genKey, "rev-1", t1, 10_000.0)
        File(storeDir, "app-revision").writeText("   ")
        assertNull(Store.storeGeneration(context))
        assertNull(store.timeline(k1, genKey, null))

        File(storeDir, "app-revision").writeText("rev-1")
        for (marker in listOf("store-write-pending", "store-drain-pending", "search-index-write-pending")) {
            val f = File(storeDir, marker).apply { writeText("tok") }
            assertNull("$marker must fail closed", Store.storeGeneration(context))
            f.delete()
        }
        assertEquals("rev-1", Store.storeGeneration(context))

        // Bounded LRU eviction: storing 10 distinct configs retains at most MAX_CONFIGS (8).
        File(storeDir, "app-revision").writeText("rev-2")
        for (i in 0 until 10) {
            val k = Store.configKey("""{"slot":$i}""")
            store.keep(k, genKey, "rev-2", Timeline.admit("""[{"date":${1000 + i},"props":{"i":$i}}]"""), 50_000.0)
        }
        val kept = (0 until 10).count { i -> store.timeline(Store.configKey("""{"slot":$i}"""), genKey, "rev-2") != null }
        assertEquals(Store.MAX_CONFIGS, kept)
        // A 9th failed config's retry stub must NEVER evict any of the 8 valid cached offline timelines.
        for (j in 90 until 95) {
            store.retry(Store.configKey("""{"slot":$j}"""), genKey, "rev-2", 60_000.0)
        }
        val keptAfterRetries = (0 until 10).count { i -> store.timeline(Store.configKey("""{"slot":$i}"""), genKey, "rev-2") != null }
        assertEquals("retry stubs must never evict valid cached offline timelines", Store.MAX_CONFIGS, keptAfterRetries)
        store.keep(Store.configKey("""{"slot":100}"""), genKey, "rev-2", Timeline.admit("""[{"date":2000,"props":{"i":100}}]"""), 50_000.0)
        assertNotNull(store.timeline(Store.configKey("""{"slot":9}"""), genKey, "rev-2"))

        // Changing generation to a different token deletes the mismatched entry so it cannot resurrect later.
        assertNull(store.timeline(Store.configKey("""{"slot":9}"""), genKey, "rev-1"))
        assertNull(store.timeline(Store.configKey("""{"slot":9}"""), genKey, "rev-2"))
    }

    @Test
    fun delivered_generation_requires_matching_apk_cohort_and_no_backup_confinement() {
        val outsideDir = File(context.cacheDir, "ota-gen-outside/entries/${"a".repeat(64)}/assets").apply { mkdirs() }
        val sha = "b".repeat(64)
        val genDir = File(context.noBackupFilesDir, "exact-update/app/entries/$sha/assets").apply { mkdirs() }
        try {
            val genFile = File(storeDir, "generation.json").apply { parentFile?.mkdirs() }
            genFile.writeText(JSONObject().put("dir", genDir.absolutePath).put("apk", "stale-apk").toString())
            assertNull(Store.deliveredGeneration(context))

            // Directory outside noBackupFilesDir must be rejected even with matching cohort.
            genFile.writeText(JSONObject().put("dir", outsideDir.absolutePath).put("apk", Store.cohort(context)).toString())
            assertNull(Store.deliveredGeneration(context))

            genFile.writeText(JSONObject().put("dir", genDir.absolutePath).put("apk", Store.cohort(context)).toString())
            val delivered = Store.deliveredGeneration(context)
            assertNotNull(delivered)
            assertEquals(genDir.canonicalPath, delivered!!.dir.canonicalPath)
            assertEquals("exact-update/app/entries/$sha/assets", delivered.rel)

            genDir.deleteRecursively()
            assertNull(Store.deliveredGeneration(context))
        } finally {
            File(context.cacheDir, "ota-gen-outside").deleteRecursively()
            File(context.noBackupFilesDir, "exact-update").deleteRecursively()
        }
    }

    @Test
    fun timeline_enforces_utf8_byte_cap_and_clipped_countdown_schedules_minute_ticks() {
        val now = 1_000_000.0
        val huge = "[" + " ".repeat((1 shl 20) + 16) + "]"
        assertFalse(Timeline.isEmptyArray(huge))
        assertTrue(Timeline.isEmptyArray("  [ \n ] "))
        assertFalse(Timeline.isEmptyArray("""[{"date":1,"props":{}}]"""))
        val multiByteOver1MiB = """[{"date":1000,"props":{"s":"${"\u4E00".repeat(400_000)}"}}]"""
        assertTrue(multiByteOver1MiB.length < Timeline.MAX_JSON_BYTES)
        assertTrue(multiByteOver1MiB.toByteArray(Charsets.UTF_8).size > Timeline.MAX_JSON_BYTES)
        var rejectedUtf8 = false
        try {
            Timeline.admit(multiByteOver1MiB)
        } catch (_: IllegalArgumentException) {
            rejectedUtf8 = true
        }
        assertTrue("Timeline.admit must reject >1 MiB UTF-8 payload", rejectedUtf8)

        val clippedCountdown = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,
            "clipPath":{"evenOdd":false,"ops":[["M",0,0],["L",80,0],["L",40,40],["Z"]]},
            "children":[{"x":10,"y":10,"w":40,"h":16,"time":{"datetime":${now + 600_000},"format":"countdown"}}]}"""))
        assertEquals(now + 60_000.0, Widgets.changes(clippedCountdown, now)!!, 0.0)
    }

    @Test
    fun links_assign_unique_identifiers_and_dispatch_refresh_and_configure_actions() {
        val links = Widgets.links(context, "next-trains", "dev.exact.app.ExactWidget_78", 7)
        val open = links.open()
        val deep1 = links.link("/trains/1", 0)
        val deep2 = links.link("/trains/2", 1)
        val refresh = links.link("exact-widget:refresh", 2)
        val configure = links.link("exact-widget:configure", 3)
        assertEquals(5, setOf(open, deep1, deep2, refresh, configure).size)
    }

    class StubProvider : Provider() {
        override fun onReceive(context: Context, intent: Intent) {}
    }

    @Test
    fun expired_update_evicts_stale_unknown_and_cohort_mismatched_placements() {
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-2") }
        val comp = registerTestProvider(StubProvider::class.java.name, "account")
        val shadowManager = Shadows.shadowOf(AppWidgetManager.getInstance(context))
        val ids = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 5)
        val expected = Store.publishedToken(Store.cohort(context), "embedded", "rev-2")

        Store.savePublishedRevision(context, ids[0], Store.publishedToken(Store.cohort(context), "embedded", "rev-1"))
        Store.savePublishedRevision(context, ids[1], null)
        Store.savePublishedRevision(context, ids[2], expected)
        Store.savePublishedRevision(context, ids[3], Store.PUBLISHED_UNAVAILABLE)
        Store.savePublishedRevision(context, ids[4], Store.publishedToken("old-cohort", "embedded", "rev-2"))

        Widgets.evictIfInvalidated(context, "account")
        assertEquals(Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[0]))
        assertEquals(Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[1]))
        assertEquals(expected, Store.publishedRevision(context, ids[2]))
        assertEquals(Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[3]))
        assertEquals("APK cohort mismatch must also be evicted", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[4]))
        assertNotNull(comp)
    }

    private fun registerTestProvider(className: String, kind: String): ComponentName {
        val comp = ComponentName(context.packageName, className)
        val pm = Shadows.shadowOf(context.packageManager)
        val receiverInfo = ActivityInfo().apply {
            packageName = context.packageName
            name = className
            metaData = Bundle().apply { putString("dev.exact.widget.kind", kind) }
        }
        pm.addOrUpdateReceiver(receiverInfo)
        val info = AppWidgetProviderInfo().apply { provider = comp }
        val awm = Shadows.shadowOf(AppWidgetManager.getInstance(context))
        awm.addInstalledProvidersForProfile(null, info)
        awm.addInstalledProvidersForProfile(android.os.Process.myUserHandle(), info)
        return comp
    }

    private fun allViews(view: View): List<View> = buildList {
        add(view)
        if (view is ViewGroup) for (i in 0 until view.childCount) addAll(allViews(view.getChildAt(i)))
    }

    @Test
    fun failed_or_over_budget_replacement_after_sign_out_publishes_unavailable_fallback() {
        val manager = AppWidgetManager.getInstance(context)
        val shadow = Shadows.shadowOf(manager)
        val id = shadow.createWidget(Provider::class.java, R.layout.exact_widget_root)
        val links = Widgets.links(context, "account", "dev.exact.widgets.Provider", id)

        // Initial render for Account A succeeds at initial non-empty app-revision.
        val accountNode = Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":40,"lines":[
            {"text":"Account A $900","x":0,"top":0,"height":16,"baseline":12,"width":100,"runs":[
                {"start":0,"end":14,"x":0,"width":100,"size":14,"color":{"m":4,"a":100}}]}]}"""))
        val accountViews = Inflater(context, links, 0.0, 0L).widget(accountNode, Widgets.INSET)
        val initRev = Store.storeGeneration(context)!!
        assertTrue(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = initRev) { accountViews })
        assertTrue(
            "Account A text initially rendered",
            allViews(shadow.getViewFor(id)).filterIsInstance<TextView>().any { it.text.toString() == "Account A $900" },
        )

        // User signs out (app-revision -> "rev-1"); replacement exceeds the 500 KB budget -> buildViews returns null.
        // Pass a non-null title (matching production Row.title) and verify both title and "Open <app>" action stay visible.
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-1") }
        assertFalse(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = "rev-1", fallbackTitle = "Next Train") { null })
        val afterOverBudget = allViews(shadow.getViewFor(id)).filterIsInstance<TextView>().map { it.text.toString() }
        assertFalse("Account A must not remain on screen after over-budget failure", "Account A $900" in afterOverBudget)
        assertTrue(
            "titled unavailable fallback keeps separate title and Open action views ($afterOverBudget)",
            afterOverBudget.any { it == "Next Train" } && afterOverBudget.any { it.startsWith("Open ") },
        )
        assertEquals(Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, id))

        // Re-render Account A, then fail with inflate exception -> unavailable fallback replaces it.
        assertTrue(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = "rev-1") { accountViews })
        assertFalse(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = "rev-1") { throw IllegalStateException("inflate failed") })
        val afterUnsupported = allViews(shadow.getViewFor(id)).filterIsInstance<TextView>().map { it.text.toString() }
        assertFalse("Account A must not remain on screen after inflate exception", "Account A $900" in afterUnsupported)

        // Concurrent sign-out during inflation (expected "rev-1", disk moved to "rev-2") -> unavailable fallback replaces it.
        assertTrue(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = "rev-1") { accountViews })
        assertFalse(Widgets.deliverPlacement(context, manager, id, links, expectedStoreGeneration = "rev-1") {
            File(storeDir, "app-revision").writeText("rev-2")
            accountViews
        })
        val afterRace = allViews(shadow.getViewFor(id)).filterIsInstance<TextView>().map { it.text.toString() }
        assertFalse("Account A must not remain on screen after concurrent sign-out", "Account A $900" in afterRace)
    }

    @Test
    fun picker_preview_blocks_app_storage_redacts_keyguard_and_schedules_rate_limit_retry() {
        val kind = "preview-privacy"
        val className = "dev.exact.widgets.PreviewTestProvider"
        registerTestProvider(className, kind)

        // Place a real account avatar under app:/data/avatar.png.
        val appData = File(context.filesDir, "data/exact/dev.exact.demo/data").apply { mkdirs() }
        val avatarFile = File(appData, "avatar.png")
        val avatarBmp = Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888).apply { eraseColor(AndroidColor.RED) }
        avatarFile.outputStream().use { avatarBmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
        avatarBmp.recycle()

        try {
            val root = Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":80,
                "children":[
                    {"x":0,"y":0,"w":24,"h":24,"privacy":"public","image":{"src":"app:/data/avatar.png","fit":"cover"}},
                    {"x":0,"y":30,"w":120,"h":20,"privacy":"private","lines":[
                        {"text":"Secret Balance","x":0,"top":0,"height":16,"baseline":12,"width":100,"runs":[
                            {"start":0,"end":14,"x":0,"width":100,"size":14,"color":{"m":4,"a":100}}]}]}]}"""))

            // First call: keyguard succeeds, home gets rate-limited -> cooldown + retry alarm scheduled.
            val published = ArrayList<Pair<Int, RemoteViews>>()
            val nowMs = 1_000_000L
            val ok1 = Widgets.publishPreviewForRoot(
                context = context,
                kind = kind,
                provider = className,
                previewSize = SizeF(152f, 112f),
                root = root,
                stamp = "stamp-1",
                nowMs = nowMs,
            ) { category, views ->
                published += category to views
                category == AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD
            }
            assertFalse("rate-limited home publish returns false", ok1)
            assertEquals(
                listOf(AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD, AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN),
                published.map { it.first },
            )
            // Verify keyguard preview redacted private text AND neither category loaded app:/data/avatar.png.
            val kgApplied = published[0].second.apply(context, FrameLayout(context))
            val kgTexts = allViews(kgApplied).filterIsInstance<TextView>().map { it.text.toString() }
            assertFalse("keyguard preview must redact private text ($kgTexts)", "Secret Balance" in kgTexts)
            val homeApplied = published[1].second.apply(context, FrameLayout(context))
            val homeTexts = allViews(homeApplied).filterIsInstance<TextView>().map { it.text.toString() }
            assertTrue("home preview shows sample text", "Secret Balance" in homeTexts)
            // No ImageView inside content should have loaded the app:/ avatar bitmap (allowAppStorage = false).
            val homeImages = allViews(homeApplied.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
            assertTrue("app:/ account avatar must not be decoded into picker preview", homeImages.isEmpty())

            // Cooldown + AlarmManager retry must be scheduled.
            assertEquals(nowMs + Widgets.PREVIEW_COOLDOWN_MS, Store.previewCooldownUntil(context, kind))
            assertTrue(Store.hasPendingPreviewRetry(context, kind))
            val alarmShadow = Shadows.shadowOf(context.getSystemService(AlarmManager::class.java))
            val retryAlarm = alarmShadow.scheduledAlarms.firstOrNull { alarm ->
                Shadows.shadowOf(alarm.operation).savedIntent.action == Provider.ACTION_REFRESH_PREVIEWS
            }
            assertNotNull("rate-limited preview must schedule ACTION_REFRESH_PREVIEWS retry alarm", retryAlarm)
            assertEquals(nowMs + Widgets.PREVIEW_COOLDOWN_MS, retryAlarm!!.triggerAtTime)

            // Retry after cooldown: only HOME_SCREEN needs publishing (keyguard already stamped), and cooldown clears.
            published.clear()
            val ok2 = Widgets.publishPreviewForRoot(
                context = context,
                kind = kind,
                provider = className,
                previewSize = SizeF(152f, 112f),
                root = root,
                stamp = "stamp-1",
                nowMs = nowMs + Widgets.PREVIEW_COOLDOWN_MS + 1L,
            ) { category, views ->
                published += category to views
                true
            }
            assertTrue(ok2)
            assertEquals(listOf(AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN), published.map { it.first })
            assertFalse(Store.hasPendingPreviewRetry(context, kind))
            assertEquals("stamp-1", Store.previewStamp(context, kind, Widgets.PREVIEW_HOME))
            assertEquals("stamp-1", Store.previewStamp(context, kind, Widgets.PREVIEW_KEYGUARD))
        } finally {
            appData.parentFile?.deleteRecursively()
        }
    }

    @Test
    fun combined_enable_and_update_broadcast_calls_go_async_once() {
        var goAsyncCalls = 0
        var onEnabledCalls = 0
        var onUpdateCalls = 0
        class CountingProvider : Provider() {
            override fun startAsync(): PendingResult? {
                goAsyncCalls++
                return null
            }
            override fun onEnabled(context: Context) { onEnabledCalls++ }
            override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) { onUpdateCalls++ }
        }
        val provider = CountingProvider()
        registerTestProvider(CountingProvider::class.java.name, "first-pin")
        val intent = Intent(Provider.ACTION_APPWIDGET_ENABLE_AND_UPDATE)
            .putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, intArrayOf(17))
        provider.onReceive(context, intent)
        assertEquals("combined enable+update broadcast must take exactly one goAsync() lease", 1, goAsyncCalls)
        assertEquals(0, onEnabledCalls)
        assertEquals(0, onUpdateCalls)
    }

    @Test
    fun delivered_generation_rejects_in_tree_symlink_under_no_backup_files_dir() {
        val sha = "c".repeat(64)
        val updatesDir = File(context.noBackupFilesDir, "updates").apply { mkdirs() }
        val realGen = File(updatesDir, "real/entries/$sha/assets").apply { mkdirs() }
        val aliasGen = File(updatesDir, "alias")
        aliasGen.delete()
        Files.createSymbolicLink(aliasGen.toPath(), File(updatesDir, "real").toPath())
        try {
            val genFile = File(storeDir, "generation.json").apply { parentFile?.mkdirs() }
            genFile.writeText(JSONObject().put("dir", File(aliasGen, "entries/$sha/assets").absolutePath).put("apk", Store.cohort(context)).toString())
            assertNull("in-tree symlink under noBackupFilesDir must be rejected", Store.deliveredGeneration(context))

            genFile.writeText(JSONObject().put("dir", realGen.absolutePath).put("apk", Store.cohort(context)).toString())
            assertEquals(realGen.canonicalPath, Store.deliveredGeneration(context)?.dir?.canonicalPath)
        } finally {
            aliasGen.delete()
            updatesDir.deleteRecursively()
        }
    }

    @Test
    fun long_widget_kind_uses_bounded_slug_for_timelines_and_previews() {
        val longKind = "k".repeat(150)
        val slug = Store.kindSlug(longKind)
        assertTrue("bounded slug fits well under 255 bytes ($slug)", slug.length <= 40)
        val store = Store(context, longKind)
        val t = Timeline.admit("""[{"date":1000,"props":{"ok":true}}]""")
        store.keep("default", "embedded", "rev-long", t, 50_000.0)
        assertNotNull(store.timeline("default", "embedded", "rev-long"))
        Store.recordPreviewStamp(context, longKind, Widgets.PREVIEW_HOME, "s1")
        Store.recordPreviewCooldown(context, longKind, 9999L)
        assertEquals("s1", Store.previewStamp(context, longKind, Widgets.PREVIEW_HOME))
        assertEquals(9999L, Store.previewCooldownUntil(context, longKind))
    }

    @Test
    fun restore_and_forget_preserve_and_clear_per_placement_instants_and_published_revisions() {
        val provider = Provider()
        Store.saveInstant(context, 10, 60_000.0)
        Store.saveInstant(context, 11, 120_000.0)
        Store.savePublishedRevision(context, 10, "rev-a")
        assertEquals(60_000.0, Store.instant(context, 10)!!, 0.0)
        provider.onRestored(context, intArrayOf(10, 11), intArrayOf(11, 12))
        Widgets.awaitWorkerIdleForTests()
        assertNull(Store.instant(context, 10))
        assertNull(Store.publishedRevision(context, 10))
        assertEquals(60_000.0, Store.instant(context, 11)!!, 0.0)
        assertEquals("rev-a", Store.publishedRevision(context, 11))
        assertEquals(120_000.0, Store.instant(context, 12)!!, 0.0)
        provider.onDeleted(context, intArrayOf(11))
        Widgets.awaitWorkerIdleForTests()
        assertNull(Store.instant(context, 11))
        assertNull(Store.publishedRevision(context, 11))
        assertEquals(120_000.0, Store.instant(context, 12)!!, 0.0)
    }

    @Test
    fun open_configure_activity_clears_previous_account_entities_on_sign_out_and_live_reload() {
        val prevLoader = Configure.entityLoader
        Configure.entityLoader = java.util.concurrent.Executor { it.run() }
        try {
            val comp = registerTestProvider(Provider::class.java.name, "books")
            val manager = AppWidgetManager.getInstance(context)
            val id = 77
            Shadows.shadowOf(manager).addBoundWidget(id, AppWidgetProviderInfo().apply { provider = comp })
            Row.testRows = listOf(
                Row.parse(JSONObject("""{"kind":"books","title":"Book","configuration":{"parameters":[
                    {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book"}]}}""")),
            )
            val indexFile = File(context.filesDir, "exact-content-index.json")
            indexFile.writeText("""{"entries":[{"kind":"book","id":"a1","title":"Alice Secret Journal","description":"Private notes"}]}""")
            File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("1") }

            val intent = Intent(context, Configure::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
            val controller = Robolectric.buildActivity(Configure::class.java, intent).create().start().resume()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()

            fun radioTexts(): List<String> = allViews(controller.get().window.decorView)
                .filterIsInstance<RadioButton>().map { it.text.toString() }
            assertTrue("Account A entity initially visible (${radioTexts()})", radioTexts().any { it.contains("Alice Secret Journal") })

            // Split-screen live sign-out while Configure remains visible: clear index + bump app-revision.
            indexFile.delete()
            File(storeDir, "app-revision").writeText("2")
            controller.get().scheduleEntityReload()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            assertFalse("Account A entity must disappear immediately on live sign-out", radioTexts().any { it.contains("Alice Secret Journal") })

            // App switch away and back after Bob signs in: onStart reloads Bob's entities.
            controller.pause().stop()
            indexFile.writeText("""{"entries":[{"kind":"book","id":"b1","title":"Bob Public Guide","description":"Shared"}]}""")
            File(storeDir, "app-revision").writeText("3")
            controller.start().resume()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            assertTrue("Bob entity appears on return (${radioTexts()})", radioTexts().any { it.contains("Bob Public Guide") })
            assertFalse("Alice entity never returns", radioTexts().any { it.contains("Alice Secret Journal") })

            // Process-death restoration across account switch discards Account A's saved search query.
            val savedState = Bundle()
            val searchEdit = allViews(controller.get().window.decorView).filterIsInstance<android.widget.EditText>().first()
            searchEdit.setText("Confidential")
            controller.saveInstanceState(savedState)
            controller.pause().stop().destroy()

            File(storeDir, "app-revision").writeText("rev-account-b")
            indexFile.writeText("""{"entries":[{"kind":"book","id":"b2","title":"Bob Guide","description":"Public"}]}""")
            val restored = Robolectric.buildActivity(Configure::class.java, intent).create(savedState).start().resume()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            val restoredSearch = allViews(restored.get().window.decorView).filterIsInstance<android.widget.EditText>().first()
            assertEquals("Account A search text must not restore after switching to B", "", restoredSearch.text.toString())
            restored.pause().stop().destroy()
            assertNotNull(comp)
        } finally {
            Configure.entityLoader = prevLoader
        }
    }

    @Test
    fun configure_entity_picker_filters_child_entries_by_parent_within() {
        val prevLoader = Configure.entityLoader
        Configure.entityLoader = java.util.concurrent.Executor { it.run() }
        try {
            val comp = registerTestProvider(Provider::class.java.name, "progress")
            val manager = AppWidgetManager.getInstance(context)
            val id = 88
            Shadows.shadowOf(manager).addBoundWidget(id, AppWidgetProviderInfo().apply { provider = comp })
            Row.testRows = listOf(
                Row.parse(JSONObject("""{"kind":"progress","title":"Reading Progress","configuration":{"parameters":[
                    {"name":"shelf","type":"entity","title":"Shelf","entity":"shelf","entityTitle":"Shelf"},
                    {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book","within":"shelf"}
                ]}}""")),
            )
            File(context.filesDir, "exact-content-index.json").writeText(
                """{"entries":[
                    {"kind":"shelf","id":"s1","title":"Sci-Fi"},
                    {"kind":"shelf","id":"s2","title":"History"},
                    {"kind":"book","id":"b1","title":"Dune","within":["s1"]},
                    {"kind":"book","id":"b2","title":"SPQR","within":["s2"]},
                    {"kind":"book","id":"b3","title":"Universal Guide"}
                ]}""",
            )
            val intent = Intent(context, Configure::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
            val controller = Robolectric.buildActivity(Configure::class.java, intent).create().start().resume()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()

            fun radioButtons() = allViews(controller.get().window.decorView).filterIsInstance<RadioButton>()
            // Before choosing a shelf (parent == null), ALL published books are offered.
            assertTrue("Dune is offered when no shelf chosen", radioButtons().any { it.tag == "entity:book:b1" })
            assertTrue("SPQR is offered when no shelf chosen", radioButtons().any { it.tag == "entity:book:b2" })
            assertTrue("Universal Guide is offered when no shelf chosen", radioButtons().any { it.tag == "entity:book:b3" })

            // Choosing Sci-Fi shelf offers Dune + Universal Guide (within == null), NOT SPQR.
            radioButtons().first { it.tag == "entity:shelf:s1" }.performClick()
            assertTrue("Dune is offered under Sci-Fi", radioButtons().any { it.tag == "entity:book:b1" })
            assertTrue("Universal Guide (omitted within) is offered under Sci-Fi", radioButtons().any { it.tag == "entity:book:b3" })
            assertFalse("SPQR must not be offered under Sci-Fi", radioButtons().any { it.tag == "entity:book:b2" })

            // Select Dune, then switch shelf to History -> Dune is cleared and SPQR + Universal Guide are offered.
            radioButtons().first { it.tag == "entity:book:b1" }.performClick()
            radioButtons().first { it.tag == "entity:shelf:s2" }.performClick()
            assertFalse("Dune disappears under History", radioButtons().any { it.tag == "entity:book:b1" })
            assertTrue("SPQR is offered under History", radioButtons().any { it.tag == "entity:book:b2" })
            assertTrue("Universal Guide stays offered under History", radioButtons().any { it.tag == "entity:book:b3" })

            controller.pause().stop().destroy()
            assertNotNull(comp)
        } finally {
            Configure.entityLoader = prevLoader
        }
    }

    @Test
    fun deliver_placement_catches_throwable_empty_timeline_persists_and_ota_integrity_refuses_preview_stamp() {
        val manager = AppWidgetManager.getInstance(context)
        val links = object : Links {
            private fun intent(code: Int) = PendingIntent.getActivity(context, code, Intent(Intent.ACTION_MAIN), PendingIntent.FLAG_IMMUTABLE)
            override fun open() = intent(0)
            override fun link(href: String, index: Int) = intent(1 + index)
        }
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-1") }
        val ok = Widgets.deliverPlacement(context, manager, 77, links, expectedStoreGeneration = "rev-1") {
            throw OutOfMemoryError("simulated bitmap OOM")
        }
        assertFalse("OutOfMemoryError must fall back cleanly to unavailable", ok)

        // Empty timeline backoff persists across resizes until a non-empty timeline is kept.
        val store = Store(context, "empty-kind")
        store.retry("default", "embedded", "rev-1", 900_000.0, emptyTimeline = true)
        assertTrue(store.isEmptyTimeline("default", "embedded", "rev-1"))
        store.keep("default", "embedded", "rev-1", Timeline.admit("""[{"date":1000,"props":{}}]"""), 900_000.0)
        assertFalse(store.isEmptyTimeline("default", "embedded", "rev-1"))

        // Damaged OTA raster sets otaIntegrityFailed and refuses to stamp the preview.
        val otaImgRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":60,"privacy":"public",
            "children":[{"x":4,"y":4,"w":24,"h":24,"privacy":"public","image":{"src":"assets/broken.png","fit":"cover"}}]}"""))
        val otaFailed = java.util.concurrent.atomic.AtomicBoolean(false)
        val otaOk = Widgets.publishPreviewForRoot(
            context, "broken-ota", "dev.exact.app.WidgetBroken", SizeF(152f, 92f),
            otaImgRoot, "stamp-broken", 1_000L,
            assetRoots = listOf(File(context.noBackupFilesDir, "fake-ota")),
            otaAssetReader = { _, _ -> Painter.OtaAssetResult.IntegrityError },
            includeKeyguard = false,
            otaIntegrityFailed = otaFailed,
        ) { _, _ -> true }
        assertFalse("damaged OTA raster must refuse to publish preview", otaOk)
        assertTrue("damaged OTA raster must flag otaIntegrityFailed for embedded fallback", otaFailed.get())
        assertNull("damaged OTA preview must not be stamped", Store.previewStamp(context, "broken-ota", Widgets.PREVIEW_HOME))

        // Inline privacy:"private" inside a public paragraph also triggers separate keyguard + home previews.
        val inlinePrivateRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":60,"privacy":"public","background":{"m":3,"a":100},
            "children":[{"x":4,"y":4,"w":100,"h":20,"privacy":"public","lines":[
                {"text":"Balance: $900","x":0,"top":0,"height":16,"baseline":12,"width":100,"rtl":false,
                 "runs":[
                     {"start":0,"end":9,"x":0,"width":55,"size":14,"color":{"m":4,"a":100}},
                     {"start":9,"end":13,"x":55,"width":45,"size":14,"color":{"m":4,"a":100},"privacy":"private"}
                 ]}]}]}"""))
        val published = mutableListOf<Int>()
        val okPreview = Widgets.publishPreviewForRoot(
            context, "sens", "dev.exact.app.WidgetSens", SizeF(152f, 92f),
            inlinePrivateRoot, "stamp-sens", 1_000L,
        ) { category, _ ->
            published.add(category)
            true
        }
        assertTrue(okPreview)
        assertEquals(
            listOf(AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD, AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN),
            published,
        )
    }

    @Test
    fun store_preserves_embedded_across_ota_mismatch_and_configure_clears_wrong_parent_on_load() {
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-1") }
        val store = Store(context, "ota-fallback-kind")
        val tl = Timeline.admit("""[{"date":1000,"props":{"v":1}}]""")
        store.keep("default", "embedded", "rev-1", tl, 900_000.0)
        // Querying with an unloadable OTA genKey returns null WITHOUT deleting the cached `"embedded"` timeline.
        assertNull(store.timeline("default", "gen-unloadable", "rev-1"))
        assertNotNull(store.timeline("default", "embedded", "rev-1"))
        // Store revision mismatch DOES evict the stale cache file.
        assertNull(store.timeline("default", "embedded", "rev-2"))
        assertNull(store.timeline("default", "embedded", "rev-1"))

        // Configure clears a saved child published under a different parent on initial load and saves canonicalized JSON.
        val prevLoader = Configure.entityLoader
        Configure.entityLoader = java.util.concurrent.Executor { it.run() }
        try {
            val comp = registerTestProvider(Provider::class.java.name, "scoped-save")
            val manager = AppWidgetManager.getInstance(context)
            val id = 89
            Shadows.shadowOf(manager).addBoundWidget(id, AppWidgetProviderInfo().apply { provider = comp })
            Row.testRows = listOf(
                Row.parse(JSONObject("""{"kind":"scoped-save","title":"Scoped","configuration":{"parameters":[
                    {"name":"shelf","type":"entity","title":"Shelf","entity":"shelf","entityTitle":"Shelf"},
                    {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book","within":"shelf"}
                ]}}""")),
            )
            File(context.filesDir, "exact-content-index.json").writeText(
                """{"entries":[
                    {"kind":"shelf","id":"s1","title":"Sci-Fi"},
                    {"kind":"shelf","id":"s2","title":"History"},
                    {"kind":"book","id":"b1","title":"Dune","within":["s1"]}
                ]}""",
            )
            // Saved draft has book b1 (belongs to s1) paired with shelf s2 -> cleared on load and canonicalized on Save.
            assertTrue(Store.configure(context, id, JSONObject("""{"shelf":"s2","book":"b1"}""")))
            val intent = Intent(context, Configure::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
            val controller = Robolectric.buildActivity(Configure::class.java, intent).create().start().resume()
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            val okButton = allViews(controller.get().window.decorView)
                .filterIsInstance<android.widget.Button>()
                .first { it.text.toString() == context.getString(android.R.string.ok) }
            okButton.performClick()
            val saved = JSONObject(Store.configuration(context, id)!!)
            assertEquals("s2", saved.getString("shelf"))
            assertTrue("incompatible published child must be cleared to null", saved.isNull("book"))
            controller.pause().stop().destroy()
        } finally {
            Configure.entityLoader = prevLoader
        }

        // Configure refuses Save on a scoped entity widget before entityLoader finishes publishing entities.
        val deferredTasks = ArrayList<Runnable>()
        val prevLoader2 = Configure.entityLoader
        Configure.entityLoader = java.util.concurrent.Executor { deferredTasks.add(it) }
        try {
            val comp = registerTestProvider(Provider::class.java.name, "scoped-gate")
            val manager = AppWidgetManager.getInstance(context)
            val id = 90
            Shadows.shadowOf(manager).addBoundWidget(id, AppWidgetProviderInfo().apply { provider = comp })
            Row.testRows = listOf(
                Row.parse(JSONObject("""{"kind":"scoped-gate","title":"Scoped","configuration":{"parameters":[
                    {"name":"shelf","type":"entity","title":"Shelf","entity":"shelf","entityTitle":"Shelf"},
                    {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book","within":"shelf"}
                ]}}""")),
            )
            assertTrue(Store.configure(context, id, JSONObject("""{"shelf":"s2","book":"b1"}""")))
            val intent = Intent(context, Configure::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
            val controller = Robolectric.buildActivity(Configure::class.java, intent).create().start().resume()
            val okButton = allViews(controller.get().window.decorView)
                .filterIsInstance<android.widget.Button>()
                .first { it.text.toString() == context.getString(android.R.string.ok) }
            okButton.performClick()
            assertFalse("Save before entities load must not finish Activity with RESULT_OK", controller.get().isFinishing)
            // Once entities finish loading, Save succeeds and clears incompatible child.
            deferredTasks.forEach { it.run() }
            Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            okButton.performClick()
            assertTrue("Save after entities load must finish Activity", controller.get().isFinishing)
            assertTrue(JSONObject(Store.configuration(context, id)!!).isNull("book"))
            controller.pause().stop().destroy()
        } finally {
            Configure.entityLoader = prevLoader2
        }

        // OTA retry timeout preserves cached `"embedded"` offline timeline AND records per-gen backoff due time.
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-ota-1") }
        val otaStore = Store(context, "ota-retry-preserve")
        val offlineTl = Timeline.admit("""[{"date":1000,"props":{"v":"offline"}}]""")
        assertTrue(otaStore.keep("default", "embedded", "rev-ota-1", offlineTl, 900_000.0))
        assertTrue(otaStore.retry("default", "gen-ota-v2", "rev-ota-1", 2_000_000.0, emptyTimeline = false))
        assertNotNull("OTA timeout retry must NOT overwrite cached embedded offline timeline", otaStore.timeline("default", "embedded", "rev-ota-1"))
        assertEquals("OTA retry backoff must persist for gen-ota-v2", 2_000_000.0, otaStore.due("default", "gen-ota-v2", "rev-ota-1"), 0.0)
        assertEquals("embedded due time stays intact alongside OTA retry backoff", 900_000.0, otaStore.due("default", "embedded", "rev-ota-1"), 0.0)

        // Durable empty invalidation blocks stale entry across restarts until superseded by a new entry UUID.
        val oldEntry = otaStore.entryId("default", "embedded", "rev-ota-1")
        assertNotNull(oldEntry)
        assertTrue(otaStore.markInvalidated("default", "embedded", "rev-ota-1", oldEntry))
        assertTrue(otaStore.isInvalidated("default", "embedded", "rev-ota-1"))
        val replacedTl = Timeline.admit("""[{"date":2000,"props":{"v":"fresh"}}]""")
        assertTrue(otaStore.keep("default", "embedded", "rev-ota-1", replacedTl, 1_500_000.0))
        assertFalse("new entry UUID supersedes durable invalidation marker", otaStore.isInvalidated("default", "embedded", "rev-ota-1"))

        // Overlapping Store.move (10->11, 11->12) preserves both configs with no stray .tmp files.
        assertTrue(Store.configure(context, 10, JSONObject("""{"slot":"A"}""")))
        assertTrue(Store.configure(context, 11, JSONObject("""{"slot":"B"}""")))
        Store.move(context, intArrayOf(10, 11), intArrayOf(11, 12))
        assertEquals("A", JSONObject(Store.configuration(context, 11)!!).getString("slot"))
        assertEquals("B", JSONObject(Store.configuration(context, 12)!!).getString("slot"))
        assertTrue(storeDir.listFiles { f -> f.name.endsWith(".tmp") }.orEmpty().isEmpty())

        // Injected failure on the 2nd staging move in an overlapping restore (10->11, 11->12) rolls back 10 without overwriting 11.
        assertTrue(Store.configure(context, 20, JSONObject("""{"slot":"First"}""")))
        assertTrue(Store.configure(context, 21, JSONObject("""{"slot":"Second"}""")))
        val prevStageMover = Store.stageMover
        var stageCalls = 0
        Store.stageMover = { src, dst ->
            stageCalls++
            if (src.name == "configuration-21.json") false else prevStageMover(src, dst)
        }
        try {
            Store.move(context, intArrayOf(20, 21), intArrayOf(21, 22))
        } finally {
            Store.stageMover = prevStageMover
        }
        assertTrue("stageMover must have been invoked", stageCalls >= 2)
        assertEquals("20 must be rolled back intact after 21 failed to stage", "First", JSONObject(Store.configuration(context, 20)!!).getString("slot"))
        assertEquals("21 must NOT be overwritten by staged 20 when 21 failed to stage", "Second", JSONObject(Store.configuration(context, 21)!!).getString("slot"))
        assertNull("22 must not receive a partial write after rollback", Store.configuration(context, 22))
    }

    @Test
    fun round7_config_save_eviction_expired_tick_rearm_and_ota_raster_timeout() {
        val now = System.currentTimeMillis().toDouble()
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-r7") }
        val comp = registerTestProvider(StubProvider::class.java.name, "r7kind")
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val id = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 1).single()
        Row.testRows = listOf(
            Row.parse(JSONObject("""{"kind":"r7kind","title":"R7","configuration":{"parameters":[
                {"name":"mode","type":"enum","title":"Mode","default":"a","values":[{"value":"a","title":"A"},{"value":"b","title":"B"}]}
            ]}}""")),
        )
        val store = Store(context, "r7kind")
        val cfgA = Store.configKey("""{"mode":"a"}""")
        val cfgB = Store.configKey("""{"mode":"b"}""")
        assertTrue(store.keep(cfgA, "embedded", "rev-r7", Timeline.admit("""[{"date":${now.toLong()},"props":{"v":1}}]"""), now + 600_000.0))
        assertTrue(Store.configure(context, id, JSONObject("""{"mode":"a"}""")))
        val tokenA = Store.publishedToken(Store.cohort(context), "embedded", "rev-r7", cfgA)
        assertTrue(Store.savePublishedRevision(context, id, tokenA))
        Store.saveInstant(context, id, now - 5_000.0)

        // 1. Expired ACTION_TICK re-arms alarm for healthy kind with overdue countdown without evicting it.
        val shadowAlarms = Shadows.shadowOf(context.getSystemService(android.app.AlarmManager::class.java))
        val alarmsBefore = shadowAlarms.scheduledAlarms.size
        Widgets.evictIfInvalidated(context, "r7kind", rearmOnExpiry = true)
        assertEquals("healthy placement stays published on expired tick", tokenA, Store.publishedRevision(context, id))
        assertTrue("expired tick must re-arm alarm", shadowAlarms.scheduledAlarms.size > alarmsBefore)

        // 2. Changing saved config without changing revision invalidates placement on expired broadcast via configKey in token.
        assertTrue(Store.configure(context, id, JSONObject("""{"mode":"b"}""")))
        assertNotEquals(cfgA, cfgB)
        Widgets.evictIfInvalidated(context, "r7kind")
        assertEquals("config-only edit must evict old config on expired broadcast", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, id))

        // 3. OTA raster timeout sets timedOut without flagging otaIntegrityFailed.
        val root = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,"image":{"src":"assets/hero.png","fit":"cover"}}"""))
        val otaFailed = java.util.concurrent.atomic.AtomicBoolean(false)
        val timedOut = java.util.concurrent.atomic.AtomicBoolean(false)
        val views = Widgets.inflateWithinBudget(
            context = context,
            links = Widgets.links(context, "r7kind", comp.className, id),
            now = now,
            elapsed = android.os.SystemClock.elapsedRealtime(),
            appId = null,
            sizes = listOf(SizeF(80f, 40f)),
            roots = listOf(root),
            assetRoots = listOf(storeDir),
            otaAssetReader = { _, _ -> Painter.OtaAssetResult.TimedOut },
            otaIntegrityFailed = otaFailed,
            timedOut = timedOut,
        )
        assertNull("timed-out OTA raster inflation returns null", views)
        assertTrue("timedOut flag must be set", timedOut.get())
        assertFalse("OTA raster timeout must NOT flag cohort integrity failure", otaFailed.get())
    }

    @Test
    fun round8_durable_invalidation_ota_mismatch_siblings_ninth_retry_and_atomic_move() {
        val now = System.currentTimeMillis().toDouble()
        val cohort = Store.cohort(context)
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-r8") }

        // 1. OTA gen mismatch does NOT delete embedded invalidation marker, and missing cache keeps marker active
        //    so sibling placements sharing a config are BOTH evicted in evictIfInvalidated.
        val store = Store(context, "clearedkind")
        val tl = Timeline.admit("""[{"date":${now.toLong()},"props":{"n":1}}]""")
        assertTrue(store.keep("default", "embedded", "rev-r8", tl, now + 600_000.0))
        val oldEntry = store.entryId("default", "embedded", "rev-r8")
        assertTrue(store.markInvalidated("default", "embedded", "rev-r8", oldEntry))

        // Checking another generation (OTA "gen-a") returns false WITHOUT erasing the embedded marker.
        assertFalse(store.isInvalidated("default", "gen-a", "rev-r8"))
        assertTrue("rollback to embedded must still see durable marker", store.isInvalidated("default", "embedded", "rev-r8"))

        // Deleting cache while marker exists keeps marker active across sibling placements.
        assertTrue(store.delete("default"))
        assertTrue("missing cache must keep durable invalidation marker active", store.isInvalidated("default", "embedded", "rev-r8"))
        assertTrue("second check must still see durable marker", store.isInvalidated("default", "embedded", "rev-r8"))

        registerTestProvider(StubProvider::class.java.name, "clearedkind")
        val shadowManager = Shadows.shadowOf(AppWidgetManager.getInstance(context))
        val ids = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 2)
        val token = Store.publishedToken(cohort, "embedded", "rev-r8", "default")
        Store.savePublishedRevision(context, ids[0], token)
        Store.savePublishedRevision(context, ids[1], token)

        Widgets.evictIfInvalidated(context, "clearedkind")
        assertEquals("first sibling evicted", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[0]))
        assertEquals("second sibling ALSO evicted", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[1]))
        assertTrue("marker stays active until empty:true or replacement entry is persisted", store.isInvalidated("default", "embedded", "rev-r8"))

        assertTrue(store.retry("default", "embedded", "rev-r8", now + Timeline.RETRY, emptyTimeline = true))
        assertFalse("persisting empty:true clears durable marker", store.isInvalidated("default", "embedded", "rev-r8"))

        // 2. Ninth configuration preserves its 15-minute retry backoff and empty state alongside 8 cached timelines.
        val nineStore = Store(context, "ninekind")
        for (i in 1..Store.MAX_CONFIGS) {
            assertTrue(nineStore.keep("cfg-$i", "embedded", "rev-r8", tl, now + 600_000.0))
        }
        val ninthDue = now + Timeline.RETRY
        assertTrue(nineStore.retry("cfg-9", "embedded", "rev-r8", ninthDue, emptyTimeline = true))
        assertTrue("9th config empty state must survive alongside 8 cached timelines", nineStore.isEmptyTimeline("cfg-9", "embedded", "rev-r8"))
        assertEquals(ninthDue, nineStore.due("cfg-9", "embedded", "rev-r8"), 1.0)
        for (i in 1..Store.MAX_CONFIGS) {
            assertNotNull("cached timeline cfg-$i must remain intact", nineStore.timeline("cfg-$i", "embedded", "rev-r8"))
        }

        // 3. Overlapping Store.move (30->31, 31->32) rolls back slot 31 AND all three series when destination write 2 fails.
        assertTrue(Store.configure(context, 30, JSONObject("""{"slot":"A"}""")))
        assertTrue(Store.configure(context, 31, JSONObject("""{"slot":"B"}""")))
        Store.saveInstant(context, 30, 1000.0)
        Store.saveInstant(context, 31, 2000.0)
        Store.savePublishedRevision(context, 30, "pub-A")
        Store.savePublishedRevision(context, 31, "pub-B")
        val prevCommitMover = Store.commitMover
        Store.commitMover = { src, dst ->
            if (dst.name == "configuration-32.json") false else prevCommitMover(src, dst)
        }
        try {
            assertFalse(Store.move(context, intArrayOf(30, 31), intArrayOf(31, 32)))
        } finally {
            Store.commitMover = prevCommitMover
        }
        assertEquals("A", JSONObject(Store.configuration(context, 30)!!).getString("slot"))
        assertEquals("slot 31 must be restored to B after 31->32 commit failed", "B", JSONObject(Store.configuration(context, 31)!!).getString("slot"))
        assertNull("slot 32 must remain absent after rollback", Store.configuration(context, 32))
        assertEquals(1000.0, Store.instant(context, 30)!!, 0.1)
        assertEquals(2000.0, Store.instant(context, 31)!!, 0.1)
        assertNull(Store.instant(context, 32))
        assertEquals("pub-A", Store.publishedRevision(context, 30))
        assertEquals("pub-B", Store.publishedRevision(context, 31))
        assertNull(Store.publishedRevision(context, 32))
        assertTrue(storeDir.listFiles { f -> f.name.endsWith(".tmp") }.orEmpty().isEmpty())

        // 4. Persistent restore journal retains the (30->31, 31->32) mapping and completes cleanly once disk recovers.
        assertTrue("pending-restore journal must exist after failed move", File(storeDir, "pending-restore.json").isFile)
        assertTrue("recoverPendingRestore completes persisted restore mapping", Store.recoverPendingRestore(context))
        assertFalse("pending-restore journal deleted after completion", File(storeDir, "pending-restore.json").exists())
        assertNull("vacated slot 30 removed after recovery", Store.configuration(context, 30))
        assertEquals("A", JSONObject(Store.configuration(context, 31)!!).getString("slot"))
        assertEquals("B", JSONObject(Store.configuration(context, 32)!!).getString("slot"))
        assertEquals(1000.0, Store.instant(context, 31)!!, 0.1)
        assertEquals(2000.0, Store.instant(context, 32)!!, 0.1)
        assertEquals("pub-A", Store.publishedRevision(context, 31))
        assertEquals("pub-B", Store.publishedRevision(context, 32))

        // 5. Legacy pre-platform <kind>.json and .invalid-<kind>.txt files are removed on Store init / clearKind,
        //    while reserved platform stems (generation, pending-restore, configuration-*) never delete live state.
        val legacyTimeline = File(storeDir, "legacykind.json").apply { writeText("""{"secret":"account-a"}""") }
        val legacyInvalid = File(storeDir, ".invalid-legacykind.txt").apply { writeText("old") }
        Store.clearKind(context, "legacykind")
        assertFalse("legacy timeline file must be cleaned on upgrade/clear", legacyTimeline.exists())
        assertFalse("legacy invalidation file must be cleaned on upgrade/clear", legacyInvalid.exists())

        val liveGen = File(storeDir, "generation.json").apply { writeText("""{"apk":"c1","dir":"/tmp/gen"}""") }
        val liveRestore = File(storeDir, "pending-restore.json").apply { writeText("""[]""") }
        val liveCfg = File(storeDir, "configuration-42.json").apply { writeText("""{"slot":"keep"}""") }
        Store(context, "generation")
        Store(context, "pending-restore")
        Store(context, "configuration-42")
        assertTrue("kind='generation' must never delete live generation.json", liveGen.isFile)
        assertTrue("kind='pending-restore' must never delete live pending-restore.json", liveRestore.isFile)
        assertTrue("kind='configuration-42' must never delete live configuration-42.json", liveCfg.isFile)
        liveGen.delete(); liveRestore.delete(); liveCfg.delete()

        // 6. Corrupt/unreadable pending-restore.json fails closed: recoverPendingRestore and move both return false,
        //    Configure refuses to edit/save, and evictIfInvalidated keeps Store files untouched.
        val corruptJournal = File(storeDir, "pending-restore.json").apply { writeText("{corrupt-not-array") }
        Store.savePublishedRevision(context, ids[0], "pub-preserve")
        Store.saveInstant(context, ids[0], 123_456.0)
        assertFalse("corrupt journal must fail recoverPendingRestore", Store.recoverPendingRestore(context))
        assertFalse("corrupt journal must refuse Store.move overwrite", Store.move(context, intArrayOf(1), intArrayOf(2)))
        assertEquals("{corrupt-not-array", corruptJournal.readText())
        Store.clearRetryState(context, "clearedkind")
        Store.clearUnpersistedRestoresForTests()
        Widgets.evictIfInvalidated(context, "clearedkind")
        assertEquals("evictIfInvalidated must not overwrite published token while restore fails", "pub-preserve", Store.publishedRevision(context, ids[0]))
        assertEquals(123_456.0, Store.instant(context, ids[0])!!, 0.1)
        val cfgController = Robolectric.buildActivity(
            Configure::class.java,
            Intent(context, Configure::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, ids[0]),
        ).create()
        assertTrue("Configure must fail closed when restore recovery fails", cfgController.get().isFinishing)
        val cfgShadow = Shadows.shadowOf(cfgController.get())
        assertEquals(android.app.Activity.RESULT_CANCELED, cfgShadow.resultCode)
        assertEquals(
            "Configure cancel on pending restore must keep EXTRA_APPWIDGET_ID so launchers can reclaim the ID",
            ids[0],
            cfgShadow.resultIntent?.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID),
        )
        corruptJournal.delete()
        Store.clearUnpersistedRestoresForTests()

        // 7. Deferred forget during pending restore: deleting new ID 41 while (40->41, 41->42) is still failing must
        //    NOT destroy source slot 41 (B); once disk recovers, B moves to 42 and new slot 41 is deleted.
        assertTrue(Store.configure(context, 40, JSONObject("""{"slot":"A"}""")))
        assertTrue(Store.configure(context, 41, JSONObject("""{"slot":"B"}""")))
        val prevCommit2 = Store.commitMover
        Store.commitMover = { _, _ -> false }
        try {
            assertFalse(Store.move(context, intArrayOf(40, 41), intArrayOf(41, 42)))
            // Delete new ID 41 while (40->41, 41->42) is still failing: must NOT destroy old slot 41 (B)!
            Store.forget(context, 41)
            assertEquals("pending forget must not delete source slot 41 before 41->42 runs", "B", JSONObject(Store.configuration(context, 41)!!).getString("slot"))
        } finally {
            Store.commitMover = prevCommit2
        }
        assertTrue("recoverPendingRestore moves B->42 and then forgets new slot 41", Store.recoverPendingRestore(context))
        assertNull("vacated slot 40 removed", Store.configuration(context, 40))
        assertNull("deferred forget removed new slot 41 after move", Store.configuration(context, 41))
        assertEquals("source slot 41 (B) safely migrated to slot 42", "B", JSONObject(Store.configuration(context, 42)!!).getString("slot"))

        // 8. Crash after Phase 3 before pending-restore.json pops (op="committing" with intact .restore-<tok>/) replays
        //    idempotently without wiping restored destinations; missing stageDir, missing recorded staged file, or
        //    non-integer JSON numbers (e.g. 1.5) all fail closed without touching existing slots.
        val crashToken = "crash-replay-tok"
        val crashStage = File(storeDir, ".restore-$crashToken").apply { mkdirs() }
        File(crashStage, "src-0-0").writeText("""{"slot":"RestoredA"}""")
        File(storeDir, "configuration-50.json").delete() // vacated source already removed in Phase 3
        File(storeDir, "configuration-51.json").writeText("""{"slot":"RestoredA"}""")
        File(storeDir, "pending-restore.json").writeText("""[{"token":"$crashToken","phase":"committing","old":[50],"new":[51],"staged":["0:0"]}]""")
        assertTrue("idempotent Phase 2 replay from intact stageDir succeeds", Store.recoverPendingRestore(context))
        assertEquals("RestoredA", JSONObject(Store.configuration(context, 51)!!).getString("slot"))
        assertFalse("stageDir deleted after journal pop", crashStage.exists())
        // Missing recorded staged file inside an existing stageDir must fail closed instead of clearing slot 51.
        val missingFileStage = File(storeDir, ".restore-missing-file-tok").apply { mkdirs() }
        File(storeDir, "pending-restore.json").writeText("""[{"token":"missing-file-tok","phase":"committing","old":[50],"new":[51],"staged":["0:0"]}]""")
        assertFalse("missing recorded staged file must fail closed", Store.recoverPendingRestore(context))
        assertEquals("slot 51 must NOT be cleared when recorded staged file is missing", "RestoredA", JSONObject(Store.configuration(context, 51)!!).getString("slot"))
        missingFileStage.deleteRecursively()
        // Missing stageDir on a committing op must fail closed rather than re-staging and wiping slot 51.
        File(storeDir, "pending-restore.json").writeText("""[{"token":"missing-stage-tok","phase":"committing","old":[50],"new":[51],"staged":["0:0"]}]""")
        assertFalse("committing entry without stageDir must fail closed", Store.recoverPendingRestore(context))
        assertEquals("slot 51 must NOT be wiped when committing stageDir is missing", "RestoredA", JSONObject(Store.configuration(context, 51)!!).getString("slot"))
        // Non-integer JSON numbers in old/new/forgetAfter and non-canonical staged keys ("00:0") must fail closed.
        File(storeDir, "pending-restore.json").writeText("""[{"token":"float-tok","phase":"pending","old":[50],"new":[52],"forgetAfter":[51.5]}]""")
        assertFalse("float forgetAfter in journal must fail closed", Store.recoverPendingRestore(context))
        assertEquals("slot 51 must NOT be deleted by float 51.5", "RestoredA", JSONObject(Store.configuration(context, 51)!!).getString("slot"))
        val nonCanonStage = File(storeDir, ".restore-noncanon-tok").apply { mkdirs() }
        File(nonCanonStage, "src-0-0").writeText("""{"slot":"RestoredA"}""")
        File(storeDir, "pending-restore.json").writeText("""[{"token":"noncanon-tok","phase":"committing","old":[50],"new":[51],"staged":["00:0"]}]""")
        assertFalse("non-canonical staged key '00:0' must fail closed", Store.recoverPendingRestore(context))
        assertEquals("slot 51 must NOT be cleared by malformed staged key", "RestoredA", JSONObject(Store.configuration(context, 51)!!).getString("slot"))
        nonCanonStage.deleteRecursively()
        File(storeDir, "pending-restore.json").delete()

        // 9. Store.enqueueMove durably writes pending-restore.json before worker runs so Store.configure cannot
        //    overwrite a pending restore target while the worker is busy.
        assertTrue(Store.configure(context, 60, JSONObject("""{"slot":"Old60"}""")))
        assertTrue(Store.enqueueMove(context, intArrayOf(60), intArrayOf(61)))
        assertTrue("enqueueMove must persist pending-restore.json synchronously", File(storeDir, "pending-restore.json").isFile)
        // Store.configure atomically drains pending restore first under restoreLock before writing slot 61.
        assertTrue(Store.configure(context, 61, JSONObject("""{"slot":"UserEdit61"}""")))
        assertNull("vacated slot 60 drained before configure saved slot 61", Store.configuration(context, 60))
        assertEquals("UserEdit61", JSONObject(Store.configuration(context, 61)!!).getString("slot"))
        assertFalse("journal cleared after atomic drain", File(storeDir, "pending-restore.json").exists())

        // 10. FIFO delete->restore ordering: enqueueForget(70) followed by enqueueMove(70->71) must delete slot 70
        //     first and NEVER copy the deleted widget's configuration onto slot 71.
        assertTrue(Store.configure(context, 70, JSONObject("""{"slot":"Deleted70"}""")))
        assertTrue(Store.enqueueForget(context, intArrayOf(70)))
        assertTrue(Store.enqueueMove(context, intArrayOf(70), intArrayOf(71)))
        assertTrue(Store.recoverPendingRestore(context))
        assertNull("slot 70 deleted first", Store.configuration(context, 70))
        assertNull("deleted slot 70 must never be copied to slot 71", Store.configuration(context, 71))

        // 11. Directory-sync failure fails closed (preserving stageDir until syncDir succeeds), and failed initial
        //     enqueueMove buffers + deduplicates by token once flushed and completed.
        assertTrue(Store.configure(context, 72, JSONObject("""{"slot":"Keep72"}""")))
        val prevSyncer = Store.dirSyncer
        try {
            Store.dirSyncer = { false }
            assertFalse("failed dir sync during enqueueMove returns false and buffers op", Store.enqueueMove(context, intArrayOf(72), intArrayOf(73), token = "tok-dedupe-72"))
            assertTrue("unpersisted restore stays buffered in memory", Store.hasUnpersistedRestores())
            assertFalse("recoverPendingRestore fails closed while dirSyncer fails", Store.recoverPendingRestore(context))
            // Unblock syncDir: buffered op flushes, migrates 72->73, and records token for idempotent retry dedupe.
            Store.dirSyncer = prevSyncer
            assertTrue(Store.recoverPendingRestore(context))
            assertFalse(Store.hasUnpersistedRestores())
            assertNull(Store.configuration(context, 72))
            assertEquals("Keep72", JSONObject(Store.configuration(context, 73)!!).getString("slot"))
            // Replaying the same completed token after a new config at 72 must be an idempotent no-op.
            assertTrue(Store.configure(context, 72, JSONObject("""{"slot":"Fresh72"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(72), intArrayOf(73), token = "tok-dedupe-72"))
            assertTrue(Store.recoverPendingRestore(context))
            assertEquals("completed restore token must not replay over slot 73", "Keep72", JSONObject(Store.configuration(context, 73)!!).getString("slot"))
            assertEquals("slot 72 untouched on deduped replay", "Fresh72", JSONObject(Store.configuration(context, 72)!!).getString("slot"))

            // Failing syncDir specifically on journal unlink must preserve .restore-<tok>/ until syncDir recovers.
            val stageTok = "sync-fail-pop"
            val popStage = File(storeDir, ".restore-$stageTok").apply { mkdirs() }
            File(popStage, "src-0-0").writeText("""{"slot":"Synced74"}""")
            File(storeDir, "pending-restore.json").writeText("""[{"token":"$stageTok","phase":"committing","old":[74],"new":[75],"staged":["0:0"]}]""")
            val journalFile = File(storeDir, "pending-restore.json")
            var unlinkSyncFailed = false
            Store.dirSyncer = { d ->
                // Fail the very first syncDir after pending-restore.json is unlinked.
                if (!unlinkSyncFailed && !journalFile.exists()) {
                    unlinkSyncFailed = true
                    false
                } else {
                    prevSyncer(d)
                }
            }
            assertFalse("failed syncDir on journal unlink must fail recovery", Store.recoverPendingRestore(context))
            assertTrue("unlink sync hook fired", unlinkSyncFailed)
            assertTrue("stageDir must remain intact until journal unlink dir sync succeeds", popStage.isDirectory)
            Store.dirSyncer = prevSyncer
            assertTrue("once dir sync succeeds, orphan stageDir cleans up cleanly", Store.recoverPendingRestore(context))
            assertFalse("stageDir cleaned up after successful dir sync", popStage.exists())
            assertEquals("Synced74", JSONObject(Store.configuration(context, 75)!!).getString("slot"))

            // 12. Process death after enqueueMove rename succeeds but syncDir fails: recovery still records the
            //     completed token so a late ACTION_RESTORE_RETRY cannot replay against empty slot 80 and wipe 81.
            assertTrue(Store.configure(context, 80, JSONObject("""{"slot":"Keep80"}""")))
            Store.dirSyncer = { false }
            assertFalse(Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
            // Simulate process death losing in-memory unpersistedRestores while pending-restore.json is already on disk.
            Store.clearUnpersistedRestoresForTests()
            Store.dirSyncer = prevSyncer
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(Store.configuration(context, 80))
            assertEquals("Keep80", JSONObject(Store.configuration(context, 81)!!).getString("slot"))
            // Late retry with now-empty source 80 must be deduplicated by completed-restores.json and NEVER wipe 81.
            assertTrue(Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
            assertTrue(Store.recoverPendingRestore(context))
            assertEquals("late retry after process death must not wipe slot 81", "Keep80", JSONObject(Store.configuration(context, 81)!!).getString("slot"))

            // 13. Commit-point syncDir failure after Files.move writes "committing" must preserve .restore-<tok>/
            //     so subsequent forward recovery succeeds rather than permanently bricking recovery.
            assertTrue(Store.configure(context, 82, JSONObject("""{"slot":"Commit82"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(82), intArrayOf(83), token = "tok-commit-sync-82"))
            var failedCommitSync = false
            Store.dirSyncer = { d ->
                val text = if (journalFile.isFile) journalFile.readText() else ""
                if (!failedCommitSync && text.contains(""""phase":"committing"""")) {
                    failedCommitSync = true
                    false
                } else {
                    prevSyncer(d)
                }
            }
            assertFalse("commit-point syncDir failure fails recovery", Store.recoverPendingRestore(context))
            assertTrue("commit-point sync failure hook fired", failedCommitSync)
            assertTrue("stageDir must remain intact after commit-point syncDir failure", File(storeDir, ".restore-tok-commit-sync-82").isDirectory)
            Store.dirSyncer = prevSyncer
            assertTrue("forward recovery succeeds with intact stageDir", Store.recoverPendingRestore(context))
            assertNull(Store.configuration(context, 82))
            assertEquals("Commit82", JSONObject(Store.configuration(context, 83)!!).getString("slot"))

            // 14. Phase 2 commitMover failure AFTER overwriting destination target (e.g. failed syncDir) must roll
            //     back the failing target from its backup rather than leaving a swapped slot corrupted.
            assertTrue(Store.configure(context, 84, JSONObject("""{"slot":"SwapA"}""")))
            assertTrue(Store.configure(context, 85, JSONObject("""{"slot":"SwapB"}""")))
            val prevCommit3 = Store.commitMover
            try {
                var overwriteThenFail = false
                Store.commitMover = { src, dst ->
                    if (!overwriteThenFail && dst.name == "configuration-85.json") {
                        overwriteThenFail = true
                        prevCommit3(src, dst)
                        false // Simulate Files.move succeeding on disk followed by syncDir returning false.
                    } else {
                        prevCommit3(src, dst)
                    }
                }
                assertFalse(Store.move(context, intArrayOf(84, 85), intArrayOf(85, 84)))
                assertTrue(overwriteThenFail)
                assertEquals("slot 84 restored on rollback", "SwapA", JSONObject(Store.configuration(context, 84)!!).getString("slot"))
                assertEquals("failing target slot 85 restored from backup on rollback", "SwapB", JSONObject(Store.configuration(context, 85)!!).getString("slot"))
            } finally {
                Store.commitMover = prevCommit3
            }
            assertTrue(Store.recoverPendingRestore(context))
            assertEquals("SwapB", JSONObject(Store.configuration(context, 84)!!).getString("slot"))
            assertEquals("SwapA", JSONObject(Store.configuration(context, 85)!!).getString("slot"))

            // 15. Failed enqueueForget (disk full before rename) immediately deletes unreferenced slot 86 so a
            //     restarted process's onRestored(86->87) cannot resurrect it, while preserving slot 88 referenced by
            //     an earlier pending move (88->89).
            assertTrue(Store.configure(context, 86, JSONObject("""{"slot":"Secret86"}""")))
            Store.dirSyncer = { false }
            assertFalse(Store.enqueueForget(context, intArrayOf(86), token = "tok-forget-fail-86"))
            assertNull("failed enqueueForget must immediately unlink unreferenced slot 86", Store.configuration(context, 86))
            // Simulate process death where pending-restore.json wasn't written and a new process sees onRestored(86->87).
            Store.clearUnpersistedRestoresForTests()
            journalFile.delete()
            Store.dirSyncer = prevSyncer
            assertTrue(Store.move(context, intArrayOf(86), intArrayOf(87)))
            assertNull("deleted slot 86 cannot be resurrected into slot 87", Store.configuration(context, 87))

            assertTrue(Store.configure(context, 88, JSONObject("""{"slot":"MoveSource88"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(88), intArrayOf(89), token = "tok-keep-source-88"))
            Store.dirSyncer = { false }
            assertFalse(Store.enqueueForget(context, intArrayOf(88), token = "tok-forget-after-88"))
            assertEquals("slot 88 referenced by earlier pending move must not be prematurely unlinked", "MoveSource88", JSONObject(Store.configuration(context, 88)!!).getString("slot"))
            Store.dirSyncer = prevSyncer
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(Store.configuration(context, 88))
            assertEquals("MoveSource88", JSONObject(Store.configuration(context, 89)!!).getString("slot"))

            // 16. Corrupt / dangling-symlink / directory / trailing-garbage completed-restores.json and
            //     pending-restore.json all fail closed without wiping slots.
            val completedFile = File(storeDir, "completed-restores.json")
            completedFile.writeText("{corrupt-json")
            assertFalse("corrupt completed-restores must fail closed in isRestoreTokenPersistedOrDone", Store.isRestoreTokenPersistedOrDone(context, "tok-death-80"))
            assertFalse("corrupt completed-restores must fail closed in enqueueMove", Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
            assertFalse("corrupt completed-restores must fail closed in recoverPendingRestore", Store.recoverPendingRestore(context))
            assertEquals("slot 81 untouched while completed-restores.json is corrupt", "Keep80", JSONObject(Store.configuration(context, 81)!!).getString("slot"))
            Store.clearUnpersistedRestoresForTests()
            // Trailing content and JSON comments (which Android JSONTokener normally ignores) must fail closed on both files.
            completedFile.writeText("""[{"t":"tok-death-80","at":1}] trailing-junk""")
            assertFalse("trailing junk in completed-restores must fail closed", Store.isRestoreTokenPersistedOrDone(context, "tok-death-80"))
            assertFalse("trailing junk in completed-restores must fail enqueueMove", Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
            Store.clearUnpersistedRestoresForTests()
            // Strict RFC 8259 rejection on completed-restores.json (comments, single quotes, unquoted keys,
            // semicolons, invalid escapes like \q, leading-zero/octal numbers like 010).
            for (malformedLedger in listOf(
                "[/* damaged */]",
                "[// damaged\n]",
                "[# damaged\n]",
                """[{'t':'a"','at':1} /* damaged */]""",
                """[{t:"tok-death-80",at:1}]""",
                """[{"t":"tok-death-80";"at":1}]""",
                """[{"t":"tok-\q","at":1}]""",
                """[{"t":"tok-death-80","at":010}]""",
            )) {
                completedFile.writeText(malformedLedger)
                assertFalse("non-RFC-8259 ledger '$malformedLedger' must fail closed", Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
                Store.clearUnpersistedRestoresForTests()
            }
            // Strict RFC 8259 rejection on pending-restore.json using otherwise valid journal operations alongside
            // a valid completed ledger (so schema validation alone would have accepted them under a lenient parser).
            completedFile.writeText("[]")
            for (malformedJournal in listOf(
                "[/* damaged */]",
                "[// damaged\n]",
                "[# damaged\n]",
                """[{'token':'tok-sq','phase':'forget','ids':[888]}]""",
                """[{token:"tok-uq",phase:"forget",ids:[888]}]""",
                """[{"token":"tok-semi";"phase":"forget";"ids":[888]}]""",
                """[{"token":"tok-\q","phase":"forget","ids":[888]}]""",
                """[{"token":"tok-oct","phase":"forget","ids":[010]}]""",
            )) {
                journalFile.writeText(malformedJournal)
                assertFalse("non-RFC-8259 journal '$malformedJournal' must fail closed", Store.recoverPendingRestore(context))
                journalFile.delete()
            }
            // Directory at completed-restores.json must fail closed.
            completedFile.delete()
            assertTrue(completedFile.mkdir())
            assertFalse("directory at completed-restores must fail closed", Store.isRestoreTokenPersistedOrDone(context, "tok-death-80"))
            completedFile.delete()
            // Dangling symlink at completed-restores.json must fail closed (never treated as absent).
            Files.createSymbolicLink(completedFile.toPath(), File(storeDir, "nonexistent-target").toPath())
            assertFalse("dangling symlink at completed-restores must fail closed", Store.isRestoreTokenPersistedOrDone(context, "tok-death-80"))
            assertFalse("dangling symlink at completed-restores must fail enqueueMove", Store.enqueueMove(context, intArrayOf(80), intArrayOf(81), token = "tok-death-80"))
            Store.clearUnpersistedRestoresForTests()
            Files.deleteIfExists(completedFile.toPath())
            // Trailing content and dangling symlink at pending-restore.json must also fail closed.
            journalFile.writeText("""[] trailing-junk""")
            assertFalse("trailing junk in pending-restore must fail recovery", Store.recoverPendingRestore(context))
            journalFile.delete()
            Files.createSymbolicLink(journalFile.toPath(), File(storeDir, "nonexistent-journal").toPath())
            assertFalse("dangling symlink at pending-restore must fail recovery", Store.recoverPendingRestore(context))
            Files.deleteIfExists(journalFile.toPath())

            // 17. Fresh onDeleted (isRetry=false) while completed-restores.json is unreadable (even with unrelated
            //     buffered ops in memory) immediately unlinks unreferenced slots, durably journals a move-DESTINATION
            //     forget behind its disk move, and leaves retried forget (isRetry=true) fail-closed.
            assertTrue(Store.configure(context, 92, JSONObject("""{"slot":"FreshDelete92"}""")))
            assertTrue(Store.configure(context, 94, JSONObject("""{"slot":"MoveRef94"}""")))
            assertTrue(Store.configure(context, 96, JSONObject("""{"slot":"RetryProtected96"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(94), intArrayOf(95), token = "tok-move-94"))
            completedFile.writeText("{unreadable")
            // Buffer an unrelated op in memory so unpersistedRestores is non-empty when fresh forget arrives.
            assertFalse(Store.enqueueMove(context, intArrayOf(300), intArrayOf(301), token = "tok-unrelated-buf"))
            assertTrue(Store.hasUnpersistedRestores())
            assertTrue("fresh unreferenced onDeleted succeeds durably even when completed-restores is corrupt", Store.enqueueForget(context, intArrayOf(92), isRetry = false))
            assertNull("fresh onDeleted must immediately unlink unreferenced slot 92", Store.configuration(context, 92))
            // Forget the DESTINATION (95) of pending move 94->95: must persist in pending-restore.json despite
            // unrelated buffered ops so 94->95 runs first and then 95 is forgotten (proving forget persisted!).
            assertTrue("fresh destination onDeleted persists behind pending move in pending-restore.json", Store.enqueueForget(context, intArrayOf(95), isRetry = false))
            assertEquals("slot 94 intact before move", "MoveRef94", JSONObject(Store.configuration(context, 94)!!).getString("slot"))
            assertFalse("retried forget must fail closed while completed-restores is unreadable", Store.enqueueForget(context, intArrayOf(96), token = "tok-retry-96", isRetry = true))
            assertEquals("slot 96 untouched by failed retry forget", "RetryProtected96", JSONObject(Store.configuration(context, 96)!!).getString("slot"))
            // Simulate process death losing unpersistedRestores, then recover ledger: 94->95 moves then 95 is deleted!
            completedFile.delete()
            Store.clearUnpersistedRestoresForTests()
            assertTrue(Store.recoverPendingRestore(context))
            assertNull("source slot 94 vacated by 94->95", Store.configuration(context, 94))
            assertNull("destination slot 95 deleted by durably journaled fresh forget after 94->95", Store.configuration(context, 95))
            assertTrue(Store.move(context, intArrayOf(92), intArrayOf(93)))
            assertNull("deleted slot 92 cannot resurrect into 93 after process death", Store.configuration(context, 93))

            // 18. Rollback unlink syncDir failure keeps committing journal & stageDir intact so forward recovery succeeds.
            assertTrue(Store.configure(context, 97, JSONObject("""{"slot":"RollbackSrc97"}""")))
            assertTrue(Store.configure(context, 99, JSONObject("""{"slot":"RollbackSrc99"}""")))
            val prevCommit4 = Store.commitMover
            try {
                var failRollbackUnlinkSync = false
                Store.commitMover = { src, dst ->
                    if (dst.name == "configuration-100.json") {
                        failRollbackUnlinkSync = true
                        false
                    } else {
                        prevCommit4(src, dst)
                    }
                }
                Store.dirSyncer = { d ->
                    if (failRollbackUnlinkSync) false else prevSyncer(d)
                }
                assertFalse(Store.move(context, intArrayOf(97, 99), intArrayOf(98, 100)))
                assertTrue(failRollbackUnlinkSync)
                assertTrue(
                    "failed syncDir after rollback unlink must preserve committing phase for forward recovery",
                    journalFile.isFile && journalFile.readText().contains(""""phase":"committing""""),
                )
            } finally {
                Store.commitMover = prevCommit4
                Store.dirSyncer = prevSyncer
            }
            assertTrue("forward recovery completes after rollback unlink sync failure", Store.recoverPendingRestore(context))
            assertEquals("RollbackSrc97", JSONObject(Store.configuration(context, 98)!!).getString("slot"))
            assertEquals("RollbackSrc99", JSONObject(Store.configuration(context, 100)!!).getString("slot"))

            // 19. Cross-process recovery cancels any armed payload retry PendingIntent immediately, and eviction
            //     above MAX_COMPLETED_TOKENS (64) enforces a wall-clock grace window so a single locked drain of
            //     70 ops cancels the lingering alarm WITHOUT evicting the token before an in-flight receiver runs.
            completedFile.delete()
            Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
            registerTestProvider(StubProvider::class.java.name, "evictkind")
            val providerName = StubProvider::class.java.name
            assertTrue(Store.configure(context, 101, JSONObject("""{"slot":"Survivor101"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(101), intArrayOf(102), token = "tok-cross-proc-101"))
            WidgetAssets.scheduleRestoreRetry(context, providerName, "tok-cross-proc-101", System.currentTimeMillis() + 60_000L, old = intArrayOf(101), new = intArrayOf(102))
            assertNotNull(WidgetAssets.restoreRetryIntent(context, providerName, "tok-cross-proc-101", create = false))
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(
                "cross-process recovery must cancel armed payload retry PendingIntent on completion",
                WidgetAssets.restoreRetryIntent(context, providerName, "tok-cross-proc-101", create = false),
            )
            assertEquals("Survivor101", JSONObject(Store.configuration(context, 102)!!).getString("slot"))
            // Re-arm PI (simulating crash between pop & cancel), then queue 70 ops and drain ALL 70 inside ONE
            // locked recoverPendingRestore call EVEN WITH graceMs = 0L: same-drain cancellation protection must
            // cancel the lingering PI AND keep tok-cross-proc-101 protected until AFTER restoreLock is released!
            Store.completedTokenGraceMsForTests = 0L
            WidgetAssets.scheduleRestoreRetry(context, providerName, "tok-cross-proc-101", System.currentTimeMillis() + 60_000L, old = intArrayOf(101), new = intArrayOf(102))
            for (i in 0 until 70) {
                assertTrue(Store.enqueueForget(context, intArrayOf(500 + i), token = "tok-churn-$i"))
            }
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(
                "eviction guard must cancel lingering payload PendingIntent",
                WidgetAssets.restoreRetryIntent(context, providerName, "tok-cross-proc-101", create = false),
            )
            assertTrue(
                "single locked drain of 70 ops must NOT evict a token cancelled during that same locked drain even at 0ms grace",
                Store.isRestoreTokenPersistedOrDone(context, "tok-cross-proc-101"),
            )
            // Also verify 60s wall-clock grace prevents eviction on a subsequent drain while inside the grace window.
            Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
            assertTrue(Store.enqueueForget(context, intArrayOf(598), token = "tok-churn-grace"))
            assertTrue(Store.recoverPendingRestore(context))
            assertTrue(
                "subsequent drain inside 60s wall-clock grace window must still retain tok-cross-proc-101",
                Store.isRestoreTokenPersistedOrDone(context, "tok-cross-proc-101"),
            )
            // Late racing replay of tok-cross-proc-101 against empty slot 101 must still be deduped without wiping 102.
            assertTrue(Store.enqueueMove(context, intArrayOf(101), intArrayOf(102), token = "tok-cross-proc-101"))
            assertTrue(Store.recoverPendingRestore(context))
            assertEquals("Survivor101", JSONObject(Store.configuration(context, 102)!!).getString("slot"))
            // Once the wall-clock grace window has elapsed on a later drain and no PI exists, eviction succeeds cleanly.
            Store.completedTokenGraceMsForTests = 0L
            assertTrue(Store.enqueueForget(context, intArrayOf(599), token = "tok-churn-final"))
            assertTrue(Store.recoverPendingRestore(context))
            assertFalse(Store.isRestoreTokenPersistedOrDone(context, "tok-cross-proc-101"))

            // Crash-recovery timestamp refresh AND failed post-cancel refresh durability:
            // (a) If a process died after recording completion with a >60s old timestamp and before popping
            //     pending-restore.json, recovery cancels the armed alarm AND persists a fresh timestamp.
            completedFile.writeText("""[{"t":"tok-stale-ts","at":1}]""")
            val staleStage = File(storeDir, ".restore-tok-stale-ts").apply { mkdirs() }
            File(staleStage, "src-0-0").writeText("""{"slot":"StaleTs103"}""")
            journalFile.writeText("""[{"token":"tok-stale-ts","phase":"committing","old":[103],"new":[104],"staged":["0:0"]}]""")
            WidgetAssets.scheduleRestoreRetry(context, providerName, "tok-stale-ts", System.currentTimeMillis() + 60_000L, old = intArrayOf(103), new = intArrayOf(104))
            Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
            assertTrue(Store.recoverPendingRestore(context))
            assertNull("stale-ts payload alarm cancelled on recovery", WidgetAssets.restoreRetryIntent(context, providerName, "tok-stale-ts", create = false))
            for (i in 0 until 65) {
                assertTrue(Store.enqueueForget(context, intArrayOf(600 + i), token = "tok-stale-churn-$i"))
            }
            assertTrue(Store.recoverPendingRestore(context))
            assertTrue(
                "recovery cancellation must persist a fresh timestamp so the next drain respects the 60s grace window",
                Store.isRestoreTokenPersistedOrDone(context, "tok-stale-ts"),
            )
            // (b) If the post-cancel timestamp write fails (leaving durable "c":true with an old timestamp on disk
            //     even after the PI is already gone), the next drain STILL honors the 60s grace window from now.
            completedFile.writeText("""[{"t":"tok-owed-refresh","at":1,"c":true}]""")
            for (i in 0 until 65) {
                assertTrue(Store.enqueueForget(context, intArrayOf(700 + i), token = "tok-owed-churn-$i"))
            }
            assertTrue(Store.recoverPendingRestore(context))
            assertTrue(
                "durable cancelPending flag must protect an aged token across the next drain even when its PI is already gone",
                Store.isRestoreTokenPersistedOrDone(context, "tok-owed-refresh"),
            )
        } finally {
            Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
            Store.dirSyncer = prevSyncer
            Store.clearUnpersistedRestoresForTests()
            Files.deleteIfExists(File(storeDir, "pending-restore.json").toPath())
            Files.deleteIfExists(File(storeDir, "completed-restores.json").toPath())
        }
    }
}
