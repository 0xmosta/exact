package dev.exact.canvas

import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.util.Log
import java.util.IdentityHashMap
import java.util.concurrent.Executor
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadFactory
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantLock

/** Outcome returned by [PictureExecutor.tryExecute] to distinguish temporary queue backpressure
 * from permanent executor closure (LLP 1145 D5). */
enum class PictureDispatchResult {
    /** The task was accepted and will run on the executor. */
    ACCEPTED,
    /** The executor is still open but its queue is temporarily full; retry without failing the picture. */
    BACKPRESSURED,
    /** The executor is permanently closed and will not accept more work; settle once and stop retrying. */
    CLOSED,
}

/** Picture provider executor contract that reports temporary queue backpressure and permanent
 * shutdown distinctly (LLP 1145 D5). */
fun interface PictureExecutor {
    fun tryExecute(task: Runnable): PictureDispatchResult
}

/** Cancellation-capacity-backed platform [signal] for a single cancellable platform operation
 * (LLP 1145 D5). Close via [use] as soon as the platform call returns so its slot returns to
 * [PictureCancels] when the call finishes uncancelled; if the host retires the request while the
 * lease is active, ownership of the slot transfers to the cancellation worker until `signal.cancel()`
 * returns. */
class SignalLease internal constructor(
    val signal: CancellationSignal,
    internal val owner: PictureCancellation,
) : AutoCloseable {
    internal var state: Int = ACTIVE

    override fun close() = PictureCancels.releaseLease(this)

    internal companion object {
        const val ACTIVE = 0
        const val RELEASED = 1
        const val CANCELLING = 2
    }
}

/** Cancellation state for an in-flight package picture request (LLP 1145 D5).
 * Host retirement ([isCanceled]) turns true immediately on the owner thread before platform signals
 * and extension callbacks run on separate off-thread executors. Platform operations obtain a
 * [SignalLease] coupled 1-to-1 with [PictureCancels]'s bounded worker pool only when ready to enter
 * their provider, so queued tasks on a busy executor never reserve process-wide cancellation
 * capacity and every active platform call is guaranteed a free cancellation worker even when all
 * other workers are blocked in held local provider hooks.
 *
 * Prefer [whenSignal] on the main thread and on shared serial executors so capacity saturation and
 * temporary executor backpressure yield and defer admission without blocking main, cancellation
 * workers, or unrelated executors; [acquireSignal] and [withSignal] are synchronous helpers for
 * dedicated worker threads. Reply and retryable cancellation settle the handle terminally for
 * admission while retaining capacity for any already-running platform call until it returns or host
 * retirement cancels it. Cancelling a lease's [CancellationSignal] locally without host retirement
 * leaves [isCanceled] false so the provider can still request a retryable `(null, null)` cancellation. */
class PictureCancellation {
    private val retired = AtomicBoolean(false)
    private val settled = AtomicBoolean(false)
    internal val activeLeases = ArrayList<SignalLease>()
    internal val listeners = ArrayList<() -> Unit>()
    @Volatile internal var onDeferredFailure: ((Throwable) -> Unit)? = null

    /** True once the host has retired this picture request. */
    val isCanceled: Boolean get() = retired.get()

    /** True once the request has retired or settled (terminal for new provider admissions). */
    internal val isClosed: Boolean get() = retired.get() || settled.get()

    /** Run [block] with a cancellation-capacity-backed [CancellationSignal] once ready on
     * [executor] and capacity is available, without blocking the caller or reserving a permit while
     * queued. When [executor] is provided (it must run tasks asynchronously, never inline on a
     * cancellation worker), submission runs off main and isolated per executor; a live
     * [ExecutorService] throwing [RejectedExecutionException] is treated as temporary backpressure
     * while a shut-down [ExecutorService] or a non-[ExecutorService] [Executor] wrapper throwing
     * [RejectedExecutionException] is treated as permanent closure (use the [PictureExecutor]
     * overload when wrapping a bounded executor). When [executor] is null, [block] runs immediately
     * on the caller if a slot is free, or posts to the main looper once capacity returns. */
    fun whenSignal(executor: Executor? = null, block: (CancellationSignal) -> Unit) =
        PictureCancels.whenSignal(this, executor, block)

