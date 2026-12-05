package dev.exact.canvas

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import java.io.File
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WidgetNotifyTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    private fun resetWithMainHandler() {
        WidgetNotify.resetForTests()
        WidgetNotify.testHandlerOverride = Handler(Looper.getMainLooper())
    }

    @Test
    fun widgetless_app_reports_no_widgets_and_creates_no_state_directory() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets")
        dir.deleteRecursively()
        assertFalse(WidgetNotify.hasWidgets(context))
        WidgetNotify.configure(context)
        assertFalse("widgetless APK leaves no exact-widgets dir", dir.exists())
        WidgetNotify.debounced(context)
        WidgetNotify.now(context)
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        assertTrue(Shadows.shadowOf(RuntimeEnvironment.getApplication()).broadcastIntents.isEmpty())
    }

    @Test
    fun debounced_coalesces_bursts_and_now_flushes_immediately_for_placed_widgets() {
        resetWithMainHandler()
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget_74657374")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(42, info)
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        shadowApp.clearBroadcastIntents()

        assertTrue(WidgetNotify.hasWidgets(context))
        WidgetNotify.debounced(context)
        WidgetNotify.debounced(context)
        WidgetNotify.debounced(context)
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(200))
        assertEquals(0, shadowApp.broadcastIntents.size)

        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(400))
        assertEquals(1, shadowApp.broadcastIntents.size)
        assertEquals(AppWidgetManager.ACTION_APPWIDGET_UPDATE, shadowApp.broadcastIntents[0].action)
        assertEquals(provider, shadowApp.broadcastIntents[0].component)

        shadowApp.clearBroadcastIntents()
        WidgetNotify.debounced(context)
        WidgetNotify.now(context)
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(10))
        assertEquals(1, shadowApp.broadcastIntents.size)
        // Waiting past debounce window fires no second broadcast.
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        assertEquals(1, shadowApp.broadcastIntents.size)
    }

    @Test
    fun continuous_writes_cannot_starve_debounced_widget_update() {
        resetWithMainHandler()
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget_7374617276")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(51, info)
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        shadowApp.clearBroadcastIntents()

        // Simulate continuous writes every 300ms for 1,800ms (> MAX_DEBOUNCE_WAIT_MS = 1,500ms).
        repeat(6) {
            WidgetNotify.debounced(context)
            Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(300))
        }
        assertTrue(
            "continuous 300ms writes must still flush within MAX_DEBOUNCE_WAIT_MS (got ${shadowApp.broadcastIntents.size})",
            shadowApp.broadcastIntents.isNotEmpty(),
        )
    }

    @Test
    fun failed_stop_drain_marks_pending_file_and_clears_after_direct_drain() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively() }
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget_647261696e")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(52, info)
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        shadowApp.clearBroadcastIntents()

        val release = java.util.concurrent.CountDownLatch(1)
        val drainedDone = java.util.concurrent.CountDownLatch(1)
        WidgetNotify.drainDirect = {
            release.await(5, java.util.concurrent.TimeUnit.SECONDS)
            drainedDone.countDown()
            true
        }
        WidgetNotify.now(context, drained = false)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        val pendingFile = File(dir, "store-drain-pending")
        assertTrue("store-drain-pending must exist while drain is in flight", pendingFile.isFile)
        assertEquals(1, shadowApp.broadcastIntents.size)

        // An unrelated generation.json notification (drained = null) while drain is in flight
        // must NOT prematurely delete store-drain-pending.
        WidgetNotify.now(context, drained = null, refreshPreviews = true)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertTrue("store-drain-pending must stay present during in-flight drain after generation update", pendingFile.isFile)

        release.countDown()
        assertTrue(drainedDone.await(5, java.util.concurrent.TimeUnit.SECONDS))
        // Wait for daemon thread to delete pendingFile and post the follow-up broadcast to the looper.
        val deadline = System.nanoTime() + 5_000_000_000L
        while ((pendingFile.exists() || shadowApp.broadcastIntents.size < 3) && System.nanoTime() < deadline) {
            Shadows.shadowOf(Looper.getMainLooper()).idle()
            Thread.yield()
        }
        assertFalse("store-drain-pending clears once drain finishes", pendingFile.exists())
        assertTrue("app-revision updated after drain finishes", File(dir, "app-revision").isFile)
        assertTrue("follow-up broadcast sent after drain finishes", shadowApp.broadcastIntents.size >= 3)
    }

    @Test
    fun search_index_write_guard_arms_pending_marker_before_advancing_app_revision() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively() }
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget_736561726368")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(53, info)

        assertTrue(WidgetNotify.beginSearchIndexWrite(context))
        val pendingFile = File(dir, "search-index-write-pending")
        assertTrue("search-index-write-pending exists before disk write", pendingFile.isFile)

        assertFalse("failed search-index write keeps pending marker fail-closed", WidgetNotify.endSearchIndexWrite(context, false))
        assertTrue(pendingFile.isFile)

        assertTrue(WidgetNotify.beginSearchIndexWrite(context))
        assertTrue(WidgetNotify.endSearchIndexWrite(context, true))
        assertFalse("clean search-index write clears pending marker", pendingFile.exists())
        val revFile = File(dir, "app-revision")
        assertTrue("clean search-index write advances app-revision", revFile.isFile && revFile.readText().trim().isNotEmpty())
    }

    @Test
    fun reconcile_drain_pending_clears_leftover_marker_after_later_clean_drain() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively(); mkdirs() }
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget0")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(71, info)

        val pendingFile = File(dir, "store-drain-pending").apply { writeText("leftover-token") }
        WidgetNotify.drainDirect = { false }
        WidgetNotify.reconcileDrainPending(context)
        assertTrue("failed drain must leave store-drain-pending intact", pendingFile.exists())

        WidgetNotify.drainDirect = { true }
        WidgetNotify.reconcileDrainPending(context)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertFalse("clean drain must clear leftover store-drain-pending", pendingFile.exists())
        assertTrue("reconcile must advance app-revision", File(dir, "app-revision").isFile)
        assertTrue("reconcile must broadcast wake to providers", shadowApp.broadcastIntents.isNotEmpty())
    }

    @Test
    fun pin_refuses_cleanly_when_kind_is_missing_or_pinning_unsupported() {
        val activity = Robolectric.buildActivity(OpenUrlTest.Links::class.java).get()
        assertThrows(IllegalStateException::class.java) {
            WidgetNotify.pin(activity, "missing-kind")
        }
    }

    @Test
    fun cold_watch_wakes_widgets_when_app_revision_was_not_yet_broadcast_and_retries_timed_out_orphan_repair() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively(); mkdirs() }
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget0")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(81, info)

        // Case 1: Sign-out advanced app-revision and removed store-write-pending, then crashed before broadcast delivery.
        File(dir, "app-revision").writeText("rev-after-signout")
        File(dir, "last-broadcast-revision").writeText("rev-before-signout")
        shadowApp.clearBroadcastIntents()
        WidgetNotify.configureForExtension(context)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertTrue(
            "cold watcher startup must wake placed widgets when app-revision differs from last-broadcast-revision",
            shadowApp.broadcastIntents.any { it.action == AppWidgetManager.ACTION_APPWIDGET_UPDATE },
        )
        assertEquals("rev-after-signout", File(dir, "last-broadcast-revision").readText().trim())

        // Case 2: Slow cold boot causes first 2s orphan-write repair drain to time out; retry succeeds and clears marker.
        resetWithMainHandler()
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(81, info)
        File(dir, "store-write-pending").writeText("orphan")
        var attempts = 0
        WidgetNotify.drainDirect = {
            attempts++
            if (attempts == 1) {
                false
            } else {
                File(dir, "store-write-pending").delete()
                File(dir, "app-revision").writeText("rev-repaired")
                true
            }
        }
        shadowApp.clearBroadcastIntents()
        WidgetNotify.configureForExtension(context)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertEquals("first attempt timed out during boot", 1, attempts)
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(3))
        assertEquals("delayed retry must re-run orphan-write repair after timeout", 2, attempts)
        assertFalse(File(dir, "store-write-pending").exists())
        assertTrue(shadowApp.broadcastIntents.any { it.action == AppWidgetManager.ACTION_APPWIDGET_UPDATE })
    }

    @Test
    @Config(sdk = [35])
    fun broadcast_retry_preserves_latched_preview_refresh_after_transient_failure() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively(); mkdirs() }
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget0")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(82, info)

        File(dir, "generation.json").writeText("""{"rel":"entries/ota-preview","cohort":"c1"}""")
        var failFirst = true
        val flakyCtx = object : android.content.ContextWrapper(context) {
            override fun getApplicationContext(): Context = this
            override fun sendBroadcast(intent: Intent?) {
                if (failFirst) {
                    failFirst = false
                    throw SecurityException("transient failure before preview delivery")
                }
                super.sendBroadcast(intent)
            }
        }
        shadowApp.clearBroadcastIntents()
        WidgetNotify.now(flakyCtx, drained = null, refreshPreviews = true)
        assertTrue(
            "initial preview send failed before reaching AMS",
            shadowApp.broadcastIntents.none { it.action == "dev.exact.widgets.REFRESH_PREVIEWS" },
        )
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(3))
        assertTrue(
            "retry must re-deliver ACTION_REFRESH_PREVIEWS on API 35+",
            shadowApp.broadcastIntents.any { it.action == "dev.exact.widgets.REFRESH_PREVIEWS" },
        )
        assertTrue(
            "retry must re-deliver ACTION_APPWIDGET_UPDATE",
            shadowApp.broadcastIntents.any { it.action == AppWidgetManager.ACTION_APPWIDGET_UPDATE },
        )
        assertTrue(
            "retry must stamp generation after preview + update delivery",
            File(dir, "last-broadcast-generation").readText().trim().startsWith("ota:"),
        )
        assertFalse(
            "durable preview-refresh-pending marker must clear once preview delivery succeeds",
            File(dir, "preview-refresh-pending").exists(),
        )
    }

    @Test
    @Config(sdk = [35])
    fun failed_pending_generation_write_fails_closed_and_preview_config_change_retries_across_failures_and_restarts() {
        resetWithMainHandler()
        val dir = File(context.noBackupFilesDir, "exact-widgets").apply { deleteRecursively(); mkdirs() }
        val shadowApp = Shadows.shadowOf(RuntimeEnvironment.getApplication())
        val manager = AppWidgetManager.getInstance(context)
        val shadowManager = Shadows.shadowOf(manager)
        val provider = ComponentName(context.packageName, "dev.exact.app.ExactWidget0")
        val info = AppWidgetProviderInfo().apply { this.provider = provider }
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(83, info)

        // 1. If writing "pending" to last-broadcast-generation fails, broadcastUpdate must return false BEFORE
        //    sending any broadcasts so partial OTA delivery can never happen untracked.
        File(dir, "generation.json").writeText("""{"rel":"entries/ota-fail-closed","cohort":"c1"}""")
        val genMarker = File(dir, "last-broadcast-generation").apply { mkdirs() } // Block rename onto file.
        shadowApp.clearBroadcastIntents()
        try {
            assertFalse(
                "broadcastUpdate must fail closed when pending generation marker write fails",
                WidgetNotify.broadcastUpdate(context, refreshPreviews = true),
            )
            assertTrue(
                "no widget broadcasts may be sent when dirty-marker write fails",
                shadowApp.broadcastIntents.isEmpty(),
            )
        } finally {
            genMarker.deleteRecursively()
        }

        // 2. Direct refreshPreviewsIfConfigChanged failure must NOT advance lastPreviewConfigKey, must persist
        //    preview-refresh-pending across process restart, and must retry cleanly.
        resetWithMainHandler()
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(83, info)
        File(dir, "generation.json").delete()
        var failPreview = true
        val flakyCtx = object : android.content.ContextWrapper(context) {
            override fun getApplicationContext(): Context = this
            override fun sendBroadcast(intent: Intent?) {
                if (failPreview && intent?.action == "dev.exact.widgets.REFRESH_PREVIEWS") {
                    throw SecurityException("transient preview IPC failure")
                }
                super.sendBroadcast(intent)
            }
        }
        shadowApp.clearBroadcastIntents()
        WidgetNotify.refreshPreviewsIfConfigChanged(flakyCtx)
        assertTrue(
            "failed config-change preview send must persist preview-refresh-pending on disk",
            File(dir, "preview-refresh-pending").isFile,
        )
        assertTrue(shadowApp.broadcastIntents.none { it.action == "dev.exact.widgets.REFRESH_PREVIEWS" })

        // Simulate process restart while preview-refresh-pending is on disk, with sends now succeeding.
        failPreview = false
        resetWithMainHandler()
        shadowManager.addInstalledProvidersForProfile(null, info)
        shadowManager.addBoundWidget(83, info)
        shadowApp.clearBroadcastIntents()
        WidgetNotify.configureForExtension(flakyCtx)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertTrue(
            "cold start after restart must retry persisted preview-refresh-pending",
            shadowApp.broadcastIntents.any { it.action == "dev.exact.widgets.REFRESH_PREVIEWS" },
        )
        assertFalse(
            "preview-refresh-pending marker cleared after successful retry",
            File(dir, "preview-refresh-pending").exists(),
        )
    }
}
