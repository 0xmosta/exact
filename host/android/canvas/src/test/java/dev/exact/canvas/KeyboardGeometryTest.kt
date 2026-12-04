package dev.exact.canvas

import android.graphics.Insets
import android.view.WindowInsets
import android.view.WindowInsetsAnimation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** LLP 1039 D11: Android API 31+ lazy callback tracking, late-install silent seed,
 * animation replacement, unanimated inset changes, detach/reattach and controlled drag. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE)
class KeyboardGeometryTest {
    private data class Motion(val windowToken: Long, val generation: Long, val lateInstallUnknown: Boolean)
    private data class Sample(val windowToken: Long, val generation: Long, val imeBottomPx: Int, val seedSilent: Boolean)

    private fun imeInsets(bottom: Int): WindowInsets =
        WindowInsets.Builder().setInsets(WindowInsets.Type.ime(), Insets.of(0, 0, 0, bottom)).build()

    @Test fun startOfSessionShowAnnouncesFromZero() {
        val motions = mutableListOf<Motion>()
        val samples = mutableListOf<Sample>()
        val depths = mutableListOf<Int>()
        var currentIme = 0
        val tracker = KeyboardGeometryTracker(
            onMotion = { w, g, u -> motions += Motion(w, g, u) },
            onRestingSample = { w, g, px, s -> samples += Sample(w, g, px, s) },
            onProgressDepth = { depths += it },
            readCurrentImeBottomPx = { currentIme },
        )
        val cb = KeyboardGeometryCallback(tracker)
        tracker.onWindowAttached()
        assertTrue(tracker.setInstalled(want = true, lateInstall = false))
        assertTrue(samples.isEmpty())

        val show = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        val bars = WindowInsetsAnimation(WindowInsets.Type.systemBars(), null, 250)
        cb.onPrepare(show)
        assertTrue(tracker.isMoving)
        cb.onProgress(imeInsets(400), mutableListOf(show))
        // Non-IME animations do not disturb tracking.
        cb.onPrepare(bars)
        cb.onEnd(bars)
        assertTrue(samples.isEmpty())

        currentIme = 800
        cb.onEnd(show)
        assertFalse(tracker.isMoving)
        assertEquals(1, samples.size)
        assertEquals(800, samples[0].imeBottomPx)
        assertFalse(samples[0].seedSilent)
        assertEquals(listOf(400, -1), depths)
    }

    @Test fun lateInstallDuringHideReversedByShowSeedsSilentlyThenNextChangeAnnounces() {
        val motions = mutableListOf<Motion>()
        val samples = mutableListOf<Sample>()
        var currentIme = 0
        val tracker = KeyboardGeometryTracker(
            onMotion = { w, g, u -> motions += Motion(w, g, u) },
            onRestingSample = { w, g, px, s -> samples += Sample(w, g, px, s) },
            onProgressDepth = {},
            readCurrentImeBottomPx = { currentIme },
        )
        val cb = KeyboardGeometryCallback(tracker)
        tracker.onWindowAttached()

        // Hide target (0) already dispatched; callback installed late while hide may still run.
        assertTrue(tracker.setInstalled(want = true, lateInstall = true))
        assertTrue(tracker.lateInstallPending)
        assertEquals(1, motions.size)
        assertTrue(motions[0].lateInstallUnknown)

        // Silence or raw inset dispatch while late-install is pending does not settle it.
        tracker.onWindowInsetsApplied(0)
        assertTrue(samples.isEmpty())
        assertTrue(tracker.lateInstallPending)

        // Show reverses the hide; inset at onPrepare (0) is NOT taken as resting.
        val show = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        cb.onPrepare(show)
        assertTrue(samples.isEmpty())
        cb.onProgress(imeInsets(350), mutableListOf(show))
        currentIme = 750
        cb.onEnd(show)

        // First resting sample after late install seeds silently (no event).
        assertEquals(1, samples.size)
        assertEquals(750, samples[0].imeBottomPx)
        assertTrue(samples[0].seedSilent)
        assertFalse(tracker.lateInstallPending)

        // Subsequent hide announces normally (seedSilent = false).
        val hide = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        cb.onPrepare(hide)
        currentIme = 0
        cb.onEnd(hide)
        assertEquals(2, samples.size)
        assertEquals(0, samples[1].imeBottomPx)
        assertFalse(samples[1].seedSilent)
    }