    /** Run [block] with a cancellation-capacity-backed [CancellationSignal] on a [PictureExecutor]
     * that explicitly distinguishes [PictureDispatchResult.BACKPRESSURED] (retryable without
     * failing the picture) from [PictureDispatchResult.CLOSED] (settle once and stop retrying). */
    fun whenSignal(executor: PictureExecutor, block: (CancellationSignal) -> Unit) =
        PictureCancels.whenSignal(this, executor, block)

    /** Synchronously acquire a cancellation-capacity-backed [SignalLease] for one platform call, or
     * null if the request has retired or settled (or, on the main thread, if every cancellation slot
     * is currently in use; prefer [whenSignal] on main or shared serial executors). */
    fun acquireSignal(): SignalLease? = PictureCancels.acquireLease(this)

    /** Synchronously run [block] with a cancellation-capacity-backed [CancellationSignal],
     * releasing its slot on return. Throws [OperationCanceledException] if the request retires or
     * settles before a slot is acquired (or if called on the main thread while all slots are in
     * use; prefer [whenSignal] on main or shared serial executors). */
    fun <T> withSignal(block: (CancellationSignal) -> T): T {
        val lease = acquireSignal() ?: throw OperationCanceledException()
        return lease.use { block(it.signal) }
    }

    /** Register an extension callback invoked off the owner thread (or posted to main in `owner=0`
     * mode) if the host retires this request. */
    fun onCancel(listener: () -> Unit) = PictureCancels.registerListener(this, listener)

    internal fun markRetired(): Boolean = retired.compareAndSet(false, true)

    internal fun markSettled(): Boolean = settled.compareAndSet(false, true)

    internal fun settle() = PictureCancels.settle(this)
}

/** Bounded cancellation capacity, lazy execution-time admission, per-executor isolated submission
 * off main and off cancellation workers, explicit backpressure vs closure handling, platform signal
 * workers, resident off-UI retry, and extension callback dispatch (LLP 1145 D5).
 *
 * Conservation invariant under [lock]:
 * `availablePermits + totalActiveLeases + activePlatformCancels == MAX_PLATFORM_CANCEL_WORKERS`.
 * Permits are taken only when a task reaches its executor and enters its provider (never while
 * queued), extension submission never runs on Android main or on cancellation workers, each
 * executor has its own isolated submission lane so a blocked `execute` cannot stall independent
 * executors, and every active [SignalLease] owns one worker slot in advance. */
internal object PictureCancels {
    const val MAX_PLATFORM_CANCEL_WORKERS = 8
    private const val RETRY_DELAY_MS = 25L

    private class PendingAdmission(
        val cancel: PictureCancellation,
        val lane: ExecutorLane,
        val block: (CancellationSignal) -> Unit,
        var state: Int,
    ) {
        companion object {
            const val WAITING = 0
            const val DISPATCHED = 1
            const val DONE = 2
        }
    }

    private class ExecutorLane(
        val key: Any,
        val submit: (Runnable) -> PictureDispatchResult,
    ) {
        val waiting = ArrayDeque<PendingAdmission>()
        var inFlight = 0
        var submitting = false
        var retryAtNanos = 0L
    }

    private val lock = ReentrantLock()
    private val permitAvailable = lock.newCondition()
    private val waitingChanged = lock.newCondition()
    private val drained = lock.newCondition()
    private val retryWake = lock.newCondition()
    private val laneTimerWake = lock.newCondition()
    private val admissionIdle = lock.newCondition()
    private var availablePermits = MAX_PLATFORM_CANCEL_WORKERS
    private val executorLanes = IdentityHashMap<Any, ExecutorLane>()
    private var totalWaitingCount = 0
    private var activeSubmitters = 0
    private val pendingSignals = ArrayDeque<CancellationSignal>()
    private var runningWorkers = 0
    private var activePlatformCancels = 0
    private var retryPending = false
    private var fallbackRetryDue = false
    private var retryGeneration = 0L
    private var loopsStarted = false

