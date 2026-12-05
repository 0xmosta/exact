package dev.exact.widgets

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Rect
import android.graphics.Region
import android.graphics.RegionIterator
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.BasicFileAttributes
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Handle-confined file reading and CSS length expression evaluation for widget rendering.
 * Production renders supply `Native.readConfined` (Rust `openat(..., O_NOFOLLOW)` + `fstat` regular-file check);
 * JVM unit tests default to [readConfinedJvm] (`NOFOLLOW_LINKS` single-channel bounded read).
 */
internal object WidgetAssets {
    /** Upper bound on a single confined raster file read (8 MiB, matching Rust `MAX_CONFINED_BYTES`). */
    const val MAX_RASTER_BYTES = 8L * 1024L * 1024L
    /** Maximum UTF-8 byte length of an `app:/` URI (matching Rust `exact_runner::storage::MAX_APP_PATH_BYTES`). */
    const val MAX_APP_PATH_BYTES = 4096

    /** Normalized tight bounding box of non-zero alpha pixels in a decoded raster, paired with its natural dimensions. */
    class OpaqueBounds(
        val natW: Float,
        val natH: Float,
        val minX: Float,
        val minY: Float,
        val maxX: Float,
        val maxY: Float,
    )

    fun computeDecoderTargetSize(
        natW: Int,
        natH: Int,
        targetW: Float,
        targetH: Float,
        fit: String,
        remaining: Long,
        maxDim: Int,
        bytesPerPixel: Long = 4L,
    ): Pair<Int, Int> {
        val bpp = bytesPerPixel.coerceAtLeast(1L)
        var w: Float
        var h: Float
        when (fit) {
            "cover" -> {
                val s = min(max(targetW / natW, targetH / natH), 1f)
                w = natW * s; h = natH * s
            }
            "fill" -> {
                w = min(targetW, natW.toFloat()); h = min(targetH, natH.toFloat())
            }
            "none" -> {
                w = natW.toFloat(); h = natH.toFloat()
            }
            else -> {
                val s = min(min(targetW / natW, targetH / natH), 1f)
                w = natW * s; h = natH * s
            }
        }
        val maxSide = maxDim.toFloat()
        if (w > maxSide || h > maxSide) {
            val shrink = min(maxSide / w, maxSide / h)
            w *= shrink; h *= shrink
        }
        val maxPixels = (remaining / bpp).coerceAtLeast(1L)
        val estBytes = w.toDouble() * h.toDouble() * bpp.toDouble()
        if (estBytes > remaining && estBytes > 0.0) {
            val shrink = sqrt(remaining.toDouble() / estBytes).toFloat()
            w *= shrink; h *= shrink
        }
        var outW = floor(w).toInt().coerceIn(1, maxDim)
        var outH = floor(h).toInt().coerceIn(1, maxDim)
        if (outW.toLong() * outH.toLong() > maxPixels) {
            val scale = sqrt(maxPixels.toDouble() / (outW.toDouble() * outH.toDouble()))
            if (outW >= outH) {
                outH = max(1, floor(outH * scale).toInt())
                outW = min(outW, (maxPixels / outH.toLong()).toInt()).coerceAtLeast(1)
            } else {
                outW = max(1, floor(outW * scale).toInt())
                outH = min(outH, (maxPixels / outW.toLong()).toInt()).coerceAtLeast(1)
            }
            while (outW.toLong() * outH.toLong() > maxPixels && (outW > 1 || outH > 1)) {
                if (outW >= outH && outW > 1) outW = max(1, (maxPixels / outH.toLong()).toInt())
                else if (outH > 1) outH = max(1, (maxPixels / outW.toLong()).toInt())
                else break
            }
        }
        return outW to outH
    }