    @Test fun midwayProgressTracksAnimationAndReplacementKeepsWindowMoving() {
        val samples = mutableListOf<Sample>()
        var currentIme = 600
        val tracker = KeyboardGeometryTracker(
            onMotion = { _, _, _ -> },
            onRestingSample = { w, g, px, s -> samples += Sample(w, g, px, s) },
            onProgressDepth = {},
            readCurrentImeBottomPx = { currentIme },
        )
        val cb = KeyboardGeometryCallback(tracker)
        tracker.onWindowAttached()
        tracker.setInstalled(want = true, lateInstall = false)

        // Animation joined midway via onProgress without onPrepare.
        val first = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        cb.onProgress(imeInsets(300), mutableListOf(first))
        assertTrue(tracker.isMoving)

        // Replacement starts before first ends: ending first leaves window moving.
        val replacement = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        cb.onPrepare(replacement)
        cb.onEnd(first)
        assertTrue(tracker.isMoving)
        assertTrue(samples.isEmpty())

        currentIme = 0
        cb.onEnd(replacement)
        assertFalse(tracker.isMoving)
        assertEquals(1, samples.size)
        assertEquals(0, samples[0].imeBottomPx)
    }

    @Test fun unanimatedInsetChangeIsRestingAtOnceAndDetachDiscardsWithoutSampling() {
        val samples = mutableListOf<Sample>()
        var currentIme = 0
        val tracker = KeyboardGeometryTracker(
            onMotion = { _, _, _ -> },
            onRestingSample = { w, g, px, s -> samples += Sample(w, g, px, s) },
            onProgressDepth = {},
            readCurrentImeBottomPx = { currentIme },
        )
        val cb = KeyboardGeometryCallback(tracker)
        tracker.onWindowAttached()
        tracker.setInstalled(want = true, lateInstall = false)

        // Unanimated IME inset change (e.g. hardware shortcut bar) rests immediately.
        currentIme = 120
        tracker.onWindowInsetsApplied(120)
        assertEquals(1, samples.size)
        assertEquals(120, samples[0].imeBottomPx)
        assertFalse(samples[0].seedSilent)

        // Detach during an active animation discards tracked animations WITHOUT sampling.
        val anim = WindowInsetsAnimation(WindowInsets.Type.ime(), null, 250)
        cb.onPrepare(anim)
        assertTrue(tracker.isMoving)
        val tokenBefore = tracker.windowToken
        tracker.onWindowDetached()
        assertFalse(tracker.isMoving)
        assertEquals(1, samples.size)

        // Reactivation bumps window token and samples the current inset again.
        currentIme = 0
        tracker.onWindowAttached()
        assertEquals(tokenBefore + 1, tracker.windowToken)
        assertEquals(2, samples.size)
        assertEquals(0, samples[1].imeBottomPx)
    }

    @Test fun controlledDragHoldsRestingUntilFinished() {
        val samples = mutableListOf<Sample>()
        var currentIme = 700
        val tracker = KeyboardGeometryTracker(
            onMotion = { _, _, _ -> },
            onRestingSample = { w, g, px, s -> samples += Sample(w, g, px, s) },
            onProgressDepth = {},
            readCurrentImeBottomPx = { currentIme },
        )
        tracker.onWindowAttached()
        tracker.setInstalled(want = true, lateInstall = false)

        tracker.onControlledDragStart()
        assertTrue(tracker.isMoving)
        currentIme = 0
        tracker.onWindowInsetsApplied(0)
        assertTrue("controlled drag holds resting until finished", samples.isEmpty())

        tracker.onControlledDragEnd()
        assertFalse(tracker.isMoving)
        assertEquals(1, samples.size)
        assertEquals(0, samples[0].imeBottomPx)
    }
}
