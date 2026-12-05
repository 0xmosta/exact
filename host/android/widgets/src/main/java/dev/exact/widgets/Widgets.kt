package dev.exact.widgets

import android.annotation.TargetApi
import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.SizeF
import android.widget.RemoteViews
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The `:widgets` process's one worker (LLP 1126.003 D5): every refresh and render runs on its thread, in order, so a
 * request that arrives while a kind refreshes is served by another refresh after it, never by the earlier read. A
 * broadcast's work is bounded by [DEADLINE] from its receipt: a timer on the main thread finishes the broadcast then if
 * the worker has not.
 */
@TargetApi(31)
internal object Widgets {
    private const val TAG = "exact-widgets"

    /** A broadcast's whole budget, inside Android's 10 seconds. */
    private const val DEADLINE = 8_000L

    /** A refresh's budget from a warm process (WidgetKit's), and the first after a cold start, which loads the library. */
    private const val WARM = 900L
    private const val COLD = 3_000L

    /** The lead under which a render's alarm is set at its instant rather than halfway ([approach]). */
    private const val LAST_LEAD = 60_000.0

    /** The content margin a side, in dp, which the entry is laid out inside (D3). */
    const val INSET = 16f

    private val thread = HandlerThread("exact-widgets").apply { start() }
    private val worker = Handler(thread.looper)
    private val main = Handler(Looper.getMainLooper())
    private val envConfigured = AtomicBoolean(false)
    private var warm = false
    @Volatile private var rejectedGenStamp: String? = null
    /** Configs whose empty-timeline cache clear/persist failed transiently; bounded in-memory set backed by Store markers. */
    private val failedEmptyInvalidations = LinkedHashSet<String>()

