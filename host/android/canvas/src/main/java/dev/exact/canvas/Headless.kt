package dev.exact.canvas

import android.content.Context
import android.os.Handler
import android.os.Looper

/**
 * The process's host with no activity (LLP 1133.017 D7, D10): what a platform callback boots to raise a wake when
 * nothing shows the app. It is the host an activity leaves at its stop: hidden, it runs tasks and answers calls and
 * records no frame. An activity made later adopts it, as one made again does ([ExactActivity.onCreate]).
 */
internal object Headless {
    private val main = Handler(Looper.getMainLooper())

    /**
     * [ready] hears, on the main thread, whether the process has a booted host whose data module is active, with its
     * `"start": "load"` extensions made: a handler raised from then on has its data calls answered and its storage
     * configured. A process no activity has set up is set up here from what the application alone says: none of the
     * launch extras a development build reads, and no launch URL or share, which the first activity made over the
     * host gives it from its own intent ([ExactActivity.onCreate], [Exact.launch]).
     */
    fun session(context: Context, active: () -> Boolean = { true }, ready: (Boolean) -> Unit) {
        main.post {
            if (!active()) return@post ready(false)
            if (!Exact.live) start(context.applicationContext)
            val owner = Exact.owner
            // owner=0: the host is an activity's, on the main thread.
            if (owner == null) ready(false)
            // Behind the boot, this one's or an activity's, and the data module's activation.
            else owner.active { ok ->
                val available = ok && active()
                if (available) Extensions.firstFrame()
                ready(available)
            }
        }
    }

    private fun start(app: Context) {
        Exact.live = true
        Exact.unshown = true
        Setup.environment(app)
        val envBytes = Setup.environmentBytes()
        try { FilePicker.start(app) }
        catch (e: Exception) { android.util.Log.w("exact", "file picker: startup cleanup failed", e) }
        val owner = Owner(hwbuf = true, fast = true, android.os.Process.THREAD_PRIORITY_DEFAULT) { null }.also { Exact.owner = it }
        // Stopped from the start: no reader takes a frame.
        owner.running(false)
        owner.tell {
            Native.environment(envBytes)
            Native.setupWidgetState(app)
            Native.trust(app)
            Native.assets(app.assets)
        }
        HttpNetworkWatch.start(app)
        Extensions.bind(app)
        Setup.assets(app)
        owner.configure(Device.read(app))
        owner.colors(Palette.read(app))
        // The display's size stands for a window's: the activity that adopts the host tells its own.
        val metrics = app.resources.displayMetrics
        val scale = Device.scale(app)
        owner.window(metrics.widthPixels, metrics.heightPixels, scale, IntArray(16))
        owner.boot(metrics.widthPixels, metrics.heightPixels, scale, app.filesDir.absolutePath, app.noBackupFilesDir.absolutePath, false,
            started = Exact.hiddenAtBoot()) { ok -> if (ok) WidgetStateWatch.onOwnerReady(app) }
    }
}

/** What a process's host needs before exact2's library loads and it boots, whoever sets the process up: an activity
 * or [Headless]. */
internal object Setup {
    var development: Boolean = false
        private set

