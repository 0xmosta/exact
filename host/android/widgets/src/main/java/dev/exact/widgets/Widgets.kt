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
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.Parcel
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
    private var warm = false
    /** Kinds whose empty-timeline cache clear/persist failed transiently at a revision; require a fresh refresh. */
    private val failedEmptyClear = HashSet<String>()

    /** Refresh [kind] (when [refresh]) and render [ids] of it (every placement when null), then finish [pending]. */
    fun request(
        context: Context,
        kind: String,
        refresh: Boolean,
        ids: IntArray?,
        pending: BroadcastReceiver.PendingResult?,
        rearmOnExpiry: Boolean = false,
    ) {
        val app = context.applicationContext
        val done = AtomicBoolean(false)
        val finish = Runnable { if (done.compareAndSet(false, true)) pending?.finish() }
        main.postDelayed(finish, DEADLINE)
        val received = SystemClock.elapsedRealtime()
        worker.post {
            try {
                if (SystemClock.elapsedRealtime() - received < DEADLINE) run(app, kind, refresh, ids)
                else evictIfInvalidated(app, kind, rearmOnExpiry)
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
     * Evicts any placement whose published cohort+revision token is unknown, mismatched, or marked
     * unavailable in the store (even if the kind's cache file was already deleted or updated), and
     * re-arms the alarm when an expired [Provider.ACTION_TICK] consumed a healthy kind's only wakeup. */
    internal fun evictIfInvalidated(context: Context, kind: String, rearmOnExpiry: Boolean = false) {
        val store = Store(context, kind)
        val rev = store.currentRevision()
        val expectedToken = rev?.let { Store.publishedToken(context, it) }
        val dirtyEmpty = rev != null && ("$kind|$rev" in failedEmptyClear || store.isInvalidated(rev))
        val cacheStale = rev == null || dirtyEmpty || store.isRevisionStale(rev)
        val unavailableAtRev = rev != null && (dirtyEmpty || store.isUnavailable(rev))
        val manager = AppWidgetManager.getInstance(context)
        val provider = providerOf(context, kind)
        val allPlaced = provider?.let { manager.getAppWidgetIds(ComponentName(context, it)) } ?: IntArray(0)
        val stalePlaced = allPlaced.filter { id ->
            val pub = Store.publishedRevision(context, id)
            pub == null || (
                pub != Store.PUBLISHED_UNAVAILABLE &&
                    (expectedToken == null || pub != expectedToken || unavailableAtRev)
                )
        }
        if (!cacheStale && stalePlaced.isEmpty() && !rearmOnExpiry) return
        if (allPlaced.isEmpty() && !cacheStale) return
        if (cacheStale) store.clear()
        val staleSet = stalePlaced.toHashSet()
        for (id in stalePlaced) {
            publishUnavailable(context, manager, kind, id)
            Store.saveInstant(context, id, null)
        }
        val now = System.currentTimeMillis().toDouble()
        var earliestDue = if (cacheStale || stalePlaced.isNotEmpty()) now + Timeline.RETRY else Double.POSITIVE_INFINITY
        var earliestInstant = Double.POSITIVE_INFINITY
        if (!cacheStale) {
            if (rearmOnExpiry) {
                earliestDue = minOf(earliestDue, now + EXPIRED_TICK_RETRY_MS)
            }
            val cachedDue = store.due(rev)
            if (cachedDue > 0.0 && cachedDue.isFinite()) {
                earliestDue = minOf(earliestDue, maxOf(now, cachedDue))
            } else {
                earliestDue = minOf(earliestDue, now + Timeline.RETRY)
            }
            store.timeline(rev)?.next(now)?.let { earliestDue = minOf(earliestDue, maxOf(now, it)) }
        }
        for (id in allPlaced) {
            if (id in staleSet) continue
            Store.instant(context, id)?.takeIf { it.isFinite() }?.let {
                earliestInstant = minOf(earliestInstant, maxOf(now, it))
            }
        }
        val target = minOf(earliestDue, approach(earliestInstant, now))
        if (target.isFinite()) alarm(context, kind, target)
    }

    private fun run(context: Context, kind: String, refresh: Boolean, ids: IntArray?) {
        val store = Store(context, kind)
        val now = System.currentTimeMillis().toDouble()
        val manager = AppWidgetManager.getInstance(context)
        val provider = providerOf(context, kind) ?: return
        val allPlaced = manager.getAppWidgetIds(ComponentName(context, provider))
        val placed = ids ?: allPlaced
        var due = now + Timeline.RETRY
        var timeline: Timeline? = null
        var instant = Double.POSITIVE_INFINITY
        try {
            val revisionAtStart = store.currentRevision()
            val pendingOrCorrupt = revisionAtStart == null
            val dirtyEmpty = revisionAtStart != null && ("$kind|$revisionAtStart" in failedEmptyClear || store.isInvalidated(revisionAtStart))
            val invalidated = pendingOrCorrupt || dirtyEmpty || store.isRevisionStale(revisionAtStart)
            if (invalidated) store.clear()
            timeline = if (pendingOrCorrupt || dirtyEmpty) null else store.timeline(revisionAtStart)
            val wasUnavailable = if (pendingOrCorrupt) false else (dirtyEmpty || store.isUnavailable(revisionAtStart))
            var showUnavailable = pendingOrCorrupt || wasUnavailable
            var refreshed = false
            if (!pendingOrCorrupt && (refresh || invalidated || (timeline == null && !showUnavailable) || store.due(revisionAtStart) <= now)) {
                refreshed = true
                val budget = if (warm) WARM else COLD
                warm = true
                val answer = runCatching {
                    val raw = Native.timeline(dir(context), kind.toByteArray(), now, budget)
                    if (raw.size > Timeline.MAX_JSON_BYTES) """{"error":"a timeline over 1 MiB"}""" else raw.decodeToString()
                }.getOrElse { e ->
                    Log.w(TAG, "widget $kind: native timeline failed: $e")
                    """{"error":"native timeline failed"}"""
                }
                val outcome = applyRefreshResult(
                    kind, store, answer, revisionAtStart, now,
                    invalidated = invalidated, priorTimeline = timeline, priorUnavailable = showUnavailable,
                )
                timeline = outcome.timeline
                showUnavailable = outcome.showUnavailable
            }
            due = if (pendingOrCorrupt) {
                now + Timeline.RETRY
            } else {
                store.due(revisionAtStart).takeIf { it > now } ?: (now + Timeline.RETRY)
            }
            timeline?.next(now)?.let { due = minOf(due, it) }
            val mustReplace = invalidated || refreshed || showUnavailable
            val expectedToken = revisionAtStart?.let { Store.publishedToken(context, it) }
            val stalePlaced = allPlaced.filter { id ->
                val pub = Store.publishedRevision(context, id)
                pub == null || (
                    pub != Store.PUBLISHED_UNAVAILABLE &&
                        (pendingOrCorrupt || pub != expectedToken || showUnavailable)
                    )
            }
            val staleSet = stalePlaced.toSet()
            val targets = if (invalidated || wasUnavailable || showUnavailable) {
                allPlaced
            } else if (stalePlaced.isEmpty()) {
                placed
            } else {
                (placed.toList() + stalePlaced).distinct().toIntArray()
            }
            for (id in targets) {
                val mustReplaceId = mustReplace || (id in staleSet)
                try {
                    val next = if (showUnavailable) {
                        publishUnavailable(context, manager, kind, id)
                        null
                    } else {
                        render(context, manager, store, kind, id, timeline, revisionAtStart!!, now, mustReplaceId)
                    }
                    Store.saveInstant(context, id, next)
                    next?.let { instant = minOf(instant, it) }
                } catch (e: Throwable) {
                    Log.w(TAG, "widget $kind #$id: $e")
                    Store.saveInstant(context, id, null)
                    if (mustReplaceId) publishUnavailable(context, manager, kind, id)
                }
            }
            // Preserve sibling placements' earlier or overdue countdown/interval deadlines during partial updates.
            for (sibling in allPlaced) {
                if (sibling in targets) continue
                Store.instant(context, sibling)?.takeIf { it.isFinite() }?.let {
                    instant = minOf(instant, maxOf(now, it))
                }
            }
        } finally {
            val target = minOf(due, approach(instant, now))
            if (target.isFinite()) alarm(context, kind, target)
        }
    }

    internal data class RefreshOutcome(val timeline: Timeline?, val showUnavailable: Boolean)

    internal fun applyRefreshResult(
        kind: String,
        store: Store,
        answer: String,
        revisionAtStart: String,
        now: Double,
        invalidated: Boolean,
        priorTimeline: Timeline?,
        priorUnavailable: Boolean,
    ): RefreshOutcome {
        val currentRevision = store.currentRevision()
        if (currentRevision != revisionAtStart) {
            Log.w(TAG, "widget $kind: app-revision changed during refresh; discarding stale result")
            store.clear()
            if (currentRevision != null) {
                store.retry(0.0, revision = currentRevision, unavailable = true)
            }
            return RefreshOutcome(null, showUnavailable = true)
        }
        if (Timeline.isEmptyArray(answer)) {
            Log.w(TAG, "widget $kind: refresh returned empty timeline")
            val priorEntry = store.entryId(revisionAtStart)
            val cleared = store.clear()
            val marked = store.retry(now + Timeline.RETRY, revision = revisionAtStart, unavailable = true)
            val dirtyKey = "$kind|$revisionAtStart"
            if (cleared && marked) {
                failedEmptyClear.remove(dirtyKey)
                store.clearInvalidated()
            } else {
                failedEmptyClear.add(dirtyKey)
                store.markInvalidated(revisionAtStart, priorEntry)
            }
            return RefreshOutcome(null, showUnavailable = true)
        }
        return try {
            val admitted = Timeline.admit(answer)
            val priorEntry = store.entryId(revisionAtStart)
            val stored = store.keep(admitted, admitted.refreshDue(now), revision = revisionAtStart)
            val dirtyKey = "$kind|$revisionAtStart"
            if (stored) {
                failedEmptyClear.remove(dirtyKey)
                store.clearInvalidated()
            } else {
                failedEmptyClear.add(dirtyKey)
                store.markInvalidated(revisionAtStart, priorEntry)
            }
            RefreshOutcome(admitted, showUnavailable = false)
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "widget $kind: refresh: ${e.message}")
            if (invalidated || priorUnavailable) {
                val marked = store.retry(now + Timeline.RETRY, revision = revisionAtStart, unavailable = true)
                if (marked) {
                    failedEmptyClear.remove("$kind|$revisionAtStart")
                    store.clearInvalidated()
                }
                RefreshOutcome(null, showUnavailable = true)
            } else {
                store.retry(now + Timeline.RETRY, revision = revisionAtStart)
                RefreshOutcome(priorTimeline, showUnavailable = false)
            }
        }
    }

    /**
     * When to wake for a render due at [instant]. Android's inexact alarms can drift proportionally to lead time (and
     * on API 31+ may be further deferred under power restrictions or Doze). Halving long leads until within
     * [LAST_LEAD] keeps countdown ticks closer to their target without requiring exact-alarm privileges.
     */
    internal fun approach(instant: Double, now: Double): Double =
        if (instant - now > LAST_LEAD) now + (instant - now) / 2 else instant

    private fun publishUnavailable(context: Context, manager: AppWidgetManager, kind: String, id: Int) {
        val row = Row.of(context, kind)
        val links = links(context, id)
        runCatching {
            manager.updateAppWidget(id, Inflater.unavailable(context, links.open(), row?.title))
        }.onSuccess {
            Store.savePublishedRevision(context, id, Store.PUBLISHED_UNAVAILABLE)
        }.onFailure { e ->
            Log.w(TAG, "widget $kind #$id: unavailable fallback: $e")
        }
    }

    /** Render placement [id] from [timeline]'s current entry (the preview without one); when the render next changes
     * by itself (a countdown's instant), or null. On failure when [mustReplace], publishes an account-free fallback. */
    private fun render(
        context: Context,
        manager: AppWidgetManager,
        store: Store,
        kind: String,
        id: Int,
        timeline: Timeline?,
        expectedRevision: String,
        now: Double,
        mustReplace: Boolean,
    ): Double? {
        val sizes = sizes(manager, id)
        val row = Row.of(context, kind)
        val isPreview = timeline == null
        val props = timeline?.current(now)?.props ?: row?.preview
        val configuration = Store.configuration(context, id) ?: row?.defaults()?.toString()
        val flat = FloatArray(sizes.size * 2) { i -> maxOf(0f, (if (i % 2 == 0) sizes[i / 2].width else sizes[i / 2].height) - 2 * INSET) }
        val answer = JSONObject(Native.render(dir(context), kind.toByteArray(), props?.toByteArray(), configuration?.toByteArray(), flat,
            now, context.resources.configuration.fontScale).decodeToString())
        if (answer.has("error")) {
            Log.w(TAG, "widget $kind: render: ${answer.getString("error")}")
            if (mustReplace) publishUnavailable(context, manager, kind, id)
            return null
        }
        val rendered = answer.getJSONArray("sizes")
        val appId = if (isPreview) null else answer.optString("appId").ifEmpty { null }
        val elapsed = SystemClock.elapsedRealtime()
        val links = links(context, id)
        val keyguard = isKeyguard(manager, id)
        val roots = List(rendered.length()) { i -> Node.parse(rendered.getJSONObject(i).getJSONObject("root")) }
        val next = roots.mapNotNull { changes(it, now) }.minOrNull()
        val views = inflateWithinBudget(
            context, links, now, elapsed, appId, sizes, roots,
            keyguard = keyguard,
            allowAppStorage = !isPreview,
            confinedReader = { base, parts ->
                Native.readConfined(base.absolutePath.toByteArray(), parts.joinToString("/").toByteArray())
            },
        ) ?: run {
            Log.w(TAG, "widget $kind: views stayed past $MAX_BYTES bytes even at minimum bitmap scale")
            if (mustReplace) publishUnavailable(context, manager, kind, id)
            return null
        }
        if (store.currentRevision() != expectedRevision) {
            Log.w(TAG, "widget $kind #$id: app-revision changed before publication; publishing unavailable")
            publishUnavailable(context, manager, kind, id)
            return null
        }
        // Clear any prior `unavailable` record BEFORE publishing live content so process death
        // before post-publication verification leaves this placement unknown (fail-closed).
        // Refuse live publication if clearing the prior record fails.
        if (!Store.savePublishedRevision(context, id, null)) {
            Log.w(TAG, "widget $kind #$id: failed to clear published record before publication; publishing unavailable")
            publishUnavailable(context, manager, kind, id)
            return null
        }
        try {
            manager.updateAppWidget(id, views)
        } catch (e: RuntimeException) {
            Log.w(TAG, "widget $kind #$id: updateAppWidget: $e")
            if (mustReplace) publishUnavailable(context, manager, kind, id)
            return null
        }
        if (store.currentRevision() != expectedRevision) {
            Log.w(TAG, "widget $kind #$id: app-revision changed during publication; replacing with unavailable")
            publishUnavailable(context, manager, kind, id)
            return null
        }
        Store.savePublishedRevision(context, id, Store.publishedToken(context, expectedRevision))
        return next
    }

    internal fun isKeyguard(manager: AppWidgetManager, id: Int): Boolean {
        val category = manager.getAppWidgetOptions(id).getInt(
            AppWidgetManager.OPTION_APPWIDGET_HOST_CATEGORY,
            AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN,
        )
        return (category and AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD) != 0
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
        keyguard: Boolean = false,
        allowAppStorage: Boolean = true,
        confinedReader: (File, List<String>) -> ByteArray? = WidgetAssets::readConfinedJvm,
    ): RemoteViews? {
        val density = context.resources.displayMetrics.density
        val start = density.coerceAtMost(3f)
        val scales = buildList {
            add(start)
            for (step in floatArrayOf(2f, 1.5f, 1f, 0.75f, 0.5f)) {
                if (step < start - 0.05f) add(step)
            }
        }
        for (scale in scales) {
            val budget = Painter.Budget(maxBitmapBytes)
            val variants = LinkedHashMap<SizeF, RemoteViews>()
            for (i in roots.indices) {
                variants[sizes[i]] = Inflater(
                    context, links, now, elapsed,
                    bitmapScale = scale, appId = appId, bitmapBudget = budget,
                    keyguard = keyguard, allowAppStorage = allowAppStorage,
                    confinedReader = confinedReader,
                ).widget(roots[i], INSET, sizes[i])
                if (budget.overflowed) break
            }
            if (!budget.overflowed && variants.size == roots.size) {
                val views = if (variants.size == 1) variants.values.first() else RemoteViews(variants)
                if (budget.totalBytes <= maxBitmapBytes && parcelBytes(views) <= maxBytes) return views
            }
            budget.recycleAll()
        }
        return null
    }

    internal fun parcelBytes(views: RemoteViews): Int =
        Parcel.obtain().let { p -> views.writeToParcel(p, 0); p.dataSize().also { p.recycle() } }

    /** The earliest instant a countdown, relative time, or interval progress in [node] changes by itself (D6). */
    internal fun changes(node: Node, now: Double, inComposite: Boolean = false, depth: Int = 0): Double? {
        val composite = inComposite || node.clipPath != null || (node.clip && !node.hasUniformRoundCorners()) ||
            node.opacity < 1f || (depth >= Inflater.MAX_DEPTH && (node.clip || node.href != null))
        val nextDepth = when {
            depth == 0 -> if (node.clip) 2 else 1
            node.clip || node.href != null -> depth + 1
            else -> depth
        }
        val intervalNext = node.progress?.let { p ->
            val start = p.start
            val end = p.end
            if (start != null && end != null && end > start && end > now) {
                if (now < start) start
                else minOf(end, now + maxOf(30_000.0, (end - start) / 20.0))
            } else null
        }
        val timeNext = node.time?.let { t ->
            when {
                t.format == "countdown" && t.datetime > now ->
                    if (composite) minOf(t.datetime, now + 60_000.0) else t.datetime
                t.format == "timer" && composite -> now + 60_000.0
                t.format == "relative" -> now + 60_000.0
                else -> null
            }
        }
        return listOfNotNull(
            timeNext,
            intervalNext,
            node.children.mapNotNull { changes(it, now, composite, nextDepth) }.minOrNull(),
        ).minOrNull()
    }

    /** Compute the next kind-wide alarm target across [due], [timeline], and all placed IDs' saved instants. */
    internal fun nextAlarmTarget(
        context: Context,
        due: Double,
        timeline: Timeline?,
        allPlaced: IntArray,
        now: Double,
    ): Double {
        var target = due
        timeline?.next(now)?.let { target = minOf(target, it) }
        var instant = Double.POSITIVE_INFINITY
        for (id in allPlaced) {
            Store.instant(context, id)?.takeIf { it.isFinite() }?.let { instant = minOf(instant, maxOf(now, it)) }
        }
        return minOf(target, approach(instant, now))
    }

    /** The placement's sizes in dp (`OPTION_APPWIDGET_SIZES`, else the portrait and landscape sizes), at most 16. */
    private fun sizes(manager: AppWidgetManager, id: Int): List<SizeF> {
        val options = manager.getAppWidgetOptions(id)
        @Suppress("DEPRECATION")
        val listed = options.getParcelableArrayList<SizeF>(AppWidgetManager.OPTION_APPWIDGET_SIZES).orEmpty()
        if (listed.isNotEmpty()) return listed.distinct().take(16)
        val minW = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH)
        val maxW = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH)
        val minH = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT)
        val maxH = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT)
        if (minW == 0 || minH == 0) return listOf(SizeF(110f, 110f))
        return listOf(SizeF(minW.toFloat(), maxH.toFloat()), SizeF(maxW.toFloat(), minH.toFloat())).distinct()
    }

    /** A placement's taps (D6): a link opens the app's activity at its URL, anywhere else the app. */
    private fun links(context: Context, id: Int): Links = object : Links {
        private fun activity(data: Uri?, code: Int): PendingIntent {
            val intent = Intent(Intent.ACTION_VIEW).setClassName(context, "dev.exact.app.MainActivity")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            if (data != null) intent.data = data else intent.action = Intent.ACTION_MAIN
            return PendingIntent.getActivity(context, code, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }

        override fun open() = activity(null, id * 64)
        override fun link(href: String, index: Int) = activity(Uri.parse(href), id * 64 + 1 + index)
    }

    /** One alarm per kind, at the earliest render or refresh due; inexact and not waking (D5). */
    private fun alarm(context: Context, kind: String, at: Double) {
        val provider = providerOf(context, kind) ?: return
        val intent = Intent(Provider.ACTION_TICK).setClassName(context, provider).setData(Uri.parse("exact-widget:$kind"))
        val pending = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val alarms = context.getSystemService(AlarmManager::class.java)
        alarms.set(AlarmManager.RTC, at.toLong(), pending)
    }

    /** The provider class of [kind], as the app's manifest names it (`dev.exact.widget.kind` meta-data). */
    fun providerOf(context: Context, kind: String): String? =
        AppWidgetManager.getInstance(context).getInstalledProvidersForPackage(context.packageName, null)
            .firstOrNull { Provider.kindOf(context, it.provider.className) == kind }?.provider?.className

    private fun dir(context: Context): ByteArray {
        android.system.Os.setenv("XDG_CACHE_HOME", context.cacheDir.absolutePath, true)
        android.system.Os.setenv("EXACT_PACKAGE", context.packageName, true)
        Native.assets(context.assets)
        return context.filesDir.absolutePath.toByteArray()
    }

    /** Half the binder's 1 MB transaction (D2). */
    private const val MAX_BYTES = 500_000
    private const val MAX_BITMAP_MEMORY_BYTES = 6L * 1024L * 1024L
    private const val MIN_BITMAP_MEMORY_BYTES = 1024L * 1024L
}