    /** Block until all currently queued messages on the widget worker thread finish (unit tests only). */
    internal fun awaitWorkerIdleForTests(timeoutMs: Long = 5_000L) {
        if (Looper.myLooper() == worker.looper) return
        val latch = java.util.concurrent.CountDownLatch(1)
        worker.post { latch.countDown() }
        latch.await(timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
    }

    internal fun postWorkerForTests(action: Runnable) {
        worker.post(action)
    }

    @Volatile internal var renderPlacementForTests: ((Int, Double) -> Double?)? = null

    internal fun runForTests(context: Context, kind: String, refresh: Boolean, ids: IntArray?) {
        run(context, kind, refresh, ids, SystemClock.elapsedRealtime() + DEADLINE)
    }

    private fun shortRetryAt(state: Store.RetryState): Pair<Double, Int> {
        val attempt = state.attempts.coerceIn(0, 8)
        val delay = minOf(EXPIRED_TICK_RETRY_MS * (1L shl attempt), Timeline.RETRY)
        return (System.currentTimeMillis().toDouble() + delay) to (attempt + 1).coerceAtMost(8)
    }

    private fun recordFailedEmpty(key: String) {
        failedEmptyInvalidations.add(key)
        while (failedEmptyInvalidations.size > 64) {
            val it = failedEmptyInvalidations.iterator()
            if (it.hasNext()) { it.next(); it.remove() } else break
        }
    }

    private fun rejectedStampOf(context: Context, gen: Store.DeliveredGeneration): String {
        val f = File(Store.root(context), "generation.json")
        return "${Store.cohort(context)}|${Store.generationKey(gen)}|${f.lastModified()}|${f.length()}"
    }

    private fun effectiveGen(context: Context): Store.DeliveredGeneration? {
        val gen = Store.deliveredGeneration(context) ?: return null
        return if (rejectedGenStamp == rejectedStampOf(context, gen)) null else gen
    }

    private fun markGenRejected(context: Context, gen: Store.DeliveredGeneration) {
        rejectedGenStamp = rejectedStampOf(context, gen)
    }

    private fun handleFailedRestoreRecovery(
        context: Context,
        kind: String,
        provider: String,
        manager: AppWidgetManager,
        allPlaced: IntArray,
        prevRetry: Store.RetryState,
        rowTitle: String?,
        preserveUpcomingRetryAt: Boolean,
        cancelTickWhenEmpty: Boolean = false,
    ) {
        val now = System.currentTimeMillis().toDouble()
        val prevRetryAt = prevRetry.retryAt.takeIf { it.isFinite() && it > 0.0 }
        val preserve = preserveUpcomingRetryAt && prevRetryAt != null
        val (retryAt, nextAttempt) = if (preserve) maxOf(now, prevRetryAt) to prevRetry.attempts else shortRetryAt(prevRetry)
        val savedRetryAt = if (preserve) prevRetryAt else retryAt
        Store.saveRetryState(context, kind, prevRetry.copy(attempts = nextAttempt, forceRefresh = true, retryAt = savedRetryAt))
        if (allPlaced.isEmpty()) {
            if (cancelTickWhenEmpty) cancelAlarm(context, kind)
            scheduleRestoreRetry(context, kind, restoreDrainToken(kind), atMs = retryAt.toLong())
            return
        }
        // Fail closed visually without writing published/instant files that may still belong to pending restore sources.
        for (id in allPlaced) {
            manager.updateAppWidget(id, Inflater.unavailable(context, links(context, kind, provider, id).open(), rowTitle))
        }
        alarm(context, kind, retryAt, forceRefresh = true)
    }

    /** Refresh [kind] (when [refresh]) and render [ids] of it (every placement when null), then finish [pending]. */
    fun request(
        context: Context,
        kind: String,
        refresh: Boolean,
        ids: IntArray?,
        pending: BroadcastReceiver.PendingResult?,
        publishPreview: Boolean = false,
        rearmOnExpiry: Boolean = false,
        refreshOnExpiry: Boolean = false,
    ) {
        enqueue(
            context = context,
            kind = kind,
            pending = pending,
            onExpired = { app ->
                evictIfInvalidated(app, kind, rearmOnExpiry, refreshOnExpiry)
                if (publishPreview && Build.VERSION.SDK_INT >= 35) {
                    schedulePreviewRetry(app, kind, System.currentTimeMillis() + PREVIEW_REARM_MS)
                }
            },
            onDropped = if (publishPreview && Build.VERSION.SDK_INT >= 35) {
                { app -> schedulePreviewRetry(app, kind, System.currentTimeMillis() + PREVIEW_REARM_MS) }
            } else null,
        ) { app, deadline ->
            run(app, kind, refresh, ids, deadline)
            if (publishPreview && Build.VERSION.SDK_INT >= 35) {
                if (deadline - SystemClock.elapsedRealtime() > PREVIEW_BUDGET_MARGIN_MS) {
                    runCatching { updatePreview(app, kind, deadline) }.onFailure { Log.w(TAG, "widget $kind preview: $it") }
                } else {
                    schedulePreviewRetry(app, kind, System.currentTimeMillis() + PREVIEW_DEFER_MS)
                }
            }
        }
    }

    /** Synchronously record widget deletion on the FIFO journal before queueing worker drain so a later `onRestored`
     * cannot overtake an earlier `onDeleted`. Arms a system-server retry alarm synchronously under `restoreLock`. */
    fun deleted(
        context: Context,
        kind: String?,
        ids: IntArray,
        pending: BroadcastReceiver.PendingResult?,
        token: String? = null,
    ) {
        val copy = ids.copyOf()
        val opToken = token ?: java.util.UUID.randomUUID().toString()
        enqueueJournalOp(
            context, kind, "deleted", opToken, pending,
            wakePlaced = token != null,
            enqueueOp = { Store.enqueueForget(context, copy, opToken, isRetry = token != null) },
            forget = copy,
        )
    }

    /** Durably persist the restore mapping before queueing worker execution so `Configure` and process death
     * never race ahead of or lose the old->new ID mapping. Arms a system-server retry alarm synchronously under `restoreLock`. */
    fun restored(
        context: Context,
        kind: String?,
        old: IntArray,
        new: IntArray,
        pending: BroadcastReceiver.PendingResult?,
        token: String? = null,
    ) {
        val oldCopy = old.copyOf()
        val newCopy = new.copyOf()
        val opToken = token ?: java.util.UUID.randomUUID().toString()
        enqueueJournalOp(
            context, kind, "restored", opToken, pending,
            wakePlaced = token != null,
            enqueueOp = { Store.enqueueMove(context, oldCopy, newCopy, opToken) },
            old = oldCopy,
            new = newCopy,
        )
    }

    private fun restoreDrainToken(kind: String): String = "drain:$kind"

    /** Atomically drain pending restore/forget ops and cancel `drain:$kind` under `Store.restoreLock` so a newer
     * concurrent `onDeleted`/`onRestored` arming `drain:$kind` can never be cancelled by an older worker completion. */
    private fun recoverRestoreAndSyncDrainAlarm(app: Context, kind: String?): Boolean = Store.withRestoreLock {
        val ok = Store.recoverPendingRestore(app)
        if (ok && kind != null) cancelRestoreRetry(app, kind, restoreDrainToken(kind))
        ok
    }

    private fun finishJournalRecoveryOnWorker(app: Context, kind: String, wakePlaced: Boolean) {
        val provider = providerOf(app, kind)
        val remaining = provider?.let {
            AppWidgetManager.getInstance(app).getAppWidgetIds(ComponentName(app, it))
        }
        if (remaining == null || remaining.isEmpty()) {
            Store.clearRetryState(app, kind)
        } else if (wakePlaced || Store.retryState(app, kind).forceRefresh) {
            alarm(app, kind, System.currentTimeMillis().toDouble(), forceRefresh = true)
        }
    }

    /** Drain any persisted or buffered restore/forget journal on the worker even when no widgets remain placed.
     * Re-arms `drain:$kind` synchronously under `restoreLock` before queueing so a one-shot delivery that hits the
     * 8s broadcast deadline behind busy work never leaves the journal without a wakeup on process death. */
    fun drainPendingRestore(context: Context, kind: String?, pending: BroadcastReceiver.PendingResult?) {
        if (kind != null) {
            Store.withRestoreLock {
                if (Store.hasPendingRestoreWork(context)) {
                    scheduleRestoreRetry(context, kind, restoreDrainToken(kind))
                }
            }
        }
        enqueue(context, kind ?: "restore-drain", pending, allowPastDeadline = true) { app, _ ->
            val ok = recoverRestoreAndSyncDrainAlarm(app, kind)
            if (kind == null) return@enqueue
            if (ok) {
                finishJournalRecoveryOnWorker(app, kind, wakePlaced = true)
            } else {
                val prev = Store.retryState(app, kind)
                val (retryAt, nextAttempt) = shortRetryAt(prev)
                Store.saveRetryState(app, kind, prev.copy(attempts = nextAttempt, forceRefresh = true, retryAt = retryAt))
                scheduleRestoreRetry(app, kind, restoreDrainToken(kind), atMs = retryAt.toLong())
            }
        }
    }

    private fun enqueueJournalOp(
        context: Context,
        kind: String?,
        fallbackTag: String,
        opToken: String,
        pending: BroadcastReceiver.PendingResult?,
        wakePlaced: Boolean,
        enqueueOp: () -> Boolean,
        old: IntArray? = null,
        new: IntArray? = null,
        forget: IntArray? = null,
    ) {
        val (enqueued, retryForget) = Store.withRestoreLock {
            val ok = enqueueOp()
            val outstandingForget = if (!ok && forget != null) Store.bufferedForgetIdsLocked(opToken) ?: forget else forget
            if (kind != null) {
                if (!ok) {
                    scheduleRestoreRetry(context, kind, opToken, old = old, new = new, forget = outstandingForget)
                } else if (Store.hasPendingRestoreWork(context)) {
                    // Arm drain:$kind synchronously under restoreLock so process death after the 8s deadline cannot
                    // strand a last-widget forget or restore journal, and cannot race an older worker cancelling it.
                    scheduleRestoreRetry(context, kind, restoreDrainToken(kind))
                }
            }
            ok to outstandingForget
        }
        enqueue(context, kind ?: fallbackTag, pending, allowPastDeadline = true) { app, _ ->
            val ok = recoverRestoreAndSyncDrainAlarm(app, kind)
            val persistedOrDone = enqueued || ok || Store.isRestoreTokenPersistedOrDone(app, opToken)
            if (kind != null) {
                if (ok) {
                    cancelRestoreRetry(app, kind, opToken)
                    finishJournalRecoveryOnWorker(app, kind, wakePlaced = wakePlaced)
                } else {
                    val prev = Store.retryState(app, kind)
                    val (retryAt, nextAttempt) = shortRetryAt(prev)
                    Store.saveRetryState(app, kind, prev.copy(attempts = nextAttempt, forceRefresh = true, retryAt = retryAt))
                    if (persistedOrDone) {
                        if (scheduleRestoreRetry(app, kind, restoreDrainToken(kind), atMs = retryAt.toLong())) {
                            cancelRestoreRetry(app, kind, opToken)
                        }
                    } else {
                        scheduleRestoreRetry(app, kind, opToken, old = old, new = new, forget = retryForget, atMs = retryAt.toLong())
                    }
                }
            }
        }
    }

    private fun scheduleRestoreRetry(
        context: Context,
        kind: String,
        token: String,
        old: IntArray? = null,
        new: IntArray? = null,
        forget: IntArray? = null,
        atMs: Long = System.currentTimeMillis() + EXPIRED_TICK_RETRY_MS.toLong(),
    ): Boolean {
        val provider = providerOf(context, kind) ?: return false
        return WidgetAssets.scheduleRestoreRetry(context, provider, token, atMs, old, new, forget)
    }

    private fun cancelRestoreRetry(context: Context, kind: String, token: String) {
        val provider = providerOf(context, kind) ?: return
        WidgetAssets.cancelRestoreRetry(context, provider, token)
    }

    /** Publish an Android 15+ generated picker preview for [kind] (no-op below API 35 or when unchanged). */
    fun publishPreview(context: Context, kind: String, pending: BroadcastReceiver.PendingResult?) {
        if (Build.VERSION.SDK_INT < 35) {
            pending?.finish()
            return
        }
        enqueue(
            context = context,
            kind = kind,
            pending = pending,
            onDropped = { app ->
                schedulePreviewRetry(app, kind, System.currentTimeMillis() + PREVIEW_REARM_MS)
            },
        ) { app, deadline -> updatePreview(app, kind, deadline) }
    }

    /** Serialize `onDisabled` cleanup on the worker so it never races an in-flight refresh or alarm write. */
    fun disabled(context: Context, kind: String, pending: BroadcastReceiver.PendingResult?) {
        enqueue(context, kind, pending, allowPastDeadline = true) { app, _ ->
            val restoreOk = recoverRestoreAndSyncDrainAlarm(app, kind)
            if (!restoreOk) {
                val prev = Store.retryState(app, kind)
                val (retryAt, nextAttempt) = shortRetryAt(prev)
                Store.saveRetryState(app, kind, prev.copy(attempts = nextAttempt, forceRefresh = true, retryAt = retryAt))
                scheduleRestoreRetry(app, kind, restoreDrainToken(kind), atMs = retryAt.toLong())
            }
            val provider = providerOf(app, kind)
            val remaining = provider?.let {
                AppWidgetManager.getInstance(app).getAppWidgetIds(ComponentName(app, it))
            }
            if (remaining == null || remaining.isEmpty()) {
                cancelAlarm(app, kind)
                Store.clearKind(app, kind, clearRetry = restoreOk)
            }
        }
    }

    private fun enqueue(
        context: Context,
        kind: String,
        pending: BroadcastReceiver.PendingResult?,
        allowPastDeadline: Boolean = false,
        onExpired: ((Context) -> Unit)? = null,
        onDropped: ((Context) -> Unit)? = null,
        work: (Context, Long) -> Unit,
    ) {
        val app = context.applicationContext
        val done = AtomicBoolean(false)
        val started = AtomicBoolean(false)
        val finish = Runnable {
            if (done.compareAndSet(false, true)) {
                if (!allowPastDeadline && onDropped != null && started.compareAndSet(false, true)) {
                    runCatching { onDropped(app) }
                }
                pending?.finish()
            }
        }
        main.postDelayed(finish, DEADLINE)
        val received = SystemClock.elapsedRealtime()
        val workDeadline = received + DEADLINE - 500L
        worker.post {
            try {
                val inTime = SystemClock.elapsedRealtime() < workDeadline
                if (allowPastDeadline || (inTime && started.compareAndSet(false, true))) {
                    work(app, workDeadline)
                } else if (onExpired != null) {
                    onExpired(app)
                } else if (onDropped != null && started.compareAndSet(false, true)) {
                    onDropped(app)
                }
            } catch (e: Throwable) {
                Log.e(TAG, "widget $kind", e)
            } finally {
                main.removeCallbacks(finish)
                finish.run()
            }
        }
    }

    /** Retry delay when an expired `ACTION_TICK` may have missed an overdue timeline transition. */
    private const val EXPIRED_TICK_RETRY_MS = 5_000.0

    /** Fast fail-closed eviction when a queued broadcast expired past [DEADLINE] behind busy work.
     * Evicts any placement whose published token is unknown, mismatched for cohort/OTA/revision/config, or marked empty,
     * and re-arms overdue/next alarms when an expired [Provider.ACTION_TICK] consumed a healthy kind's only wakeup. */
    internal fun evictIfInvalidated(
        context: Context,
        kind: String,
        rearmOnExpiry: Boolean = false,
        refreshOnExpiry: Boolean = false,
    ) {
        val restoreOk = recoverRestoreAndSyncDrainAlarm(context, kind)
        val prevRetry = Store.retryState(context, kind)
        val stickyForceRefresh = refreshOnExpiry || prevRetry.forceRefresh
        val row = Row.of(context, kind)
        val (rev, publishedEntities) = loadConsistentEntities(context, row)
        val gen = effectiveGen(context)
        val genKey = Store.generationKey(gen)
        val cohort = Store.cohort(context)
        val store = Store(context, kind)
        val manager = AppWidgetManager.getInstance(context)
        val provider = providerOf(context, kind) ?: return
        val allPlaced = manager.getAppWidgetIds(ComponentName(context, provider))
        if (!restoreOk) {
            handleFailedRestoreRecovery(
                context, kind, provider, manager, allPlaced, prevRetry, row?.title,
                preserveUpcomingRetryAt = !rearmOnExpiry && !refreshOnExpiry,
            )
            return
        }
        val stalePlaced = ArrayList<Int>()
        val configKeyById = HashMap<Int, String>()
        val invalidatedByConfig = HashMap<String, Boolean>()
        for (id in allPlaced) {
            val pub = Store.publishedRevision(context, id)
            val saved = Store.configuration(context, id)?.let { runCatching { JSONObject(it) }.getOrNull() }
            val configKey = Store.configKey(row?.canonicalize(saved, publishedEntities))
            configKeyById[id] = configKey
            val expectedToken = rev?.let { Store.publishedToken(cohort, genKey, it, configKey) }
            val dirtyEmpty = invalidatedByConfig.getOrPut(configKey) {
                val hit = rev != null && (
                    "$kind|$configKey|$genKey|$rev" in failedEmptyInvalidations ||
                        store.isInvalidated(configKey, genKey, rev)
                    )
                if (hit) store.delete(configKey)
                hit
            }
            val emptyAtRev = rev != null && (dirtyEmpty || store.isEmptyTimeline(configKey, genKey, rev))
            val needsEvict = pub == null || (
                pub != Store.PUBLISHED_UNAVAILABLE && (expectedToken == null || pub != expectedToken || emptyAtRev)
                )
            if (needsEvict) stalePlaced += id
        }
        if (rev == null) {
            Store.clearKind(context, kind)
            if (stickyForceRefresh || prevRetry.deferred.isNotEmpty()) {
                Store.saveRetryState(context, kind, prevRetry.copy(forceRefresh = stickyForceRefresh))
            }
        }
        if (stalePlaced.isEmpty() && !rearmOnExpiry && !stickyForceRefresh && prevRetry.deferred.isEmpty()) return
        if (allPlaced.isEmpty()) return
        val staleSet = stalePlaced.toHashSet()
        for (id in stalePlaced) {
            publishUnavailable(context, manager, kind, provider, id)
            Store.saveInstant(context, id, null)
        }
        val now = System.currentTimeMillis().toDouble()
        var earliestDue = if (stalePlaced.isNotEmpty() || rev == null) now + Timeline.RETRY else Double.POSITIVE_INFINITY
        var earliestFutureInstant = Double.POSITIVE_INFINITY
        var hasOverdueInstant = false
        val seenConfigs = HashSet<String>()
        val needShortRetry = (rearmOnExpiry || stickyForceRefresh || prevRetry.deferred.isNotEmpty()) &&
            rev != null && (stickyForceRefresh || stalePlaced.size < allPlaced.size || prevRetry.deferred.isNotEmpty())
        val floor = if (needShortRetry) {
            val missedDeferred = LinkedHashSet(prevRetry.deferred).apply {
                if (rearmOnExpiry || stickyForceRefresh) {
                    for (id in allPlaced) if (stickyForceRefresh || id !in staleSet) add(id)
                }
                retainAll(allPlaced.toSet())
            }
            val prevRetryAt = prevRetry.retryAt.takeIf { it.isFinite() && it > 0.0 }
            if (!rearmOnExpiry && !refreshOnExpiry && prevRetryAt != null) {
                // Opportunistic / partial resize expiring behind busy work must not postpone existing catch-up.
                Store.saveRetryState(context, kind, prevRetry.copy(deferred = missedDeferred, forceRefresh = stickyForceRefresh, retryAt = prevRetryAt))
                val targetFloor = maxOf(now, prevRetryAt)
                earliestDue = minOf(earliestDue, targetFloor)
                targetFloor
            } else {
                val (retryAt, nextAttempt) = shortRetryAt(prevRetry)
                Store.saveRetryState(context, kind, Store.RetryState(nextAttempt, missedDeferred, stickyForceRefresh, retryAt))
                earliestDue = minOf(earliestDue, retryAt)
                retryAt
            }
        } else {
            now
        }
        fun clampOverdue(t: Double): Double = if (t <= now) floor else t
        for (id in allPlaced) {
            if (id in staleSet) continue
            Store.instant(context, id)?.takeIf { it.isFinite() }?.let {
                if (it <= now) hasOverdueInstant = true else earliestFutureInstant = minOf(earliestFutureInstant, it)
            }
            val configKey = configKeyById[id] ?: continue
            if (!seenConfigs.add(configKey)) continue
            val due = store.due(configKey, genKey, rev)
            if (due > 0.0 && due.isFinite()) earliestDue = minOf(earliestDue, clampOverdue(due))
            else earliestDue = minOf(earliestDue, now + Timeline.RETRY)
            store.timeline(configKey, genKey, rev)?.next(now)?.let { earliestDue = minOf(earliestDue, clampOverdue(it)) }
        }
        val approachedFuture = approach(earliestFutureInstant, now).let { if (it <= now) floor else it }
        val baseInstant = minOf(approachedFuture, if (hasOverdueInstant) floor else Double.POSITIVE_INFINITY)
        val target = minOf(earliestDue, baseInstant)
        if (target.isFinite()) alarm(context, kind, target, forceRefresh = stickyForceRefresh)
    }

    private fun hasScopedEntityParam(row: Row?): Boolean =
        row?.parameters?.any { it is Row.Parameter.Entity && it.within != null } == true

    /** Snapshot `(storeGeneration, publishedEntities)` consistently so entity `within` metadata can never
     * lag behind `app-revision`. Returns `null to null` (fail-closed) if revisions keep changing or index is unreadable. */
    private fun loadConsistentEntities(
        context: Context,
        row: Row?,
    ): Pair<String?, Map<String, List<ContentEntities.Entry>>?> {
        val needsEntities = hasScopedEntityParam(row)
        repeat(2) {
            val before = Store.storeGeneration(context)
            if (!needsEntities || Store.isStoreGenerationPending(before)) return before to null
            val entities = ContentEntities.readAll(context) ?: return null to null
            val after = Store.storeGeneration(context)
            if (!Store.isStoreGenerationPending(after) && before == after) return after to entities
        }
        return null to null
    }

    private fun run(context: Context, kind: String, refresh: Boolean, ids: IntArray?, broadcastDeadline: Long) {
        val provider = providerOf(context, kind) ?: return
        val manager = AppWidgetManager.getInstance(context)
        val allPlaced = manager.getAppWidgetIds(ComponentName(context, provider))
        val prevRetry = Store.retryState(context, kind)
        val restoreOk = recoverRestoreAndSyncDrainAlarm(context, kind)
        if (!restoreOk) {
            handleFailedRestoreRecovery(
                context, kind, provider, manager, allPlaced, prevRetry, Row.of(context, kind)?.title,
                preserveUpcomingRetryAt = ids != null,
                cancelTickWhenEmpty = true,
            )
            return
        }
        if (allPlaced.isEmpty()) {
            cancelAlarm(context, kind)
            return
        }
        val requested = ids?.filter { it in allPlaced }?.toIntArray() ?: allPlaced
        if (requested.isEmpty()) return
        val effectiveRefresh = refresh || (ids == null && prevRetry.forceRefresh)

        val store = Store(context, kind)
        val row = Row.of(context, kind)
        val scopedEntity = hasScopedEntityParam(row)
        val initialGen = effectiveGen(context)
        var gen = initialGen
        var genKey = Store.generationKey(gen)
        val cohort = Store.cohort(context)
        val now = System.currentTimeMillis().toDouble()
        val (curStoreGen, publishedEntities) = loadConsistentEntities(context, row)

        val canonicalById = LinkedHashMap<Int, String?>(allPlaced.size)
        for (id in allPlaced) {
            val saved = Store.configuration(context, id)?.let { runCatching { JSONObject(it) }.getOrNull() }
            canonicalById[id] = row?.canonicalize(saved, publishedEntities)
        }

        // Expand partial-ID updates to include any sibling placement whose published token is unknown/stale
        // or whose cached config timeline is empty/invalidated so stale account content never lingers.
        val placedSet = LinkedHashSet<Int>()
        for (id in requested) placedSet += id
        if (ids != null) {
            for (siblingId in allPlaced) {
                if (siblingId in placedSet) continue
                val pub = Store.publishedRevision(context, siblingId)
                val siblingConfigKey = Store.configKey(canonicalById[siblingId])
                val expectedSiblingToken = curStoreGen?.let { Store.publishedToken(cohort, genKey, it, siblingConfigKey) }
                val dirtyEmpty = curStoreGen != null && (
                    "$kind|$siblingConfigKey|$genKey|$curStoreGen" in failedEmptyInvalidations ||
                        store.isInvalidated(siblingConfigKey, genKey, curStoreGen)
                    )
                val emptyAtRev = curStoreGen != null && (dirtyEmpty || store.isEmptyTimeline(siblingConfigKey, genKey, curStoreGen))
                val siblingStale = pub == null || (
                    pub != Store.PUBLISHED_UNAVAILABLE &&
                        (expectedSiblingToken == null || pub != expectedSiblingToken || emptyAtRev)
                    )
                if (siblingStale) placedSet += siblingId
            }
        }

        // Group placements by canonical configuration JSON, prioritizing persisted deferred IDs first so tail
        // placements are never starved across runs or `:widgets` process restarts.
        val groups = LinkedHashMap<String?, MutableList<Int>>()
        val prevDeferred = prevRetry.deferred
        for (id in prevDeferred) {
            if (id in placedSet) groups.getOrPut(canonicalById[id]) { ArrayList() }.add(id)
        }
        for (id in placedSet) {
            if (id !in prevDeferred) groups.getOrPut(canonicalById[id]) { ArrayList() }.add(id)
        }

        val candidateDues = ArrayList<Double>()
        val candidateInstants = ArrayList<Double>()
        val candidateTimelines = ArrayList<Timeline>()
        fun recordDue(t: Double) {
            if (t.isFinite() && t > 0.0) candidateDues += t
        }
        fun recordInstant(t: Double) {
            if (t.isFinite()) candidateInstants += t
        }
        fun recordTimeline(tl: Timeline?) {
            if (tl == null) return
            candidateTimelines += tl
            tl.next(now)?.let(::recordDue)
        }
        val deliveredIds = HashSet<Int>()
        val nextDeferredIds = LinkedHashSet<Int>()
        var usedShortRetry = false
        var forceRefreshRetry = false

        try {
            val expectedEntityRevision = if (scopedEntity) curStoreGen else null
            for ((canonical, groupIds) in groups) {
                val configKey = Store.configKey(canonical)
                val genBeforeGroup = gen
                var groupAttempt = 0
                while (groupAttempt < 2) {
                    val outcome = try {
                        resolveTimeline(
                            context, store, kind, provider, canonical, configKey,
                            gen, genKey, effectiveRefresh, scopedEntity, expectedEntityRevision, now, broadcastDeadline,
                        )
                    } catch (e: Throwable) {
                        Log.w(TAG, "widget $kind: resolveTimeline: $e")
                        TimelineOutcome(
                            timeline = null, due = now + Timeline.RETRY, storeGeneration = null,
                            refreshFailed = true, effectiveGen = gen,
                        )
                    }
                    val activeGen = outcome.effectiveGen
                    if (activeGen == null && gen != null) {
                        markGenRejected(context, gen)
                        gen = null
                        genKey = Store.generationKey(null)
                    }
                    val pendingGen = Store.isStoreGenerationPending(outcome.storeGeneration)
                    val entityRevChanged = scopedEntity && outcome.storeGeneration != curStoreGen
                    val showUnavailable = pendingGen || entityRevChanged || (
                        !outcome.deadlineSkipped && (
                            outcome.emptyTimeline ||
                                (outcome.timeline == null && (row?.requiresSecrets == true || outcome.refreshFailed))
                            )
                        )
                    val storeChangedNow = Store.storeGeneration(context) != outcome.storeGeneration
                    val deliveryIds = LinkedHashSet(groupIds)
                    if (ids != null && (
                        showUnavailable || outcome.emptyTimeline || storeChangedNow ||
                            activeGen != genBeforeGroup || outcome.didRefresh
                        )
                    ) {
                        for (otherId in allPlaced) {
                            if (otherId !in placedSet && canonicalById[otherId] == canonical) {
                                deliveryIds += otherId
                            }
                        }
                    }

                    var retryEmbedded = false
                    val groupInstants = ArrayList<Double>(deliveryIds.size)
                    val groupDelivered = ArrayList<Int>(deliveryIds.size)
                    for (id in deliveryIds) {
                        val otaCohortFailed = AtomicBoolean(false)
                        val renderTimedOut = AtomicBoolean(false)
                        try {
                            if (showUnavailable || Store.storeGeneration(context) != outcome.storeGeneration) {
                                Store.saveInstant(context, id, null)
                                publishUnavailable(context, manager, kind, provider, id)
                                groupDelivered += id
                            } else if (outcome.deadlineSkipped || SystemClock.elapsedRealtime() >= broadcastDeadline) {
                                val pub = Store.publishedRevision(context, id)
                                val expectedToken = outcome.storeGeneration?.let { Store.publishedToken(cohort, genKey, it, configKey) }
                                val placementStale = outcome.emptyTimeline || outcome.timeline == null || pub == null || (
                                    pub != Store.PUBLISHED_UNAVAILABLE &&
                                        (expectedToken == null || pub != expectedToken)
                                    )
                                if (placementStale) {
                                    Store.saveInstant(context, id, null)
                                    publishUnavailable(context, manager, kind, provider, id)
                                    groupDelivered += id
                                }
                                nextDeferredIds += id
                                usedShortRetry = true
                                if (effectiveRefresh) forceRefreshRetry = true
                            } else {
                                val next = renderPlacementForTests?.invoke(id, now) ?: render(
                                    context, manager, kind, provider, id, canonical,
                                    activeGen, outcome.timeline, outcome.storeGeneration!!, now,
                                    broadcastDeadline, otaCohortFailed, renderTimedOut,
                                )
                                if (activeGen != null && otaCohortFailed.get()) {
                                    markGenRejected(context, activeGen)
                                    gen = null
                                    genKey = Store.generationKey(null)
                                    retryEmbedded = true
                                    break
                                }
                                if (renderTimedOut.get()) {
                                    nextDeferredIds += id
                                    usedShortRetry = true
                                    if (effectiveRefresh) forceRefreshRetry = true
                                }
                                Store.saveInstant(context, id, next)
                                next?.let { groupInstants += it }
                                groupDelivered += id
                            }
                        } catch (e: Throwable) {
                            Log.w(TAG, "widget $kind #$id: $e")
                            Store.saveInstant(context, id, null)
                            publishUnavailable(context, manager, kind, provider, id)
                            groupDelivered += id
                        }
                    }
                    if (retryEmbedded && groupAttempt == 0) {
                        groupAttempt++
                        continue
                    }
                    recordDue(outcome.due)
                    recordTimeline(outcome.timeline)
                    groupInstants.forEach(::recordInstant)
                    deliveredIds.addAll(groupDelivered)
                    break
                }
            }

            // Reconcile placements after the group pass: re-read effectiveGen(context) so an app-side OTA switch
            // or rollback mid-run is detected. If this run downgraded from a bad OTA cohort to embedded with an
            // unchanged store revision, re-render earlier placements on embedded while budget remains; otherwise
            // evict any placement whose published token no longer matches the final cohort/revision.
            val finalStoreGen = Store.storeGeneration(context)
            val finalGen = effectiveGen(context)
            val finalGenKey = Store.generationKey(finalGen)
            val otaDowngradedOnly = !Store.isStoreGenerationPending(finalStoreGen) &&
                finalStoreGen == curStoreGen &&
                initialGen != null &&
                gen == null &&
                finalGen == null
            val globalInvalidated = Store.isStoreGenerationPending(finalStoreGen) ||
                finalStoreGen != curStoreGen ||
                finalGen != initialGen ||
                finalGen != gen
            if (otaDowngradedOnly && finalStoreGen != null) {
                val downgradeGroups = LinkedHashMap<String?, MutableList<Int>>()
                for (siblingId in allPlaced) {
                    val pub = Store.publishedRevision(context, siblingId)
                    val siblingExpected = Store.publishedToken(cohort, finalGenKey, finalStoreGen, Store.configKey(canonicalById[siblingId]))
                    val stale = pub == null || (pub != Store.PUBLISHED_UNAVAILABLE && pub != siblingExpected)
                    if (stale) downgradeGroups.getOrPut(canonicalById[siblingId]) { ArrayList() }.add(siblingId)
                }
                for ((canonical, staleIds) in downgradeGroups) {
                    val configKey = Store.configKey(canonical)
                    val groupRefresh = effectiveRefresh && staleIds.any { it in placedSet }
                    if (SystemClock.elapsedRealtime() >= broadcastDeadline) {
                        for (id in staleIds) {
                            Store.saveInstant(context, id, null)
                            publishUnavailable(context, manager, kind, provider, id)
                            nextDeferredIds += id
                        }
                        usedShortRetry = true
                        if (groupRefresh) forceRefreshRetry = true
                        continue
                    }
                    val outcome = try {
                        resolveTimeline(
                            context, store, kind, provider, canonical, configKey,
                            null, finalGenKey, groupRefresh, scopedEntity, expectedEntityRevision, now, broadcastDeadline,
                        )
                    } catch (e: Throwable) {
                        Log.w(TAG, "widget $kind: embedded recovery resolveTimeline: $e")
                        TimelineOutcome(
                            timeline = null, due = now + Timeline.RETRY, storeGeneration = null,
                            refreshFailed = true, effectiveGen = null,
                        )
                    }
                    val pendingGen = Store.isStoreGenerationPending(outcome.storeGeneration)
                    val entityRevChanged = scopedEntity && outcome.storeGeneration != curStoreGen
                    val showUnavailable = pendingGen || entityRevChanged || (
                        !outcome.deadlineSkipped && (
                            outcome.emptyTimeline ||
                                (outcome.timeline == null && (row?.requiresSecrets == true || outcome.refreshFailed))
                            )
                        )
                    for (id in staleIds) {
                        val recoveryTimedOut = AtomicBoolean(false)
                        try {
                            val budgetHit = outcome.deadlineSkipped || SystemClock.elapsedRealtime() >= broadcastDeadline
                            if (showUnavailable || Store.storeGeneration(context) != outcome.storeGeneration || budgetHit) {
                                Store.saveInstant(context, id, null)
                                publishUnavailable(context, manager, kind, provider, id)
                                if (budgetHit) {
                                    nextDeferredIds += id
                                    usedShortRetry = true
                                    if (groupRefresh) forceRefreshRetry = true
                                } else {
                                    recordDue(now + Timeline.RETRY)
                                }
                            } else {
                                val next = render(
                                    context, manager, kind, provider, id, canonical,
                                    null, outcome.timeline, outcome.storeGeneration!!, now,
                                    broadcastDeadline, AtomicBoolean(false), recoveryTimedOut,
                                )
                                if (recoveryTimedOut.get()) {
                                    nextDeferredIds += id
                                    usedShortRetry = true
                                    if (groupRefresh) forceRefreshRetry = true
                                }
                                Store.saveInstant(context, id, next)
                                next?.let(::recordInstant)
                            }
                        } catch (e: Throwable) {
                            Log.w(TAG, "widget $kind #$id: embedded recovery: $e")
                            Store.saveInstant(context, id, null)
                            publishUnavailable(context, manager, kind, provider, id)
                            recordDue(now + Timeline.RETRY)
                        }
                    }
                    recordDue(outcome.due)
                    recordTimeline(outcome.timeline)
                }
            }
            val seenSiblingConfigs = HashSet<String>()
            for (siblingId in allPlaced) {
                val siblingConfigKey = Store.configKey(canonicalById[siblingId])
                if (globalInvalidated && !otaDowngradedOnly) {
                    val pub = Store.publishedRevision(context, siblingId)
                    val expectedFinalToken = finalStoreGen?.let { Store.publishedToken(cohort, finalGenKey, it, siblingConfigKey) }
                    val stillStale = pub == null || (
                        pub != Store.PUBLISHED_UNAVAILABLE &&
                            (expectedFinalToken == null || pub != expectedFinalToken)
                        )
                    if (stillStale) {
                        Store.saveInstant(context, siblingId, null)
                        publishUnavailable(context, manager, kind, provider, siblingId)
                        recordDue(now + Timeline.RETRY)
                    }
                    continue
                }
                if (siblingId in deliveredIds || siblingId in nextDeferredIds) continue
                Store.instant(context, siblingId)?.let(::recordInstant)
                if (!seenSiblingConfigs.add(siblingConfigKey)) continue
                val siblingDue = store.due(siblingConfigKey, finalGenKey, curStoreGen)
                if (siblingDue > 0.0 && siblingDue.isFinite()) {
                    recordDue(siblingDue)
                } else {
                    recordDue(now + Timeline.RETRY)
                }
                recordTimeline(store.timeline(siblingConfigKey, finalGenKey, curStoreGen))
            }

            // Recover any pending rate-limited picker preview only after placements are updated and time remains.
            if (Build.VERSION.SDK_INT >= 35 &&
                Store.hasPendingPreviewRetry(context, kind) &&
                Store.previewCooldownUntil(context, kind) <= System.currentTimeMillis() &&
                broadcastDeadline - SystemClock.elapsedRealtime() > PREVIEW_BUDGET_MARGIN_MS
            ) {
                runCatching { updatePreview(context, kind, broadcastDeadline) }.onFailure { Log.w(TAG, "widget $kind preview: $it") }
            }
        } finally {
            val finishNow = System.currentTimeMillis().toDouble()
            val allPlacedSet = allPlaced.toSet()
            val remainingDeferred = if (ids == null) {
                nextDeferredIds
            } else {
                LinkedHashSet<Int>().apply {
                    addAll(prevRetry.deferred)
                    removeAll(deliveredIds)
                    addAll(nextDeferredIds)
                    retainAll(allPlacedSet)
                }
            }
            val plan = WidgetAssets.planRunAlarm(
                prevRetry = prevRetry,
                isPartial = ids != null,
                effectiveRefresh = effectiveRefresh,
                usedShortRetry = usedShortRetry,
                forceRefreshRetry = forceRefreshRetry,
                remainingDeferred = remainingDeferred,
                candidateDues = candidateDues,
                candidateInstants = candidateInstants,
                candidateTimelines = candidateTimelines,
                finishNow = finishNow,
                shortRetryAt = ::shortRetryAt,
                approach = ::approach,
            )
            if (plan.retryState != null) {
                Store.saveRetryState(context, kind, plan.retryState)
            } else {
                Store.clearRetryState(context, kind)
            }
            if (manager.getAppWidgetIds(ComponentName(context, provider)).isEmpty()) {
                cancelAlarm(context, kind)
            } else {
                alarm(context, kind, plan.triggerAt, forceRefresh = plan.forceRefresh)
            }
        }
    }

    private class TimelineOutcome(
        val timeline: Timeline?,
        val due: Double,
        val storeGeneration: String?,
        val refreshFailed: Boolean,
        val effectiveGen: Store.DeliveredGeneration?,
        val emptyTimeline: Boolean = false,
        val didRefresh: Boolean = false,
        val deadlineSkipped: Boolean = false,
    )

    private fun resolveTimeline(
        context: Context,
        store: Store,
        kind: String,
        provider: String,
        canonicalConfig: String?,
        configKey: String,
        initialGen: Store.DeliveredGeneration?,
        initialGenKey: String,
        refresh: Boolean,
        hasScopedEntity: Boolean,
        expectedEntityRevision: String?,
        now: Double,
        broadcastDeadline: Long,
    ): TimelineOutcome {
        var gen = initialGen
        var genKey = initialGenKey
        val revisionAtStart = Store.storeGeneration(context)
        if (Store.isStoreGenerationPending(revisionAtStart) ||
            (hasScopedEntity && (expectedEntityRevision == null || revisionAtStart != expectedEntityRevision))
        ) {
            store.delete(configKey)
            return TimelineOutcome(
                timeline = null, due = now + Timeline.RETRY, storeGeneration = revisionAtStart,
                refreshFailed = true, effectiveGen = gen, emptyTimeline = false,
            )
        }
        var storeGen: String? = revisionAtStart
        val emptyDirtyKey = "$kind|$configKey|$genKey|$revisionAtStart"
        val dirtyEmpty = emptyDirtyKey in failedEmptyInvalidations || store.isInvalidated(configKey, genKey, revisionAtStart)
        if (dirtyEmpty) store.delete(configKey)
        val mustForceRefresh = refresh || dirtyEmpty
        val cached = if (dirtyEmpty) null else store.timeline(configKey, genKey, revisionAtStart)
        val cachedDue = if (dirtyEmpty) 0.0 else store.due(configKey, genKey, revisionAtStart)
        val cachedEmpty = dirtyEmpty || store.isEmptyTimeline(configKey, genKey, revisionAtStart)
        if (!mustForceRefresh && cachedDue > now && cachedDue.isFinite()) {
            return TimelineOutcome(
                cached, cachedDue, revisionAtStart,
                refreshFailed = cached == null, effectiveGen = gen, emptyTimeline = cachedEmpty,
            )
        }
        if (SystemClock.elapsedRealtime() >= broadcastDeadline) {
            return TimelineOutcome(
                cached, now + Timeline.RETRY, revisionAtStart,
                refreshFailed = cached == null, effectiveGen = gen, emptyTimeline = cachedEmpty,
                deadlineSkipped = true,
            )
        }

        val budget = if (warm) WARM else COLD
        warm = true
        val deadline = minOf(SystemClock.elapsedRealtime() + budget, broadcastDeadline)
        var lastError: String? = null

        for (attempt in 0..1) {
            val before = Store.storeGeneration(context)
            if (Store.isStoreGenerationPending(before) ||
                (hasScopedEntity && (expectedEntityRevision == null || before != expectedEntityRevision))
            ) {
                store.delete(configKey)
                return TimelineOutcome(
                    timeline = null, due = now + Timeline.RETRY, storeGeneration = before,
                    refreshFailed = true, effectiveGen = gen, emptyTimeline = false,
                )
            }
            val remaining = (deadline - SystemClock.elapsedRealtime()).coerceAtLeast(100L)
            val raw = Native.timeline(
                dir(context),
                kind.toByteArray(),
                canonicalConfig?.toByteArray(),
                gen?.base?.absolutePath?.toByteArray(),
                gen?.rel?.toByteArray(),
                now,
                remaining,
            )
            if (raw.size > Timeline.MAX_JSON_BYTES) {
                lastError = "a timeline over 1 MiB"
                break
            }
            val answer = raw.decodeToString()
            if (gen != null && isDeliveredCohortUnavailable(answer)) {
                markGenRejected(context, gen)
                gen = null
                genKey = Store.generationKey(null)
                if (attempt == 0 && SystemClock.elapsedRealtime() < deadline) continue
                lastError = "delivered cohort unavailable"
                break
            }
            val after = Store.storeGeneration(context)
            storeGen = after
            if (Store.isStoreGenerationPending(after) || before != after) {
                store.delete(configKey)
                // Do not retry with a canonicalConfig derived from pre-change `within` entities.
                if (!hasScopedEntity && !Store.isStoreGenerationPending(after) && attempt == 0 && SystemClock.elapsedRealtime() < deadline) continue
                lastError = "store changed during refresh"
                break
            }
            if (Timeline.isEmptyArray(answer)) {
                val priorEntry = store.entryId(configKey, genKey, after)
                val deleted = store.delete(configKey)
                val retryAt = now + Timeline.RETRY
                val marked = store.retry(configKey, genKey, after, retryAt, emptyTimeline = true)
                val dirtyKey = "$kind|$configKey|$genKey|$after"
                if (deleted && marked) {
                    failedEmptyInvalidations.remove(dirtyKey)
                    store.clearInvalidated(configKey)
                } else {
                    recordFailedEmpty(dirtyKey)
                    if (after != null) store.markInvalidated(configKey, genKey, after, priorEntry)
                }
                return TimelineOutcome(
                    timeline = null, due = retryAt, storeGeneration = after,
                    refreshFailed = false, effectiveGen = gen, emptyTimeline = true, didRefresh = true,
                )
            }
            try {
                val admitted = Timeline.admit(answer)
                val nextDue = admitted.refreshDue(now)
                val priorEntry = store.entryId(configKey, genKey, after)
                var stored = true
                if (after != null && AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, provider)).isNotEmpty()) {
                    stored = store.keep(configKey, genKey, after, admitted, nextDue)
                    val currentAfterKeep = Store.storeGeneration(context)
                    if (currentAfterKeep != after) {
                        store.delete(configKey)
                        storeGen = currentAfterKeep
                        if (!hasScopedEntity && !Store.isStoreGenerationPending(currentAfterKeep) && attempt == 0 && SystemClock.elapsedRealtime() < deadline) continue
                        lastError = "store changed after refresh"
                        break
                    }
                }
                val dirtyKey = "$kind|$configKey|$genKey|$after"
                if (stored) {
                    failedEmptyInvalidations.remove(dirtyKey)
                    store.clearInvalidated(configKey)
                } else {
                    recordFailedEmpty(dirtyKey)
                    if (after != null) store.markInvalidated(configKey, genKey, after, priorEntry)
                }
                return TimelineOutcome(admitted, nextDue, after, refreshFailed = false, effectiveGen = gen, didRefresh = true)
            } catch (e: IllegalArgumentException) {
                lastError = e.message ?: "invalid timeline"
                break
            }
        }

