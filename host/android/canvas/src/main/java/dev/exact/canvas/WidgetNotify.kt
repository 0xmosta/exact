package dev.exact.canvas

import android.app.Activity
import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.FileObserver
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.util.UUID

/**
 * Coordinates home-screen widget updates, OTA generation publication, API 35+ preview refreshes, and in-app pinning
 * without linking `:widgets` into `:canvas`: every interaction crosses the process boundary via [AppWidgetManager] and
 * explicit broadcasts, so widgetless APKs carry zero `:widgets` code or runtime work.
 */
object WidgetNotify {
    private const val ACTION_REFRESH_PREVIEWS = "dev.exact.widgets.REFRESH_PREVIEWS"
    private const val IMMEDIATE_THROTTLE_MS = 250L
    private const val DEBOUNCE_MS = 500L
    private const val MAX_DEBOUNCE_WAIT_MS = 1_500L
    private const val IN_IGNORED = 0x00008000
    private const val APP_REVISION_FILE = "app-revision"
    private const val LAST_BROADCAST_REVISION_FILE = "last-broadcast-revision"
    private const val LAST_BROADCAST_GENERATION_FILE = "last-broadcast-generation"
    private const val PREVIEW_REFRESH_PENDING_FILE = "preview-refresh-pending"
    private const val WRITE_PENDING_FILE = "store-write-pending"
    private const val DRAIN_PENDING_FILE = "store-drain-pending"
    private const val SEARCH_PENDING_FILE = "search-index-write-pending"
    private const val GENERATION_FILE = "generation.json"

    private val watchLock = Any()
    private var watchHandler: Handler? = null
    private var reconcileHandler: Handler? = null
    private var pending: Runnable? = null
    private var firstDirtyAtMs = 0L
    private var lastImmediateAtMs = 0L
    private var lastSettledAtMs = 0L
    private var observer: FileObserver? = null
    @Volatile private var cachedHasWidgets: Boolean? = null
    @Volatile private var lastStateDir: String? = null
    private val configured = java.util.concurrent.atomic.AtomicBoolean(false)
    private val previewsRequested = java.util.concurrent.atomic.AtomicBoolean(false)
    @Volatile private var lastPreviewConfigKey: String? = null
    private val drainLock = Any()
    private var activeDrainToken: String? = null
    private var reconcilingDrain = false
    private var reconcilePending = false
    private var reconcileOrphanWrites = false
    private class PinnedFd(
        val fd: java.io.FileDescriptor,
        private val closeFn: () -> Unit,
    ) {
        @Volatile var closed = false
            private set

        fun close() {
            if (closed) return
            closed = true
            runCatching { closeFn() }
        }
    }

    private var orphanRepairNeeded = false
    private var orphanWriteFileKey: Any? = null
    private var orphanWritePin: PinnedFd? = null
    private var reconcileRetryAttempts = 0
    private var reconcileWaitingRetry: Runnable? = null
    private var activeReconcileKey: String? = null
    private var reconcileExhaustedKey: String? = null
    private var reconcileWriteEpoch = 0L
    private var broadcastRetryPending = false
    private var broadcastRetryAttempts = 0
    private var broadcastRetryRefreshPreviews = false
    private var previewRequestEpoch = 0L
    private val searchWriteLock = Any()
    private var searchWriteInflight = 0
    @Volatile internal var drainDirect: (Int) -> Boolean = { ms ->
        runCatching { Exact.drainStore(ms.toLong()) }.getOrDefault(false)
    }
    @Volatile internal var deleteDrainPendingOverride: ((File) -> Boolean)? = null

    /** Optional test override so Robolectric can advance the dispatch looper deterministically. */
    @Volatile internal var testHandlerOverride: Handler? = null

    private fun ensureWatchHandlerLocked(): Handler {
        testHandlerOverride?.let { return it }
        watchHandler?.let { return it }
        val thread = HandlerThread("exact-widget-watch").apply {
            isDaemon = true
            start()
        }
        return Handler(thread.looper).also { watchHandler = it }
    }

    /** Dedicated daemon handler for blocking `drainDirect(2_000)` reconcile work so broadcasts never queue behind it. */
    private fun ensureReconcileHandlerLocked(): Handler {
        testHandlerOverride?.let { return it }
        reconcileHandler?.let { return it }
        val thread = HandlerThread("exact-widget-reconcile").apply {
            isDaemon = true
            start()
        }
        return Handler(thread.looper).also { reconcileHandler = it }
    }