/** A kind's kept timeline and when its next refresh is due, and each placement's chosen configuration, outside backup
 * (`noBackupFilesDir/exact-widgets`): a timeline can hold account content. The timeline is kept with the APK cohort
 * and app revision it was made under, so an APK upgrade or foreground app session discards stale data (D8). */
internal class Store(private val context: Context, private val kind: String) {
    private val file = File(root(context), "$kind.json")
    private val invalidFile = File(root(context), ".invalid-$kind.txt")

    private fun readRaw(): JSONObject? = runCatching { JSONObject(file.readText()) }.getOrNull()

    private fun read(revision: String? = currentRevision()): JSONObject? {
        if (revision.isNullOrEmpty()) return null
        return readRaw()?.takeIf {
            it.optString("cohort") == cohort(context) && it.has("revision") && it.optString("revision") == revision
        }
    }

    fun currentRevision(): String? = appRevision(context)

    fun isRevisionStale(revision: String? = currentRevision()): Boolean {
        val raw = readRaw() ?: return false
        if (revision.isNullOrEmpty()) return true
        return raw.optString("cohort") != cohort(context) || !raw.has("revision") || raw.optString("revision") != revision
    }

    fun entryId(revision: String? = currentRevision()): String? =
        read(revision)?.optString("entry")?.ifEmpty { null }