        if (lastError != null) Log.w(TAG, "widget $kind: refresh: $lastError")
        storeGen = Store.storeGeneration(context)
        val retryAt = now + Timeline.RETRY
        if (Store.isStoreGenerationPending(storeGen)) {
            store.delete(configKey)
            return TimelineOutcome(null, retryAt, storeGen, refreshFailed = true, effectiveGen = gen, emptyTimeline = false)
        }
        val stillDirtyEmpty = storeGen != null && (
            "$kind|$configKey|$genKey|$storeGen" in failedEmptyInvalidations ||
                store.isInvalidated(configKey, genKey, storeGen)
            )
        val scopedMismatch = hasScopedEntity && (expectedEntityRevision == null || storeGen != expectedEntityRevision)
        if (scopedMismatch) {
            store.delete(configKey)
            return TimelineOutcome(null, retryAt, storeGen, refreshFailed = true, effectiveGen = gen, emptyTimeline = false)
        }
        if (stillDirtyEmpty) {
            store.delete(configKey)
            val marked = store.retry(configKey, genKey, storeGen, retryAt, emptyTimeline = true)
            if (marked) {
                failedEmptyInvalidations.remove("$kind|$configKey|$genKey|$storeGen")
                store.clearInvalidated(configKey)
            }
            return TimelineOutcome(null, retryAt, storeGen, refreshFailed = true, effectiveGen = gen, emptyTimeline = true)
        }
        store.retry(configKey, genKey, storeGen, retryAt)
        val reusable = store.timeline(configKey, genKey, storeGen)
        val stillEmpty = reusable == null && store.isEmptyTimeline(configKey, genKey, storeGen)
        return TimelineOutcome(reusable, retryAt, storeGen, refreshFailed = true, effectiveGen = gen, emptyTimeline = stillEmpty)
    }

    private fun isDeliveredCohortUnavailable(json: String): Boolean =
        runCatching { JSONObject(json).optString("error") == "delivered cohort unavailable" }.getOrDefault(false)

    /** Publish Android 15+ generated home-screen picker preview, falling back cleanly to embedded on OTA corruption. */
    private fun updatePreview(context: Context, kind: String, broadcastDeadline: Long) {
        if (Build.VERSION.SDK_INT < 35) return
        val provider = providerOf(context, kind) ?: return
        val row = Row.of(context, kind) ?: return
        var gen = effectiveGen(context)
        var genKey = Store.generationKey(gen)
        val locales = context.resources.configuration.locales.toLanguageTags()
        val fontScale = context.resources.configuration.fontScale
        val nowMs = System.currentTimeMillis()
        var stamp = "${Store.cohort(context)}|$genKey|$locales|$fontScale"
        if (Store.previewStamp(context, kind, PREVIEW_HOME) == stamp) {
            Store.clearPreviewCooldown(context, kind)
            cancelPreviewRetry(context, kind)
            return
        }
        val cooldownUntil = Store.previewCooldownUntil(context, kind)
        if (cooldownUntil > nowMs) {
            schedulePreviewRetry(context, kind, cooldownUntil)
            return
        }

        val previewSize = SizeF(row.defaultWidthDp, row.defaultHeightDp)
        val contentW = maxOf(1f, previewSize.width - 2 * INSET)
        val contentH = maxOf(1f, previewSize.height - 2 * INSET)
        val now = nowMs.toDouble()
        val canonical = row.canonicalize(null)
        val component = ComponentName(context, provider)

        for (attempt in 0..1) {
            if (SystemClock.elapsedRealtime() >= broadcastDeadline) {
                schedulePreviewRetry(context, kind, System.currentTimeMillis() + PREVIEW_DEFER_MS)
                return
            }
            val remainingBudgetMs = (broadcastDeadline - SystemClock.elapsedRealtime()).coerceIn(100L, 4_000L)
            val answerStr = Native.render(
                dir(context),
                kind.toByteArray(),
                null,
                canonical?.toByteArray(),
                gen?.base?.absolutePath?.toByteArray(),
                gen?.rel?.toByteArray(),
                floatArrayOf(contentW, contentH),
                now,
                context.resources.configuration.fontScale,
                remainingBudgetMs,
                renderLocaleBytes(context),
                renderTimeZoneBytes(),
            ).decodeToString()
            if (gen != null && isDeliveredCohortUnavailable(answerStr)) {
                markGenRejected(context, gen)
                gen = null
                genKey = Store.generationKey(null)
                stamp = "${Store.cohort(context)}|$genKey|$locales|$fontScale"
                continue
            }
            val answer = JSONObject(answerStr)
            if (answer.has("error")) {
                val err = answer.optString("error")
                if (err.contains("timed out") || SystemClock.elapsedRealtime() >= broadcastDeadline) {
                    schedulePreviewRetry(context, kind, System.currentTimeMillis() + PREVIEW_REARM_MS)
                }
                return
            }
            val rendered = answer.getJSONArray("sizes")
            if (rendered.length() == 0) return
            val root = Node.parse(rendered.getJSONObject(0).getJSONObject("root"))
            val assetRoots = gen?.let { listOf(it.dir) } ?: emptyList()
            val otaFailed = AtomicBoolean(false)
            val previewTimedOut = AtomicBoolean(false)
            publishPreviewForRoot(
                context = context,
                kind = kind,
                provider = provider,
                previewSize = previewSize,
                root = root,
                stamp = stamp,
                nowMs = nowMs,
                assetRoots = assetRoots,
                confinedReader = WidgetAssets.nativeConfinedReader,
                otaAssetReader = WidgetAssets.nativeOtaAssetReader(gen, broadcastDeadline),
                includeKeyguard = false,
                otaIntegrityFailed = otaFailed,
                broadcastDeadline = broadcastDeadline,
                timedOut = previewTimedOut,
            ) { category, views ->
                runCatching {
                    AppWidgetManager.getInstance(context).setWidgetPreview(component, category, views)
                }.getOrDefault(false)
            }
            if (previewTimedOut.get()) {
                schedulePreviewRetry(context, kind, System.currentTimeMillis() + PREVIEW_DEFER_MS)
                return
            }
            if (gen != null && otaFailed.get()) {
                markGenRejected(context, gen)
                gen = null
                genKey = Store.generationKey(null)
                stamp = "${Store.cohort(context)}|$genKey|$locales|$fontScale"
                continue
            }
            return
        }
    }

    internal fun publishPreviewForRoot(
        context: Context,
        kind: String,
        provider: String,
        previewSize: SizeF,
        root: Node,
        stamp: String,
        nowMs: Long,
        assetRoots: List<File> = emptyList(),
        confinedReader: (File, List<String>) -> ByteArray? = WidgetAssets::readConfinedJvm,
        otaAssetReader: (File, String) -> Painter.OtaAssetResult = { _, _ -> Painter.OtaAssetResult.IntegrityError },
        includeKeyguard: Boolean = true,
        otaIntegrityFailed: AtomicBoolean? = null,
        broadcastDeadline: Long = Long.MAX_VALUE,
        timedOut: AtomicBoolean? = null,
        publisher: (Int, RemoteViews) -> Boolean,
    ): Boolean = WidgetAssets.publishPreviewForRoot(
        context, kind, provider, previewSize, root, stamp, nowMs, assetRoots, confinedReader,
        otaAssetReader, includeKeyguard, otaIntegrityFailed, broadcastDeadline, timedOut,
        MAX_BYTES, maxBitmapMemoryBytes(context), publisher,
    )

    /**
     * When to wake for a render due at [instant]. Inexact alarms are subject to Android's batching window (which on
     * API 31+ can still defer beyond the requested trigger under Doze/power limits). Until the instant is within
     * [LAST_LEAD], the alarm steps halfway toward it so the final wake starts close to the target instant.
     */
    internal fun approach(instant: Double, now: Double): Double =
        if (instant - now > LAST_LEAD) now + (instant - now) / 2 else instant

    private fun publishUnavailable(
        context: Context,
        manager: AppWidgetManager,
        kind: String,
        provider: String,
        id: Int,
    ) {
        val row = Row.of(context, kind)
        val links = links(context, kind, provider, id)
        runCatching {
            manager.updateAppWidget(id, Inflater.unavailable(context, links.open(), row?.title))
        }.onSuccess {
            Store.savePublishedRevision(context, id, Store.PUBLISHED_UNAVAILABLE)
        }.onFailure { e ->
            Log.w(TAG, "widget $kind #$id: unavailable fallback: $e")
        }
    }

    internal fun deliverPlacement(
        context: Context,
        manager: AppWidgetManager,
        id: Int,
        links: Links,
        expectedStoreGeneration: String?,
        publishedToken: String? = expectedStoreGeneration?.let { Store.publishedToken(Store.cohort(context), "embedded", it) },
        fallbackTitle: String? = null,
        buildViews: () -> RemoteViews?,
    ): Boolean = WidgetAssets.deliverPlacement(
        context, manager, id, links, expectedStoreGeneration, publishedToken, fallbackTitle, buildViews,
    )

    /** Render placement [id] from [timeline]'s current entry (the plan's baked preview without one); returns when the
     * render next changes by itself (a countdown's instant), or null. Sets [otaCohortFailed] when a delivered OTA
     * cohort or raster fails verification so the caller re-resolves the live embedded timeline rather than
     * substituting sample preview props. */
    private fun render(
        context: Context,
        manager: AppWidgetManager,
        kind: String,
        provider: String,
        id: Int,
        canonicalConfig: String?,
        gen: Store.DeliveredGeneration?,
        timeline: Timeline?,
        expectedStoreGeneration: String,
        now: Double,
        broadcastDeadline: Long,
        otaCohortFailed: AtomicBoolean,
        renderTimedOut: AtomicBoolean,
    ): Double? {
        val sizes = sizes(manager, id)
        val links = links(context, kind, provider, id)
        val rowTitle = Row.of(context, kind)?.title
        val props = timeline?.current(now)?.props
        val flat = FloatArray(sizes.size * 2) { i ->
            maxOf(0f, (if (i % 2 == 0) sizes[i / 2].width else sizes[i / 2].height) - 2 * INSET)
        }
        val budgetMs = (broadcastDeadline - SystemClock.elapsedRealtime()).coerceIn(100L, 4_000L)
        val answerStr = Native.render(
            dir(context),
            kind.toByteArray(),
            props?.toByteArray(),
            canonicalConfig?.toByteArray(),
            gen?.base?.absolutePath?.toByteArray(),
            gen?.rel?.toByteArray(),
            flat,
            now,
            context.resources.configuration.fontScale,
            budgetMs,
            renderLocaleBytes(context),
            renderTimeZoneBytes(),
        ).decodeToString()
        if (gen != null && isDeliveredCohortUnavailable(answerStr)) {
            otaCohortFailed.set(true)
            return null
        }
        val answer = JSONObject(answerStr)
        if (answer.has("error")) {
            val err = answer.getString("error")
            Log.w(TAG, "widget $kind: render: $err")
            if (err.contains("timed out") || SystemClock.elapsedRealtime() >= broadcastDeadline) {
                renderTimedOut.set(true)
            }
            publishUnavailable(context, manager, kind, provider, id)
            return null
        }
        val rendered = answer.getJSONArray("sizes")
        val isPreview = props == null
        val appId = if (isPreview) null else answer.optString("appId").ifEmpty { null }
        val elapsed = SystemClock.elapsedRealtime()
        val roots = List(rendered.length()) { i -> Node.parse(rendered.getJSONObject(i).getJSONObject("root")) }
        val next = roots.mapNotNull { changes(it, now) }.minOrNull()
        val keyguard = isKeyguard(manager, id)
        val assetRoots = gen?.let { listOf(it.dir) } ?: emptyList()
        val otaFailed = AtomicBoolean(false)
        val inflateTimedOut = AtomicBoolean(false)
        val views = try {
            inflateWithinBudget(
                context, links, now, elapsed, appId, sizes, roots,
                assetRoots = assetRoots, keyguard = keyguard,
                allowAppStorage = !isPreview,
                confinedReader = WidgetAssets.nativeConfinedReader,
                otaAssetReader = WidgetAssets.nativeOtaAssetReader(gen, broadcastDeadline),
                otaIntegrityFailed = otaFailed,
                broadcastDeadline = broadcastDeadline,
                timedOut = inflateTimedOut,
            )
        } catch (e: Throwable) {
            Log.w(TAG, "widget $kind #$id: inflate: $e")
            null
        }
        if (inflateTimedOut.get()) {
            Log.w(TAG, "widget $kind #$id: inflation timed out before broadcast deadline")
            renderTimedOut.set(true)
            publishUnavailable(context, manager, kind, provider, id)
            return null
        }
        if (gen != null && otaFailed.get()) {
            Log.w(TAG, "widget $kind #$id: delivered OTA raster verification failed; re-resolving embedded cohort")
            otaCohortFailed.set(true)
            return null
        }
        if (views == null) {
            Log.w(TAG, "widget $kind: views stayed past $MAX_BYTES bytes even at minimum bitmap scale")
        }
        val token = Store.publishedToken(
            Store.cohort(context),
            Store.generationKey(gen),
            expectedStoreGeneration,
            Store.configKey(canonicalConfig),
        )
        val delivered = deliverPlacement(
            context, manager, id, links, expectedStoreGeneration,
            publishedToken = token, fallbackTitle = rowTitle,
        ) { views }
        return if (delivered) next else null
    }

    /** Conservative bitmap memory ceiling across all size variants in one update (below AppWidgetService's 6*W*H cap). */
    internal fun maxBitmapMemoryBytes(context: Context): Long {
        val dm = context.resources.displayMetrics
        val displayCap = 4L * dm.widthPixels.toLong() * dm.heightPixels.toLong()
        return minOf(displayCap, MAX_BITMAP_MEMORY_BYTES).coerceAtLeast(MIN_BITMAP_MEMORY_BYTES)
    }

    /** Inflate all size variants, stepping bitmap scale down if the combined parcel or total bitmap memory exceeds limits. */
    internal fun inflateWithinBudget(
        context: Context,
        links: Links,
        now: Double,
        elapsed: Long,
        appId: String?,
        sizes: List<SizeF>,
        roots: List<Node>,
        maxBytes: Int = MAX_BYTES,
        maxBitmapBytes: Long = maxBitmapMemoryBytes(context),
        assetRoots: List<File> = emptyList(),
        keyguard: Boolean = false,
        allowAppStorage: Boolean = true,
        confinedReader: (File, List<String>) -> ByteArray? = WidgetAssets::readConfinedJvm,
        otaAssetReader: (File, String) -> Painter.OtaAssetResult = { _, _ -> Painter.OtaAssetResult.IntegrityError },
        otaIntegrityFailed: AtomicBoolean? = null,
        broadcastDeadline: Long = Long.MAX_VALUE,
        timedOut: AtomicBoolean? = null,
    ): RemoteViews? = WidgetAssets.inflateWithinBudget(
        context, links, now, elapsed, appId, sizes, roots, maxBytes, maxBitmapBytes, assetRoots,
        keyguard, allowAppStorage, confinedReader, otaAssetReader, otaIntegrityFailed, broadcastDeadline, timedOut,
    )

    internal fun parcelBytes(views: RemoteViews): Int = WidgetAssets.parcelBytes(views)

    /** The earliest instant a countdown, relative time, or interval progress in [node] changes by itself (D6). */
    internal fun changes(node: Node, now: Double, inComposite: Boolean = false, depth: Int = 0): Double? =
        WidgetAssets.changes(node, now, inComposite, depth)

    internal fun isKeyguard(manager: AppWidgetManager, id: Int): Boolean {
        val category = manager.getAppWidgetOptions(id).getInt(
            AppWidgetManager.OPTION_APPWIDGET_HOST_CATEGORY,
            AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN,
        )
        return (category and AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD) != 0
    }

    private fun sizes(manager: AppWidgetManager, id: Int): List<SizeF> = WidgetAssets.sizes(manager, id)

    internal fun links(context: Context, kind: String, provider: String, id: Int): Links =
        WidgetAssets.links(context, kind, provider, id)

    private fun renderLocaleBytes(context: Context): ByteArray? =
        context.resources.configuration.locales.takeIf { !it.isEmpty }?.get(0)?.toLanguageTag()
            ?.takeIf { it.isNotEmpty() }?.toByteArray()

    private fun renderTimeZoneBytes(): ByteArray? =
        java.util.TimeZone.getDefault().id?.takeIf { it.isNotEmpty() }?.toByteArray()

    internal fun schedulePreviewRetry(context: Context, kind: String, atMs: Long) {
        val provider = providerOf(context, kind) ?: return
        WidgetAssets.schedulePreviewRetry(context, kind, provider, atMs)
    }

    internal fun cancelPreviewRetry(context: Context, kind: String) {
        val provider = providerOf(context, kind) ?: return
        WidgetAssets.cancelPreviewRetry(context, kind, provider)
    }

    /** One alarm per kind, at the earliest render or refresh due; cancels when no finite wake is needed. */
    internal fun alarm(context: Context, kind: String, at: Double, forceRefresh: Boolean = false) {
        val provider = providerOf(context, kind) ?: return
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        val pending = WidgetAssets.alarmIntent(context, kind, provider, forceRefresh)
        if (!at.isFinite() || at <= 0.0) {
            alarms.cancel(pending)
            return
        }
        alarms.set(AlarmManager.RTC, at.toLong(), pending)
    }

    /** Cancel any scheduled tick alarm for [kind]. */
    fun cancelAlarm(context: Context, kind: String) {
        val provider = providerOf(context, kind) ?: return
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        alarms.cancel(WidgetAssets.alarmIntent(context, kind, provider))
    }

    /** The provider class of [kind], as the app's manifest names it (`dev.exact.widget.kind` meta-data). */
    fun providerOf(context: Context, kind: String): String? =
        AppWidgetManager.getInstance(context).getInstalledProvidersForPackage(context.packageName, null)
            .firstOrNull { Provider.kindOf(context, it.provider.className) == kind }?.provider?.className

    private fun dir(context: Context): ByteArray {
        if (envConfigured.compareAndSet(false, true)) {
            android.system.Os.setenv("XDG_CACHE_HOME", context.cacheDir.absolutePath, true)
            android.system.Os.setenv("EXACT_PACKAGE", context.packageName, true)
            Native.assets(context.assets)
        }
        return context.filesDir.absolutePath.toByteArray()
    }

    /** Half the binder's 1 MB transaction (D2). */
    private const val MAX_BYTES = 500_000
    private const val MAX_BITMAP_MEMORY_BYTES = 6L * 1024L * 1024L
    private const val MIN_BITMAP_MEMORY_BYTES = 1024L * 1024L
    private const val PREVIEW_BUDGET_MARGIN_MS = 1_500L
    private const val PREVIEW_DEFER_MS = 5_000L
    private const val PREVIEW_REARM_MS = 30_000L
    internal const val PREVIEW_COOLDOWN_MS = 15L * 60L * 1000L
    internal const val PREVIEW_HOME = "home"
    internal const val PREVIEW_KEYGUARD = "keyguard"
}