    /** Write exact2's environment as the application alone decides it. */
    fun environment(app: Context, intent: android.content.Intent? = null) {
        android.system.Os.setenv("XDG_CACHE_HOME", app.cacheDir.absolutePath, true)
        // Rust's `temp_dir` is TMPDIR, else /data/local/tmp, which an app cannot write. API 29 sets none, and a
        // drive with no scratch store keeps its `app:/` files under it (`exact_painted::picker`).
        android.system.Os.setenv("TMPDIR", app.cacheDir.absolutePath, false)
        val meta = app.packageManager.getApplicationInfo(app.packageName, android.content.pm.PackageManager.GET_META_DATA).metaData
        development = meta?.getBoolean("dev.exact.development", false) == true
        if (development) {
            DevLoop.atLaunch(app, intent)?.let { android.system.Os.setenv("EXACT_DEV_PLAN", it, true) }
        }
        // The `protocol_handlers` this APK registers (LLP 1038 D8): exact2 puts a URL of one's scheme at its template's
        // `%s`, at launch and while the app runs, as the Apple hosts do with `ExactProtocolHandlers`.
        meta?.getString("dev.exact.protocol_handlers")?.let { android.system.Os.setenv("EXACT_PROTOCOL_HANDLERS", it, true) }
        // GPU modules (LLP 1009) come from this APK. Exported intents never select executable content.
        android.system.Os.setenv("EXACT_NATIVE_LIBS", app.applicationInfo.nativeLibraryDir, true)
        val videoPiP = meta?.getBoolean("dev.exact.video_pip") == true && app.packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_PICTURE_IN_PICTURE)
        android.system.Os.setenv("EXACT_ANDROID_VIDEO_PIP", if (videoPiP) "1" else "0", true)
        android.system.Os.setenv("EXACT_ANDROID_APK", app.applicationInfo.sourceDir, true)
        android.system.Os.setenv("EXACT_MOVE_TRACKS", "1", true)
        // The logcat tag of the app's `console` lines, in every build (`host/painted/src/android.rs`, `console`): the
        // package name, as Apple's subsystem is the bundle identifier. A label can be localized and hold spaces.
        android.system.Os.setenv("EXACT_PACKAGE", app.packageName, true)
        widgetStateDir(app)?.let { dir ->
            android.system.Os.setenv("EXACT_WIDGET_STATE_DIR", dir, true)
        }
        // A box's filter runs as a RenderEffect (LLP 1172.023.001 D1), which Android 12 brought; before it, exact2 runs
        // the chain on the CPU.
        if (android.os.Build.VERSION.SDK_INT < 31) android.system.Os.setenv("EXACT_FILTERS", "0", true)
    }

    /** Whether this APK declares Android widgets on a widget-capable device (API 31+), staying fail-safe when
     * `AppWidgetManager` is transiently null on phones without enabling widget state on widgetless APKs or TV/Wear. */
    fun hasWidgets(app: Context): Boolean {
        if (android.os.Build.VERSION.SDK_INT < 31) return false
        val ctx = app.applicationContext
        return runCatching {
            val manager = ctx.getSystemService(android.appwidget.AppWidgetManager::class.java)
            if (manager == null) {
                val pm = ctx.packageManager
                if (!pm.hasSystemFeature(android.content.pm.PackageManager.FEATURE_APP_WIDGETS)) {
                    return@runCatching false
                }
                val intent = android.content.Intent(android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                    .setPackage(ctx.packageName)
                val receivers = if (android.os.Build.VERSION.SDK_INT >= 33) {
                    pm.queryBroadcastReceivers(
                        intent,
                        android.content.pm.PackageManager.ResolveInfoFlags.of(
                            android.content.pm.PackageManager.GET_META_DATA.toLong(),
                        ),
                    )
                } else {
                    @Suppress("DEPRECATION")
                    pm.queryBroadcastReceivers(intent, android.content.pm.PackageManager.GET_META_DATA)
                }
                return@runCatching receivers.any {
                    it.activityInfo?.metaData?.containsKey(
                        android.appwidget.AppWidgetManager.META_DATA_APPWIDGET_PROVIDER,
                    ) == true
                }
            }
            manager.getInstalledProvidersForPackage(ctx.packageName, null).isNotEmpty()
        }.getOrDefault(true)
    }

    /** Resolve and create `noBackupFilesDir/exact-widgets` when this APK declares Android widgets (API 31+);
     * does NOT touch `Os.setenv` or load `Native`, so both pre-load [environment] and post-load JNI paths are safe. */
    fun widgetStateDir(app: Context): String? {
        if (!hasWidgets(app)) return null
        val widgetDir = java.io.File(app.applicationContext.noBackupFilesDir, "exact-widgets")
        runCatching { widgetDir.mkdirs() }
        return widgetDir.absolutePath
    }

    /** Capture the launch environment without triggering JNI or loading the native library. */
    fun environmentBytes(): ByteArray = android.system.Os.environ().joinToString("\u0000").toByteArray(Charsets.UTF_8)

    /** Prepare `filesDir/app` for this APK install, clearing stale files from any earlier install without eagerly
     * copying APK assets on the main thread. */
    fun assets(app: Context) = AssetRoot.prepare(app)
}