    /** Persist a durable invalidation marker in a sibling file when `$kind.json` could not be cleared or replaced,
     * keyed to the superseded entry UUID so a later process restart cannot reuse the un-deleted timeline. */
    fun markInvalidated(revision: String, supersededEntry: String?): Boolean {
        if (revision.isEmpty()) return false
        val payload = "${cohort(context)}|$revision|${supersededEntry.orEmpty()}"
        return runCatching {
            val tmp = File(invalidFile.parentFile, ".${invalidFile.name}.tmp")
            tmp.writeText(payload)
            if (!tmp.renameTo(invalidFile)) {
                invalidFile.writeText(payload)
                tmp.delete()
            }
            true
        }.getOrDefault(false)
    }

    fun clearInvalidated(): Boolean = !invalidFile.exists() || invalidFile.delete()

    fun isInvalidated(revision: String? = currentRevision()): Boolean {
        if (revision.isNullOrEmpty() || !invalidFile.exists()) return false
        val raw = runCatching { invalidFile.readText().trim() }.getOrNull() ?: return true
        val parts = raw.split('|')
        if (parts.size < 3) return true
        val c = cohort(context)
        if (parts[0] != c || parts[1] != revision) {
            clearInvalidated()
            return false
        }
        val superseded = parts[2]
        val current = read(revision) ?: return true
        if (current.optBoolean("unavailable", false)) {
            clearInvalidated()
            return false
        }
        val currentEntry = current.optString("entry", "")
        if (currentEntry.isNotEmpty() && currentEntry != superseded) {
            clearInvalidated()
            return false
        }
        return true
    }

