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

/** Round 10 regressions for durable immediate-end rollback, stranded tombstoned children, reserved keys, and empty-row resume. */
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

    @Test fun local_immediate_end_commit_failure_short_circuits_and_rolls_back_durably() {
        val id = send("startActivity", "remote", JSONObject().put("title", "Live").put("detail", "A")).getJSONObject("body").getString("id")
        val metaBefore = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null)!!
        val stateBefore = context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null)!!

        // Case 1: metaPrefs.commit() fails -> states.commit() must not run at all, end returns 400, notification remains.
        var stateCommits = 0
        Activities.application = wrappedContext(
            failMetaCommit = { true },
            failStateCommit = { false },
            onStateCommit = { stateCommits++ },
        )
        val failMetaReply = send("endActivity", id, JSONObject().put("title", "Done").put("detail", "B"), "immediate")
        assertEquals(400, failMetaReply.getInt("status"))
        assertEquals("states.commit() must be skipped after meta commit failure", 0, stateCommits)
        assertTrue(manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        assertEquals(metaBefore, context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertEquals(stateBefore, context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null))

        // Case 2: metaPrefs.commit() succeeds then states.commit() fails -> meta rollback must use synchronous commit().
        var metaCommitCount = 0
        Activities.application = wrappedContext(
            failMetaCommit = { false },
            failStateCommit = { true },
            onMetaCommit = { if (it) metaCommitCount++ },
        )
        val failStateReply = send("endActivity", id, JSONObject().put("title", "Done").put("detail", "B"), "immediate")
        assertEquals(400, failStateReply.getInt("status"))
        assertEquals("expected initial meta commit plus synchronous rollback commit", 2, metaCommitCount)
        assertTrue(manager.activeNotifications.any { it.id == 0x61637476 && it.tag == id })
        assertEquals(metaBefore, context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null))
        assertEquals(stateBefore, context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(id, null))
        assertNull(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString("_dismissed_instances", null))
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
}