    private val mainExecutor = Executor { task ->
        if (!Handler(Looper.getMainLooper()).post(task)) {
            throw RejectedExecutionException("main looper is quitting")
        }
    }

    private val defaultPool = ThreadPoolExecutor(
        MAX_PLATFORM_CANCEL_WORKERS, MAX_PLATFORM_CANCEL_WORKERS, 60L, TimeUnit.SECONDS,
        LinkedBlockingQueue(),
        ThreadFactory { r -> Thread(r, "exact-picture-signal-cancel").apply { isDaemon = true } },
    ).apply { allowCoreThreadTimeOut(true) }

    private val admissionSubmitters = ThreadPoolExecutor(
        MAX_PLATFORM_CANCEL_WORKERS, MAX_PLATFORM_CANCEL_WORKERS, 60L, TimeUnit.SECONDS,
        LinkedBlockingQueue(),
        ThreadFactory { r -> Thread(r, "exact-picture-admission-submit").apply { isDaemon = true } },
    ).apply { allowCoreThreadTimeOut(true) }

    private val defaultRetryScheduler = Executors.newSingleThreadScheduledExecutor { r ->
        Thread(r, "exact-picture-cancel-retry").apply { isDaemon = true }
    }

    private val listenerCancels = Executors.newSingleThreadExecutor { r ->
        Thread(r, "exact-picture-cancel").apply { isDaemon = true }
    }

    internal var platformCancelExecutor: Executor = defaultPool
    internal var retryScheduler: (Long, Runnable) -> Unit = { delayMs, task ->
        defaultRetryScheduler.schedule(task, delayMs, TimeUnit.MILLISECONDS)
    }

    /** Ensure both resident off-main daemon loops (cancellation retry fallback and backpressured
     * lane retry timer) are running before admitting any interruptible platform operation. */
    private fun ensureBackgroundLoopsLocked() {
        if (loopsStarted) return
        Thread({ runFallbackRetryLoop() }, "exact-picture-cancel-retry-loop").apply {
            isDaemon = true
        }.start()
        Thread({ runAdmissionTimerLoop() }, "exact-picture-admission-retry").apply {
            isDaemon = true
        }.start()
        loopsStarted = true
    }

    private fun adapterForExecutor(executor: Executor): (Runnable) -> PictureDispatchResult = { task ->
        try {
            executor.execute(task)
            PictureDispatchResult.ACCEPTED
        } catch (e: RejectedExecutionException) {
            // Only an open ExecutorService can reliably distinguish temporary queue backpressure
            // from shutdown; non-ExecutorService wrappers use PictureExecutor for backpressure.
            if (executor !== mainExecutor && executor is ExecutorService && !executor.isShutdown) {
                PictureDispatchResult.BACKPRESSURED
            } else {
                throw e
            }
        }
    }

    private fun laneForLocked(key: Any, submit: (Runnable) -> PictureDispatchResult): ExecutorLane =
        executorLanes.getOrPut(key) { ExecutorLane(key, submit) }

    private fun pruneClosedHeadLocked(lane: ExecutorLane) {
        var removed = false
        while (lane.waiting.isNotEmpty() && lane.waiting.first().cancel.isClosed) {
            val closed = lane.waiting.removeFirst()
            closed.state = PendingAdmission.DONE
            totalWaitingCount--
            removed = true
        }
        if (removed) waitingChanged.signalAll()
    }

    private fun pruneLaneIfIdleLocked(lane: ExecutorLane) {
        if (lane.waiting.isEmpty() && lane.inFlight == 0 && !lane.submitting && lane.retryAtNanos == 0L) {
            if (executorLanes[lane.key] === lane) executorLanes.remove(lane.key)
        }
    }

