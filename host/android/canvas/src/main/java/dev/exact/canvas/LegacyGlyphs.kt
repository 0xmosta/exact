package dev.exact.canvas

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.fonts.Font
import java.lang.ref.ReferenceQueue
import java.lang.ref.WeakReference
import java.nio.ByteBuffer

/**
 * Glyph runs on Android 10 and 11, which have no `Canvas.drawGlyphs` (API 31) and no other public way to draw a glyph
 * by its id. Each glyph's outline is read once by exact2's Rust from the font file the [Font] maps
 * (`host/painted/src/canvas/legacy.rs`), keeping the most recently drawn [OUTLINES] per face while its reader holds
 * the face; a colour glyph (an emoji's bitmap) is drawn as its image. An unblurred run under an axis-aligned positive
 * scale draws each outline from a cached immutable `ALPHA_8` mask in recording pixels, tinted by the run's paint,
 * which HWUI keeps as a texture instead of rasterizing a new [Path] every frame. As Skia places glyphs without
 * subpixel positioning (this paint does not ask for it), each mask's origin snaps to a whole pixel and translucent
 * glyphs blend one at a time; a drawing enlarged after it is recorded (a posed route's rows) shows the mask
 * magnified. Other runs, and glyphs larger than [MAX_RASTER_PX], fill one [Path] with the run's paint. Entered only
 * below API 31.
 */
internal object LegacyGlyphs {
    /** A glyph in ems from the pen, y down: its outline, or a colour image over [box]. */
    private class Glyph(val path: Path?, val image: Bitmap?, val box: RectF?)
    private val none = Glyph(null, null, null)

    /** Each face's outlines, by the face's identity: a [Font]'s own hash reads its whole buffer. A reader makes a
     * [Font] per face it is told, again for each reader, so a face is held weakly and its outlines go when the readers
     * and the rows recorded with it let it go. */
    private val faces = WeakIdentityMap<Font, Recent<Int, Glyph>>()

    /** A face's glyph, by the face's identity, which it does not keep alive: an image of a face let go is found by
     * nothing and leaves with the oldest. */
    private class Key(font: Font, val id: Int) {
        private val font = WeakReference(font)
        private val hash = 31 * System.identityHashCode(font) + id
        override fun equals(other: Any?) =
            other === this || other is Key && other.id == id && font.get().let { it != null && it === other.font.get() }
        override fun hashCode() = hash
    }

    /** Cached immutable `ALPHA_8` glyph mask and its offset from the glyph pen in recording pixels. */
    internal class Raster(val bmp: Bitmap?, val dx: Float, val dy: Float)
    private class RasterKey(
        font: Font,
        val id: Int,
        val pxWBits: Int,
        val pxHBits: Int,
        val skewBits: Int,
    ) {
        private val font = WeakReference(font)
        private val hash = (((31 * System.identityHashCode(font) + id) * 31 + pxWBits) * 31 + pxHBits) * 31 + skewBits
        override fun equals(other: Any?) =
            other === this || other is RasterKey && other.id == id && other.pxWBits == pxWBits &&
                other.pxHBits == pxHBits && other.skewBits == skewBits &&
                font.get().let { it != null && it === other.font.get() }
        override fun hashCode() = hash
    }

    /** Colour images, the most recently drawn [IMAGES] (each is its strike's size, about 70 KB for an emoji):
     * a picker of emoji would otherwise keep them all. A row recorded with one keeps its bitmap while it is kept. */
    private val images = Recent<Key, Glyph>(IMAGES)
    private const val IMAGES = 128
    /** Outlines kept per face: text that runs through more distinct glyphs, as browsing does, reads the oldest again. */
    private const val OUTLINES = 2048
    /** Immutable `ALPHA_8` glyph masks kept across all faces (a colour-independent mask per font, glyph, pixel size
     * and skew). Oversized glyphs above [MAX_RASTER_PX] fall back to [Path]. */
    private val rasters = Recent<RasterKey, Raster>(RASTERS)
    private const val RASTERS = 512
    private const val MAX_RASTER_PX = 128
    private val identity = Matrix()

    internal fun rasterCountForTest(): Int = synchronized(rasters) { rasters.size }
    internal var rastersMadeForTest = 0
    internal fun clearRastersForTest() = synchronized(rasters) { rasters.clear(); rastersMadeForTest = 0 }
    internal fun anyMutableRasterForTest(): Boolean = synchronized(rasters) { rasters.values.any { it.bmp?.isMutable == true } }