    fun isUnavailable(revision: String? = currentRevision()): Boolean = read(revision)?.optBoolean("unavailable", false) == true

    fun timeline(revision: String? = currentRevision()): Timeline? =
        read(revision)?.optJSONArray("timeline")?.let { runCatching { Timeline.admit(it.toString()) }.getOrNull() }

    fun due(revision: String? = currentRevision()): Double = read(revision)?.optDouble("due", 0.0) ?: 0.0

    fun keep(timeline: Timeline, due: Double, revision: String = currentRevision() ?: ""): Boolean {
        if (revision.isEmpty()) return false
        return write(
            JSONObject()
                .put("cohort", cohort(context))
                .put("revision", revision)
                .put("entry", java.util.UUID.randomUUID().toString())
                .put("timeline", org.json.JSONArray(timeline.json()))
                .put("due", due),
        )
    }

    fun retry(due: Double, revision: String = currentRevision() ?: "", unavailable: Boolean = false): Boolean {
        if (revision.isEmpty()) return false
        val current = readRaw()?.takeIf {
            it.optString("cohort") == cohort(context) && it.has("revision") && it.optString("revision") == revision
        }
        val next = if (unavailable) {
            JSONObject()
                .put("cohort", cohort(context))
                .put("revision", revision)
                .put("unavailable", true)
                .put("due", due)
        } else {
            (current ?: JSONObject().put("cohort", cohort(context)).put("revision", revision)).put("due", due)
        }
        return write(next)
    }