    private fun isLaneReadyLocked(lane: ExecutorLane, nowNanos: Long): Boolean {
        pruneClosedHeadLocked(lane)
        return !lane.submitting &&
            lane.waiting.isNotEmpty() &&
            availablePermits > 0 &&
            lane.inFlight < availablePermits &&
            (lane.retryAtNanos == 0L || nowNanos >= lane.retryAtNanos)
    }

    private fun pumpLaneLocked(lane: ExecutorLane) {
        val now = System.nanoTime()
        if (!isLaneReadyLocked(lane, now)) {
            pruneLaneIfIdleLocked(lane)
            return
        }
        lane.retryAtNanos = 0L
        lane.submitting = true
        activeSubmitters++
        try {
            admissionSubmitters.execute { runLaneSubmitter(lane) }
        } catch (e: Throwable) {
            Log.e("exact", "picture admission submitter execute failed: $e")
            lane.submitting = false
            activeSubmitters--
            lane.retryAtNanos = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(RETRY_DELAY_MS)
            laneTimerWake.signal()
            if (activeSubmitters == 0) admissionIdle.signalAll()
        }
    }

    private fun pumpAllLanesLocked() {
        if (availablePermits == 0 || executorLanes.isEmpty()) return
        for (lane in executorLanes.values.toList()) {
            pumpLaneLocked(lane)
        }
    }

    fun whenSignal(cancel: PictureCancellation, executor: Executor?, block: (CancellationSignal) -> Unit) {
        if (cancel.isClosed) return
        if (executor == null) {
            var immediateLease: SignalLease? = null
            lock.lock()
            try {
                if (cancel.isClosed) return
                ensureBackgroundLoopsLocked()
                if (availablePermits > 0) {
                    availablePermits--
                    val lease = SignalLease(CancellationSignal(), cancel)
                    cancel.activeLeases += lease
                    immediateLease = lease
                } else {
                    val lane = laneForLocked(mainExecutor, adapterForExecutor(mainExecutor))
                    lane.waiting.addLast(PendingAdmission(cancel, lane, block, PendingAdmission.WAITING))
                    totalWaitingCount++
                    waitingChanged.signalAll()
                }
            } finally {
                lock.unlock()
            }
            if (immediateLease != null) runLease(immediateLease, block)
            return
        }
        enqueueOnLane(cancel, executor, adapterForExecutor(executor), block)
    }

    fun whenSignal(cancel: PictureCancellation, executor: PictureExecutor, block: (CancellationSignal) -> Unit) {
        if (cancel.isClosed) return
        enqueueOnLane(cancel, executor, executor::tryExecute, block)
    }

    private fun enqueueOnLane(
        cancel: PictureCancellation,
        key: Any,
        submit: (Runnable) -> PictureDispatchResult,
        block: (CancellationSignal) -> Unit,
    ) {
        lock.lock()
        try {
            if (cancel.isClosed) return
            ensureBackgroundLoopsLocked()
            val lane = laneForLocked(key, submit)
            lane.waiting.addLast(PendingAdmission(cancel, lane, block, PendingAdmission.WAITING))
            totalWaitingCount++
            waitingChanged.signalAll()
            pumpLaneLocked(lane)
        } finally {
            lock.unlock()
        }
    }

    fun acquireLease(cancel: PictureCancellation): SignalLease? {
        if (cancel.isClosed) return null
        val onMain = Looper.myLooper() == Looper.getMainLooper()
        lock.lock()
        try {
            if (cancel.isClosed) return null
            ensureBackgroundLoopsLocked()
            while (availablePermits == 0 && !cancel.isClosed) {
                if (onMain) return null
                try {
                    permitAvailable.await()
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    return null
                }
            }
            if (cancel.isClosed) return null
            availablePermits--
            val lease = SignalLease(CancellationSignal(), cancel)
            cancel.activeLeases += lease
            return lease
        } finally {
            lock.unlock()
        }
    }

