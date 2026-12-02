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
    /** Unique per-start token guarding against stale dismiss broadcasts and cross-account taps. */
    private const val INSTANCE = "dev.exact.activity.instance"
    private const val ACCOUNT_GEN = "dev.exact.activity.accountGen"
    private const val META_ACCOUNT_GEN = "_account_generation"
    private const val META_DISMISSED = "_dismissed_instances"
    private const val MAX_PERSISTED_DISMISSED = 64
    private const val MAX_PINNED_SCHEMA_BYTES = 64 * 1024
    private const val PUSH_HANDOFF_GRACE_SECONDS = 2L

    @Volatile var application: Context? = null
    private val main by lazy { Handler(Looper.getMainLooper()) }

    /** A send's post, or its cancel when [extras] is null, that the shade may not show yet. Main thread only. */
    private class Pending(
        val mark: Long,
        val extras: Bundle?,
        val accountGen: Long,
        var ticket: Long? = null,
        val stateJson: String? = null,
        val commitMeta: ActivityMeta? = null,
        val summaryUpdate: (() -> Unit)? = null,
        var retry: Runnable? = null,
        var cancelledBySignOut: Boolean = false,
    )
    private val pending = HashMap<String, Pending>()

    /** Tracked tap PendingIntents per activity id with accountGen so cancel/dismiss/sign-out can revoke them. */
    private val tapIntents = HashMap<String, MutableSet<Pair<Long, PendingIntent>>>()

    private val random = SecureRandom()

    internal var sdkIntOverride: Int? = null
    internal var nativeStyles: ActivityStyles.NativeStyles = ActivityStyles.PlatformNativeStyles

    private fun sdkInt(): Int = sdkIntOverride ?: Build.VERSION.SDK_INT

    internal fun resetForTests() {
        pending.clear()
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

    private data class ActivityMeta(
        val instance: String,
        val token: String?,
        val root: String?,
        val shape: String?,
        val seq: Long?,
        val accountGen: Long = 0L,
        val ended: Boolean = false,
        val endedUntil: Long? = null,
        val schemaJson: String? = null,
    )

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
        val list = JSONArray(text)
        (0 until list.length()).associate { i ->
            val row = list.getJSONObject(i)
            val android = row.getJSONObject("android")
            val field = { key: String -> android.optNonEmptyString(key) }
            val kind = row.getString("kind")
            val actionsArray = android.optJSONArray("actions")
            val actions = if (actionsArray == null) emptyList() else List(minOf(3, actionsArray.length())) { j ->
                val a = actionsArray.getJSONObject(j)
                Action(
                    title = a.getString("title"),
                    url = a.optNonEmptyString("url"),
                    urlField = a.optNonEmptyString("urlField"),
                    dismiss = a.optBoolean("dismiss", false),
                    icon = a.optNonEmptyString("icon"),
                )
            }
            kind to Row(
                kind = kind,
                channel = android.optNonEmptyString("channel") ?: Channels.DEFAULT,
                title = android.getString("title"),
                text = field("text"),
                progress = field("progress"),
                chip = field("chip"),
                time = field("when"),
                subText = field("subText"),
                indeterminate = field("indeterminate"),
                segments = field("segments"),
                points = field("points"),
                metrics = field("metrics"),
                url = field("url"),
                largeIcon = field("largeIcon"),
                category = field("category"),
                chronometer = android.optNonEmptyString("chronometer") ?: "auto",
                visibility = android.optNonEmptyString("visibility") ?: "private",
                styledByProgress = android.optBoolean("styledByProgress", true),
                icon = field("icon"),
                trackerIcon = field("trackerIcon"),
                startIcon = field("startIcon"),
                endIcon = field("endIcon"),
                actions = actions,
                push = row.optBoolean("push", false),
            )
        }.also { rows = it }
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
            op.ticket = ticket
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
        val id = data["id"]?.takeIf(::isSafeActivityId) ?: return true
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
                        try {
                            done.await(PUSH_HANDOFF_GRACE_SECONDS, TimeUnit.SECONDS)
                        } catch (_: InterruptedException) {
                            Thread.currentThread().interrupt()
                        }
                    }
                }
            }
        }
        return true
    }

    /**
     * Advance the account generation and cancel all pending and active Live Updates (including in-flight starts not
     * yet visible in Android's shade) and their tap PendingIntents on sign-out.
     */
    fun onSignOut(context: Context) {
        val app = context.applicationContext
        val prefs = metaPrefs(app)
        val signOutGen = prefs.getLong(META_ACCOUNT_GEN, 0L) + 1L
        prefs.edit().putLong(META_ACCOUNT_GEN, signOutGen).commit()
        val clear = Runnable {
            val activeNow = manager(app).activeNotifications
            val toCancel = LinkedHashSet<Pair<String, String?>>()
            val survivingIds = HashSet<String>()
            val pendingIter = pending.entries.iterator()
            while (pendingIter.hasNext()) {
                val (id, op) = pendingIter.next()
                if (op.accountGen >= signOutGen) {
                    survivingIds.add(id)
                    continue
                }
                op.cancelledBySignOut = true
                op.retry?.let(main::removeCallbacks)
                toCancel.add(id to op.extras?.getString(INSTANCE))
                op.ticket?.let { t ->
                    if (Exact.live) {
                        Exact.activities(
                            JSONObject().put("ticket", t).put("status", 400)
                                .put("error", "activity cancelled on sign-out").toString(),
                        )
                    }
                }
                pendingIter.remove()
            }
            for (posted in activeNow) {
                val tag = posted.tag ?: continue
                if (posted.id == ID) {
                    val gen = posted.notification.extras.getLong(ACCOUNT_GEN, 0L)
                    if (gen >= signOutGen) {
                        survivingIds.add(tag)
                    } else {
                        toCancel.add(tag to posted.notification.extras.getString(INSTANCE))
                    }
                }
            }
            for ((id, inst) in toCancel) {
                if (!inst.isNullOrEmpty()) markDismissed(app, id, inst)
                if (id !in survivingIds) {
                    cancel(app, id, maxAccountGenExclusive = signOutGen)
                    forget(app, id)
                }
            }
            // Cancel any remaining orphaned group summaries and tracked tap PendingIntents from prior generations.
            for (posted in activeNow) {
                val tag = posted.tag ?: continue
                if (posted.id == SUMMARY && posted.notification.group?.startsWith(GROUP_PREFIX) == true && tag !in survivingIds) {
                    manager(app).cancel(tag, SUMMARY)
                }
            }
            cancelStaleTapIntents(signOutGen)
            // Clear persisted state/metadata belonging to signed-out generations without touching any newer account.
            val staleStateKeys = states(app).all.keys.filter { key ->
                key !in survivingIds && (readMeta(app, key, null)?.accountGen ?: 0L) < signOutGen
            }
            if (staleStateKeys.isNotEmpty()) {
                states(app).edit().apply { staleStateKeys.forEach { remove(it) } }.apply()
            }
            val staleMetaKeys = prefs.all.keys.filter { key ->
                !key.startsWith("_") && key !in survivingIds && (readMeta(app, key, null)?.accountGen ?: 0L) < signOutGen
            }
            if (staleMetaKeys.isNotEmpty()) {
                prefs.edit().apply { staleMetaKeys.forEach { remove(it) } }.apply()
            }
            if (application != null && Exact.live) report(app)
        }
        if (Looper.myLooper() == Looper.getMainLooper()) clear.run() else main.post(clear)
    }

    /**
     * Validate a Live Update tap intent before [ExactActivity] navigates to its URL: drops taps belonging to expired,
     * immediately ended, dismissed, or prior-account activities (while allowing taps on still-visible kept-ended
     * notifications until their `endedUntil` deadline passes) and removes the internal validation extras.
     */
    internal fun acceptTap(context: Context, intent: Intent): Boolean {
        val id = intent.getStringExtra(EXTRA_ID) ?: return true
        val inst = intent.getStringExtra(INSTANCE)
        val gen = intent.getLongExtra(ACCOUNT_GEN, -1L)
        val intentEnded = intent.getLongExtra(ENDED, 0L)
        intent.removeExtra(EXTRA_ID)
        intent.removeExtra(INSTANCE)
        intent.removeExtra(ACCOUNT_GEN)
        intent.removeExtra(ENDED)
        if (inst.isNullOrEmpty() || gen < 0L) return false
        val now = System.currentTimeMillis()
        // Reject expired kept-ended taps directly from the intent extra even if the process died before settle wrote meta.
        if (intentEnded != 0L && now >= intentEnded) return false
        val app = context.applicationContext
        val currentGen = currentAccountGeneration(app)
        if (gen != currentGen) return false
        if (isDismissedInstance(app, id, inst)) return false
        val meta = readMeta(app, id, inst) ?: return false
        if (meta.accountGen != currentGen) return false
        if (meta.ended) {
            val until = meta.endedUntil ?: return false
            if (now >= until) return false
        }
        val liveExtras = active(app, id)?.notification?.extras?.takeIf { it.getString(INSTANCE) == inst }
        val liveEnded = liveExtras?.getLong(ENDED, 0L) ?: 0L
        if (liveEnded != 0L && now >= liveEnded) return false
        return true
    }

    private fun pendingFor(id: String, instance: String): Pending? =
        pending[id]?.takeIf { !it.cancelledBySignOut && it.extras?.getString(INSTANCE) == instance }

    private fun executePushOnMain(
        app: Context,
        command: String,
        id: String,
        data: Map<String, String>,
        pushToken: String,
        pushSeq: Long?,
        parsedState: JSONObject?,
    ) {
        val (row, extras) = existing(app, id)
        if (!row.push) return
        if (extras.getLong(ENDED, 0) != 0L) return
        val instance = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() } ?: return
        val currentGen = currentAccountGeneration(app)
        if (extras.getLong(ACCOUNT_GEN, 0L) != currentGen) return
        val meta = readMeta(app, id, instance) ?: return
        if (meta.accountGen != currentGen || meta.ended) return
        val expectedToken = meta.token ?: return
        if (!MessageDigest.isEqual(expectedToken.toByteArray(Charsets.UTF_8), pushToken.toByteArray(Charsets.UTF_8))) return
        val pendingOp = pendingFor(id, instance)
        if (pendingOp?.commitMeta?.ended == true) return
        // Compare against both persisted meta.seq and any uncommitted in-flight settle sequence.
        val effectiveSeq = listOfNotNull(meta.seq, pendingOp?.commitMeta?.seq).maxOrNull()
        if (effectiveSeq != null && (pushSeq == null || pushSeq <= effectiveSeq)) return

        val rawPolicy = data["policy"] ?: "default"
        val policy: Any = rawPolicy.toLongOrNull() ?: rawPolicy
        val immediateEndNow = command == "end" &&
            (policy == "immediate" || (policy is Number && policy.toLong() <= System.currentTimeMillis()))
        // Immediate end posts no state and uses no assets or schemas; always cancel an authenticated live notification.
        if (immediateEndNow) {
            markDismissed(app, id, instance)
            val op = Pending(System.nanoTime(), null, accountGen = currentGen)
            pending[id] = op
            cancel(app, id)
            forget(app, id)
            settlePush(app, id, op, SHOWN_TRIES)
            return
        }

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
                val state = sanitizeRemoteState(row, raw, pinnedSchema) ?: return
                val alert = data["alert"]?.takeIf { it.isNotEmpty() }
                val stale = data["stale"]?.toLongOrNull()
                val nextMeta = if (pushSeq != null) baseMeta.copy(seq = pushSeq) else baseMeta
                update(
                    app, id, state, alert, stale,
                    assetRoot = effectiveRoot, allowAppStorage = false,
                    schema = pinnedSchema, commitMeta = nextMeta,
                )
            }
            "end" -> {
                val state = if (parsedState != null) {
                    if (pushShape != null && pushShape != expectedShape) return
                    if (!ActivityStyles.conformsSchema(parsedState, pinnedSchema)) return
                    sanitizeRemoteState(row, parsedState, pinnedSchema) ?: return
                } else {
                    (pendingOp?.stateJson ?: states(app).getString(id, null))
                        ?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
                }
                end(
                    app, id, state, policy,
                    assetRoot = effectiveRoot, allowAppStorage = false,
                    schema = pinnedSchema,
                    commitMeta = baseMeta.copy(token = null, ended = true, seq = pushSeq ?: effectiveSeq),
                )
            }
            else -> return
        }
        val op = pending[id] ?: return
        settlePush(app, id, op, SHOWN_TRIES)
    }

    /** Strip any `app:/` `largeIcon` supplied by a remote push before persisting state so a later local update/end
     * reusing reported state can never open app storage from an untrusted remote path; re-validates against [schema]. */
    private fun sanitizeRemoteState(row: Row, state: JSONObject, schema: JSONObject?): JSONObject? {
        val field = row.largeIcon ?: return state
        val value = state.optNullable(field) as? String ?: return state
        if (!value.trimStart().startsWith("app:/")) return state
        val sanitized = JSONObject(state.toString()).apply {
            if (ActivityStyles.schemaFieldAllowsNull(schema, field)) put(field, JSONObject.NULL) else put(field, "")
        }
        if (schema != null && !ActivityStyles.conformsSchema(sanitized, schema)) return null
        return sanitized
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
            val gen = currentAccountGeneration(app)
            when (intent.action) {
                ACTION_DISMISS -> {
                    markDismissed(app, id, dismissedInstance)
                    val op = Pending(System.nanoTime(), null, accountGen = gen)
                    pending[id] = op
                    cancel(app, id)
                    forget(app, id)
                    settlePush(app, id, op, SHOWN_TRIES)
                }
                ACTION_DISMISSED -> {
                    markDismissed(app, id, dismissedInstance)
                    val op = Pending(System.nanoTime(), null, accountGen = gen)
                    pending[id] = op
                    cancelTapIntents(id)
                    manager(app).cancel(id, SUMMARY)
                    forget(app, id)
                    settlePush(app, id, op, SHOWN_TRIES)
                }
            }
        }
    }

    private fun abortIfSignedOut(context: Context, id: String, op: Pending, own: Pending?): Boolean {
        if (op.accountGen >= currentAccountGeneration(context)) return false
        op.cancelledBySignOut = true
        if (own != null) {
            pending.remove(id)
            if (own.extras != null) {
                own.extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }?.let { markDismissed(context, id, it) }
                cancel(context, id)
                forget(context, id)
            }
        }
        return true
    }

    /**
     * Answer [ticket] once the shade shows [id]'s post [op], or no longer shows [id] for a cancel, then list. A
     * later send to [id] settles this one. A post the shade has not shown after [SHOWN_TRIES] reads is refused, and a
     * start's is cancelled, so no notification outlives an id the app never received.
     */
    private fun settle(context: Context, ticket: Long, id: String, op: Pending, tries: Int) {
        if (op.cancelledBySignOut) return
        val own = pending[id]?.takeIf { it === op }
        if (abortIfSignedOut(context, id, op, own)) {
            if (Exact.live) Exact.activities(JSONObject().put("ticket", ticket).put("status", 400).put("error", "activity cancelled on sign-out").toString())
            return
        }
        val posted = if (own?.extras == null) rawActive(context, id) else active(context, id)
        val shown = own == null || if (own.extras == null) posted == null else posted?.notification?.extras?.getLong(POST) == op.mark
        if (!shown && tries > 0) {
            val next = Runnable { settle(context, ticket, id, op, tries - 1) }
            op.retry = next
            main.postDelayed(next, SHOWN_MS)
            return
        }
        if (own != null) {
            pending.remove(id)
            if (shown && own.extras != null) {
                own.stateJson?.let { states(context).edit().putString(id, it).apply() }
                own.commitMeta?.let { writeMeta(context, id, it) }
                own.summaryUpdate?.invoke()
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
        if (op.cancelledBySignOut) return
        val own = pending[id]?.takeIf { it === op }
        if (abortIfSignedOut(context, id, op, own)) return
        val posted = if (own?.extras == null) rawActive(context, id) else active(context, id)
        val shown = own == null || if (own.extras == null) posted == null else posted?.notification?.extras?.getLong(POST) == op.mark
        if (!shown && tries > 0) {
            val next = Runnable { settlePush(context, id, op, tries - 1) }
            op.retry = next
            main.postDelayed(next, SHOWN_MS)
            return
        }
        if (own != null) {
            pending.remove(id)
            if (shown && own.extras != null) {
                own.stateJson?.let { states(context).edit().putString(id, it).apply() }
                own.commitMeta?.let { writeMeta(context, id, it) }
                own.summaryUpdate?.invoke()
            } else if (!shown && own.extras != null && posted == null) {
                own.extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }?.let { markDismissed(context, id, it) }
                cancel(context, id)
                forget(context, id)
            }
        }
        if (application != null && Exact.live) report(context)
    }

    /** In front again, or the shade closed over the app: the person may have dismissed an activity or changed what
     * Settings allows. */
    fun resumed() {
        val context = application ?: return
        if (rows(context).isNotEmpty()) report(context)
    }

    private fun JSONArray.optNullable(i: Int): Any? = if (i >= length() || isNull(i)) null else get(i)

    private fun JSONObject.optNullable(key: String): Any? = if (!has(key) || isNull(key)) null else get(key)

    private fun JSONObject.optNonEmptyString(key: String): String? =
        (optNullable(key) as? String)?.takeIf { it.isNotEmpty() }

    private fun isSafeActivityId(id: String): Boolean =
        id.isNotEmpty() && id.length <= 128 && id.all {
            it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '.' || it == '_' || it == ':' || it == '-'
        }

    private fun isSafeAppPath(url: String): Boolean =
        url.startsWith("/") && !url.startsWith("//") && url.any { !it.isWhitespace() } &&
            url.none { it.isISOControl() || it == '\u2028' || it == '\u2029' }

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

    private fun currentAccountGeneration(context: Context): Long =
        metaPrefs(context).getLong(META_ACCOUNT_GEN, 0L)

    private fun writeMeta(context: Context, id: String, meta: ActivityMeta) {
        val obj = JSONObject()
            .put("instance", meta.instance)
            .put("accountGen", meta.accountGen)
            .apply {
                if (meta.token != null) put("token", meta.token)
                if (meta.root != null) put("root", meta.root)
                if (meta.shape != null) put("shape", meta.shape)
                if (meta.seq != null) put("seq", meta.seq)
                if (meta.ended) put("ended", true)
                if (meta.endedUntil != null) put("endedUntil", meta.endedUntil)
                if (meta.schemaJson != null) put("schema", meta.schemaJson)
            }
        metaPrefs(context).edit().putString(id, obj.toString()).apply()
    }

    private fun readMeta(context: Context, id: String, expectedInstance: String?): ActivityMeta? {
        val raw = metaPrefs(context).getString(id, null) ?: return null
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return null
        val instance = obj.optNonEmptyString("instance") ?: return null
        if (!expectedInstance.isNullOrEmpty() && instance != expectedInstance) return null
        val seq = if (obj.has("seq") && !obj.isNull("seq")) runCatching { obj.getLong("seq") }.getOrNull() else null
        val endedUntil = if (obj.has("endedUntil") && !obj.isNull("endedUntil")) runCatching { obj.getLong("endedUntil") }.getOrNull() else null
        return ActivityMeta(
            instance = instance,
            token = obj.optNonEmptyString("token"),
            root = obj.optNonEmptyString("root"),
            shape = obj.optNonEmptyString("shape"),
            seq = seq,
            accountGen = obj.optLong("accountGen", 0L),
            ended = obj.optBoolean("ended", false),
            endedUntil = endedUntil,
            schemaJson = obj.optNonEmptyString("schema"),
        )
    }

    private fun resolvePinnedRoot(
        app: Context,
        kind: String,
        meta: ActivityMeta,
        storedShape: String?,
    ): AssetRoot.ResolvedRoot? {
        val pinned: AssetRoot.ResolvedRoot? = when (val spec = meta.root) {
            null -> null
            ROOT_APK -> AssetRoot.ResolvedRoot.Apk
            else -> AssetRoot.verifyOtaDir(app, File(spec))?.let { AssetRoot.ResolvedRoot.Ota(it) }
        }
        if (pinned != null) {
            val shape = expectedShape(app, kind, pinned)
            if (shape != null && (storedShape == null || shape == storedShape)) return pinned
        }
        val presenterLive = Exact.live && (Exact.owner?.booted != false)
        val current = AssetRoot.resolveRoot(app, presenterLive = presenterLive)
        if (current !== AssetRoot.ResolvedRoot.Unknown) {
            val shape = expectedShape(app, kind, current)
            if (shape != null && (storedShape == null || shape == storedShape)) return current
        }
        return null
    }

    private fun groupKey(id: String, instance: String): String = "$GROUP_PREFIX$id:$instance"

    private fun readDismissedSet(context: Context): LinkedHashSet<String> {
        val raw = metaPrefs(context).getString(META_DISMISSED, null) ?: return LinkedHashSet()
        val arr = runCatching { JSONArray(raw) }.getOrNull() ?: return LinkedHashSet()
        return LinkedHashSet<String>(arr.length()).apply {
            for (i in 0 until arr.length()) arr.optString(i).takeIf { it.isNotEmpty() }?.let(::add)
        }
    }

    private fun writeDismissedSet(context: Context, set: Set<String>) {
        val trimmed = if (set.size > MAX_PERSISTED_DISMISSED) set.drop(set.size - MAX_PERSISTED_DISMISSED) else set
        metaPrefs(context).edit().putString(META_DISMISSED, JSONArray(trimmed).toString()).apply()
    }

    private fun markDismissed(context: Context, id: String, instance: String) {
        if (instance.isEmpty()) return
        val set = readDismissedSet(context)
        if (set.add("$id:$instance")) writeDismissedSet(context, set)
    }

    private fun isDismissedInstance(context: Context, id: String, instance: String?): Boolean =
        !instance.isNullOrEmpty() && readDismissedSet(context).contains("$id:$instance")

    private fun forget(context: Context, id: String) {
        states(context).edit().remove(id).apply()
        metaPrefs(context).edit().remove(id).apply()
    }

    private fun rawActive(context: Context, id: String) =
        manager(context).activeNotifications.firstOrNull { it.id == ID && it.tag == id }

    private fun active(context: Context, id: String) =
        rawActive(context, id)?.takeIf {
            val extras = it.notification.extras
            extras.getLong(ACCOUNT_GEN, 0L) == currentAccountGeneration(context) &&
                !isDismissedInstance(context, id, extras.getString(INSTANCE))
        }

    private fun cancelTapIntents(id: String, maxAccountGenExclusive: Long = Long.MAX_VALUE) {
        val set = tapIntents[id] ?: return
        val iter = set.iterator()
        while (iter.hasNext()) {
            val (gen, pi) = iter.next()
            if (gen < maxAccountGenExclusive) {
                runCatching { pi.cancel() }
                iter.remove()
            }
        }
        if (set.isEmpty()) tapIntents.remove(id)
    }

    private fun cancelStaleTapIntents(maxAccountGenExclusive: Long) {
        val mapIter = tapIntents.entries.iterator()
        while (mapIter.hasNext()) {
            val set = mapIter.next().value
            val iter = set.iterator()
            while (iter.hasNext()) {
                val (gen, pi) = iter.next()
                if (gen < maxAccountGenExclusive) {
                    runCatching { pi.cancel() }
                    iter.remove()
                }
            }
            if (set.isEmpty()) mapIter.remove()
        }
    }

    /** The summary first: Android cancels a summary's children with it, so the shade never shows it alone. */
    private fun cancel(context: Context, id: String, maxAccountGenExclusive: Long = Long.MAX_VALUE) {
        cancelTapIntents(id, maxAccountGenExclusive)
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
        val manager = manager(context)
        if (!manager.areNotificationsEnabled()) throw Refused("notifications are off for this app: ask with requestNotificationPermission() first, or the person turns them on in Settings")
        if (manager.getNotificationChannel(row.channel) == null) Channels.ensure(context)
        if (manager.getNotificationChannel(row.channel)?.importance == NotificationManager.IMPORTANCE_NONE) throw Refused("the person turned off channel ${row.channel} in Settings")
        val id = explicitId ?: UUID.randomUUID().toString()
        val now = System.currentTimeMillis()
        val instance = UUID.randomUUID().toString()
        val accountGen = currentAccountGeneration(context)
        val resolvedShape = shape ?: expectedShape(context, kind, assetRoot)
        val pinnedSchemaJson = schema?.toString()?.takeIf { it.toByteArray(Charsets.UTF_8).size <= MAX_PINNED_SCHEMA_BYTES }
        val pushToken = if (row.push) newPushToken() else null
        val meta = ActivityMeta(
            instance = instance,
            token = pushToken,
            root = rootSpec(assetRoot),
            shape = resolvedShape,
            seq = null,
            accountGen = accountGen,
            ended = false,
            schemaJson = pinnedSchemaJson,
        )
        post(
            context, row, id, now, now, instance, accountGen, state,
            alert = null, ended = null, stale = null, first = true,
            shape = resolvedShape, assetRoot = assetRoot, allowAppStorage = allowAppStorage,
            commitMeta = meta,
        )
        writeMeta(context, id, meta)
        return id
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
        commitMeta: ActivityMeta? = null,
    ): String {
        val (row, extras) = existing(context, id)
        val effectiveSchema = schema ?: loadSchema(context, row.kind, assetRoot)
        check(row, state, effectiveSchema)
        if (extras.getLong(ENDED, 0) != 0L) throw Refused("activity $id has ended")
        val instance = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }
            ?: throw Refused("activity $id has no instance token")
        val accountGen = extras.getLong(ACCOUNT_GEN, currentAccountGeneration(context))
        // Preserve any uncommitted push metadata (e.g., seq) if this local update supersedes an in-flight push settle.
        val effectiveCommitMeta = commitMeta ?: pendingFor(id, instance)?.commitMeta
        post(
            context,
            row,
            id,
            System.currentTimeMillis(),
            extras.getLong(STARTED),
            instance,
            accountGen,
            state,
            alert = alert,
            ended = null,
            stale = stale,
            first = false,
            shape = extras.getString(SHAPE),
            assetRoot = assetRoot,
            allowAppStorage = allowAppStorage,
            commitMeta = effectiveCommitMeta,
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
        commitMeta: ActivityMeta? = null,
    ): String {
        val (row, extras) = existing(context, id)
        val effectiveSchema = schema ?: loadSchema(context, row.kind, assetRoot)
        check(row, state, effectiveSchema)
        val now = System.currentTimeMillis()
        val until = when {
            policy == "immediate" -> now
            policy == "default" -> now + KEPT_MS
            policy is Number -> policy.toLong()
            else -> throw Refused("dismissal policy is immediate, default, or Unix milliseconds")
        }
        val inst = extras.getString(INSTANCE)?.takeIf { it.isNotEmpty() }
            ?: throw Refused("activity $id has no instance token")
        val accountGen = extras.getLong(ACCOUNT_GEN, currentAccountGeneration(context))
        if (until > now) {
            val baseMeta = commitMeta ?: pendingFor(id, inst)?.commitMeta ?: readMeta(context, id, inst)
            val nextMeta = baseMeta?.copy(token = null, ended = true, endedUntil = until)
            post(
                context,
                row,
                id,
                now,
                extras.getLong(STARTED),
                inst,
                accountGen,
                state,
                alert = null,
                ended = until,
                stale = null,
                first = false,
                shape = extras.getString(SHAPE),
                assetRoot = assetRoot,
                allowAppStorage = allowAppStorage,
                commitMeta = nextMeta,
            )
        } else {
            markDismissed(context, id, inst)
            pending[id] = Pending(System.nanoTime(), null, accountGen = accountGen)
            cancel(context, id)
            forget(context, id)
        }
        return id
    }

    /** [id]'s row and its post's extras: this process's latest send to it, else the shade's. */
    private fun existing(context: Context, id: String): Pair<Row, Bundle> {
        val currentGen = currentAccountGeneration(context)
        val sent = pending[id]?.takeIf { !it.cancelledBySignOut && it.accountGen == currentGen }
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
        if (state.optNullable(row.title) !is String) throw Refused("activity ${row.kind}'s state has no string ${row.title}, which its notification's title shows")
        val stringFields = listOfNotNull(row.text, row.subText, row.chip, row.url, row.largeIcon) + row.actions.mapNotNull { it.urlField }
        for (field in stringFields) {
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field) ?: continue
            if (value !is String) throw Refused("activity ${row.kind}'s $field is not a string")
        }
        for (field in listOfNotNull(row.progress, row.time)) {
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field) ?: continue
            if (value !is Number) throw Refused("activity ${row.kind}'s $field is not a number")
        }
        row.indeterminate?.let { field ->
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field)
            if (value != null && value !is Boolean) throw Refused("activity ${row.kind}'s $field is not a boolean")
        }
        row.segments?.let { field ->
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field)
            if (value == null) {
                if (!ActivityStyles.schemaFieldAllowsNull(schema, field)) {
                    throw Refused("activity ${row.kind}'s $field is required and cannot be null")
                }
            } else {
                if (value !is JSONArray) throw Refused("activity ${row.kind}'s $field is not a list")
                for (i in 0 until value.length()) {
                    val item = value.optNullable(i) as? JSONObject
                        ?: throw Refused("activity ${row.kind}'s $field[$i] is not a record")
                    val len = item.optNullable("length") as? Number
                    if (len == null || !len.toDouble().isFinite() || len.toDouble() <= 0.0) {
                        throw Refused("activity ${row.kind}'s $field[$i].length must be a positive number")
                    }
                    val color = item.optNullable("color")
                    if (color != null && color !is String) {
                        throw Refused("activity ${row.kind}'s $field[$i].color must be a string")
                    }
                }
            }
        }
        row.points?.let { field ->
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field)
            if (value == null) {
                if (!ActivityStyles.schemaFieldAllowsNull(schema, field)) {
                    throw Refused("activity ${row.kind}'s $field is required and cannot be null")
                }
            } else {
                if (value !is JSONArray) throw Refused("activity ${row.kind}'s $field is not a list")
                for (i in 0 until value.length()) {
                    val item = value.optNullable(i) as? JSONObject
                        ?: throw Refused("activity ${row.kind}'s $field[$i] is not a record")
                    val pos = item.optNullable("position") as? Number
                    if (pos == null || !pos.toDouble().isFinite() || pos.toDouble() < 0.0) {
                        throw Refused("activity ${row.kind}'s $field[$i].position must be a non-negative number")
                    }
                    val color = item.optNullable("color")
                    if (color != null && color !is String) {
                        throw Refused("activity ${row.kind}'s $field[$i].color must be a string")
                    }
                }
            }
        }
        row.metrics?.let { field ->
            if (!state.has(field)) throw Refused("activity ${row.kind}'s state has no field $field")
            val value = state.optNullable(field)
            if (value == null) {
                if (!ActivityStyles.schemaFieldAllowsNull(schema, field)) {
                    throw Refused("activity ${row.kind}'s $field is required and cannot be null")
                }
            } else {
                if (value !is JSONArray) throw Refused("activity ${row.kind}'s $field is not a list")
                for (i in 0 until value.length()) {
                    val item = value.optNullable(i) as? JSONObject
                        ?: throw Refused("activity ${row.kind}'s $field[$i] is not a record")
                    if (item.optNullable("label") !is String || item.optNullable("value") !is String) {
                        throw Refused("activity ${row.kind}'s $field[$i] must have string label and value")
                    }
                }
            }
        }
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
        accountGen: Long,
        state: JSONObject,
        alert: String?,
        ended: Long?,
        stale: Long?,
        first: Boolean,
        shape: String? = null,
        assetRoot: AssetRoot.ResolvedRoot = AssetRoot.resolveRoot(context, presenterLive = true),
        allowAppStorage: Boolean = true,
        commitMeta: ActivityMeta? = null,
    ) {
        val text = { field: String? -> field?.let { state.optNullable(it) as? String } }
        val number = { field: String? -> field?.let { state.optNullable(it) as? Number }?.toDouble()?.takeIf { it.isFinite() } }
        val bool = { field: String? -> field?.let { state.optNullable(it) as? Boolean } }
        val mark = System.nanoTime()
        val visibility = ActivityStyles.visibilityOf(row.visibility)
        val group = groupKey(id, instance)
        val extras = Bundle().apply {
            putString(KIND, row.kind)
            if (!shape.isNullOrEmpty()) putString(SHAPE, shape)
            putLong(STARTED, started)
            putString(INSTANCE, instance)
            putLong(ACCOUNT_GEN, accountGen)
            putLong(POST, mark)
            if (ended != null) putLong(ENDED, ended)
            if (stale != null) putLong(STALE, stale)
            if (ended == null) putBoolean(Notification.EXTRA_REQUEST_PROMOTED_ONGOING, true)
        }
        val smallIcon = icon(context, row.icon)
        val builder = Notification.Builder(context, row.channel)
            .setSmallIcon(smallIcon)
            .setContentTitle(text(row.title))
            .setContentIntent(tapIntent(context, id, text(row.url), instance, accountGen, ended = ended))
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
                if (!isSafeAppPath(targetUrl)) continue
                tapIntent(context, id, targetUrl, instance, accountGen, "action/$index", requireUrl = true, ended = ended) ?: continue
            }
            val actionIcon = action.icon?.takeIf { it.startsWith("symbol:") }?.let {
                iconFromSpec(context, it, maxPx = 48, assetRoot = assetRoot, allowAppStorage = false)
            }
            builder.addAction(Notification.Action.Builder(actionIcon, action.title, actionPending).build())
        }

        manager(context).notify(id, ID, builder.build())
        val stateJson = state.toString()
        val summaryTitle = text(row.title)
        val keptEndSummary: (() -> Unit)? = if (ended != null) {
            {
                val settleNow = System.currentTimeMillis()
                if (ended > settleNow) summary(context, row.channel, id, group, visibility, smallIcon, summaryTitle, ended, settleNow, instance, accountGen)
                else { cancel(context, id); forget(context, id) }
            }
        } else null
        if (first) {
            states(context).edit().putString(id, stateJson).apply()
            pending[id] = Pending(mark, extras, accountGen = accountGen, stateJson = stateJson, commitMeta = null)
        } else {
            // Defer committing updated state, metadata (seq / token revocation), and kept-end summary until settle confirms.
            pending[id] = Pending(mark, extras, accountGen = accountGen, stateJson = stateJson, commitMeta = commitMeta, summaryUpdate = keptEndSummary)
        }
        if (first) summary(context, row.channel, id, group, visibility, smallIcon, summaryTitle, null, now, instance, accountGen)
    }

    private fun tapIntent(
        context: Context,
        id: String,
        url: String?,
        instance: String,
        accountGen: Long,
        suffix: String = "tap",
        requireUrl: Boolean = false,
        ended: Long? = null,
    ): PendingIntent? {
        val intent = if (!url.isNullOrEmpty() && isSafeAppPath(url)) {
            Activations.intent(context, "activities", "navigate", JSONArray(), url)
        } else if (requireUrl) {
            return null
        } else {
            context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        }
        intent.putExtra(EXTRA_ID, id)
            .putExtra(INSTANCE, instance)
            .putExtra(ACCOUNT_GEN, accountGen)
            .apply { if (ended != null) putExtra(ENDED, ended) }
            .setIdentifier("activity:$id/$suffix/$instance")
        val pendingIntent = PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        tapIntents.getOrPut(id) { LinkedHashSet() }.add(accountGen to pendingIntent)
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
        accountGen: Long,
    ) {
        val summary = Notification.Builder(context, channel)
            .setSmallIcon(smallIcon)
            .setContentTitle(title)
            .setContentIntent(tapIntent(context, id, null, instance, accountGen, "summary", ended = ended))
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
        val currentGen = currentAccountGeneration(context)
        val list = JSONArray()
        var next = Long.MAX_VALUE
        val active = manager(context).activeNotifications

        // Prune persisted dismissed-instance entries once Android removes those notifications from the shade.
        val activeKeys = HashSet<String>()
        for (posted in active) {
            val tag = posted.tag ?: continue
            if (posted.id == ID) {
                val inst = posted.notification.extras.getString(INSTANCE)
                if (!inst.isNullOrEmpty()) activeKeys.add("$tag:$inst")
                if (posted.notification.extras.getLong(ACCOUNT_GEN, 0L) != currentGen) {
                    if (pending[tag]?.accountGen != currentGen) {
                        cancel(context, tag, maxAccountGenExclusive = currentGen)
                    }
                }
            }
        }
        val persistedDismissed = readDismissedSet(context)
        val dismissedKeys: Set<String> = if (persistedDismissed.isNotEmpty()) {
            val pruned = persistedDismissed.filterTo(LinkedHashSet()) { it in activeKeys }
            if (pruned.size != persistedDismissed.size) writeDismissedSet(context, pruned)
            pruned
        } else {
            emptySet()
        }

        val shown = active.filter { posted ->
            val tag = posted.tag
            val inst = posted.notification.extras.getString(INSTANCE)
            val gen = posted.notification.extras.getLong(ACCOUNT_GEN, 0L)
            posted.id == ID && tag != null && gen == currentGen &&
                (pending[tag] == null || pending[tag]?.extras != null) &&
                (inst.isNullOrEmpty() || "$tag:$inst" !in dismissedKeys)
        }
        val reportedIds = HashSet<String>()
        shown.sortedBy { it.notification.extras.getLong(STARTED) }.forEach { posted ->
            val extras = posted.notification.extras
            val kind = extras.getString(KIND) ?: return@forEach
            val savedState = states.getString(posted.tag, null) ?: return@forEach
            val stale = extras.getLong(STALE, 0)
            val ended = extras.getLong(ENDED, 0)
            if (ended != 0L && ended <= now) {
                if (pending[posted.tag] == null) { cancel(context, posted.tag); forget(context, posted.tag) }
                return@forEach
            }
            for (at in listOf(stale, ended)) if (at > now) next = minOf(next, at)
            val state = when {
                ended != 0L -> "ended"
                stale != 0L && stale <= now -> "stale"
                else -> "active"
            }
            val promoted = Build.VERSION.SDK_INT >= 36 && posted.notification.flags and Notification.FLAG_PROMOTED_ONGOING != 0
            // An end's summary update the system shed, which a completed progress is not, would outlive the activity.
            val head = active.firstOrNull { it.id == SUMMARY && it.tag == posted.tag }?.notification
            val inst = extras.getString(INSTANCE).orEmpty()
            val group = posted.notification.group ?: groupKey(posted.tag, inst)
            if (pending[posted.tag] == null && ended > now && head != null && head.flags and Notification.FLAG_ONGOING_EVENT != 0) {
                summary(context, posted.notification.channelId, posted.tag, group, posted.notification.visibility, icon(context, rows(context)[kind]?.icon), extras.getCharSequence(Notification.EXTRA_TITLE), ended, now, inst, currentGen)
            }
            val meta = readMeta(context, posted.tag, inst)
            val tokenValue: Any = if (ended == 0L && meta?.token != null && meta.accountGen == currentGen) meta.token else JSONObject.NULL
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
            if (id in reportedIds || extras.getLong(ACCOUNT_GEN, 0L) != currentGen) return@forEach
            val inst = extras.getString(INSTANCE)
            if (!inst.isNullOrEmpty() && "$id:$inst" in dismissedKeys) return@forEach
            val kind = extras.getString(KIND) ?: return@forEach
            val savedState = states.getString(id, null) ?: op.stateJson ?: return@forEach
            val ended = extras.getLong(ENDED, 0L)
            if (ended != 0L && ended <= now) return@forEach
            val meta = readMeta(context, id, inst)
            val tokenValue: Any = if (ended == 0L && meta?.token != null && meta.accountGen == currentGen) meta.token else JSONObject.NULL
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
        // The state, private metadata, and summary of an activity the shade no longer shows, nor a send of this process is about to.
        val kept = reportedIds + pending.keys
        states.all.keys.filter { it !in kept }.takeIf { it.isNotEmpty() }?.let { gone ->
            states.edit().apply { gone.forEach { remove(it) } }.apply()
        }
        metaStore.all.keys.filter { !it.startsWith("_") && it !in kept }.takeIf { it.isNotEmpty() }?.let { gone ->
            metaStore.edit().apply { gone.forEach { remove(it) } }.apply()
        }
        active.filter {
            it.id == SUMMARY && it.tag != null &&
                it.notification.group?.startsWith(GROUP_PREFIX) == true &&
                it.tag !in kept
        }.forEach { manager(context).cancel(it.tag, SUMMARY) }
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