    fun clear(): Boolean {
        if (!file.exists() || file.delete()) return true
        // Fall back to truncating so corrupt 0-byte JSON cannot be parsed back as a cached timeline.
        runCatching { java.io.FileOutputStream(file, false).close() }
        return !file.exists() || file.length() == 0L
    }

    private fun write(o: JSONObject): Boolean = runCatching {
        val temporary = File(file.parentFile, ".${file.name}.tmp")
        temporary.writeText(o.toString())
        if (!temporary.renameTo(file)) {
            file.writeText(o.toString())
            temporary.delete()
        }
        true
    }.getOrDefault(false)

    companion object {
        private fun root(context: Context) = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }

        internal fun publishedToken(context: Context, revision: String): String =
            "${cohort(context)}|$revision"

        private fun cohort(context: Context): String {
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            return "${info.longVersionCode}-${info.lastUpdateTime}"
        }

        /** Current app revision token: `null` when a store write or drain is pending or marker is corrupt/empty,
         * else a non-empty token (initializing one atomically without overwriting concurrent app writes if absent). */
        private fun appRevision(context: Context): String? {
            val dir = root(context)
            if (File(dir, "store-write-pending").exists() || File(dir, "store-drain-pending").exists()) return null
            val f = File(dir, "app-revision")
            if (!f.exists()) {
                val initToken = java.util.UUID.randomUUID().toString()
                val tmp = File(dir, ".app-revision-init-$initToken.tmp")
                val initialized = runCatching {
                    java.io.FileOutputStream(tmp).use { out ->
                        out.write(initToken.toByteArray())
                        out.fd.sync()
                    }
                    try {
                        java.nio.file.Files.createLink(f.toPath(), tmp.toPath())
                        true
                    } catch (_: java.nio.file.FileAlreadyExistsException) {
                        true
                    } catch (_: Throwable) {
                        // Fall back to an atomic rename of the fully-written temp file under an exclusive lock
                        // when the filesystem or SELinux denies hard links, so a crash never leaves a 0-byte file.
                        val lockFile = File(dir, ".app-revision-init.lock")
                        java.io.RandomAccessFile(lockFile, "rw").use { raf ->
                            raf.channel.lock().use {
                                if (File(dir, "store-write-pending").exists() || File(dir, "store-drain-pending").exists()) {
                                    false
                                } else if (f.exists()) {
                                    true
                                } else {
                                    tmp.renameTo(f) || f.exists()
                                }
                            }
                        }
                    }
                }.getOrDefault(false)
                tmp.delete()
                if (File(dir, "store-write-pending").exists() || File(dir, "store-drain-pending").exists()) return null
                if (!initialized && !f.exists()) return null
            }
            return runCatching { f.readText().trim().ifEmpty { null } }.getOrNull()
        }

