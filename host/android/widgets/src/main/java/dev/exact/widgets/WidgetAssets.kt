package dev.exact.widgets

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Rect
import android.graphics.Region
import android.graphics.RegionIterator
import android.net.Uri
import android.os.Parcel
import android.os.SystemClock
import android.util.Log
import android.util.SizeF
import android.widget.RemoteViews
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.BasicFileAttributes
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.ceil
import kotlin.math.floor
import org.json.JSONObject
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

    /** JVM-side signed OTA roster + SHA-256 verification mirroring Rust `read_verified_ota_asset` for unit tests. */
    fun readVerifiedOtaAssetJvm(genDir: File, rel: String): Painter.OtaAssetResult {
        val cleaned = sanitizeRelativeAsset(rel) ?: return Painter.OtaAssetResult.IntegrityError
        val entryDir = genDir.parentFile ?: return Painter.OtaAssetResult.IntegrityError
        val envRaw = readConfinedJvm(entryDir, listOf("exact.json")) ?: return Painter.OtaAssetResult.IntegrityError
        val envJson = runCatching { JSONObject(envRaw.decodeToString()) }.getOrNull() ?: return Painter.OtaAssetResult.IntegrityError
        val idxObj = envJson.optJSONObject("assets") ?: return Painter.OtaAssetResult.IntegrityError
        val idxSha = idxObj.optString("sha256")
        val idxBytes = idxObj.optLong("bytes", -1L)
        val idxCount = idxObj.optInt("count", -1)
        if (idxSha.length != 64 || idxBytes <= 0L || idxBytes > (4L shl 20) || idxCount < 0) return Painter.OtaAssetResult.IntegrityError
        val idxRaw = readConfinedJvm(entryDir, listOf("assets.json")) ?: return Painter.OtaAssetResult.IntegrityError
        if (idxRaw.size.toLong() != idxBytes || sha256Hex(idxRaw) != idxSha) return Painter.OtaAssetResult.IntegrityError
        val idxJson = runCatching { JSONObject(idxRaw.decodeToString()) }.getOrNull() ?: return Painter.OtaAssetResult.IntegrityError
        val list = idxJson.optJSONArray("assets") ?: return Painter.OtaAssetResult.IntegrityError
        if (list.length() != idxCount) return Painter.OtaAssetResult.IntegrityError
        for (i in 0 until list.length()) {
            val item = list.optJSONObject(i) ?: continue
            if (item.optString("name") != cleaned) continue
            val expectedSha = item.optString("sha256")
            val expectedBytes = item.optLong("bytes", -1L)
            if (expectedSha.length != 64 || expectedBytes < 0L || expectedBytes > MAX_RASTER_BYTES) return Painter.OtaAssetResult.IntegrityError
            val bytes = readConfinedJvm(genDir, cleaned.split('/')) ?: return Painter.OtaAssetResult.IntegrityError
            if (bytes.size.toLong() != expectedBytes || sha256Hex(bytes) != expectedSha) return Painter.OtaAssetResult.IntegrityError
            return Painter.OtaAssetResult.Bytes(bytes)
        }
        return Painter.OtaAssetResult.Tombstone
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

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

    /** Whether [node] or any descendant contains private/redacted content on keyguard. */
    fun hasPrivateNode(node: Node, inheritedPublic: Boolean = false): Boolean {
        val isPublic = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> inheritedPublic
        }
        if (!isPublic) return true
        if (node.lines.any { line -> line.runs.any { it.isRedacted(keyguard = true, nodePublic = isPublic) } }) return true
        return node.children.any { hasPrivateNode(it, isPublic) }
    }

    /** The earliest instant a countdown, relative time, or interval progress in [node] changes by itself (D6). */
    fun changes(node: Node, now: Double, inComposite: Boolean = false, depth: Int = 0): Double? {
        val composite = inComposite || node.clipPath != null || (node.clip && !node.hasUniformRoundCorners()) ||
            node.opacity < 1f || (depth >= Inflater.MAX_DEPTH && (node.clip || node.href != null))
        val nextDepth = when {
            depth == 0 -> if (node.clip) 2 else 1
            node.clip || node.href != null -> depth + 1
            else -> depth
        }
        val intervalNext = node.progress?.let { p ->
            val start = p.start
            val end = p.end
            if (start != null && end != null && end > start && end > now) {
                if (now < start) start
                else minOf(end, now + maxOf(30_000.0, (end - start) / 20.0))
            } else null
        }
        val timeNext = node.time?.let { t ->
            when {
                t.format == "countdown" && t.datetime > now ->
                    if (composite) minOf(t.datetime, now + 60_000.0) else t.datetime
                t.format == "timer" && composite -> now + 60_000.0
                t.format == "relative" -> now + 60_000.0
                else -> null
            }
        }
        return listOfNotNull(
            timeNext,
            intervalNext,
            node.children.mapNotNull { changes(it, now, composite, nextDepth) }.minOrNull(),
        ).minOrNull()
    }

    /** Inflate all size variants, stepping bitmap scale down if the combined parcel or total bitmap memory exceeds limits. */
    @android.annotation.TargetApi(31)
    fun inflateWithinBudget(
        context: Context,
        links: Links,
        now: Double,
        elapsed: Long,
        appId: String?,
        sizes: List<SizeF>,
        roots: List<Node>,
        maxBytes: Int,
        maxBitmapBytes: Long,
        assetRoots: List<File> = emptyList(),
        keyguard: Boolean = false,
        allowAppStorage: Boolean = true,
        confinedReader: (File, List<String>) -> ByteArray? = ::readConfinedJvm,
        otaAssetReader: (File, String) -> Painter.OtaAssetResult = { _, _ -> Painter.OtaAssetResult.IntegrityError },
        otaIntegrityFailed: AtomicBoolean? = null,
        broadcastDeadline: Long = Long.MAX_VALUE,
        timedOut: AtomicBoolean? = null,
    ): RemoteViews? {
        val density = context.resources.displayMetrics.density
        val start = density.coerceAtMost(3f)
        val scales = buildList {
            add(start)
            for (step in floatArrayOf(2f, 1.5f, 1f, 0.75f, 0.5f)) {
                if (step < start - 0.05f) add(step)
            }
        }
        for (scale in scales) {
            if (broadcastDeadline != Long.MAX_VALUE && SystemClock.elapsedRealtime() >= broadcastDeadline) {
                timedOut?.set(true)
                return null
            }
            val budget = Painter.Budget(maxBitmapBytes)
            val variants = LinkedHashMap<SizeF, RemoteViews>()
            for (i in roots.indices) {
                if (broadcastDeadline != Long.MAX_VALUE && SystemClock.elapsedRealtime() >= broadcastDeadline) {
                    budget.otaTimedOut = true
                    break
                }
                variants[sizes[i]] = Inflater(
                    context, links, now, elapsed,
                    bitmapScale = scale, appId = appId, assetRoots = assetRoots, bitmapBudget = budget,
                    keyguard = keyguard, allowAppStorage = allowAppStorage,
                    confinedReader = confinedReader, otaAssetReader = otaAssetReader,
                ).widget(roots[i], Widgets.INSET, sizes[i])
                if (budget.otaIntegrityFailed || budget.otaTimedOut || budget.overflowed) break
            }
            if (budget.otaTimedOut) {
                timedOut?.set(true)
                budget.recycleAll()
                return null
            }
            if (budget.otaIntegrityFailed) {
                otaIntegrityFailed?.set(true)
                budget.recycleAll()
                return null
            }
            if (!budget.overflowed && variants.size == roots.size) {
                val views = if (variants.size == 1) variants.values.first() else RemoteViews(variants)
                if (budget.totalBytes <= maxBitmapBytes && parcelBytes(views) <= maxBytes) return views
            }
            budget.recycleAll()
        }
        return null
    }

    fun parcelBytes(views: RemoteViews): Int =
        Parcel.obtain().let { p -> views.writeToParcel(p, 0); p.dataSize().also { p.recycle() } }

    /** The placement's sizes in dp (`OPTION_APPWIDGET_SIZES`, else the portrait and landscape sizes), at most 16. */
    fun sizes(manager: AppWidgetManager, id: Int): List<SizeF> {
        val options = manager.getAppWidgetOptions(id)
        @Suppress("DEPRECATION")
        val listed = options.getParcelableArrayList<SizeF>(AppWidgetManager.OPTION_APPWIDGET_SIZES).orEmpty()
        if (listed.isNotEmpty()) return listed.distinct().take(16)
        val minW = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH)
        val maxW = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH)
        val minH = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT)
        val maxH = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT)
        if (minW == 0 || minH == 0) return listOf(SizeF(110f, 110f))
        return listOf(SizeF(minW.toFloat(), maxH.toFloat()), SizeF(maxW.toFloat(), minH.toFloat())).distinct()
    }

    /** A placement's taps (D6): built-in widget actions or app links, each uniquely identified so PendingIntents never collide. */
    fun links(context: Context, kind: String, provider: String, id: Int): Links = object : Links {
        private fun activity(data: Uri?, identifier: String): PendingIntent {
            val intent = Intent(Intent.ACTION_VIEW)
                .setClassName(context, "dev.exact.app.MainActivity")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .setIdentifier(identifier)
            if (data != null) intent.data = data else intent.action = Intent.ACTION_MAIN
            return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }

        override fun open() = activity(null, "exact-widget:$kind:$id:open")

        override fun link(href: String, index: Int): PendingIntent = when (href) {
            "exact-widget:refresh" -> {
                val intent = Intent(Provider.ACTION_FORCE_REFRESH)
                    .setClassName(context, provider)
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, intArrayOf(id))
                    .setIdentifier("exact-widget:$kind:$id:$index:refresh")
                PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            }
            "exact-widget:configure" -> {
                val intent = Intent(context, Configure::class.java)
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    .setIdentifier("exact-widget:$kind:$id:$index:configure")
                PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            }
            else -> activity(Uri.parse(href), "exact-widget:$kind:$id:$index:$href")
        }
    }

    fun alarmIntent(context: Context, kind: String, provider: String, forceRefresh: Boolean = false): PendingIntent {
        val intent = Intent(Provider.ACTION_TICK)
            .setClassName(context, provider)
            .setData(Uri.parse("exact-widget:$kind"))
            .putExtra(Provider.EXTRA_FORCE_REFRESH, forceRefresh)
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    fun previewRetryIntent(context: Context, kind: String, provider: String): PendingIntent {
        val intent = Intent(Provider.ACTION_REFRESH_PREVIEWS)
            .setClassName(context, provider)
            .setData(Uri.parse("exact-widget-preview:$kind"))
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    fun restoreRetryIntent(
        context: Context,
        provider: String,
        token: String,
        old: IntArray? = null,
        new: IntArray? = null,
        forget: IntArray? = null,
        create: Boolean = true,
    ): PendingIntent? {
        val intent = Intent(Provider.ACTION_RESTORE_RETRY)
            .setClassName(context, provider)
            .setData(Uri.parse("exact-widget-restore:$token"))
            .putExtra(Provider.EXTRA_RESTORE_TOKEN, token)
        if (old != null && new != null) {
            intent.putExtra(Provider.EXTRA_OLD_IDS, old)
            intent.putExtra(Provider.EXTRA_NEW_IDS, new)
        }
        if (forget != null) {
            intent.putExtra(Provider.EXTRA_FORGET_IDS, forget)
        }
        val flags = PendingIntent.FLAG_IMMUTABLE or
            if (create) PendingIntent.FLAG_UPDATE_CURRENT else PendingIntent.FLAG_NO_CREATE
        return PendingIntent.getBroadcast(context, 0, intent, flags)
    }

    fun scheduleRestoreRetry(
        context: Context,
        provider: String,
        token: String,
        atMs: Long,
        old: IntArray? = null,
        new: IntArray? = null,
        forget: IntArray? = null,
    ): Boolean = runCatching {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return false
        val pi = restoreRetryIntent(context, provider, token, old, new, forget, create = true) ?: return false
        alarms.set(AlarmManager.RTC, atMs, pi)
        true
    }.getOrDefault(false)

    /**
     * Strict RFC 8259 recursive-descent JSON validator for app-private restore ledgers.
     * Rejects every non-standard construct Android's lenient `JSONTokener` accepts: block/line comments,
     * single-quoted strings, unquoted keys/identifiers, `;` separators, trailing commas, leading-zero/octal numbers
     * (`010`), malformed escapes (`\q`), unescaped control chars (`< 0x20`), concatenated tokens, and trailing junk.
     */
    fun isStrictRfc8259Array(raw: String): Boolean {
        val n = raw.length
        var i = 0
        fun skipWs() {
            while (i < n && (raw[i] == ' ' || raw[i] == '\t' || raw[i] == '\r' || raw[i] == '\n')) i++
        }
        fun isHex(c: Char): Boolean = c in '0'..'9' || c in 'a'..'f' || c in 'A'..'F'
        fun parseString(): Boolean {
            if (i >= n || raw[i] != '"') return false
            i++
            while (i < n) {
                val c = raw[i]
                if (c < ' ') return false
                if (c == '"') { i++; return true }
                if (c == '\\') {
                    i++
                    if (i >= n) return false
                    when (raw[i]) {
                        '"', '\\', '/', 'b', 'f', 'n', 'r', 't' -> i++
                        'u' -> {
                            i++
                            if (i + 4 > n || !isHex(raw[i]) || !isHex(raw[i + 1]) || !isHex(raw[i + 2]) || !isHex(raw[i + 3])) return false
                            i += 4
                        }
                        else -> return false
                    }
                } else {
                    i++
                }
            }
            return false
        }
        fun parseNumber(): Boolean {
            if (i < n && raw[i] == '-') i++
            if (i >= n) return false
            when (raw[i]) {
                '0' -> {
                    i++
                    if (i < n && raw[i] in '0'..'9') return false // Reject leading-zero / octal numbers like 010.
                }
                in '1'..'9' -> {
                    i++
                    while (i < n && raw[i] in '0'..'9') i++
                }
                else -> return false
            }
            if (i < n && raw[i] == '.') {
                i++
                if (i >= n || raw[i] !in '0'..'9') return false
                while (i < n && raw[i] in '0'..'9') i++
            }
            if (i < n && (raw[i] == 'e' || raw[i] == 'E')) {
                i++
                if (i < n && (raw[i] == '+' || raw[i] == '-')) i++
                if (i >= n || raw[i] !in '0'..'9') return false
                while (i < n && raw[i] in '0'..'9') i++
            }
            return true
        }
        fun parseValue(depth: Int): Boolean {
            if (depth > 16) return false
            skipWs()
            if (i >= n) return false
            when (raw[i]) {
                '[' -> {
                    i++
                    skipWs()
                    if (i < n && raw[i] == ']') { i++; return true }
                    while (true) {
                        if (!parseValue(depth + 1)) return false
                        skipWs()
                        if (i >= n) return false
                        when (raw[i]) {
                            ',' -> i++
                            ']' -> { i++; return true }
                            else -> return false
                        }
                    }
                }
                '{' -> {
                    i++
                    skipWs()
                    if (i < n && raw[i] == '}') { i++; return true }
                    while (true) {
                        skipWs()
                        if (!parseString()) return false
                        skipWs()
                        if (i >= n || raw[i] != ':') return false
                        i++
                        if (!parseValue(depth + 1)) return false
                        skipWs()
                        if (i >= n) return false
                        when (raw[i]) {
                            ',' -> i++
                            '}' -> { i++; return true }
                            else -> return false
                        }
                    }
                }
                '"' -> return parseString()
                '-', in '0'..'9' -> return parseNumber()
                't' -> return if (raw.startsWith("true", i)) { i += 4; true } else false
                'f' -> return if (raw.startsWith("false", i)) { i += 5; true } else false
                'n' -> return if (raw.startsWith("null", i)) { i += 4; true } else false
                else -> return false
            }
        }
        skipWs()
        if (i >= n || raw[i] != '[') return false
        if (!parseValue(0)) return false
        skipWs()
        return i == n
    }

    val nativeConfinedReader: (File, List<String>) -> ByteArray? = { base, parts ->
        Native.readConfined(base.absolutePath.toByteArray(), parts.joinToString("/").toByteArray())
    }

    fun nativeOtaAssetReader(
        gen: Store.DeliveredGeneration?,
        broadcastDeadline: Long = Long.MAX_VALUE,
    ): (File, String) -> Painter.OtaAssetResult =
        if (gen == null) {
            { _, _ -> Painter.OtaAssetResult.IntegrityError }
        } else {
            { _, rel ->
                val remaining = if (broadcastDeadline == Long.MAX_VALUE) 4_000L else broadcastDeadline - SystemClock.elapsedRealtime()
                if (remaining <= 0L) {
                    Painter.OtaAssetResult.TimedOut
                } else {
                    val raw = Native.readDeliveredAsset(
                        gen.base.absolutePath.toByteArray(),
                        gen.rel.toByteArray(),
                        rel.toByteArray(),
                        remaining.coerceAtMost(4_000L),
                    )
                    when {
                        raw == null || raw.isEmpty() -> Painter.OtaAssetResult.IntegrityError
                        raw[0] == 2.toByte() -> Painter.OtaAssetResult.TimedOut
                        raw[0] == 1.toByte() -> Painter.OtaAssetResult.Tombstone
                        raw[0] == 0.toByte() -> Painter.OtaAssetResult.Bytes(raw.copyOfRange(1, raw.size))
                        else -> Painter.OtaAssetResult.IntegrityError
                    }
                }
            }
        }

    fun cancelRestoreRetry(context: Context, provider: String, token: String) {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        val pi = restoreRetryIntent(context, provider, token, create = false) ?: return
        alarms.cancel(pi)
        pi.cancel()
    }

    /**
     * Non-destructively check whether any installed provider in this package currently has an active
     * `ACTION_RESTORE_RETRY` PendingIntent for [token] using `FLAG_NO_CREATE`. Returns `Pair(ipcOk, hasActive)` so
     * eviction can durably persist a refresh obligation before cancelling an active candidate.
     */
    fun hasRestoreRetryAll(context: Context, token: String): Pair<Boolean, Boolean> {
        val manager = runCatching { AppWidgetManager.getInstance(context) }.getOrNull() ?: return false to false
        val providers = runCatching {
            manager.getInstalledProvidersForPackage(context.packageName, null)
        }.getOrNull() ?: return false to false
        for (info in providers) {
            val pi = runCatching {
                restoreRetryIntent(context, info.provider.className, token, create = false)
            }.getOrElse { return false to false }
            if (pi != null) return true to true
        }
        return true to false
    }

    /**
     * Cancel any armed `ACTION_RESTORE_RETRY` alarm and PendingIntent for [token] across every installed provider in
     * this package using `FLAG_NO_CREATE`. Returns `Pair(ipcOk, hadActive)` so eviction never drops a completed token
     * while a matching payload alarm could still fire or IPC failed.
     */
    fun cancelRestoreRetryAll(context: Context, token: String): Pair<Boolean, Boolean> {
        val alarms = runCatching { context.getSystemService(AlarmManager::class.java) }.getOrNull() ?: return false to false
        val manager = runCatching { AppWidgetManager.getInstance(context) }.getOrNull() ?: return false to false
        val providers = runCatching {
            manager.getInstalledProvidersForPackage(context.packageName, null)
        }.getOrNull() ?: return false to false
        var hadActive = false
        for (info in providers) {
            val ok = runCatching {
                val pi = restoreRetryIntent(context, info.provider.className, token, create = false) ?: return@runCatching
                hadActive = true
                alarms.cancel(pi)
                pi.cancel()
            }.isSuccess
            if (!ok) return false to hadActive
        }
        return true to hadActive
    }

    data class AlarmPlan(
        val retryState: Store.RetryState?,
        val triggerAt: Double,
        val forceRefresh: Boolean,
    )

    /**
     * Compute the next RetryState and AlarmManager trigger time for a completed `Widgets.run` pass.
     * Evaluates every candidate due, instant, and timeline against [finishNow] so a passing deadline never hides a
     * later future sibling deadline, and preserves an upcoming `prevRetry.retryAt` across partial resizes (both
     * successful and timed-out) so repeated partial resizes cannot postpone deferred catch-up.
     */
    fun planRunAlarm(
        prevRetry: Store.RetryState,
        isPartial: Boolean,
        effectiveRefresh: Boolean,
        usedShortRetry: Boolean,
        forceRefreshRetry: Boolean,
        remainingDeferred: Set<Int>,
        candidateDues: List<Double>,
        candidateInstants: List<Double>,
        candidateTimelines: List<Timeline>,
        finishNow: Double,
        shortRetryAt: (Store.RetryState) -> Pair<Double, Int>,
        approach: (Double, Double) -> Double,
    ): AlarmPlan {
        val keepForceRefresh = forceRefreshRetry || (prevRetry.forceRefresh && (isPartial || usedShortRetry || !effectiveRefresh))
        val prevRetryAt = prevRetry.retryAt.takeIf { it.isFinite() && it > 0.0 }
        val (nextRetryState, retryFloor) = when {
            usedShortRetry -> {
                if (isPartial && prevRetryAt != null) {
                    prevRetry.copy(deferred = remainingDeferred, forceRefresh = keepForceRefresh, retryAt = prevRetryAt) to maxOf(finishNow, prevRetryAt)
                } else {
                    val (retryAt, nextAttempt) = shortRetryAt(prevRetry)
                    Store.RetryState(nextAttempt, remainingDeferred, keepForceRefresh, retryAt) to retryAt
                }
            }
            remainingDeferred.isNotEmpty() || keepForceRefresh -> {
                val retryAt = prevRetryAt ?: shortRetryAt(prevRetry).first
                prevRetry.copy(deferred = remainingDeferred, forceRefresh = keepForceRefresh, retryAt = retryAt) to maxOf(finishNow, retryAt)
            }
            else -> null to null
        }
        var earliestFutureDue = Double.POSITIVE_INFINITY
        var hasOverdueDue = false
        fun recordDue(t: Double) {
            if (!t.isFinite() || t <= 0.0) return
            if (t <= finishNow) hasOverdueDue = true else earliestFutureDue = minOf(earliestFutureDue, t)
        }
        for (t in candidateDues) recordDue(t)
        for (tl in candidateTimelines) tl.next(finishNow)?.let(::recordDue)
        var earliestFutureInstant = Double.POSITIVE_INFINITY
        var hasOverdueInstant = false
        for (t in candidateInstants) {
            if (!t.isFinite()) continue
            if (t <= finishNow) hasOverdueInstant = true else earliestFutureInstant = minOf(earliestFutureInstant, t)
        }
        val overdueTarget = retryFloor ?: finishNow
        val baseDue = minOf(
            earliestFutureDue,
            if (hasOverdueDue) overdueTarget else Double.POSITIVE_INFINITY,
            retryFloor ?: Double.POSITIVE_INFINITY,
        )
        val approachedFuture = approach(earliestFutureInstant, finishNow).let {
            if (it <= finishNow) overdueTarget else it
        }
        val baseInstant = minOf(
            approachedFuture,
            if (hasOverdueInstant) overdueTarget else Double.POSITIVE_INFINITY,
        )
        return AlarmPlan(nextRetryState, minOf(baseDue, baseInstant), keepForceRefresh)
    }

    fun schedulePreviewRetry(context: Context, kind: String, provider: String, atMs: Long) {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        alarms.set(AlarmManager.RTC, atMs, previewRetryIntent(context, kind, provider))
    }

    fun cancelPreviewRetry(context: Context, kind: String, provider: String) {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        alarms.cancel(previewRetryIntent(context, kind, provider))
    }

    /**
     * Inflate and publish sample-only picker previews (`allowAppStorage = false`, `appId = null`), redacting
     * `WIDGET_CATEGORY_KEYGUARD` when [includeKeyguard] is enabled and the tree contains any private node, refusing to
     * stamp if OTA asset verification fails, and scheduling a retry alarm on Android rate-limit refusal.
     */
    fun publishPreviewForRoot(
        context: Context,
        kind: String,
        provider: String,
        previewSize: SizeF,
        root: Node,
        stamp: String,
        nowMs: Long,
        assetRoots: List<File>,
        confinedReader: (File, List<String>) -> ByteArray?,
        otaAssetReader: (File, String) -> Painter.OtaAssetResult,
        includeKeyguard: Boolean,
        otaIntegrityFailed: AtomicBoolean?,
        broadcastDeadline: Long,
        timedOut: AtomicBoolean?,
        maxBytes: Int,
        maxBitmapBytes: Long,
        publisher: (Int, RemoteViews) -> Boolean,
    ): Boolean {
        val needHome = Store.previewStamp(context, kind, Widgets.PREVIEW_HOME) != stamp
        val needKeyguard = includeKeyguard && Store.previewStamp(context, kind, Widgets.PREVIEW_KEYGUARD) != stamp
        if (!needHome && !needKeyguard) {
            Store.clearPreviewCooldown(context, kind)
            cancelPreviewRetry(context, kind, provider)
            return true
        }
        val links = links(context, kind, provider, 0)
        val now = nowMs.toDouble()
        val elapsed = SystemClock.elapsedRealtime()
        val hasPrivate = includeKeyguard && hasPrivateNode(root)

        fun inflatePreview(keyguard: Boolean): RemoteViews? = inflateWithinBudget(
            context, links, now, elapsed, appId = null,
            sizes = listOf(previewSize), roots = listOf(root),
            maxBytes = maxBytes, maxBitmapBytes = maxBitmapBytes,
            assetRoots = assetRoots, keyguard = keyguard,
            allowAppStorage = false,
            confinedReader = confinedReader,
            otaAssetReader = otaAssetReader,
            otaIntegrityFailed = otaIntegrityFailed,
            broadcastDeadline = broadcastDeadline,
            timedOut = timedOut,
        )

        fun rateLimited(): Boolean {
            val retryAt = nowMs + Widgets.PREVIEW_COOLDOWN_MS
            Store.recordPreviewCooldown(context, kind, retryAt)
            schedulePreviewRetry(context, kind, provider, retryAt)
            return false
        }

        if (includeKeyguard && !hasPrivate && needHome && needKeyguard) {
            val views = inflatePreview(keyguard = true) ?: return false
            val combined = AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN or AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD
            if (!publisher(combined, views)) return rateLimited()
            Store.recordPreviewStamp(context, kind, Widgets.PREVIEW_HOME, stamp)
            Store.recordPreviewStamp(context, kind, Widgets.PREVIEW_KEYGUARD, stamp)
            Store.clearPreviewCooldown(context, kind)
            cancelPreviewRetry(context, kind, provider)
            return true
        }

        if (needKeyguard) {
            val keyguardViews = inflatePreview(keyguard = true) ?: return false
            if (!publisher(AppWidgetProviderInfo.WIDGET_CATEGORY_KEYGUARD, keyguardViews)) return rateLimited()
            Store.recordPreviewStamp(context, kind, Widgets.PREVIEW_KEYGUARD, stamp)
        }
        if (needHome) {
            val homeViews = inflatePreview(keyguard = false) ?: return false
            if (!publisher(AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN, homeViews)) return rateLimited()
            Store.recordPreviewStamp(context, kind, Widgets.PREVIEW_HOME, stamp)
        }
        Store.clearPreviewCooldown(context, kind)
        cancelPreviewRetry(context, kind, provider)
        return true
    }

    /**
     * Deliver [views] (built by [buildViews]) for placement [id], clearing `published-$id.txt` BEFORE publishing
     * real content (so a crash mid-IPC never leaves a stale `"unavailable"` record hiding live account content),
     * falling back to an account-free unavailable view on inflation failure, revision race, or IPC error, and stamping
     * [publishedToken] only after post-publication revision verification succeeds.
     */
    fun deliverPlacement(
        context: Context,
        manager: AppWidgetManager,
        id: Int,
        links: Links,
        expectedStoreGeneration: String?,
        publishedToken: String?,
        fallbackTitle: String?,
        buildViews: () -> RemoteViews?,
    ): Boolean {
        val views = try {
            buildViews()
        } catch (e: Throwable) {
            Log.w("exact-widgets", "widget #$id: inflate: $e")
            null
        }
        fun showUnavailable() {
            runCatching {
                manager.updateAppWidget(id, Inflater.unavailable(context, links.open(), fallbackTitle))
            }.onSuccess {
                Store.savePublishedRevision(context, id, Store.PUBLISHED_UNAVAILABLE)
            }
        }
        if (views == null ||
            Store.isStoreGenerationPending(expectedStoreGeneration) ||
            Store.storeGeneration(context) != expectedStoreGeneration
        ) {
            showUnavailable()
            return false
        }
        if (!Store.savePublishedRevision(context, id, null)) {
            Log.w("exact-widgets", "widget #$id: failed to clear published record before publication; publishing unavailable")
            showUnavailable()
            return false
        }
        try {
            manager.updateAppWidget(id, views)
        } catch (e: RuntimeException) {
            Log.w("exact-widgets", "widget #$id: updateAppWidget: $e")
            showUnavailable()
            return false
        }
        if (Store.storeGeneration(context) != expectedStoreGeneration) {
            showUnavailable()
            return false
        }
        Store.savePublishedRevision(context, id, publishedToken)
        return true
    }
}