/**
 * Watches `noBackupFilesDir/exact-widgets/` for store/secret invalidation markers (`store-write-pending`,
 * `store-drain-pending`) and settled revision updates (`app-revision`) so background mutations (such as FCM
 * data-only push sign-outs without an Activity) wake home-screen widget providers immediately, while active
 * foreground writes coalesce through bounded debounce without flashing unavailable on every commit.
 */
internal object WidgetStateWatch {
    private const val IMMEDIATE_THROTTLE_MS = 250L
    private const val SETTLE_DEBOUNCE_MS = 500L
    private const val SETTLE_MAX_WAIT_MS = 1_500L
    private const val IN_IGNORED = 0x00008000
    private const val EVENTS =
        android.os.FileObserver.MOVED_TO or
            android.os.FileObserver.CLOSE_WRITE or
            android.os.FileObserver.CREATE or
            android.os.FileObserver.DELETE or
            android.os.FileObserver.DELETE_SELF or
            android.os.FileObserver.MOVE_SELF

    private val lock = Any()
    private var watchHandler: Handler? = null
    private var appContext: Context? = null
    private var observer: android.os.FileObserver? = null
    private var firstDirtyAt = 0L
    private var lastImmediateAt = 0L
    private var lastSettledAt = 0L
    private var reconcilingDrain = false
    private var reconcilePending = false
    private var reconcileOrphanWrites = false
    private var orphanRepairNeeded = false
    private var reconcileRetryAttempts = 0
    private var reconcileWaitingRetry: Runnable? = null
    private var activeReconcileKey: String? = null
    private var reconcileExhaustedKey: String? = null
    private var broadcastRetryPending = false
    private var broadcastRetryAttempts = 0
    private val selfReconcileRevTokens = java.util.LinkedHashSet<String>()
    private var selfReconcilePendingEvents = 0
    private var selfReconcileWriteDepth = 0
    @Volatile internal var testHandlerOverride: Handler? = null

    /** Record a self-generated `app-revision` write performed by [ExactActivity.reconcileDrainPending] so
     * at most one matching inotify finalize event per self-write is suppressed without hiding a queued external write. */
    internal fun <T> withSelfReconcileRevisionWrite(token: String, block: () -> T): T {
        synchronized(lock) {
            selfReconcileRevTokens.add(token)
            while (selfReconcileRevTokens.size > 16) {
                selfReconcileRevTokens.iterator().let { it.next(); it.remove() }
            }
            selfReconcilePendingEvents = (selfReconcilePendingEvents + 1).coerceAtMost(selfReconcileRevTokens.size)
            selfReconcileWriteDepth++
        }
        return try {
            block()
        } catch (t: Throwable) {
            synchronized(lock) {
                selfReconcileRevTokens.remove(token)
                selfReconcilePendingEvents = (selfReconcilePendingEvents - 1).coerceAtLeast(0)
            }
            throw t
        } finally {
            synchronized(lock) {
                selfReconcileWriteDepth = (selfReconcileWriteDepth - 1).coerceAtLeast(0)
            }
        }
    }

    private fun consumeSelfReconcileRevisionEvent(dir: java.io.File, masked: Int): Boolean {
        val current = readNonEmptyToken(java.io.File(dir, "app-revision"))
        val isFinalize = (masked and (
            android.os.FileObserver.MOVED_TO or android.os.FileObserver.CLOSE_WRITE
            )) != 0
        return synchronized(lock) {
            if (current != null) {
                if (current !in selfReconcileRevTokens) {
                    selfReconcileRevTokens.clear()
                    selfReconcilePendingEvents = 0
                    false
                } else if (selfReconcilePendingEvents <= 0) {
                    false
                } else {
                    if (isFinalize) {
                        selfReconcilePendingEvents = (selfReconcilePendingEvents - 1).coerceAtLeast(0)
                        if (selfReconcilePendingEvents == 0) selfReconcileRevTokens.clear()
                    }
                    true
                }
            } else {
                selfReconcileWriteDepth > 0
            }
        }
    }