    fun releaseLease(lease: SignalLease) {
        lock.lock()
        try {
            if (lease.state != SignalLease.ACTIVE) return
            lease.state = SignalLease.RELEASED
            lease.owner.activeLeases.remove(lease)
            availablePermits++
            permitAvailable.signalAll()
            pumpAllLanesLocked()
        } finally {
            lock.unlock()
        }
    }

    /** Mark [cancel] terminally settled (reply or retryable cancellation): drop any waiting or
     * queued admissions so no callback can start after settlement, while retaining capacity for
     * already-running platform leases until they return or host retirement cancels them. */
    fun settle(cancel: PictureCancellation) {
        lock.lock()
        try {
            if (!cancel.markSettled()) return
            dropWaitingLocked(cancel)
            permitAvailable.signalAll()
        } finally {
            lock.unlock()
        }
    }

    private fun dropWaitingLocked(cancel: PictureCancellation) {
        var removed = false
        for (lane in executorLanes.values.toList()) {
            val iter = lane.waiting.iterator()
            while (iter.hasNext()) {
                val next = iter.next()
                if (next.cancel === cancel) {
                    next.state = PendingAdmission.DONE
                    iter.remove()
                    totalWaitingCount--
                    removed = true
                }
            }
            pruneLaneIfIdleLocked(lane)
        }
        if (removed) waitingChanged.signalAll()
    }

    private fun runAdmissionTimerLoop() {
        while (true) {
            lock.lock()
            try {
                var nextDeadline = Long.MAX_VALUE
                val now = System.nanoTime()
                for (lane in executorLanes.values.toList()) {
                    if (lane.retryAtNanos == 0L) continue
                    pruneClosedHeadLocked(lane)
                    if (lane.waiting.isEmpty() || availablePermits == 0) {
                        lane.retryAtNanos = 0L
                        pruneLaneIfIdleLocked(lane)
                        continue
                    }
                    if (now >= lane.retryAtNanos) {
                        lane.retryAtNanos = 0L
                        pumpLaneLocked(lane)
                    } else if (lane.retryAtNanos < nextDeadline) {
                        nextDeadline = lane.retryAtNanos
                    }
                }
                if (nextDeadline == Long.MAX_VALUE) {
                    laneTimerWake.await()
                } else {
                    val waitNanos = nextDeadline - System.nanoTime()
                    if (waitNanos > 0L) laneTimerWake.awaitNanos(waitNanos)
                }
            } catch (_: InterruptedException) {
                continue
            } finally {
                lock.unlock()
            }
        }
    }