    /** Block until all currently queued messages on the watch and reconcile handlers finish (unit tests only). */
    internal fun awaitWatchIdleForTests(timeoutMs: Long = 5_000L) {
        val handlers = synchronized(watchLock) {
            listOfNotNull(testHandlerOverride ?: watchHandler, if (testHandlerOverride == null) reconcileHandler else null)
        }
        for (h in handlers) {
            if (Looper.myLooper() == h.looper) continue
            val latch = java.util.concurrent.CountDownLatch(1)
            h.post { latch.countDown() }
            latch.await(timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
        }
    }

    /** Reset process-wide caches in Robolectric unit tests. */
    internal fun resetForTests() {
        cachedHasWidgets = null
        lastStateDir = null
        configured.set(false)
        previewsRequested.set(false)
        lastPreviewConfigKey = null
        synchronized(watchLock) {
            observer?.stopWatching()
            observer = null
            watchHandler?.removeCallbacksAndMessages(null)
            reconcileHandler?.removeCallbacksAndMessages(null)
            testHandlerOverride?.removeCallbacksAndMessages(null)
            pending = null
            firstDirtyAtMs = 0L
            lastImmediateAtMs = 0L
            lastSettledAtMs = 0L
            reconcilingDrain = false
            reconcilePending = false
            reconcileOrphanWrites = false
            orphanRepairNeeded = false
            closeOrphanWritePinLocked()
            reconcileRetryAttempts = 0
            reconcileWaitingRetry = null
            activeReconcileKey = null
            reconcileExhaustedKey = null
            reconcileWriteEpoch = 0L
            broadcastRetryPending = false
            broadcastRetryAttempts = 0
            broadcastRetryRefreshPreviews = false
            previewRequestEpoch = 0L
        }
        synchronized(drainLock) { activeDrainToken = null }
        synchronized(searchWriteLock) { searchWriteInflight = 0 }
        testHandlerOverride = null
        deleteDrainPendingOverride = null
        drainDirect = { ms -> runCatching { Exact.drainStore(ms.toLong()) }.getOrDefault(false) }
    }

    /** Whether this APK declares at least one home-screen widget provider (Android 12+), fail-safe on IPC errors
     * without activating widget state on widgetless APKs or TV/Wear devices lacking `FEATURE_APP_WIDGETS`. */
    fun hasWidgets(context: Context): Boolean {
        cachedHasWidgets?.let { return it }
        if (Build.VERSION.SDK_INT < 31) {
            cachedHasWidgets = false
            return false
        }
        return try {
            val manager = context.getSystemService(AppWidgetManager::class.java)
            if (manager == null) {
                val pm = context.packageManager
                if (!pm.hasSystemFeature(PackageManager.FEATURE_APP_WIDGETS)) return false
                val intent = Intent(AppWidgetManager.ACTION_APPWIDGET_UPDATE).setPackage(context.packageName)
                val receivers = if (Build.VERSION.SDK_INT >= 33) {
                    pm.queryBroadcastReceivers(
                        intent,
                        PackageManager.ResolveInfoFlags.of(PackageManager.GET_META_DATA.toLong()),
                    )
                } else {
                    @Suppress("DEPRECATION")
                    pm.queryBroadcastReceivers(intent, PackageManager.GET_META_DATA)
                }
                return receivers.any {
                    it.activityInfo?.metaData?.containsKey(AppWidgetManager.META_DATA_APPWIDGET_PROVIDER) == true
                }
            }
            val present = manager.getInstalledProvidersForPackage(context.packageName, null).isNotEmpty()
            cachedHasWidgets = present
            present
        } catch (_: Throwable) {
            // Transient AppWidgetService IPC failure: fail safe without caching a false negative.
            true
        }
    }

    /**
     * Expose the widget state directory and APK cohort via `Os.setenv` before native library load, and repair any
     * stranded search-index pending marker. Does NOT load `libexactcanvas.so`, start `FileObserver`, or run native
     * drain reconciliation; those run in [configureForExtension] after `Native.environment` has installed env vars.
     */
    internal fun configure(app: Context) {
        if (!hasWidgets(app)) return
        if (!configured.compareAndSet(false, true)) return
        val dir = File(app.noBackupFilesDir, "exact-widgets").apply { mkdirs() }
        lastStateDir = dir.absolutePath
        Os.setenv("EXACT_WIDGET_STATE_DIR", dir.absolutePath, true)
        val info = app.packageManager.getPackageInfo(app.packageName, 0)
        Os.setenv("EXACT_WIDGET_APK_COHORT", "${info.longVersionCode}-${info.lastUpdateTime}", true)
        repairStrandedSearchIndexMarker(app.applicationContext)
    }

    /** Push the configured widget state directory into Rust via JNI (safe under ARM translation). */
    internal fun syncNativeStateDir() {
        lastStateDir?.let { dir ->
            try {
                Native.setWidgetStateDir(dir)
            } catch (_: LinkageError) {
            }
        }
    }

    /** Post-library-load widget state setup invoked after `Native.environment` in `ExactActivity`/`Headless` and by
     * cold extension workers; avoids mutating `Os.setenv` post-load and starts watching + cold orphan repair safely. */
    internal fun configureForExtension(context: Context) {
        val app = context.applicationContext
        if (!hasWidgets(app)) return
        val dir = stateDir(app).apply { mkdirs() }
        lastStateDir = dir.absolutePath
        syncNativeStateDir()
        repairStrandedSearchIndexMarker(app)
        watch(app, dir)
        if (Build.VERSION.SDK_INT >= 35 && previewsRequested.compareAndSet(false, true)) {
            val key = previewConfigKey(app)
            val epochBefore = synchronized(watchLock) { previewRequestEpoch }
            if (refreshPreviews(app)) {
                lastPreviewConfigKey = key
                clearPreviewPendingIfUnchanged(dir, epochBefore)
            } else {
                previewsRequested.set(false)
                scheduleBroadcastRetryIfNeeded(app, dir, refreshPreviews = true)
            }
        }
    }

    private fun previewConfigKey(context: Context): String {
        val cfg = context.resources.configuration
        return "${cfg.locales.toLanguageTags()}|${cfg.fontScale}"
    }

    /** Refresh API 35+ picker previews when locale or font scale changed (including while no Activity was alive). */
    fun refreshPreviewsIfConfigChanged(context: Context) {
        if (Build.VERSION.SDK_INT < 35 || !hasWidgets(context)) return
        val app = context.applicationContext
        val key = previewConfigKey(app)
        if (lastPreviewConfigKey != key) {
            val dir = stateDir(app)
            val epochBefore = synchronized(watchLock) { previewRequestEpoch }
            if (refreshPreviews(app)) {
                lastPreviewConfigKey = key
                previewsRequested.set(true)
                clearPreviewPendingIfUnchanged(dir, epochBefore)
            } else {
                scheduleBroadcastRetryIfNeeded(app, dir, refreshPreviews = true)
            }
        }
    }

    private fun markPreviewPendingLocked(dir: File) {
        if (Build.VERSION.SDK_INT < 35) return
        broadcastRetryRefreshPreviews = true
        previewRequestEpoch++
        writeTokenAtomic(File(dir, PREVIEW_REFRESH_PENDING_FILE), "1", sync = false)
    }

    private fun hasPendingPreviewRefresh(dir: File): Boolean =
        Build.VERSION.SDK_INT >= 35 && (
            synchronized(watchLock) { broadcastRetryRefreshPreviews } ||
                File(dir, PREVIEW_REFRESH_PENDING_FILE).exists()
            )

    private fun clearPreviewPendingIfUnchanged(dir: File, epochBefore: Long) {
        if (Build.VERSION.SDK_INT < 35) return
        synchronized(watchLock) {
            if (previewRequestEpoch != epochBefore) return
            val marker = File(dir, PREVIEW_REFRESH_PENDING_FILE)
            if (!marker.exists() || marker.delete()) {
                broadcastRetryRefreshPreviews = false
            }
        }
    }

    private fun repairStrandedSearchIndexMarker(app: Context) {
        val dir = stateDir(app)
        val pendingFile = File(dir, SEARCH_PENDING_FILE)
        synchronized(searchWriteLock) {
            if (searchWriteInflight == 0 && pendingFile.exists()) {
                if (bumpAppRevision(app)) {
                    if (!pendingFile.delete()) invalidateFailClosed(dir, pendingFile)
                } else {
                    invalidateFailClosed(dir, pendingFile)
                }
            }
        }
    }

    private fun installObserverLocked(app: Context, dir: File) {
        if (Build.VERSION.SDK_INT < 29 || observer != null) return
        if (!dir.isDirectory && !dir.mkdirs()) return
        val mask = FileObserver.MOVED_TO or FileObserver.CLOSE_WRITE or FileObserver.CREATE or
            FileObserver.DELETE or FileObserver.DELETE_SELF or FileObserver.MOVE_SELF
        val watcher = object : FileObserver(dir, mask) {
            override fun onEvent(event: Int, path: String?) {
                val masked = event and ALL_EVENTS
                if ((masked and (DELETE_SELF or MOVE_SELF)) != 0 || (event and IN_IGNORED) != 0) {
                    handleObserverInvalidated(app, dir, this)
                    return
                }
                val name = path ?: return
                handleFileEvent(app, dir, masked, name)
            }
        }
        runCatching { watcher.startWatching() }.onSuccess { observer = watcher }
    }

    internal fun handleObserverInvalidated(
        app: Context,
        dir: File,
        source: FileObserver? = null,
    ) {
        val replaced = synchronized(watchLock) {
            if (source != null && observer !== source) {
                false
            } else {
                observer?.stopWatching()
                observer = null
                closeOrphanWritePinLocked()
                reconcileExhaustedKey = null
                if (!hasZeroRev(dir)) clearOrphanRepairLocked()
                installObserverLocked(app, dir)
                true
            }
        }
        if (replaced) {
            dispatchBroadcastNow(app, refreshPreviews = hasPendingPreviewRefresh(dir))
            triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true, wakeWaiting = true)
        }
    }