    /** Block until currently queued watch handler messages finish (unit tests only). */
    internal fun awaitWatchIdleForTests(timeoutMs: Long = 5_000L) {
        val h = synchronized(lock) { testHandlerOverride ?: watchHandler } ?: return
        if (Looper.myLooper() == h.looper) return
        val latch = java.util.concurrent.CountDownLatch(1)
        h.post { latch.countDown() }
        latch.await(timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
    }

    internal fun resetForTests() {
        synchronized(lock) {
            observer?.stopWatching()
            observer = null
            watchHandler?.removeCallbacksAndMessages(null)
            testHandlerOverride?.removeCallbacksAndMessages(null)
            firstDirtyAt = 0L
            lastImmediateAt = 0L
            lastSettledAt = 0L
            reconcilingDrain = false
            reconcilePending = false
            reconcileOrphanWrites = false
            orphanRepairNeeded = false
            reconcileRetryAttempts = 0
            reconcileWaitingRetry = null
            activeReconcileKey = null
            reconcileExhaustedKey = null
            broadcastRetryPending = false
            broadcastRetryAttempts = 0
            selfReconcileRevTokens.clear()
            selfReconcilePendingEvents = 0
            selfReconcileWriteDepth = 0
        }
        testHandlerOverride = null
    }
    private val settledBroadcast = Runnable {
        val ctx = synchronized(lock) {
            firstDirtyAt = 0L
            if (!broadcastRetryPending) broadcastRetryAttempts = 0
            appContext
        } ?: return@Runnable
        val dir = java.io.File(ctx.noBackupFilesDir, "exact-widgets")
        if (!sendWidgetBroadcasts(ctx)) scheduleBroadcastRetryIfNeeded(ctx, dir)
    }

    private fun ensureWatchHandlerLocked(): Handler {
        testHandlerOverride?.let { return it }
        watchHandler?.let { return it }
        val thread = android.os.HandlerThread("exact-widget-watch").apply {
            isDaemon = true
            start()
        }
        return Handler(thread.looper).also { watchHandler = it }
    }

    fun start(context: Context) {
        if (android.os.Build.VERSION.SDK_INT < 31) return
        val app = context.applicationContext
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        val installed = synchronized(lock) {
            appContext = app
            ensureWatchHandlerLocked()
            if (observer != null) {
                false
            } else {
                installObserverLocked(app)
                true
            }
        }
        if (installed) {
            val hasColdOrphan = needsReconcile(dir, includeOrphanWriteRepair = true)
            synchronized(lock) { orphanRepairNeeded = hasColdOrphan }
            if (needsStartupBroadcast(dir)) {
                dispatchBroadcastNow(app)
            }
            if (hasColdOrphan) {
                triggerDrainReconcileIfNeeded(app, dir, includeOrphanWriteRepair = true)
            }
        } else {
            val retryOrphans = synchronized(lock) {
                broadcastRetryAttempts = 0
                orphanRepairNeeded
            }
            if (needsStartupBroadcast(dir)) {
                dispatchBroadcastNow(app)
            }
            if (retryOrphans) {
                triggerDrainReconcileIfNeeded(app, dir, includeOrphanWriteRepair = true)
            }
        }
    }

    /** Re-kick any cold-start orphan-write repair or failed startup broadcast once [Owner.boot] finishes. */
    internal fun onOwnerReady(context: Context) {
        if (android.os.Build.VERSION.SDK_INT < 31) return
        val app = context.applicationContext
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        val retryOrphans = synchronized(lock) {
            if (observer == null) return
            broadcastRetryAttempts = 0
            orphanRepairNeeded
        }
        if (retryOrphans) {
            triggerDrainReconcileIfNeeded(app, dir, includeOrphanWriteRepair = true, wakeWaiting = true)
        }
        if (needsStartupBroadcast(dir)) {
            dispatchBroadcastNow(app)
        }
    }

    private fun readNonEmptyToken(file: java.io.File): String? =
        runCatching { file.takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.isNotEmpty() } }.getOrNull()

    private fun hasAnyPendingMarker(dir: java.io.File): Boolean =
        java.io.File(dir, "store-write-pending").exists() ||
            java.io.File(dir, "store-drain-pending").exists()