    private fun known(font: Font, glyphs: Recent<Int, Glyph>, id: Int): Glyph {
        synchronized(glyphs) { glyphs[id] }?.let { return it }
        val key = Key(font, id)
        synchronized(images) { images[key] }?.let { return it }
        val made = make(font, id)
        if (made.image != null) synchronized(images) { images[key] = made } else synchronized(glyphs) { glyphs[id] = made }
        return made
    }

    private fun rasterize(font: Font, id: Int, outline: Path, size: Float, sx: Float, sy: Float, skew: Float): Raster? {
        // -0f and 0f share a key
        val normSkew = if (skew == 0f) 0f else skew
        // The em to recording pixels is [size·sx, skew·size·sx; 0, size·sy], so these three name it.
        val key = RasterKey(font, id, (size * sx).toRawBits(), (size * sy).toRawBits(), normSkew.toRawBits())
        synchronized(rasters) { rasters[key] }?.let { return it }
        // As the path is drawn: the paint's skew before the canvas's scale.
        val m = Matrix()
        m.setScale(size, size)
        if (normSkew != 0f) m.postSkew(normSkew, 0f)
        m.postScale(sx, sy)
        val scaled = Path()
        outline.transform(m, scaled)
        val bounds = RectF()
        scaled.computeBounds(bounds, true)
        if (bounds.isEmpty || !bounds.left.isFinite() || !bounds.top.isFinite() ||
            !bounds.right.isFinite() || !bounds.bottom.isFinite()
        ) {
            val empty = Raster(null, 0f, 0f)
            synchronized(rasters) { rasters[key] = empty }
            return empty
        }
        val l = Math.floor(bounds.left.toDouble()).toInt() - 1
        val t = Math.floor(bounds.top.toDouble()).toInt() - 1
        val w = Math.ceil(bounds.right.toDouble()).toInt() + 1 - l
        val h = Math.ceil(bounds.bottom.toDouble()).toInt() + 1 - t
        if (w > MAX_RASTER_PX || h > MAX_RASTER_PX) return null
        val mutable = Bitmap.createBitmap(w, h, Bitmap.Config.ALPHA_8)
        val cv = Canvas(mutable)
        cv.translate(-l.toFloat(), -t.toFloat())
        val p = Paint(Paint.ANTI_ALIAS_FLAG)
        p.style = Paint.Style.FILL
        p.color = 0xFF000000.toInt()
        cv.drawPath(scaled, p)
        // Store an immutable copy so Android 10–11 HWUI caches the mask in the GPU resource cache instead of
        // tracking it as a mutable bitmap to re-upload every frame.
        val bmp = mutable.copy(Bitmap.Config.ALPHA_8, false)
        mutable.recycle()
        bmp ?: return null
        // A software canvas would otherwise scale a mask whose density differs from its own.
        bmp.density = Bitmap.DENSITY_NONE
        val entry = Raster(bmp, l.toFloat(), t.toFloat())
        synchronized(rasters) { rasters[key] = entry; rastersMadeForTest++ }
        return entry
    }

    fun draw(
        c: Canvas,
        ids: IntArray,
        positions: FloatArray,
        count: Int,
        font: Font,
        paint: Paint,
        matrix: Matrix,
    ) {
        val glyphs = synchronized(faces) { faces.getOrPut(font) { Recent(OUTLINES) } }
        val size = paint.textSize; val skew = paint.textSkewX
        var sx = 0f; var sy = 0f; var tx = 0f; var ty = 0f
        var eligible = false
        if (paint.maskFilter == null && size.isFinite() && size > 0f && skew.isFinite()) {
            val v = FloatArray(9)
            matrix.getValues(v)
            sx = v[0]; sy = v[4]; tx = v[2]; ty = v[5]
            eligible = v[1] == 0f && v[3] == 0f && v[6] == 0f && v[7] == 0f && v[8] == 1f &&
                sx.isFinite() && sy.isFinite() && tx.isFinite() && ty.isFinite() &&
                sx > 0f && sy > 0f && size * sx <= MAX_RASTER_PX && size * sy <= MAX_RASTER_PX
        }
        var maskPaint: Paint? = null
        var inDevice = false
        var run: Path? = null
        var m: Matrix? = null
        for (g in 0 until count) {
            val glyph = known(font, glyphs, ids[g])
            val x = positions[2 * g]; val y = positions[2 * g + 1]
            if (glyph.path != null) {
                val r = if (eligible && x.isFinite() && y.isFinite()) {
                    rasterize(font, ids[g], glyph.path, size, sx, sy, skew)
                } else null
                if (r != null) {
                    if (r.bmp != null) {
                        if (!inDevice) {
                            c.save()
                            c.setMatrix(identity)
                            inDevice = true
                        }
                        val mp = maskPaint ?: Paint(paint).apply { isFilterBitmap = true }.also { maskPaint = it }
                        c.drawBitmap(
                            r.bmp,
                            Math.round(sx * x + tx + r.dx).toFloat(),
                            Math.round(sy * y + ty + r.dy).toFloat(),
                            mp,
                        )
                    }
                } else {
                    // As Skia sets a glyph: the em scaled to the size, skewed by the paint's synthetic italic, at the pen.
                    val gm = m ?: Matrix().also { m = it }
                    val gp = run ?: Path().also { run = it }
                    gm.setScale(size, size); gm.postSkew(skew, 0f); gm.postTranslate(x, y)
                    gp.addPath(glyph.path, gm)
                }
            } else if (glyph.image != null) {
                if (inDevice) { c.restore(); inDevice = false }
                c.save(); c.translate(x, y); c.scale(size, size)
                c.drawBitmap(glyph.image, null, glyph.box!!, Paint(Paint.FILTER_BITMAP_FLAG).also { it.alpha = paint.alpha })
                c.restore()
            }
        }
        if (inDevice) c.restore()
        if (run != null && !run.isEmpty) c.drawPath(run, paint)
    }