    private fun watch(app: Context, dir: File) {
        if (Build.VERSION.SDK_INT < 29) return
        synchronized(watchLock) {
            if (observer != null) {
                broadcastRetryAttempts = 0
            } else {
                installObserverLocked(app, dir)
                pinColdWriteOrphanLocked(File(dir, WRITE_PENDING_FILE))
                orphanRepairNeeded = orphanWriteFileKey != null || hasZeroRev(dir)
            }
        }
        val wantPreviews = hasPendingPreviewRefresh(dir)
        if (needsStartupBroadcast(dir) || wantPreviews) {
            dispatchBroadcastNow(app, refreshPreviews = wantPreviews)
        }
        triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true)
    }

    private fun alreadyBroadcastCurrentRev(dir: File): Boolean {
        val rev = readNonEmptyToken(File(dir, APP_REVISION_FILE)) ?: return false
        return rev == readNonEmptyToken(File(dir, LAST_BROADCAST_REVISION_FILE))
    }

    internal fun handleFileEvent(app: Context, dir: File, masked: Int, name: String) {
        val isPending = name == WRITE_PENDING_FILE || name == DRAIN_PENDING_FILE || name == SEARCH_PENDING_FILE
        val isWrite = (masked and (FileObserver.CREATE or FileObserver.MOVED_TO or FileObserver.CLOSE_WRITE)) != 0
        val isDelete = (masked and FileObserver.DELETE) != 0
        val background = !Exact.live || Exact.isHidden()
        when {
            name == GENERATION_FILE && (isWrite || isDelete) -> dispatchBroadcastNow(app, refreshPreviews = true)
            isPending && isWrite -> {
                val isNewMarker = (masked and (FileObserver.MOVED_TO or FileObserver.CREATE)) != 0
                val isStoreMarker = name == WRITE_PENDING_FILE || name == DRAIN_PENDING_FILE
                if (isStoreMarker) {
                    synchronized(watchLock) {
                        if (isNewMarker) reconcileWriteEpoch++
                        if (reconcileExhaustedKey != null &&
                            (isNewMarker || reconcileKey(dir) != reconcileExhaustedKey)
                        ) {
                            reconcileExhaustedKey = null
                        }
                    }
                }
                if (background) {
                    val now = SystemClock.elapsedRealtime()
                    val fireNow = synchronized(watchLock) {
                        if (now - lastImmediateAtMs >= IMMEDIATE_THROTTLE_MS) {
                            lastImmediateAtMs = now
                            true
                        } else {
                            false
                        }
                    }
                    if (fireNow) dispatchBroadcastNow(app, refreshPreviews = false)
                    else scheduleDebounced(app, IMMEDIATE_THROTTLE_MS)
                } else {
                    scheduleDebounced(app, DEBOUNCE_MS)
                }
            }
            (isPending && isDelete) || (name == APP_REVISION_FILE && isWrite) -> {
                if (name == WRITE_PENDING_FILE || name == APP_REVISION_FILE) {
                    if (name == WRITE_PENDING_FILE) {
                        synchronized(watchLock) {
                            closeOrphanWritePinLocked()
                            if (!hasZeroRev(dir)) clearOrphanRepairLocked()
                        }
                    }
                    triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = name == WRITE_PENDING_FILE)
                } else if (name == DRAIN_PENDING_FILE) {
                    synchronized(watchLock) {
                        if (reconcileKey(dir) == null) {
                            reconcileExhaustedKey = null
                            clearOrphanRepairLocked()
                        }
                    }
                }
                // While any pending marker remains on disk, widgets stay fail-closed and were already woken
                // when the marker appeared; suppress redundant app-revision broadcasts until pending clears.
                if (name == APP_REVISION_FILE && hasAnyPendingMarker(dir)) return
                if (!hasAnyPendingMarker(dir) &&
                    (name == APP_REVISION_FILE || name == DRAIN_PENDING_FILE) &&
                    alreadyBroadcastCurrentRev(dir)
                ) {
                    return
                }
                if (background) {
                    val now = SystemClock.elapsedRealtime()
                    val fireNow = synchronized(watchLock) {
                        if (now - lastSettledAtMs >= IMMEDIATE_THROTTLE_MS) {
                            lastSettledAtMs = now
                            true
                        } else {
                            false
                        }
                    }
                    if (fireNow) dispatchBroadcastNow(app, refreshPreviews = false)
                    else scheduleDebounced(app, IMMEDIATE_THROTTLE_MS)
                } else {
                    scheduleDebounced(app, DEBOUNCE_MS)
                }
            }
        }
    }

    /** Re-kick any cold-start orphan-write repair or failed startup broadcast once [Owner.boot] finishes. */
    internal fun onOwnerReady(context: Context) {
        val app = context.applicationContext
        if (!hasWidgets(app)) return
        val dir = stateDir(app)
        synchronized(watchLock) {
            if (observer == null) return
            broadcastRetryAttempts = 0
        }
        triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true, wakeWaiting = true)
        val wantPreviews = hasPendingPreviewRefresh(dir)
        if (needsStartupBroadcast(dir) || wantPreviews) {
            dispatchBroadcastNow(app, refreshPreviews = wantPreviews)
        }
    }

    private fun readNonEmptyToken(file: File): String? =
        runCatching { file.takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.isNotEmpty() } }.getOrNull()

    private fun hasAnyPendingMarker(dir: File): Boolean =
        File(dir, WRITE_PENDING_FILE).exists() ||
            File(dir, DRAIN_PENDING_FILE).exists() ||
            File(dir, SEARCH_PENDING_FILE).exists()

    private fun currentGenerationTag(dir: File): String {
        val genFile = File(dir, GENERATION_FILE)
        if (!genFile.isFile) return "embedded"
        return runCatching {
            val digest = java.security.MessageDigest.getInstance("SHA-256").digest(genFile.readBytes())
                .joinToString("") { "%02x".format(it) }
            "ota:$digest"
        }.getOrElse { "ota:${genFile.length()}-${genFile.lastModified()}" }
    }

    private fun needsStartupBroadcast(dir: File): Boolean {
        if (hasAnyPendingMarker(dir)) return true
        if (Build.VERSION.SDK_INT >= 35 && File(dir, PREVIEW_REFRESH_PENDING_FILE).exists()) return true
        val revFile = File(dir, APP_REVISION_FILE)
        if (revFile.exists() && revFile.length() == 0L) return true
        val rev = readNonEmptyToken(revFile)
        if (rev != null && rev != readNonEmptyToken(File(dir, LAST_BROADCAST_REVISION_FILE))) return true
        val genTag = currentGenerationTag(dir)
        val notifiedGen = readNonEmptyToken(File(dir, LAST_BROADCAST_GENERATION_FILE))
        if (genTag != "embedded") return genTag != notifiedGen
        return notifiedGen != null && notifiedGen != "embedded"
    }

    private fun stateDir(context: Context): File = File(context.noBackupFilesDir, "exact-widgets")

    private fun writeTokenAtomic(target: File, text: String, sync: Boolean = false): Boolean {
        var temp: File? = null
        return runCatching {
            val parent = target.parentFile ?: return false
            if (!parent.isDirectory && !parent.mkdirs()) return false
            val tmp = File(parent, ".${target.name}.${UUID.randomUUID()}.tmp")
            temp = tmp
            FileOutputStream(tmp).use { out ->
                out.write(text.toByteArray(Charsets.UTF_8))
                if (sync) out.fd.sync()
            }
            if (!tmp.renameTo(target)) {
                tmp.delete()
                return false
            }
            true
        }.getOrElse {
            runCatching { temp?.delete() }
            false
        }
    }

    private fun invalidateFailClosed(dir: File, pendingMarker: File): Boolean {
        runCatching { dir.mkdirs() }
        val truncatedPending = runCatching {
            FileOutputStream(pendingMarker, false).close()
            true
        }.getOrDefault(false)
        val revFile = File(dir, APP_REVISION_FILE)
        val truncatedRev = runCatching {
            FileOutputStream(revFile, false).close()
            revFile.length() == 0L
        }.getOrDefault(false)
        return truncatedPending || truncatedRev
    }

    /**
     * Advance `app-revision` to a fresh non-repeating token (atomic temp + fsync + rename).
     * No-op returning `false` when the APK declares no widgets.
     */
    fun bumpAppRevision(context: Context): Boolean {
        if (!hasWidgets(context)) return false
        val target = File(stateDir(context), APP_REVISION_FILE)
        val ok = writeTokenAtomic(target, UUID.randomUUID().toString(), sync = true)
        if (!ok) {
            runCatching { target.parentFile?.mkdirs(); FileOutputStream(target, false).close() }
        }
        return ok
    }

    /**
     * Arm `search-index-write-pending` BEFORE mutating `exact-content-index.json` so any crash or concurrent widget
     * refresh fails closed rather than reading stale cached timelines. Returns `false` if neither the pending marker
     * nor a 0-byte `app-revision` could be established; callers MUST refuse to mutate the index file on `false`.
     */
    fun beginSearchIndexWrite(context: Context): Boolean {
        if (!hasWidgets(context)) return true
        val dir = stateDir(context)
        val pendingFile = File(dir, SEARCH_PENDING_FILE)
        synchronized(searchWriteLock) {
            val ok = writeTokenAtomic(pendingFile, UUID.randomUUID().toString(), sync = false) ||
                invalidateFailClosed(dir, pendingFile)
            if (ok) searchWriteInflight++
            return ok
        }
    }

    /**
     * Complete a `@exact/search-index` mutation paired with [beginSearchIndexWrite]. Advances `app-revision` BEFORE
     * clearing `search-index-write-pending` once all in-flight index writes succeed; keeps markers fail-closed on failure.
     */
    fun endSearchIndexWrite(context: Context, succeeded: Boolean): Boolean {
        if (!hasWidgets(context)) return succeeded
        val app = context.applicationContext
        val dir = stateDir(app)
        val pendingFile = File(dir, SEARCH_PENDING_FILE)
        val ok = synchronized(searchWriteLock) {
            if (searchWriteInflight > 0) searchWriteInflight--
            if (!succeeded) {
                invalidateFailClosed(dir, pendingFile)
                false
            } else if (searchWriteInflight > 0) {
                true
            } else if (bumpAppRevision(app) && (!pendingFile.exists() || pendingFile.delete())) {
                true
            } else {
                invalidateFailClosed(dir, pendingFile)
                false
            }
        }
        debounced(app)
        return ok
    }

    /**
     * Schedule a coalesced widget update 500 ms after the last write, capped at [MAX_DEBOUNCE_WAIT_MS] from the first
     * write in a continuous burst so ongoing writes can never starve sign-out invalidation.
     */
    fun debounced(context: Context) {
        if (!hasWidgets(context)) return
        scheduleDebounced(context.applicationContext, DEBOUNCE_MS)
    }

    private fun scheduleDebounced(app: Context, delayMs: Long) {
        synchronized(watchLock) {
            val handler = ensureWatchHandlerLocked()
            val now = SystemClock.elapsedRealtime()
            if (firstDirtyAtMs == 0L) firstDirtyAtMs = now
            val maxRemaining = (firstDirtyAtMs + MAX_DEBOUNCE_WAIT_MS - now).coerceAtLeast(0L)
            val delay = minOf(delayMs, maxRemaining)
            pending?.let { handler.removeCallbacks(it) }
            val task = Runnable {
                val dir = stateDir(app)
                val (wantPreviews, previewEpoch) = synchronized(watchLock) {
                    pending = null
                    firstDirtyAtMs = 0L
                    if (!broadcastRetryPending) broadcastRetryAttempts = 0
                    val want = broadcastRetryRefreshPreviews ||
                        (Build.VERSION.SDK_INT >= 35 && File(dir, PREVIEW_REFRESH_PENDING_FILE).exists())
                    want to previewRequestEpoch
                }
                if (broadcastUpdate(app, refreshPreviews = wantPreviews)) {
                    if (wantPreviews) clearPreviewPendingIfUnchanged(dir, previewEpoch)
                } else {
                    scheduleBroadcastRetryIfNeeded(app, dir, wantPreviews)
                }
            }
            pending = task
            handler.postDelayed(task, delay)
        }
    }

    /** Send widget broadcasts synchronously on the caller's thread (e.g. `ExactActivity.onStop`), cancelling any
     * queued debounced wake under [watchLock] so broadcasts reach AMS before the process freezes or stops. */
    private fun broadcastNowSync(app: Context, refreshPreviews: Boolean) {
        val dir = stateDir(app)
        val now = SystemClock.elapsedRealtime()
        val (wantPreviews, previewEpoch) = synchronized(watchLock) {
            pending?.let {
                watchHandler?.removeCallbacks(it)
                testHandlerOverride?.removeCallbacks(it)
            }
            pending = null
            firstDirtyAtMs = 0L
            lastImmediateAtMs = now
            lastSettledAtMs = now
            if (!broadcastRetryPending) broadcastRetryAttempts = 0
            if (refreshPreviews) markPreviewPendingLocked(dir)
            val want = broadcastRetryRefreshPreviews || refreshPreviews ||
                (Build.VERSION.SDK_INT >= 35 && File(dir, PREVIEW_REFRESH_PENDING_FILE).exists())
            want to previewRequestEpoch
        }
        if (broadcastUpdate(app, wantPreviews)) {
            if (wantPreviews) clearPreviewPendingIfUnchanged(dir, previewEpoch)
        } else {
            scheduleBroadcastRetryIfNeeded(app, dir, wantPreviews)
        }
    }

    /** Dispatch immediate widget broadcasts off Android's shared `FileObserver$ObserverThread`. */
    private fun dispatchBroadcastNow(app: Context, refreshPreviews: Boolean) {
        val dir = stateDir(app)
        synchronized(watchLock) {
            val h = ensureWatchHandlerLocked()
            pending?.let { h.removeCallbacks(it) }
            pending = null
            firstDirtyAtMs = 0L
            if (!broadcastRetryPending) broadcastRetryAttempts = 0
            if (refreshPreviews) markPreviewPendingLocked(dir)
            h.post {
                val (wantPreviews, previewEpoch) = synchronized(watchLock) {
                    val want = broadcastRetryRefreshPreviews || refreshPreviews ||
                        (Build.VERSION.SDK_INT >= 35 && File(dir, PREVIEW_REFRESH_PENDING_FILE).exists())
                    want to previewRequestEpoch
                }
                if (broadcastUpdate(app, wantPreviews)) {
                    if (wantPreviews) clearPreviewPendingIfUnchanged(dir, previewEpoch)
                } else {
                    scheduleBroadcastRetryIfNeeded(app, dir, wantPreviews)
                }
            }
        }
    }

    private fun scheduleBroadcastRetryIfNeeded(app: Context, dir: File, refreshPreviews: Boolean = false) {
        val scheduled = synchronized(watchLock) {
            if (refreshPreviews) markPreviewPendingLocked(dir)
            val needRetry = needsStartupBroadcast(dir) || broadcastRetryRefreshPreviews
            if (!needRetry || broadcastRetryPending || broadcastRetryAttempts >= 4) return
            broadcastRetryPending = true
            broadcastRetryAttempts++
            val delayMs = 2_000L shl (broadcastRetryAttempts - 1).coerceAtMost(3)
            ensureWatchHandlerLocked() to delayMs
        }
        scheduled.first.postDelayed({
            val (wantPreviews, previewEpoch) = synchronized(watchLock) {
                broadcastRetryPending = false
                val want = broadcastRetryRefreshPreviews ||
                    (Build.VERSION.SDK_INT >= 35 && File(dir, PREVIEW_REFRESH_PENDING_FILE).exists())
                want to previewRequestEpoch
            }
            if (needsStartupBroadcast(dir) || wantPreviews) {
                if (broadcastUpdate(app, wantPreviews)) {
                    if (wantPreviews) clearPreviewPendingIfUnchanged(dir, previewEpoch)
                } else {
                    scheduleBroadcastRetryIfNeeded(app, dir, wantPreviews)
                }
            }
        }, scheduled.second)
    }

    private fun fileKeyOf(file: File): Any? = runCatching {
        if (!file.exists()) return null
        val attrs = java.nio.file.Files.readAttributes(
            file.toPath(),
            java.nio.file.attribute.BasicFileAttributes::class.java,
            java.nio.file.LinkOption.NOFOLLOW_LINKS,
        )
        if (attrs.isRegularFile) attrs.fileKey() else null
    }.getOrNull()

    private fun fdKeyOf(fd: java.io.FileDescriptor, fallbackPath: File): Any? {
        try {
            val st = Os.fstat(fd)
            if (st != null && st.st_ino != 0L) {
                return if ((st.st_mode and 0xf000) == 0x8000) (st.st_dev to st.st_ino) else null
            }
        } catch (_: android.system.ErrnoException) {
            return null
        } catch (_: Throwable) {
            // Host JVM / Robolectric where android.system.Os.fstat is unimplemented.
        }
        return fileKeyOf(fallbackPath)
    }

    private fun pathKeyOf(file: File): Any? {
        try {
            val st = Os.lstat(file.path)
            if (st != null && st.st_ino != 0L) {
                return if ((st.st_mode and 0xf000) == 0x8000) (st.st_dev to st.st_ino) else null
            }
        } catch (_: android.system.ErrnoException) {
            return null
        } catch (_: Throwable) {
            // Host JVM / Robolectric where android.system.Os.lstat is unimplemented.
        }
        return fileKeyOf(file)
    }

    internal fun orphanWriteDescriptorForTests(): java.io.FileDescriptor? = synchronized(watchLock) {
        orphanWritePin?.fd
    }

    internal fun isOrphanWritePinnedForTests(): Boolean = synchronized(watchLock) {
        orphanWritePin?.let { !it.closed && it.fd.valid() } == true
    }

    private fun closeOrphanWritePinLocked() {
        orphanWritePin?.close()
        orphanWritePin = null
        orphanWriteFileKey = null
    }

    private fun openReadNoFollow(file: File): PinnedFd? {
        try {
            val noFollow = android.system.OsConstants.O_NOFOLLOW
            val nonBlock = android.system.OsConstants.O_NONBLOCK
            val cloExec = android.system.OsConstants.O_CLOEXEC
            if (noFollow != 0 && nonBlock != 0) {
                val flags = android.system.OsConstants.O_RDONLY or noFollow or nonBlock or cloExec
                val fd = Os.open(file.path, flags, 0)
                if (fd != null) {
                    return PinnedFd(fd) {
                        if (fd.valid()) runCatching { Os.close(fd) }
                        // On Android, Os.close(fd) already invalidated fd. On Robolectric, ShadowLinux implements
                        // Os.open without shadowing Os.close, so close the host JVM FileDescriptor if still valid.
                        if (fd.valid()) runCatching { java.io.FileInputStream(fd).close() }
                    }
                }
            }
        } catch (_: android.system.ErrnoException) {
            return null
        } catch (_: Throwable) {
            // Host JVM / Robolectric where android.system.Os.open is unimplemented.
        }
        val fis = runCatching { java.io.FileInputStream(file) }.getOrNull() ?: return null
        val fd = runCatching { fis.fd }.getOrNull() ?: run {
            runCatching { fis.close() }
            return null
        }
        return PinnedFd(fd) { fis.close() }
    }

    private fun pinColdWriteOrphanLocked(file: File) {
        closeOrphanWritePinLocked()
        // Make opening the descriptor (O_NOFOLLOW | O_NONBLOCK on Android) the first filesystem operation so the
        // inode is pinned immediately without blocking on a FIFO, then verify fstat(fd) == lstat(path) and regular-file type.
        val pin = openReadNoFollow(file) ?: return
        var kept = false
        try {
            val fdKey = fdKeyOf(pin.fd, file)
            val curKey = pathKeyOf(file)
            if (fdKey != null && curKey != null && fdKey == curKey) {
                orphanWritePin = pin
                orphanWriteFileKey = fdKey
                kept = true
            }
        } finally {
            if (!kept) pin.close()
        }
    }

    private fun hasZeroRev(dir: File): Boolean {
        val rev = File(dir, APP_REVISION_FILE)
        return rev.exists() && rev.length() == 0L
    }

    private fun clearOrphanRepairLocked() {
        orphanRepairNeeded = false
        closeOrphanWritePinLocked()
        reconcileOrphanWrites = false
    }

    private fun isColdOrphanStillPresentLocked(dir: File): Boolean {
        if (!orphanRepairNeeded) return false
        val writeFile = File(dir, WRITE_PENDING_FILE)
        val curWriteKey = pathKeyOf(writeFile)
        if (curWriteKey != null) {
            if (orphanWriteFileKey != null && curWriteKey == orphanWriteFileKey) return true
            // A different (live) write marker is present: never drain a live write. Drop the old orphan pin
            // and defer any remaining 0-byte app-revision repair until the live write clears.
            closeOrphanWritePinLocked()
            if (!hasZeroRev(dir)) clearOrphanRepairLocked()
            return false
        }
        if (writeFile.exists()) {
            closeOrphanWritePinLocked()
            if (!hasZeroRev(dir)) clearOrphanRepairLocked()
            return false
        }
        closeOrphanWritePinLocked()
        if (hasZeroRev(dir)) return true
        clearOrphanRepairLocked()
        return false
    }

    private fun needsReconcile(dir: File, includeOrphanWriteRepair: Boolean): Boolean {
        if (File(dir, DRAIN_PENDING_FILE).exists()) return true
        if (!includeOrphanWriteRepair) return false
        if (File(dir, WRITE_PENDING_FILE).exists()) return true
        return hasZeroRev(dir)
    }

    /** Pending-marker fingerprint using `hasWrite` presence (not write-marker text) so Rust fail-closed truncation
     * of `store-write-pending` never looks like a brand-new marker state and restarts an exhausted retry cycle. */
    private fun reconcileKey(dir: File): String? {
        val drain = File(dir, DRAIN_PENDING_FILE)
        val write = File(dir, WRITE_PENDING_FILE)
        val hasDrain = drain.exists()
        val hasWrite = write.exists()
        if (hasDrain || hasWrite) {
            val d = if (hasDrain) runCatching { drain.readText().trim() }.getOrDefault("") else ""
            return "m:$hasDrain:$d|$hasWrite"
        }
        return if (hasZeroRev(dir)) "z:0" else null
    }

    private fun triggerDrainReconcileIfNeeded(
        app: Context,
        dir: File,
        useOrphanIfNeeded: Boolean = false,
        wakeWaiting: Boolean = false,
    ) {
        val h = synchronized(watchLock) {
            val includeOrphan = useOrphanIfNeeded && isColdOrphanStillPresentLocked(dir)
            if (!needsReconcile(dir, includeOrphan)) {
                val clean = reconcileKey(dir) == null
                if (includeOrphan || clean) clearOrphanRepairLocked()
                if (clean) reconcileExhaustedKey = null
                return
            }
            val key = reconcileKey(dir)
            if (wakeWaiting) {
                reconcileExhaustedKey = null
            } else if (key != null && key == reconcileExhaustedKey) {
                return
            }
            if (includeOrphan) {
                reconcileOrphanWrites = true
            }
            if (reconcilingDrain) {
                if (wakeWaiting) {
                    reconcilePending = true
                    reconcileWaitingRetry?.let { waiting ->
                        reconcileWaitingRetry = null
                        reconcileRetryAttempts = 0
                        val handler = ensureReconcileHandlerLocked()
                        handler.removeCallbacks(waiting)
                        handler.post(waiting)
                    }
                } else if (reconcileWaitingRetry == null && key != activeReconcileKey) {
                    reconcilePending = true
                }
                return
            }
            reconcilingDrain = true
            reconcilePending = false
            reconcileRetryAttempts = 0
            reconcileWaitingRetry = null
            reconcileExhaustedKey = null
            activeReconcileKey = key
            ensureReconcileHandlerLocked()
        }
        h.post(object : Runnable {
            override fun run() {
                val (repairOrphans, attemptKey, attemptEpoch) = synchronized(watchLock) {
                    reconcileWaitingRetry = null
                    val key = reconcileKey(dir)
                    activeReconcileKey = key
                    val v = reconcileOrphanWrites && isColdOrphanStillPresentLocked(dir)
                    reconcileOrphanWrites = false
                    Triple(v, key, reconcileWriteEpoch)
                }
                var settled = false
                try {
                    settled = reconcileDrainPending(
                        app,
                        includeOrphanWriteRepair = repairOrphans,
                        allowOrphanWriteRepair = if (repairOrphans) {
                            { synchronized(watchLock) { isColdOrphanStillPresentLocked(dir) } }
                        } else {
                            { false }
                        },
                        onDrainSucceeded = {
                            synchronized(watchLock) { clearOrphanRepairLocked() }
                        },
                    )
                } finally {
                    synchronized(watchLock) {
                        val postKey = reconcileKey(dir)
                        if (postKey == null) {
                            clearOrphanRepairLocked()
                        }
                        val orphanStillPresent = isColdOrphanStillPresentLocked(dir)
                        val needOrphans = (repairOrphans || reconcileOrphanWrites) && orphanStillPresent
                        val stillNeeds = needsReconcile(dir, needOrphans)
                        val sawNewWrite = reconcileWriteEpoch != attemptEpoch
                        val hasWriteNow = File(dir, WRITE_PENDING_FILE).exists()
                        val followUpOrphans = reconcileOrphanWrites && orphanStillPresent
                        if (!followUpOrphans) reconcileOrphanWrites = false
                        if (!settled && reconcileRetryAttempts < 4 && stillNeeds) {
                            if (repairOrphans && orphanStillPresent) reconcileOrphanWrites = true
                            reconcileRetryAttempts++
                            reconcilePending = false
                            reconcileWaitingRetry = this
                            val delayMs = 2_000L shl (reconcileRetryAttempts - 1).coerceAtMost(3)
                            h.postDelayed(this, delayMs)
                        } else if ((reconcilePending || (sawNewWrite && !hasWriteNow)) && needsReconcile(dir, followUpOrphans)) {
                            reconcilePending = false
                            reconcileRetryAttempts = 0
                            activeReconcileKey = postKey
                            h.post(this)
                        } else {
                            // Record attemptKey when no new marker started during the final attempt. When a new
                            // write started, record postKey only if it changed and is still in flight (so its
                            // later DELETE triggers recovery); otherwise record null so recovery is not blocked.
                            reconcileExhaustedKey = if (!settled && stillNeeds && postKey != null) {
                                if (sawNewWrite) {
                                    if (postKey != attemptKey && hasWriteNow) postKey else null
                                } else {
                                    attemptKey
                                }
                            } else {
                                null
                            }
                            reconcilingDrain = false
                            reconcilePending = false
                            reconcileOrphanWrites = false
                            reconcileRetryAttempts = 0
                            activeReconcileKey = null
                        }
                    }
                }
            }
        })
    }

    /** Reconcile a leftover `store-drain-pending` marker (and on cold startup, any orphaned `store-write-pending` or
     * 0-byte `app-revision` left by a crashed background write) once writes settle cleanly. Returns `false` if the
     * bounded native drain timed out so the caller can retry after boot finishes. */
    internal fun reconcileDrainPending(
        app: Context,
        includeOrphanWriteRepair: Boolean = false,
        allowOrphanWriteRepair: (() -> Boolean)? = null,
        onDrainSucceeded: (() -> Unit)? = null,
    ): Boolean {
        if (!hasWidgets(app)) return true
        val dir = stateDir(app)
        val pendingMarker = File(dir, DRAIN_PENDING_FILE)
        val writePendingFile = File(dir, WRITE_PENDING_FILE)
        val revFile = File(dir, APP_REVISION_FILE)
        val snapshot = synchronized(drainLock) {
            if (pendingMarker.exists()) {
                runCatching { pendingMarker.readText().trim() }.getOrNull()?.let { activeDrainToken to it }
            } else {
                null
            }
        }
        val orphanWriteRepair = allowOrphanWriteRepair?.invoke()
            ?: (includeOrphanWriteRepair && (writePendingFile.exists() || (revFile.exists() && revFile.length() == 0L)))
        if (snapshot == null && !orphanWriteRepair) return true
        if (!drainDirect(2_000)) return false
        onDrainSucceeded?.invoke()
        var cleared = orphanWriteRepair
        var snapshotFailed = false
        if (snapshot != null) {
            synchronized(drainLock) {
                if (pendingMarker.exists()) {
                    val currentOnDisk = runCatching { pendingMarker.readText().trim() }.getOrNull()
                    if (activeDrainToken == snapshot.first && currentOnDisk == snapshot.second) {
                        val deleted = bumpAppRevision(app) &&
                            (deleteDrainPendingOverride?.invoke(pendingMarker) ?: pendingMarker.delete())
                        if (deleted) {
                            activeDrainToken = null
                            cleared = true
                        } else {
                            snapshotFailed = true
                        }
                    }
                }
            }
        }
        if (cleared) broadcastNowSync(app, refreshPreviews = false)
        return !snapshotFailed
    }

    /**
     * Immediately flush any pending debounced update and ask placed widgets to refresh.
     *
     * When [drained] is `false` (the stop-time store drain timed out), records a separate `store-drain-pending` marker
     * that the Rust writer never overwrites, immediately notifies `:widgets` to clear stale account data without
     * calling `Native.timeline`, and completes the drain on a daemon thread via [Exact.drainStore].
     * When [drained] is `true`, clears any prior `store-drain-pending` (or stranded search-index pending) marker after
     * advancing `app-revision`.
     * When [drained] is `null` (e.g. an OTA `generation.json` update), leaves any in-flight drain marker untouched.
     */
    fun now(context: Context, drained: Boolean? = null, refreshPreviews: Boolean = false) {
        if (!hasWidgets(context)) return
        val app = context.applicationContext
        val dir = stateDir(app)
        val pendingMarker = File(dir, DRAIN_PENDING_FILE)
        when (drained) {
            false -> {
                val token = UUID.randomUUID().toString()
                var fellBackToEmpty = false
                var claimedOwnership = false
                synchronized(drainLock) {
                    if (writeTokenAtomic(pendingMarker, token, sync = false)) {
                        activeDrainToken = token
                        claimedOwnership = true
                    } else if (invalidateFailClosed(dir, pendingMarker) && pendingMarker.exists() && pendingMarker.length() == 0L) {
                        activeDrainToken = token
                        fellBackToEmpty = true
                        claimedOwnership = true
                    } else {
                        activeDrainToken = null
                    }
                }
                fun isStillOwned(): Boolean {
                    if (!claimedOwnership || activeDrainToken != token || !pendingMarker.exists()) return false
                    if (fellBackToEmpty) return pendingMarker.length() == 0L
                    val current = runCatching { pendingMarker.readText().trim() }.getOrNull() ?: return false
                    return current == token
                }
                Thread({
                    var settled = false
                    for (attempt in 0 until 4) {
                        val stillMine = synchronized(drainLock) { isStillOwned() }
                        if (!stillMine) return@Thread
                        if (drainDirect(5_000)) {
                            settled = true
                            break
                        }
                    }
                    if (settled) {
                        var cleared = false
                        synchronized(drainLock) {
                            if (isStillOwned()) {
                                // Advance app-revision BEFORE removing store-drain-pending so :widgets never sees
                                // a window where pending is absent while app-revision still holds the pre-drain token.
                                if (bumpAppRevision(app)) {
                                    if (pendingMarker.delete()) {
                                        activeDrainToken = null
                                        cleared = true
                                    } else {
                                        invalidateFailClosed(dir, pendingMarker)
                                    }
                                } else {
                                    invalidateFailClosed(dir, pendingMarker)
                                }
                            }
                        }
                        if (cleared) dispatchBroadcastNow(app, refreshPreviews = false)
                    }
                }, "exact-widget-drain").apply { isDaemon = true; start() }
            }
            true -> {
                synchronized(drainLock) {
                    activeDrainToken = null
                    if (pendingMarker.exists()) {
                        if (bumpAppRevision(app)) {
                            if (!pendingMarker.delete()) invalidateFailClosed(dir, pendingMarker)
                        } else {
                            invalidateFailClosed(dir, pendingMarker)
                        }
                    }
                }
                repairStrandedSearchIndexMarker(app)
            }
            null -> Unit
        }
        broadcastNowSync(app, refreshPreviews)
    }

    /** Ask `:widgets` to publish or update Android 15+ generated widget picker previews. Returns `true` when all
     * providers were notified (or below API 35), `false` if lookup or any broadcast failed so callers can retry. */
    fun refreshPreviews(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < 35) return true
        val manager = runCatching { context.getSystemService(AppWidgetManager::class.java) }.getOrNull() ?: return false
        val providers = runCatching { manager.getInstalledProvidersForPackage(context.packageName, null) }.getOrNull() ?: return false
        var allSent = true
        for (info in providers) {
            val ok = runCatching {
                context.sendBroadcast(Intent(ACTION_REFRESH_PREVIEWS).setComponent(info.provider))
            }.isSuccess
            if (!ok) allSent = false
        }
        return allSent
    }

    /** Request the default launcher to pin widget [kind] to the home screen. Throws if unsupported or unknown. */
    internal fun pin(activity: Activity, kind: String) {
        if (Build.VERSION.SDK_INT < 31 || kind.isEmpty()) {
            throw IllegalStateException("widget pinning unavailable")
        }
        val manager = activity.getSystemService(AppWidgetManager::class.java)
            ?: throw IllegalStateException("AppWidgetManager unavailable")
        if (!manager.isRequestPinAppWidgetSupported) {
            throw IllegalStateException("launcher does not support widget pinning")
        }
        val provider = manager.getInstalledProvidersForPackage(activity.packageName, null)
            .firstOrNull { info ->
                runCatching {
                    activity.packageManager.getReceiverInfo(info.provider, PackageManager.GET_META_DATA)
                        .metaData?.getString("dev.exact.widget.kind") == kind
                }.getOrDefault(false)
            }?.provider ?: throw IllegalStateException("no widget provider for kind $kind")
        if (!manager.requestPinAppWidget(provider, null, null)) {
            throw IllegalStateException("launcher declined widget pin for $kind")
        }
    }

    internal fun broadcastUpdate(context: Context, refreshPreviews: Boolean): Boolean {
        if (Build.VERSION.SDK_INT < 31) return true
        val dir = stateDir(context)
        val pendingBefore = hasAnyPendingMarker(dir)
        val revBefore = if (!pendingBefore) readNonEmptyToken(File(dir, APP_REVISION_FILE)) else null
        val genBefore = currentGenerationTag(dir)
        val previewConfigBefore = if (refreshPreviews && Build.VERSION.SDK_INT >= 35) previewConfigKey(context) else null
        // Mark last-broadcast-generation dirty BEFORE sending so a partial OTA broadcast (provider 1 gets B,
        // provider 2 fails) followed by a failed rollback to A never falsely matches stale A and skips retries.
        // Fail closed before sending if recording the dirty marker fails so partial delivery cannot happen untracked.
        val dirtyMarked = synchronized(watchLock) {
            val genFile = File(dir, LAST_BROADCAST_GENERATION_FILE)
            val recordedGen = readNonEmptyToken(genFile)
            val genChanged = (genBefore != "embedded" && recordedGen != genBefore) ||
                (genBefore == "embedded" && recordedGen != null && recordedGen != "embedded")
            if (genChanged && recordedGen != "pending") {
                writeTokenAtomic(genFile, "pending", sync = false)
            } else {
                true
            }
        }
        if (!dirtyMarked) return false
        val manager = runCatching { context.getSystemService(AppWidgetManager::class.java) }.getOrNull() ?: return false
        val providers = runCatching { manager.getInstalledProvidersForPackage(context.packageName, null) }.getOrNull() ?: return false
        var allSent = true
        for (info in providers) {
            if (refreshPreviews && Build.VERSION.SDK_INT >= 35) {
                val previewOk = runCatching {
                    context.sendBroadcast(Intent(ACTION_REFRESH_PREVIEWS).setComponent(info.provider))
                }.isSuccess
                if (!previewOk) allSent = false
            }
            val ids = runCatching { manager.getAppWidgetIds(info.provider) }.getOrElse {
                allSent = false
                continue
            }
            if (ids.isEmpty()) continue
            val ok = runCatching {
                context.sendBroadcast(
                    Intent(AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                        .setComponent(info.provider)
                        .putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, ids),
                )
            }.isSuccess
            if (!ok) allSent = false
        }
        if (allSent) {
            synchronized(watchLock) {
                broadcastRetryAttempts = 0
                if (previewConfigBefore != null && previewConfigKey(context) == previewConfigBefore) {
                    lastPreviewConfigKey = previewConfigBefore
                    previewsRequested.set(true)
                }
                if (revBefore != null && !hasAnyPendingMarker(dir) &&
                    readNonEmptyToken(File(dir, APP_REVISION_FILE)) == revBefore
                ) {
                    writeTokenAtomic(File(dir, LAST_BROADCAST_REVISION_FILE), revBefore, sync = false)
                }
                if (currentGenerationTag(dir) == genBefore &&
                    (genBefore != "embedded" || File(dir, LAST_BROADCAST_GENERATION_FILE).exists())
                ) {
                    writeTokenAtomic(File(dir, LAST_BROADCAST_GENERATION_FILE), genBefore, sync = false)
                }
            }
        }
        return allSent
    }
}
