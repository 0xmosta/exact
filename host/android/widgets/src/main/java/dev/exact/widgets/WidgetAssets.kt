package dev.exact.widgets

import android.content.Context
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.BasicFileAttributes
import kotlin.math.max
import kotlin.math.min

/**
 * Handle-confined file reading and CSS length expression evaluation for widget rendering.
 * Production renders supply `Native.readConfined` (Rust `openat(..., O_NOFOLLOW)` + `fstat` regular-file check);
 * JVM unit tests default to [readConfinedJvm] (`NOFOLLOW_LINKS` single-channel bounded read).
 */
internal object WidgetAssets {
    /** Upper bound on a single confined raster file read (8 MiB, matching Rust `MAX_CONFINED_BYTES`). */
    const val MAX_RASTER_BYTES = 8L * 1024L * 1024L

    /** Single-open `NOFOLLOW_LINKS` reader for JVM unit tests where `libexactcanvas.so` is not loaded. */
    fun readConfinedJvm(base: File, parts: List<String>): ByteArray? {
        if (parts.isEmpty() || parts.any { it.isEmpty() || it == "." || it == ".." || it == ".exact-staging" || it.contains('\u0000') || it.contains('/') || it.contains('\\') }) {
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

    fun sanitizeRelativeAsset(src: String): String? {
        val cleaned = src.trimStart('/')
        if (cleaned.isEmpty() || cleaned.contains('\u0000') || cleaned.contains('\\')) return null
        val parts = cleaned.split('/')
        if (parts.any { it.isEmpty() || it == "." || it == ".." || it == ".exact-staging" }) return null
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
}
