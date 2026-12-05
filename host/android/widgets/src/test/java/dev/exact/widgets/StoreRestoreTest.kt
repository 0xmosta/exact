package dev.exact.widgets

import android.app.AlarmManager
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.os.Bundle
import java.io.File
import java.nio.file.Files
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class StoreRestoreTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val storeDir = File(context.noBackupFilesDir, "exact-widgets")

    class TestProvider : Provider()
    class NoOpProvider : Provider() {
        override fun onReceive(context: Context, intent: Intent) {}
    }

    @After
    fun tearDown() {
        Widgets.awaitWorkerIdleForTests()
        Widgets.renderPlacementForTests = null
        Row.testRows = null
        Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
        Store.restoreClockMsForTests = null
        Store.clearUnpersistedRestoresForTests()
        storeDir.deleteRecursively()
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

    @Test
    fun expired_action_tick_caps_retry_when_timeline_entry_transition_is_overdue() {
        Store.clearRetryState(context, "overduekind")
        Store.clearUnpersistedRestoresForTests()
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-overdue") }
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "overduekind")
        val timeline = Timeline.admit(
            """[{"date":${(now - 60_000).toLong()},"props":{"n":1}},{"date":${(now - 1_000).toLong()},"props":{"n":2}},{"date":${(now + 7_200_000).toLong()},"props":{"n":3}}]""",
        )
        // Use an OVERDUE cached due AND overdue placement instant to prove backoff is NEVER bypassed to 0ms.
        assertTrue(store.keep("default", "embedded", "rev-overdue", timeline, now - 10_000.0))

        registerTestProvider(NoOpProvider::class.java.name, "overduekind")
        val shadowManager = Shadows.shadowOf(AppWidgetManager.getInstance(context))
        val id = shadowManager.createWidgets(NoOpProvider::class.java, R.layout.exact_widget_root, 1).single()
        Store.savePublishedRevision(context, id, Store.publishedToken(Store.cohort(context), "embedded", "rev-overdue", "default"))
        Store.saveInstant(context, id, now - 10_000.0)

        val shadowAlarms = Shadows.shadowOf(context.getSystemService(AlarmManager::class.java))
        val before = shadowAlarms.scheduledAlarms.size
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = true)
        assertTrue(shadowAlarms.scheduledAlarms.size > before)
        val firstDelay = shadowAlarms.scheduledAlarms.last().triggerAtTime - System.currentTimeMillis()
        assertTrue(
            "expired ACTION_TICK with overdue due/instant must back off (~5s, never 0ms; got ${firstDelay}ms)",
            firstDelay in 2_500L..10_000L,
        )
        assertTrue(
            "expired ACTION_TICK must persist missed placement ID in deferred retry state so partial resizes preserve recovery",
            id in Store.retryState(context, "overduekind").deferred,
        )

        // Repeated expiry backs off exponentially (5s -> 10s) even with overdue due/instant, and refreshOnExpiry persists.
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = true, refreshOnExpiry = true)
        val secondAlarm = shadowAlarms.scheduledAlarms.last()
        val secondDelay = secondAlarm.triggerAtTime - System.currentTimeMillis()
        assertTrue("second short retry backs off beyond 5s (~10s, got ${secondDelay}ms)", secondDelay > 6_000L && secondDelay <= 15_000L)
        val intent = Shadows.shadowOf(secondAlarm.operation).savedIntent
        assertTrue(
            "expired locale/time/timezone/boot retry alarm must request forced refresh",
            intent.getBooleanExtra(Provider.EXTRA_FORCE_REFRESH, false),
        )
        assertTrue("sticky forceRefresh persisted in Store.RetryState", Store.retryState(context, "overduekind").forceRefresh)

        // A secondary normal expiry (refreshOnExpiry = false) must preserve sticky EXTRA_FORCE_REFRESH and keep backing off (~20s).
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = true, refreshOnExpiry = false)
        val thirdAlarm = shadowAlarms.scheduledAlarms.last()
        val thirdDelay = thirdAlarm.triggerAtTime - System.currentTimeMillis()
        assertTrue("third retry continues exponential backoff (~20s, got ${thirdDelay}ms)", thirdDelay > 14_000L && thirdDelay <= 25_000L)
        assertTrue(
            "secondary normal expiry must not strip sticky EXTRA_FORCE_REFRESH",
            Shadows.shadowOf(thirdAlarm.operation).savedIntent.getBooleanExtra(Provider.EXTRA_FORCE_REFRESH, false),
        )

        // When backoff exceeds LAST_LEAD (attempts=4 -> 80s floor), an overdue Store.instant must NOT be halved to 40s
        // by approach(), and RetryState.retryAt must be persisted on disk.
        Store.saveRetryState(context, "overduekind", Store.RetryState(attempts = 4, deferred = setOf(id), forceRefresh = true))
        Store.saveInstant(context, id, System.currentTimeMillis().toDouble() - 10_000.0)
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = true, refreshOnExpiry = false)
        val highBackoffAlarm = shadowAlarms.scheduledAlarms.last()
        val highBackoffDelay = highBackoffAlarm.triggerAtTime - System.currentTimeMillis()
        assertTrue(
            "80s backoff floor must not be halved by approach() on overdue instant (got ${highBackoffDelay}ms)",
            highBackoffDelay in 70_000L..90_000L,
        )
        val persistedRetry = Store.retryState(context, "overduekind")
        assertTrue("RetryState.retryAt persisted for partial-resize preservation", persistedRetry.retryAt > System.currentTimeMillis().toDouble() + 60_000.0)

        // An expiring opportunistic/partial resize (rearmOnExpiry=false, refreshOnExpiry=false) behind busy work must
        // preserve existing attempts and retryAt rather than pushing catch-up forward.
        val fixedRetryAt = System.currentTimeMillis().toDouble() + 12_000.0
        Store.saveRetryState(context, "overduekind", Store.RetryState(attempts = 2, deferred = setOf(id), forceRefresh = true, retryAt = fixedRetryAt))
        Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = false, refreshOnExpiry = false)
        val afterPartialExpiry = Store.retryState(context, "overduekind")
        assertEquals("expiring partial resize must not inflate backoff attempts", 2, afterPartialExpiry.attempts)
        assertEquals("expiring partial resize must preserve existing retryAt", fixedRetryAt, afterPartialExpiry.retryAt, 1.0)
        val partialExpiryTrigger = shadowAlarms.scheduledAlarms.last().triggerAtTime.toDouble()
        assertTrue(
            "expiring partial resize alarm must stay at preserved retryAt (~12s, not pushed to +20s)",
            kotlin.math.abs(partialExpiryTrigger - fixedRetryAt) < 1_000.0,
        )

        // Expiring partial resize when restore recovery fails must ALSO preserve existing attempts and retryAt.
        val prevSyncer = Store.dirSyncer
        try {
            assertTrue(Store.enqueueForget(context, intArrayOf(777), token = "tok-fail-evict-777"))
            Store.dirSyncer = { false }
            Store.saveRetryState(context, "overduekind", Store.RetryState(attempts = 2, deferred = setOf(id), forceRefresh = true, retryAt = fixedRetryAt))
            Widgets.evictIfInvalidated(context, "overduekind", rearmOnExpiry = false, refreshOnExpiry = false)
            val afterRestoreFailExpiry = Store.retryState(context, "overduekind")
            assertEquals("partial expiry on failed restore must not inflate attempts", 2, afterRestoreFailExpiry.attempts)
            assertEquals("partial expiry on failed restore must preserve retryAt", fixedRetryAt, afterRestoreFailExpiry.retryAt, 1.0)
            // Partial resize in Widgets.run hitting !restoreOk after retryAt already became due must ALSO preserve
            // attempts/retryAt (scheduling immediately) rather than bumping backoff.
            val overdueRetryAt = System.currentTimeMillis().toDouble() - 1_000.0
            Store.saveRetryState(context, "overduekind", Store.RetryState(attempts = 2, deferred = setOf(id), forceRefresh = true, retryAt = overdueRetryAt))
            Widgets.runForTests(context, "overduekind", refresh = false, ids = intArrayOf(id))
            val afterOverduePartialRun = Store.retryState(context, "overduekind")
            assertEquals("partial run on failed restore after due must not inflate attempts", 2, afterOverduePartialRun.attempts)
            assertEquals("partial run on failed restore after due must preserve retryAt", overdueRetryAt, afterOverduePartialRun.retryAt, 1.0)
        } finally {
            Store.dirSyncer = prevSyncer
            File(storeDir, "pending-restore.json").delete()
        }
    }

    @Test
    fun run_preserves_distinct_intra_group_instants_across_render_elapsed_time() {
        Store.clearRetryState(context, "groupkind")
        Store.clearUnpersistedRestoresForTests()
        File(storeDir, "store-write-pending").delete()
        File(storeDir, "store-drain-pending").delete()
        File(storeDir, "app-revision").apply { parentFile?.mkdirs(); writeText("rev-group") }
        val now = System.currentTimeMillis().toDouble()
        val store = Store(context, "groupkind")
        val timeline = Timeline.admit("""[{"date":${(now - 60_000).toLong()},"props":{"n":1}}]""")
        assertTrue(store.keep("default", "embedded", "rev-group", timeline, now + 3_600_000.0))

        registerTestProvider(NoOpProvider::class.java.name, "groupkind")
        val shadowManager = Shadows.shadowOf(AppWidgetManager.getInstance(context))
        val ids = shadowManager.createWidgets(NoOpProvider::class.java, R.layout.exact_widget_root, 2)
        val retryAt = now + 80_000.0
        Store.saveRetryState(context, "groupkind", Store.RetryState(attempts = 4, deferred = setOf(999), forceRefresh = true, retryAt = retryAt))

        // Both placements share the exact same canonical config ("default"). Placement 0 returns an instant (+10ms)
        // that passes while placement 0 renders (40ms sleep), while placement 1 returns a future instant (+6_000ms).
        // Production Widgets.run must collect BOTH instants in groupInstants so +6s wins over the 80s retryFloor.
        Widgets.renderPlacementForTests = { id, renderNow ->
            if (id == ids[0]) {
                Thread.sleep(40)
                renderNow + 10.0
            } else {
                renderNow + 6_000.0
            }
        }
        try {
            val shadowAlarms = Shadows.shadowOf(context.getSystemService(AlarmManager::class.java))
            Widgets.runForTests(context, "groupkind", refresh = false, ids = ids)
            val scheduledDelay = shadowAlarms.scheduledAlarms.last().triggerAtTime - System.currentTimeMillis()
            assertTrue(
                "same-config placement's future +6s instant must not be discarded by earlier +10ms instant (got ${scheduledDelay}ms)",
                scheduledDelay in 2_000L..12_000L,
            )
        } finally {
            Widgets.renderPlacementForTests = null
        }
    }

    @Test
    fun run_alarm_plan_preserves_future_sibling_deadlines_and_partial_resize_catchup() {
        val start = 1_000_000.0
        val finishNow = start + 3_000.0 // 3s elapsed during render
        val retryAt = finishNow + 80_000.0
        val prevRetry = Store.RetryState(attempts = 4, deferred = setOf(2), forceRefresh = true, retryAt = retryAt)
        // Two candidate dues (+1s passed during render, +5s still future), a timeline with transitions at +1s and +4s,
        // and two intra-group instants (+1s passed during render, +6s still future): +4s must win over 80s retryFloor.
        val tl = Timeline.admit(
            """[{"date":${start.toLong()},"props":{"n":1}},{"date":${(start + 1_000).toLong()},"props":{"n":2}},{"date":${(start + 4_000).toLong()},"props":{"n":3}}]""",
        )
        val plan = WidgetAssets.planRunAlarm(
            prevRetry = prevRetry,
            isPartial = true,
            effectiveRefresh = false,
            usedShortRetry = false,
            forceRefreshRetry = false,
            remainingDeferred = setOf(2),
            candidateDues = listOf(start + 1_000.0, start + 5_000.0),
            candidateInstants = listOf(start + 1_000.0, start + 6_000.0),
            candidateTimelines = listOf(tl),
            finishNow = finishNow,
            shortRetryAt = { (finishNow + 160_000.0) to 5 },
            approach = Widgets::approach,
        )
        assertEquals("future sibling timeline transition (+4s) must not be hidden behind 80s retryFloor", start + 4_000.0, plan.triggerAt, 1.0)
        assertEquals("successful partial resize preserves retryAt", retryAt, plan.retryState!!.retryAt, 1.0)
        assertEquals("successful partial resize preserves attempts", 4, plan.retryState.attempts)

        // Two intra-group instants (+1s passed, +6s future) without earlier due: +6s must win over 80s retryFloor.
        val instantPlan = WidgetAssets.planRunAlarm(
            prevRetry = prevRetry,
            isPartial = true,
            effectiveRefresh = false,
            usedShortRetry = false,
            forceRefreshRetry = false,
            remainingDeferred = setOf(2),
            candidateDues = listOf(start + 1_000.0),
            candidateInstants = listOf(start + 1_000.0, start + 6_000.0),
            candidateTimelines = emptyList(),
            finishNow = finishNow,
            shortRetryAt = { (finishNow + 160_000.0) to 5 },
            approach = Widgets::approach,
        )
        assertEquals("future intra-group instant (+6s) must not be hidden behind 80s retryFloor", start + 6_000.0, instantPlan.triggerAt, 1.0)

        // Timed-out partial resize while prevRetry.retryAt is still upcoming must NOT push retryAt out to +160s.
        val timeoutPartial = WidgetAssets.planRunAlarm(
            prevRetry = prevRetry,
            isPartial = true,
            effectiveRefresh = false,
            usedShortRetry = true,
            forceRefreshRetry = false,
            remainingDeferred = setOf(1, 2),
            candidateDues = emptyList(),
            candidateInstants = emptyList(),
            candidateTimelines = emptyList(),
            finishNow = finishNow,
            shortRetryAt = { (finishNow + 160_000.0) to 5 },
            approach = Widgets::approach,
        )
        assertEquals("timed-out partial resize preserves upcoming catch-up deadline", retryAt, timeoutPartial.retryState!!.retryAt, 1.0)
        assertEquals("timed-out partial resize does not inflate backoff attempts", 4, timeoutPartial.retryState.attempts)
        assertEquals(retryAt, timeoutPartial.triggerAt, 1.0)

        // Full scheduled tick timeout (isPartial=false) still backs off exponentially to +160s / attempt 5.
        val timeoutFull = WidgetAssets.planRunAlarm(
            prevRetry = prevRetry,
            isPartial = false,
            effectiveRefresh = true,
            usedShortRetry = true,
            forceRefreshRetry = true,
            remainingDeferred = setOf(1, 2),
            candidateDues = emptyList(),
            candidateInstants = emptyList(),
            candidateTimelines = emptyList(),
            finishNow = finishNow,
            shortRetryAt = { (finishNow + 160_000.0) to 5 },
            approach = Widgets::approach,
        )
        assertEquals(finishNow + 160_000.0, timeoutFull.retryState!!.retryAt, 1.0)
        assertEquals(5, timeoutFull.retryState.attempts)
    }

    @Test
    fun restore_retry_cancellation_frees_pending_intent_and_last_widget_forget_drains_when_empty() {
        Store.clearRetryState(context, "drainkind")
        Store.clearUnpersistedRestoresForTests()
        registerTestProvider(TestProvider::class.java.name, "drainkind")
        val providerName = TestProvider::class.java.name
        val shadowAlarms = Shadows.shadowOf(context.getSystemService(AlarmManager::class.java))
        val shadowManager = Shadows.shadowOf(AppWidgetManager.getInstance(context))

        // Cancelling an unscheduled token uses FLAG_NO_CREATE and never leaks a PendingIntent.
        assertNull(WidgetAssets.restoreRetryIntent(context, providerName, "never-scheduled", create = false))
        WidgetAssets.cancelRestoreRetry(context, providerName, "never-scheduled")
        assertNull(WidgetAssets.restoreRetryIntent(context, providerName, "never-scheduled", create = false))

        // Scheduling then cancelling frees the PendingIntentRecord via FLAG_NO_CREATE + pi.cancel().
        WidgetAssets.scheduleRestoreRetry(context, providerName, "tok-cancel-test", System.currentTimeMillis() + 5_000L, forget = intArrayOf(90))
        assertNotNull(WidgetAssets.restoreRetryIntent(context, providerName, "tok-cancel-test", create = false))
        WidgetAssets.cancelRestoreRetry(context, providerName, "tok-cancel-test")
        assertNull(WidgetAssets.restoreRetryIntent(context, providerName, "tok-cancel-test", create = false))

        // Last-widget forget via Provider.onDeleted -> Widgets.disabled -> Provider.onReceive(ACTION_RESTORE_RETRY)
        // with no payload extras: survives disabled() while disk sync fails, and drains + cancels + clears RetryState once sync recovers.
        assertTrue(Store.configure(context, 91, JSONObject("""{"slot":"LastWidget91"}""")))
        val prevSyncer = Store.dirSyncer
        try {
            assertTrue(Store.enqueueForget(context, intArrayOf(91), token = "tok-last-forget-91"))
            Store.dirSyncer = { false }
            Widgets.disabled(context, "drainkind", pending = null)
            Widgets.awaitWorkerIdleForTests()
            assertNotNull(
                "disabled() with failing pending forget must keep drain:<kind> retry alarm armed",
                WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false),
            )
            assertTrue("disabled() preserves RetryState while restore drain is failing", Store.retryState(context, "drainkind").attempts > 0)

            // Unblock disk sync and deliver the actual payload-free ACTION_RESTORE_RETRY broadcast via Provider.
            Store.dirSyncer = prevSyncer
            val drainIntent = Intent(Provider.ACTION_RESTORE_RETRY)
                .setClassName(context, providerName)
                .putExtra(Provider.EXTRA_RESTORE_TOKEN, "drain:drainkind")
            TestProvider().onReceive(context, drainIntent)
            Widgets.awaitWorkerIdleForTests()
            assertNull("slot 91 forgotten via Provider ACTION_RESTORE_RETRY drain route with 0 placed widgets", Store.configuration(context, 91))
            assertNull(
                "drain:<kind> PendingIntent cancelled after successful drain",
                WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false),
            )
            assertEquals("RetryState cleared once drain succeeds with 0 placed widgets", 0, Store.retryState(context, "drainkind").attempts)

            // When widgets ARE still placed and drainPendingRestore succeeds, it must schedule an immediate
            // ACTION_TICK(forceRefresh=true) so restored configurations do not stay off-screen.
            val placedId = shadowManager.createWidgets(TestProvider::class.java, R.layout.exact_widget_root, 1).single()
            Widgets.awaitWorkerIdleForTests()
            // Clear any pre-existing ACTION_TICK so drain:<kind> is the sole remaining wakeup.
            Widgets.cancelAlarm(context, "drainkind")
            assertTrue(Store.configure(context, 110, JSONObject("""{"slot":"Restored110"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(110), intArrayOf(placedId), token = "tok-placed-drain-110"))
            val alarmsBefore = shadowAlarms.scheduledAlarms.size
            TestProvider().onReceive(context, drainIntent)
            Widgets.awaitWorkerIdleForTests()
            assertEquals("Restored110", JSONObject(Store.configuration(context, placedId)!!).getString("slot"))
            assertTrue("drainPendingRestore with placed widgets must schedule render wake", shadowAlarms.scheduledAlarms.size > alarmsBefore)
            val wakeIntent = Shadows.shadowOf(shadowAlarms.scheduledAlarms.last().operation).savedIntent
            assertEquals(Provider.ACTION_TICK, wakeIntent.action)
            assertTrue(wakeIntent.getBooleanExtra(Provider.EXTRA_FORCE_REFRESH, false))

            // Payload-bearing ACTION_RESTORE_RETRY delivered after RetryState was cleared (e.g. post-restart) must
            // STILL wake placed widgets via immediate ACTION_TICK(forceRefresh=true).
            Store.clearRetryState(context, "drainkind")
            Widgets.cancelAlarm(context, "drainkind")
            assertTrue(Store.configure(context, 123, JSONObject("""{"slot":"PayloadRetry123"}""")))
            val payloadRetryIntent = Intent(Provider.ACTION_RESTORE_RETRY)
                .setClassName(context, providerName)
                .putExtra(Provider.EXTRA_RESTORE_TOKEN, "tok-payload-wake-123")
                .putExtra(Provider.EXTRA_OLD_IDS, intArrayOf(123))
                .putExtra(Provider.EXTRA_NEW_IDS, intArrayOf(placedId))
            val alarmsBeforePayload = shadowAlarms.scheduledAlarms.size
            TestProvider().onReceive(context, payloadRetryIntent)
            Widgets.awaitWorkerIdleForTests()
            assertEquals("PayloadRetry123", JSONObject(Store.configuration(context, placedId)!!).getString("slot"))
            assertTrue("payload ACTION_RESTORE_RETRY must wake placed widgets even when RetryState was cleared", shadowAlarms.scheduledAlarms.size > alarmsBeforePayload)
            val payloadWake = Shadows.shadowOf(shadowAlarms.scheduledAlarms.last().operation).savedIntent
            assertEquals(Provider.ACTION_TICK, payloadWake.action)
            assertTrue(payloadWake.getBooleanExtra(Provider.EXTRA_FORCE_REFRESH, false))

            // Non-racy synchronous drain:<kind> AlarmManager arming on Provider.onDeleted AND re-arming on one-shot
            // payload-free ACTION_RESTORE_RETRY delivery while worker is explicitly blocked on a barrier latch.
            fun hasScheduledDrainAlarm(): Boolean = shadowAlarms.scheduledAlarms.any { alarm ->
                val i = Shadows.shadowOf(alarm.operation).savedIntent
                i.action == Provider.ACTION_RESTORE_RETRY && i.getStringExtra(Provider.EXTRA_RESTORE_TOKEN) == "drain:drainkind"
            }
            assertFalse(hasScheduledDrainAlarm())
            assertTrue(Store.configure(context, 111, JSONObject("""{"slot":"QueuedDelete111"}""")))
            val workerEntered = java.util.concurrent.CountDownLatch(1)
            val workerRelease = java.util.concurrent.CountDownLatch(1)
            Widgets.postWorkerForTests {
                workerEntered.countDown()
                workerRelease.await(5, java.util.concurrent.TimeUnit.SECONDS)
            }
            assertTrue(workerEntered.await(5, java.util.concurrent.TimeUnit.SECONDS))
            try {
                TestProvider().onDeleted(context, intArrayOf(111))
                assertTrue(
                    "onDeleted must register a real AlarmManager wake for drain:<kind> synchronously while worker is blocked",
                    hasScheduledDrainAlarm(),
                )
                // Simulate one-shot alarm delivery consuming the scheduled AlarmManager entry while retaining the
                // FLAG_UPDATE_CURRENT PendingIntent (as Android does on delivery), then verify delivery re-arms it.
                val drainPi = WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false)!!
                context.getSystemService(AlarmManager::class.java)!!.cancel(drainPi)
                assertFalse("one-shot alarm entry consumed before delivery", hasScheduledDrainAlarm())
                assertNotNull("PendingIntent remains alive across one-shot delivery", WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false))
                TestProvider().onReceive(context, drainIntent)
                assertTrue(
                    "payload-free ACTION_RESTORE_RETRY must register a replacement AlarmManager wake synchronously before worker runs",
                    hasScheduledDrainAlarm(),
                )
            } finally {
                workerRelease.countDown()
            }
            Widgets.awaitWorkerIdleForTests()
            assertNull("slot 111 drained cleanly once worker resumed", Store.configuration(context, 111))
            assertFalse("drain:<kind> alarm cancelled after drain completed", hasScheduledDrainAlarm())
            assertNull("drain:<kind> PendingIntent cancelled after drain completed", WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false))

            // Corrupt completed-restores.json + mixed onDeleted([130, 131, 132]) where 130 is unreferenced (unlinked
            // immediately), 131 is referenced by a disk move (journaled), and 132 is referenced by a memory-buffered
            // move: BOTH the synchronous alarm (while worker is blocked) AND the worker backoff alarm must carry ONLY
            // [132] (never already-handled 130 or 131).
            assertTrue(Store.configure(context, 130, JSONObject("""{"slot":"MixedUnref130"}""")))
            assertTrue(Store.configure(context, 135, JSONObject("""{"slot":"MixedDiskSrc135"}""")))
            assertTrue(Store.configure(context, 136, JSONObject("""{"slot":"MixedMemSrc136"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(135), intArrayOf(131), token = "tok-mixed-disk-135"))
            File(storeDir, "completed-restores.json").writeText("{corrupt")
            assertFalse(Store.enqueueMove(context, intArrayOf(136), intArrayOf(132), token = "tok-mixed-mem-136"))
            val mixedEntered = java.util.concurrent.CountDownLatch(1)
            val mixedRelease = java.util.concurrent.CountDownLatch(1)
            Widgets.postWorkerForTests {
                mixedEntered.countDown()
                mixedRelease.await(5, java.util.concurrent.TimeUnit.SECONDS)
            }
            assertTrue(mixedEntered.await(5, java.util.concurrent.TimeUnit.SECONDS))
            val alarmsBeforeMixed = shadowAlarms.scheduledAlarms.size
            try {
                TestProvider().onDeleted(context, intArrayOf(130, 131, 132))
                assertNull("unreferenced slot 130 unlinked immediately", Store.configuration(context, 130))
                val syncForgetEntries = shadowAlarms.scheduledAlarms.drop(alarmsBeforeMixed)
                    .filter { Shadows.shadowOf(it.operation).savedIntent.getIntArrayExtra(Provider.EXTRA_FORGET_IDS) != null }
                assertTrue("synchronous mixed onDeleted arm must exist while worker is blocked", syncForgetEntries.isNotEmpty())
                assertTrue(
                    "synchronous mixed onDeleted alarm must carry ONLY outstanding buffered ID [132]",
                    syncForgetEntries.all { Shadows.shadowOf(it.operation).savedIntent.getIntArrayExtra(Provider.EXTRA_FORGET_IDS)!!.contentEquals(intArrayOf(132)) },
                )
                // Remove the synchronous alarm while worker is still blocked so the post-release assertion strictly
                // requires the worker itself to schedule a brand-new backoff alarm carrying ONLY [132].
                val alarmMgr = context.getSystemService(AlarmManager::class.java)!!
                for (entry in syncForgetEntries) alarmMgr.cancel(entry.operation!!)
                assertTrue(
                    "synchronous mixed alarm removed before releasing worker",
                    shadowAlarms.scheduledAlarms.none { Shadows.shadowOf(it.operation).savedIntent.getIntArrayExtra(Provider.EXTRA_FORGET_IDS) != null },
                )
            } finally {
                mixedRelease.countDown()
            }
            Widgets.awaitWorkerIdleForTests()
            val workerForgetAlarms = shadowAlarms.scheduledAlarms
                .mapNotNull { Shadows.shadowOf(it.operation).savedIntent.getIntArrayExtra(Provider.EXTRA_FORGET_IDS) }
            assertTrue("worker must schedule a new backoff alarm carrying ONLY [132]", workerForgetAlarms.isNotEmpty() && workerForgetAlarms.all { it.contentEquals(intArrayOf(132)) })
            // Clean up mixed scenario before next assertion.
            File(storeDir, "completed-restores.json").delete()
            TestProvider().onReceive(context, drainIntent)
            Widgets.awaitWorkerIdleForTests()
            assertNull("disk-journaled destination 131 deleted after 135->131", Store.configuration(context, 131))
            assertNull("buffered destination 132 deleted after 136->132", Store.configuration(context, 132))

            // Corrupt completed-restores.json + unrelated pending move + fresh Provider.onDeleted for unreferenced
            // slot 122: immediately unlinks 122 and arms ONLY drain:<kind> (NEVER a spurious un-deduped payload forget).
            assertTrue(Store.configure(context, 120, JSONObject("""{"slot":"Unrelated120"}""")))
            assertTrue(Store.configure(context, 122, JSONObject("""{"slot":"ImmediateDelete122"}""")))
            assertTrue(Store.enqueueMove(context, intArrayOf(120), intArrayOf(121), token = "tok-unrelated-120"))
            File(storeDir, "completed-restores.json").writeText("{corrupt")
            val alarmsBeforeCorruptDel = shadowAlarms.scheduledAlarms.size
            TestProvider().onDeleted(context, intArrayOf(122))
            Widgets.awaitWorkerIdleForTests()
            assertNull("unreferenced slot 122 unlinked immediately under corrupt ledger", Store.configuration(context, 122))
            val newAlarms = shadowAlarms.scheduledAlarms.drop(alarmsBeforeCorruptDel)
            assertTrue(
                "fresh unreferenced onDeleted under corrupt ledger must NOT arm a payload forget retry",
                newAlarms.none { Shadows.shadowOf(it.operation).savedIntent.getIntArrayExtra(Provider.EXTRA_FORGET_IDS) != null },
            )
            assertNotNull("drain:<kind> remains armed for unrelated pending move", WidgetAssets.restoreRetryIntent(context, providerName, "drain:drainkind", create = false))
            File(storeDir, "completed-restores.json").delete()
            TestProvider().onReceive(context, drainIntent)
            Widgets.awaitWorkerIdleForTests()
            assertEquals("Unrelated120", JSONObject(Store.configuration(context, 121)!!).getString("slot"))
        } finally {
            Store.dirSyncer = prevSyncer
            Store.clearUnpersistedRestoresForTests()
            Files.deleteIfExists(File(storeDir, "pending-restore.json").toPath())
            Files.deleteIfExists(File(storeDir, "completed-restores.json").toPath())
        }
    }

    @Test
    fun evictionPersistsCancelPendingBeforeCancellingAndSamplesGraceAfterIpc() {
        val providerName = TestProvider::class.java.name
        registerTestProvider(providerName, "evictkind")

        storeDir.mkdirs()
        val completedFile = File(storeDir, "completed-restores.json")
        val prevSyncer = Store.dirSyncer
        try {
            // (1) Pre-cancel durability: for an aged token WITHOUT "c":true that still has an active retry PI,
            // eviction must persist "c":true BEFORE cancelling the PI, and abort without cancelling if that write fails.
            fun seedAgedLedger(firstToken: String) {
                val arr = JSONArray().apply {
                    put(JSONObject().put("t", firstToken).put("at", 1L))
                    for (i in 1 until 64) put(JSONObject().put("t", "tok-aged-$i").put("at", 1L))
                }
                completedFile.writeText(arr.toString())
            }
            Store.restoreClockMsForTests = { 100_000L }
            seedAgedLedger("tok-aged-active")
            WidgetAssets.scheduleRestoreRetry(
                context,
                providerName,
                "tok-aged-active",
                160_000L,
                old = intArrayOf(1),
                new = intArrayOf(2),
            )
            assertTrue(Store.enqueueForget(context, intArrayOf(901), token = "tok-trigger-pre"))

            var sawPreCancelFlag = false
            var piStillActiveAtPreCancelWrite = false
            var preCancelSnapshot: String? = null
            var syncCount = 0
            Store.dirSyncer = { dir ->
                syncCount++
                if (syncCount == 2) {
                    // Call 1 = forget op syncDir; Call 2 = pre-cancel writeCompletedTokensLocked BEFORE cancelRestoreRetryAll.
                    val raw = completedFile.readText()
                    val arr = JSONArray(raw)
                    for (i in 0 until arr.length()) {
                        val obj = arr.getJSONObject(i)
                        if (obj.getString("t") == "tok-aged-active" && obj.optBoolean("c")) {
                            sawPreCancelFlag = true
                        }
                    }
                    piStillActiveAtPreCancelWrite =
                        WidgetAssets.restoreRetryIntent(context, providerName, "tok-aged-active", create = false) != null
                    preCancelSnapshot = raw
                    false // Fail pre-cancel write durability
                } else {
                    prevSyncer(dir)
                }
            }
            assertFalse(
                "pre-cancel ledger write failure must fail closed",
                Store.recoverPendingRestore(context),
            )
            assertTrue("pre-cancel write must persist c:true for active aged candidate", sawPreCancelFlag)
            assertTrue("PI must still be active when pre-cancel write runs", piStillActiveAtPreCancelWrite)
            assertNotNull(
                "failed pre-cancel write must NOT cancel the active PendingIntent",
                WidgetAssets.restoreRetryIntent(context, providerName, "tok-aged-active", create = false),
            )

            // Now let recovery succeed and simulate a crash immediately after cancellation (before final write)
            // by restoring the pre-cancel ledger snapshot (c:true, at=100_000 — 400s stale at T=500_000 — with no PI).
            Store.dirSyncer = prevSyncer
            seedAgedLedger("tok-aged-active")
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(
                "successful eviction refresh must cancel active PendingIntent",
                WidgetAssets.restoreRetryIntent(context, providerName, "tok-aged-active", create = false),
            )
            completedFile.writeText(preCancelSnapshot!!)
            Store.restoreClockMsForTests = { 500_000L }
            for (i in 0 until 65) {
                assertTrue(Store.enqueueForget(context, intArrayOf(910 + i), token = "tok-post-crash-$i"))
            }
            assertTrue(Store.recoverPendingRestore(context))
            assertTrue(
                "pre-cancel c:true snapshot must prevent immediate eviction on the next drain after crash",
                Store.isRestoreTokenPersistedOrDone(context, "tok-aged-active"),
            )

            // (2) Post-IPC timestamp sampling: time spent before/during cancellation IPC must NOT count against
            // the 60s grace period, and must NOT be clamped back to a pre-IPC timestamp.
            seedAgedLedger("tok-ipc-slow")
            WidgetAssets.scheduleRestoreRetry(
                context,
                providerName,
                "tok-ipc-slow",
                System.currentTimeMillis() + 60_000L,
                old = intArrayOf(3),
                new = intArrayOf(4),
            )
            Store.completedTokenGraceMsForTests = 60_000L
            // Clock starts at 100_000ms and jumps to 130_000ms the instant cancellation IPC removes the PI.
            Store.restoreClockMsForTests = {
                if (WidgetAssets.restoreRetryIntent(context, providerName, "tok-ipc-slow", create = false) == null) {
                    130_000L
                } else {
                    100_000L
                }
            }
            assertTrue(Store.enqueueForget(context, intArrayOf(980), token = "tok-trigger-ipc"))
            assertTrue(Store.recoverPendingRestore(context))
            assertNull(WidgetAssets.restoreRetryIntent(context, providerName, "tok-ipc-slow", create = false))
            val ledgerAfterCancel = JSONArray(completedFile.readText())
            var persistedAt = -1L
            var persistedCancelPending = true
            for (i in 0 until ledgerAfterCancel.length()) {
                val obj = ledgerAfterCancel.getJSONObject(i)
                if (obj.getString("t") == "tok-ipc-slow") {
                    persistedAt = obj.getLong("at")
                    persistedCancelPending = obj.optBoolean("c", false)
                }
            }
            assertEquals("grace timestamp must be sampled AFTER cancellation IPC completes", 130_000L, persistedAt)
            assertFalse("cancelPending must be cleared after successful IPC + write", persistedCancelPending)

            // At T=170_000ms (70s after pre-IPC 100_000ms, only 40s after post-IPC 130_000ms): MUST retain!
            Store.restoreClockMsForTests = { 170_000L }
            assertTrue(Store.enqueueForget(context, intArrayOf(981), token = "tok-check-40s"))
            assertTrue(Store.recoverPendingRestore(context))
            assertTrue(
                "subsequent drain 40s after post-IPC cancel must retain token (70s after pre-IPC would evict early)",
                Store.isRestoreTokenPersistedOrDone(context, "tok-ipc-slow"),
            )

            // At T=190_000ms (full 60s after post-IPC 130_000ms): cleanly evicts!
            Store.restoreClockMsForTests = { 190_000L }
            assertTrue(Store.enqueueForget(context, intArrayOf(982), token = "tok-check-60s"))
            assertTrue(Store.recoverPendingRestore(context))
            assertFalse(
                "subsequent drain 60s after post-IPC cancel must evict token",
                Store.isRestoreTokenPersistedOrDone(context, "tok-ipc-slow"),
            )
        } finally {
            Store.dirSyncer = prevSyncer
            Store.restoreClockMsForTests = null
            Store.completedTokenGraceMsForTests = Store.DEFAULT_COMPLETED_TOKEN_GRACE_MS
            Store.clearUnpersistedRestoresForTests()
            Files.deleteIfExists(File(storeDir, "pending-restore.json").toPath())
            Files.deleteIfExists(File(storeDir, "completed-restores.json").toPath())
        }
    }
}