    /** Whether placed widgets must be woken at startup: either a pending marker / 0-byte revision requires an
     * immediate fail-closed refresh, or the settled `app-revision` has not yet been broadcast. */
    private fun needsStartupBroadcast(dir: java.io.File): Boolean {
        if (hasAnyPendingMarker(dir)) return true
        val revFile = java.io.File(dir, "app-revision")
        if (revFile.exists() && revFile.length() == 0L) return true
        val rev = readNonEmptyToken(revFile) ?: return false
        val notified = readNonEmptyToken(java.io.File(dir, "last-broadcast-revision"))
        return rev != notified
    }

    /** Send widget update broadcasts synchronously (used by `ExactActivity.onStop` / drain completion),
     * cancelling any queued debounced wake under [lock] so back-to-back duplicate broadcasts cannot race. */
    fun broadcastNow(context: Context) {
        if (android.os.Build.VERSION.SDK_INT < 31) return
        val app = context.applicationContext
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        val now = android.os.SystemClock.elapsedRealtime()
        synchronized(lock) {
            firstDirtyAt = 0L
            lastImmediateAt = now
            lastSettledAt = now
            watchHandler?.removeCallbacks(settledBroadcast)
            testHandlerOverride?.removeCallbacks(settledBroadcast)
            if (!broadcastRetryPending) broadcastRetryAttempts = 0
        }
        if (!sendWidgetBroadcasts(app)) scheduleBroadcastRetryIfNeeded(app, dir)
    }

    /** Dispatch immediate widget broadcasts off Android's shared `FileObserver$ObserverThread`. */
    private fun dispatchBroadcastNow(app: Context) {
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        synchronized(lock) {
            firstDirtyAt = 0L
            if (!broadcastRetryPending) broadcastRetryAttempts = 0
            val handler = ensureWatchHandlerLocked()
            handler.removeCallbacks(settledBroadcast)
            handler.post {
                if (!sendWidgetBroadcasts(app)) scheduleBroadcastRetryIfNeeded(app, dir)
            }
        }
    }

    private fun scheduleBroadcastRetryIfNeeded(app: Context, dir: java.io.File) {
        if (!needsStartupBroadcast(dir)) return
        val scheduled = synchronized(lock) {
            if (broadcastRetryPending || broadcastRetryAttempts >= 4) return
            broadcastRetryPending = true
            broadcastRetryAttempts++
            val delayMs = 2_000L shl (broadcastRetryAttempts - 1).coerceAtMost(3)
            ensureWatchHandlerLocked() to delayMs
        }
        scheduled.first.postDelayed({
            synchronized(lock) { broadcastRetryPending = false }
            if (needsStartupBroadcast(dir) && !sendWidgetBroadcasts(app)) {
                scheduleBroadcastRetryIfNeeded(app, dir)
            }
        }, scheduled.second)
    }

    private fun needsReconcile(dir: java.io.File, includeOrphanWriteRepair: Boolean): Boolean {
        if (java.io.File(dir, "store-drain-pending").exists()) return true
        if (!includeOrphanWriteRepair) return false
        if (java.io.File(dir, "store-write-pending").exists()) return true
        val rev = java.io.File(dir, "app-revision")
        return rev.exists() && rev.length() == 0L
    }

    /** Fingerprint of the pending marker state on disk so retry exhaustion persists across observer events
     * emitted by failed Kotlin/Rust repair attempts on the exact same stuck markers. */
    private fun reconcileKey(dir: java.io.File): String? {
        val drain = java.io.File(dir, "store-drain-pending")
        val write = java.io.File(dir, "store-write-pending")
        val hasDrain = drain.exists()
        val hasWrite = write.exists()
        if (hasDrain || hasWrite) {
            val d = if (hasDrain) runCatching { drain.readText().trim() }.getOrDefault("") else ""
            val w = if (hasWrite) runCatching { write.readText().trim() }.getOrDefault("") else ""
            return "m:$hasDrain:$d|$hasWrite:$w"
        }
        val rev = java.io.File(dir, "app-revision")
        return if (rev.exists() && rev.length() == 0L) "z:0" else null
    }