        internal const val PUBLISHED_UNAVAILABLE = "unavailable"

        private fun configurationFile(dir: File, id: Int) = File(dir, "configuration-$id.json")

        private fun configurationFile(context: Context, id: Int) = configurationFile(root(context), id)

        private fun instantFile(dir: File, id: Int) = File(dir, "instant-$id.txt")

        private fun publishedFile(dir: File, id: Int) = File(dir, "published-$id.txt")

        fun configuration(context: Context, id: Int): String? = runCatching { configurationFile(context, id).readText() }.getOrNull()

        fun configure(context: Context, id: Int, choices: JSONObject) = configurationFile(context, id).writeText(choices.toString())

        fun publishedRevision(context: Context, id: Int): String? =
            runCatching { publishedFile(root(context), id).readText().trim().ifEmpty { null } }.getOrNull()

        fun savePublishedRevision(context: Context, id: Int, revision: String?): Boolean =
            runCatching {
                val f = publishedFile(root(context), id)
                if (revision.isNullOrEmpty()) {
                    !f.exists() || f.delete()
                } else {
                    val tmp = File(f.parentFile, ".${f.name}.tmp")
                    tmp.writeText(revision)
                    if (!tmp.renameTo(f)) {
                        f.writeText(revision)
                        tmp.delete()
                    }
                    true
                }
            }.getOrDefault(false)

