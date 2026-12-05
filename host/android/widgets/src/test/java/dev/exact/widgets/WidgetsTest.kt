package dev.exact.widgets

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.util.SizeF
import java.io.File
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
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WidgetsTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val storeDir = File(context.noBackupFilesDir, "exact-widgets")

    @After
    fun tearDown() {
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
        assertNull(Store.configuration(context, 2))
        assertEquals("""{"station":"Palo Alto"}""", Store.configuration(context, 3))
        assertEquals("""{"station":"San Jose"}""", Store.configuration(context, 4))
        assertTrue(storeDir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })

        // Cycle: [3, 4] -> [4, 3] swaps configurations without clobbering either side.
        provider.onRestored(context, intArrayOf(3, 4), intArrayOf(4, 3))
        assertEquals("""{"station":"San Jose"}""", Store.configuration(context, 3))
        assertEquals("""{"station":"Palo Alto"}""", Store.configuration(context, 4))

        // Unconfigured source in an overlapping shift clears any stale file at its target and never chains.
        storeDir.deleteRecursively()
        Store.configure(context, 2, JSONObject("""{"station":"Sunnyvale"}"""))
        Store.configure(context, 4, JSONObject("""{"station":"Stale"}"""))
        provider.onRestored(context, intArrayOf(2, 3), intArrayOf(3, 4))
        assertNull(Store.configuration(context, 2))
        assertEquals("""{"station":"Sunnyvale"}""", Store.configuration(context, 3))
        assertNull(Store.configuration(context, 4))

        // Three-cycle with an unconfigured slot and a preserved identity entry.
        storeDir.deleteRecursively()
        Store.configure(context, 1, JSONObject("""{"station":"A"}"""))
        Store.configure(context, 3, JSONObject("""{"station":"C"}"""))
        Store.configure(context, 9, JSONObject("""{"station":"Keep"}"""))
        provider.onRestored(context, intArrayOf(1, 2, 3, 9), intArrayOf(2, 3, 1, 9))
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
    fun app_revision_invalidates_kept_timeline_empty_array_is_detected_and_unavailable_fallback_is_small() {
        val store = Store(context, "account")
        val tl = Timeline.admit("""[{"date":1000,"props":{"user":"Alice"}}]""")
        store.keep(tl, 900_000.0)
        assertNotNull(store.timeline())
        assertTrue(!store.isRevisionStale())

        // Foreground app session (e.g. sign-out) writes a new app-revision token.
        File(storeDir, "app-revision").writeText("rev-after-signout")
        assertTrue(store.isRevisionStale())
        assertNull("stale revision must not serve previous account timeline", store.timeline())

        assertTrue(Timeline.isEmptyArray("[]"))
        assertTrue(!Timeline.isEmptyArray("""[{"date":1,"props":{}}]"""))
        assertTrue(!Timeline.isEmptyArray("""{"error":"offline"}"""))

        val open = PendingIntent.getActivity(context, 0, Intent(Intent.ACTION_MAIN), PendingIntent.FLAG_IMMUTABLE)
        val fallback = Inflater.unavailable(context, open, "My Account")
        assertTrue("fallback parcel stays tiny", Widgets.parcelBytes(fallback) < 8_192)
    }

    @Test
    fun refresh_discards_stale_result_when_app_revision_changes_mid_flight_and_persists_unavailable_across_retries() {
        val now = 1_000_000.0
        val store = Store(context, "account")
        File(storeDir, "app-revision").apply { parentFile!!.mkdirs(); writeText("rev-1") }
        val revAtStart = store.currentRevision()!!
        assertEquals("rev-1", revAtStart)

        // Foreground sign-out writes rev-2 while Native.timeline for rev-1 is in flight.
        File(storeDir, "app-revision").writeText("rev-2")
        val staleOutcome = Widgets.applyRefreshResult(
            "account", store, """[{"date":1000,"props":{"user":"Alice"}}]""",
            revisionAtStart = revAtStart, now = now, invalidated = false,
            priorTimeline = null, priorUnavailable = false,
        )
        assertNull("stale pre-sign-out timeline must not be returned", staleOutcome.timeline)
        assertTrue("mid-flight revision change publishes unavailable", staleOutcome.showUnavailable)
        assertNull("stale pre-sign-out timeline must not be persisted", store.timeline())
        assertTrue("unavailable persists under rev-2", store.isUnavailable())
        assertEquals(0.0, store.due(), 0.0)

        // Subsequent offline retry under rev-2 keeps unavailable=true instead of flipping back to preview.
        val retryOutcome = Widgets.applyRefreshResult(
            "account", store, """{"error":"offline"}""",
            revisionAtStart = "rev-2", now = now, invalidated = false,
            priorTimeline = null, priorUnavailable = store.isUnavailable(),
        )
        assertNull(retryOutcome.timeline)
        assertTrue(retryOutcome.showUnavailable)
        assertTrue(store.isUnavailable())

        // Once rev-2 produces a valid timeline, unavailable clears and the new timeline is kept.
        val recovered = Widgets.applyRefreshResult(
            "account", store, """[{"date":1000,"props":{"user":"Bob"}}]""",
            revisionAtStart = "rev-2", now = now, invalidated = false,
            priorTimeline = null, priorUnavailable = store.isUnavailable(),
        )
        assertNotNull(recovered.timeline)
        assertTrue(!recovered.showUnavailable)
        assertTrue(!store.isUnavailable())
        assertNotNull(store.timeline())

        // Single-snapshot revision check: reading under rev-3 never returns rev-2's cached timeline.
        assertNull(store.timeline("rev-3"))
        assertTrue(store.isRevisionStale("rev-3"))

        // Separate store-drain-pending and store-write-pending markers override app-revision and fail closed.
        val pendingFile = File(storeDir, "store-drain-pending")
        val writePendingFile = File(storeDir, "store-write-pending")
        val revFile = File(storeDir, "app-revision")
        pendingFile.writeText("drain-token")
        revFile.writeText("rev-4")
        assertNull("store-drain-pending must keep currentRevision fail-closed", store.currentRevision())
        pendingFile.delete()
        assertEquals("rev-4", store.currentRevision())
        writePendingFile.writeText("write-token")
        assertNull("store-write-pending must keep currentRevision fail-closed", store.currentRevision())
        writePendingFile.delete()
        assertEquals("rev-4", store.currentRevision())

        // Missing app-revision initializes a non-empty UUID (never "") and invalidates prior caches on marker loss.
        store.keep(Timeline.admit("""[{"date":1000,"props":{"user":"Alice"}}]"""), now + 900_000.0, revision = "rev-4")
        assertNotNull(store.timeline("rev-4"))
        revFile.delete()
        val initRev = store.currentRevision()
        assertNotNull("missing app-revision must initialize a non-empty revision", initRev)
        assertTrue("initialized revision must be non-empty", initRev!!.isNotEmpty())
        assertTrue("marker loss must invalidate earlier cached timeline", store.isRevisionStale(initRev))
        assertNull(store.timeline(initRev))

        // Cache record lacking "revision" field is rejected (pre-1.0 strict shape).
        val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
        val cohort = "${pkgInfo.longVersionCode}-${pkgInfo.lastUpdateTime}"
        File(storeDir, "account.json").writeText(
            """{"cohort":"$cohort","timeline":[{"date":1000,"props":{"user":"Old"}}],"due":${now + 900_000.0}}""",
        )
        assertTrue("cache record missing revision must be treated as stale", store.isRevisionStale())
        assertNull("cache record missing revision must never be served", store.timeline())

        // Truncated 0-byte app-revision fails closed as null (never matches absent "").
        revFile.writeText("")
        assertNull("0-byte truncated app-revision must fail closed as null", store.currentRevision())
        revFile.writeText("rev-4")

        // Timeline.isEmptyArray and Timeline.admit enforce 1 MiB against UTF-8 byte length (not UTF-16 code units).
        val huge = "[" + " ".repeat((1 shl 20) + 16) + "]"
        assertTrue(!Timeline.isEmptyArray(huge))
        assertTrue(Timeline.isEmptyArray("  [ \n ] "))
        assertTrue(!Timeline.isEmptyArray("""[{"date":1,"props":{}}]"""))
        val multiByteOver1MiB = """[{"date":1000,"props":{"s":"${"\u4E00".repeat(400_000)}"}}]"""
        assertTrue("UTF-16 length is < 1 MiB while UTF-8 byte length exceeds 1 MiB", multiByteOver1MiB.length < Timeline.MAX_JSON_BYTES)
        assertTrue("UTF-8 bytes exceed 1 MiB", multiByteOver1MiB.toByteArray(Charsets.UTF_8).size > Timeline.MAX_JSON_BYTES)
        var rejectedUtf8 = false
        try {
            Timeline.admit(multiByteOver1MiB)
        } catch (_: IllegalArgumentException) {
            rejectedUtf8 = true
        }
        assertTrue("Timeline.admit must reject >1 MiB UTF-8 payload even when UTF-16 length < 1 MiB", rejectedUtf8)

        // Overdue sibling deadline clamps to `now` instead of being discarded on partial resize.
        Store.saveInstant(context, 42, now - 5_000.0)
        assertEquals(now, Widgets.nextAlarmTarget(context, now + 900_000.0, null, intArrayOf(42), now), 0.0)

        // Clipped/composite countdown schedules 60s ticks instead of waiting until final expiry.
        val clippedCountdown = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,
            "clipPath":{"evenOdd":false,"ops":[["M",0,0],["L",80,0],["L",40,40],["Z"]]},
            "children":[{"x":10,"y":10,"w":40,"h":16,"time":{"datetime":${now + 600_000},"format":"countdown"}}]}"""))
        assertEquals(now + 60_000.0, Widgets.changes(clippedCountdown, now)!!, 0.0)
    }

    @Test
    fun sibling_placement_countdown_instant_survives_partial_update_and_restore() {
        val now = 1_000_000.0
        Store.saveInstant(context, 10, now + 30_000.0)
        Store.saveInstant(context, 11, null)
        // Resizing placement 11 alone still keeps placement 10's 30s countdown alarm.
        val target = Widgets.nextAlarmTarget(context, now + 900_000.0, null, intArrayOf(10, 11), now)
        assertEquals(now + 30_000.0, target, 0.0)

        // Restore remaps saved instants and published revisions alongside configurations, and delete clears them.
        Store.savePublishedRevision(context, 10, "rev-a")
        Provider().onRestored(context, intArrayOf(10, 11), intArrayOf(11, 12))
        assertNull(Store.instant(context, 10))
        assertNull(Store.publishedRevision(context, 10))
        assertEquals(now + 30_000.0, Store.instant(context, 11)!!, 0.0)
        assertEquals("rev-a", Store.publishedRevision(context, 11))
        Provider().onDeleted(context, intArrayOf(11))
        assertNull(Store.instant(context, 11))
        assertNull(Store.publishedRevision(context, 11))
    }

    class StubProvider : Provider() {
        override fun onReceive(context: Context, intent: android.content.Intent) {}
    }

    @Test
    fun expired_update_evicts_placements_with_unknown_or_stale_published_revision_even_when_cache_cleared() {
        val storeDir = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").writeText("rev-2")
        File(storeDir, "account.json").delete()

        val shadowManager = org.robolectric.Shadows.shadowOf(android.appwidget.AppWidgetManager.getInstance(context))
        val providerComponent = android.content.ComponentName(context.packageName, StubProvider::class.java.name)
        val info = android.appwidget.AppWidgetProviderInfo().apply { provider = providerComponent }
        val shadowPm = org.robolectric.Shadows.shadowOf(context.packageManager)
        val receiverInfo = android.content.pm.ActivityInfo().apply {
            packageName = context.packageName
            name = providerComponent.className
            metaData = android.os.Bundle().apply { putString("dev.exact.widget.kind", "account") }
        }
        shadowPm.addOrUpdateReceiver(receiverInfo)
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addInstalledProvidersForProfile(android.os.Process.myUserHandle(), info)
        val ids = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 5)
        assertEquals("account", Provider.kindOf(context, StubProvider::class.java.name))
        assertEquals(StubProvider::class.java.name, Widgets.providerOf(context, "account"))
        assertEquals(5, android.appwidget.AppWidgetManager.getInstance(context).getAppWidgetIds(providerComponent).size)
        val expected = Store.publishedToken(context, "rev-2")

        // ids[0] stale rev, ids[1] unknown, ids[2] current cohort+rev, ids[3] already unavailable, ids[4] old APK cohort.
        Store.savePublishedRevision(context, ids[0], Store.publishedToken(context, "rev-1"))
        Store.savePublishedRevision(context, ids[1], null)
        Store.savePublishedRevision(context, ids[2], expected)
        Store.savePublishedRevision(context, ids[3], Store.PUBLISHED_UNAVAILABLE)
        Store.savePublishedRevision(context, ids[4], "old-cohort|rev-2")

        Widgets.evictIfInvalidated(context, "account")
        assertEquals("stale placement must be evicted to unavailable even with missing cache", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[0]))
        assertEquals("unknown placement must be evicted to unavailable even with missing cache", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[1]))
        assertEquals("current placement stays at cohort+rev-2", expected, Store.publishedRevision(context, ids[2]))
        assertEquals("unavailable placement stays unavailable", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[3]))
        assertEquals("old APK cohort placement must be evicted even at same revision", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[4]))

        // Even at matching cohort+rev-2, an unavailable store record evicts live placements on expired broadcast.
        Store(context, "account").retry(System.currentTimeMillis().toDouble() + Timeline.RETRY, revision = "rev-2", unavailable = true)
        Widgets.evictIfInvalidated(context, "account")
        assertEquals("unavailable timeline at same revision must evict placement", Store.PUBLISHED_UNAVAILABLE, Store.publishedRevision(context, ids[2]))
    }

    @Test
    fun durable_empty_invalidation_blocks_stale_entry_across_restart_and_clears_after_new_entry_stored() {
        val storeDir = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").writeText("rev-empty")
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "acct")
        val oldTimeline = Timeline.admit("""[{"date":${now.toLong()},"props":{"n":1}}]""")
        assertTrue(store.keep(oldTimeline, now + 600_000.0, revision = "rev-empty"))
        val oldEntry = store.entryId("rev-empty")
        assertNotNull("kept timeline must record a per-entry UUID", oldEntry)

        // Simulate empty refresh where clearing/overwriting acct.json failed, leaving only the durable sibling marker.
        assertTrue(store.markInvalidated("rev-empty", oldEntry))
        assertTrue("durable invalidation marker must invalidate un-deleted entry across process restarts", store.isInvalidated("rev-empty"))

        // A later valid refresh that stores a new entry supersedes the invalidated entry even if the marker file stayed.
        val newTimeline = Timeline.admit("""[{"date":${now.toLong()},"props":{"n":2}}]""")
        assertTrue(store.keep(newTimeline, now + 600_000.0, revision = "rev-empty"))
        val newEntry = store.entryId("rev-empty")
        assertNotEquals(oldEntry, newEntry)
        assertFalse("new entry UUID must prove old entry was durably superseded", store.isInvalidated("rev-empty"))
    }

    @Test
    fun expired_action_tick_rearms_alarm_for_healthy_kind_with_overdue_countdown() {
        val storeDir = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").writeText("rev-tick")
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "tickkind")
        assertTrue(store.keep(Timeline.admit("""[{"date":${now.toLong()},"props":{"n":1}}]"""), now + 900_000.0, revision = "rev-tick"))

        val shadowManager = org.robolectric.Shadows.shadowOf(android.appwidget.AppWidgetManager.getInstance(context))
        val providerComponent = android.content.ComponentName(context.packageName, StubProvider::class.java.name)
        val info = android.appwidget.AppWidgetProviderInfo().apply { provider = providerComponent }
        val receiverInfo = android.content.pm.ActivityInfo().apply {
            packageName = context.packageName
            name = providerComponent.className
            metaData = android.os.Bundle().apply { putString("dev.exact.widget.kind", "tickkind") }
        }
        org.robolectric.Shadows.shadowOf(context.packageManager).addOrUpdateReceiver(receiverInfo)
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addInstalledProvidersForProfile(android.os.Process.myUserHandle(), info)
        val id = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 1).single()
        val expected = Store.publishedToken(context, "rev-tick")
        Store.savePublishedRevision(context, id, expected)
        Store.saveInstant(context, id, now - 5_000.0)

        val alarmManager = context.getSystemService(android.app.AlarmManager::class.java)
        val shadowAlarms = org.robolectric.Shadows.shadowOf(alarmManager)
        val beforeCount = shadowAlarms.scheduledAlarms.size

        Widgets.evictIfInvalidated(context, "tickkind", rearmOnExpiry = true)

        assertEquals("healthy placement must not be evicted on expired tick", expected, Store.publishedRevision(context, id))
        assertTrue("expired ACTION_TICK must re-arm alarm for healthy kind", shadowAlarms.scheduledAlarms.size > beforeCount)
        val scheduled = shadowAlarms.scheduledAlarms.last()
        assertTrue("re-armed overdue countdown alarm should fire promptly", scheduled.triggerAtTime <= System.currentTimeMillis() + 5_000L)
    }

    @Test
    fun durable_invalidation_stays_active_when_cache_deleted_without_unavailable_record() {
        val storeDir = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").writeText("rev-del")
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "clearedkind")
        assertTrue(store.keep(Timeline.admit("""[{"date":${now.toLong()},"props":{"n":1}}]"""), now + 600_000.0, revision = "rev-del"))
        val oldEntry = store.entryId("rev-del")

        // Simulate clear() succeeding, retry(unavailable=true) failing, and durable sibling marker written before crash.
        assertTrue(store.clear())
        assertTrue(store.markInvalidated("rev-del", oldEntry))
        assertTrue("missing cache must keep durable invalidation marker active", store.isInvalidated("rev-del"))
        assertTrue("second check must still see durable marker (not deleted on missing cache)", store.isInvalidated("rev-del"))

        val shadowManager = org.robolectric.Shadows.shadowOf(android.appwidget.AppWidgetManager.getInstance(context))
        val providerComponent = android.content.ComponentName(context.packageName, StubProvider::class.java.name)
        val info = android.appwidget.AppWidgetProviderInfo().apply { provider = providerComponent }
        val receiverInfo = android.content.pm.ActivityInfo().apply {
            packageName = context.packageName
            name = providerComponent.className
            metaData = android.os.Bundle().apply { putString("dev.exact.widget.kind", "clearedkind") }
        }
        org.robolectric.Shadows.shadowOf(context.packageManager).addOrUpdateReceiver(receiverInfo)
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addInstalledProvidersForProfile(android.os.Process.myUserHandle(), info)
        val id = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 1).single()
        Store.savePublishedRevision(context, id, Store.publishedToken(context, "rev-del"))

        Widgets.evictIfInvalidated(context, "clearedkind")
        assertEquals(
            "expired broadcast must evict placement with matching rev token when durable marker is active",
            Store.PUBLISHED_UNAVAILABLE,
            Store.publishedRevision(context, id),
        )
        assertTrue("marker stays active until unavailable record or replacement entry is durably persisted", store.isInvalidated("rev-del"))

        // Persisting unavailable: true clears the marker cleanly.
        assertTrue(store.retry(now + Timeline.RETRY, revision = "rev-del", unavailable = true))
        assertFalse(store.isInvalidated("rev-del"))
    }

    @Test
    fun expired_action_tick_caps_retry_when_timeline_entry_transition_is_overdue() {
        val storeDir = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").writeText("rev-overdue")
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "overduekind")
        // Entry 2 was due 1s ago, entry 3 is 2 hours away, refresh due is 2 hours away.
        val timeline = Timeline.admit(
            """[{"date":${(now - 60_000).toLong()},"props":{"n":1}},{"date":${(now - 1_000).toLong()},"props":{"n":2}},{"date":${(now + 7_200_000).toLong()},"props":{"n":3}}]""",
        )
        assertTrue(store.keep(timeline, now + 7_200_000.0, revision = "rev-overdue"))

        val shadowManager = org.robolectric.Shadows.shadowOf(android.appwidget.AppWidgetManager.getInstance(context))
        val providerComponent = android.content.ComponentName(context.packageName, StubProvider::class.java.name)
        val info = android.appwidget.AppWidgetProviderInfo().apply { provider = providerComponent }
        val receiverInfo = android.content.pm.ActivityInfo().apply {
            packageName = context.packageName
            name = providerComponent.className
            metaData = android.os.Bundle().apply { putString("dev.exact.widget.kind", "overduekind") }
        }
        org.robolectric.Shadows.shadowOf(context.packageManager).addOrUpdateReceiver(receiverInfo)
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addInstalledProvidersForProfile(android.os.Process.myUserHandle(), info)
        val id = shadowManager.createWidgets(StubProvider::class.java, R.layout.exact_widget_root, 1).single()
        Store.savePublishedRevision(context, id, Store.publishedToken(context, "rev-overdue"))
        Store.saveInstant(context, id, null)

        val shadowAlarms = org.robolectric.Shadows.shadowOf(context.getSystemService(android.app.AlarmManager::class.java))
        val before = shadowAlarms.scheduledAlarms.size
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = true)
        assertTrue(shadowAlarms.scheduledAlarms.size > before)
        val triggerAt = shadowAlarms.scheduledAlarms.last().triggerAtTime
        assertTrue(
            "expired ACTION_TICK must re-arm promptly (<= 10s) rather than skipping 2h to next entry (got ${triggerAt - System.currentTimeMillis()}ms)",
            triggerAt <= System.currentTimeMillis() + 10_000L,
        )
    }
}
