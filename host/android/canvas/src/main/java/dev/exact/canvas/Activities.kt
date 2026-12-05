package dev.exact.canvas

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The app's live activities on Android (LLP 1126 D13): each one an ongoing notification that asks to be promoted to a
 * Live Update ([Live Updates](https://developer.android.com/develop/ui/views/notifications/live-update)). What a
 * notification shows is the activity's `android` mapping in `app.json`, which the bake checked and the build wrote as
 * `res/raw/exact_activities.json` (`reach.androidActivities`): title, text, subText, Android 16 `ProgressStyle`
 * (progress, indeterminate, segments, points, tracker/start/end icons, styledByProgress), Android 17 `MetricStyle`
 * (with formatted fallback pre-37), status-bar chip, countdown/elapsed chronometer, deep-link tap URL, up to 3
 * interactive actions, category, lock-screen visibility, small/large icons, immediate dismissal tracking, and optional
 * direct FCM push handling (`push: true`).
 *
 * The host's sends come as requests (kind 24, [Requests]) on the main thread, `{"ticket", "command", "args"}` as the
 * runner wrote them, or `{"enumerate": true}`. Each send is answered by its ticket, `{"ticket", "status", "body": {"id"}}`
 * or `{"ticket", "status": 400, "error"}`, and then the activities the shade shows are listed, as Apple's arm answers
 * and lists (`host/apple/activityarm/ActivityArm.swift`).
 *
 * The activity's id is its notification's tag, so the list is read again from
 * [NotificationManager.getActiveNotifications] after the process is made again, and an activity the person dismissed
 * is gone from it: a later send to it is refused, so it is never posted again. Its kind rides in the notification's
 * extras; its state, which may hold fields the mapping does not show, is kept in the app's private preferences, since
 * a notification listener reads every extra.
 *
 * Each activity is an app group of its own, keyed by its id, with a summary, so the system does not bundle several
 * activities into one notification whose collapsed rows drop their progress and time: AOSP bundles an app's
 * notifications outside an app group once two are shown, and from Android 16 a group without its summary as well.
 * AOSP's shade shows a group of one child as that child and dismisses the summary with a dismissed child; a Live
 * Update may be a group child, though never a summary (LLP 1126 D13).
 *
 * `notify` and `cancel` reach the shade a few main-thread turns later. A send is answered once the shade shows what it
 * did, and until then the send's own post is the activity's, so a send that follows at once neither misses a start
 * nor revives an end. Direct FCM pushes (`handlePush`) hand off to the main thread so all `pending` and shade
 * transitions stay serialized on one thread and settle cleanly.
 */
object Activities {
    private const val TAG = "ExactActivities"
    /** Every activity's notification id; its tag tells them apart. */
    private const val ID = 0x61637476
    /** Every activity's group summary's id, tagged as its activity is. */
    private const val SUMMARY = ID + 1
    private const val KIND = "dev.exact.activity.kind"
    private const val SHAPE = "dev.exact.activity.shape"
    private const val ENDED = "dev.exact.activity.ended"
    private const val STALE = "dev.exact.activity.stale"
    /** When the activity started, which orders the list as ActivityKit's is: an update moves a notification's post time. */
    private const val STARTED = "dev.exact.activity.started"
    /** Each post's own mark, by which [settle] knows the shade shows it. */
    private const val POST = "dev.exact.activity.post"
    /** The preferences that keep each activity's state by id. */
    private const val STATES = "exact.activities"
    /** Private per-activity metadata (capability push token, pinned generation root, shape digest, sequence). */
    private const val META = "exact.activities.meta"
    /** Private notification group prefix so ending a live activity never cancels unrelated app notifications. */
    private const val GROUP_PREFIX = "dev.exact.activity:"
    private const val ROOT_APK = "apk"
    /** How often, and how many times, [settle] reads the shade again. */
    private const val SHOWN_MS = 25L
    private const val SHOWN_TRIES = 40
    /** How long an activity ended with the `default` policy stays, as iOS keeps one on the Lock Screen. */
    private const val KEPT_MS = 4 * 60 * 60 * 1000L
    /** Maximum UTF-8 byte length of a pushed activity state JSON payload (matches bake's 4 KB envelope cap). */
    private const val MAX_PUSH_STATE_BYTES = 4096
    private const val PUSH_HANDOFF_SECONDS = 8L

    private const val ACTION_DISMISSED = "dev.exact.activity.DISMISSED"
    private const val ACTION_DISMISS = "dev.exact.activity.DISMISS"
    private const val EXTRA_ID = "dev.exact.activity.id"
    /** Unique per-start token guarding against stale dismiss broadcasts and stale taps. */
    private const val INSTANCE = "dev.exact.activity.instance"
    private const val META_DISMISSED = "_dismissed_instances"
    private const val MAX_PERSISTED_DISMISSED = 64
    private const val MAX_PENDING_POSTS = 32
    private const val PENDING_POST_TTL_MS = 60_000L
    private const val PENDING_RECONCILE_MS = 1_000L
    private const val MAX_PINNED_SCHEMA_BYTES = 256 * 1024
    private const val PUSH_HANDOFF_GRACE_SECONDS = 2L

    @Volatile var application: Context? = null
    private val main by lazy { Handler(Looper.getMainLooper()) }

    /** A send's post, or its cancel when [extras] is null, that the shade may not show yet. Main thread only. */
    private class Pending(
        val mark: Long,
        val extras: Bundle?,
        val stateJson: String? = null,
        val commitMeta: ActivityStyles.ActivityMeta? = null,
        val summaryUpdate: (() -> Unit)? = null,
    )
    private val pending = HashMap<String, Pending>()
    private var lastMark = 0L

    private fun nextMark(): Long {
        val next = maxOf(System.nanoTime(), lastMark + 1L)
        lastMark = next
        return next
    }

    /** Tracked `(postMark, PendingIntent)` entries per activity id so superseded posts and cancel/dismiss revoke them. */
    private val tapIntents = HashMap<String, MutableList<Pair<Long, PendingIntent>>>()

    private val random = SecureRandom()

    internal var sdkIntOverride: Int? = null
    internal var nativeStyles: ActivityStyles.NativeStyles = ActivityStyles.PlatformNativeStyles

    private fun sdkInt(): Int = sdkIntOverride ?: Build.VERSION.SDK_INT

    internal fun resetForTests() {
        pending.clear()
        lastMark = 0L
        tapIntents.clear()
        iconCache.clear()
        shapeCacheStamp = null
        shapeCache = emptyMap()
        schemaCache.clear()
        ActivityStyles.resetCaches()
        rows = null
        sdkIntOverride = null
        nativeStyles = ActivityStyles.PlatformNativeStyles
    }

    /** Lists again when the next stale date or kept end passes. */
    private val deadline = Runnable { application?.let { report(it) } }

    /** Bounded main-thread cache for static manifest `assets/...` and `symbol:` icons, keyed by active asset root. */
    private val iconCache = object : LinkedHashMap<String, Icon>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Icon>?): Boolean = size > 32
    }

    /** Cached active generation's `kind -> shape` map from `plans/activities.json`, keyed by file stamp. */
    private var shapeCacheStamp: String? = null
    private var shapeCache: Map<String, String> = emptyMap()

    /** Cached active generation's `activities/<kind>.schema.json`, keyed by file stamp. */
    private val schemaCache = HashMap<String, Pair<String, JSONObject>>()

    class Action(
        val title: String,
        val url: String? = null,
        val urlField: String? = null,
        val dismiss: Boolean = false,
        val icon: String? = null,
    )

    class Row(
        val kind: String,
        val channel: String,
        val title: String,
        val text: String? = null,
        val progress: String? = null,
        val chip: String? = null,
        val time: String? = null,
        val subText: String? = null,
        val indeterminate: String? = null,
        val segments: String? = null,
        val points: String? = null,
        val metrics: String? = null,
        val url: String? = null,
        val largeIcon: String? = null,
        val category: String? = null,
        val chronometer: String = "auto",
        val visibility: String = "private",
        val styledByProgress: Boolean = true,
        val icon: String? = null,
        val trackerIcon: String? = null,
        val startIcon: String? = null,
        val endIcon: String? = null,
        val actions: List<Action> = emptyList(),
        val push: Boolean = false,
    )

    @Volatile internal var rows: Map<String, Row>? = null

    private fun rows(context: Context): Map<String, Row> = rows ?: run {
        val id = context.resources.getIdentifier("exact_activities", "raw", context.packageName)
        val text = if (id == 0) "[]" else context.resources.openRawResource(id).bufferedReader().use { it.readText() }
        ActivityStyles.parseRows(text).also { rows = it }
    }

    private class Refused(message: String) : Exception(message)

    /** A request of the host's, on the main thread. */
    fun request(body: String) {
        val context = application ?: run { Log.w(TAG, "no application for an activity request"); return }
        val request = JSONObject(body)
        if (request.optBoolean("enumerate")) return report(context)
        val ticket = request.getLong("ticket")
        try {
            val args = request.getJSONArray("args")
            val id = when (val command = request.getString("command")) {
                "startActivity" -> start(context, args.getString(0), args.getJSONObject(1))
                "updateActivity" -> update(context, args.getString(0), args.getJSONObject(1), args.optNullable(2) as? String, (args.optNullable(3) as? Number)?.toLong())
                "endActivity" -> end(context, args.getString(0), args.getJSONObject(1), args.opt(2))
                else -> throw Refused("unknown activity send $command")
            }
            val op = pending.getValue(id)
            settle(context, ticket, id, op, SHOWN_TRIES)
        } catch (e: Exception) {
            // A refusal of ours, or the platform's: a permission revoked or a channel deleted mid-call.
            Exact.activities(JSONObject().put("ticket", ticket).put("status", 400).put("error", if (e is Refused) e.message else "$e").toString())
            report(context)
        }
    }

    /**
     * Handle a direct FCM data-only push message advancing an already-active Android Live Update (`exact_activity`:
     * `"update"` or `"end"`). Only activities declared with `"push": true` and authenticated with their locally
     * generated capability `token` (exposed in `exactActivities().activities[].token`) are admitted.
     *
     * Unrecognized `exact_activity` values, `"start"` (which must run through the app's headless `push` handler so the
     * app verifies the signed-in account before calling `startActivity`), and apps declaring no `push: true` live
     * activities return `false` so existing application pushes fall through untouched.
     */
    fun handlePush(context: Context, data: Map<String, String>): Boolean {
        val command = data["exact_activity"]?.takeIf { it == "update" || it == "end" } ?: return false
        val app = context.applicationContext
        if (rows(app).values.none { it.push }) return false
        val id = data["id"]?.takeIf(ActivityStyles::isSafeActivityId) ?: return true
        val pushToken = data["token"]?.takeIf { it.isNotEmpty() && it.length <= 256 } ?: return true
        val rawSeq = data["seq"]
        val pushSeq = if (rawSeq != null) {
            rawSeq.toLongOrNull()?.takeIf { it >= 0L } ?: return true
        } else {
            null
        }
        val rawState = data["state"]
        val parsedState = if (rawState != null) {
            if (rawState.toByteArray(Charsets.UTF_8).size > MAX_PUSH_STATE_BYTES) return true
            runCatching { JSONObject(rawState) }.getOrNull() ?: return true
        } else {
            if (command != "end") return true
            null
        }
        val work = Runnable {
            runCatching { executePushOnMain(app, command, id, data, pushToken, pushSeq, parsedState) }
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            work.run()
        } else {
            val done = CountDownLatch(1)
            val claimed = AtomicBoolean(false)
            val task = Runnable {
                if (!claimed.compareAndSet(false, true)) return@Runnable
                try {
                    work.run()
                } finally {
                    done.countDown()
                }
            }
            if (main.post(task)) {
                val completed = try {
                    done.await(PUSH_HANDOFF_SECONDS, TimeUnit.SECONDS)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    false
                }
                if (!completed) {
                    if (claimed.compareAndSet(false, true)) {
                        main.removeCallbacks(task)
                        Log.w(TAG, "activity push handoff timed out after ${PUSH_HANDOFF_SECONDS}s for $id")
                    } else {
                        // Main thread already claimed the task; wait briefly so Firebase does not tear down mid-mutation.
                        val graced = try {
                            done.await(PUSH_HANDOFF_GRACE_SECONDS, TimeUnit.SECONDS)
                        } catch (_: InterruptedException) {
                            Thread.currentThread().interrupt()
                            false
                        }
                        if (!graced) Log.w(TAG, "activity push handoff grace wait expired for $id")
                    }
                }
            }
        }
        return true
    }

    /**
     * Validate a Live Update tap intent before [ExactActivity] navigates to its URL: drops taps belonging to expired,
     * immediately ended, dismissed, or already-replaced notifications (while allowing taps on still-visible kept-ended
     * notifications until their `endedUntil` deadline passes) and removes the internal validation extras.
     */
    internal fun acceptTap(context: Context, intent: Intent): Boolean {
        val id = intent.getStringExtra(EXTRA_ID) ?: return true
        val inst = intent.getStringExtra(INSTANCE)
        val intentEnded = intent.getLongExtra(ENDED, 0L)
        val tapMark = intent.getLongExtra(POST, 0L)
        intent.removeExtra(EXTRA_ID)
        intent.removeExtra(INSTANCE)
        intent.removeExtra(ENDED)
        intent.removeExtra(POST)
        if (!ActivityStyles.isValidInstance(inst)) return false
        val now = System.currentTimeMillis()
        // Reject expired kept-ended taps directly from the intent extra even if the process died before settle wrote meta.
        if (intentEnded != 0L && now >= intentEnded) return false
        val app = context.applicationContext
        if (isDismissedInstance(app, id, inst)) return false
        val livePosted = active(app, id)?.takeIf { it.notification.extras.getString(INSTANCE) == inst }
        val meta = if (livePosted != null) {
            reconcileDisplayedPost(app, id, inst!!, livePosted.notification.extras.getLong(POST, 0L)).second
        } else {
            readMeta(app, id, inst)
        } ?: return false
        if (meta.ended) {
            val until = meta.endedUntil ?: return false
            if (now >= until) return false
            // Once ended (kept-end), reject stale pre-end live tap intents (whose ENDED extra is 0).
            if (intentEnded == 0L) return false
        }
        val liveExtras = livePosted?.notification?.extras
        val pendingOp = pendingFor(id, inst!!)
        if (liveExtras == null) {
            // Notification is absent from the shade: admit only if this process has an active unsettled post for it.
            val pendingExtras = pendingOp?.extras ?: return false
            val pendingEnded = pendingExtras.getLong(ENDED, 0L)
            if (pendingEnded != 0L && (now >= pendingEnded || intentEnded == 0L)) return false
            if (tapMark != 0L && tapMark != pendingOp.mark) return false
            return true
        }
        val liveEnded = liveExtras.getLong(ENDED, 0L)
        if (liveEnded != 0L && (now >= liveEnded || intentEnded == 0L)) return false
        val liveMark = liveExtras.getLong(POST, 0L)
        if (tapMark != 0L && liveMark != 0L && tapMark != liveMark && pendingOp?.mark != tapMark) return false
        return true
    }

    private fun pendingFor(id: String, instance: String): Pending? =
        pending[id]?.takeIf { it.extras?.getString(INSTANCE) == instance }

    private fun executePushOnMain(
        app: Context,
        command: String,
        id: String,
        data: Map<String, String>,
        pushToken: String,
        pushSeq: Long?,
        parsedState: JSONObject?,
    ) {
        val now = System.currentTimeMillis()
        val rawPolicy = data["policy"] ?: "default"
        val policy: Any = rawPolicy.toLongOrNull() ?: rawPolicy
        val immediateEndNow = command == "end" &&
            (policy == "immediate" || (policy is Number && policy.toLong() <= now))
        val existingPair = runCatching { existing(app, id) }.getOrNull()
        if (immediateEndNow) {
            val sent = pending[id]
            if (sent != null && sent.extras == null) return
            val extras = existingPair?.second
            if (extras != null && extras.getLong(ENDED, 0) != 0L) return
            val meta = if (extras != null) {
                val inst = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() } ?: return
                val live = active(app, id)?.takeIf { it.notification.extras.getString(INSTANCE) == inst }
                if (live != null) reconcileDisplayedPost(app, id, inst, live.notification.extras.getLong(POST, 0L)).second
                else readMeta(app, id, inst)
            } else {
                // Honor authenticated immediate ends during crash-recovery start grace before Android lists the child.
                readMeta(app, id, expectedInstance = null)?.takeIf {
                    it.pendingStartAtMs > 0L && now - it.pendingStartAtMs in 0 until PENDING_POST_TTL_MS &&
                        !isDismissedInstance(app, id, it.instance)
                }
            } ?: return
            val row = existingPair?.first ?: meta.kind?.let { rows(app)[it] }
            if (row?.push != true) return
            if (meta.ended) return
            val expectedToken = meta.token ?: return
            if (!MessageDigest.isEqual(expectedToken.toByteArray(Charsets.UTF_8), pushToken.toByteArray(Charsets.UTF_8))) return
            val pendingOp = pendingFor(id, meta.instance)
            if (pendingOp?.commitMeta?.ended == true || meta.pendingPosts.any { it.ended }) return
            val effectiveSeq = ActivityStyles.maxSeq(meta, pendingOp?.commitMeta?.seq)
            if (effectiveSeq != null && (pushSeq == null || pushSeq <= effectiveSeq)) return
            dismissAndForgetSync(app, id, meta.instance)
            val op = Pending(nextMark(), null)
            pending[id] = op
            cancel(app, id)
            settlePush(app, id, op, SHOWN_TRIES)
            return
        }
        val (row, extras) = existingPair ?: return
        if (!row.push) return
        if (extras.getLong(ENDED, 0) != 0L) return
        val instance = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() } ?: return
        val livePosted = active(app, id)?.takeIf { it.notification.extras.getString(INSTANCE) == instance }
        val meta = if (livePosted != null) {
            reconcileDisplayedPost(app, id, instance, livePosted.notification.extras.getLong(POST, 0L)).second
        } else {
            readMeta(app, id, instance)
        } ?: return
        if (meta.ended) return
        val expectedToken = meta.token ?: return
        if (!MessageDigest.isEqual(expectedToken.toByteArray(Charsets.UTF_8), pushToken.toByteArray(Charsets.UTF_8))) return
        val pendingOp = pendingFor(id, instance)
        if (pendingOp?.commitMeta?.ended == true || meta.pendingPosts.any { it.ended }) return
        val effectiveSeq = ActivityStyles.maxSeq(meta, pendingOp?.commitMeta?.seq)
        if (effectiveSeq != null && (pushSeq == null || pushSeq <= effectiveSeq)) return

        // Resolve ONE generation (preferring the activity's pinned starting generation) for both digest and schema.
        // If GC already collected the starting OTA generation, fall back to the pinned schema/shape stored at start().
        val storedShape = meta.shape ?: extras.getString(SHAPE)
        val pinnedRoot = resolvePinnedRoot(app, row.kind, meta, storedShape)
        val pinnedSchema = pinnedRoot?.let { loadSchema(app, row.kind, it) }
            ?: meta.schemaJson?.let { runCatching { JSONObject(it) }.getOrNull() }
        val expectedShape = pinnedRoot?.let { expectedShape(app, row.kind, it) } ?: storedShape
        val effectiveRoot = pinnedRoot ?: AssetRoot.ResolvedRoot.Unknown
        if (expectedShape == null || pinnedSchema == null) return
        if (storedShape != null && storedShape != expectedShape) return
        val pushShape = data["shape"]?.takeIf { it.isNotEmpty() }
        val baseMeta = pendingOp?.commitMeta ?: meta
        when (command) {
            "update" -> {
                val raw = parsedState ?: return
                if (pushShape != null && pushShape != expectedShape) return
                if (!ActivityStyles.conformsSchema(raw, pinnedSchema)) return
                val state = ActivityStyles.sanitizeRemoteState(row, raw, pinnedSchema) ?: return
                val alert = data["alert"]?.takeIf { it.isNotEmpty() }
                val stale = data["stale"]?.toLongOrNull()
                val nextMeta = if (pushSeq != null) baseMeta.copy(seq = pushSeq) else baseMeta
                update(
                    app, id, state, alert, stale,
                    assetRoot = effectiveRoot, allowAppStorage = false,
                    schema = pinnedSchema, commitMeta = nextMeta, syncPendingPost = true,
                )
            }
            "end" -> {
                val state = if (parsedState != null) {
                    if (pushShape != null && pushShape != expectedShape) return
                    if (!ActivityStyles.conformsSchema(parsedState, pinnedSchema)) return
                    ActivityStyles.sanitizeRemoteState(row, parsedState, pinnedSchema) ?: return
                } else {
                    (pendingOp?.stateJson ?: meta.pendingPosts.lastOrNull()?.stateJson ?: states(app).getString(id, null))
                        ?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
                }
                end(
                    app, id, state, policy,
                    assetRoot = effectiveRoot, allowAppStorage = false,
                    schema = pinnedSchema,
                    commitMeta = baseMeta.copy(token = null, ended = true, seq = pushSeq ?: effectiveSeq),
                    syncPendingPost = true,
                )
            }
            else -> return
        }
        val op = pending[id] ?: return
        settlePush(app, id, op, SHOWN_TRIES)
    }

    /** Receives swipe-away (`deleteIntent`) and explicit dismiss action buttons to clean up immediately. */
    class DismissReceiver : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val id = intent.getStringExtra(EXTRA_ID) ?: return
            val dismissedInstance = intent.getStringExtra(INSTANCE)?.takeIf { it.isNotEmpty() } ?: return
            val app = context.applicationContext
            val liveInstance = pending[id]?.extras?.getString(INSTANCE)
                ?: active(app, id)?.notification?.extras?.getString(INSTANCE)
            if (!liveInstance.isNullOrEmpty() && liveInstance != dismissedInstance) return
            when (intent.action) {
                ACTION_DISMISS -> {
                    markDismissed(app, id, dismissedInstance)
                    val op = Pending(nextMark(), null)
                    pending[id] = op
                    cancel(app, id)
                    forget(app, id)
                    settlePush(app, id, op, SHOWN_TRIES)
                }
                ACTION_DISMISSED -> {
                    markDismissed(app, id, dismissedInstance)
                    val op = Pending(nextMark(), null)
                    pending[id] = op
                    cancelTapIntents(id)
                    manager(app).cancel(id, SUMMARY)
                    forget(app, id)
                    settlePush(app, id, op, SHOWN_TRIES)
                }
            }
        }
    }

    /**
     * Answer [ticket] once the shade shows [id]'s post [op], or no longer shows [id] for a cancel, then list. A
     * later send to [id] settles this one. A post the shade has not shown after [SHOWN_TRIES] reads is refused, and a
     * start's is cancelled, so no notification outlives an id the app never received.
     */
    private fun settle(context: Context, ticket: Long, id: String, op: Pending, tries: Int) {
        val own = pending[id]?.takeIf { it === op }
        val posted = if (own?.extras == null) rawActive(context, id) else active(context, id)
        val shown = own == null || if (own.extras == null) posted == null else posted?.notification?.extras?.getLong(POST) == op.mark
        if (!shown && tries > 0) {
            main.postDelayed({ settle(context, ticket, id, op, tries - 1) }, SHOWN_MS)
            return
        }
        if (own != null) {
            pending.remove(id)
            if (own.extras != null) {
                val inst = own.extras.getString(INSTANCE).orEmpty()
                if (shown) {
                    val (_, meta) = reconcileDisplayedPost(context, id, inst, op.mark)
                    pruneTapIntents(id, keepMarks(op.mark, meta))
                    own.summaryUpdate?.invoke()
                } else if (posted != null) {
                    val displayedInst = posted.notification.extras.getString(INSTANCE).orEmpty()
                    val displayedMark = posted.notification.extras.getLong(POST, 0L)
                    val (_, meta) = reconcileDisplayedPost(context, id, displayedInst, displayedMark)
                    val keep = keepMarks(displayedMark, meta)
                    if (keep.isNotEmpty()) pruneTapIntents(id, keep)
                }
            }
        }
        val reply = JSONObject().put("ticket", ticket)
        if (shown || own.extras == null) reply.put("status", 200).put("body", JSONObject().put("id", id))
        else {
            if (posted == null) {
                own.extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }?.let { markDismissed(context, id, it) }
                cancel(context, id)
                forget(context, id)
            }
            reply.put("status", 400).put("error", "Android did not show activity $id's notification")
        }
        Exact.activities(reply.toString())
        report(context)
    }

    /** Ticket-less settle pass for FCM push updates and dismiss actions so `pending` never leaks. Main thread only. */
    private fun settlePush(context: Context, id: String, op: Pending, tries: Int) {
        val own = pending[id]?.takeIf { it === op }
        val posted = if (own?.extras == null) rawActive(context, id) else active(context, id)
        val shown = own == null || if (own.extras == null) posted == null else posted?.notification?.extras?.getLong(POST) == op.mark
        if (!shown && tries > 0) {
            main.postDelayed({ settlePush(context, id, op, tries - 1) }, SHOWN_MS)
            return
        }
        if (own != null) {
            pending.remove(id)
            if (own.extras != null) {
                val inst = own.extras.getString(INSTANCE).orEmpty()
                if (shown) {
                    val (_, meta) = reconcileDisplayedPost(context, id, inst, op.mark)
                    pruneTapIntents(id, keepMarks(op.mark, meta))
                    own.summaryUpdate?.invoke()
                } else if (posted != null) {
                    val displayedInst = posted.notification.extras.getString(INSTANCE).orEmpty()
                    val displayedMark = posted.notification.extras.getLong(POST, 0L)
                    val (_, meta) = reconcileDisplayedPost(context, id, displayedInst, displayedMark)
                    val keep = keepMarks(displayedMark, meta)
                    if (keep.isNotEmpty()) pruneTapIntents(id, keep)
                } else {
                    if (inst.isNotEmpty()) markDismissed(context, id, inst)
                    cancel(context, id)
                    forget(context, id)
                }
            }
        }
        if (application != null && Exact.live) report(context)
    }

    /** In front again, or the shade closed over the app: the person may have dismissed an activity or changed what
     * Settings allows. Also runs when no mappings remain so surviving pre-upgrade notifications can be enumerated or cleaned up. */
    fun resumed() {
        val context = application ?: return
        if (rows(context).isNotEmpty() || hasSurvivingState(context)) report(context)
    }

    private fun hasSurvivingState(context: Context): Boolean {
        if (pending.isNotEmpty() || states(context).all.isNotEmpty()) return true
        if (metaPrefs(context).all.keys.any { !it.startsWith("_") }) return true
        val active = runCatching { manager(context).activeNotifications }.getOrNull() ?: return false
        return active.any { posted ->
            val extras = posted.notification.extras
            (posted.id == ID && (ActivityStyles.isValidInstance(extras.getString(INSTANCE)) ||
                posted.notification.group?.startsWith(GROUP_PREFIX) == true ||
                extras.containsKey(KIND) || extras.containsKey(POST))) ||
                (posted.id == SUMMARY && posted.notification.group?.startsWith(GROUP_PREFIX) == true)
        }
    }

    private fun JSONArray.optNullable(i: Int): Any? = if (i >= length() || isNull(i)) null else get(i)

    private fun JSONObject.optNullable(key: String): Any? = if (!has(key) || isNull(key)) null else get(key)

    private fun JSONObject.optNonEmptyString(key: String): String? =
        (optNullable(key) as? String)?.takeIf { it.isNotEmpty() }

    private fun manager(context: Context) = context.getSystemService(NotificationManager::class.java)!!

    private fun states(context: Context) = context.getSharedPreferences(STATES, Context.MODE_PRIVATE)

    private fun metaPrefs(context: Context) = context.getSharedPreferences(META, Context.MODE_PRIVATE)

    private fun newPushToken(): String =
        ByteArray(32).also(random::nextBytes).joinToString("") { "%02x".format(it) }

    private fun rootSpec(assetRoot: AssetRoot.ResolvedRoot): String? = when (assetRoot) {
        is AssetRoot.ResolvedRoot.Apk -> ROOT_APK
        is AssetRoot.ResolvedRoot.Ota -> assetRoot.dir.path
        is AssetRoot.ResolvedRoot.Unknown -> null
    }

    private fun writeMeta(context: Context, id: String, meta: ActivityStyles.ActivityMeta, sync: Boolean = false): Boolean {
        if (id.startsWith("_")) return false
        val edit = metaPrefs(context).edit().putString(id, ActivityStyles.encodeMeta(meta))
        return if (sync) edit.commit() else { edit.apply(); true }
    }

    private fun readMeta(context: Context, id: String, expectedInstance: String?): ActivityStyles.ActivityMeta? {
        if (id.startsWith("_")) return null
        val raw = metaPrefs(context).getString(id, null) ?: return null
        return ActivityStyles.decodeMeta(raw, expectedInstance)
    }

    /** Reconcile the notification shown in Android's shade (by [postedMark]) against persisted [ActivityStyles.ActivityMeta.pendingPosts]. */
    private fun reconcileDisplayedPost(
        context: Context,
        id: String,
        inst: String,
        postedMark: Long,
    ): Pair<String?, ActivityStyles.ActivityMeta?> {
        val meta = readMeta(context, id, inst) ?: return states(context).getString(id, null) to null
        val (matchedState, nextMeta, dirty) = ActivityStyles.reconcilePendingPosts(
            meta, postedMark, System.currentTimeMillis(), pending[id] != null, PENDING_POST_TTL_MS,
        )
        if (matchedState != null) states(context).edit().putString(id, matchedState).apply()
        if (dirty) writeMeta(context, id, nextMeta)
        return (matchedState ?: states(context).getString(id, null)) to nextMeta
    }

    private fun resolvePinnedRoot(
        app: Context,
        kind: String,
        meta: ActivityStyles.ActivityMeta,
        storedShape: String?,
    ): AssetRoot.ResolvedRoot? {
        // Without a verified start-time shape digest, never trust ROOT_APK or current assets across APK upgrades.
        if (storedShape == null) return null
        val pinned: AssetRoot.ResolvedRoot? = when (val spec = meta.root) {
            null -> null
            ROOT_APK -> AssetRoot.ResolvedRoot.Apk
            else -> AssetRoot.verifyOtaDir(app, File(spec))?.let { AssetRoot.ResolvedRoot.Ota(it) }
        }
        if (pinned != null) {
            val shape = expectedShape(app, kind, pinned)
            if (shape != null && shape == storedShape) return pinned
        }
        val presenterLive = Exact.live && (Exact.owner?.booted != false)
        val current = AssetRoot.resolveRoot(app, presenterLive = presenterLive)
        if (current !== AssetRoot.ResolvedRoot.Unknown) {
            val shape = expectedShape(app, kind, current)
            if (shape != null && shape == storedShape) return current
        }
        return null
    }

    private fun groupKey(id: String, instance: String): String = "$GROUP_PREFIX$id:$instance"

    private fun readDismissedSet(context: Context): LinkedHashSet<String> =
        ActivityStyles.decodeDismissedSet(metaPrefs(context).getString(META_DISMISSED, null))

    private fun activeInstanceKeys(context: Context): Set<String> = HashSet<String>().apply {
        for (posted in manager(context).activeNotifications) {
            val tag = posted.tag ?: continue
            if (posted.id == ID) {
                val inst = posted.notification.extras.getString(INSTANCE)
                if (ActivityStyles.isValidInstance(inst)) add("$tag:$inst")
            }
        }
    }

    private fun writeDismissedSet(context: Context, set: Set<String>, activeKeys: Set<String> = activeInstanceKeys(context)) {
        val trimmed = ActivityStyles.trimDismissed(set, activeKeys, MAX_PERSISTED_DISMISSED)
        metaPrefs(context).edit().putString(META_DISMISSED, JSONArray(trimmed).toString()).apply()
    }

    private fun markDismissed(context: Context, id: String, instance: String) {
        if (instance.isEmpty()) return
        val set = readDismissedSet(context)
        if (set.add("$id:$instance")) writeDismissedSet(context, set)
    }

    /** Durably record dismissal and remove metadata in one authoritative commit before cancellation; cleans up
     * `states` best-effort (and `report()` prunes any leftover state). Throws [Refused] on commit failure. */
    private fun dismissAndForgetSync(context: Context, id: String, instance: String) {
        val mPrefs = metaPrefs(context)
        val metaKey = !id.startsWith("_")
        val prevMeta = if (metaKey) mPrefs.getString(id, null) else null
        val prevDismissed = mPrefs.getString(META_DISMISSED, null)
        val set = readDismissedSet(context)
        val metaEdit = mPrefs.edit().apply { if (metaKey) remove(id) }
        if (instance.isNotEmpty() && set.add("$id:$instance")) {
            val trimmed = ActivityStyles.trimDismissed(set, activeInstanceKeys(context), MAX_PERSISTED_DISMISSED)
            metaEdit.putString(META_DISMISSED, JSONArray(trimmed).toString())
        }
        if (!metaEdit.commit()) {
            mPrefs.edit().apply {
                if (metaKey) { if (prevMeta != null) putString(id, prevMeta) else remove(id) }
                if (prevDismissed != null) putString(META_DISMISSED, prevDismissed) else remove(META_DISMISSED)
            }.apply()
            throw Refused("could not persist end of activity $id")
        }
        states(context).edit().remove(id).apply()
    }

    private fun isDismissedInstance(context: Context, id: String, instance: String?): Boolean =
        !instance.isNullOrEmpty() && readDismissedSet(context).contains("$id:$instance")

    private fun forget(context: Context, id: String) {
        states(context).edit().remove(id).apply()
        if (!id.startsWith("_")) metaPrefs(context).edit().remove(id).apply()
    }

    private fun rawActive(context: Context, id: String) =
        manager(context).activeNotifications.firstOrNull { it.id == ID && it.tag == id }

    private fun active(context: Context, id: String) =
        rawActive(context, id)?.takeIf {
            val inst = it.notification.extras.getString(INSTANCE)
            ActivityStyles.isValidInstance(inst) && !isDismissedInstance(context, id, inst)
        }

    private fun cancelTapIntents(id: String) {
        tapIntents.remove(id)?.forEach { (_, pi) -> runCatching { pi.cancel() } }
    }

    private fun cancelTapIntentsForMark(id: String, mark: Long) {
        val list = tapIntents[id] ?: return
        val it = list.iterator()
        while (it.hasNext()) {
            val (m, pi) = it.next()
            if (m == mark) {
                runCatching { pi.cancel() }
                it.remove()
            }
        }
    }

    private fun keepMarks(displayedMark: Long, meta: ActivityStyles.ActivityMeta?): Set<Long> = buildSet {
        if (displayedMark != 0L) add(displayedMark)
        meta?.pendingPosts?.forEach { add(it.mark) }
    }

    private fun pruneTapIntents(id: String, keepMarks: Set<Long>) {
        val list = tapIntents[id] ?: return
        val it = list.iterator()
        while (it.hasNext()) {
            val (m, pi) = it.next()
            if (m != 0L && m !in keepMarks) {
                runCatching { pi.cancel() }
                it.remove()
            }
        }
    }

    /** The summary first: Android cancels a summary's children with it, so the shade never shows it alone. */
    private fun cancel(context: Context, id: String) {
        cancelTapIntents(id)
        manager(context).run {
            cancel(id, SUMMARY)
            cancel(id, ID)
        }
    }

    internal fun start(
        context: Context,
        kind: String,
        state: JSONObject,
        explicitId: String? = null,
        shape: String? = null,
        assetRoot: AssetRoot.ResolvedRoot = AssetRoot.resolveRoot(context, presenterLive = true),
        allowAppStorage: Boolean = true,
    ): String {
        val row = rows(context)[kind] ?: throw Refused("activity $kind has no android mapping in app.json's live_activities")
        val schema = loadSchema(context, kind, assetRoot)
        check(row, state, schema)
        val pinnedSchemaJson = if (row.push && schema != null) {
            val text = schema.toString()
            if (text.toByteArray(Charsets.UTF_8).size > MAX_PINNED_SCHEMA_BYTES) {
                throw Refused("activity $kind's schema exceeds ${MAX_PINNED_SCHEMA_BYTES / 1024} KiB")
            }
            text
        } else {
            null
        }
        val manager = manager(context)
        if (!manager.areNotificationsEnabled()) throw Refused("notifications are off for this app: ask with requestNotificationPermission() first, or the person turns them on in Settings")
        if (manager.getNotificationChannel(row.channel) == null) Channels.ensure(context)
        if (manager.getNotificationChannel(row.channel)?.importance == NotificationManager.IMPORTANCE_NONE) throw Refused("the person turned off channel ${row.channel} in Settings")
        val id = explicitId ?: UUID.randomUUID().toString()
        val now = System.currentTimeMillis()
        val instance = UUID.randomUUID().toString()
        val resolvedShape = shape ?: expectedShape(context, kind, assetRoot)
        val pushToken = if (row.push) newPushToken() else null
        val meta = ActivityStyles.ActivityMeta(
            instance = instance,
            token = pushToken,
            root = rootSpec(assetRoot),
            shape = resolvedShape,
            seq = null,
            ended = false,
            schemaJson = pinnedSchemaJson,
            pendingStartAtMs = now,
            kind = kind,
        )
        post(
            context, row, id, now, now, instance, state,
            alert = null, ended = null, stale = null, first = true,
            shape = resolvedShape, assetRoot = assetRoot, allowAppStorage = allowAppStorage,
            commitMeta = meta, syncPendingPost = true,
        )
        return id
    }

    private fun pinnedSchemaFor(
        context: Context,
        kind: String,
        meta: ActivityStyles.ActivityMeta?,
        storedShape: String?,
        fallbackRoot: AssetRoot.ResolvedRoot,
    ): JSONObject? {
        val pinnedRoot = meta?.let { resolvePinnedRoot(context, kind, it, storedShape) }
        return pinnedRoot?.let { loadSchema(context, kind, it) }
            ?: meta?.schemaJson?.let { runCatching { JSONObject(it) }.getOrNull() }
            ?: loadSchema(context, kind, fallbackRoot)
    }

    private fun update(
        context: Context,
        id: String,
        state: JSONObject,
        alert: String?,
        stale: Long?,
        assetRoot: AssetRoot.ResolvedRoot = AssetRoot.resolveRoot(context, presenterLive = true),
        allowAppStorage: Boolean = true,
        schema: JSONObject? = null,
        commitMeta: ActivityStyles.ActivityMeta? = null,
        syncPendingPost: Boolean = true,
    ): String {
        val (row, extras) = existing(context, id)
        if (extras.getLong(ENDED, 0) != 0L) throw Refused("activity $id has ended")
        val instance = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }
            ?: throw Refused("activity $id has no instance token")
        // Reconcile any crash-persisted PendingPost before validating against the activity's pinned schema so a
        // post-OTA local update never persists state that breaks a later stateless FCM end.
        val reconciledMeta = active(context, id)?.takeIf { it.notification.extras.getString(INSTANCE) == instance }?.let { live ->
            reconcileDisplayedPost(context, id, instance, live.notification.extras.getLong(POST, 0L)).second
        } ?: readMeta(context, id, instance)
        val effectiveSchema = schema ?: if (row.push) {
            pinnedSchemaFor(context, row.kind, reconciledMeta, reconciledMeta?.shape ?: extras.getString(SHAPE), assetRoot)
        } else {
            loadSchema(context, row.kind, assetRoot)
        }
        check(row, state, effectiveSchema)
        if (reconciledMeta?.ended == true || reconciledMeta?.pendingPosts?.any { it.ended } == true) {
            throw Refused("activity $id has ended")
        }
        val pendingMeta = pendingFor(id, instance)?.commitMeta
        val highSeq = ActivityStyles.maxSeq(reconciledMeta, pendingMeta?.seq)
        val effectiveCommitMeta = commitMeta ?: pendingMeta?.copy(seq = highSeq) ?: reconciledMeta?.takeIf { highSeq != null }?.copy(seq = highSeq)
        post(
            context, row, id, System.currentTimeMillis(), extras.getLong(STARTED), instance, state,
            alert = alert, ended = null, stale = stale, first = false, shape = extras.getString(SHAPE),
            assetRoot = assetRoot, allowAppStorage = allowAppStorage,
            commitMeta = effectiveCommitMeta, syncPendingPost = syncPendingPost,
        )
        return id
    }

    private fun end(
        context: Context,
        id: String,
        state: JSONObject,
        policy: Any?,
        assetRoot: AssetRoot.ResolvedRoot = AssetRoot.resolveRoot(context, presenterLive = true),
        allowAppStorage: Boolean = true,
        schema: JSONObject? = null,
        commitMeta: ActivityStyles.ActivityMeta? = null,
        syncPendingPost: Boolean = true,
    ): String {
        val now = System.currentTimeMillis()
        val until = when {
            policy == "immediate" -> now
            policy == "default" -> now + KEPT_MS
            policy is Number -> policy.toLong()
            else -> throw Refused("dismissal policy is immediate, default, or Unix milliseconds")
        }
        if (until <= now) {
            val sent = pending[id]
            if (sent != null && sent.extras == null) throw Refused("activity $id has ended")
            val inst = (sent?.extras ?: active(context, id)?.notification?.extras)
                ?.getString(INSTANCE)?.takeIf { it.isNotEmpty() }
                ?: readMeta(context, id, expectedInstance = null)?.takeIf {
                    it.pendingStartAtMs > 0L &&
                        now - it.pendingStartAtMs in 0 until PENDING_POST_TTL_MS &&
                        !isDismissedInstance(context, id, it.instance)
                }?.instance
                ?: throw Refused("no activity $id: it ended, or the person dismissed it")
            dismissAndForgetSync(context, id, inst)
            pending[id] = Pending(nextMark(), null)
            cancel(context, id)
            return id
        }
        val (row, extras) = existing(context, id)
        val inst = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }
            ?: throw Refused("activity $id has no instance token")
        val reconciledMeta = active(context, id)?.takeIf { it.notification.extras.getString(INSTANCE) == inst }?.let { live ->
            reconcileDisplayedPost(context, id, inst, live.notification.extras.getLong(POST, 0L)).second
        } ?: readMeta(context, id, inst)
        val effectiveSchema = schema ?: if (row.push) {
            pinnedSchemaFor(context, row.kind, reconciledMeta, reconciledMeta?.shape ?: extras.getString(SHAPE), assetRoot)
        } else {
            loadSchema(context, row.kind, assetRoot)
        }
        check(row, state, effectiveSchema)
        val baseMeta = commitMeta ?: pendingFor(id, inst)?.commitMeta ?: reconciledMeta
        val highSeq = ActivityStyles.maxSeq(reconciledMeta, baseMeta?.seq)
        val nextMeta = baseMeta?.copy(token = null, ended = true, endedUntil = until, seq = highSeq)
        post(
            context, row, id, now, extras.getLong(STARTED), inst, state,
            alert = null, ended = until, stale = null, first = false,
            shape = extras.getString(SHAPE), assetRoot = assetRoot, allowAppStorage = allowAppStorage,
            commitMeta = nextMeta, syncPendingPost = syncPendingPost,
        )
        return id
    }

    /** [id]'s row and its post's extras: this process's latest send to it, else the shade's. */
    private fun existing(context: Context, id: String): Pair<Row, Bundle> {
        val sent = pending[id]
        if (sent != null && sent.extras == null) throw Refused("activity $id has ended")
        val extras = sent?.extras ?: active(context, id)?.notification?.extras
            ?: throw Refused("no activity $id: it ended, or the person dismissed it")
        val kind = extras.getString(KIND)
        val row = rows(context)[kind] ?: throw Refused("activity $id's kind $kind has no android mapping")
        return row to extras
    }

    /** Read the active generation's baked shape digest for [kind] from `plans/activities.json` when available. */
    private fun expectedShape(context: Context, kind: String, assetRoot: AssetRoot.ResolvedRoot): String? {
        val file = AssetRoot.materializeFrom(context, assetRoot, "plans/activities.json") ?: return null
        val stamp = "${file.path}:${file.lastModified()}:${file.length()}"
        if (shapeCacheStamp != stamp) {
            shapeCacheStamp = stamp
            shapeCache = runCatching {
                val arr = JSONArray(file.readText())
                buildMap {
                    for (i in 0 until arr.length()) {
                        val obj = arr.optJSONObject(i) ?: continue
                        val k = obj.optNonEmptyString("kind") ?: continue
                        val s = obj.optNonEmptyString("shape") ?: continue
                        put(k, s)
                    }
                }
            }.getOrDefault(emptyMap())
        }
        return shapeCache[kind]
    }

    /** Load `activities/<kind>.schema.json` from [assetRoot], cached by file stamp. */
    private fun loadSchema(context: Context, kind: String, assetRoot: AssetRoot.ResolvedRoot): JSONObject? {
        val file = AssetRoot.materializeFrom(context, assetRoot, "activities/$kind.schema.json") ?: return null
        val stamp = "${file.path}:${file.lastModified()}:${file.length()}"
        val cached = schemaCache[kind]
        if (cached != null && cached.first == stamp) return cached.second
        return runCatching { JSONObject(file.readText()) }.getOrNull()?.also { schemaCache[kind] = stamp to it }
    }

    /** The state has each field [row] shows, of the type the bake checked against the declared shape. */
    private fun check(row: Row, state: JSONObject, schema: JSONObject? = null) {
        ActivityStyles.validateState(row, state, schema)?.let { throw Refused(it) }
    }

    /**
     * Post [id]'s notification at [now]: ongoing and asking for promotion while it is live, an ordinary one that times
     * out once it has [ended]. Its first post alerts as its channel does, and an update only with an [alert], as
     * ActivityKit's. Its group's [summary] follows its [first] post and updates for a kept end once settle confirms.
     */
    private fun post(
        context: Context,
        row: Row,
        id: String,
        now: Long,
        started: Long,
        instance: String,
        state: JSONObject,
        alert: String?,
        ended: Long?,
        stale: Long?,
        first: Boolean,
        shape: String? = null,
        assetRoot: AssetRoot.ResolvedRoot = AssetRoot.resolveRoot(context, presenterLive = true),
        allowAppStorage: Boolean = true,
        commitMeta: ActivityStyles.ActivityMeta? = null,
        syncPendingPost: Boolean = false,
    ) {
        val preUpdateMeta = if (!first) {
            val current = readMeta(context, id, instance)
            if (current == null && syncPendingPost) throw Refused("activity $id metadata missing")
            if (current != null) {
                val fresh = current.pendingPosts.filter { it.wallMs > 0L && now - it.wallMs in 0 until PENDING_POST_TTL_MS }
                if (fresh.size >= MAX_PENDING_POSTS) throw Refused("too many unsettled updates for activity $id")
                current to fresh
            } else null
        } else null
        val text = { field: String? -> field?.let { state.optNullable(it) as? String } }
        val number = { field: String? -> field?.let { state.optNullable(it) as? Number }?.toDouble()?.takeIf { it.isFinite() } }
        val bool = { field: String? -> field?.let { state.optNullable(it) as? Boolean } }
        val mark = nextMark()
        val visibility = ActivityStyles.visibilityOf(row.visibility)
        val group = groupKey(id, instance)
        val extras = Bundle().apply {
            putString(KIND, row.kind)
            if (!shape.isNullOrEmpty()) putString(SHAPE, shape)
            putLong(STARTED, started)
            putString(INSTANCE, instance)
            putLong(POST, mark)
            if (ended != null) putLong(ENDED, ended)
            if (stale != null) putLong(STALE, stale)
            if (ended == null) putBoolean(Notification.EXTRA_REQUEST_PROMOTED_ONGOING, true)
        }
        val smallIcon = icon(context, row.icon)
        val builder = Notification.Builder(context, row.channel)
            .setSmallIcon(smallIcon)
            .setContentTitle(text(row.title))
            .setContentIntent(tapIntent(context, id, text(row.url), instance, ended = ended, mark = mark))
            .setDeleteIntent(dismissBroadcast(context, id, ACTION_DISMISSED, "delete", instance))
            .setOngoing(ended == null)
            .setOnlyAlertOnce(alert == null)
            .setVisibility(visibility)
            .setGroup(group)
            .addExtras(extras)
        if (ended == null && sdkInt() >= 36) {
            // EXTRA_REQUEST_PROMOTED_ONGOING (inlined compile-time string) and setRequestPromotedOngoing are API 36.1+,
            // and Android 16.0 SystemUI reads the extra directly.
            nativeStyles.setRequestPromotedOngoing(builder, true)
        }
        text(row.subText)?.let { builder.setSubText(it) }
        text(row.largeIcon)?.takeIf { !it.startsWith("symbol:") }?.let {
            iconFromSpec(context, it, maxPx = 192, assetRoot = assetRoot, allowAppStorage = allowAppStorage)?.let(builder::setLargeIcon)
        }

        val body = text(row.text)
        val progress = number(row.progress)
        val isIndeterminate = bool(row.indeterminate) == true
        val segments = ActivityStyles.parseSegments(row.segments?.let { state.optNullable(it) as? JSONArray })
        val points = ActivityStyles.parsePoints(row.points?.let { state.optNullable(it) as? JSONArray })
        val metrics = ActivityStyles.parseMetrics(row.metrics?.let { state.optNullable(it) as? JSONArray })
        val hasProgress = progress != null || isIndeterminate || segments.isNotEmpty()

        val resolvedCategory = ActivityStyles.categoryOf(row.category) ?: if (hasProgress) Notification.CATEGORY_PROGRESS else Notification.CATEGORY_STATUS
        builder.setCategory(resolvedCategory)

        body?.let { builder.setContentText(it) }
        // Android may show tickerText on secure lock screens or during screen sharing: never set it on private/secret notifications.
        if (visibility == Notification.VISIBILITY_PUBLIC) alert?.let { builder.setTicker(it) }
        if (ended != null) builder.setTimeoutAfter(ended - now)

        // Chronometer / countdown time display.
        if (row.chronometer == "none") {
            builder.setShowWhen(false)
        } else {
            number(row.time)?.toLong()?.let { at ->
                when (row.chronometer) {
                    "countdown" -> builder.setWhen(at).setShowWhen(true)
                        .setUsesChronometer(ended == null && at > now)
                        .setChronometerCountDown(true)
                    "elapsed" -> builder.setWhen(at).setShowWhen(true)
                        .setUsesChronometer(ended == null && at <= now)
                        .setChronometerCountDown(false)
                    else -> builder.setWhen(at).setShowWhen(true)
                        .setUsesChronometer(ended == null)
                        .setChronometerCountDown(at > now)
                }
            }
        }

        // Android's default redacted template for VISIBILITY_PRIVATE retains `when` and chronometer flags in the header;
        // supply an explicit public version that omits authored content, timestamps, and countdowns on a locked screen.
        if (visibility == Notification.VISIBILITY_PRIVATE) {
            val appLabel = runCatching {
                context.packageManager.getApplicationLabel(context.applicationInfo)
            }.getOrNull()
            val publicVersion = Notification.Builder(context, row.channel)
                .setSmallIcon(smallIcon)
                .setCategory(resolvedCategory)
                .setOngoing(ended == null)
                .setShowWhen(false)
                .setUsesChronometer(false)
                .setChronometerCountDown(false)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .apply { if (!appLabel.isNullOrEmpty()) setContentTitle(appLabel) }
                .build()
            builder.setPublicVersion(publicVersion)
        }

        if (hasProgress) {
            val api36 = sdkInt() >= 36
            ActivityStyles.applyProgress(
                sdkInt(), nativeStyles, builder, row.styledByProgress, progress, isIndeterminate, segments, points,
                trackerIcon = if (api36) row.trackerIcon?.let { iconFromSpec(context, it, maxPx = 96, assetRoot = assetRoot, allowAppStorage = false) } else null,
                startIcon = if (api36) row.startIcon?.let { iconFromSpec(context, it, maxPx = 96, assetRoot = assetRoot, allowAppStorage = false) } else null,
                endIcon = if (api36) row.endIcon?.let { iconFromSpec(context, it, maxPx = 96, assetRoot = assetRoot, allowAppStorage = false) } else null,
            )
        } else if (metrics.isNotEmpty()) {
            ActivityStyles.applyMetrics(sdkInt(), nativeStyles, builder, body, metrics)
        } else if (body != null) {
            builder.setStyle(Notification.BigTextStyle().bigText(body))
        }

        if (sdkInt() >= 36 && ended == null) {
            text(row.chip)?.let { nativeStyles.setShortCriticalText(builder, it) }
        }

        // Up to 3 interactive action buttons (deep-link or immediate dismiss).
        for ((index, action) in row.actions.take(3).withIndex()) {
            val actionPending = if (action.dismiss) {
                dismissBroadcast(context, id, ACTION_DISMISS, "action/$index", instance)
            } else {
                val targetUrl = action.url ?: text(action.urlField) ?: continue
                if (!ActivityStyles.isSafeAppPath(targetUrl)) continue
                tapIntent(context, id, targetUrl, instance, "action/$index", requireUrl = true, ended = ended, mark = mark) ?: continue
            }
            val actionIcon = action.icon?.takeIf { it.startsWith("symbol:") }?.let {
                iconFromSpec(context, it, maxPx = 48, assetRoot = assetRoot, allowAppStorage = false)
            }
            builder.addAction(Notification.Action.Builder(actionIcon, action.title, actionPending).build())
        }

        val stateJson = state.toString()
        if (first) {
            // Persist start state and metadata durably BEFORE notify() so a crash right after notify() leaves
            // the ongoing child recoverable and enumerable by report() on the next launch.
            val stateOk = states(context).edit().putString(id, stateJson).commit()
            val metaOk = commitMeta?.let { writeMeta(context, id, it, sync = true) } ?: true
            if (!stateOk || !metaOk) {
                cancelTapIntents(id)
                forget(context, id)
                throw Refused("could not persist activity $id before posting")
            }
        } else if (preUpdateMeta != null) {
            // Persist the candidate post keyed by `mark` BEFORE calling notify() so process death or a dropped
            // superseding update still reconciles whichever notification Android actually displays.
            val (currentMeta, freshPending) = preUpdateMeta
            val candidate = ActivityStyles.PendingPost(mark, stateJson, commitMeta?.seq, ended != null, ended, now)
            val updated = currentMeta.copy(pendingPosts = freshPending + candidate)
            if (!writeMeta(context, id, updated, sync = syncPendingPost) && syncPendingPost) {
                // Restore SharedPreferences' in-memory map after a failed commit() so the unposted candidate cannot block retries.
                writeMeta(context, id, currentMeta, sync = false)
                cancelTapIntentsForMark(id, mark)
                throw Refused("could not persist pending update for activity $id")
            }
        }
        try {
            manager(context).notify(id, ID, builder.build())
        } catch (e: RuntimeException) {
            if (first) {
                cancelTapIntents(id)
                forget(context, id)
            } else {
                cancelTapIntentsForMark(id, mark)
                preUpdateMeta?.first?.let { writeMeta(context, id, it, sync = syncPendingPost) }
            }
            throw e
        }
        val summaryTitle = text(row.title)
        val keptEndSummary: (() -> Unit)? = if (ended != null) {
            {
                val settleNow = System.currentTimeMillis()
                if (ended > settleNow) summary(context, row.channel, id, group, visibility, smallIcon, summaryTitle, ended, settleNow, instance, mark)
                else { cancel(context, id); forget(context, id) }
            }
        } else null
        if (first) {
            pending[id] = Pending(mark, extras, stateJson = stateJson, commitMeta = null)
        } else {
            // Defer committing updated state, metadata (seq / token revocation), and kept-end summary until settle confirms.
            pending[id] = Pending(mark, extras, stateJson = stateJson, commitMeta = commitMeta, summaryUpdate = keptEndSummary)
        }
        if (first) summary(context, row.channel, id, group, visibility, smallIcon, summaryTitle, null, now, instance, mark)
    }

    private fun tapIntent(
        context: Context,
        id: String,
        url: String?,
        instance: String,
        suffix: String = "tap",
        requireUrl: Boolean = false,
        ended: Long? = null,
        mark: Long = 0L,
    ): PendingIntent? {
        val intent = if (!url.isNullOrEmpty() && ActivityStyles.isSafeAppPath(url)) {
            Activations.intent(context, "activities", "navigate", JSONArray(), url)
        } else if (requireUrl) {
            return null
        } else {
            context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        }
        // Key each child/action tap PendingIntent by its POST mark so an older queued tap with a stale URL
        // cannot slip past acceptTap() after a later update changed the URL; keep summary taps mark-free.
        val mode = if (ended != null) "ended" else "live"
        val effectiveMark = if (suffix == "summary") 0L else mark
        intent.putExtra(EXTRA_ID, id)
            .putExtra(INSTANCE, instance)
            .apply {
                if (effectiveMark != 0L) putExtra(POST, effectiveMark)
                if (ended != null) putExtra(ENDED, ended)
            }
            .setIdentifier("activity:$id/$suffix/$mode/$effectiveMark/$instance")
        val pendingIntent = PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val list = tapIntents.getOrPut(id) { ArrayList() }
        val entry = effectiveMark to pendingIntent
        if (entry !in list) list.add(entry)
        return pendingIntent
    }

    private fun dismissBroadcast(context: Context, id: String, action: String, suffix: String, instance: String): PendingIntent {
        val intent = Intent(context, DismissReceiver::class.java)
            .setAction(action)
            .putExtra(EXTRA_ID, id)
            .putExtra(INSTANCE, instance)
            .setIdentifier("activity:$id/$suffix/$instance")
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun icon(context: Context, symbolSpec: String? = null): Int =
        symbolSpec?.let { ActivityStyles.symbolDrawable(context, it) }
            ?: context.resources.getIdentifier("exact_notification", "drawable", context.packageName).takeIf { it != 0 }
            ?: context.applicationInfo.icon

    private fun iconFromSpec(
        context: Context,
        spec: String,
        maxPx: Int,
        assetRoot: AssetRoot.ResolvedRoot,
        allowAppStorage: Boolean = true,
    ): Icon? {
        if (spec.startsWith("symbol:")) {
            val resId = ActivityStyles.symbolDrawable(context, spec) ?: return null
            return Icon.createWithResource(context, resId)
        }
        val clean = spec.removePrefix("/")
        val rootPath = AssetRoot.rootDir(context, assetRoot)?.path
        val cacheKey = if (clean.startsWith("assets/") && rootPath != null) "$rootPath|$clean|$maxPx" else null
        if (cacheKey != null) iconCache[cacheKey]?.let { return it }
        val bmp = ActivityStyles.decodeAssetOrAppImage(context, spec, maxPx, assetRoot, allowAppStorage) ?: return null
        val icon = Icon.createWithBitmap(bmp)
        if (cacheKey != null) iconCache[cacheKey] = icon
        return icon
    }

    /**
     * Post [id]'s group summary: ongoing while the activity is live, and once it has [ended] timing out no later than
     * the activity, since Android cancels a summary's children with it. An update leaves it, since Android sheds an
     * app's updates beyond five a second. It is the group's, not the send's: a refusal of it leaves the activity to
     * the system's bundle, and the send stands.
     */
    private fun summary(
        context: Context,
        channel: String,
        id: String,
        group: String,
        visibility: Int,
        smallIcon: Int,
        title: CharSequence?,
        ended: Long?,
        now: Long,
        instance: String,
        mark: Long = 0L,
    ) {
        val summary = Notification.Builder(context, channel)
            .setSmallIcon(smallIcon)
            .setContentTitle(title)
            .setContentIntent(tapIntent(context, id, null, instance, "summary", ended = ended, mark = mark))
            .setVisibility(visibility)
            .setGroup(group)
            .setGroupSummary(true)
            .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
            .setOngoing(ended == null)
        if (ended != null) summary.setTimeoutAfter(ended - now)
        try {
            manager(context).notify(id, SUMMARY, summary.build())
        } catch (e: RuntimeException) {
            Log.w(TAG, "activity $id's group summary: $e")
        }
    }

    /** List what the shade shows, by [Exact.activities], and wait for the next deadline: an activity reads `promoted`
     * when its posted notification carries `FLAG_PROMOTED_ONGOING`, the system's word, not the request's. */
    private fun report(context: Context) {
        val now = System.currentTimeMillis()
        val states = states(context)
        val metaStore = metaPrefs(context)
        val list = JSONArray()
        var next = Long.MAX_VALUE
        val active = manager(context).activeNotifications

        // Require a valid per-start INSTANCE UUID on enumeration (pre-1.0 rule); clean up any orphaned child lacking one.
        val activeKeys = HashSet<String>()
        for (posted in active) {
            val tag = posted.tag ?: continue
            if (posted.id == ID) {
                val inst = posted.notification.extras.getString(INSTANCE)
                if (ActivityStyles.isValidInstance(inst)) {
                    activeKeys.add("$tag:$inst")
                } else if (pending[tag] == null) {
                    val extras = posted.notification.extras
                    val owned = posted.notification.group?.startsWith(GROUP_PREFIX) == true ||
                        extras.containsKey(KIND) || extras.containsKey(POST) ||
                        states.contains(tag) || (!tag.startsWith("_") && metaStore.contains(tag))
                    if (owned) {
                        cancel(context, tag)
                        forget(context, tag)
                    }
                }
            }
        }
        val persistedDismissed = readDismissedSet(context)
        val dismissedKeys: Set<String> = if (persistedDismissed.isNotEmpty()) {
            val pruned = persistedDismissed.filterTo(LinkedHashSet()) { it in activeKeys }
            if (pruned.size != persistedDismissed.size) writeDismissedSet(context, pruned, activeKeys)
            pruned
        } else {
            emptySet()
        }

        // Cancel any still-posted child matching a durable dismissal (e.g. crash between dismissAndForgetSync and cancel)
        // so a summary-less ongoing child is never stranded in the shade.
        for (posted in active) {
            val tag = posted.tag ?: continue
            if (posted.id == ID && pending[tag] == null) {
                val inst = posted.notification.extras.getString(INSTANCE)
                if (ActivityStyles.isValidInstance(inst) && "$tag:$inst" in dismissedKeys) {
                    cancel(context, tag)
                }
            }
        }

        val shown = active.filter { posted ->
            val tag = posted.tag
            val inst = posted.notification.extras.getString(INSTANCE)
            posted.id == ID && tag != null && ActivityStyles.isValidInstance(inst) &&
                (pending[tag] == null || pending[tag]?.extras != null) &&
                "$tag:$inst" !in dismissedKeys
        }
        val reportedIds = HashSet<String>()
        shown.sortedBy { it.notification.extras.getLong(STARTED) }.forEach { posted ->
            val extras = posted.notification.extras
            val kind = extras.getString(KIND)
            val inst = extras.getString(INSTANCE).orEmpty()
            val postedMark = extras.getLong(POST, 0L)
            val (reconciledState, meta) = reconcileDisplayedPost(context, posted.tag, inst, postedMark)
            if (kind == null || reconciledState == null || meta == null) {
                // Never leave an unenumerable or metadata-orphaned ongoing child stranded in the shade.
                if (pending[posted.tag] == null) { cancel(context, posted.tag); forget(context, posted.tag) }
                return@forEach
            }
            if (pending[posted.tag] == null) {
                val keep = keepMarks(postedMark, meta)
                if (keep.isNotEmpty()) pruneTapIntents(posted.tag, keep)
            }
            val savedState = reconciledState
            val stale = extras.getLong(STALE, 0)
            val ended = extras.getLong(ENDED, 0)
            if (ended != 0L && ended <= now) {
                if (pending[posted.tag] == null) { cancel(context, posted.tag); forget(context, posted.tag) }
                return@forEach
            }
            for (at in listOf(stale, ended)) if (at > now) next = minOf(next, at)
            if (pending[posted.tag] == null && meta.pendingPosts.isNotEmpty()) {
                next = minOf(next, now + PENDING_RECONCILE_MS)
            }
            val state = when {
                ended != 0L -> "ended"
                stale != 0L && stale <= now -> "stale"
                else -> "active"
            }
            val promoted = Build.VERSION.SDK_INT >= 36 && posted.notification.flags and Notification.FLAG_PROMOTED_ONGOING != 0
            // An end's summary update the system shed, which a completed progress is not, would outlive the activity.
            val head = active.firstOrNull { it.id == SUMMARY && it.tag == posted.tag }?.notification
            val group = posted.notification.group ?: groupKey(posted.tag, inst)
            if (pending[posted.tag] == null && ended > now && head != null && head.flags and Notification.FLAG_ONGOING_EVENT != 0) {
                summary(context, posted.notification.channelId, posted.tag, group, posted.notification.visibility, icon(context, rows(context)[kind]?.icon), extras.getCharSequence(Notification.EXTRA_TITLE), ended, now, inst, postedMark)
            }
            val tokenValue: Any = if (ended == 0L && !meta.ended && meta.token != null) meta.token else JSONObject.NULL
            reportedIds.add(posted.tag)
            list.put(
                JSONObject()
                    .put("id", posted.tag)
                    .put("kind", kind)
                    .put("state", savedState)
                    .put("activityState", state)
                    .put("token", tokenValue)
                    .put("promoted", promoted),
            )
        }
        // Include in-flight starts not yet visible in Android's shade so logout enumeration can end them immediately.
        pending.entries.sortedBy { it.value.extras?.getLong(STARTED) ?: 0L }.forEach { (id, op) ->
            val extras = op.extras ?: return@forEach
            if (id in reportedIds) return@forEach
            val inst = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() } ?: return@forEach
            if ("$id:$inst" in dismissedKeys) return@forEach
            val kind = extras.getString(KIND) ?: return@forEach
            val savedState = states.getString(id, null) ?: op.stateJson ?: return@forEach
            val ended = extras.getLong(ENDED, 0L)
            if (ended != 0L && ended <= now) return@forEach
            val meta = readMeta(context, id, inst)
            val tokenValue: Any = if (ended == 0L && meta?.ended != true && meta?.token != null) meta.token else JSONObject.NULL
            reportedIds.add(id)
            list.put(
                JSONObject()
                    .put("id", id)
                    .put("kind", kind)
                    .put("state", savedState)
                    .put("activityState", if (ended != 0L) "ended" else "active")
                    .put("token", tokenValue)
                    .put("promoted", false),
            )
        }
        // Keep and enumerate crash-retained starts within PENDING_POST_TTL_MS whose initial post has not yet surfaced
        // in activeNotifications so logout/sign-out flows can immediately end them before Android displays the child.
        val pendingStartGrace = HashSet<String>()
        val graceStarts = metaStore.all.keys
            .filter { !it.startsWith("_") && it !in reportedIds && it !in pending }
            .mapNotNull { id ->
                val meta = readMeta(context, id, expectedInstance = null) ?: return@mapNotNull null
                if (meta.pendingStartAtMs > 0L &&
                    now - meta.pendingStartAtMs in 0 until PENDING_POST_TTL_MS &&
                    "$id:${meta.instance}" !in persistedDismissed
                ) id to meta else null
            }
            .sortedBy { it.second.pendingStartAtMs }
        for ((id, meta) in graceStarts) {
            pendingStartGrace.add(id)
            next = minOf(next, now + PENDING_RECONCILE_MS, meta.pendingStartAtMs + PENDING_POST_TTL_MS)
            val savedState = states.getString(id, null)
            val graceKind = meta.kind
            if (graceKind != null && savedState != null) {
                val tokenValue: Any = if (!meta.ended && meta.token != null) meta.token else JSONObject.NULL
                reportedIds.add(id)
                list.put(
                    JSONObject()
                        .put("id", id)
                        .put("kind", graceKind)
                        .put("state", savedState)
                        .put("activityState", "active")
                        .put("token", tokenValue)
                        .put("promoted", false),
                )
            }
        }
        val kept = reportedIds + pending.keys + pendingStartGrace
        // Cancel orphaned summaries (including base-version `group == tag` summaries) before pruning persisted IDs so
        // an interrupted upgrade cleanup can still recognize and cancel them on retry.
        val persistedIds = states.all.keys.toSet()
        active.filter {
            it.id == SUMMARY && it.tag != null &&
                ActivityStyles.isExactSummary(it.notification, it.tag, GROUP_PREFIX, persistedIds) &&
                it.tag !in kept
        }.forEach { manager(context).cancel(it.tag, SUMMARY) }
        states.all.keys.filter { it !in kept }.takeIf { it.isNotEmpty() }?.let { gone ->
            states.edit().apply { gone.forEach { remove(it) } }.apply()
        }
        metaStore.all.keys.filter { !it.startsWith("_") && it !in kept }.takeIf { it.isNotEmpty() }?.let { gone ->
            metaStore.edit().apply { gone.forEach { remove(it) } }.apply()
        }
        tapIntents.keys.filter { it !in kept }.forEach { cancelTapIntents(it) }
        main.removeCallbacks(deadline)
        if (next != Long.MAX_VALUE) main.postDelayed(deadline, next - now + 1)
        val canPostPromoted = Build.VERSION.SDK_INT >= 36 && runCatching { manager(context).canPostPromotedNotifications() }.getOrDefault(false)
        Exact.activities(
            JSONObject()
                .put("activities", list)
                .put("frequentPushesEnabled", false)
                .put("canPostPromotedNotifications", canPostPromoted)
                .toString(),
        )
    }
}