    private fun runLaneSubmitter(lane: ExecutorLane) {
        try {
            while (true) {
                val admission: PendingAdmission
                lock.lock()
                try {
                    val now = System.nanoTime()
                    pruneClosedHeadLocked(lane)
                    if (lane.waiting.isEmpty() ||
                        availablePermits == 0 ||
                        lane.inFlight >= availablePermits ||
                        (lane.retryAtNanos != 0L && now < lane.retryAtNanos)
                    ) {
                        return
                    }
                    admission = lane.waiting.removeFirst()
                    totalWaitingCount--
                    waitingChanged.signalAll()
                    admission.state = PendingAdmission.DISPATCHED
                    lane.inFlight++
                } finally {
                    lock.unlock()
                }

                var failure: Throwable? = null
                val result = try {
                    lane.submit { enterExecutor(admission) }
                } catch (e: Throwable) {
                    failure = e
                    PictureDispatchResult.CLOSED
                }

                when (result) {
                    PictureDispatchResult.ACCEPTED -> {
                        // Accepted onto lane's executor; loop while this lane still has eligible waiters.
                    }
                    PictureDispatchResult.BACKPRESSURED -> {
                        lock.lock()
                        try {
                            lane.inFlight--
                            if (!admission.cancel.isClosed) {
                                admission.state = PendingAdmission.WAITING
                                lane.waiting.addFirst(admission)
                                totalWaitingCount++
                                waitingChanged.signalAll()
                                lane.retryAtNanos = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(RETRY_DELAY_MS)
                                laneTimerWake.signal()
                                return
                            }
                            // Retired/settled request was rejected: release its in-flight slot and keep looping
                            // so any live waiter on this lane proceeds without needing another permit release.
                            admission.state = PendingAdmission.DONE
                        } finally {
                            lock.unlock()
                        }
                    }
                    PictureDispatchResult.CLOSED -> {
                        if (failure != null) {
                            Log.e("exact", "picture deferred signal dispatch failed: $failure")
                        }
                        lock.lock()
                        try {
                            lane.inFlight--
                            admission.state = PendingAdmission.DONE
                        } finally {
                            lock.unlock()
                        }
                        val cancel = admission.cancel
                        if (!cancel.isClosed) {
                            val err = failure ?: RejectedExecutionException("picture executor is closed")
                            try {
                                cancel.onDeferredFailure?.invoke(err)
                            } catch (inner: Throwable) {
                                Log.e("exact", "picture deferred failure handler threw: $inner")
                            }
                        }
                    }
                }
            }
        } finally {
            lock.lock()
            try {
                lane.submitting = false
                activeSubmitters--
                if (isLaneReadyLocked(lane, System.nanoTime())) {
                    pumpLaneLocked(lane)
                } else {
                    pruneLaneIfIdleLocked(lane)
                }
                if (activeSubmitters == 0) admissionIdle.signalAll()
            } finally {
                lock.unlock()
            }
        }
    }

    private fun enterExecutor(admission: PendingAdmission) {
        val cancel = admission.cancel
        val lane = admission.lane
        val lease: SignalLease
        lock.lock()
        try {
            lane.inFlight--
            // Reaching the executor freed a queue entry on this lane; clear any backpressure backoff.
            lane.retryAtNanos = 0L
            if (admission.state != PendingAdmission.DISPATCHED || cancel.isClosed) {
                admission.state = PendingAdmission.DONE
                pumpLaneLocked(lane)
                return
            }
            if (availablePermits == 0) {
                // Capacity filled before this task reached its executor: yield the executor and wait.
                admission.state = PendingAdmission.WAITING
                lane.waiting.addLast(admission)
                totalWaitingCount++
                waitingChanged.signalAll()
                return
            }
            admission.state = PendingAdmission.DONE
            availablePermits--
            lease = SignalLease(CancellationSignal(), cancel)
            cancel.activeLeases += lease
            pumpLaneLocked(lane)
        } finally {
            lock.unlock()
        }
        runLease(lease, admission.block)
    }

    private fun runLease(lease: SignalLease, block: (CancellationSignal) -> Unit) {
        val cancel = lease.owner
        try {
            lease.use {
                if (cancel.isClosed) return
                block(it.signal)
            }
        } catch (e: Throwable) {
            val handler = cancel.onDeferredFailure
            if (handler != null) {
                handler(e)
            } else if (e is OperationCanceledException && cancel.isClosed) {
                // Host already retired or settled this request.
            } else {
                throw e
            }
        }
    }

    fun registerListener(cancel: PictureCancellation, listener: () -> Unit) {
        val runNow = run {
            lock.lock()
            try {
                if (cancel.isCanceled) true else { cancel.listeners += listener; false }
            } finally {
                lock.unlock()
            }
        }
        if (runNow) deliverListener(listener)
    }

