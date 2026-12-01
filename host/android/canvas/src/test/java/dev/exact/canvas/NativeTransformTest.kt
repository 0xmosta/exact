package dev.exact.canvas

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.RectF
import android.graphics.RenderNode
import java.nio.IntBuffer
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * Op 28 draws a hosted view's node, laid out in device pixels, under the stream's matrix, which maps CSS pixels to
 * device pixels and so includes the density. [PaintedOrigins], which touch and accessibility read, must compose the
 * matrix the node is drawn under.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class NativeTransformTest {
    private fun f(v: Float) = v.toRawBits()
    private fun op1(sx: Float, ky: Float, kx: Float, sy: Float, tx: Float, ty: Float) =
        intArrayOf(1, f(sx), f(ky), f(kx), f(sy), f(tx), f(ty))
    private fun op1(m: Matrix): IntArray {
        val v = FloatArray(9); m.getValues(v)
        return op1(v[Matrix.MSCALE_X], v[Matrix.MSKEW_Y], v[Matrix.MSKEW_X], v[Matrix.MSCALE_Y], v[Matrix.MTRANS_X], v[Matrix.MTRANS_Y])
    }
    private fun op28(id: Int, x: Float, y: Float, w: Float, h: Float) =
        intArrayOf(28, id, 0, f(x), f(y), f(w), f(h)) + IntArray(8) + intArrayOf(0)

    private fun replayNative(ops: IntArray, node: RenderNode, density: Float, origins: PaintedOrigins? = null): Matrix {
        val player = Player(emptyMap()).apply {
            width = 600; height = 600
            this.density = { density }
            native = { id -> if (id == 7) node else null }
            this.origins = origins
        }
        val drawn = Matrix()
        var drew = false
        val canvas = object : Canvas(Bitmap.createBitmap(600, 600, Bitmap.Config.ARGB_8888)) {
            @Suppress("DEPRECATION")
            override fun drawRenderNode(renderNode: RenderNode) {
                getMatrix(drawn)
                drew = true
            }
        }
        player.replay(canvas, IntBuffer.wrap(ops), 0, ops.size)
        assertTrue("op 28 must draw the native RenderNode", drew)
        return drawn
    }

    @Test fun untransformedAtRealDensityUsesPixelSnappedTranslation() {
        val density = 2.75f
        val node = RenderNode("native").apply { setPosition(0, 0, 110, 110) } // 40 CSS px * 2.75
        val origins = PaintedOrigins().apply { hasHostedViews = true }
        // Stream matrix = device scale(2.75) + translate(10.4, 20.6).
        // rect (20, 40) -> device (20 * 2.75 + 10.4 = 65.4 -> 65, 40 * 2.75 + 20.6 = 130.6 -> 131).
        val ops = op1(density, 0f, 0f, density, 10.4f, 20.6f) + op28(7, 20f, 40f, 40f, 40f)
        val drawn = replayNative(ops, node, density, origins)

        val v = FloatArray(9); drawn.getValues(v)
        assertEquals("must not double-scale by density", 1f, v[Matrix.MSCALE_X], 1e-4f)
        assertEquals("must not double-scale by density", 1f, v[Matrix.MSCALE_Y], 1e-4f)
        assertEquals(65f, v[Matrix.MTRANS_X], 1e-4f)
        assertEquals(131f, v[Matrix.MTRANS_Y], 1e-4f)

        val fromOrigins = Matrix()
        val visible = RectF(0f, 0f, 110f, 110f)
        assertTrue(origins.transform(node, fromOrigins))
        assertTrue(origins.transform(node, fromOrigins, visible))
        val ov = FloatArray(9); fromOrigins.getValues(ov)
        assertEquals(1f, ov[Matrix.MSCALE_X], 1e-4f)
        assertEquals(1f, ov[Matrix.MSCALE_Y], 1e-4f)
        assertEquals(65f, ov[Matrix.MTRANS_X], 1e-4f)
        assertEquals(131f, ov[Matrix.MTRANS_Y], 1e-4f)
        assertEquals(110f, visible.width(), 1f)
        assertEquals(110f, visible.height(), 1f)
    }

    @Test fun cssScaleAtRealDensityScalesRelativeToDeviceDensity() {
        val density = 2.75f
        val node = RenderNode("native").apply { setPosition(0, 0, 110, 110) } // 40 CSS px * 2.75
        val origins = PaintedOrigins().apply { hasHostedViews = true }
        // CSS scale(0.5) under density 2.75 -> stream scale 1.375, plus translate (10, 20).
        // rect (20, 40, 40, 40) CSS -> device (37.5, 75.0) .. (92.5, 130.0) (55x55 device px = 0.5 * 110).
        val ops = op1(density * 0.5f, 0f, 0f, density * 0.5f, 10f, 20f) + op28(7, 20f, 40f, 40f, 40f)
        val drawn = replayNative(ops, node, density, origins)

        val pt = floatArrayOf(0f, 0f, 110f, 110f)
        drawn.mapPoints(pt)
        assertEquals(37.5f, pt[0], 1e-3f)
        assertEquals(75.0f, pt[1], 1e-3f)
        assertEquals(92.5f, pt[2], 1e-3f)
        assertEquals(130.0f, pt[3], 1e-3f)

        val fromOrigins = Matrix()
        val visible = RectF(0f, 0f, 110f, 110f)
        assertTrue("scaled native view must remain hittable in PaintedOrigins", origins.transform(node, fromOrigins))
        assertTrue(origins.transform(node, fromOrigins, visible))
        val opt = floatArrayOf(0f, 0f, 110f, 110f)
        fromOrigins.mapPoints(opt)
        assertEquals(37.5f, opt[0], 1e-3f)
        assertEquals(75.0f, opt[1], 1e-3f)
        assertEquals(92.5f, opt[2], 1e-3f)
        assertEquals(130.0f, opt[3], 1e-3f)
        assertEquals(55f, visible.width(), 1f)
        assertEquals(55f, visible.height(), 1f)

        // Touch inverse maps device center (65, 102.5) back to node-local center (55, 55).
        val inv = Matrix()
        assertTrue(fromOrigins.invert(inv))
        val tap = floatArrayOf(65f, 102.5f)
        inv.mapPoints(tap)
        assertEquals(55f, tap[0], 1e-2f)
        assertEquals(55f, tap[1], 1e-2f)
    }

    @Test fun cssRotateAtRealDensityPreservesRotationAndOrigins() {
        val density = 2.75f
        val node = RenderNode("native").apply { setPosition(0, 0, 110, 110) } // 40 CSS px * 2.75
        val origins = PaintedOrigins().apply { hasHostedViews = true }
        // CSS rotate(90deg) around box center (40, 60) CSS px, scaled by device density 2.75.
        val streamMatrix = Matrix().apply {
            setRotate(90f, 40f, 60f)
            postScale(density, density)
        }
        val ops = op1(streamMatrix) + op28(7, 20f, 40f, 40f, 40f)
        val drawn = replayNative(ops, node, density, origins)

        // Node (0,0) -> top-right (60*2.75=165, 40*2.75=110); (110,0) -> bottom-right (165, 220); center (55,55) -> (110, 165).
        val pt = floatArrayOf(0f, 0f, 110f, 0f, 55f, 55f)
        drawn.mapPoints(pt)
        assertEquals(165f, pt[0], 1e-2f)
        assertEquals(110f, pt[1], 1e-2f)
        assertEquals(165f, pt[2], 1e-2f)
        assertEquals(220f, pt[3], 1e-2f)
        assertEquals(110f, pt[4], 1e-2f)
        assertEquals(165f, pt[5], 1e-2f)

        val fromOrigins = Matrix()
        assertTrue(origins.transform(node, fromOrigins))
        val opt = floatArrayOf(0f, 0f, 110f, 0f, 55f, 55f)
        fromOrigins.mapPoints(opt)
        assertEquals(165f, opt[0], 1e-2f)
        assertEquals(110f, opt[1], 1e-2f)
        assertEquals(165f, opt[2], 1e-2f)
        assertEquals(220f, opt[3], 1e-2f)
        assertEquals(110f, opt[4], 1e-2f)
        assertEquals(165f, opt[5], 1e-2f)
    }

    // A node at another size than its box (a view not yet laid out again, or pooled at its last borrower's size) is
    // drawn at its own size and clipped, not stretched to the box.
    @Test fun aNodeSizedUnlikeItsBoxKeepsItsOwnSize() {
        val density = 2.75f
        val node = RenderNode("native").apply { setPosition(0, 0, 220, 55) }
        val plain = replayNative(op1(density, 0f, 0f, density, 0f, 0f) + op28(7, 20f, 40f, 40f, 40f), node, density)
        val p = floatArrayOf(0f, 0f, 220f, 55f)
        plain.mapPoints(p)
        assertArrayEquals(floatArrayOf(55f, 110f, 275f, 165f), p, 1e-3f)

        // Under a CSS scale(0.5) it is half its own size.
        val scaled = replayNative(op1(density * 0.5f, 0f, 0f, density * 0.5f, 0f, 0f) + op28(7, 20f, 40f, 40f, 40f), node, density)
        val q = floatArrayOf(0f, 0f, 220f, 55f)
        scaled.mapPoints(q)
        assertArrayEquals(floatArrayOf(27.5f, 55f, 137.5f, 82.5f), q, 1e-3f)
    }
}
