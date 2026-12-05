package dev.exact.canvas

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.graphics.Color
import android.graphics.drawable.Icon
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.service.notification.StatusBarNotification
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
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** What a live activity posts (LLP 1126 D13) on Android 14–17, including rich fields, dismissal, privacy, and FCM pushes. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34, 35], manifest = Config.NONE, shadows = [ActivitiesTest.Host::class])
class ActivitiesTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            val reports = ArrayList<JSONObject>()
            var assetRootOverride: String? = null
            val openAppCalls = ArrayList<String>()
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun activities(report: String) { reports += JSONObject(report) }
            @JvmStatic @Implementation fun assetRoot(): String? = assetRootOverride
            @JvmStatic @Implementation fun openApp(uri: String): ParcelFileDescriptor? {
                openAppCalls += uri
                return null
            }
            @JvmStatic @Implementation fun openAppGranted(uri: String): ParcelFileDescriptor? {
                openAppCalls += uri
                return null
            }
        }
    }

    private val context = RuntimeEnvironment.getApplication()
    private val manager = context.getSystemService(NotificationManager::class.java)
    private var tickets = 0L

    @Before fun setUp() {
        Host.reports.clear()
        Host.assetRootOverride = null
        Host.openAppCalls.clear()
        Exact.live = false
        manager.cancelAll()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().clear().apply()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().clear().apply()
        context.getSharedPreferences("exact.asset_root", Context.MODE_PRIVATE).edit().clear().apply()
        Activities.resetForTests()
        manager.createNotificationChannel(NotificationChannel("trips", "Trips", NotificationManager.IMPORTANCE_DEFAULT))
        Activities.application = context
        Activities.rows = mapOf("departure" to Activities.Row("departure", "trips", "label", "detail", "done", null, "at"))
    }

    @After fun tearDown() {
        Exact.live = false
        Host.assetRootOverride = null
        Host.openAppCalls.clear()
        manager.cancelAll()
        context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).edit().clear().apply()
        context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().clear().apply()
        context.getSharedPreferences("exact.asset_root", Context.MODE_PRIVATE).edit().clear().apply()
        Activities.resetForTests()
    }

    private fun tokenFor(id: String): String {
        val last = Host.reports.last { it.has("activities") }.getJSONArray("activities")
        for (i in 0 until last.length()) {
            val item = last.getJSONObject(i)
            if (item.getString("id") == id) return item.getString("token")
        }
        error("no token reported for $id")
    }

    private fun state(label: String, done: Double) = JSONObject().put("label", label).put("detail", "Platform 2").put("done", done).put("at", System.currentTimeMillis() + 600_000)

    /** Send [command], let the shade settle, and return its answer. */
    private fun send(command: String, vararg args: Any): JSONObject {
        val ticket = ++tickets
        Activities.request(JSONObject().put("ticket", ticket).put("command", command).put("args", JSONArray(args.toList())).toString())
        shadowOf(Looper.getMainLooper()).idle()
        return Host.reports.single { it.optLong("ticket") == ticket }
    }

    private fun start(label: String) = send("startActivity", "departure", state(label, 0.25)).getJSONObject("body").getString("id")

    private fun posts(id: String) = manager.activeNotifications.filter { it.tag == id }
    private fun StatusBarNotification.summary() = notification.flags and Notification.FLAG_GROUP_SUMMARY != 0
    private fun StatusBarNotification.ongoing() = notification.flags and Notification.FLAG_ONGOING_EVENT != 0
    private fun listed() = Host.reports.last { it.has("activities") }.getJSONArray("activities").length()

    @Test fun eachActivityIsAPrivateGroupOfItsOwnWhoseSummaryNeverAlertsNorAsksForPromotion() {
        val ids = listOf(start("Departure 1"), start("Departure 2"), start("Departure 3"))
        for (id in ids) {
            val (summary, child) = posts(id).partition { it.summary() }.let { it.first.single() to it.second.single() }
            assertTrue("activity group uses private per-instance prefix", child.notification.group.startsWith("dev.exact.activity:$id:"))
            assertNotEquals("activity group must not collide with bare id", id, child.notification.group)
            assertEquals(child.notification.group, summary.notification.group)
            assertTrue(child.ongoing() && summary.ongoing())
            assertTrue(child.notification.extras.getBoolean(Notification.EXTRA_REQUEST_PROMOTED_ONGOING))
            assertFalse(summary.notification.extras.getBoolean(Notification.EXTRA_REQUEST_PROMOTED_ONGOING))
            assertEquals(Notification.GROUP_ALERT_CHILDREN, summary.notification.groupAlertBehavior)
            assertEquals(child.notification.channelId, summary.notification.channelId)
        }
        assertEquals(6, manager.activeNotifications.size)
        assertEquals(3, listed())
    }

    @Test fun anUpdateReplacesTheActivitysPostAndLeavesItsSummary() {
        val id = start("Departure 1")
        val summary = posts(id).single { it.summary() }.notification
        send("updateActivity", id, state("Departure delayed", 0.5), JSONObject.NULL, JSONObject.NULL)
        val after = posts(id)
        assertEquals(2, after.size)
        assertEquals("Departure delayed", after.single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
        assertSame(summary, after.single { it.summary() }.notification)
    }

    @Test fun aKeptEndTimesOutWithItsSummaryAndAnImmediateEndTakesBoth() {
        val kept = start("Departure 1")
        val gone = start("Departure 2")
        send("endActivity", kept, state("Arrived", 1.0), "default")
        val ended = posts(kept)
        assertEquals(2, ended.size)
        assertTrue(ended.none { it.ongoing() })
        val childTimeout = ended.single { !it.summary() }.notification.timeoutAfter
        val summaryTimeout = ended.single { it.summary() }.notification.timeoutAfter
        assertTrue("summary must time out > 0 and no later than child ($summaryTimeout vs $childTimeout)", summaryTimeout in 1..childTimeout)
        send("endActivity", gone, state("Arrived", 1.0), "immediate")
        assertTrue(posts(gone).isEmpty())
        assertEquals(1, listed())
    }

    /** Android sheds an app's updates past five a second, but not one that completes a progress: a kept end's summary
     * update may be shed while the activity's is not. The next list ends the summary as the activity is. */
    @Test fun aKeptEndsSummaryThatStayedOngoingEndsAtTheNextList() {
        val id = start("Departure 1")
        send("endActivity", id, state("Arrived", 1.0), "default")
        val summary = posts(id).single { it.summary() }
        val group = posts(id).single { !it.summary() }.notification.group
        manager.notify(id, summary.id, Notification.Builder(context, "trips").setSmallIcon(android.R.drawable.ic_dialog_info)
            .setGroup(group).setGroupSummary(true).setOngoing(true).build())
        Activities.resumed()
        val after = posts(id).single { it.summary() }.notification
        assertEquals(0, after.flags and Notification.FLAG_ONGOING_EVENT)
        assertTrue(after.timeoutAfter > 0)
    }

    /** A vendor's shade may leave the summary when the person dismisses the activity: the next list cancels it. */
    @Test fun aSummaryWhoseActivityIsGoneIsCancelled() {
        val id = start("Departure 1")
        val child = posts(id).single { !it.summary() }
        manager.cancel(id, child.id)
        Activities.resumed()
        assertTrue(posts(id).isEmpty())
        assertEquals(0, listed())
    }

    @Test fun richLiveUpdateAppliesCountdownSubTextCategoryVisibilityActionsAndDeepLinks() {
        Activities.rows = mapOf(
            "delivery" to Activities.Row(
                kind = "delivery",
                channel = "trips",
                title = "title",
                text = "detail",
                subText = "sub",
                progress = "progress",
                indeterminate = "busy",
                time = "eta",
                url = "href",
                category = "transport",
                chronometer = "auto",
                visibility = "public",
                actions = listOf(
                    Activities.Action(title = "Track", urlField = "href"),
                    Activities.Action(title = "Dismiss", dismiss = true),
                ),
            ),
        )
        val future = System.currentTimeMillis() + 300_000L
        val payload = JSONObject()
            .put("title", "Order #42")
            .put("detail", "Arriving soon")
            .put("sub", "Courier")
            .put("progress", 0.6)
            .put("busy", false)
            .put("eta", future)
            .put("href", "/orders/42")
        val id = send("startActivity", "delivery", payload).getJSONObject("body").getString("id")
        val child = posts(id).single { !it.summary() }.notification
        assertEquals("Courier", child.extras.getCharSequence(Notification.EXTRA_SUB_TEXT))
        assertEquals(Notification.CATEGORY_TRANSPORT, child.category)
        assertEquals(Notification.VISIBILITY_PUBLIC, child.visibility)
        assertTrue(child.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER))
        assertTrue(child.extras.getBoolean(Notification.EXTRA_CHRONOMETER_COUNT_DOWN))
        assertNotNull(child.deleteIntent)
        assertEquals(2, child.actions?.size)
        assertEquals("Track", child.actions[0].title)
        assertEquals("Dismiss", child.actions[1].title)

        // Tap intent routes through Activations.ALIAS to the deep-link URL.
        val tapIntent = shadowOf(child.contentIntent).savedIntent
        assertEquals(Activations.ALIAS, tapIntent.component?.className)
        assertEquals("/orders/42", tapIntent.dataString)

        // Report includes canPostPromotedNotifications fact.
        val lastReport = Host.reports.last { it.has("activities") }
        assertTrue(lastReport.has("canPostPromotedNotifications"))
    }

    @Test fun metricsFallbackFormatsLabelValuePairsOnPre37AndDismissReceiverCleansUp() {
        Activities.rows = mapOf(
            "workout" to Activities.Row(
                kind = "workout",
                channel = "trips",
                title = "title",
                text = "detail",
                metrics = "metrics",
                category = "workout",
            ),
        )
        val payload = JSONObject()
            .put("title", "Morning Run")
            .put("detail", "Outdoor")
            .put("metrics", JSONArray()
                .put(JSONObject().put("label", "Pace").put("value", "4:52/km"))
                .put(JSONObject().put("label", "HR").put("value", "158 bpm")))
        val id = send("startActivity", "workout", payload).getJSONObject("body").getString("id")
        val child = posts(id).single { !it.summary() }.notification
        val bigText = child.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString()
        assertTrue("bigText contains metrics: $bigText", bigText.contains("Pace: 4:52/km · HR: 158 bpm"))

        // Firing DismissReceiver with ACTION_DISMISS cancels both child and summary and reports clean foreground state.
        Exact.live = true
        Host.reports.clear()
        val dismissIntent = shadowOf(child.deleteIntent).savedIntent
        dismissIntent.action = "dev.exact.activity.DISMISS"
        Activities.DismissReceiver().onReceive(context, dismissIntent)
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue(posts(id).isEmpty())
        assertEquals(0, listed())
    }

    @Test fun secretVisibilityAppliesToChildInitialEndedAndRepairedSummaryAndGroupNeverCollidesWithOrdinaryNotifications() {
        Activities.rows = mapOf(
            "secretTrip" to Activities.Row(
                kind = "secretTrip",
                channel = "trips",
                title = "title",
                visibility = "secret",
            ),
        )
        // Post an unrelated ordinary notification using group "trip".
        manager.notify(
            "ordinary",
            777,
            Notification.Builder(context, "trips")
                .setSmallIcon(android.R.drawable.ic_dialog_info)
                .setContentTitle("Ordinary message")
                .setGroup("trip")
                .build(),
        )
        val id = send("startActivity", "secretTrip", JSONObject().put("title", "Private Trip")).getJSONObject("body").getString("id")
        val (summary1, child1) = posts(id).partition { it.summary() }.let { it.first.single().notification to it.second.single().notification }
        assertEquals(Notification.VISIBILITY_SECRET, child1.visibility)
        assertEquals("initial summary must inherit VISIBILITY_SECRET", Notification.VISIBILITY_SECRET, summary1.visibility)

        // End with default policy -> ended summary also carries VISIBILITY_SECRET.
        send("endActivity", id, JSONObject().put("title", "Done"), "default")
        val endedSummary = posts(id).single { it.summary() }.notification
        assertEquals("ended summary must inherit VISIBILITY_SECRET", Notification.VISIBILITY_SECRET, endedSummary.visibility)

        // Shed summary repair in report() preserves VISIBILITY_SECRET too.
        manager.notify(
            id,
            posts(id).single { it.summary() }.id,
            Notification.Builder(context, "trips")
                .setSmallIcon(android.R.drawable.ic_dialog_info)
                .setGroup(child1.group)
                .setGroupSummary(true)
                .setOngoing(true)
                .build(),
        )
        Activities.resumed()
        assertEquals("repaired summary must inherit VISIBILITY_SECRET", Notification.VISIBILITY_SECRET, posts(id).single { it.summary() }.notification.visibility)

        // Ending immediately cancels only the activity's private group, leaving the ordinary notification intact.
        send("endActivity", id, JSONObject().put("title", "Gone"), "immediate")
        assertTrue(posts(id).isEmpty())
        assertTrue("unrelated ordinary notification must survive", manager.activeNotifications.any { it.tag == "ordinary" && it.id == 777 })
    }

    @Test fun strictValidationRefusesMalformedRecordsAndExercisesApi36ProgressStyleIndeterminateColorAndApi37MetricStyle() {
        Activities.rows = mapOf(
            "metricsKind" to Activities.Row(
                kind = "metricsKind",
                channel = "trips",
                title = "title",
                metrics = "metrics",
                chronometer = "none",
            ),
            "progressKind" to Activities.Row(
                kind = "progressKind",
                channel = "trips",
                title = "title",
                progress = "progress",
                indeterminate = "busy",
                segments = "segments",
                points = "points",
                chip = "chip",
            ),
        )
        // Malformed metric (`value: null`), malformed segment (`length: 0`), and malformed point (`position: -1`) are refused.
        val badMetricReply = send(
            "startActivity",
            "metricsKind",
            JSONObject().put("title", "Stats").put(
                "metrics",
                JSONArray()
                    .put(JSONObject().put("label", "Pace").put("value", "5:00/km"))
                    .put(JSONObject().put("label", "HR").put("value", JSONObject.NULL)),
            ),
        )
        assertEquals(400, badMetricReply.getInt("status"))

        val badSegReply = send(
            "startActivity",
            "progressKind",
            JSONObject().put("title", "Delivery").put("progress", 0.5).put("busy", false).put("chip", "4 min")
                .put("segments", JSONArray().put(JSONObject().put("length", 0)))
                .put("points", JSONArray()),
        )
        assertEquals(400, badSegReply.getInt("status"))

        val badPointReply = send(
            "startActivity",
            "progressKind",
            JSONObject().put("title", "Delivery").put("progress", 0.5).put("busy", false).put("chip", "4 min")
                .put("segments", JSONArray().put(JSONObject().put("length", 10)))
                .put("points", JSONArray().put(JSONObject().put("position", -0.2))),
        )
        assertEquals(400, badPointReply.getInt("status"))

        // Valid metrics under pre-37 formats as key-value text and hides timestamp with chronometer=none.
        val validMetrics = JSONObject().put("title", "Stats").put(
            "metrics",
            JSONArray()
                .put(JSONObject().put("label", "Pace").put("value", "5:00/km"))
                .put(JSONObject().put("label", "HR").put("value", "148 bpm"))
                .put(JSONObject().put("label", "Dist").put("value", "6.2 km"))
                .put(JSONObject().put("label", "Cal").put("value", "410")),
        )
        val mId = send("startActivity", "metricsKind", validMetrics).getJSONObject("body").getString("id")
        val mChild = posts(mId).single { !it.summary() }.notification
        assertFalse("chronometer=none hides timestamp even without when", mChild.extras.getBoolean(Notification.EXTRA_SHOW_WHEN, true))
        assertEquals("Pace: 5:00/km · HR: 148 bpm · Dist: 6.2 km · Cal: 410", mChild.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString())

        // API 36 ProgressStyle + indeterminate segment color + shortCriticalText + promoted flag.
        var lastStyledByProgress: Boolean? = null
        var lastIndeterminate: Boolean? = null
        var lastProgress: Int? = null
        var lastSegments: List<Pair<Int, Int?>> = emptyList()
        var lastPoints: List<Pair<Int, Int?>> = emptyList()
        var lastChip: String? = null
        var lastPromoted: Boolean? = null
        var lastMetrics: List<Pair<String, String>> = emptyList()
        Activities.nativeStyles = object : ActivityStyles.NativeStyles {
            override fun applyProgressStyle(
                builder: Notification.Builder,
                styledByProgress: Boolean,
                indeterminate: Boolean,
                progress: Int?,
                segments: List<Pair<Int, Int?>>,
                points: List<Pair<Int, Int?>>,
                trackerIcon: Icon?,
                startIcon: Icon?,
                endIcon: Icon?,
            ) {
                lastStyledByProgress = styledByProgress
                lastIndeterminate = indeterminate
                lastProgress = progress
                lastSegments = segments
                lastPoints = points
            }
            override fun applyMetricStyle(builder: Notification.Builder, metrics: List<Pair<String, String>>) {
                lastMetrics = metrics
            }
            override fun setShortCriticalText(builder: Notification.Builder, text: String) {
                lastChip = text
            }
            override fun setRequestPromotedOngoing(builder: Notification.Builder, requested: Boolean) {
                lastPromoted = requested
            }
        }
        Activities.sdkIntOverride = 36

        val progressPayload = JSONObject()
            .put("title", "Delivery")
            .put("progress", 0.5)
            .put("busy", false)
            .put("chip", "4 min")
            .put(
                "segments",
                JSONArray()
                    .put(JSONObject().put("length", 2_000_000_000.0).put("color", "#2563EB"))
                    .put(JSONObject().put("length", 2_000_000_000.0).put("color", JSONObject.NULL)),
            )
            .put(
                "points",
                JSONArray()
                    .put(JSONObject().put("position", 0.5).put("color", "#10B981"))
                    .put(JSONObject().put("position", 1.0).put("color", JSONObject.NULL)),
            )
        val pId = send("startActivity", "progressKind", progressPayload).getJSONObject("body").getString("id")
        assertEquals("Delivery", posts(pId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
        assertEquals(true, lastStyledByProgress)
        assertEquals(false, lastIndeterminate)
        assertEquals(listOf(1_000_000 to Color.parseColor("#2563EB"), 1_000_000 to null), lastSegments)
        assertEquals(1_000_000, lastProgress)
        assertEquals(listOf(1_000_000 to Color.parseColor("#10B981"), 2_000_000 to null), lastPoints)
        assertEquals("4 min", lastChip)
        assertEquals(true, lastPromoted)

        // Indeterminate ProgressStyle preserves authored color as a single supplied segment.
        val indetPayload = JSONObject(progressPayload.toString()).put("busy", true)
        send("updateActivity", pId, indetPayload, JSONObject.NULL, JSONObject.NULL)
        assertEquals(true, lastIndeterminate)
        assertNull(lastProgress)
        assertEquals(listOf(100 to Color.parseColor("#2563EB")), lastSegments)

        // API 37 MetricStyle receives up to 3 (value, label) pairs without BigText fallback.
        Activities.sdkIntOverride = 37
        val m37Id = send("startActivity", "metricsKind", validMetrics).getJSONObject("body").getString("id")
        assertEquals(listOf("5:00/km" to "Pace", "148 bpm" to "HR", "6.2 km" to "Dist"), lastMetrics)
        assertNull(posts(m37Id).single { !it.summary() }.notification.extras.getCharSequence(Notification.EXTRA_BIG_TEXT))
    }

    @Test fun fcmPushRequiresCapabilityTokenFailsClosedWithoutSchemaBlocksAppStorageAndFallsThroughForStartAndUnknown() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", largeIcon = "icon", push = true),
            "localOnly" to Activities.Row(kind = "localOnly", channel = "trips", title = "title", push = false),
        )
        // Unrecognized command ("sync") and "start" fall through (return false) to app headless push handler.
        assertFalse(Activities.handlePush(context, mapOf("foo" to "bar")))
        assertFalse(Activities.handlePush(context, mapOf("exact_activity" to "sync")))
        assertFalse(Activities.handlePush(context, mapOf("exact_activity" to "start", "kind" to "remote", "id" to "q-1", "state" to """{"title":"Alice"}""")))

        // Start a push-enabled and a non-push activity locally.
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "a".repeat(64)
        File(root, "plans").mkdirs()
        File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digest"}]""")
        File(root, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"anyOf":[{"type":"string"},{"type":"null"}]},"icon":{"anyOf":[{"type":"string"},{"type":"null"}]}},"required":["title","detail","icon"],"additionalProperties":false}""",
        )
        try {
            val localId = send("startActivity", "localOnly", JSONObject().put("title", "Private Local")).getJSONObject("body").getString("id")
            val remoteId = send(
                "startActivity",
                "remote",
                JSONObject().put("title", "Order Placed").put("detail", "Kitchen").put("icon", JSONObject.NULL),
            ).getJSONObject("body").getString("id")
            val token = tokenFor(remoteId)
            assertEquals(64, token.length)
            // Push token must NEVER leak into notification extras (readable by NotificationListenerService).
            val extras = posts(remoteId).single { !it.summary() }.notification.extras
            assertFalse(extras.keySet().any { k -> extras.get(k)?.toString()?.contains(token) == true })

            // Non-push activity reports null token and cannot be mutated via FCM.
            val lastList = Host.reports.last { it.has("activities") }.getJSONArray("activities")
            val localEntry = (0 until lastList.length()).map { lastList.getJSONObject(it) }.single { it.getString("id") == localId }
            assertTrue(localEntry.isNull("token"))

            // Missing or wrong token is rejected.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "shape" to digest,
                "state" to """{"title":"No Token","detail":null,"icon":null}""",
            )))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to "0".repeat(64), "shape" to digest,
                "state" to """{"title":"Wrong Token","detail":null,"icon":null}""",
            )))
            assertEquals("Order Placed", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Wrong shape digest or extra undeclared schema field is rejected.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to "b".repeat(64),
                "state" to """{"title":"Wrong Shape","detail":null,"icon":null}""",
            )))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to digest,
                "state" to """{"title":"Extra","detail":null,"icon":null,"extra":1}""",
            )))
            assertEquals("Order Placed", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Missing activities/<kind>.schema.json at start MUST fail closed (never accept unvalidated push state).
            val schemaFile = File(root, "activities/remote.schema.json")
            val savedSchema = schemaFile.readText()
            schemaFile.delete()
            val unpinnedId = send(
                "startActivity",
                "remote",
                JSONObject().put("title", "No Schema Start").put("detail", "Wait").put("icon", JSONObject.NULL),
            ).getJSONObject("body").getString("id")
            val unpinnedToken = tokenFor(unpinnedId)
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to unpinnedId, "token" to unpinnedToken, "shape" to digest,
                "state" to """{"title":"Missing Schema","detail":"Bad","icon":null}""",
            )))
            assertEquals("No Schema Start", posts(unpinnedId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            send(
                "endActivity",
                unpinnedId,
                JSONObject().put("title", "Done").put("detail", JSONObject.NULL).put("icon", JSONObject.NULL),
                "immediate",
            )
            schemaFile.writeText(savedSchema)

            // Remote FCM push MUST NOT open app:/ storage AND must strip app:/ largeIcon from persisted state!
            Host.openAppCalls.clear()
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to digest, "seq" to "5",
                "state" to """{"title":"Courier En Route","detail":"2 min","icon":"app:/data/secret.png"}""",
            )))
            assertEquals("Courier En Route", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            assertTrue("remote FCM push must never open app:/ largeIcon", Host.openAppCalls.isEmpty())
            val savedAfterRemote = JSONObject(context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE).getString(remoteId, null)!!)
            assertTrue("remote app:/ largeIcon must be stripped before saving state", savedAfterRemote.isNull("icon"))

            // Unsequenced push after a sequenced update (seq=5) MUST be refused.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to digest,
                "state" to """{"title":"Unsequenced Overwrite","detail":"Bad","icon":null}""",
            )))
            assertEquals("Courier En Route", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Out-of-order delayed push (seq <= 5) is dropped; seq=6 succeeds.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to digest, "seq" to "4",
                "state" to """{"title":"Stale Seq","detail":"Old","icon":null}""",
            )))
            assertEquals("Courier En Route", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to remoteId, "token" to token, "shape" to digest, "seq" to "6",
                "state" to """{"title":"Arriving Now","detail":"Outside","icon":null}""",
            )))
            assertEquals("Arriving Now", posts(remoteId).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Background-thread FCM handoff updates on main thread cleanly (event-based wait, zero Thread.sleep).
            // Unsequenced end after seq=6 must also be refused.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end",
                "id" to remoteId,
                "token" to token,
                "policy" to "immediate",
            )))
            assertFalse("unsequenced end after seq=6 must be refused", posts(remoteId).isEmpty())

            Exact.live = true
            Host.reports.clear()
            val executor = Executors.newSingleThreadExecutor()
            val started = CountDownLatch(1)
            try {
                val endFuture = executor.submit<Boolean> {
                    started.countDown()
                    Activities.handlePush(context, mapOf(
                        "exact_activity" to "end",
                        "id" to remoteId,
                        "token" to token,
                        "seq" to "7",
                        "policy" to "immediate",
                    ))
                }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                // Pump main looper until handoff finishes.
                val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
                while (!endFuture.isDone && System.nanoTime() < deadline) {
                    shadowOf(Looper.getMainLooper()).idle()
                    Thread.yield()
                }
                assertTrue(endFuture.get(5, TimeUnit.SECONDS))
                shadowOf(Looper.getMainLooper()).idle()
                assertTrue(posts(remoteId).isEmpty())
                assertTrue("foreground report emitted after background push settled", Host.reports.any { it.has("activities") })
            } finally {
                executor.shutdownNow()
            }

            // App with zero push-enabled rows returns false for all exact_activity pushes.
            Activities.rows = mapOf("localOnly" to Activities.Row(kind = "localOnly", channel = "trips", title = "title", push = false))
            assertFalse(Activities.handlePush(context, mapOf("exact_activity" to "update", "id" to "x", "token" to token, "state" to """{"title":"A"}""")))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/remote.schema.json").delete()
        }
    }

    @Test fun otaUpgradeKeepsActiveActivityPinnedToStartingGenerationSchemaAndStatelessEndStillWorks() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", push = true),
        )
        Exact.live = true
        val updateDir = File(context.noBackupFilesDir, "exact/demo/update")
        val otaA = File(updateDir, "entries/ota_gen_a/assets")
        val otaB = File(updateDir, "entries/ota_gen_b/assets")
        File(otaA, "plans").mkdirs(); File(otaA, "activities").mkdirs()
        File(otaB, "plans").mkdirs(); File(otaB, "activities").mkdirs()
        File(otaA.parentFile!!, "app.plan").writeBytes(byteArrayOf(1))
        File(otaA.parentFile!!, "exact.json").writeText("{}")
        File(otaB.parentFile!!, "app.plan").writeBytes(byteArrayOf(1))
        File(otaB.parentFile!!, "exact.json").writeText("{}")
        val streamJson = """"stream":{"channel":"production","compatibilityId":"compat-1","seq":1}"""
        val digestA = "1".repeat(64)
        val digestB = "2".repeat(64)
        File(otaA, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digestA"}]""")
        File(otaA, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        File(otaB, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digestB"}]""")
        File(otaB, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"},"gate":{"type":"string"}},"required":["title","detail","gate"],"additionalProperties":false}""",
        )
        File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_gen_a",$streamJson}""")
        Host.assetRootOverride = otaA.path
        AssetRoot.recordActiveRoot(context, otaA.path)

        try {
            // 1. Start activity under Generation A.
            val id = send("startActivity", "remote", JSONObject().put("title", "Gen A Start").put("detail", "Step 1")).getJSONObject("body").getString("id")
            val token = tokenFor(id)

            // 2. Install Generation B (adds required `gate` field); process switches to B AND GC deletes A!
            File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_gen_b","lastGood":"ota_gen_a",$streamJson}""")
            Host.assetRootOverride = otaB.path
            AssetRoot.recordActiveRoot(context, otaB.path)
            otaA.parentFile!!.deleteRecursively()

            // 3. Update carrying A's digest and valid A state (no `gate`) MUST still succeed via pinned schema snapshot even after GC removed A!
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update",
                "id" to id,
                "token" to token,
                "shape" to digestA,
                "state" to """{"title":"Gen A Update","detail":"Step 2"}""",
            )))
            assertEquals("Gen A Update", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // 3b. A record.json without integer codec==2 OR without stream identity selects APK entry zero in cold process (matching Rust store.rs:435).
            Host.assetRootOverride = null
            File(updateDir, "record.json").writeText("""{"selected":"ota_gen_b"}""")
            assertSame(AssetRoot.ResolvedRoot.Apk, AssetRoot.resolveRoot(context, presenterLive = false))
            File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_gen_b"}""")
            assertSame(AssetRoot.ResolvedRoot.Apk, AssetRoot.resolveRoot(context, presenterLive = false))
            File(updateDir, "record.json").writeText("""{"codec":2,"selected":"ota_gen_b",$streamJson}""")
            assertTrue(AssetRoot.resolveRoot(context, presenterLive = false) is AssetRoot.ResolvedRoot.Ota)
            Host.assetRootOverride = otaB.path

            // 4. Update carrying B's digest for the A-pinned notification is refused cleanly.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update",
                "id" to id,
                "token" to token,
                "shape" to digestB,
                "state" to """{"title":"Gen B Mismatch","detail":"X","gate":"G1"}""",
            )))
            assertEquals("Gen A Update", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // 5. Immediate end succeeds even in a cold process when record.json is corrupt and even if state is attached.
            Exact.live = false
            Host.assetRootOverride = null
            File(updateDir, "record.json").writeText("{corrupt")
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end",
                "id" to id,
                "token" to token,
                "policy" to "immediate",
                "state" to """{"title":"Final","detail":"Bye"}""",
            )))
            assertTrue(posts(id).isEmpty())
        } finally {
            File(context.noBackupFilesDir, "exact").deleteRecursively()
        }
    }

    @Test fun privateCountdownRedactsPublicVersionTickerSuppressedAndStrictNullChecksEnforced() {
        Activities.rows = mapOf(
            "priv" to Activities.Row(
                kind = "priv", channel = "trips", title = "title", text = "detail", subText = "sub",
                time = "at", chronometer = "countdown", url = "url", metrics = "metrics",
                visibility = "private", push = true,
            ),
            "pub" to Activities.Row(
                kind = "pub", channel = "trips", title = "title", text = "detail",
                visibility = "public", push = true,
            ),
            "noschema" to Activities.Row(
                kind = "noschema", channel = "trips", title = "title", metrics = "metrics",
            ),
        )
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "f".repeat(64)
        File(root, "plans").mkdirs(); File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"priv","shape":"$digest"},{"kind":"pub","shape":"$digest"}]""")
        File(root, "activities/priv.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"},"sub":{"type":"string"},"at":{"type":"number"},"url":{"type":"string"},"metrics":{"type":"array","items":{"type":"object","properties":{"label":{"type":"string"},"value":{"type":"string"}},"required":["label","value"]}}},"required":["title","detail","sub","at","url","metrics"],"additionalProperties":false}""",
        )
        File(root, "activities/pub.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        try {
            val pickupAt = System.currentTimeMillis() + 300_000L
            // Required non-null metrics list and required non-null subText must reject null locally.
            val badMetrics = send("startActivity", "priv", JSONObject().put("title", "T").put("detail", "D").put("sub", "S").put("at", pickupAt).put("url", "/a").put("metrics", JSONObject.NULL))
            assertEquals(400, badMetrics.getInt("status"))
            val badSub = send("startActivity", "priv", JSONObject().put("title", "T").put("detail", "D").put("sub", JSONObject.NULL).put("at", pickupAt).put("url", "/a").put("metrics", JSONArray()))
            assertEquals(400, badSub.getInt("status"))
            // When schema is unavailable, a mapped option<list> accepts null (matching string/number/bool fields)
            // while still rejecting wrong non-null types.
            val okNoSchemaNullList = send("startActivity", "noschema", JSONObject().put("title", "T").put("metrics", JSONObject.NULL))
            assertEquals(200, okNoSchemaNullList.getInt("status"))
            val badNoSchemaList = send("startActivity", "noschema", JSONObject().put("title", "T").put("metrics", "not-a-list"))
            assertEquals(400, badNoSchemaList.getInt("status"))

            // Private countdown supplies an explicit redacted publicVersion omitting `when` and chronometer flags.
            val privId = send(
                "startActivity", "priv",
                JSONObject().put("title", "Clinic Pickup").put("detail", "Gate B").put("sub", "Med").put("at", pickupAt).put("url", "/orders/9").put("metrics", JSONArray()),
            ).getJSONObject("body").getString("id")
            val privNotif = posts(privId).single { !it.summary() }.notification
            assertEquals(Notification.VISIBILITY_PRIVATE, privNotif.visibility)
            assertNotNull("private countdown must supply a redacted publicVersion", privNotif.publicVersion)
            val pubVer = privNotif.publicVersion!!
            assertFalse("redacted publicVersion must hide when timestamp", pubVer.extras.getBoolean(Notification.EXTRA_SHOW_WHEN, true))
            assertFalse("redacted publicVersion must disable chronometer", pubVer.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER, true))
            assertFalse("redacted publicVersion must disable countdown", pubVer.extras.getBoolean(Notification.EXTRA_CHRONOMETER_COUNT_DOWN, true))
            assertNotEquals("Clinic Pickup", pubVer.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString())
            assertNull(pubVer.extras.getCharSequence(Notification.EXTRA_TEXT))

            val privToken = tokenFor(privId)
            val tapIntentCopy = android.content.Intent(shadowOf(privNotif.contentIntent).savedIntent)
            assertTrue("active notification tap is accepted", Activities.acceptTap(context, android.content.Intent(tapIntentCopy)))

            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to privId, "token" to privToken, "shape" to digest,
                "alert" to "Sensitive OTP 4242",
                "state" to """{"title":"Clinic Pickup","detail":"Updated","sub":"Med","at":$pickupAt,"url":"/orders/9","metrics":[]}""",
            )))
            assertNull("private activity must never expose alert in tickerText", posts(privId).single { !it.summary() }.notification.tickerText)

            val pubId = send("startActivity", "pub", JSONObject().put("title", "Game").put("detail", "1-0")).getJSONObject("body").getString("id")
            val pubToken = tokenFor(pubId)
            assertNull("public activity needs no redacted publicVersion", posts(pubId).single { !it.summary() }.notification.publicVersion)
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to pubId, "token" to pubToken, "shape" to digest,
                "alert" to "Goal!",
                "state" to """{"title":"Game","detail":"2-0"}""",
            )))
            assertEquals("Goal!", posts(pubId).single { !it.summary() }.notification.tickerText?.toString())

            // Instance-less dismiss intent must be ignored (pre-1.0 rule).
            Activities.DismissReceiver().onReceive(context, android.content.Intent("dev.exact.activity.DISMISS").putExtra("dev.exact.activity.id", privId))
            assertEquals("instance-less dismiss must not cancel live activity", 2, posts(privId).size)

            // App-driven sign-out via endActivity("immediate") cancels activities, invalidates prior tap intent, and revokes push token.
            send("endActivity", privId, JSONObject().put("title", "Done").put("detail", "Bye").put("sub", "Med").put("at", pickupAt).put("url", "/orders/9").put("metrics", JSONArray()), "immediate")
            send("endActivity", pubId, JSONObject().put("title", "Done").put("detail", "Bye"), "immediate")
            assertTrue("immediate end cancels activities", posts(privId).isEmpty() && posts(pubId).isEmpty())
            assertFalse("ended activity tap intent must be rejected", Activities.acceptTap(context, android.content.Intent(tapIntentCopy)))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/priv.schema.json").delete()
            File(root, "activities/pub.schema.json").delete()
        }
    }

    @Test fun keptFcmEndWithSeqRevokesTokenAndRefusesSubsequentEndOrUpdate() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", push = true),
        )
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "e".repeat(64)
        File(root, "plans").mkdirs(); File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digest"}]""")
        File(root, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        try {
            val id = send("startActivity", "remote", JSONObject().put("title", "Live").put("detail", "1")).getJSONObject("body").getString("id")
            val token = tokenFor(id)

            // Kept FCM "end" WITH "seq" must revoke token permanently (not restore it from pre-end meta snapshot).
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end",
                "id" to id,
                "token" to token,
                "seq" to "10",
                "policy" to "default",
                "shape" to digest,
                "state" to """{"title":"Ended Once","detail":"Done"}""",
            )))
            assertEquals("Ended Once", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            val storedMeta = JSONObject(context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id, null)!!)
            assertFalse("token must stay revoked after kept end with seq", storedMeta.has("token") && !storedMeta.isNull("token"))

            // A subsequent FCM "end" or "update" with a higher seq and the old token MUST be rejected.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end",
                "id" to id,
                "token" to token,
                "seq" to "11",
                "policy" to "default",
                "shape" to digest,
                "state" to """{"title":"Mutated After End","detail":"Bad"}""",
            )))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end",
                "id" to id,
                "token" to token,
                "seq" to "12",
                "policy" to "immediate",
            )))
            assertEquals("Ended Once", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/remote.schema.json").delete()
        }
    }

    @Test fun staleDismissAndRevokedTokenNeverCorruptRestartedActivityAndSlowCancelNeverReportsNullState() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", push = true),
        )
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "d".repeat(64)
        File(root, "plans").mkdirs(); File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digest"}]""")
        File(root, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        try {
            val id1 = send("startActivity", "remote", JSONObject().put("title", "First Run").put("detail", "A")).getJSONObject("body").getString("id")
            val token1 = tokenFor(id1)
            val child1 = posts(id1).single { !it.summary() }.notification
            val oldDeleteIntent = android.content.Intent(shadowOf(child1.deleteIntent).savedIntent)

            // Slow cancellation: DismissReceiver fires ACTION_DISMISSED while Android still lists the old child.
            Exact.live = true
            Host.reports.clear()
            Activities.DismissReceiver().onReceive(context, oldDeleteIntent)
            // Exhaust settlePush's 40*25ms retry window while the child is still present in NotificationManager.
            shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(2))
            // Even past settlePush's retries, report() must keep the dismissed instance suppressed and never emit "state":"null".
            Activities.resumed()
            val afterSlow = Host.reports.last { it.has("activities") }.getJSONArray("activities")
            assertEquals("dismissed instance stays suppressed until Android removes it", 0, afterSlow.length())
            // Delayed update using Run 1's revoked token is refused.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id1, "token" to token1, "shape" to digest,
                "state" to """{"title":"Revived","detail":"No"}""",
            )))
            assertEquals(0, Host.reports.last { it.has("activities") }.getJSONArray("activities").length())

            // Once Android clears Run 1 and Run 2 reuses the SAME id (`id1`), stale ACTION_DISMISSED (old INSTANCE) & Run 1's token cannot touch Run 2.
            manager.cancelAll()
            Activities.start(context, "remote", JSONObject().put("title", "Second Run").put("detail", "B"), explicitId = id1)
            shadowOf(Looper.getMainLooper()).idle()
            Activities.resumed()
            val token2 = tokenFor(id1)
            assertNotEquals(token1, token2)
            Activities.DismissReceiver().onReceive(context, oldDeleteIntent)
            shadowOf(Looper.getMainLooper()).idle()
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "end", "id" to id1, "token" to token1, "policy" to "immediate",
            )))
            assertEquals(2, posts(id1).size)
            assertEquals("Second Run", posts(id1).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/remote.schema.json").delete()
        }
    }

    @Test fun keptEndedTapRemainsAcceptedUntilDismissedAndInFlightSeqAndSanitizationEnforced() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(
                kind = "remote", channel = "trips", title = "title", text = "detail",
                url = "url", largeIcon = "icon", push = true,
            ),
        )
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "e".repeat(64)
        File(root, "plans").mkdirs(); File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digest"}]""")
        // Strict enum on icon (non-nullable and "" not allowed) verifies post-sanitization schema re-check.
        File(root, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"},"url":{"type":"string"},"icon":{"type":"string","enum":["assets/a.png","app:/data/secret.png"]}},"required":["title","detail","url","icon"],"additionalProperties":false}""",
        )
        try {
            val id = send(
                "startActivity",
                "remote",
                JSONObject().put("title", "On The Way").put("detail", "5 min").put("url", "/orders/1").put("icon", "assets/a.png"),
            ).getJSONObject("body").getString("id")
            val token = tokenFor(id)

            // Remote app:/ icon whose sanitized "" violates the strict enum schema MUST be rejected.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "3",
                "state" to """{"title":"Bad Enum","detail":"X","url":"/orders/1","icon":"app:/data/secret.png"}""",
            )))
            assertEquals("On The Way", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // In-flight sequencing race: send seq=6, then BEFORE idling/settling, send stale seq=5 and unsequenced.
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "6",
                "state" to """{"title":"Seq Six","detail":"New","url":"/orders/1","icon":"assets/a.png"}""",
            )))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "5",
                "state" to """{"title":"Stale Five","detail":"Old","url":"/orders/1","icon":"assets/a.png"}""",
            )))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest,
                "state" to """{"title":"Unsequenced","detail":"Old","url":"/orders/1","icon":"assets/a.png"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("Seq Six", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Kept end ("default" 4h policy) uses a distinct PendingIntent identifier so a dropped kept-end
            // never mutates the live ongoing notification's PendingIntent, and pre-end live taps are rejected once ended.
            val liveTapBeforeEnd = android.content.Intent(shadowOf(posts(id).single { !it.summary() }.notification.contentIntent).savedIntent)
            send(
                "endActivity",
                id,
                JSONObject().put("title", "Delivered").put("detail", "At door").put("url", "/orders/1").put("icon", "assets/a.png"),
                "default",
            )
            val endedTap = android.content.Intent(shadowOf(posts(id).single { !it.summary() }.notification.contentIntent).savedIntent)
            assertNotEquals(
                "kept-end tap must have distinct identifier from live tap so FLAG_UPDATE_CURRENT cannot mutate live tap",
                liveTapBeforeEnd.identifier,
                endedTap.identifier,
            )
            assertEquals("live tap intent must remain un-mutated (ENDED=0)", 0L, liveTapBeforeEnd.getLongExtra("dev.exact.activity.ended", 0L))
            assertTrue("kept-ended notification tap must remain accepted before endedUntil", Activities.acceptTap(context, android.content.Intent(endedTap)))
            assertFalse("stale pre-end live tap must be rejected once kept-end is shown", Activities.acceptTap(context, android.content.Intent(liveTapBeforeEnd)))

            // Expired kept-ended tap intent (e.g. process crashed before settle wrote meta) MUST be rejected via intent extra.
            val expiredEndedTap = android.content.Intent(endedTap).putExtra("dev.exact.activity.ended", System.currentTimeMillis() - 1_000L)
            assertFalse("expired kept-ended intent extra must be rejected even if meta had not settled", Activities.acceptTap(context, expiredEndedTap))

            // Once Android removes the child from the shade (e.g. timeout), even an old tap lacking ENDED is rejected.
            val endedDelete = android.content.Intent(shadowOf(posts(id).single { !it.summary() }.notification.deleteIntent).savedIntent)
            manager.cancel(id, 0x61637476)
            assertFalse("tap for removed shade notification must be rejected", Activities.acceptTap(context, android.content.Intent(endedTap)))
            assertFalse("stale live tap after removal must be rejected", Activities.acceptTap(context, android.content.Intent(liveTapBeforeEnd)))

            // Persisted dismissed instance survives resetForTests() even if meta is still present (simulating process restart).
            val id2 = send(
                "startActivity",
                "remote",
                JSONObject().put("title", "Account B").put("detail", "Live").put("url", "/orders/2").put("icon", "assets/a.png"),
            ).getJSONObject("body").getString("id")
            val tap2 = android.content.Intent(shadowOf(posts(id2).single { !it.summary() }.notification.contentIntent).savedIntent)
            val savedMeta2 = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).getString(id2, null)!!
            val del2 = android.content.Intent(shadowOf(posts(id2).single { !it.summary() }.notification.deleteIntent).savedIntent)
            Activities.DismissReceiver().onReceive(context, del2)
            // Restore meta2 to prove rejection comes from persisted _dismissed_instances, not solely missing meta.
            context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE).edit().putString(id2, savedMeta2).commit()
            Activities.resetForTests()
            assertFalse("dismissed instance must stay rejected after process restart", Activities.acceptTap(context, android.content.Intent(tap2)))
            assertNotNull(endedDelete)

            // Cold AssetRoot.resolveRoot with unset KEY_APP_ID and hyphenated exact/<app-id>/update/record.json (codec=2 + stream)
            // fails closed EVEN when exact/<packageName> already exists without an active OTA!
            val exactDir = File(context.noBackupFilesDir, "exact")
            val pkgDir = File(exactDir, context.packageName).apply { mkdirs() }
            val hyphenRecord = File(exactDir, "my-hyphen-app/update/record.json").apply { parentFile!!.mkdirs() }
            try {
                context.getSharedPreferences("exact.asset_root", Context.MODE_PRIVATE).edit().clear().commit()
                hyphenRecord.writeText("""{"codec":2,"selected":"${"a".repeat(64)}","lastGood":null,"stream":{"channel":"production","compatibilityId":"compat-1","seq":1}}""")
                assertEquals(AssetRoot.ResolvedRoot.Unknown, AssetRoot.resolveRoot(context, presenterLive = false))
            } finally {
                pkgDir.deleteRecursively()
                File(exactDir, "my-hyphen-app").deleteRecursively()
            }
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/remote.schema.json").delete()
        }
    }

    @Test fun crashReconcilesDisplayedFcmPostOrphanInstanceCleanedAndActiveTombstoneSurvivesEviction() {
        Activities.rows = mapOf(
            "remote" to Activities.Row(
                kind = "remote", channel = "trips", title = "title", text = "detail", push = true,
            ),
        )
        AssetRoot.prepare(context)
        val root = AssetRoot.of(context)
        val digest = "c".repeat(64)
        File(root, "plans").mkdirs(); File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"remote","shape":"$digest"}]""")
        File(root, "activities/remote.schema.json").writeText(
            """{"type":"object","properties":{"title":{"type":"string"},"detail":{"type":"string"}},"required":["title","detail"],"additionalProperties":false}""",
        )
        try {
            // 1. Process death after Android accepts FCM seq=7 (before settlePush commits):
            //    reconcileDisplayedPost promotes state 7 and seq=7 on restart and rejects delayed seq=6!
            val id = send("startActivity", "remote", JSONObject().put("title", "Seq 5").put("detail", "Init")).getJSONObject("body").getString("id")
            val token = tokenFor(id)
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "5",
                "state" to """{"title":"Seq 5","detail":"Committed"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()

            // Post seq=7 via handlePush, then simulate process death BEFORE settlePush commits states/meta.seq:
            // revert committed state & meta.seq back to 5 while leaving Android's shade showing seq=7's POST mark
            // and meta.pendingPosts holding seq=7's candidate!
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "7",
                "state" to """{"title":"Seq 7","detail":"Accepted"}""",
            )))
            val shadeMark7 = posts(id).single { !it.summary() }.notification.extras.getLong("dev.exact.activity.post")
            val statesPrefs = context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE)
            val metaPrefs = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE)
            val preRestartMeta = JSONObject(metaPrefs.getString(id, null)!!)
            // Put seq=7 into pendingPosts and roll committed state/seq back to 5 as if killed right after notify().
            preRestartMeta.put("seq", 5L)
            preRestartMeta.put(
                "pendingPosts",
                JSONArray().put(
                    JSONObject()
                        .put("mark", shadeMark7)
                        .put("state", """{"title":"Seq 7","detail":"Accepted"}""")
                        .put("seq", 7L),
                ),
            )
            metaPrefs.edit().putString(id, preRestartMeta.toString()).commit()
            statesPrefs.edit().putString(id, """{"title":"Seq 5","detail":"Committed"}""").commit()
            Activities.resetForTests()
            Activities.rows = mapOf(
                "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", push = true),
            )

            // Delayed seq=6 arrives after restart: must reconcile seq=7 from shade mark and REJECT seq=6!
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to token, "shape" to digest, "seq" to "6",
                "state" to """{"title":"Delayed 6","detail":"Stale"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("Seq 7", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            Host.reports.clear()
            Activities.resumed()
            val reported7 = Host.reports.last { it.has("activities") }.getJSONArray("activities").getJSONObject(0)
            assertEquals("""{"title":"Seq 7","detail":"Accepted"}""", reported7.getString("state"))

            // 2. Orphaned notification lacking INSTANCE UUID is cancelled and excluded on report() (pre-1.0 rule).
            val orphanId = "orphan-no-instance"
            val orphanNotif = Notification.Builder(context, "trips")
                .setSmallIcon(android.R.drawable.ic_dialog_info)
                .setContentTitle("Legacy")
                .setExtras(android.os.Bundle().apply {
                    putString("dev.exact.activity.kind", "remote")
                    putLong("dev.exact.activity.started", System.currentTimeMillis())
                })
                .build()
            manager.notify(orphanId, 0x61637476, orphanNotif)
            statesPrefs.edit().putString(orphanId, """{"title":"Legacy","detail":"Old"}""").commit()
            Host.reports.clear()
            Activities.resumed()
            assertTrue("instance-less orphan must be cancelled during report()", posts(orphanId).isEmpty())
            val listedIds = Host.reports.last { it.has("activities") }.getJSONArray("activities").let { arr ->
                (0 until arr.length()).map { arr.getJSONObject(it).getString("id") }
            }
            assertFalse("instance-less orphan must not be enumerated", orphanId in listedIds)

            // 3. Kept-end whose ended timestamp has already elapsed (ended <= now) must cancel BOTH child and ongoing summary in report().
            val id3 = send("startActivity", "remote", JSONObject().put("title", "Short").put("detail", "Live")).getJSONObject("body").getString("id")
            val endAt = System.currentTimeMillis() + 5_000L
            send("endActivity", id3, JSONObject().put("title", "Ended").put("detail", "Done"), endAt)
            assertEquals(2, posts(id3).size)
            val child = posts(id3).single { !it.summary() }.notification
            child.extras.putLong("dev.exact.activity.ended", System.currentTimeMillis() - 1_000L)
            val sum = posts(id3).single { it.summary() }.notification
            sum.flags = sum.flags or Notification.FLAG_ONGOING_EVENT
            Host.reports.clear()
            Activities.resumed()
            assertTrue("expired kept-end and its ongoing summary must both be cancelled on report()", posts(id3).isEmpty())

            // 4. Tombstone eviction past 64 entries must NEVER evict an entry whose child is still present in activeNotifications.
            val id4 = send("startActivity", "remote", JSONObject().put("title", "Pinned").put("detail", "Wait")).getJSONObject("body").getString("id")
            val inst4 = posts(id4).single { !it.summary() }.notification.extras.getString("dev.exact.activity.instance")!!
            // Seed 70 dummy dismissed tombstones AFTER id4:inst4 while id4 stays active in NotificationManager.
            val dummyArr = JSONArray().put("$id4:$inst4")
            for (k in 0 until 70) dummyArr.put("old-$k:inst-$k")
            metaPrefs.edit().putString("_dismissed_instances", dummyArr.toString()).commit()
            // Trigger markDismissed for another inactive id to invoke writeDismissedSet eviction.
            val markMethod = Activities::class.java.getDeclaredMethod("markDismissed", Context::class.java, String::class.java, String::class.java).apply { isAccessible = true }
            markMethod.invoke(Activities, context, "extra-dismiss", "extra-inst")
            val persistedAfter = metaPrefs.getString("_dismissed_instances", "")!!
            assertTrue("active dismissed notification tombstone must survive 65+ tombstone eviction", persistedAfter.contains("$id4:$inst4"))

            // 5. Local updateActivity after process death (without prior resumed()) must reconcile shade-displayed
            // PendingPost.seq=7 so a delayed FCM seq=6 push is still rejected.
            val id5 = send("startActivity", "remote", JSONObject().put("title", "Init 5").put("detail", "Start")).getJSONObject("body").getString("id")
            val token5 = Host.reports.last { it.has("activities") }.getJSONArray("activities")
                .let { arr -> (0 until arr.length()).map { arr.getJSONObject(it) }.first { it.getString("id") == id5 }.getString("token") }
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id5, "token" to token5, "shape" to digest, "seq" to "7",
                "state" to """{"title":"Push 7","detail":"Accepted"}""",
            )))
            val shadeMark5 = posts(id5).single { !it.summary() }.notification.extras.getLong("dev.exact.activity.post")
            val preCrash5 = JSONObject(metaPrefs.getString(id5, null)!!)
            preCrash5.put("seq", 5L)
            preCrash5.put(
                "pendingPosts",
                JSONArray().put(
                    JSONObject().put("mark", shadeMark5).put("state", """{"title":"Push 7","detail":"Accepted"}""").put("seq", 7L),
                ),
            )
            metaPrefs.edit().putString(id5, preCrash5.toString()).commit()
            statesPrefs.edit().putString(id5, """{"title":"Push 5","detail":"Old"}""").commit()
            Activities.resetForTests()
            Activities.rows = mapOf(
                "remote" to Activities.Row(kind = "remote", channel = "trips", title = "title", text = "detail", push = true),
            )
            // Directly invoke local updateActivity BEFORE any resumed() call.
            val localReply = send("updateActivity", id5, JSONObject().put("title", "Local 8").put("detail", "Fresh"))
            assertEquals(200, localReply.getInt("status"))
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id5, "token" to token5, "shape" to digest, "seq" to "6",
                "state" to """{"title":"Delayed 6","detail":"Stale"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals(
                "local update after crash must preserve reconciled seq=7 watermark against delayed seq=6",
                "Local 8",
                posts(id5).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE),
            )

            // 6. Immediate endActivity succeeds even if the current schema changed to reject the passed state.
            File(root, "activities/remote.schema.json").writeText(
                """{"type":"object","required":["title","detail","newRequired"],"additionalProperties":false,
                    "properties":{"title":{"type":"string"},"detail":{"type":"string"},"newRequired":{"type":"number"}}}""",
            )
            val immEnd = send("endActivity", id5, JSONObject().put("title", "Local 8").put("detail", "Fresh"), "immediate")
            assertEquals("immediate endActivity must not be blocked by schema drift", 200, immEnd.getInt("status"))
            assertTrue("immediate endActivity cancels notification", posts(id5).isEmpty())

            // 7. Pinned push schema over 256 KiB is refused on startActivity.
            val hugePad = "x".repeat(260 * 1024)
            File(root, "activities/remote.schema.json").writeText(
                """{"type":"object","description":"$hugePad","required":["title","detail"],
                    "properties":{"title":{"type":"string"},"detail":{"type":"string"}}}""",
            )
            val hugeReply = send("startActivity", "remote", JSONObject().put("title", "Big").put("detail", "Schema"))
            assertEquals("push activity schema >256 KiB must be refused", 400, hugeReply.getInt("status"))
            assertTrue(hugeReply.getString("error").contains("256 KiB"))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/remote.schema.json").delete()
        }
    }

    @Test
    fun round6_stateless_orphan_cancelled_stale_tap_mark_rejected_and_post_crash_pending_survives() {
        Activities.rows = mapOf(
            "nav" to Activities.Row(kind = "nav", channel = "trips", title = "title", text = "detail", url = "url", push = true),
        )
        val statesPrefs = context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE)
        val metaPrefs = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE)

        // 1. Orphan child with valid UUID INSTANCE but missing saved state is cancelled by report().
        val orphanId = "orphan-no-state"
        val orphanInst = java.util.UUID.randomUUID().toString()
        val orphanNotif = Notification.Builder(context, "trips")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("Ghost")
            .setOngoing(true)
            .setExtras(android.os.Bundle().apply {
                putString("dev.exact.activity.kind", "nav")
                putString("dev.exact.activity.instance", orphanInst)
                putLong("dev.exact.activity.started", System.currentTimeMillis())
            })
            .build()
        manager.notify(orphanId, 0x61637476, orphanNotif)
        Host.reports.clear()
        Activities.resumed()
        assertTrue("stateless orphan child must be cancelled by report()", posts(orphanId).isEmpty())

        // 2. Stale tap intent from an earlier POST mark is rejected after an update changes the URL/mark.
        val id = send(
            "startActivity",
            "nav",
            JSONObject().put("title", "Stop 1").put("detail", "Old").put("url", "/old-route"),
        ).getJSONObject("body").getString("id")
        val firstChild = posts(id).single { !it.summary() }.notification
        val firstTapIntent = android.content.Intent(shadowOf(firstChild.contentIntent).savedIntent)
        val firstInst = firstChild.extras.getString("dev.exact.activity.instance")!!
        val summaryTapIntent = android.content.Intent()
            .putExtra("dev.exact.activity.id", id)
            .putExtra("dev.exact.activity.instance", firstInst)
        assertEquals(200, send(
            "updateActivity",
            id,
            JSONObject().put("title", "Stop 2").put("detail", "New").put("url", "/new-route"),
        ).getInt("status"))
        val secondChild = posts(id).single { !it.summary() }.notification
        val secondTapIntent = android.content.Intent(shadowOf(secondChild.contentIntent).savedIntent)
        assertFalse("stale tap intent from superseded post mark must be rejected", Activities.acceptTap(context, android.content.Intent(firstTapIntent)))
        assertTrue("current post tap intent must be accepted", Activities.acceptTap(context, android.content.Intent(secondTapIntent)))
        assertTrue("group summary tap intent (no post mark) remains accepted across child updates", Activities.acceptTap(context, android.content.Intent(summaryTapIntent)))

        // 3. Post-crash queued PendingPost within 60s TTL survives first report() and reconciles once shade delivers it.
        val currentMark = secondChild.extras.getLong("dev.exact.activity.post")
        val queuedMark = currentMark + 99_999L
        val metaObj = JSONObject(metaPrefs.getString(id, null)!!)
        metaObj.put(
            "pendingPosts",
            JSONArray().put(
                JSONObject()
                    .put("mark", queuedMark)
                    .put("state", """{"title":"Stop 3","detail":"Queued","url":"/third"}""")
                    .put("seq", 9L)
                    .put("at", System.currentTimeMillis()),
            ),
        )
        metaPrefs.edit().putString(id, metaObj.toString()).commit()
        Activities.resetForTests()
        Activities.rows = mapOf(
            "nav" to Activities.Row(kind = "nav", channel = "trips", title = "title", text = "detail", url = "url", push = true),
        )
        // First post-crash report() still sees currentMark in shade; queuedMark must NOT be discarded yet.
        Activities.resumed()
        val afterFirstReport = JSONObject(metaPrefs.getString(id, null)!!)
        assertEquals(1, afterFirstReport.optJSONArray("pendingPosts")?.length() ?: 0)
        // Now Android delivers queuedMark to the shade -> next report() reconciles Stop 3 & seq=9!
        secondChild.extras.putLong("dev.exact.activity.post", queuedMark)
        Host.reports.clear()
        Activities.resumed()
        val reconciled = Host.reports.last { it.has("activities") }.getJSONArray("activities").getJSONObject(0)
        assertEquals("""{"title":"Stop 3","detail":"Queued","url":"/third"}""", reconciled.getString("state"))
        assertEquals(9L, JSONObject(metaPrefs.getString(id, null)!!).getLong("seq"))
        assertNotNull(statesPrefs.getString(id, null))

        // 4. Null storedShape with missing pinned root must NOT fall back to current generation for state-bearing pushes.
        val root = File(context.filesDir, "app").apply { mkdirs() }
        try {
            File(root, "plans").mkdirs()
            File(root, "activities").mkdirs()
            File(root, "plans/activities.json").writeText("""[{"kind":"nav","shape":"sha-cur"}]""")
            File(root, "activities/nav.schema.json").writeText(
                """{"type":"object","required":["title","detail","url"],"additionalProperties":false,
                    "properties":{"title":{"type":"string"},"detail":{"type":"string"},"url":{"type":"string"}}}""",
            )
            val m = JSONObject(metaPrefs.getString(id, null)!!)
            val tok = m.getString("token")
            m.remove("shape")
            m.put("root", "/nonexistent/gc-ota")
            metaPrefs.edit().putString(id, m.toString()).commit()
            secondChild.extras.remove("dev.exact.activity.shape")
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to tok, "seq" to "10",
                "state" to """{"title":"Drifted","detail":"Bad","url":"/bad"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("Stop 2", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/nav.schema.json").delete()
        }
    }

    @Test fun postCrashSeqAndKeptEndProtectionStartGracePendingBurstCapAndMalformedOrphans() {
        val metaPrefs = context.getSharedPreferences("exact.activities.meta", Context.MODE_PRIVATE)
        val statesPrefs = context.getSharedPreferences("exact.activities", Context.MODE_PRIVATE)
        val root = File(context.filesDir, "app").apply { mkdirs() }
        File(root, "plans").mkdirs()
        File(root, "activities").mkdirs()
        File(root, "plans/activities.json").writeText("""[{"kind":"nav","shape":"sha-r7"}]""")
        File(root, "activities/nav.schema.json").writeText(
            """{"type":"object","required":["title","detail","url"],"additionalProperties":false,
                "properties":{"title":{"type":"string"},"detail":{"type":"string"},"url":{"type":"string"}}}""",
        )
        try {
            Activities.rows = mapOf(
                "nav" to Activities.Row(kind = "nav", channel = "trips", title = "title", text = "detail", url = "url", push = true),
            )
            // 1. Stale push seq=6 is rejected after process death while seq=7 is queued in pendingPosts;
            //    a queued kept-end in pendingPosts also blocks both push and local updates.
            val id = send(
                "startActivity",
                "nav",
                JSONObject().put("title", "S5").put("detail", "Live").put("url", "/s5"),
            ).getJSONObject("body").getString("id")
            val child = posts(id).single { !it.summary() }.notification
            val tok = JSONObject(metaPrefs.getString(id, null)!!).getString("token")
            val m1 = JSONObject(metaPrefs.getString(id, null)!!)
            val curMark = child.extras.getLong("dev.exact.activity.post")
            m1.put("seq", 5L)
            m1.put(
                "pendingPosts",
                JSONArray().put(
                    JSONObject()
                        .put("mark", curMark + 50_000L)
                        .put("state", """{"title":"S7","detail":"Queued","url":"/s7"}""")
                        .put("seq", 7L)
                        .put("at", System.currentTimeMillis()),
                ),
            )
            metaPrefs.edit().putString(id, m1.toString()).commit()
            Activities.resetForTests()
            Activities.rows = mapOf(
                "nav" to Activities.Row(kind = "nav", channel = "trips", title = "title", text = "detail", url = "url", push = true),
            )
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to tok, "seq" to "6",
                "state" to """{"title":"S6","detail":"Stale","url":"/s6"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("S5", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // Queued kept-end in pendingPosts blocks both push update (even seq=8) and local update.
            val mEnd = JSONObject(metaPrefs.getString(id, null)!!)
            mEnd.put(
                "pendingPosts",
                JSONArray().put(
                    JSONObject()
                        .put("mark", curMark + 60_000L)
                        .put("state", """{"title":"Ended","detail":"Done","url":"/end"}""")
                        .put("seq", 7L)
                        .put("ended", true)
                        .put("endedUntil", System.currentTimeMillis() + 600_000L)
                        .put("at", System.currentTimeMillis()),
                ),
            )
            metaPrefs.edit().putString(id, mEnd.toString()).commit()
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to tok, "seq" to "8",
                "state" to """{"title":"S8","detail":"AfterEnd","url":"/s8"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("S5", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))
            assertEquals(400, send("updateActivity", id, JSONObject().put("title", "Local").put("detail", "No").put("url", "/no")).getInt("status"))

            // 2. Burst past MAX_PENDING_POSTS (32) refuses cleanly without evicting the first candidate.
            val mBurst = JSONObject(metaPrefs.getString(id, null)!!)
            val fullArr = JSONArray()
            val nowMs = System.currentTimeMillis()
            for (i in 1..32) {
                fullArr.put(
                    JSONObject()
                        .put("mark", curMark + 100_000L + i)
                        .put("state", """{"title":"B$i","detail":"D","url":"/b$i"}""")
                        .put("at", nowMs),
                )
            }
            mBurst.put("pendingPosts", fullArr)
            metaPrefs.edit().putString(id, mBurst.toString()).commit()
            assertEquals(400, send("updateActivity", id, JSONObject().put("title", "Overflow").put("detail", "No").put("url", "/ov")).getInt("status"))
            val afterOverflow = JSONObject(metaPrefs.getString(id, null)!!).getJSONArray("pendingPosts")
            assertEquals(32, afterOverflow.length())
            assertEquals(curMark + 100_001L, afterOverflow.getJSONObject(0).getLong("mark"))

            // 3. Newly started activity survives a post-crash report() before Android exposes the child in
            //    activeNotifications, is enumerated so sign-out can find it, and honors immediate endActivity().
            val graceId = "crash-start-grace"
            val graceInst = java.util.UUID.randomUUID().toString()
            statesPrefs.edit().putString(graceId, """{"title":"Fresh","detail":"Boot","url":"/fresh"}""").commit()
            metaPrefs.edit().putString(
                graceId,
                JSONObject()
                    .put("instance", graceInst)
                    .put("kind", "nav")
                    .put("token", "tok-grace")
                    .put("startedAt", System.currentTimeMillis())
                    .toString(),
            ).commit()
            Host.reports.clear()
            Activities.resumed()
            assertNotNull("start state must survive pre-shade post-crash report()", statesPrefs.getString(graceId, null))
            assertNotNull("start meta must survive pre-shade post-crash report()", metaPrefs.getString(graceId, null))
            val graceList = Host.reports.last { it.has("activities") }.getJSONArray("activities")
            val graceFound = (0 until graceList.length()).any { graceList.getJSONObject(it).getString("id") == graceId }
            assertTrue("crash-retained start during grace must be enumerated for sign-out", graceFound)
            assertEquals(
                "immediate endActivity must succeed during crash-start grace",
                200,
                send("endActivity", graceId, JSONObject().put("title", "Fresh").put("detail", "Gone").put("url", "/fresh"), "immediate").getInt("status"),
            )
            assertNull("immediate end during grace must remove state", statesPrefs.getString(graceId, null))
            assertNull("immediate end during grace must remove meta", metaPrefs.getString(graceId, null))

            // 4. Child missing KIND extra is cancelled as an orphan; abbreviated UUID matching child+meta is still rejected.
            val noKindId = "orphan-no-kind"
            val noKindInst = java.util.UUID.randomUUID().toString()
            manager.notify(
                noKindId,
                0x61637476,
                Notification.Builder(context, "trips")
                    .setSmallIcon(android.R.drawable.ic_dialog_info)
                    .setOngoing(true)
                    .addExtras(android.os.Bundle().apply { putString("dev.exact.activity.instance", noKindInst) })
                    .build(),
            )
            Activities.resumed()
            assertTrue("child missing KIND extra must be cancelled as orphan", posts(noKindId).isEmpty())
            val abbrevId = "abbrev-uuid-check"
            val abbrevInst = "1-1-1-1-1"
            statesPrefs.edit().putString(abbrevId, """{"title":"Abbr","detail":"D","url":"/a"}""").commit()
            metaPrefs.edit().putString(abbrevId, JSONObject().put("instance", abbrevInst).toString()).commit()
            manager.notify(
                abbrevId,
                0x61637476,
                Notification.Builder(context, "trips")
                    .setSmallIcon(android.R.drawable.ic_dialog_info)
                    .setOngoing(true)
                    .addExtras(android.os.Bundle().apply {
                        putString("dev.exact.activity.kind", "nav")
                        putString("dev.exact.activity.instance", abbrevInst)
                    })
                    .build(),
            )
            val abbrevTap = android.content.Intent()
                .putExtra("dev.exact.activity.id", abbrevId)
                .putExtra("dev.exact.activity.instance", abbrevInst)
            assertFalse("abbreviated UUID matching child and meta must still be rejected", Activities.acceptTap(context, abbrevTap))
            Activities.resumed()
            assertTrue("child with abbreviated UUID must be cleaned up by report()", posts(abbrevId).isEmpty())

            // 5. Missing start-time shape digest refuses APK-root push even when plans/activities.json exists now.
            val mApk = JSONObject(metaPrefs.getString(id, null)!!)
            mApk.remove("shape")
            mApk.put("root", "apk")
            mApk.put("pendingPosts", JSONArray())
            metaPrefs.edit().putString(id, mApk.toString()).commit()
            child.extras.remove("dev.exact.activity.shape")
            assertTrue(Activities.handlePush(context, mapOf(
                "exact_activity" to "update", "id" to id, "token" to tok, "seq" to "99",
                "state" to """{"title":"DriftedApk","detail":"Bad","url":"/bad"}""",
            )))
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("S5", posts(id).single { !it.summary() }.notification.extras.getString(Notification.EXTRA_TITLE))

            // 6. Immediate end succeeds even after an APK upgrade removes the activity's kind mapping from rows.
            Activities.rows = emptyMap()
            assertEquals(
                "immediate end must cancel a visible activity whose kind mapping was removed",
                200,
                send("endActivity", id, JSONObject(), "immediate").getInt("status"),
            )
            assertTrue("removed-kind activity must be cancelled on immediate end", posts(id).isEmpty())
            assertNull(metaPrefs.getString(id, null))

            // 7. Unrelated tagged notification sharing the numeric ID without Exact ownership metadata is not cancelled.
            manager.notify(
                "unrelated-tag",
                0x61637476,
                Notification.Builder(context, "trips").setSmallIcon(android.R.drawable.ic_dialog_info).build(),
            )
            Activities.request("""{"enumerate":true}""")
            assertEquals(1, posts("unrelated-tag").size)
        } finally {
            File(root, "plans/activities.json").delete()
            File(root, "activities/nav.schema.json").delete()
        }
    }
}