    fun retire(cancel: PictureCancellation) {
        val listeners: List<() -> Unit>
        var queuedSignals = false
        lock.lock()
        try {
            if (!cancel.markRetired()) return
            dropWaitingLocked(cancel)
            for (lease in cancel.activeLeases) {
                if (lease.state == SignalLease.ACTIVE) {
                    lease.state = SignalLease.CANCELLING
                    pendingSignals.addLast(lease.signal)
                    activePlatformCancels++
                    queuedSignals = true
                }
            }
            cancel.activeLeases.clear()
            listeners = cancel.listeners.toList()
            cancel.listeners.clear()
            // Wake any background thread blocked in acquireLease() waiting for capacity on this handle.
            permitAvailable.signalAll()
        } finally {
            lock.unlock()
        }
        if (queuedSignals) pumpPlatformCancels()
        for (listener in listeners) deliverListener(listener)
    }

    fun pumpIfPending() {
        val pending = run {
            lock.lock()
            try { pendingSignals.isNotEmpty() } finally { lock.unlock() }
        }
        if (pending) pumpPlatformCancels()
    }

    private fun pumpPlatformCancels() {
        while (true) {
            lock.lock()
            val shouldStart = try {
                if (runningWorkers < MAX_PLATFORM_CANCEL_WORKERS && runningWorkers < activePlatformCancels) {
                    runningWorkers++
                    true
                } else {
                    false
                }
            } finally {
                lock.unlock()
            }
            if (!shouldStart) return
            try {
                platformCancelExecutor.execute { runWorker() }
            } catch (e: Throwable) {
                Log.e("exact", "picture platform cancellation submit failed: $e")
                var scheduledGen = -1L
                lock.lock()
                try {
                    runningWorkers--
                    if (pendingSignals.isNotEmpty() && !retryPending) {
                        retryPending = true
                        scheduledGen = ++retryGeneration
                    }
                } finally {
                    lock.unlock()
                }
                if (scheduledGen >= 0L) scheduleRetry(scheduledGen)
                return
            }
        }
    }

    private fun scheduleRetry(gen: Long) {
        val task = Runnable {
            lock.lock()
            try {
                if (retryGeneration == gen) retryPending = false
            } finally {
                lock.unlock()
            }
            pumpPlatformCancels()
        }
        try {
            retryScheduler(RETRY_DELAY_MS, task)
        } catch (e: Throwable) {
            Log.e("exact", "picture platform cancellation retry schedule failed: $e")
            // Wake the pre-started resident off-main retry daemon with zero allocation or main-looper dependency.
            lock.lock()
            try {
                if (retryGeneration == gen) {
                    fallbackRetryDue = true
                    retryWake.signal()
                }
            } finally {
                lock.unlock()
            }
        }
    }

    private fun runFallbackRetryLoop() {
        while (true) {
            lock.lock()
            try {
                while (!fallbackRetryDue) {
                    retryWake.await()
                }
                val gen = retryGeneration
                var remaining = TimeUnit.MILLISECONDS.toNanos(RETRY_DELAY_MS)
                while (fallbackRetryDue && retryGeneration == gen && remaining > 0L) {
                    remaining = retryWake.awaitNanos(remaining)
                }
                if (!fallbackRetryDue || retryGeneration != gen) continue
                fallbackRetryDue = false
                retryPending = false
            } catch (_: InterruptedException) {
                continue
            } finally {
                lock.unlock()
            }
            try {
                pumpPlatformCancels()
            } catch (e: Throwable) {
                Log.e("exact", "picture platform cancellation fallback pump threw: $e")
            }
        }
    }

    private fun runWorker() {
        while (true) {
            val next = run {
                lock.lock()
                try {
                    val sig = pendingSignals.removeFirstOrNull()
                    if (sig == null) {
                        runningWorkers--
                        if (activePlatformCancels == 0) drained.signalAll()
                    }
                    sig
                } finally {
                    lock.unlock()
                }
            } ?: return
            try {
                next.cancel()
            } catch (e: Throwable) {
                Log.e("exact", "picture platform cancellation threw: $e")
            } finally {
                // Return the permit and notify isolated per-executor submitter lanes; never invoke
                // an extension's Executor.execute on a cancellation worker thread.
                lock.lock()
                try {
                    activePlatformCancels--
                    availablePermits++
                    permitAvailable.signalAll()
                    pumpAllLanesLocked()
                    if (activePlatformCancels == 0) drained.signalAll()
                } finally {
                    lock.unlock()
                }
            }
        }
    }