    private fun make(font: Font, id: Int): Glyph {
        val axes = font.axes ?: emptyArray()
        val settings = IntArray(2 * axes.size)
        for ((k, a) in axes.withIndex()) {
            settings[2 * k] = a.tag.fold(0) { t, ch -> (t shl 8) or (ch.code and 0xFF) }
            settings[2 * k + 1] = java.lang.Float.floatToRawIntBits(a.styleValue)
        }
        val w = glyph(font.buffer, font.ttcIndex, settings, id) ?: return none
        fun f(i: Int) = java.lang.Float.intBitsToFloat(w[i])
        return when (w[0]) {
            1 -> {
                if (w[1] == 0) return none
                val p = Path()
                var i = 2
                repeat(w[1]) {
                    when (w[i]) {
                        0 -> { p.moveTo(f(i + 1), f(i + 2)); i += 3 }
                        1 -> { p.lineTo(f(i + 1), f(i + 2)); i += 3 }
                        2 -> { p.quadTo(f(i + 1), f(i + 2), f(i + 3), f(i + 4)); i += 5 }
                        3 -> { p.cubicTo(f(i + 1), f(i + 2), f(i + 3), f(i + 4), f(i + 5), f(i + 6)); i += 7 }
                        else -> { p.close(); i += 1 }
                    }
                }
                Glyph(p, null, null)
            }
            2 -> {
                val ppem = f(1); val left = w[2]; val top = w[3]; val width = w[4]; val height = w[5]
                if (width <= 0 || height <= 0) return none
                val image = Bitmap.createBitmap(w, 6, width, width, height, Bitmap.Config.ARGB_8888)
                Glyph(null, image, RectF(left / ppem, -top / ppem, (left + width) / ppem, (height - top) / ppem))
            }
            else -> none
        }
    }

    /** Glyph [id] of the face in [font] (collection index [index]) at the variation settings [axes] (tag, value bits
     * pairs), as `legacy.rs`'s `glyph_words` writes it, or null. */
    @JvmStatic private external fun glyph(font: ByteBuffer, index: Int, axes: IntArray, id: Int): IntArray?
}

/** The most recently used [limit] entries. Not synchronized. */
internal class Recent<K, V>(private val limit: Int) : LinkedHashMap<K, V>(16, 0.75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<K, V>) = size > limit
}

/** Values by their key's identity, each key held weakly: a key let go everywhere else is collected, and its value goes
 * at the next call. Not synchronized. */
internal class WeakIdentityMap<K : Any, V : Any> {
    /** A cleared reference equals only itself, so the queue's copy finds its entry. */
    private class Ref<K : Any>(key: K, queue: ReferenceQueue<K>?) : WeakReference<K>(key, queue) {
        private val hash = System.identityHashCode(key)
        override fun equals(other: Any?) = other === this || other is Ref<*> && get().let { it != null && it === other.get() }
        override fun hashCode() = hash
    }

    private val gone = ReferenceQueue<K>()
    private val map = HashMap<Ref<K>, V>()

    val size: Int get() = sweep().let { map.size }

    fun getOrPut(key: K, make: () -> V): V {
        sweep()
        map[Ref(key, null)]?.let { return it }
        return make().also { map[Ref(key, gone)] = it }
    }

    private fun sweep() {
        while (true) map.remove(gone.poll() ?: return)
    }
}
