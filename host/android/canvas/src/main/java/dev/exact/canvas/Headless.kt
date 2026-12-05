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
    @Volatile internal var testHandlerOverride: Handler? = null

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
            closeOrphanWritePinLocked()
            reconcileRetryAttempts = 0
            reconcileWaitingRetry = null
            activeReconcileKey = null
            reconcileExhaustedKey = null
            reconcileWriteEpoch = 0L
            broadcastRetryPending = false
            broadcastRetryAttempts = 0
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
        synchronized(lock) {
            appContext = app
            ensureWatchHandlerLocked()
            if (observer != null) {
                broadcastRetryAttempts = 0
            } else {
                installObserverLocked(app)
                pinColdWriteOrphanLocked(java.io.File(dir, "store-write-pending"))
                orphanRepairNeeded = orphanWriteFileKey != null || hasZeroRev(dir)
            }
        }
        if (needsStartupBroadcast(dir)) {
            dispatchBroadcastNow(app)
        }
        triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true)
    }

    /** Re-kick any cold-start orphan-write repair or failed startup broadcast once [Owner.boot] finishes. */
    internal fun onOwnerReady(context: Context) {
        if (android.os.Build.VERSION.SDK_INT < 31) return
        val app = context.applicationContext
        val dir = java.io.File(app.noBackupFilesDir, "exact-widgets")
        synchronized(lock) {
            if (observer == null) return
            broadcastRetryAttempts = 0
        }
        triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true, wakeWaiting = true)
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

    private fun fileKeyOf(file: java.io.File): Any? = runCatching {
        if (!file.exists()) return null
        val attrs = java.nio.file.Files.readAttributes(
            file.toPath(),
            java.nio.file.attribute.BasicFileAttributes::class.java,
            java.nio.file.LinkOption.NOFOLLOW_LINKS,
        )
        if (attrs.isRegularFile) attrs.fileKey() else null
    }.getOrNull()

    private fun fdKeyOf(fd: java.io.FileDescriptor, fallbackPath: java.io.File): Any? {
        try {
            val st = android.system.Os.fstat(fd)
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

    private fun pathKeyOf(file: java.io.File): Any? {
        try {
            val st = android.system.Os.lstat(file.path)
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

    internal fun orphanWriteDescriptorForTests(): java.io.FileDescriptor? = synchronized(lock) {
        orphanWritePin?.fd
    }

    internal fun isOrphanWritePinnedForTests(): Boolean = synchronized(lock) {
        orphanWritePin?.let { !it.closed && it.fd.valid() } == true
    }

    private fun closeOrphanWritePinLocked() {
        orphanWritePin?.close()
        orphanWritePin = null
        orphanWriteFileKey = null
    }

    private fun openReadNoFollow(file: java.io.File): PinnedFd? {
        try {
            val noFollow = android.system.OsConstants.O_NOFOLLOW
            val nonBlock = android.system.OsConstants.O_NONBLOCK
            val cloExec = android.system.OsConstants.O_CLOEXEC
            if (noFollow != 0 && nonBlock != 0) {
                val flags = android.system.OsConstants.O_RDONLY or noFollow or nonBlock or cloExec
                val fd = android.system.Os.open(file.path, flags, 0)
                if (fd != null) {
                    return PinnedFd(fd) {
                        if (fd.valid()) runCatching { android.system.Os.close(fd) }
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

    private fun pinColdWriteOrphanLocked(file: java.io.File) {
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

    private fun hasZeroRev(dir: java.io.File): Boolean {
        val rev = java.io.File(dir, "app-revision")
        return rev.exists() && rev.length() == 0L
    }

    private fun clearOrphanRepairLocked() {
        orphanRepairNeeded = false
        closeOrphanWritePinLocked()
        reconcileOrphanWrites = false
    }

    private fun isColdOrphanStillPresentLocked(dir: java.io.File): Boolean {
        if (!orphanRepairNeeded) return false
        val writeFile = java.io.File(dir, "store-write-pending")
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

    private fun needsReconcile(dir: java.io.File, includeOrphanWriteRepair: Boolean): Boolean {
        if (java.io.File(dir, "store-drain-pending").exists()) return true
        if (!includeOrphanWriteRepair) return false
        if (java.io.File(dir, "store-write-pending").exists()) return true
        return hasZeroRev(dir)
    }

    /** Fingerprint of the pending marker state on disk using `hasWrite` presence (not write-marker text) so Rust
     * fail-closed truncation of `store-write-pending` never looks like a new marker state and restarts retries. */
    private fun reconcileKey(dir: java.io.File): String? {
        val drain = java.io.File(dir, "store-drain-pending")
        val write = java.io.File(dir, "store-write-pending")
        val hasDrain = drain.exists()
        val hasWrite = write.exists()
        if (hasDrain || hasWrite) {
            val d = if (hasDrain) runCatching { drain.readText().trim() }.getOrDefault("") else ""
            return "m:$hasDrain:$d|$hasWrite"
        }
        return if (hasZeroRev(dir)) "z:0" else null
    }

    /** Reconcile leftover `store-drain-pending` (and on cold startup, any orphaned `store-write-pending` or 0-byte
     * `app-revision` left by a crashed background write) once writes settle cleanly, retrying with backoff if a slow
     * cold boot times out the 2s drain barrier and re-running from [onOwnerReady] if boot outlasts retries. */
    private fun triggerDrainReconcileIfNeeded(
        app: Context,
        dir: java.io.File,
        useOrphanIfNeeded: Boolean = false,
        wakeWaiting: Boolean = false,
    ) {
        val handler = synchronized(lock) {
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
                val (repairOrphans, attemptKey, attemptEpoch) = synchronized(lock) {
                    reconcileWaitingRetry = null
                    val key = reconcileKey(dir)
                    activeReconcileKey = key
                    val v = reconcileOrphanWrites && isColdOrphanStillPresentLocked(dir)
                    reconcileOrphanWrites = false
                    Triple(v, key, reconcileWriteEpoch)
                }
                var settled = false
                try {
                    settled = ExactActivity.reconcileDrainPending(
                        app,
                        includeOrphanWriteRepair = repairOrphans,
                        allowOrphanWriteRepair = if (repairOrphans) {
                            { synchronized(lock) { isColdOrphanStillPresentLocked(dir) } }
                        } else {
                            { false }
                        },
                        onDrainSucceeded = {
                            synchronized(lock) { clearOrphanRepairLocked() }
                        },
                    )
                } finally {
                    synchronized(lock) {
                        val postKey = reconcileKey(dir)
                        if (postKey == null) {
                            clearOrphanRepairLocked()
                        }
                        val orphanStillPresent = isColdOrphanStillPresentLocked(dir)
                        val needOrphans = (repairOrphans || reconcileOrphanWrites) && orphanStillPresent
                        val stillNeeds = needsReconcile(dir, needOrphans)
                        val sawNewWrite = reconcileWriteEpoch != attemptEpoch
                        val hasWriteNow = java.io.File(dir, "store-write-pending").exists()
                        val followUpOrphans = reconcileOrphanWrites && orphanStillPresent
                        if (!followUpOrphans) reconcileOrphanWrites = false
                        if (!settled && reconcileRetryAttempts < 4 && stillNeeds) {
                            if (repairOrphans && orphanStillPresent) reconcileOrphanWrites = true
                            reconcileRetryAttempts++
                            reconcilePending = false
                            reconcileWaitingRetry = this
                            val delayMs = 2_000L shl (reconcileRetryAttempts - 1).coerceAtMost(3)
                            handler.postDelayed(this, delayMs)
                        } else if ((reconcilePending || (sawNewWrite && !hasWriteNow)) && needsReconcile(dir, followUpOrphans)) {
                            reconcilePending = false
                            reconcileRetryAttempts = 0
                            activeReconcileKey = postKey
                            handler.post(this)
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
                    handleObserverInvalidated(app, dir, this)
                    return
                }
                val name = path ?: return
                handleFileEvent(app, dir, masked, name)
            }
        }
        runCatching { obs.startWatching() }.onSuccess { observer = obs }
    }

    internal fun handleObserverInvalidated(
        app: Context,
        dir: java.io.File,
        source: android.os.FileObserver? = null,
    ) {
        val replaced = synchronized(lock) {
            if (source != null && observer !== source) {
                false
            } else {
                observer?.stopWatching()
                observer = null
                closeOrphanWritePinLocked()
                reconcileExhaustedKey = null
                if (!hasZeroRev(dir)) clearOrphanRepairLocked()
                installObserverLocked(app)
                true
            }
        }
        if (replaced) {
            dispatchBroadcastNow(app)
            triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = true, wakeWaiting = true)
        }
    }

    private fun alreadyBroadcastCurrentRev(dir: java.io.File): Boolean {
        val rev = readNonEmptyToken(java.io.File(dir, "app-revision")) ?: return false
        return rev == readNonEmptyToken(java.io.File(dir, "last-broadcast-revision"))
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
            val isNewMarker = (masked and (
                android.os.FileObserver.MOVED_TO or android.os.FileObserver.CREATE
                )) != 0
            synchronized(lock) {
                if (isNewMarker) reconcileWriteEpoch++
                if (reconcileExhaustedKey != null && (isNewMarker || reconcileKey(dir) != reconcileExhaustedKey)) {
                    reconcileExhaustedKey = null
                }
            }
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
            if (name == "store-write-pending" || name == "app-revision") {
                if (name == "store-write-pending") {
                    synchronized(lock) {
                        closeOrphanWritePinLocked()
                        if (!hasZeroRev(dir)) clearOrphanRepairLocked()
                    }
                }
                triggerDrainReconcileIfNeeded(app, dir, useOrphanIfNeeded = name == "store-write-pending")
            } else if (name == "store-drain-pending") {
                synchronized(lock) {
                    if (reconcileKey(dir) == null) {
                        reconcileExhaustedKey = null
                        clearOrphanRepairLocked()
                    }
                }
            }
            // While any pending marker remains on disk, widgets stay fail-closed and were already woken
            // when the marker appeared; suppress redundant app-revision broadcasts until pending clears.
            if (name == "app-revision" && hasAnyPendingMarker(dir)) return
            if (!hasAnyPendingMarker(dir) &&
                (name == "app-revision" || name == "store-drain-pending") &&
                alreadyBroadcastCurrentRev(dir)
            ) {
                return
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