        fun saveInstant(context: Context, id: Int, next: Double?) {
            runCatching {
                val f = instantFile(root(context), id)
                if (next == null || !next.isFinite()) {
                    f.delete()
                } else {
                    val tmp = File(f.parentFile, ".${f.name}.tmp")
                    tmp.writeText(next.toString())
                    if (!tmp.renameTo(f)) {
                        f.writeText(next.toString())
                        tmp.delete()
                    }
                }
            }
        }

        fun instant(context: Context, id: Int): Double? =
            runCatching { instantFile(root(context), id).readText().trim().toDouble() }.getOrNull()?.takeIf { it.isFinite() }

        fun forget(context: Context, id: Int) {
            val dir = root(context)
            configurationFile(dir, id).delete()
            instantFile(dir, id).delete()
            publishedFile(dir, id).delete()
        }

        /** Remap restored configurations, instants, and published revisions in parallel through temporary files so
         * overlapping shifts and cycles never clobber a source waiting to move. */
        fun move(context: Context, old: IntArray, new: IntArray) {
            moveSeries(root(context), old, new, ::configurationFile, "configuration")
            moveSeries(root(context), old, new, ::instantFile, "instant")
            moveSeries(root(context), old, new, ::publishedFile, "published")
        }

        private fun moveSeries(
            dir: File,
            old: IntArray,
            new: IntArray,
            fileOf: (File, Int) -> File,
            tag: String,
        ) {
            val pairs = old.zip(new)
            if (pairs.isEmpty()) return
            val token = java.util.UUID.randomUUID().toString()
            val staged = ArrayList<Pair<File, Int>>()
            val clear = ArrayList<Int>()
            val keep = HashSet<Int>()
            for ((index, pair) in pairs.withIndex()) {
                val (from, to) = pair
                if (from == to) {
                    keep += to
                    continue
                }
                val temp = File(dir, ".$tag-restore-$token-$index.tmp")
                if (fileOf(dir, from).renameTo(temp)) {
                    staged += temp to to
                } else {
                    clear += to
                }
            }
            val targets = staged.map { it.second }.toSet()
            for (to in clear) {
                if (to !in targets && to !in keep) fileOf(dir, to).delete()
            }
            for ((temp, to) in staged) {
                val target = fileOf(dir, to)
                if (!temp.renameTo(target)) {
                    target.delete()
                    if (!temp.renameTo(target)) temp.delete()
                }
            }
        }
    }
}
