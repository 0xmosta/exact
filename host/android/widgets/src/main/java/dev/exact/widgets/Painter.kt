package dev.exact.widgets

import android.annotation.TargetApi
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.ImageDecoder
import android.graphics.LinearGradient
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableString
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.style.ForegroundColorSpan
import android.text.style.MetricAffectingSpan
import android.text.style.RelativeSizeSpan
import android.text.style.StrikethroughSpan
import android.text.style.TextAppearanceSpan
import android.text.style.UnderlineSpan
import java.io.File
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Software `Canvas` painter for widget snapshot primitives that `RemoteViews` cannot express natively (LLP 1126.003):
 *
 * - Single-colour geometry (rounded/dashed/dotted borders, elliptical fills, `symbol:` paths, circular progress rings)
 *   renders as a white (`#FFFFFFFF`) alpha-mask `Bitmap`, tinted live by the launcher via `setImageTintList` so
 *   Material You dynamic colours and dark mode update without waking `:widgets`.
 * - Multi-colour geometry (CSS linear/radial gradients, multi-colour mid-word or RTL text, composited opacity/clip-path
 *   subtrees) renders light and dark `Bitmap`s (or one bitmap when scheme-invariant), delivered via
 *   `RemoteViews.setIcon(..., light, dark)` so the launcher switches dark mode automatically.
 */