    fun computeSampleSize(
        natW: Int,
        natH: Int,
        targetW: Float,
        targetH: Float,
        fit: String,
        remaining: Long,
        maxDim: Int,
    ): Int {
        if (remaining < 4L) return -1
        val maxW = if (fit == "none") min(natW, maxDim) else max(1, min(maxDim, ceil(targetW).toInt()))
        val maxH = if (fit == "none") min(natH, maxDim) else max(1, min(maxDim, ceil(targetH).toInt()))
        var sample = 1
        while (true) {
            val outW = max(1, natW / sample)
            val outH = max(1, natH / sample)
            val needsShrink = outW > maxDim || outH > maxDim || outW.toLong() * outH.toLong() * 4L > remaining ||
                (natW / (sample * 2) >= maxW && natH / (sample * 2) >= maxH)
            if (!needsShrink) return sample
            if (natW / (sample * 2) < 1 && natH / (sample * 2) < 1) break
            sample *= 2
        }
        val outW = max(1, natW / sample)
        val outH = max(1, natH / sample)
        return if (outW <= maxDim && outH <= maxDim && outW.toLong() * outH.toLong() * 4L <= remaining) sample else -1
    }

    @android.annotation.TargetApi(31)
    fun probeRasterOpaqueBounds(bytes: ByteArray, probeCap: Long, maxDim: Int): OpaqueBounds? {
        if (probeCap < 8L) return null
        var natW = 0
        var natH = 0
        val bmp = runCatching {
            val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                decoder.memorySizePolicy = ImageDecoder.MEMORY_POLICY_LOW_RAM
                natW = info.size.width
                natH = info.size.height
                if (natW > 0 && natH > 0) {
                    val (outW, outH) = computeDecoderTargetSize(
                        natW, natH, maxDim.toFloat(), maxDim.toFloat(), "contain", probeCap, maxDim, bytesPerPixel = 8L,
                    )
                    decoder.setTargetSize(outW, outH)
                }
            }
        }.getOrNull() ?: runCatching {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@runCatching null
            natW = bounds.outWidth
            natH = bounds.outHeight
            var sample = 1
            while ((natW / sample).coerceAtLeast(1).toLong() *
                (natH / sample).coerceAtLeast(1).toLong() * 4L > probeCap ||
                (natW / sample) > maxDim || (natH / sample) > maxDim
            ) {
                sample *= 2
            }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply {
                inSampleSize = sample
                inPreferredConfig = Bitmap.Config.ARGB_8888
            })
        }.getOrNull() ?: return null
        return try {
            val bw = bmp.width
            val bh = bmp.height
            if (bw <= 0 || bh <= 0) return null
            val nw = if (natW > 0) natW.toFloat() else bw.toFloat()
            val nh = if (natH > 0) natH.toFloat() else bh.toFloat()
            if (!bmp.hasAlpha()) return OpaqueBounds(nw, nh, 0f, 0f, 1f, 1f)
            var minX = bw; var minY = bh; var maxX = -1; var maxY = -1
            val row = IntArray(bw)
            for (y in 0 until bh) {
                bmp.getPixels(row, 0, bw, 0, y, bw, 1)
                for (x in 0 until bw) {
                    if ((row[x] ushr 24) != 0) {
                        if (x < minX) minX = x
                        if (x > maxX) maxX = x
                        if (y < minY) minY = y
                        if (y > maxY) maxY = y
                    }
                }
            }
            if (maxX < minX || maxY < minY) return null
            val padX = if (bw < natW) 1 else 0
            val padY = if (bh < natH) 1 else 0
            OpaqueBounds(
                nw, nh,
                (minX - padX).coerceAtLeast(0).toFloat() / bw,
                (minY - padY).coerceAtLeast(0).toFloat() / bh,
                (maxX + 1 + padX).coerceAtMost(bw).toFloat() / bw,
                (maxY + 1 + padY).coerceAtMost(bh).toFloat() / bh,
            )
        } finally {
            if (!bmp.isRecycled) bmp.recycle()
        }
    }

    /** Single-open `NOFOLLOW_LINKS` reader for JVM unit tests where `libexactcanvas.so` is not loaded. */
    fun readConfinedJvm(base: File, parts: List<String>): ByteArray? {
        if (parts.isEmpty() || parts.any { !isValidComponent(it) }) {
            return null
        }
        val basePath = base.toPath()
        if (runCatching { Files.isSymbolicLink(basePath) || !Files.isDirectory(basePath, LinkOption.NOFOLLOW_LINKS) }.getOrDefault(true)) {
            return null
        }
        var current = basePath
        for (seg in parts) {
            current = current.resolve(seg)
            if (runCatching { Files.isSymbolicLink(current) }.getOrDefault(true)) return null
        }
        val attrs = runCatching {
            Files.readAttributes(current, BasicFileAttributes::class.java, LinkOption.NOFOLLOW_LINKS)
        }.getOrNull() ?: return null
        if (!attrs.isRegularFile || attrs.isSymbolicLink || attrs.size() > MAX_RASTER_BYTES) return null
        return runCatching {
            Files.newByteChannel(current, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS).use { ch ->
                val out = ByteArrayOutputStream(attrs.size().toInt().coerceIn(0, 65_536))
                val buf = ByteBuffer.allocate(16 * 1024)
                var total = 0L
                while (true) {
                    buf.clear()
                    val n = ch.read(buf)
                    if (n <= 0) break
                    total += n
                    if (total > MAX_RASTER_BYTES) return null
                    out.write(buf.array(), 0, n)
                }
                out.toByteArray()
            }
        }.getOrNull()
    }

    fun readApkAssetBytes(context: Context, assetPath: String): ByteArray? {
        val clean = sanitizeRelativeAsset(assetPath) ?: return null
        // Only resolve inside the app's staged `app/` subtree so missing assets never hit unrelated APK root entries.
        val candidates = if (clean.startsWith("assets/")) {
            listOf("app/$clean")
        } else {
            listOf("app/assets/$clean", "app/$clean")
        }
        for (candidate in candidates) {
            val bytes = runCatching {
                context.assets.open(candidate).use { input -> readStreamBounded(input, MAX_RASTER_BYTES) }
            }.getOrNull()
            if (bytes != null) return bytes
        }
        return null
    }

    private fun toAsciiUpper(s: String): String {
        val sb = StringBuilder(s.length)
        for (ch in s) sb.append(if (ch in 'a'..'z') (ch.code - 32).toChar() else ch)
        return sb.toString()
    }

    /** Validate one path component under the shared `app:/` policy (`runner/src/storage.rs`, `WindowsPath::validate_component`). */
    fun isValidComponent(part: String): Boolean {
        if (part.isEmpty() || part == "." || part == "..") return false
        if (toAsciiUpper(part) == ".EXACT-STAGING") return false
        if (part.length > 255) return false
        if (part.endsWith('.') || part.endsWith(' ')) return false
        for (ch in part) {
            if (ch == '/' || ch == '\\' || ch == ':' || ch == '\u0000' ||
                ch == '*' || ch == '?' || ch == '"' || ch == '<' || ch == '>' || ch == '|' ||
                Character.isISOControl(ch)
            ) return false
        }
        val rawBase = part.substringBefore('.')
        val upper = toAsciiUpper(rawBase)
        if (upper == "CON" || upper == "PRN" || upper == "AUX" || upper == "NUL" || upper == "CLOCK$") return false
        if (upper.startsWith("COM") || upper.startsWith("LPT")) {
            val suffix = upper.substring(3)
            if (suffix == "1" || suffix == "2" || suffix == "3" || suffix == "4" ||
                suffix == "5" || suffix == "6" || suffix == "7" || suffix == "8" || suffix == "9" ||
                suffix == "\u00B9" || suffix == "\u00B2" || suffix == "\u00B3"
            ) return false
        }
        val trimmed = toAsciiUpper(rawBase.trimEnd(' '))
        if (trimmed == "CONIN$" || trimmed == "CONOUT$") return false
        return true
    }

    fun sanitizeRelativeAsset(src: String): String? {
        val cleaned = src.trimStart('/')
        if (cleaned.isEmpty() || cleaned.contains('\u0000') || cleaned.contains('\\')) return null
        val parts = cleaned.split('/')
        if (parts.any { !isValidComponent(it) }) return null
        return cleaned
    }

    fun isSafeAppId(id: String): Boolean =
        id.isNotEmpty() && id != "." && id != ".." && !id.startsWith('.') && !id.contains("..") &&
            id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '.' || it == '-' || it == '_' }

    private fun readStreamBounded(input: InputStream, maxBytes: Long): ByteArray? {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(16 * 1024)
        var total = 0L
        while (true) {
            val n = input.read(buf)
            if (n <= 0) break
            total += n
            if (total > maxBytes) return null
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }

    /** Evaluate a resolved CSS math expression (`calc`/`min`/`max`/`clamp`, `+`, `-`, `*`, `/`, `%`, `px`) at [basis]. */
    fun evalLengthExpr(expr: String, basis: Float): Float? = ExprParser(expr, basis).parse()

    private class ExprParser(private val expr: String, private val basis: Float) {
        private var pos = 0
        private val len = expr.length

        fun parse(): Float? {
            val result = parseExpr() ?: return null
            skipWs()
            if (pos != len || !result.isFinite()) return null
            return result.toFloat()
        }

        private fun skipWs() { while (pos < len && expr[pos].isWhitespace()) pos++ }
        private fun peek(): Char? { skipWs(); return if (pos < len) expr[pos] else null }

        private fun parseExpr(): Double? {
            var left = parseTerm() ?: return null
            while (true) {
                when (peek()) {
                    '+' -> { pos++; val r = parseTerm() ?: return null; left += r }
                    '-' -> { pos++; val r = parseTerm() ?: return null; left -= r }
                    else -> return left
                }
            }
        }

        private fun parseTerm(): Double? {
            var left = parseUnary() ?: return null
            while (true) {
                when (peek()) {
                    '*' -> { pos++; val r = parseUnary() ?: return null; left *= r }
                    '/' -> { pos++; val r = parseUnary() ?: return null; if (r == 0.0) return null; left /= r }
                    else -> return left
                }
            }
        }

        private fun parseUnary(): Double? = when (peek()) {
            '+' -> { pos++; parseUnary() }
            '-' -> { pos++; parseUnary()?.let { -it } }
            else -> parseAtom()
        }

        private fun parseArgs(): List<Double>? {
            if (peek() != '(') return null
            pos++
            val args = ArrayList<Double>()
            while (true) {
                args.add(parseExpr() ?: return null)
                when (peek()) {
                    ',' -> pos++
                    ')' -> { pos++; return args }
                    else -> return null
                }
            }
        }

        private fun parseClampArgs(): List<Double?>? {
            if (peek() != '(') return null
            pos++
            val args = ArrayList<Double?>(3)
            while (true) {
                skipWs()
                val isNone = pos + 4 <= len && expr.substring(pos, pos + 4).equals("none", ignoreCase = true) &&
                    (pos + 4 == len || !(expr[pos + 4].isLetterOrDigit() || expr[pos + 4] == '-'))
                if (isNone) {
                    pos += 4
                    args.add(null)
                } else {
                    args.add(parseExpr() ?: return null)
                }
                when (peek()) {
                    ',' -> pos++
                    ')' -> { pos++; return args }
                    else -> return null
                }
            }
        }

        private fun parseAtom(): Double? {
            val ch = peek() ?: return null
            if (ch == '(') {
                pos++
                val v = parseExpr() ?: return null
                if (peek() != ')') return null
                pos++
                return v
            }
            if (ch.isLetter()) {
                val start = pos
                while (pos < len && (expr[pos].isLetterOrDigit() || expr[pos] == '-')) pos++
                val fn = expr.substring(start, pos).lowercase()
                if (fn == "clamp") {
                    val args = parseClampArgs() ?: return null
                    if (args.size != 3) return null
                    val mid = args[1] ?: return null
                    val lo = args[0]
                    val hi = args[2]
                    val boundedHi = if (hi != null) min(mid, hi) else mid
                    return if (lo != null) max(lo, boundedHi) else boundedHi
                }
                val args = parseArgs() ?: return null
                return when (fn) {
                    "calc" -> args.singleOrNull()
                    "min" -> args.minOrNull()
                    "max" -> args.maxOrNull()
                    else -> null
                }
            }
            val start = pos
            while (pos < len && (expr[pos].isDigit() || expr[pos] == '.' || expr[pos] == 'e' || expr[pos] == 'E' ||
                    ((expr[pos] == '+' || expr[pos] == '-') && pos > start && (expr[pos - 1] == 'e' || expr[pos - 1] == 'E')))) {
                pos++
            }
            if (pos == start) return null
            val num = expr.substring(start, pos).toDoubleOrNull() ?: return null
            return when {
                pos < len && expr[pos] == '%' -> { pos++; num * basis.toDouble() / 100.0 }
                pos + 1 < len && expr.substring(pos, pos + 2).equals("px", ignoreCase = true) -> { pos += 2; num }
                else -> num
            }
        }
    }

    /** Largest axis-aligned rectangle wholly contained inside [region], so cut-away clip corners never accept taps. */
    fun largestInscribedRect(region: Region): Rect? {
        if (region.isEmpty) return null
        if (region.isRect) return region.bounds
        val bands = ArrayList<Pair<Pair<Int, Int>, MutableList<Pair<Int, Int>>>>()
        val iter = RegionIterator(region)
        val r = Rect()
        while (iter.next(r)) {
            if (r.isEmpty) continue
            val last = bands.lastOrNull()
            if (last != null && last.first.first == r.top && last.first.second == r.bottom) {
                last.second.add(r.left to r.right)
            } else {
                bands.add((r.top to r.bottom) to mutableListOf(r.left to r.right))
            }
        }
        var bestArea = 0L
        var best: Rect? = null
        for (i in bands.indices) {
            val top = bands[i].first.first
            for ((initL, initR) in bands[i].second) {
                var curL = initL
                var curR = initR
                var prevBottom = top
                for (j in i until bands.size) {
                    val (bTop, bBot) = bands[j].first
                    if (j > i && bTop != prevBottom) break
                    var bestSegL = 0
                    var bestSegR = 0
                    for ((sl, sr) in bands[j].second) {
                        val nl = maxOf(curL, sl)
                        val nr = minOf(curR, sr)
                        if (nr - nl > bestSegR - bestSegL) {
                            bestSegL = nl
                            bestSegR = nr
                        }
                    }
                    if (bestSegR <= bestSegL) break
                    curL = bestSegL
                    curR = bestSegR
                    prevBottom = bBot
                    val area = (curR - curL).toLong() * (bBot - top).toLong()
                    if (area > bestArea) {
                        bestArea = area
                        best = Rect(curL, top, curR, bBot)
                    }
                }
            }
        }
        return best
    }

    /** Whether two adjacent runs have a horizontal gap from an inline image box. */
    fun hasInlineGap(prev: Run, next: Run): Boolean =
        next.x - (prev.x + prev.width) > 0.5f || prev.x - (next.x + next.width) > 0.5f

    /** Build accessible text for [lines] excluding `aria-hidden` and keyguard-redacted runs, interleaving any
     * inline box descriptions at their logical position on each line (using snapshot run indices when present so
     * mixed-direction bidi runs stay in source order, else geometric order). */
    fun accessibleLinesText(
        lines: List<Line>,
        keyguard: Boolean,
        nodePublic: Boolean,
        inlineImages: List<Pair<Node, String>> = emptyList(),
        consumed: MutableSet<Node>? = null,
    ): String? {
        if (lines.isEmpty()) return null
        val allLinesHaveRuns = lines.all { l -> l.runs.isNotEmpty() && l.runs.all { it.runIndex != null } }
        if (inlineImages.isNotEmpty() && allLinesHaveRuns && inlineImages.all { it.first.inlineRun != null }) {
            // Every run and inline box carries its logical source index: merge globally in run-index order so
            // mixed bidi, negative margins, and consecutive wrapped inline boxes never reorder out of source order.
            val sortedImgs = inlineImages.sortedBy { it.first.inlineRun!! }
            sortedImgs.forEach { (img, _) -> consumed?.add(img) }
            val sb = StringBuilder()
            var imgIdx = 0
            for (line in lines) {
                var prevRun: Run? = null
                var lastWasImage = false
                for (run in line.runs) {
                    while (imgIdx < sortedImgs.size && sortedImgs[imgIdx].first.inlineRun!! < run.runIndex!!) {
                        val desc = sortedImgs[imgIdx++].second.trim()
                        if (desc.isNotEmpty()) {
                            if (sb.isNotEmpty() && !sb.last().isWhitespace()) sb.append(' ')
                            sb.append(desc)
                            lastWasImage = true
                        }
                    }
                    if (run.hidden || run.isRedacted(keyguard, nodePublic)) continue
                    val chunk = if (run.spoken != null) run.spoken else {
                        val a = run.start.coerceIn(0, line.text.length)
                        val b = run.end.coerceIn(a, line.text.length)
                        if (a < b) line.text.substring(a, b) else ""
                    }
                    if (chunk.isNotEmpty()) {
                        val needsSpace = lastWasImage ||
                            prevRun == null ||
                            run.start > prevRun.end ||
                            hasInlineGap(prevRun, run)
                        if (needsSpace && sb.isNotEmpty() && !sb.last().isWhitespace() && !chunk.first().isWhitespace()) {
                            sb.append(' ')
                        }
                        sb.append(chunk)
                        lastWasImage = false
                    }
                    prevRun = run
                }
            }
            while (imgIdx < sortedImgs.size) {
                val desc = sortedImgs[imgIdx++].second.trim()
                if (desc.isNotEmpty()) {
                    if (sb.isNotEmpty() && !sb.last().isWhitespace()) sb.append(' ')
                    sb.append(desc)
                }
            }
            return sb.toString().replace(Regex("\\s+"), " ").trim().ifEmpty { null }
        }
        val byLine = Array(lines.size) { mutableListOf<Pair<Node, String>>() }
        val betweenLines = Array(lines.size + 1) { mutableListOf<Pair<Node, String>>() }
        val lineMinRun = if (allLinesHaveRuns) IntArray(lines.size) { i -> lines[i].runs.minOf { it.runIndex!! } } else null
        val lineMaxRun = if (allLinesHaveRuns) IntArray(lines.size) { i -> lines[i].runs.maxOf { it.runIndex!! } } else null
        for (pair in inlineImages) {
            val img = pair.first
            val targetRun = img.inlineRun
            val bracketedIdx = if (targetRun != null && lineMinRun != null && lineMaxRun != null) {
                lines.indices.firstOrNull { i -> targetRun > lineMinRun[i] && targetRun < lineMaxRun[i] } ?: -1
            } else -1
            if (bracketedIdx >= 0) {
                byLine[bracketedIdx].add(pair)
                consumed?.add(img)
                continue
            }
            val top = img.y
            val bottom = img.y + img.height
            var bestIdx = -1
            var bestOverlap = minOf(0.5f, img.height * 0.5f)
            for (i in lines.indices) {
                if (targetRun != null && lineMinRun != null && lineMaxRun != null) {
                    if (i > 0 && targetRun < lineMaxRun[i - 1]) continue
                    if (i < lines.lastIndex && targetRun > lineMinRun[i + 1]) continue
                }
                val l = lines[i]
                val overlap = minOf(bottom, l.top + l.height) - maxOf(top, l.top)
                if (overlap > bestOverlap) {
                    bestOverlap = overlap
                    bestIdx = i
                }
            }
            if (bestIdx >= 0) {
                byLine[bestIdx].add(pair)
            } else {
                val slot = if (targetRun != null && lineMinRun != null) {
                    lines.indexOfFirst { l -> l.runs.any { it.runIndex != null && it.runIndex > targetRun } }
                        .let { if (it >= 0) it else lines.size }
                } else {
                    val cy = img.y + img.height / 2f
                    lines.indexOfFirst { l -> cy < l.top + l.height / 2f }
                        .let { if (it >= 0) it else lines.size }
                }
                betweenLines[slot].add(pair)
            }
            consumed?.add(img)
        }
        val rtlFallback = lines.first().rtl
        val lineTexts = ArrayList<String>(lines.size + inlineImages.size)
        fun emitSlot(slot: MutableList<Pair<Node, String>>) {
            if (slot.isEmpty()) return
            if (slot.all { it.first.inlineRun != null }) {
                slot.sortBy { it.first.inlineRun!! }
            } else {
                slot.sortWith(compareBy({ it.first.y }, { (img, _) -> if (rtlFallback) -(img.x + img.width / 2f) else img.x + img.width / 2f }))
            }
            for ((_, desc) in slot) {
                val t = desc.trim()
                if (t.isNotEmpty()) lineTexts.add(t)
            }
        }
        for (i in lines.indices) {
            emitSlot(betweenLines[i])
            val line = lines[i]
            val useLogical = byLine[i].all { it.first.inlineRun != null } && line.runs.all { it.runIndex != null }
            val lineImgs = byLine[i].apply {
                if (useLogical) sortBy { it.first.inlineRun!! }
                else sortBy { (img, _) -> if (line.rtl) -(img.x + img.width / 2f) else img.x + img.width / 2f }
            }
            if (line.runs.isEmpty()) {
                val seg = buildList {
                    if (!keyguard || nodePublic) line.text.trim().takeIf { it.isNotEmpty() }?.let(::add)
                    lineImgs.forEach { (_, d) -> add(d) }
                }.joinToString(" ").trim()
                if (seg.isNotEmpty()) lineTexts.add(seg)
                continue
            }
            val sb = StringBuilder()
            var imgIdx = 0
            var prevRun: Run? = null
            var lastWasImage = false
            for (run in line.runs) {
                val runCx = run.x + run.width / 2f
                while (imgIdx < lineImgs.size) {
                    val (img, desc) = lineImgs[imgIdx]
                    val before = if (useLogical) {
                        img.inlineRun!! < run.runIndex!!
                    } else {
                        val cx = img.x + img.width / 2f
                        if (line.rtl) cx > runCx else cx < runCx
                    }
                    if (!before) break
                    if (sb.isNotEmpty() && !sb.last().isWhitespace()) sb.append(' ')
                    sb.append(desc)
                    lastWasImage = true
                    imgIdx++
                }
                if (run.hidden || run.isRedacted(keyguard, nodePublic)) continue
                val chunk = if (run.spoken != null) run.spoken else {
                    val a = run.start.coerceIn(0, line.text.length)
                    val b = run.end.coerceIn(a, line.text.length)
                    if (a < b) line.text.substring(a, b) else ""
                }
                if (chunk.isNotEmpty()) {
                    val needsSpace = lastWasImage ||
                        (prevRun != null && (run.start > prevRun.end || hasInlineGap(prevRun, run)))
                    if (needsSpace && sb.isNotEmpty() && !sb.last().isWhitespace() && !chunk.first().isWhitespace()) {
                        sb.append(' ')
                    }
                    sb.append(chunk)
                    lastWasImage = false
                }
                prevRun = run
            }
            while (imgIdx < lineImgs.size) {
                if (sb.isNotEmpty() && !sb.last().isWhitespace()) sb.append(' ')
                sb.append(lineImgs[imgIdx++].second)
            }
            val t = sb.toString().trim()
            if (t.isNotEmpty()) lineTexts.add(t)
        }
        emitSlot(betweenLines[lines.size])
        return lineTexts.joinToString(" ").replace(Regex("\\s+"), " ").trim().ifEmpty { null }
    }
}