    /** Reconcile leftover `store-drain-pending` (and on cold startup, any orphaned `store-write-pending` or 0-byte
     * `app-revision` left by a crashed background write) once writes settle cleanly, retrying with backoff if a slow
     * cold boot times out the 2s drain barrier and re-running from [onOwnerReady] if boot outlasts retries. */
    private fun triggerDrainReconcileIfNeeded(
        app: Context,
        dir: java.io.File,
        includeOrphanWriteRepair: Boolean = false,
        wakeWaiting: Boolean = false,
    ) {
        if (!needsReconcile(dir, includeOrphanWriteRepair)) {
            synchronized(lock) {
                if (includeOrphanWriteRepair) orphanRepairNeeded = false
                if (reconcileKey(dir) == null) reconcileExhaustedKey = null
            }
            return
        }
        val handler = synchronized(lock) {
            val key = reconcileKey(dir)
            if (includeOrphanWriteRepair) {
                reconcileOrphanWrites = true
                orphanRepairNeeded = true
            }
            if (wakeWaiting) {
                reconcileExhaustedKey = null
            } else if (key != null && key == reconcileExhaustedKey) {
                return
            }
            if (reconcilingDrain) {
                if (wakeWaiting) {
                    reconcilePending = true
                    reconcileWaitingRetry?.let { waiting ->
                        reconcileWaitingRetry = null
                        reconcileRetryAttempts = 0
                        val h = ensureWatchHandlerLocked()
                        h.removeCallbacks(waiting)
                        h.post(waiting)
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
            ensureWatchHandlerLocked()
        }
        handler.post(object : Runnable {
            override fun run() {
                val repairOrphans = synchronized(lock) {
                    reconcileWaitingRetry = null
                    activeReconcileKey = reconcileKey(dir)
                    val v = reconcileOrphanWrites
                    reconcileOrphanWrites = false
                    v
                }
                var settled = true
                try {
                    settled = ExactActivity.reconcileDrainPending(app, includeOrphanWriteRepair = repairOrphans)
                } finally {
                    synchronized(lock) {
                        if (settled && repairOrphans && !reconcileOrphanWrites) {
                            orphanRepairNeeded = false
                        }
                        val stillNeeds = needsReconcile(dir, repairOrphans || reconcileOrphanWrites)
                        if (!settled && reconcileRetryAttempts < 4 && stillNeeds) {
                            if (repairOrphans) reconcileOrphanWrites = true
                            reconcileRetryAttempts++
                            reconcilePending = false
                            reconcileWaitingRetry = this
                            val delayMs = 2_000L shl (reconcileRetryAttempts - 1).coerceAtMost(3)
                            handler.postDelayed(this, delayMs)
                        } else if (reconcilePending && needsReconcile(dir, reconcileOrphanWrites)) {
                            reconcilePending = false
                            reconcileRetryAttempts = 0
                            activeReconcileKey = reconcileKey(dir)
                            handler.post(this)
                        } else {
                            if (settled && (repairOrphans || reconcileOrphanWrites)) {
                                orphanRepairNeeded = false
                            }
                            reconcileExhaustedKey = if (!settled && stillNeeds) reconcileKey(dir) else null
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

    private fun sendWidgetBroadcasts(app: Context): Boolean {
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        val revBefore = if (!hasAnyPendingMarker(dir)) readNonEmptyToken(java.io.File(dir, "app-revision")) else null
        val manager = runCatching {
            app.getSystemService(android.appwidget.AppWidgetManager::class.java)
        }.getOrNull() ?: return false
        val providers = runCatching {
            manager.getInstalledProvidersForPackage(app.packageName, null)
        }.getOrNull() ?: return false
        var allSent = true
        for (info in providers) {
            val ids = runCatching { manager.getAppWidgetIds(info.provider) }.getOrElse {
                allSent = false
                continue
            }
            if (ids.isEmpty()) continue
            val ok = runCatching {
                app.sendBroadcast(
                    android.content.Intent(android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                        .setComponent(info.provider)
                        .putExtra(android.appwidget.AppWidgetManager.EXTRA_APPWIDGET_IDS, ids),
                )
            }.isSuccess
            if (!ok) allSent = false
        }
        if (allSent) {
            synchronized(lock) {
                broadcastRetryAttempts = 0
                if (revBefore != null && !hasAnyPendingMarker(dir) &&
                    readNonEmptyToken(java.io.File(dir, "app-revision")) == revBefore
                ) {
                    runCatching {
                        dir.mkdirs()
                        val target = java.io.File(dir, "last-broadcast-revision")
                        val tmp = java.io.File(dir, ".last-broadcast-revision.${java.util.UUID.randomUUID()}.tmp")
                        tmp.writeText(revBefore)
                        if (!tmp.renameTo(target)) {
                            target.writeText(revBefore)
                            tmp.delete()
                        }
                    }
                }
            }
        }
        return allSent
    }

    @android.annotation.TargetApi(31)
    private fun installObserverLocked(app: Context) {
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        runCatching { dir.mkdirs() }
        val obs = object : android.os.FileObserver(dir, EVENTS) {
            override fun onEvent(event: Int, path: String?) {
                val masked = event and android.os.FileObserver.ALL_EVENTS
                if ((masked and (DELETE_SELF or MOVE_SELF)) != 0 || (event and IN_IGNORED) != 0) {
                    val replaced = synchronized(lock) {
                        if (observer !== this) {
                            false
                        } else {
                            observer?.stopWatching()
                            observer = null
                            installObserverLocked(app)
                            true
                        }
                    }
                    if (replaced) dispatchBroadcastNow(app)
                    return
                }
                val name = path ?: return
                handleFileEvent(app, dir, masked, name)
            }
        }
        runCatching { obs.startWatching() }.onSuccess { observer = obs }
    }

    internal fun handleFileEvent(app: Context, dir: java.io.File, masked: Int, name: String) {
        val isPending = name == "store-write-pending" || name == "store-drain-pending"
        val isWrite = (masked and (
            android.os.FileObserver.CREATE or
                android.os.FileObserver.MOVED_TO or
                android.os.FileObserver.CLOSE_WRITE
            )) != 0
        val isDelete = (masked and android.os.FileObserver.DELETE) != 0
        val background = !Exact.live || Exact.isHidden()
        if (isPending && isWrite) {
            if (background) {
                val now = android.os.SystemClock.elapsedRealtime()
                val fireNow = synchronized(lock) {
                    if (now - lastImmediateAt >= IMMEDIATE_THROTTLE_MS) {
                        lastImmediateAt = now
                        true
                    } else {
                        false
                    }
                }
                if (fireNow) dispatchBroadcastNow(app) else scheduleSettled(IMMEDIATE_THROTTLE_MS)
            } else {
                // Foreground commits settle within milliseconds and emit `app-revision` / DELETE;
                // coalescing avoids flashing unavailable on every active foreground write, while
                // still waking `:widgets` within the debounce window if a write stays stuck.
                scheduleSettled(SETTLE_DEBOUNCE_MS)
            }
        } else if ((isPending && isDelete) || (name == "app-revision" && isWrite)) {
            if (name == "app-revision" && consumeSelfReconcileRevisionEvent(dir, masked)) return
            if (name == "store-write-pending" || name == "app-revision") {
                val externalNonEmptyRev = name == "app-revision" &&
                    !java.io.File(dir, "store-write-pending").exists() &&
                    readNonEmptyToken(java.io.File(dir, "app-revision")) != null
                triggerDrainReconcileIfNeeded(app, dir, wakeWaiting = externalNonEmptyRev)
            }
            if (background) {
                val now = android.os.SystemClock.elapsedRealtime()
                val fireNow = synchronized(lock) {
                    if (now - lastSettledAt >= IMMEDIATE_THROTTLE_MS) {
                        lastSettledAt = now
                        true
                    } else {
                        false
                    }
                }
                if (fireNow) dispatchBroadcastNow(app) else scheduleSettled(IMMEDIATE_THROTTLE_MS)
            } else {
                scheduleSettled(SETTLE_DEBOUNCE_MS)
            }
        }
    }

    private fun scheduleSettled(delayMs: Long) {
        val now = android.os.SystemClock.elapsedRealtime()
        synchronized(lock) {
            if (firstDirtyAt == 0L) firstDirtyAt = now
            val remainingCap = (SETTLE_MAX_WAIT_MS - (now - firstDirtyAt)).coerceAtLeast(0L)
            val handler = ensureWatchHandlerLocked()
            handler.removeCallbacks(settledBroadcast)
            handler.postDelayed(settledBroadcast, minOf(delayMs, remainingCap))
        }
    }
}