    fun deliverListener(listener: () -> Unit) {
        val run = Runnable {
            try {
                listener()
            } catch (e: Throwable) {
                Log.e("exact", "picture cancellation listener threw: $e")
            }
        }
        // In main-thread host mode (owner=0) post to main after the current turn so host calls
        // reach the main thread's thread-local Rust host; otherwise run off the owner thread.
        try {
            if (Exact.owner != null) {
                listenerCancels.execute(run)
            } else {
                Handler(Looper.getMainLooper()).post(run)
            }
        } catch (e: Throwable) {
            Log.e("exact", "picture cancellation listener submit failed: $e")
        }
    }

    fun poolSizeForTests(): Int = defaultPool.poolSize

    fun availablePermitsForTests(): Int {
        lock.lock()
        try { return availablePermits } finally { lock.unlock() }
    }

    fun waitingCountForTests(): Int {
        lock.lock()
        try { return totalWaitingCount } finally { lock.unlock() }
    }

    fun awaitWaitingCountForTests(expected: Int, timeoutMs: Long = 5_000L): Boolean {
        var remaining = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        lock.lock()
        try {
            while (totalWaitingCount != expected && remaining > 0L) {
                remaining = waitingChanged.awaitNanos(remaining)
            }
            return totalWaitingCount == expected
        } finally {
            lock.unlock()
        }
    }

    /** Wait until every currently eligible non-backpressured lane submitter has finished. */
    fun flushAdmissionsForTests(timeoutMs: Long = 5_000L): Boolean {
        var remaining = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        lock.lock()
        try {
            while (remaining > 0L) {
                val hasReady = executorLanes.values.any { lane ->
                    pruneClosedHeadLocked(lane)
                    !lane.submitting &&
                        lane.waiting.isNotEmpty() &&
                        availablePermits > 0 &&
                        lane.inFlight < availablePermits &&
                        lane.retryAtNanos == 0L
                }
                if (!hasReady && activeSubmitters == 0) return true
                remaining = admissionIdle.awaitNanos(remaining)
            }
            return activeSubmitters == 0
        } finally {
            lock.unlock()
        }
    }

    fun awaitPermitForTests(timeoutMs: Long = 5_000L): Boolean {
        var remaining = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        lock.lock()
        try {
            while (availablePermits == 0 && remaining > 0L) {
                remaining = permitAvailable.awaitNanos(remaining)
            }
            return availablePermits > 0
        } finally {
            lock.unlock()
        }
    }

    fun delegatePlatformCancelForTests(task: Runnable) = defaultPool.execute(task)

    fun resetExecutorsForTests() {
        lock.lock()
        try {
            platformCancelExecutor = defaultPool
            retryScheduler = { delayMs, task ->
                defaultRetryScheduler.schedule(task, delayMs, TimeUnit.MILLISECONDS)
            }
            fallbackRetryDue = false
            retryPending = false
            retryGeneration++
            retryWake.signalAll()
        } finally {
            lock.unlock()
        }
        pumpPlatformCancels()
    }

    fun flushForTests(timeoutMs: Long = 5_000L) {
        var remaining = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        var leftover: Int
        lock.lock()
        try {
            while (activePlatformCancels > 0 && remaining > 0L) {
                remaining = drained.awaitNanos(remaining)
            }
            leftover = activePlatformCancels
        } finally {
            lock.unlock()
        }
        if (leftover > 0) {
            throw AssertionError("timed out waiting for $leftover active platform picture cancellation(s) to finish")
        }
        listenerCancels.submit {}.get(timeoutMs, TimeUnit.MILLISECONDS)
    }
}
