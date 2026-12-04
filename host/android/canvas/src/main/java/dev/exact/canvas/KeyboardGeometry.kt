package dev.exact.canvas

import android.annotation.TargetApi
import android.view.WindowInsets
import android.view.WindowInsetsAnimation

/**
 * LLP 1039 D11 — Android API 31+ resting keyboard overlap tracker.
 *
 * Tracks each IME [WindowInsetsAnimation] from `onPrepare` (or midway `onProgress`)
 * through `onEnd`, plus controlled drags from [Dismissal]. Letting an animation go and
 * sampling the inset are separate steps: once no IME motion remains and the window is
 * attached, the tracker reads the IME inset and delivers a dedicated resting sample
 * carrying its `(windowToken, generation)` FIFO behind `Owner.window`.
 *
 * Late callback install leaves the resting overlap unknown (silence does not make it
 * known, and the inset held at `onPrepare` is never taken as resting): the first
 * accepted resting sample after a late install carries `seedSilent = true`, setting
 * resting and `announced` without firing `keyboardgeometrychange`.
 */
internal class KeyboardGeometryTracker(
    private val onMotion: (windowToken: Long, generation: Long, lateInstallUnknown: Boolean) -> Unit,
    private val onRestingSample: (windowToken: Long, generation: Long, imeBottomPx: Int, seedSilent: Boolean) -> Unit,
    private val onProgressDepth: (depthPx: Int) -> Unit,
    private val readCurrentImeBottomPx: () -> Int?,
) {
    var installed: Boolean = false
        private set
    var attached: Boolean = false
        private set
    var windowToken: Long = 0L
        private set
    var generation: Long = 0L
        private set
    var lateInstallPending: Boolean = false
        private set

    private val runningAnimations = LinkedHashSet<Any>()
    private var controlledDragActive = false
    private var lastUnanimatedImeBottom = -1

    val isMoving: Boolean
        get() = runningAnimations.isNotEmpty() || controlledDragActive

    /** Install or remove tracking. Returns true when installation state changed. */
    fun setInstalled(want: Boolean, lateInstall: Boolean): Boolean {
        if (want == installed) return false
        installed = want
        runningAnimations.clear()
        if (want) {
            generation += 1
            if (lateInstall) {
                lateInstallPending = true
                // Silence does not make resting overlap known after a late install.
                onMotion(windowToken, generation, true)
            } else {
                lateInstallPending = false
            }
        } else {
            lateInstallPending = false
            lastUnanimatedImeBottom = -1
            onProgressDepth(-1)
        }
        return true
    }

    /** Window attached or reactivated: new window token, sample again when known. */
    fun onWindowAttached() {
        attached = true
        windowToken += 1
        generation += 1
        runningAnimations.clear()
        controlledDragActive = false
        lastUnanimatedImeBottom = -1
        if (installed && !lateInstallPending) {
            sampleIfResting()
        }
    }

    /** Window detached: discard tracked animations without sampling. */
    fun onWindowDetached() {
        attached = false
        runningAnimations.clear()
        controlledDragActive = false
        onProgressDepth(-1)
    }

    /** `WindowInsetsAnimation.Callback.onPrepare` for an IME animation. */
    fun onPrepare(animation: Any) {
        if (!installed) return
        // Do not read the inset at onPrepare as resting: it can be the target of an interrupted motion.
        runningAnimations.add(animation)
        generation += 1
        onMotion(windowToken, generation, lateInstallPending)
    }

    /** `WindowInsetsAnimation.Callback.onProgress` for running IME animations. */
    fun onProgress(imeBottomPx: Int, runningImeAnimations: List<Any>) {
        if (!installed) return
        var newlyTracked = false
        for (anim in runningImeAnimations) {
            if (runningAnimations.add(anim)) newlyTracked = true
        }
        if (newlyTracked) {
            generation += 1
            onMotion(windowToken, generation, lateInstallPending)
        }
        onProgressDepth(imeBottomPx)
    }

    /** `WindowInsetsAnimation.Callback.onEnd` for an IME animation. */
    fun onEnd(animation: Any) {
        if (!installed) return
        // Step 1: let the animation go.
        runningAnimations.remove(animation)
        if (runningAnimations.isEmpty()) onProgressDepth(-1)
        // Step 2: sample only when no IME motion remains and the window is attached.
        sampleIfResting()
    }

    /** Controlled drag (`Dismissal.Control`) became ready. */
    fun onControlledDragStart() {
        controlledDragActive = true
        if (!installed) return
        generation += 1
        onMotion(windowToken, generation, lateInstallPending)
    }

    /** Controlled drag (`Dismissal.Control`) finished or was cancelled. */
    fun onControlledDragEnd() {
        // Step 1: let the controlled drag go.
        controlledDragActive = false
        if (!installed) return
        // Step 2: sample only when no IME motion remains and the window is attached.
        sampleIfResting()
    }

    /** `onApplyWindowInsets` reported IME bottom inset [imeBottomPx]. */
    fun onWindowInsetsApplied(imeBottomPx: Int) {
        if (!installed || !attached || isMoving) return
        // While late-install resting is unknown, an inset dispatch alone never settles it.
        if (lateInstallPending) return
        val clamped = imeBottomPx.coerceAtLeast(0)
        if (clamped == lastUnanimatedImeBottom) return
        lastUnanimatedImeBottom = clamped
        generation += 1
        onRestingSample(windowToken, generation, clamped, false)
    }

    private fun sampleIfResting() {
        if (!installed || !attached || isMoving) return
        val imeBottom = readCurrentImeBottomPx()?.coerceAtLeast(0) ?: return
        val seed = lateInstallPending
        if (seed) lateInstallPending = false
        lastUnanimatedImeBottom = imeBottom
        onRestingSample(windowToken, generation, imeBottom, seed)
    }
}

/** API 31+ `WindowInsetsAnimation.Callback` driving [KeyboardGeometryTracker]. */
@TargetApi(31)
internal class KeyboardGeometryCallback(private val tracker: KeyboardGeometryTracker) :
    WindowInsetsAnimation.Callback(DISPATCH_MODE_CONTINUE_ON_SUBTREE) {

    override fun onPrepare(animation: WindowInsetsAnimation) {
        if (animation.typeMask and WindowInsets.Type.ime() != 0) {
            tracker.onPrepare(animation)
        }
    }

    override fun onProgress(insets: WindowInsets, running: MutableList<WindowInsetsAnimation>): WindowInsets {
        val imeAnims = running.filter { it.typeMask and WindowInsets.Type.ime() != 0 }
        if (imeAnims.isNotEmpty()) {
            tracker.onProgress(insets.getInsets(WindowInsets.Type.ime()).bottom, imeAnims)
        }
        return insets
    }

    override fun onEnd(animation: WindowInsetsAnimation) {
        if (animation.typeMask and WindowInsets.Type.ime() != 0) {
            tracker.onEnd(animation)
        }
    }
}
