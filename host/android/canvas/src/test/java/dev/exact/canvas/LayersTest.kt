package dev.exact.canvas

import android.graphics.RenderNode
import java.nio.IntBuffer
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class LayersTest {
    private val matrix = intArrayOf(1, 1f.toRawBits(), 0, 0, 1f.toRawBits(), 0, 0)
    private val background = intArrayOf(2, 0xff0000ff.toInt(), 0, 0, 100f.toRawBits(), 100f.toRawBits()) + IntArray(8)
    private val glyphs = intArrayOf(9, 1, 16f.toRawBits(), 0xff0000ff.toInt(), 0, 1, 42, 0, 16f.toRawBits())
    /** An op 30 body: a matrix, pivot, base and dash word (-1), then the drawing. */
    private val layerWords = intArrayOf(
        1f.toRawBits(), 0, 0, 0, 1f.toRawBits(), 0, 0, 0,
        1f.toRawBits(), 0, 0, 0, 1f.toRawBits(), 0, 0, 1f.toRawBits(), -1,
    ) + background

    @Test fun colorTransitionsReachTheBackgroundAndTextInsideAPathClip() {
        // The issue's triangle, including the path's own matrix before the drawing's matrix.
        val triangle = intArrayOf(5, 0, 4, 0, 0, 0, 1, 100f.toRawBits(), 0, 1, 0, 100f.toRawBits(), 3)
        val prefix = matrix + triangle + matrix
        val words = prefix + background + glyphs + glyphs + intArrayOf(6)
        val visited = ArrayList<Int>()
        Structure().walkColorLayer(words) { visited.add(it) }
        assertEquals(listOf(0, matrix.size, matrix.size + triangle.size, prefix.size,
            prefix.size + background.size, prefix.size + background.size + glyphs.size, words.lastIndex), visited)
    }

    @Test fun colorTransitionsTraverseClipUnionsMasksAndImageTint() {
        val union = intArrayOf(45, 10, 2, 0, 2, 0, 0, 0, 3, 1, 1, 3)
        val mask = intArrayOf(46)
        val tint = intArrayOf(47, 0xff123456.toInt())
        for (op in listOf(union, mask, tint)) {
            val words = matrix + op + background + glyphs
            val visited = ArrayList<Int>()
            Structure().walkColorLayer(words) { visited.add(it) }
            assertEquals("op ${op[0]}", listOf(0, matrix.size, matrix.size + op.size,
                matrix.size + op.size + background.size), visited)
        }
    }

    @Test fun anUnknownOpStopsRecoloringAndRemainsVisibleToTheGlyphOnlyCheck() {
        val words = matrix + glyphs + intArrayOf(99) + background
        val visited = ArrayList<Int>()
        Structure().walkColorLayer(words) { visited.add(it) }
        assertEquals(listOf(0, matrix.size, matrix.size + glyphs.size), visited)
    }

    @Test fun linearHoldsTheSecondOutputBeforeDuplicateFirstInputs() {
        // linear(0 25%, 1 25%, 1), as Chrome and motion/src/easing.rs evaluate it.
        val stops = floatArrayOf(0.25f, 0f, 0.25f, 1f, 1f, 1f)
        assertEquals(1.0, Layers.piecewise(stops, 0.1), 1e-9)
    }

    @Test fun linearExtrapolatesBeforeAndAfterTwoStops() {
        // linear(0 25%, 1 75%).
        val stops = floatArrayOf(0.25f, 0f, 0.75f, 1f)
        assertEquals(-0.5, Layers.piecewise(stops, 0.0), 1e-9)
        assertEquals(1.5, Layers.piecewise(stops, 1.0), 1e-9)
    }

    @Test fun linearUsesTheLastOutputAtEachSharedInput() {
        val stops = floatArrayOf(
            0.25f, 0f, 0.25f, 1f, 0.25f, 2f,
            0.5f, 3f, 0.5f, 4f,
            0.75f, 5f, 0.75f, 6f,
        )
        assertEquals(2.0, Layers.piecewise(stops, 0.25), 1e-9)
        assertEquals(4.0, Layers.piecewise(stops, 0.5), 1e-9)
        assertEquals(6.0, Layers.piecewise(stops, 0.75), 1e-9)
        assertEquals(2.5, Layers.piecewise(stops, 0.375), 1e-9)
        assertEquals(4.5, Layers.piecewise(stops, 0.625), 1e-9)
        assertEquals(1.0, Layers.piecewise(stops, 0.0), 1e-9)
        assertEquals(6.0, Layers.piecewise(stops, 1.0), 1e-9)
    }

    @Test fun linearExtrapolatesUsingEachOuterSegment() {
        val stops = floatArrayOf(0.25f, 1f, 0.5f, 2f, 0.75f, 4f)
        assertEquals(0.0, Layers.piecewise(stops, 0.0), 1e-9)
        assertEquals(6.0, Layers.piecewise(stops, 1.0), 1e-9)
        assertEquals(1.5, Layers.piecewise(stops, 0.375), 1e-9)
        assertEquals(3.0, Layers.piecewise(stops, 0.625), 1e-9)
    }

    @Test fun linearWithAllInputsEqualHoldsTheSecondThenTheLastOutput() {
        val stops = floatArrayOf(0.5f, 1f, 0.5f, 2f, 0.5f, 3f)
        assertEquals(2.0, Layers.piecewise(stops, 0.0), 1e-9)
        assertEquals(3.0, Layers.piecewise(stops, 0.5), 1e-9)
        assertEquals(3.0, Layers.piecewise(stops, 1.0), 1e-9)
    }

    @Test fun linearWithNoStopsPreservesTheInput() {
        for (input in listOf(0.0, 0.25, 1.0)) {
            assertEquals(input, Layers.piecewise(floatArrayOf(), input), 1e-9)
        }
    }

    @Test fun linearWithOneStopHoldsItsOutput() {
        val stops = floatArrayOf(0.5f, 2f)
        for (input in listOf(0.0, 0.5, 1.0)) {
            assertEquals(2.0, Layers.piecewise(stops, input), 1e-9)
        }
    }

    @Test fun scaleTracksKeepBothAxesIncludingAFlipAndCollapse() {
        val layers = Layers({ _, _, _, _, _, _ -> })
        layers.set(7, IntBuffer.wrap(layerWords), 0, layerWords.size)
        fun track(code: Int, from: Float, to: Float) = intArrayOf(
            code, 0, 0, 0, 0, 1f.toRawBits(), 1f.toRawBits(), 0, 3, 0, 2,
            0, from.toRawBits(), 0, 1f.toRawBits(), to.toRawBits(), 0)
        val words = track(3, 1f, -1f) + track(17, 0.5f, 0f)
        layers.tracks(7, IntBuffer.wrap(words), 0, words.size)
        layers.sample(500_000_000L)
        assertEquals(0f, layers.node(7).scaleX, 0f)
        assertEquals(0.25f, layers.node(7).scaleY, 0f)
        layers.sample(1_000_000_000L)
        assertEquals(-1f, layers.node(7).scaleX, 0f)
        assertEquals(0f, layers.node(7).scaleY, 0f)
    }

    @Test fun aLayerThatLostItsDrawingIsRecordedAgainAsItIsDrawn() {
        var recorded = 0
        val layers = Layers({ node, _, _, _, _, _ -> recorded++; node.beginRecording(); node.endRecording() })
        val node = layers.node(7)
        layers.set(7, IntBuffer.wrap(layerWords), 0, layerWords.size)
        node.beginRecording(); node.endRecording()
        // Its drawing rows freed before another drew it: HWUI let the node go, and exact2 sends op 30 only on change.
        node.discardDisplayList()
        assertFalse(node.hasDisplayList())
        assertSame(node, layers.drawn(7))
        assertTrue(node.hasDisplayList())
        assertEquals(1, recorded)
        layers.drawn(7)
        assertEquals("a live node is not recorded again", 1, recorded)
    }

    @Test fun aLayerLostInsideAnothersRefillIsRecordedAfterIt() {
        // The outer's re-recording draws the inner (op 29): the inner's refill waits, not nested into the same replay.
        val order = ArrayList<Int>()
        lateinit var layers: Layers
        var inner: RenderNode? = null
        layers = Layers({ node, _, _, _, _, _ ->
            val id = if (node === inner) 2 else 1
            order.add(id)
            node.beginRecording(); node.endRecording()
            if (id == 1) { assertSame(inner, layers.drawn(2)); assertFalse(inner!!.hasDisplayList()) }
        })
        val outer = layers.node(1); inner = layers.node(2)
        layers.set(1, IntBuffer.wrap(layerWords), 0, layerWords.size)
        layers.set(2, IntBuffer.wrap(layerWords), 0, layerWords.size)
        outer.beginRecording(); outer.endRecording()
        inner!!.beginRecording(); inner!!.endRecording()
        outer.discardDisplayList(); inner!!.discardDisplayList()
        assertSame(outer, layers.drawn(1))
        assertEquals(listOf(1, 2), order)
        assertTrue(inner!!.hasDisplayList())
    }

    @Test fun aLayerLostInsideADashPhasesRecordingIsRecordedAfterIt() {
        // A dash phase records the outer again through the same Player a refill uses: the inner waits for it too.
        val order = ArrayList<Int>()
        lateinit var layers: Layers
        lateinit var inner: RenderNode
        layers = Layers({ node, _, _, _, _, _ ->
            val id = if (node === inner) 2 else 1
            order.add(id)
            node.beginRecording(); node.endRecording()
            if (id == 1) assertFalse(layers.drawn(2)!!.hasDisplayList())
        })
        val outer = layers.node(1); inner = layers.node(2)
        // Path units per dash offset unit (word 14), and the word its phase is written to (word 16).
        val dashed = layerWords.copyOf().also { it[14] = 1f.toRawBits(); it[16] = 2 }
        layers.set(1, IntBuffer.wrap(dashed), 0, dashed.size)
        layers.set(2, IntBuffer.wrap(layerWords), 0, layerWords.size)
        outer.beginRecording(); outer.endRecording()
        inner.beginRecording(); inner.endRecording()
        inner.discardDisplayList()
        // The dash offset from 0 to 10 over a second, both fills.
        val track = intArrayOf(6, 0, 0, 0, 0, 1f.toRawBits(), 1f.toRawBits(), 0, 3, 0, 2, 0, 0, 0, 1f.toRawBits(), 10f.toRawBits(), 0)
        layers.tracks(1, IntBuffer.wrap(track), 0, track.size)
        layers.clock(0, 0)
        layers.sample(500_000_000L)
        assertEquals(listOf(1, 2), order)
        assertTrue(inner.hasDisplayList())
    }

    @Test fun anUnsetOrFreedLayerRefillsNothing() {
        var recorded = 0
        val layers = Layers({ node, _, _, _, _, _ -> recorded++; node.beginRecording(); node.endRecording() })
        val unset = layers.node(3)   // an op 29 before its op 30 in one stream: nothing kept to record again
        assertSame(unset, layers.drawn(3))
        assertFalse(unset.hasDisplayList())
        assertEquals(0, recorded)
        layers.set(4, IntBuffer.wrap(layerWords), 0, layerWords.size)
        layers.free(4); layers.flush { }
        assertNull(layers.drawn(4))
        assertEquals(0, recorded)
    }

    @Test fun loweredColorTracksApplyWholeTrackEasing() {
        val seenBg = ArrayList<Int>()
        val layers = Layers({ _, words, _, _, _, _ -> seenBg.add(words[1]) })
        // Dash word -2 marks a colour-transition layer; background op 2's colour is word 1 of its drawing.
        val colorLayer = layerWords.copyOf().also { it[16] = -2 }
        layers.set(7, IntBuffer.wrap(colorLayer), 0, colorLayer.size)
        layers.clock(0, 0)

        // Encode colour channel tracks matching host/painted/src/lower.rs:color_tracks:
        // 9 evenly spaced samples (0..8) with linear per-segment easing (kind=1, 0,0,1,1) and the
        // transition's curve on the track itself.
        fun colorTrack(prop: Int, from: Float, to: Float, trackEasing: IntArray, startSec: Float = 0f): IntArray {
            val out = ArrayList<Int>()
            out.addAll(listOf(prop, startSec.toRawBits(), 0, 0, 0, 1f.toRawBits(), 1f.toRawBits(), 0, 2))
            for (w in trackEasing) out.add(w)
            out.add(9)
            for (i in 0..8) {
                val u = i / 8f
                out.add(u.toRawBits())
                out.add(Math.round(from + (to - from) * u).toFloat().toRawBits())
                out.addAll(listOf(1, 0f.toRawBits(), 0f.toRawBits(), 1f.toRawBits(), 1f.toRawBits()))
            }
            return out.toIntArray()
        }

        val steps2End = intArrayOf(2, 2, 1)
        val stepsWords =
            colorTrack(13, 220f, 5f, steps2End) +
            colorTrack(14, 38f, 150f, steps2End) +
            colorTrack(15, 38f, 105f, steps2End) +
            colorTrack(16, 255f, 255f, steps2End)
        layers.tracks(7, IntBuffer.wrap(stepsWords), 0, stepsWords.size)

        // At t = 250ms, steps(2, end) holds the initial colour (r=220, g=38, b=38).
        layers.sample(250_000_000L)
        assertEquals(0xffdc2626.toInt(), seenBg.last())

        // At t = 500ms, steps(2, end) jumps to 0.5 (midpoint r=113), and holds it at t = 750ms.
        layers.sample(500_000_000L)
        assertEquals(113, (seenBg.last() ushr 16) and 0xff)
        layers.sample(750_000_000L)
        assertEquals(113, (seenBg.last() ushr 16) and 0xff)

        // Steep ease-in cubic-bezier(0.95, 0.05, 0.795, 0.035): at t = 400ms progress is ~0.025, not 0.40.
        val steepEaseIn = intArrayOf(1, 0.95f.toRawBits(), 0.05f.toRawBits(), 0.795f.toRawBits(), 0.035f.toRawBits())
        val bezierWords =
            colorTrack(13, 0f, 255f, steepEaseIn) +
            colorTrack(14, 0f, 0f, steepEaseIn) +
            colorTrack(15, 0f, 0f, steepEaseIn) +
            colorTrack(16, 255f, 255f, steepEaseIn)
        layers.tracks(7, IntBuffer.wrap(bezierWords), 0, bezierWords.size)
        layers.sample(400_000_000L)
        val bezierRed = (seenBg.last() ushr 16) and 0xff
        assertTrue("expected steep ease-in red < 20 at t=0.4s, got $bezierRed", bezierRed < 20)

        // Overshooting easing (cubic-bezier or underdamped spring) extrapolates beyond 1.0 instead of clamping.
        val overshoot = intArrayOf(1, 0.34f.toRawBits(), 1.56f.toRawBits(), 0.64f.toRawBits(), 1f.toRawBits())
        val overshootWords =
            colorTrack(13, 50f, 150f, overshoot) +
            colorTrack(14, 50f, 50f, overshoot) +
            colorTrack(15, 50f, 50f, overshoot) +
            colorTrack(16, 255f, 255f, overshoot)
        layers.tracks(7, IntBuffer.wrap(overshootWords), 0, overshootWords.size)
        layers.sample(500_000_000L)
        val overshootRed = (seenBg.last() ushr 16) and 0xff
        assertTrue("expected overshoot red > 150 at t=0.5s, got $overshootRed", overshootRed > 150)

        // Delayed steps(2, jump-start) respects the CSS Easing before flag during delay (holds from at t = 250ms).
        val steps2Start = intArrayOf(2, 2, 0)
        val delayedWords =
            colorTrack(13, 0f, 255f, steps2Start, startSec = 0.5f) +
            colorTrack(14, 0f, 0f, steps2Start, startSec = 0.5f) +
            colorTrack(15, 0f, 0f, steps2Start, startSec = 0.5f) +
            colorTrack(16, 255f, 255f, steps2Start, startSec = 0.5f)
        layers.tracks(7, IntBuffer.wrap(delayedWords), 0, delayedWords.size)
        layers.sample(250_000_000L)
        assertEquals(0, (seenBg.last() ushr 16) and 0xff)
        layers.sample(500_000_000L)
        assertEquals(128, (seenBg.last() ushr 16) and 0xff)

        // Text colour tracks (props 9..12) also apply whole-track easing.
        val seenText = ArrayList<Int>()
        val textLayers = Layers({ _, words, _, _, _, _ -> seenText.add(words[3]) })
        val textLayerHeader = layerWords.copyOfRange(0, Layers.HEADER_WORDS).also { it[16] = -2 }
        val textDrawing = intArrayOf(9, 0, 14f.toRawBits(), 0xff000000.toInt(), 0, 0)
        val textLayer = textLayerHeader + textDrawing
        textLayers.set(8, IntBuffer.wrap(textLayer), 0, textLayer.size)
        textLayers.clock(0, 0)
        val textSteps =
            colorTrack(9, 200f, 20f, steps2End) +
            colorTrack(10, 0f, 0f, steps2End) +
            colorTrack(11, 0f, 0f, steps2End) +
            colorTrack(12, 255f, 255f, steps2End)
        textLayers.tracks(8, IntBuffer.wrap(textSteps), 0, textSteps.size)
        textLayers.sample(250_000_000L)
        assertEquals(200, (seenText.last() ushr 16) and 0xff)
        textLayers.sample(750_000_000L)
        assertEquals(110, (seenText.last() ushr 16) and 0xff)

        // Non-colour multi-keyframe tracks keep per-interval easing (3 stops with steps(2, end) on the track).
        val opacityLayers = Layers({ _, _, _, _, _, _ -> })
        opacityLayers.set(9, IntBuffer.wrap(layerWords), 0, layerWords.size)
        opacityLayers.clock(0, 0)
        val opacityTrack = intArrayOf(
            0, 0, 0, 0, 0, 1f.toRawBits(), 1f.toRawBits(), 0, 1,
            2, 2, 1, // steps(2, end) applied per keyframe interval
            3,
            0f.toRawBits(), 0f.toRawBits(), 0,
            0.5f.toRawBits(), 0.5f.toRawBits(), 0,
            1f.toRawBits(), 1f.toRawBits(), 0,
        )
        opacityLayers.tracks(9, IntBuffer.wrap(opacityTrack), 0, opacityTrack.size)
        // At t = 250ms, local progress in [0, 0.5] is 0.5 -> steps(2, end) = 0.5 -> opacity 0.25 (whole-track would give 0).
        opacityLayers.sample(250_000_000L)
        assertEquals(0.25f, opacityLayers.node(9).alpha, 1e-3f)
    }
}