@TargetApi(31)
internal class Painter(
    private val context: Context,
    private val roles: IntArray,
    val scale: Float,
    private val appId: String? = null,
    private val assetRoots: List<File> = emptyList(),
    private val budget: Budget = Budget(),
    private val allowAppStorage: Boolean = true,
    private val confinedReader: (File, List<String>) -> ByteArray? = WidgetAssets::readConfinedJvm,
    private val otaAssetReader: (File, String) -> OtaAssetResult = { _, _ -> OtaAssetResult.IntegrityError },
) {
    /** Verified outcome of loading one asset from a delivered OTA cohort. */
    internal sealed class OtaAssetResult {
        class Bytes(val data: ByteArray) : OtaAssetResult()
        object Tombstone : OtaAssetResult()
        object IntegrityError : OtaAssetResult()
        object TimedOut : OtaAssetResult()
    }

    /** Shared bitmap memory accumulator across all size variants of one widget update pass. */
    internal class Budget(val maxBytes: Long = MAX_RENDER_BYTES) {
        var totalBytes: Long = 0L
            private set
        var overflowed: Boolean = false
            internal set
        var otaIntegrityFailed: Boolean = false
            internal set
        var otaTimedOut: Boolean = false
            internal set
        private val created = ArrayList<Bitmap>()

        fun record(bmp: Bitmap) {
            totalBytes += bmp.allocationByteCount.toLong()
            created.add(bmp)
            if (totalBytes > maxBytes) overflowed = true
        }

        fun remaining(): Long = (maxBytes - totalBytes).coerceAtLeast(0L)

        fun recycleAll() {
            for (bmp in created) if (!bmp.isRecycled) bmp.recycle()
            created.clear()
        }
    }

    /** One bitmap when light and dark match, or a light/dark pair for `RemoteViews.setIcon`. */
    internal class DualBitmap(val light: Bitmap, val dark: Bitmap?)

    /** A bitmap-rendered text line positioned relative to its node box in dp. */
    internal class RenderedLine(
        val bitmaps: DualBitmap,
        val maskColor: Color?,
        val x: Float,
        val y: Float,
        val width: Float,
        val height: Float,
    )

    /** A composited subtree bitmap with its visual bounds offset relative to the node's origin (dp). */
    internal class RenderedSubtree(
        val bitmaps: DualBitmap,
        val offsetX: Float,
        val offsetY: Float,
        val width: Float,
        val height: Float,
        val redactedAny: Boolean,
    )

    private class LetterSpacingSpan(private val em: Float) : MetricAffectingSpan() {
        override fun updateDrawState(tp: TextPaint) { tp.letterSpacing = em }
        override fun updateMeasureState(tp: TextPaint) { tp.letterSpacing = em }
    }

    private val lightContext: Context by lazy { themed(false) }
    private val darkContext: Context by lazy { themed(true) }
    private val rawBytesCache = HashMap<String, ByteArray?>()
    private val opaqueImageBoundsCache = HashMap<String, WidgetAssets.OpaqueBounds?>()
    private var rawBytesCachedTotal = 0L
    private var extractedAppFreshCached: Boolean? = null

    private fun themed(dark: Boolean): Context {
        val cfg = Configuration(context.resources.configuration)
        cfg.uiMode = (cfg.uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
            if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        return context.createConfigurationContext(cfg)
    }

    /** Resolve [c] to an ARGB int in [dark] scheme with optional layer [extraAlpha]. */
    fun resolveColor(c: Color, dark: Boolean, extraAlpha: Float = 1f): Int {
        val base = if (c.role != null && c.role in roles.indices) {
            val ctx = if (dark) darkContext else lightContext
            ctx.getColorStateList(roles[c.role]).defaultColor
        } else {
            if (dark) c.dark else c.light
        }
        val roleAlpha = if (c.role != null) c.alpha / 100f else 1f
        val alpha = ((base ushr 24) * roleAlpha * extraAlpha).roundToInt().coerceIn(0, 255)
        return (base and 0x00FFFFFF) or (alpha shl 24)
    }

    private fun bitmap(
        widthDp: Float,
        heightDp: Float,
        maxScale: Float = scale,
        maxBytes: Long = budget.remaining(),
        draw: (Canvas) -> Unit,
    ): Bitmap? {
        if (!widthDp.isFinite() || !heightDp.isFinite() || widthDp <= 0f || heightDp <= 0f) return null
        val remaining = min(budget.remaining(), maxBytes)
        if (budget.overflowed || remaining < 4L) {
            budget.overflowed = true
            return null
        }
        val effectiveScale = min(scale, maxScale).coerceAtLeast(0.5f)
        val rawW = ceil(widthDp * effectiveScale).toInt().coerceAtLeast(1)
        val rawH = ceil(heightDp * effectiveScale).toInt().coerceAtLeast(1)
        val dimShrink = min(1f, min(MAX_DIM.toFloat() / rawW, MAX_DIM.toFloat() / rawH))
        var w = floor(rawW * dimShrink).toInt().coerceIn(1, MAX_DIM)
        var h = floor(rawH * dimShrink).toInt().coerceIn(1, MAX_DIM)
        val estBytes = w.toLong() * h.toLong() * 4L
        if (estBytes > remaining && estBytes > 0L) {
            val ratio = sqrt(remaining.toDouble() / estBytes.toDouble())
            w = floor(w * ratio).toInt().coerceAtLeast(1)
            h = floor(h * ratio).toInt().coerceAtLeast(1)
            while (w.toLong() * h.toLong() * 4L > remaining && (w > 1 || h > 1)) {
                if (w >= h && w > 1) w -= 1 else if (h > 1) h -= 1 else break
            }
        }
        if (w.toLong() * h.toLong() * 4L > remaining) {
            budget.overflowed = true
            return null
        }
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        budget.record(bmp)
        val canvas = Canvas(bmp)
        canvas.scale(w / widthDp, h / heightDp)
        draw(canvas)
        return bmp
    }

    private fun dual(widthDp: Float, heightDp: Float, schemeAware: Boolean, maxScale: Float = scale, draw: (Canvas, Boolean) -> Unit): DualBitmap? {
        val light = bitmap(widthDp, heightDp, maxScale) { draw(it, false) } ?: return null
        val dark = if (schemeAware) bitmap(widthDp, heightDp, maxScale) { draw(it, true) } else null
        return DualBitmap(light, dark)
    }

    // -------------------------------------------------------------------------
    // Geometry & Shapes
    // -------------------------------------------------------------------------

    fun buildPath(ops: List<PathCmd>): Path {
        val p = Path()
        for (cmd in ops) {
            val a = cmd.args
            when (cmd.op) {
                'M' -> if (a.size >= 2) p.moveTo(a[0], a[1])
                'L' -> if (a.size >= 2) p.lineTo(a[0], a[1])
                'C' -> if (a.size >= 6) p.cubicTo(a[0], a[1], a[2], a[3], a[4], a[5])
                'Z' -> p.close()
            }
        }
        return p
    }

    fun roundedRectPath(x: Float, y: Float, w: Float, h: Float, radii: List<Radius>): Path {
        val p = Path()
        if (w <= 0f || h <= 0f) return p
        val r = reduced(radii, w, h)
        if (r.all { it.rx <= 0f && it.ry <= 0f }) {
            p.addRect(x, y, x + w, y + h, Path.Direction.CW)
            return p
        }
        val tl = r[0]; val tr = r[1]; val br = r[2]; val bl = r[3]
        val right = x + w
        val bottom = y + h
        p.moveTo(x + tl.rx, y)
        p.lineTo(right - tr.rx, y)
        if (tr.rx > 0f || tr.ry > 0f) p.cubicTo(right - tr.rx * (1f - K), y, right, y + tr.ry * (1f - K), right, y + tr.ry)
        p.lineTo(right, bottom - br.ry)
        if (br.rx > 0f || br.ry > 0f) p.cubicTo(right, bottom - br.ry * (1f - K), right - br.rx * (1f - K), bottom, right - br.rx, bottom)
        p.lineTo(x + bl.rx, bottom)
        if (bl.rx > 0f || bl.ry > 0f) p.cubicTo(x + bl.rx * (1f - K), bottom, x, bottom - bl.ry * (1f - K), x, bottom - bl.ry)
        p.lineTo(x, y + tl.ry)
        if (tl.rx > 0f || tl.ry > 0f) p.cubicTo(x, y + tl.ry * (1f - K), x + tl.rx * (1f - K), y, x + tl.rx, y)
        p.close()
        return p
    }

    fun outerBoxPath(node: Node): Path {
        val outerR = reduced(node.cornerRadii(), node.width, node.height)
        return roundedRectPath(0f, 0f, node.width, node.height, outerR)
    }

    fun innerClipPath(node: Node, redact: Boolean): Path {
        val bw = if (!redact && node.border?.visible() == true) node.border.width else 0f
        val iw = max(0f, node.width - 2f * bw)
        val ih = max(0f, node.height - 2f * bw)
        val outerR = reduced(node.cornerRadii(), node.width, node.height)
        val innerR = reduced(
            outerR.map { Radius(max(0f, it.rx - bw), max(0f, it.ry - bw)) },
            iw, ih,
        )
        return roundedRectPath(bw, bw, iw, ih, innerR)
    }

    private fun reduced(radii: List<Radius>, w: Float, h: Float): List<Radius> {
        if (radii.size != 4) return List(4) { Radius(0f, 0f) }
        val sums = floatArrayOf(
            radii[0].rx + radii[1].rx,
            radii[3].rx + radii[2].rx,
            radii[0].ry + radii[3].ry,
            radii[1].ry + radii[2].ry,
        )
        val edges = floatArrayOf(w, w, h, h)
        var factor = 1f
        for (i in 0 until 4) {
            if (sums[i] > 0f) factor = min(factor, max(0f, edges[i]) / sums[i])
        }
        return radii.map { Radius(max(0f, it.rx * factor), max(0f, it.ry * factor)) }
    }

    private fun applyClipPath(canvas: Canvas, clip: ClipPath?): Boolean {
        if (clip == null) return true
        if (clip.empty || clip.ops.isEmpty()) return false
        val path = buildPath(clip.ops)
        path.fillType = if (clip.evenOdd) Path.FillType.EVEN_ODD else Path.FillType.WINDING
        canvas.clipPath(path)
        return true
    }

    // -------------------------------------------------------------------------
    // Box Fills, Gradients & Uniform Borders
    // -------------------------------------------------------------------------

    /** White alpha-mask for a single-colour box fill with elliptical corners or clip-path. */
    fun renderSolidMask(node: Node): Bitmap? = bitmap(node.width, node.height) { canvas ->
        if (!applyClipPath(canvas, node.clipPath)) return@bitmap
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = android.graphics.Color.WHITE
            style = Paint.Style.FILL
        }
        canvas.drawPath(roundedRectPath(0f, 0f, node.width, node.height, node.cornerRadii()), paint)
    }

    /** Multi-layer CSS background (optional base colour + linear/radial gradients) clipped to shape & clip-path. */
    fun renderBackground(
        width: Float,
        height: Float,
        background: Color?,
        gradients: List<GradientLayer>,
        radii: List<Radius>,
        clipPath: ClipPath?,
        alpha: Float,
        offsetX: Float = 0f,
        offsetY: Float = 0f,
    ): DualBitmap? {
        val schemeAware = background?.isSchemeAware() == true || gradients.any { it.isSchemeAware() }
        val fillScale = if (gradients.isNotEmpty() && clipPath == null) GRADIENT_MAX_SCALE else scale
        return dual(width, height, schemeAware, fillScale) { canvas, dark ->
            drawBackground(canvas, width, height, background, gradients, radii, clipPath, alpha, dark, offsetX, offsetY)
        }
    }

    private fun drawBackground(
        canvas: Canvas,
        width: Float,
        height: Float,
        background: Color?,
        gradients: List<GradientLayer>,
        radii: List<Radius>,
        clipPath: ClipPath?,
        alpha: Float,
        dark: Boolean,
        offsetX: Float = 0f,
        offsetY: Float = 0f,
    ) {
        val saved = canvas.save()
        if (!applyClipPath(canvas, clipPath)) {
            canvas.restoreToCount(saved)
            return
        }
        canvas.clipPath(roundedRectPath(0f, 0f, width, height, radii))
        val layerCount = (if (background != null) 1 else 0) + gradients.size
        val drawAlpha = if (alpha < 1f && layerCount > 1) {
            canvas.saveLayerAlpha(0f, 0f, width, height, (alpha * 255f).roundToInt().coerceIn(0, 255))
            1f
        } else {
            alpha
        }
        if (background != null) {
            val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = resolveColor(background, dark, drawAlpha)
                style = Paint.Style.FILL
            }
            canvas.drawRect(0f, 0f, width, height, paint)
        }
        // CSS background layers paint bottom-to-top (last layer first, index 0 on top).
        for (layer in gradients.asReversed()) {
            drawGradientLayer(canvas, width, height, layer, drawAlpha, dark, offsetX, offsetY)
        }
        canvas.restoreToCount(saved)
    }

    private fun drawGradientLayer(
        canvas: Canvas,
        width: Float,
        height: Float,
        layer: GradientLayer,
        alpha: Float,
        dark: Boolean,
        offsetX: Float,
        offsetY: Float,
    ) {
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        if (layer.kind == "solid") {
            val solid = layer.solid ?: return
            paint.color = resolveColor(solid, dark, alpha)
            canvas.drawRect(0f, 0f, width, height, paint)
            return
        }
        val (colors, positions) = resolveGradientStops(layer, dark, alpha)
        if (colors.isEmpty()) return
        if (colors.size == 1) {
            paint.color = colors[0]
            canvas.drawRect(0f, 0f, width, height, paint)
            return
        }
        val shader: Shader = when (layer.kind) {
            "linear" -> {
                val x0 = layer.x0 + offsetX
                val y0 = layer.y0 + offsetY
                val x1 = layer.x1 + offsetX
                val y1 = layer.y1 + offsetY
                if (x0 == x1 && y0 == y1) {
                    paint.color = colors.last()
                    canvas.drawRect(0f, 0f, width, height, paint)
                    return
                }
                LinearGradient(x0, y0, x1, y1, colors, positions, Shader.TileMode.CLAMP)
            }
            "radial" -> {
                val rx = layer.rx
                val ry = layer.ry
                if (rx <= 0f || ry <= 0f) {
                    paint.color = colors.last()
                    canvas.drawRect(0f, 0f, width, height, paint)
                    return
                }
                val cx = layer.cx + offsetX
                val cy = layer.cy + offsetY
                RadialGradient(cx, cy, rx, colors, positions, Shader.TileMode.CLAMP).also { s ->
                    if (abs(rx - ry) > 1e-4f) {
                        val m = Matrix()
                        m.setScale(1f, ry / rx, cx, cy)
                        s.setLocalMatrix(m)
                    }
                }
            }
            else -> return
        }
        paint.shader = shader
        canvas.drawRect(0f, 0f, width, height, paint)
    }

    /** Resolve stops for [dark], applying CSS `in srgb-linear` resampling for role stops and premultiplied transparent expansion. */
    private fun resolveGradientStops(layer: GradientLayer, dark: Boolean, alpha: Float): Pair<IntArray, FloatArray> {
        val raw: List<Pair<Float, Int>> = if (layer.lightStops.isNotEmpty()) {
            val src = if (dark && layer.darkStops.isNotEmpty()) layer.darkStops else layer.lightStops
            src.map { s ->
                val a = ((s.argb ushr 24) * alpha).roundToInt().coerceIn(0, 255)
                s.at.coerceIn(0f, 1f) to ((s.argb and 0x00FFFFFF) or (a shl 24))
            }
        } else {
            val resolved = layer.stops.map { s -> s.at.coerceIn(0f, 1f) to resolveColor(s.color, dark, alpha) }
            if (layer.srgbLinear && resolved.size >= 2) resampleSrgbLinear(resolved) else resolved
        }
        if (raw.isEmpty()) return IntArray(0) to FloatArray(0)
        // Expand transparent stops so unpremultiplied paths never blend through black/grey.
        val expanded = ArrayList<Pair<Float, Int>>(raw.size + 4)
        for (i in raw.indices) {
            val (at, c) = raw[i]
            val a = c ushr 24
            if (a == 0) {
                val prev = raw.getOrNull(i - 1)?.second
                val next = raw.getOrNull(i + 1)?.second
                val leftRgb = (prev ?: next ?: c) and 0x00FFFFFF
                val rightRgb = (next ?: prev ?: c) and 0x00FFFFFF
                expanded.add(at to leftRgb)
                if (rightRgb != leftRgb) expanded.add(at to rightRgb)
            } else {
                expanded.add(at to c)
            }
        }
        if (expanded.first().first > 0f) expanded.add(0, 0f to expanded.first().second)
        if (expanded.last().first < 1f) expanded.add(1f to expanded.last().second)
        var lastPos = 0f
        val colors = IntArray(expanded.size)
        val positions = FloatArray(expanded.size)
        for (i in expanded.indices) {
            val pos = max(lastPos, expanded[i].first).coerceIn(0f, 1f)
            lastPos = pos
            positions[i] = pos
            colors[i] = expanded[i].second
        }
        return colors to positions
    }

    private fun resampleSrgbLinear(stops: List<Pair<Float, Int>>): List<Pair<Float, Int>> {
        val out = ArrayList<Pair<Float, Int>>(stops.size * 8)
        for (i in 0 until stops.size - 1) {
            val (p0, c0) = stops[i]
            val (p1, c1) = stops[i + 1]
            out.add(p0 to c0)
            if (p1 <= p0) continue
            val a0 = (c0 ushr 24) / 255f
            val r0 = srgbToLinear(((c0 ushr 16) and 0xFF) / 255f) * a0
            val g0 = srgbToLinear(((c0 ushr 8) and 0xFF) / 255f) * a0
            val b0 = srgbToLinear((c0 and 0xFF) / 255f) * a0
            val a1 = (c1 ushr 24) / 255f
            val r1 = srgbToLinear(((c1 ushr 16) and 0xFF) / 255f) * a1
            val g1 = srgbToLinear(((c1 ushr 8) and 0xFF) / 255f) * a1
            val b1 = srgbToLinear((c1 and 0xFF) / 255f) * a1
            val steps = 8
            for (k in 1 until steps) {
                val t = k.toFloat() / steps
                val a = a0 + (a1 - a0) * t
                val argb = if (a <= 1e-6f) {
                    0
                } else {
                    val r = linearToSrgb(((r0 + (r1 - r0) * t) / a).coerceIn(0f, 1f))
                    val g = linearToSrgb(((g0 + (g1 - g0) * t) / a).coerceIn(0f, 1f))
                    val b = linearToSrgb(((b0 + (b1 - b0) * t) / a).coerceIn(0f, 1f))
                    ((a * 255f).roundToInt().coerceIn(0, 255) shl 24) or
                        ((r * 255f).roundToInt().coerceIn(0, 255) shl 16) or
                        ((g * 255f).roundToInt().coerceIn(0, 255) shl 8) or
                        (b * 255f).roundToInt().coerceIn(0, 255)
                }
                out.add((p0 + (p1 - p0) * t) to argb)
            }
        }
        out.add(stops.last())
        return out
    }

    private fun srgbToLinear(c: Float): Float =
        if (c <= 0.04045f) c / 12.92f else ((c + 0.055f) / 1.055f).pow(2.4f)

    private fun linearToSrgb(c: Float): Float =
        if (c <= 0.0031308f) c * 12.92f else 1.055f * c.pow(1f / 2.4f) - 0.055f

    /** White alpha-mask for a uniform border (rounded, elliptical, dashed, or dotted). */
    fun renderBorderMask(node: Node, border: Border): Bitmap? = bitmap(node.width, node.height) { canvas ->
        if (!applyClipPath(canvas, node.clipPath)) return@bitmap
        drawBorder(canvas, node.width, node.height, node.cornerRadii(), border, android.graphics.Color.WHITE)
    }

    private fun drawBorder(
        canvas: Canvas,
        width: Float,
        height: Float,
        radii: List<Radius>,
        border: Border,
        argb: Int,
    ) {
        if (!border.visible() || width <= 0f || height <= 0f) return
        val bw = border.width
        val outerRadii = reduced(radii, width, height)
        val iw = max(0f, width - 2f * bw)
        val ih = max(0f, height - 2f * bw)
        val innerRadii = reduced(
            outerRadii.map { Radius(max(0f, it.rx - bw), max(0f, it.ry - bw)) },
            iw, ih,
        )
        val outerPath = roundedRectPath(0f, 0f, width, height, outerRadii)
        val innerPath = roundedRectPath(bw, bw, iw, ih, innerRadii)
        val ring = Path().apply {
            fillType = Path.FillType.EVEN_ODD
            addPath(outerPath)
            if (iw > 0f && ih > 0f) addPath(innerPath)
        }
        if (border.style == "solid") {
            val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = argb
                style = Paint.Style.FILL
            }
            canvas.drawPath(ring, paint)
            return
        }
        val half = bw / 2f
        val mw = max(0f, width - bw)
        val mh = max(0f, height - bw)
        val midRadii = reduced(
            List(4) { i -> Radius((outerRadii[i].rx + innerRadii[i].rx) / 2f, (outerRadii[i].ry + innerRadii[i].ry) / 2f) },
            mw, mh,
        )
        val midPath = roundedRectPath(half, half, mw, mh, midRadii)
        val saved = canvas.save()
        canvas.clipPath(ring)
        canvas.drawPath(midPath, patternPaint(border.style, bw, argb))
        canvas.restoreToCount(saved)
    }

    private fun patternPaint(style: String, width: Float, argb: Int): Paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = argb
        this.style = Paint.Style.STROKE
        strokeWidth = width
        if (style == "dotted") {
            if (width > 3f) {
                strokeCap = Paint.Cap.ROUND
                pathEffect = DashPathEffect(floatArrayOf(0.01f, width * 2f), 0f)
            } else {
                strokeCap = Paint.Cap.BUTT
                pathEffect = DashPathEffect(floatArrayOf(width, width), 0f)
            }
        } else {
            strokeCap = Paint.Cap.BUTT
            val dash = if (width >= 3f) width * 2f else width * 3f
            val gap = if (width >= 3f) width else width * 2f
            pathEffect = DashPathEffect(floatArrayOf(dash, gap), 0f)
        }
    }

    // -------------------------------------------------------------------------
    // Symbols & Raster Images
    // -------------------------------------------------------------------------

    /** White alpha-mask for a `symbol:` icon at its exact placed rect, tinted live via `setImageTintList`. */
    fun renderSymbolMask(node: Node, image: Image, sym: SymbolData): Bitmap? = bitmap(node.width, node.height) { canvas ->
        if (!applyClipPath(canvas, node.clipPath)) return@bitmap
        drawSymbol(canvas, node, image, sym, android.graphics.Color.WHITE)
    }

    private fun drawSymbol(canvas: Canvas, node: Node, image: Image, sym: SymbolData, argb: Int) {
        val cb = image.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
        val cw = cb[2]; val ch = cb[3]
        if (cw <= 0f || ch <= 0f) return
        val rx = sym.rect[0]; val ry = sym.rect[1]; val rw = sym.rect[2]; val rh = sym.rect[3]
        if (rw <= 0f || rh <= 0f) return

        val saved = canvas.save()
        val contentRadii = image.contentRadii ?: List(4) { Radius(0f, 0f) }
        canvas.clipPath(roundedRectPath(cb[0], cb[1], cw, ch, contentRadii))

        val bx = sym.viewBox[0]; val by = sym.viewBox[1]
        val bw = sym.viewBox[2].coerceAtLeast(1e-3f)
        val bh = sym.viewBox[3].coerceAtLeast(1e-3f)
        val s = min(rw / bw, rh / bh)
        val tx = rx + (rw - bw * s) / 2f
        val ty = ry + (rh - bh * s) / 2f

        val m = Matrix()
        m.postTranslate(-bx, -by)
        if (sym.mirror) {
            m.postScale(-1f, 1f)
            m.postTranslate(bw, 0f)
        }
        m.postScale(s, s)
        m.postTranslate(tx, ty)

        val weight = sym.weight.toFloat().coerceIn(100f, 900f)
        val stroke = (1.1f + (weight - 100f) / 400f) * bw / 24f

        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = argb
            if (sym.filled) {
                style = Paint.Style.FILL
            } else {
                style = Paint.Style.STROKE
                strokeWidth = stroke * s
                strokeCap = Paint.Cap.ROUND
                strokeJoin = Paint.Join.ROUND
                strokeMiter = 4f
            }
        }
        for (ops in sym.paths) {
            val path = buildPath(ops)
            path.transform(m)
            if (sym.filled) {
                path.fillType = if (sym.evenOdd) Path.FillType.EVEN_ODD else Path.FillType.WINDING
            }
            canvas.drawPath(path, paint)
        }
        canvas.restoreToCount(saved)
    }

    private class DecodedRaster(val bitmap: Bitmap, val naturalW: Float, val naturalH: Float)

    /** Decode and place a raster image (`app:/data|cache|tmp/...` or bundled `assets/...`). */
    fun renderRaster(node: Node, image: Image): Bitmap? {
        val cb = image.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
        val cw = cb[2]; val ch = cb[3]
        if (cw <= 0f || ch <= 0f) return null
        val avail = budget.remaining()
        if (budget.overflowed || avail < 8L) {
            budget.overflowed = true
            return null
        }
        val estOut = min(MAX_DIM, ceil(node.width * scale).toInt().coerceAtLeast(1)).toLong() *
            min(MAX_DIM, ceil(node.height * scale).toInt().coerceAtLeast(1)).toLong() * 4L
        val decodeCap = if (estOut < avail) (avail - estOut).coerceAtLeast(4L) else avail / 2L
        val decoded = decodeRaster(image.src, cw * scale, ch * scale, image.fit, decodeCap) ?: return null
        val decodedBytes = max(decoded.bitmap.allocationByteCount.toLong(), decoded.bitmap.width.toLong() * decoded.bitmap.height.toLong() * 4L)
        return try {
            val outCap = budget.remaining() - decodedBytes
            if (outCap < 4L) {
                budget.overflowed = true
                null
            } else {
                bitmap(node.width, node.height, maxBytes = outCap) { canvas ->
                    if (!applyClipPath(canvas, node.clipPath)) return@bitmap
                    drawRaster(canvas, node, image, decoded)
                }
            }
        } finally {
            if (!decoded.bitmap.isRecycled) decoded.bitmap.recycle()
        }
    }

    /** Compute `[cx, cy, cw, ch, dx, dy, dw, dh]` for [image] placed inside [node]. */
    private fun imageDestRect(node: Node, image: Image, nw: Float, nh: Float): FloatArray? {
        val cb = image.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
        val cx = cb[0]; val cy = cb[1]; val cw = cb[2]; val ch = cb[3]
        if (cw <= 0f || ch <= 0f || nw <= 0f || nh <= 0f) return null
        // CSS object-fit uses natural CSS px (1 image px == 1 dp here), independent of display density.
        val (dw, dh) = when (image.fit) {
            "contain" -> { val s = min(cw / nw, ch / nh); nw * s to nh * s }
            "cover" -> { val s = max(cw / nw, ch / nh); nw * s to nh * s }
            "none" -> nw to nh
            "scale-down" -> { val s = min(min(cw / nw, ch / nh), 1f); nw * s to nh * s }
            else -> cw to ch
        }
        val pos = image.position
        val exprX = image.posExpr?.getOrNull(0)
        val exprY = image.posExpr?.getOrNull(1)
        val offX = exprX?.let { WidgetAssets.evalLengthExpr(it, cw - dw) } ?: (pos[1] + pos[0] * (cw - dw))
        val offY = exprY?.let { WidgetAssets.evalLengthExpr(it, ch - dh) } ?: (pos[3] + pos[2] * (ch - dh))
        return floatArrayOf(cx, cy, cw, ch, cx + offX, cy + offY, dw, dh)
    }

    private fun drawRaster(canvas: Canvas, node: Node, image: Image, decoded: DecodedRaster) {
        val g = imageDestRect(node, image, decoded.naturalW, decoded.naturalH) ?: return
        val saved = canvas.save()
        val contentRadii = image.contentRadii ?: List(4) { Radius(0f, 0f) }
        canvas.clipPath(roundedRectPath(g[0], g[1], g[2], g[3], contentRadii))
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        canvas.drawBitmap(decoded.bitmap, null, RectF(g[4], g[5], g[4] + g[6], g[5] + g[7]), paint)
        canvas.restoreToCount(saved)
    }

    /** Tight bounding box `[l, t, r, b]` in widget coordinates where [image] paints non-zero alpha pixels, or null. */
    internal fun paintableImageRect(node: Node, image: Image, nodeX: Float, nodeY: Float): FloatArray? {
        if (image.symbol != null || image.src.startsWith("symbol:")) {
            return if (image.symbol?.paths?.isNotEmpty() == true && image.color?.isVisible() != false) {
                floatArrayOf(nodeX, nodeY, nodeX + node.width, nodeY + node.height)
            } else null
        }
        if (image.src.isEmpty()) return null
        val bounds = if (opaqueImageBoundsCache.containsKey(image.src)) {
            opaqueImageBoundsCache[image.src]
        } else {
            val probeCap = if (budget.overflowed) 0L else min(budget.remaining(), 1L * 1024L * 1024L)
            if (probeCap < 8L) {
                // Fail-closed without polluting the cache with a synthetic 1x1 natural size.
                return floatArrayOf(nodeX, nodeY, nodeX + node.width, nodeY + node.height)
            }
            val bytes = readRasterBytes(image.src)
            val probed = bytes?.let { WidgetAssets.probeRasterOpaqueBounds(it, probeCap, MAX_DIM) }
            opaqueImageBoundsCache[image.src] = probed
            probed
        } ?: return null
        val g = imageDestRect(node, image, bounds.natW, bounds.natH) ?: return null
        val l = max(g[0], g[4] + bounds.minX * g[6])
        val t = max(g[1], g[5] + bounds.minY * g[7])
        val r = min(g[0] + g[2], g[4] + bounds.maxX * g[6])
        val b = min(g[1] + g[3], g[5] + bounds.maxY * g[7])
        if (r <= l || b <= t) return null
        return floatArrayOf(nodeX + l, nodeY + t, nodeX + r, nodeY + b)
    }

    private fun decodeRaster(
        src: String,
        targetW: Float,
        targetH: Float,
        fit: String,
        maxBytes: Long = budget.remaining(),
    ): DecodedRaster? {
        if (src.isEmpty() || src.startsWith("symbol:")) return null
        val bytes = readRasterBytes(src) ?: return null
        return decodeBytes(bytes, targetW, targetH, fit, maxBytes)
    }

    /** Read raw raster bytes once per source via handle-based `O_NOFOLLOW` confinement (capped at 8 MiB). */
    private fun readRasterBytes(src: String): ByteArray? {
        if (rawBytesCache.containsKey(src)) return rawBytesCache[src]
        val bytes = loadConfinedBytes(src)
        if (bytes != null && rawBytesCachedTotal + bytes.size <= WidgetAssets.MAX_RASTER_BYTES) {
            rawBytesCachedTotal += bytes.size
            rawBytesCache[src] = bytes
        } else if (bytes == null) {
            rawBytesCache[src] = null
        }
        return bytes
    }

    internal fun loadConfinedBytes(src: String): ByteArray? {
        if (src.isEmpty() || src.contains('\u0000') || src.contains('\\')) return null
        if (src.startsWith("app:/")) {
            if (!allowAppStorage) return null
            if (src.toByteArray(Charsets.UTF_8).size > WidgetAssets.MAX_APP_PATH_BYTES) return null
            val id = appId?.takeIf(WidgetAssets::isSafeAppId) ?: return null
            val parts = src.removePrefix("app:/").split('/')
            if (parts.size < 2) return null
            val rel = parts.drop(1)
            if (rel.any { !WidgetAssets.isValidComponent(it) }) return null
            val (base, fullParts) = when (parts[0]) {
                "data" -> context.filesDir to (listOf("data", "exact", id, "data") + rel)
                "cache" -> context.cacheDir to (listOf("exact", id, "cache") + rel)
                "tmp" -> context.cacheDir to (listOf("exact", id, "temporary") + rel)
                else -> return null
            }
            return confinedReader(base, fullParts)
        }
        val relPath = WidgetAssets.sanitizeRelativeAsset(src) ?: return null
        val relParts = relPath.split('/')
        // Under a delivered OTA cohort (`assetRoots` non-empty), honour the signed assets.json roster & tombstones
        // and never fall through to extracted APK files or APK assets; mark cohort integrity failure for fallback.
        if (assetRoots.isNotEmpty()) {
            for (root in assetRoots) {
                when (val r = otaAssetReader(root, relPath)) {
                    is OtaAssetResult.Bytes -> return r.data
                    OtaAssetResult.IntegrityError -> {
                        budget.otaIntegrityFailed = true
                        return null
                    }
                    OtaAssetResult.TimedOut -> {
                        budget.otaTimedOut = true
                        return null
                    }
                    OtaAssetResult.Tombstone -> Unit
                }
                if (!relPath.startsWith("assets/")) {
                    when (val r = otaAssetReader(root, "assets/$relPath")) {
                        is OtaAssetResult.Bytes -> return r.data
                        OtaAssetResult.IntegrityError -> {
                            budget.otaIntegrityFailed = true
                            return null
                        }
                        OtaAssetResult.TimedOut -> {
                            budget.otaTimedOut = true
                            return null
                        }
                        OtaAssetResult.Tombstone -> Unit
                    }
                }
            }
            return null
        }
        if (isExtractedAppFresh()) {
            confinedReader(context.filesDir, listOf("app") + relParts)?.let { return it }
            if (!relPath.startsWith("assets/")) {
                confinedReader(context.filesDir, listOf("app", "assets") + relParts)?.let { return it }
            }
        }
        return WidgetAssets.readApkAssetBytes(context, relPath)
    }

    private fun isExtractedAppFresh(): Boolean {
        extractedAppFreshCached?.let { return it }
        val expected = runCatching {
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            "${info.longVersionCode}-${info.lastUpdateTime}"
        }.getOrNull() ?: return false.also { extractedAppFreshCached = false }
        val stamp = confinedReader(context.filesDir, listOf("app", ".done"))?.decodeToString()?.trim()
        return (stamp == expected).also { extractedAppFreshCached = it }
    }

    private fun decodeBytes(
        bytes: ByteArray,
        targetW: Float,
        targetH: Float,
        fit: String,
        maxBytes: Long = budget.remaining(),
    ): DecodedRaster? {
        val cap = min(budget.remaining(), maxBytes)
        if (budget.overflowed || cap < 4L) {
            budget.overflowed = true
            return null
        }
        var natW = 0
        var natH = 0
        val bmp = if (cap >= 8L) {
            runCatching {
                val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
                ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                    natW = info.size.width
                    natH = info.size.height
                    configureDecoder(decoder, natW, natH, targetW, targetH, fit, cap)
                }
            }.getOrNull()
        } else {
            null
        }
        if (bmp != null) {
            val decodedBytes = max(bmp.allocationByteCount.toLong(), bmp.width.toLong() * bmp.height.toLong() * 4L)
            if (decodedBytes > cap) {
                bmp.recycle()
                budget.overflowed = true
                return null
            }
            return DecodedRaster(
                bmp,
                if (natW > 0) natW.toFloat() else bmp.width.toFloat(),
                if (natH > 0) natH.toFloat() else bmp.height.toFloat(),
            )
        }
        if (budget.overflowed) return null
        return runCatching { decodeBytesFallback(bytes, targetW, targetH, fit, cap) }.getOrNull()
    }

    private fun configureDecoder(
        decoder: ImageDecoder,
        natW: Int,
        natH: Int,
        targetW: Float,
        targetH: Float,
        fit: String,
        maxBytes: Long,
    ) {
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        if (natW <= 0 || natH <= 0) return
        // Size for worst-case RGBA_F16 (8 Bpp) so wide-gamut / 16-bit images never allocate past maxBytes.
        val (outW, outH) = computeDecoderTargetSize(natW, natH, targetW, targetH, fit, maxBytes, bytesPerPixel = 8L)
        decoder.setTargetSize(outW, outH)
    }

    internal fun computeDecoderTargetSize(
        natW: Int,
        natH: Int,
        targetW: Float,
        targetH: Float,
        fit: String,
        remaining: Long,
        bytesPerPixel: Long = 8L,
    ): Pair<Int, Int> = WidgetAssets.computeDecoderTargetSize(natW, natH, targetW, targetH, fit, remaining, MAX_DIM, bytesPerPixel)

    private fun decodeBytesFallback(
        bytes: ByteArray,
        targetW: Float,
        targetH: Float,
        fit: String,
        maxBytes: Long = budget.remaining(),
    ): DecodedRaster? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val sample = computeSampleSize(bounds.outWidth, bounds.outHeight, targetW, targetH, fit, maxBytes)
        if (sample <= 0) {
            budget.overflowed = true
            return null
        }
        val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }) ?: return null
        val decodedBytes = max(bmp.allocationByteCount.toLong(), bmp.width.toLong() * bmp.height.toLong() * 4L)
        if (decodedBytes > min(budget.remaining(), maxBytes)) {
            bmp.recycle()
            budget.overflowed = true
            return null
        }
        return DecodedRaster(bmp, bounds.outWidth.toFloat(), bounds.outHeight.toFloat())
    }

    internal fun computeSampleSize(
        natW: Int,
        natH: Int,
        targetW: Float,
        targetH: Float,
        fit: String,
        maxBytes: Long = budget.remaining(),
    ): Int = WidgetAssets.computeSampleSize(natW, natH, targetW, targetH, fit, min(budget.remaining(), maxBytes), MAX_DIM)

    // -------------------------------------------------------------------------
    // Circular Progress Ring
    // -------------------------------------------------------------------------

    /** White alpha-mask circular capacity ring (track @ 22% alpha, sweep arc @ 100% alpha), tinted live via role. */
    fun renderCircularProgressMask(width: Float, height: Float, fraction: Float): Bitmap? = bitmap(width, height) { canvas ->
        drawCircularProgress(canvas, width, height, fraction, android.graphics.Color.WHITE)
    }

    private fun drawCircularProgress(canvas: Canvas, width: Float, height: Float, fraction: Float, argb: Int) {
        val side = min(width, height)
        if (side <= 0f) return
        val stroke = (side * 0.12f).coerceIn(2f, 8f)
        val inset = stroke / 2f
        val left = (width - side) / 2f + inset
        val top = (height - side) / 2f + inset
        val oval = RectF(left, top, left + side - stroke, top + side - stroke)
        val baseAlpha = argb ushr 24
        val rgb = argb and 0x00FFFFFF

        val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = stroke
            color = rgb or ((baseAlpha * 0.22f).roundToInt().coerceIn(0, 255) shl 24)
        }
        canvas.drawOval(oval, trackPaint)

        val sweep = 360f * fraction.coerceIn(0f, 1f)
        if (sweep > 0f) {
            val arcPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeWidth = stroke
                strokeCap = Paint.Cap.ROUND
                color = argb
            }
            canvas.drawArc(oval, -90f, sweep, false, arcPaint)
        }
    }

    /** Clipped fallback indicator for an indeterminate progress bar inside a non-rect `clipPath`: an open activity arc. */
    private fun drawIndeterminateFallback(canvas: Canvas, width: Float, height: Float, argb: Int) {
        val side = min(width, height)
        if (side <= 0f) return
        val stroke = (side * 0.14f).coerceIn(2f, 6f)
        val inset = stroke / 2f
        val left = (width - side) / 2f + inset
        val top = (height - side) / 2f + inset
        val oval = RectF(left, top, left + side - stroke, top + side - stroke)
        val baseAlpha = argb ushr 24
        val rgb = argb and 0x00FFFFFF
        val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = stroke
            color = rgb or ((baseAlpha * 0.22f).roundToInt().coerceIn(0, 255) shl 24)
        }
        canvas.drawOval(oval, trackPaint)
        val arcPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = stroke
            strokeCap = Paint.Cap.ROUND
            color = argb
        }
        canvas.drawArc(oval, -45f, 270f, false, arcPaint)
    }

    // -------------------------------------------------------------------------
    // Multi-Colour / RTL / Mixed-Tracking Text Line Rendering
    // -------------------------------------------------------------------------

    /**
     * Render a kernel text [line] onto a bitmap when native `RemoteViews` `TextView` splitting cannot represent it
     * (mid-word colour change, multi-colour RTL line, or mixed `letter-spacing` within one colour group).
     */
    fun renderTextLine(line: Line, alpha: Float, keyguard: Boolean = false, nodePublic: Boolean = true): RenderedLine? {
        if (line.text.isEmpty() || line.runs.isEmpty()) return null
        val hasRedactedRun = line.runs.any { it.isRedacted(keyguard, nodePublic) }
        val distinctColors = line.runs.map { it.color }.distinct()
        val singleColor = !hasRedactedRun && distinctColors.size == 1 && distinctColors[0] != null
        val maxSize = line.runs.maxOf { it.size }.coerceAtLeast(1f)
        val pad = max(2f, maxSize * 0.2f)
        val kernelWidth = max(line.width, line.runs.maxOf { it.x + it.width } - line.x)
        val desiredWidth = measureStaticLineWidth(line)
        val widthDp = max(kernelWidth, desiredWidth) + pad * 2f
        val heightDp = max(line.height, maxSize * 1.4f) + pad * 2f
        if (widthDp <= 0f || heightDp <= 0f) return null

        val maskColor = if (singleColor) distinctColors[0] else null
        val schemeAware = hasRedactedRun || (maskColor == null && line.runs.any { it.color == null || it.color.isSchemeAware() })
        val drawX = pad
        val baselineInBitmap = (line.baseline - line.top).coerceAtLeast(maxSize * 0.8f) + pad
        val topDp = line.baseline - baselineInBitmap
        val leftDp = line.x - drawX

        val bitmaps = if (maskColor != null) {
            val mask = bitmap(widthDp, heightDp) { canvas ->
                drawLineToCanvas(canvas, line, drawX, baselineInBitmap, widthDp, 1f, dark = false, forceWhite = true)
            } ?: return null
            DualBitmap(mask, null)
        } else {
            dual(widthDp, heightDp, schemeAware) { canvas, dark ->
                drawLineToCanvas(
                    canvas, line, drawX, baselineInBitmap, widthDp, alpha, dark, forceWhite = false,
                    keyguard = keyguard, nodePublic = nodePublic,
                )
            } ?: return null
        }
        return RenderedLine(bitmaps, maskColor, leftDp, topDp, widthDp, heightDp)
    }

    /** Split runs at inline-box gaps (character or geometric x-gap from inline images) so each segment draws at its shaped x. */
    private fun splitContiguousRuns(line: Line): List<List<Run>> {
        val runs = line.runs
        if (runs.isEmpty()) return emptyList()
        val segments = ArrayList<List<Run>>(1)
        var current = ArrayList<Run>(runs.size)
        for (run in runs) {
            if (current.isNotEmpty()) {
                val prev = current.last()
                val gap = run.start > prev.end ||
                    run.x - (prev.x + prev.width) > 0.5f ||
                    prev.x - (run.x + run.width) > 0.5f
                if (gap) {
                    segments.add(current)
                    current = ArrayList()
                }
            }
            current.add(run)
        }
        if (current.isNotEmpty()) segments.add(current)
        return segments
    }

    /** Measure Skia's single-line width so StaticLayout never wraps and silently drops trailing words on device fonts. */
    private fun measureStaticLineWidth(line: Line): Float {
        val segments = splitContiguousRuns(line)
        if (segments.isEmpty()) return 0f
        var maxRight = 0f
        for (seg in segments) {
            val first = seg.first()
            val paint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = first.size
                typeface = typefaceFor(first)
                if (first.tabular) fontFeatureSettings = "tnum"
            }
            val spannable = buildSegmentSpannable(line.text, seg, first, 1f, dark = false, forceWhite = true)
            val segLeft = (seg.minOf { it.x } - line.x).coerceAtLeast(0f)
            maxRight = max(maxRight, segLeft + Layout.getDesiredWidth(spannable, paint))
        }
        return maxRight
    }

    private fun buildSegmentSpannable(
        lineText: String,
        segRuns: List<Run>,
        first: Run,
        alpha: Float,
        dark: Boolean,
        forceWhite: Boolean,
        keyguard: Boolean = false,
        nodePublic: Boolean = true,
    ): SpannableString {
        val defaultInk = Color(4, 100, 0, 0)
        val segStart = segRuns.first().start.coerceIn(0, lineText.length)
        val segEnd = segRuns.last().end.coerceIn(segStart, lineText.length)
        val spannable = SpannableString(lineText.substring(segStart, segEnd))
        for (run in segRuns) {
            val a = (run.start - segStart).coerceIn(0, spannable.length)
            val b = (run.end - segStart).coerceIn(a, spannable.length)
            if (a >= b) continue
            spannable.setSpan(TextAppearanceSpan(context, Inflater.styleOf(run)), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (first.size > 0f && abs(run.size - first.size) > 0.01f) {
                spannable.setSpan(RelativeSizeSpan(run.size / first.size), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            val runEm = if (run.size > 0f) run.letterSpacing / run.size else 0f
            if (runEm != 0f) {
                spannable.setSpan(LetterSpacingSpan(runEm), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            if (run.isRedacted(keyguard, nodePublic)) {
                spannable.setSpan(ForegroundColorSpan(android.graphics.Color.TRANSPARENT), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                continue
            }
            val argb = if (forceWhite) android.graphics.Color.WHITE
            else resolveColor(run.color ?: defaultInk, dark, alpha)
            spannable.setSpan(ForegroundColorSpan(argb), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (run.underline) spannable.setSpan(UnderlineSpan(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (run.strike) spannable.setSpan(StrikethroughSpan(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        return spannable
    }

    private fun drawLineToCanvas(
        canvas: Canvas,
        line: Line,
        originX: Float,
        baselineY: Float,
        maxWidth: Float,
        alpha: Float,
        dark: Boolean,
        forceWhite: Boolean,
        keyguard: Boolean = false,
        nodePublic: Boolean = true,
    ) {
        val runs = line.runs
        if (runs.isEmpty()) return
        val defaultInk = Color(4, 100, 0, 0)
        val segments = splitContiguousRuns(line)
        for (seg in segments) {
            val first = seg.first()
            val paint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = first.size
                typeface = typefaceFor(first)
                if (first.tabular) fontFeatureSettings = "tnum"
                color = if (forceWhite) android.graphics.Color.WHITE
                else resolveColor(first.color ?: defaultInk, dark, alpha)
            }
            // Single StaticLayout per contiguous segment preserves Arabic/Hebrew bidi joining, kerning, and LetterSpacingSpan.
            val spannable = buildSegmentSpannable(line.text, seg, first, alpha, dark, forceWhite, keyguard, nodePublic)
            if (spannable.isEmpty()) continue
            val desired = Layout.getDesiredWidth(spannable, paint) + 2f
            val segOriginX = if (segments.size == 1) originX else originX + (seg.minOf { it.x } - line.x)
            val layoutWidth = ceil(max(if (segments.size == 1) maxWidth else desired, desired)).toInt().coerceAtLeast(1)
            val layout = StaticLayout.Builder.obtain(spannable, 0, spannable.length, paint, layoutWidth)
                .setAlignment(Layout.Alignment.ALIGN_NORMAL)
                .setTextDirection(if (line.rtl) TextDirectionHeuristics.RTL else TextDirectionHeuristics.LTR)
                .setIncludePad(false)
                .setMaxLines(1)
                .build()
            val top = baselineY - layout.getLineBaseline(0)
            // ALIGN_NORMAL right-aligns RTL paragraphs inside layoutWidth; compensate with getLineLeft(0) so glyphs anchor at segOriginX.
            canvas.save()
            canvas.translate(segOriginX - layout.getLineLeft(0), top)
            layout.draw(canvas)
            canvas.restore()
        }

        if (keyguard) {
            val pillH = (line.height * 0.65f).coerceAtLeast(6f)
            val pillTop = baselineY - (line.baseline - line.top) + (line.height - pillH) / 2f
            val r = pillH / 2f
            var pillPaint: Paint? = null
            var i = 0
            while (i < runs.size) {
                if (!runs[i].isRedacted(true, nodePublic)) { i++; continue }
                var segLeft = runs[i].x
                var segRight = runs[i].x + runs[i].width
                var j = i + 1
                while (j < runs.size && runs[j].isRedacted(true, nodePublic)) {
                    segLeft = min(segLeft, runs[j].x)
                    segRight = max(segRight, runs[j].x + runs[j].width)
                    j++
                }
                val p = pillPaint ?: Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    color = resolveColor(Color(4, 18, 0, 0), dark, alpha)
                    style = Paint.Style.FILL
                }.also { pillPaint = it }
                val pl = originX + (segLeft - line.x)
                val pw = max(segRight - segLeft, 16f)
                canvas.drawRoundRect(pl, pillTop, pl + pw, pillTop + pillH, r, r, p)
                i = j
            }
        }
    }

    private fun typefaceFor(run: Run): Typeface {
        val base = when (run.family) {
            "serif" -> Typeface.SERIF
            "monospace" -> Typeface.MONOSPACE
            else -> Typeface.SANS_SERIF
        }
        return Typeface.create(base, run.weight.coerceIn(100, 900), run.italic)
    }

    // -------------------------------------------------------------------------
    // Full Subtree Compositing (overlapping opacity, clip-path containers, deep trees)
    // -------------------------------------------------------------------------

    fun renderSubtree(
        node: Node,
        alpha: Float,
        nowMs: Double,
        keyguard: Boolean = false,
        inheritedPublic: Boolean = true,
        skipOverlayNodes: Set<Node> = emptySet(),
        fullBleedRect: RectF? = null,
        skipRootAlpha: Boolean = false,
    ): RenderedSubtree? {
        val bounds = if (fullBleedRect != null) {
            RectF(fullBleedRect).also { r ->
                if (!node.clip && node.clipPath == null) r.union(visualBounds(node))
            }
        } else {
            visualBounds(node)
        }
        if (bounds.width() <= 0f || bounds.height() <= 0f) return null
        val schemeAware = (fullBleedRect != null && node.background == null) || isSubtreeSchemeAware(node, keyguard, inheritedPublic)
        var redactedAny = false
        val bitmaps = dual(bounds.width(), bounds.height(), schemeAware) { canvas, dark ->
            val outer = canvas.save()
            canvas.translate(-bounds.left, -bounds.top)
            if (fullBleedRect != null) {
                val rootPublic = node.privacy == "public"
                val rootRedact = keyguard && !rootPublic
                if (rootRedact && (node.background != null || node.gradients.isNotEmpty())) redactedAny = true
                val ownAlpha = if (skipRootAlpha) 1f else alpha * node.opacity
                if (ownAlpha < 1f) {
                    canvas.saveLayerAlpha(null, (ownAlpha * 255f).roundToInt().coerceIn(0, 255))
                }
                val bg = if (rootRedact) Color(3, 100, 0, 0) else (node.background ?: Color(3, 100, 0, 0))
                val grads = if (rootRedact) emptyList() else node.gradients
                canvas.save()
                canvas.translate(fullBleedRect.left, fullBleedRect.top)
                drawBackground(
                    canvas, fullBleedRect.width(), fullBleedRect.height(),
                    bg, grads, List(4) { Radius(0f, 0f) }, null, 1f, dark,
                    offsetX = -fullBleedRect.left, offsetY = -fullBleedRect.top,
                )
                canvas.restore()
                if (drawSubtreeNode(
                        canvas, node, 0f, 0f, 1f, dark, nowMs,
                        isRoot = true, keyguard = keyguard, inheritedPublic = inheritedPublic,
                        skipOverlayNodes = skipOverlayNodes, skipSelfBackground = true, skipSelfAlpha = true,
                    )
                ) redactedAny = true
            } else {
                if (drawSubtreeNode(
                        canvas, node, 0f, 0f, if (skipRootAlpha) 1f else alpha, dark, nowMs,
                        isRoot = true, keyguard = keyguard, inheritedPublic = inheritedPublic,
                        skipOverlayNodes = skipOverlayNodes, skipSelfAlpha = skipRootAlpha,
                    )
                ) redactedAny = true
            }
            canvas.restoreToCount(outer)
        } ?: return null
        return RenderedSubtree(bitmaps, bounds.left, bounds.top, bounds.width(), bounds.height(), redactedAny)
    }

    /** Visual union bounds of [node] in its own coordinate space, expanding across `overflow: visible` descendants. */
    internal fun visualBounds(node: Node): RectF {
        val out = RectF(0f, 0f, node.width.coerceAtLeast(0f), node.height.coerceAtLeast(0f))
        if (node.clip || node.clipPath != null) return out
        fun expand(n: Node, ox: Float, oy: Float) {
            val l = ox
            val t = oy
            val r = ox + n.width
            val b = oy + n.height
            if (r > l && b > t) out.union(l, t, r, b)
            for (line in n.lines) {
                val ll = ox + line.x
                val lt = oy + line.top
                val lr = ll + max(line.width, line.runs.maxOfOrNull { it.x + it.width }?.minus(line.x) ?: 0f)
                val lb = lt + line.height
                if (lr > ll && lb > lt) out.union(ll, lt, lr, lb)
            }
            if (n.clip || n.clipPath != null) return
            for (c in n.children) expand(c, ox + c.x, oy + c.y)
        }
        for (line in node.lines) {
            val ll = line.x
            val lt = line.top
            val lr = ll + max(line.width, line.runs.maxOfOrNull { it.x + it.width }?.minus(line.x) ?: 0f)
            val lb = lt + line.height
            if (lr > ll && lb > lt) out.union(ll, lt, lr, lb)
        }
        for (c in node.children) expand(c, c.x, c.y)
        return out
    }

    private fun isSubtreeSchemeAware(node: Node, keyguard: Boolean, inheritedPublic: Boolean): Boolean {
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> inheritedPublic
        }
        if (keyguard && !publicNode) return true // Placeholder neutral role adapts to light/dark.
        if (keyguard && node.lines.any { l -> l.runs.any { it.isRedacted(true, publicNode) } }) return true
        if (node.background?.isSchemeAware() == true) return true
        if (node.gradients.any { it.isSchemeAware() }) return true
        if (node.border?.let { it.visible() && it.color.isSchemeAware() } == true) return true
        if (node.progress?.color?.isSchemeAware() == true) return true
        if (node.image?.let { (it.symbol != null && it.color == null) || it.color?.isSchemeAware() == true } == true) return true
        if (node.lines.any { l -> l.runs.any { it.color == null || it.color.isSchemeAware() } }) return true
        return node.children.any { isSubtreeSchemeAware(it, keyguard, publicNode) }
    }

    private fun drawSubtreeNode(
        canvas: Canvas,
        node: Node,
        ox: Float,
        oy: Float,
        parentAlpha: Float,
        dark: Boolean,
        nowMs: Double,
        isRoot: Boolean,
        keyguard: Boolean,
        inheritedPublic: Boolean,
        skipOverlayNodes: Set<Node>,
        skipSelfBackground: Boolean = false,
        skipSelfAlpha: Boolean = false,
    ): Boolean {
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> inheritedPublic
        }
        val redact = keyguard && !publicNode
        var redacted = false

        val x = if (isRoot) 0f else ox + node.x
        val y = if (isRoot) 0f else oy + node.y
        val ownAlpha = if (skipSelfAlpha) 1f else if (isRoot) parentAlpha * node.opacity else node.opacity
        val saved = canvas.save()
        canvas.translate(x, y)
        if (ownAlpha < 1f) {
            canvas.saveLayerAlpha(null, (ownAlpha * 255f).roundToInt().coerceIn(0, 255))
        }
        if (!applyClipPath(canvas, node.clipPath)) {
            canvas.restoreToCount(saved)
            return false
        }
        if (!skipSelfBackground && (node.background != null || node.gradients.isNotEmpty())) {
            if (redact) {
                redacted = true
                val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    color = resolveColor(Color(4, 15, 0, 0), dark)
                    style = Paint.Style.FILL
                }
                canvas.drawPath(roundedRectPath(0f, 0f, node.width, node.height, node.cornerRadii()), paint)
            } else {
                drawBackground(canvas, node.width, node.height, node.background, node.gradients, node.cornerRadii(), null, 1f, dark)
            }
        }
        node.border?.takeIf { it.visible() }?.let { b ->
            if (redact) {
                redacted = true
            } else {
                drawBorder(canvas, node.width, node.height, node.cornerRadii(), b, resolveColor(b.color, dark))
            }
        }
        if (node.clip) {
            canvas.clipPath(innerClipPath(node, redact))
        }
        node.image?.let { img ->
            if (redact) {
                redacted = true
                val cb = img.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
                val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    color = resolveColor(Color(4, 15, 0, 0), dark)
                    style = Paint.Style.FILL
                }
                val r = img.contentRadii ?: List(4) { Radius(min(cb[2], cb[3]) * 0.2f, min(cb[2], cb[3]) * 0.2f) }
                canvas.drawPath(roundedRectPath(cb[0], cb[1], cb[2], cb[3], r), paint)
            } else if (img.symbol != null) {
                val argb = resolveColor(img.color ?: Color(4, 100, 0, 0), dark)
                drawSymbol(canvas, node, img, img.symbol, argb)
            } else {
                val cb = img.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
                val decoded = decodeRaster(img.src, cb[2] * scale, cb[3] * scale, img.fit)
                if (decoded != null) {
                    try {
                        drawRaster(canvas, node, img, decoded)
                    } finally {
                        if (!decoded.bitmap.isRecycled) decoded.bitmap.recycle()
                    }
                }
            }
        }
        node.progress?.let { prog ->
            if (redact) {
                redacted = true
                val argb = resolveColor(Color(4, 18, 0, 0), dark)
                if (prog.circular) {
                    drawCircularProgress(canvas, node.width, node.height, 0f, argb)
                } else {
                    val h = node.height.coerceAtLeast(2f)
                    val r = h / 2f
                    val track = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = argb }
                    canvas.drawRoundRect(0f, 0f, node.width, h, r, r, track)
                }
            } else if (node !in skipOverlayNodes) {
                val argb = resolveColor(prog.color, dark)
                if (prog.indeterminate) {
                    drawIndeterminateFallback(canvas, node.width, node.height, argb)
                } else {
                    val frac = prog.fraction(nowMs)
                    if (prog.circular) {
                        drawCircularProgress(canvas, node.width, node.height, frac, argb)
                    } else {
                        val h = node.height.coerceAtLeast(2f)
                        val r = h / 2f
                        val track = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                            color = (argb and 0x00FFFFFF) or (((argb ushr 24) * 0.22f).roundToInt().coerceIn(0, 255) shl 24)
                        }
                        canvas.drawRoundRect(0f, 0f, node.width, h, r, r, track)
                        val fillW = (node.width * frac).coerceIn(0f, node.width)
                        if (fillW > 0f) {
                            val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = argb }
                            canvas.drawRoundRect(0f, 0f, fillW, h, r, r, fill)
                        }
                    }
                }
            }
        }
        if (node.lines.isNotEmpty() && node !in skipOverlayNodes) {
            for (line in node.lines) {
                val anyRedacted = if (line.runs.isEmpty()) redact else line.runs.any { it.isRedacted(keyguard, publicNode) }
                val allRedacted = if (line.runs.isEmpty()) redact else line.runs.all { it.isRedacted(keyguard, publicNode) }
                if (anyRedacted) redacted = true
                if (allRedacted) {
                    val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                        color = resolveColor(Color(4, 18, 0, 0), dark)
                        style = Paint.Style.FILL
                    }
                    val pillH = (line.height * 0.65f).coerceAtLeast(6f)
                    val pillY = line.top + (line.height - pillH) / 2f
                    val pillW = max(line.width, 16f)
                    val r = pillH / 2f
                    canvas.drawRoundRect(line.x, pillY, line.x + pillW, pillY + pillH, r, r, pillPaint)
                } else {
                    drawLineToCanvas(
                        canvas, line, line.x, line.baseline, max(node.width, line.width) + 4f,
                        1f, dark, forceWhite = false, keyguard = keyguard, nodePublic = publicNode,
                    )
                }
            }
        }
        for (child in node.children) {
            if (drawSubtreeNode(
                    canvas, child, 0f, 0f, 1f, dark, nowMs,
                    isRoot = false, keyguard = keyguard, inheritedPublic = publicNode,
                    skipOverlayNodes = skipOverlayNodes,
                )
            ) redacted = true
        }
        canvas.restoreToCount(saved)
        return redacted
    }

    companion object {
        /** Circle-to-cubic control distance for a quarter arc (matching `border.rs`). */
        private const val K = 0.5522848f

        /** Maximum pixel dimension per bitmap so a single card cannot blow Binder's parcel cap. */
        private const val MAX_DIM = 1024

        /** Smooth gradient fills cap at 1.5x density so full-card gradients stay well inside AppWidgetService limits. */
        private const val GRADIENT_MAX_SCALE = 1.5f

        /** Soft per-render bitmap memory budget (2 MB per RemoteViews size) before adaptive downscaling kicks in. */
        private const val MAX_RENDER_BYTES = 2L * 1024L * 1024L
    }
}
