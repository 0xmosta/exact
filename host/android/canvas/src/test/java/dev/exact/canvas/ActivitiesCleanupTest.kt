package dev.exact.canvas

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import android.os.Looper
import org.json.JSONArray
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
import java.io.File
import java.util.UUID

/** Round 10-11 regressions for immediate-end commits, grace FCM ends, pinned schemas, upgrade summaries, and nullable fields. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34, 35], manifest = Config.NONE, shadows = [ActivitiesTest.Host::class])
class ActivitiesCleanupTest {
    private val context = RuntimeEnvironment.getApplication()
    private val manager = context.getSystemService(NotificationManager::class.java)
    private var tickets = 0L

    private class InterceptingPrefs(
        private val delegate: SharedPreferences,
        private val failCommit: () -> Boolean,
        private val onCommit: (Boolean) -> Unit = {},
    ) : SharedPreferences by delegate {
        override fun edit(): SharedPreferences.Editor = InterceptingEditor(delegate.edit(), failCommit, onCommit)
    }

    private class InterceptingEditor(
        private val delegate: SharedPreferences.Editor,
        private val failCommit: () -> Boolean,
        private val onCommit: (Boolean) -> Unit,
    ) : SharedPreferences.Editor by delegate {
        override fun putString(key: String?, value: String?) = apply { delegate.putString(key, value) }
        override fun remove(key: String?) = apply { delegate.remove(key) }
        override fun clear() = apply { delegate.clear() }
        override fun apply() { delegate.apply() }
        override fun commit(): Boolean {
            if (failCommit()) {
                onCommit(false)
                return false
            }
            val ok = delegate.commit()
            onCommit(ok)
            return ok
        }
    }

    private fun wrappedContext(
        failMetaCommit: () -> Boolean,
        failStateCommit: () -> Boolean,
        onMetaCommit: (Boolean) -> Unit = {},
        onStateCommit: (Boolean) -> Unit = {},
    ): Context = object : ContextWrapper(context) {
        override fun getApplicationContext(): Context = this
        override fun getSharedPreferences(name: String, mode: Int): SharedPreferences {
            val base = super.getSharedPreferences(name, mode)
            return when (name) {
                "exact.activities.meta" -> InterceptingPrefs(base, failMetaCommit, onMetaCommit)
                "exact.activities" -> InterceptingPrefs(base, failStateCommit, onStateCommit)
                else -> base
            }
        }
    }

    private fun send(command: String, vararg args: Any): JSONObject {
        val ticket = ++tickets
        Activities.request(JSONObject().put("ticket", ticket).put("command", command).put("args", JSONArray(args.toList())).toString())
        shadowOf(Looper.getMainLooper()).idle()
        return ActivitiesTest.Host.reports.single { it.optLong("ticket") == ticket }
    }

    @Before fun setUp() {
        ActivitiesTest.Host.reports.clear()
        Exact.live = false
        manager.cancelAll()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().clear().commit()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().clear().commit()
        Activities.resetForTests()
        manager.createNotificationChannel(NotificationChannel("trips", "Trips", NotificationManager.IMPORTANCE_DEFAULT))
        Activities.application = context
        Activities.rows = mapOf(
            "remote" to Activities.Row("remote", "trips", "title", "detail", push = true),
        )
    }

    @After fun tearDown() {
        Exact.live = false
        manager.cancelAll()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().clear().commit()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().clear().commit()
        Activities.resetForTests()
    }

    @Test fun local_immediate_end_uses_single_durable_meta_commit_and_recovers_leftover_state() {
        val id = send("startActivity", "remote", JSONObject().put("title", "Live").put("detail", "A")).getJSONObject("body").getString("id")
        val metaBefore = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null)!!
        val stateBefore = context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null)!!

        // Case 1: metaPrefs.commit() fails -> single authoritative commit rejects with 400, preserving notification/meta/state.
        var stateCommits = 0
        Activities.application = wrappedContext(
            failMetaCommit = { true },
            failStateCommit = { false },
            onStateCommit = { stateCommits++ },
        )
        val failMetaReply = send("endActivity", id, JSONObject().put("title", "Done").put("detail", "B"), "immediate")
        assertEquals(400, failMetaReply.getInt("status"))
        assertEquals("states.commit() must not run", 0, stateCommits)
        assertTrue(manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        assertEquals(metaBefore, context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertEquals(stateBefore, context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null))
        assertNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null))

        // Case 2: metaPrefs.commit() succeeds; even if states.apply() is lost before restart, end succeeds and report() prunes leftover state.
        var metaCommitCount = 0
        Activities.application = wrappedContext(
            failMetaCommit = { false },
            failStateCommit = { true },
            onMetaCommit = { if (it) metaCommitCount++ },
        )
        val okReply = send("endActivity", id, JSONObject().put("title", "Done").put("detail", "B"), "immediate")
        assertEquals(200, okReply.getInt("status"))
        assertEquals("exactly one authoritative meta commit", 1, metaCommitCount)
        assertFalse(manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        assertNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertNotNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null))

        // Simulate states.apply() never reaching disk before restart: report() prunes it without reviving the activity.
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().putString(id, stateBefore).commit()
        Activities.resetForTests()
        Activities.application = context
        Activities.rows = mapOf("remote" to Activities.Row("remote", "trips", "title", "detail", push = true))
        ActivitiesTest.Host.reports.clear()
        Activities.request("""{"enumerate":true}""")
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(0, ActivitiesTest.Host.reports.last { it.has("activities") }.getJSONArray("activities").length())
        assertNull("leftover state must be pruned on recovery", context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null))
    }

    @Test fun push_immediate_end_aborts_before_cancel_when_commit_fails() {
        val id = send("startActivity", "remote", JSONObject().put("title", "PushLive").put("detail", "A")).getJSONObject("body").getString("id")
        val token = JSONObject(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null)!!).getString("token")
        val metaBefore = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null)!!

        val failMetaCtx = wrappedContext(failMetaCommit = { true }, failStateCommit = { false })
        Activities.application = failMetaCtx
        assertTrue(Activities.handlePush(failMetaCtx, mapOf("exact_activity" to "end", "id" to id, "token" to token, "policy" to "immediate")))
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("FCM immediate end must not cancel notification after commit failure", manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        assertEquals(metaBefore, context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null))
    }

    @Test fun report_cancels_stranded_summaryless_child_matching_tombstone_even_without_mappings() {
        val id = send("startActivity", "remote", JSONObject().put("title", "Stranded").put("detail", "A")).getJSONObject("body").getString("id")
        val child = manager.activeNotifications.single { it.id == 0x61637476 && it.tag == id }
        val inst = child.notification.extras.getString("dev.exact.activity.instance")!!
        // Simulate summary-less child left behind after crash between dismissAndForgetSync and cancel().
        manager.cancel(id, 0x61637476 + 1)
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit()
            .remove(id)
            .putString("_dismissed_instances", JSONArray(listOf("$id:$inst")).toString())
            .commit()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().remove(id).commit()

        Activities.resetForTests()
        Activities.application = context
        Activities.rows = emptyMap()
        ActivitiesTest.Host.reports.clear()

        Activities.resumed()
        shadowOf(Looper.getMainLooper()).idle()

        assertFalse("stranded tombstoned child must be cancelled during recovery", manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        val report = ActivitiesTest.Host.reports.last { it.has("activities") }
        assertEquals(0, report.getJSONArray("activities").length())
    }

    @Test fun unrelated_notification_tagged_with_reserved_dismissed_key_is_never_cancelled_or_deleted() {
        val id = send("startActivity", "remote", JSONObject().put("title", "Keep").put("detail", "A")).getJSONObject("body").getString("id")
        val inst = manager.activeNotifications.single { it.id == 0x61637476 && it.tag == id }.notification.extras.getString("dev.exact.activity.instance")!!
        val sentinel = JSONArray(listOf("$id:$inst")).toString()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit()
            .putString("_dismissed_instances", sentinel)
            .commit()

        // Unrelated same-ID notification whose tag collides with the internal bookkeeping key.
        val unrelated = Notification.Builder(context, "trips").setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle("ThirdParty").build()
        manager.notify("_dismissed_instances", 0x61637476, unrelated)

        Activities.request("""{"enumerate":true}""")
        shadowOf(Looper.getMainLooper()).idle()

        assertTrue(
            "unrelated notification tagged _dismissed_instances must not be treated as Exact-owned",
            manager.activeNotifications.any { it.id == 0x61637476 && it.tag == "_dismissed_instances" },
        )
        assertEquals(
            "internal tombstone set must survive orphan sweep",
            sentinel,
            context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null),
        )
    }

    @Test fun resumed_with_empty_rows_reports_only_when_surviving_state_exists() {
        Activities.rows = emptyMap()
        ActivitiesTest.Host.reports.clear()
        Activities.resumed()
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("fresh unmapped app should not emit reports on resume", ActivitiesTest.Host.reports.isEmpty())

        // Start under an older mapping, then upgrade to empty rows and verify resumed() reports the surviving activity.
        Activities.rows = mapOf("remote" to Activities.Row("remote", "trips", "title", "detail"))
        val id = send("startActivity", "remote", JSONObject().put("title", "Surviving").put("detail", "A")).getJSONObject("body").getString("id")
        Activities.rows = emptyMap()
        ActivitiesTest.Host.reports.clear()
        Activities.resumed()
        shadowOf(Looper.getMainLooper()).idle()

        val listed = ActivitiesTest.Host.reports.last { it.has("activities") }.getJSONArray("activities")
        assertEquals(1, listed.length())
        assertEquals(id, listed.getJSONObject(0).getString("id"))
    }

    @Test fun push_immediate_end_honors_crash_start_grace_and_enforces_token_and_seq() {
        val id = "grace-push-1"
        val inst = UUID.randomUUID().toString()
        val token = "a".repeat(64)
        val now = System.currentTimeMillis()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit()
            .putString(id, """{"title":"Booting","detail":"Soon"}""").commit()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit()
            .putString(
                id,
                JSONObject()
                    .put("instance", inst)
                    .put("token", token)
                    .put("seq", 5)
                    .put("startedAt", now - 2_000L)
                    .put("kind", "remote")
                    .toString(),
            )
            .commit()

        // Wrong token and stale seq are both refused during grace.
        assertTrue(Activities.handlePush(context, mapOf("exact_activity" to "end", "id" to id, "token" to "b".repeat(64), "seq" to "6", "policy" to "immediate")))
        assertNotNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertTrue(Activities.handlePush(context, mapOf("exact_activity" to "end", "id" to id, "token" to token, "seq" to "5", "policy" to "immediate")))
        assertNotNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))

        // Removed kind during crash-start grace must NOT be cancellable via FCM even if another kind still has push=true.
        val removedId = "grace-removed-kind"
        val removedInst = UUID.randomUUID().toString()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit()
            .putString(removedId, """{"title":"Old","detail":"Removed"}""").commit()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit()
            .putString(
                removedId,
                JSONObject()
                    .put("instance", removedInst)
                    .put("token", token)
                    .put("startedAt", now - 2_000L)
                    .put("kind", "removed_kind")
                    .toString(),
            )
            .commit()
        assertTrue(Activities.handlePush(context, mapOf("exact_activity" to "end", "id" to removedId, "token" to token, "policy" to "immediate")))
        assertNotNull("removed kind must not be cancelled via FCM", context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(removedId, null))
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().remove(removedId).commit()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().remove(removedId).commit()

        // Authenticated immediate end with advancing seq terminates the grace start durably and records tombstone.
        assertTrue(Activities.handlePush(context, mapOf("exact_activity" to "end", "id" to id, "token" to token, "seq" to "6", "policy" to "immediate")))
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        val dismissed = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null)
        assertTrue("tombstone must record grace instance", dismissed?.contains("$id:$inst") == true)
        ActivitiesTest.Host.reports.clear()
        Activities.request("""{"enumerate":true}""")
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(0, ActivitiesTest.Host.reports.last { it.has("activities") }.getJSONArray("activities").length())
    }

    @Test fun post_ota_local_update_and_kept_end_validate_against_pinned_schema() {
        val exactDir = File(context.noBackupFilesDir, "exact/test-pin-app").apply { deleteRecursively(); mkdirs() }
        val updateDir = File(exactDir, "update").apply { mkdirs() }
        val otaA = File(updateDir, "entries/ota_pin_a/assets").apply { mkdirs() }
        val otaB = File(updateDir, "entries/ota_pin_b/assets").apply { mkdirs() }
        assertNotNull("otaA fixture must pass AssetRoot.verifyOtaDir", AssetRoot.verifyOtaDir(context, otaA))
        assertNotNull("otaB fixture must pass AssetRoot.verifyOtaDir", AssetRoot.verifyOtaDir(context, otaB))
        File(otaA, "plans").mkdirs(); File(otaA, "activities").mkdirs()
        File(otaB, "plans").mkdirs(); File(otaB, "activities").mkdirs()
        File(otaA.parentFile!!, "app.plan").writeBytes(byteArrayOf(1))
        File(otaA.parentFile!!, "exact.json").writeText("{}")
        File(otaB.parentFile!!, "app.plan").writeBytes(byteArrayOf(1))
        File(otaB.parentFile!!, "exact.json").writeText("{}")
        val streamJson = """"stream":{"channel":"production","compatibilityId":"compat-1","seq":1}"""
        val digestA = "3".repeat(64)
        val digestB = "4".repeat(64)
        File(otaA, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digestA"},{"kind":"localonly","shape":"$digestA"}]""")
        File(otaA, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        File(otaA, "activities/localonly.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        File(otaB, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digestB"},{"kind":"localonly","shape":"$digestB"}]""")
        File(otaB, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"},"eta":{"type":"string"}},"required":["title","detail","eta"],"additionalProperties":false}""",
        )
        File(otaB, "activities/localonly.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"},"eta":{"type":"string"}},"required":["title","detail","eta"],"additionalProperties":false}""",
        )
        Activities.rows = mapOf(
            "remote" to Activities.Row("remote", "trips", "title", "detail", push = true),
            "localonly" to Activities.Row("localonly", "trips", "title", "detail", push = false),
        )
        File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_pin_a",$streamJson}""")
        ActivitiesTest.Host.assetRootOverride = otaA.path
        AssetRoot.recordActiveRoot(context, otaA.path)

        try {
            val id = send("startActivity", "remote", JSONObject().put("title", "Gen A").put("detail", "1")).getJSONObject("body").getString("id")
            val localId = send("startActivity", "localonly", JSONObject().put("title", "Local A").put("detail", "1")).getJSONObject("body").getString("id")
            val localKeptId = send("startActivity", "localonly", JSONObject().put("title", "Local Kept A").put("detail", "1")).getJSONObject("body").getString("id")
            val metaPrefs = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE)
            val remoteMeta = JSONObject(metaPrefs.getString(id, null)!!)
            val localMeta = JSONObject(metaPrefs.getString(localId, null)!!)
            assertTrue("push=true activity persists pinned schema snapshot", remoteMeta.optString("schema", "").isNotEmpty())
            assertFalse("push=false activity omits persisted schema snapshot", localMeta.has("schema"))
            val token = remoteMeta.getString("token")

            // Local-only (push=false) activities validate consistently against the active generation B both before
            // (while otaA is still verified on disk) and after OTA A is GC'd, for both update and kept end.
            File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_pin_b","lastGood":"ota_pin_a",$streamJson}""")
            ActivitiesTest.Host.assetRootOverride = otaB.path
            AssetRoot.recordActiveRoot(context, otaB.path)
            assertEquals(200, send("updateActivity", localId, JSONObject().put("title", "Local B1").put("detail", "2").put("eta", "5m")).getInt("status"))
            assertEquals(
                "pre-GC kept end on push=false activity must validate against active generation B",
                200,
                send("endActivity", localKeptId, JSONObject().put("title", "Local Done").put("detail", "2").put("eta", "0m"), "default").getInt("status"),
            )
            otaA.parentFile!!.deleteRecursively()
            assertEquals(200, send("updateActivity", localId, JSONObject().put("title", "Local B2").put("detail", "3").put("eta", "4m")).getInt("status"))

            // Large (>256 KiB) schema on a push=false local activity still starts cleanly, while push=true refuses it.
            val hugeEnum = (0 until 6000).joinToString(",") { "\"val_${it}_${"x".repeat(40)}\"" }
            val hugeSchema = """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string","enum":[$hugeEnum]}},"required":["title","detail"],"additionalProperties":false}"""
            File(otaB, "activities/localonly.schema.json").writeText(hugeSchema)
            assertEquals(
                "local-only activity with >256 KiB schema must still start",
                200,
                send("startActivity", "localonly", JSONObject().put("title", "Big").put("detail", "val_0_${"x".repeat(40)}")).getInt("status"),
            )

            // Local update with schema-B extra field must be rejected against pinned schema A.
            val badUpdate = send("updateActivity", id, JSONObject().put("title", "Gen B").put("detail", "2").put("eta", "5m"))
            assertEquals("post-OTA local update must reject schema-B field", 400, badUpdate.getInt("status"))

            // Local update matching pinned schema A succeeds.
            val okUpdate = send("updateActivity", id, JSONObject().put("title", "Gen A2").put("detail", "2"))
            assertEquals(200, okUpdate.getInt("status"))

            // Local kept end with schema-B extra field must also be rejected.
            val badKeptEnd = send("endActivity", id, JSONObject().put("title", "Done").put("detail", "3").put("eta", "0m"), "default")
            assertEquals("post-OTA kept end must reject schema-B field", 400, badKeptEnd.getInt("status"))

            // Subsequent stateless FCM kept end still succeeds because saved state conforms to pinned schema A.
            assertTrue(Activities.handlePush(context, mapOf("exact_activity" to "end", "id" to id, "token" to token, "policy" to "default")))
            shadowOf(Looper.getMainLooper()).idle()
            val posted = manager.activeNotifications.single { it.id == 0x61637476 && it.tag == id }
            assertTrue("stateless FCM kept end must succeed", posted.notification.extras.getLong("dev.exact.activity.ended", 0L) > 0L)

            // Push-enabled activity still enforces the 256 KiB pinned-schema cap on startActivity.
            File(otaB, "activities/remote.schema.json").writeText(hugeSchema)
            assertEquals(
                "push=true activity with >256 KiB schema must still be refused",
                400,
                send("startActivity", "remote", JSONObject().put("title", "BigPush").put("detail", "val_0_${"x".repeat(40)}")).getInt("status"),
            )
        } finally {
            ActivitiesTest.Host.assetRootOverride = null
            AssetRoot.recordActiveRoot(context, null)
            exactDir.deleteRecursively()
        }
    }

    @Test fun upgrade_base_version_summary_is_cancelled_while_unrelated_summary_is_preserved() {
        val legacyId = "legacy-upgrade-1"
        val unrelatedId = "other-sdk-group"
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit()
            .putString(legacyId, """{"title":"Old","detail":"PreUpgrade"}""").commit()
        val legacySummary = Notification.Builder(context, "trips")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("Old")
            .setGroup(legacyId)
            .setGroupSummary(true)
            .build()
        val unrelatedSummary = Notification.Builder(context, "trips")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("Other")
            .setGroup(unrelatedId)
            .setGroupSummary(true)
            .build()
        manager.notify(legacyId, 0x61637476 + 1, legacySummary)
        manager.notify(unrelatedId, 0x61637476 + 1, unrelatedSummary)

        Activities.request("""{"enumerate":true}""")
        shadowOf(Looper.getMainLooper()).idle()

        assertFalse(
            "base-version orphaned summary matching persisted states key must be cancelled",
            manager.activeNotifications.any { it.id == 0x61637476 + 1 && it.tag == legacyId },
        )
        assertTrue(
            "unrelated summary not in Exact states must be preserved",
            manager.activeNotifications.any { it.id == 0x61637476 + 1 && it.tag == unrelatedId },
        )
        assertNull(context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(legacyId, null))
    }

    @Test fun validate_state_allows_null_segments_points_metrics_without_schema() {
        val row = Activities.Row(
            kind = "rich",
            channel = "trips",
            title = "title",
            segments = "segments",
            points = "points",
            metrics = "metrics",
        )
        val nullState = JSONObject()
            .put("title", "Live")
            .put("segments", JSONObject.NULL)
            .put("points", JSONObject.NULL)
            .put("metrics", JSONObject.NULL)
        assertNull("null optional collections must be accepted when schema is absent", ActivityStyles.validateState(row, nullState, null))

        val strictSchema = JSONObject(
            """{"type":"object","properties":{"title":{"type":"string"},"segments":{"type":"array"},"points":{"type":"array"},"metrics":{"type":"array"}},"required":["title","segments","points","metrics"]}""",
        )
        assertNotNull("non-nullable schema must still reject null collections", ActivityStyles.validateState(row, nullState, strictSchema))
    }
}
