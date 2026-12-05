package dev.exact.canvas

import android.app.Notification
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.ImageDecoder
import android.graphics.drawable.Icon
import android.os.Build
import android.os.ParcelFileDescriptor
import org.json.JSONArray
import org.json.JSONObject
import org.xmlpull.v1.XmlPullParser
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.file.Files
import java.util.UUID
import kotlin.math.roundToInt

/**
 * Android 16+ `Notification.ProgressStyle` and Android 17+ `Notification.MetricStyle` helpers for [Activities],
 * separated behind [NativeStyles] so JVM unit tests on JDK 17 can exercise the full API 36/37 branches alongside
 * the compiled platform implementation.
 */
internal object ActivityStyles {
    const val MAX_SEGMENTS = 64
    const val MAX_SEGMENT_LENGTH = 1_000_000.0

    class SegmentSpec(val length: Int, val color: Int?)
    class PointSpec(val position: Double, val color: Int?)
    class MetricSpec(val label: String, val value: String)

    interface NativeStyles {
        fun applyProgressStyle(
            builder: Notification.Builder,
            styledByProgress: Boolean,
            indeterminate: Boolean,
            progress: Int?,
            segments: List<Pair<Int, Int?>>,
            points: List<Pair<Int, Int?>>,
            trackerIcon: Icon?,
            startIcon: Icon?,
            endIcon: Icon?,
        )

        fun applyMetricStyle(builder: Notification.Builder, metrics: List<Pair<String, String>>)
        fun setShortCriticalText(builder: Notification.Builder, text: String)
        fun setRequestPromotedOngoing(builder: Notification.Builder, requested: Boolean)
    }

    /** Cached reflection handle for Android 16.1+ `Notification.Builder.setRequestPromotedOngoing(boolean)`. */
    private val requestPromotedMethod by lazy {
        runCatching {
            Notification.Builder::class.java.getMethod("setRequestPromotedOngoing", Boolean::class.javaPrimitiveType)
        }.getOrNull()
    }

    object PlatformNativeStyles : NativeStyles {
        override fun applyProgressStyle(
            builder: Notification.Builder,
            styledByProgress: Boolean,
            indeterminate: Boolean,
            progress: Int?,
            segments: List<Pair<Int, Int?>>,
            points: List<Pair<Int, Int?>>,
            trackerIcon: Icon?,
            startIcon: Icon?,
            endIcon: Icon?,
        ) {
            val style = Notification.ProgressStyle().setStyledByProgress(styledByProgress)
            if (segments.isNotEmpty()) {
                style.setProgressSegments(segments.map { (length, color) ->
                    Notification.ProgressStyle.Segment(length).apply {
                        color?.let { setColor(it) }
                    }
                })
            }
            if (indeterminate) {
                style.setProgressIndeterminate(true)
            } else {
                if (points.isNotEmpty()) {
                    style.setProgressPoints(points.map { (pos, color) ->
                        Notification.ProgressStyle.Point(pos).apply {
                            color?.let { setColor(it) }
                        }
                    })
                }
                progress?.let(style::setProgress)
            }
            trackerIcon?.let(style::setProgressTrackerIcon)
            startIcon?.let(style::setProgressStartIcon)
            endIcon?.let(style::setProgressEndIcon)
            builder.setStyle(style)
        }

        override fun applyMetricStyle(builder: Notification.Builder, metrics: List<Pair<String, String>>) {
            val style = Notification.MetricStyle()
            for ((value, label) in metrics) {
                style.addMetric(Notification.Metric(Notification.Metric.FixedText(value), label))
            }
            builder.setStyle(style)
        }

        override fun setShortCriticalText(builder: Notification.Builder, text: String) {
            builder.setShortCriticalText(text)
        }

        override fun setRequestPromotedOngoing(builder: Notification.Builder, requested: Boolean) {
            requestPromotedMethod?.let { runCatching { it.invoke(builder, requested) } }
        }
    }

    fun parseSegments(array: JSONArray?): List<SegmentSpec> {
        if (array == null) return emptyList()
        return buildList {
            for (i in 0 until array.length()) {
                if (size >= MAX_SEGMENTS) break
                val obj = array.optJSONObject(i) ?: continue
                val len = obj.optDouble("length", 0.0)
                if (!len.isFinite() || len <= 0.0) continue
                val color = optNonEmptyString(obj, "color")?.let(::parseColor)
                add(SegmentSpec(len.coerceAtMost(MAX_SEGMENT_LENGTH).roundToInt().coerceAtLeast(1), color))
            }
        }
    }

    fun parsePoints(array: JSONArray?): List<PointSpec> {
        if (array == null) return emptyList()
        return buildList {
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val pos = obj.optDouble("position", Double.NaN)
                if (!pos.isFinite() || pos < 0.0) continue
                val color = optNonEmptyString(obj, "color")?.let(::parseColor)
                add(PointSpec(pos, color))
            }
        }
    }

    fun parseMetrics(array: JSONArray?): List<MetricSpec> {
        if (array == null) return emptyList()
        return buildList {
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val label = optNonEmptyString(obj, "label") ?: continue
                val value = optNonEmptyString(obj, "value") ?: continue
                add(MetricSpec(label, value))
            }
        }
    }

    private fun optNonEmptyString(obj: JSONObject, key: String): String? =
        if (!obj.has(key) || obj.isNull(key)) null else (obj.get(key) as? String)?.takeIf { it.isNotEmpty() }

    private fun parseColor(raw: String): Int? = runCatching { Color.parseColor(raw) }.getOrNull()

    /** Whether [value] conforms to a generated `activities/<kind>.schema.json` node. */
    fun conformsSchema(value: Any?, schema: JSONObject): Boolean {
        val anyOf = schema.optJSONArray("anyOf")
        if (anyOf != null) {
            return (0 until anyOf.length()).any { i ->
                anyOf.optJSONObject(i)?.let { conformsSchema(value, it) } == true
            }
        }
        return when (optNonEmptyString(schema, "type")) {
            "null" -> value == null || value === JSONObject.NULL
            "boolean" -> value is Boolean
            "number" -> value is Number && value.toDouble().isFinite()
            "string" -> {
                if (value !is String) return false
                val enumValues = schema.optJSONArray("enum") ?: return true
                (0 until enumValues.length()).any { enumValues.optString(it) == value }
            }
            "array" -> {
                if (value !is JSONArray) return false
                val itemSchema = schema.optJSONObject("items") ?: return true
                (0 until value.length()).all { i ->
                    val elem = if (value.isNull(i)) null else value.get(i)
                    conformsSchema(elem, itemSchema)
                }
            }
            "object" -> {
                if (value !is JSONObject) return false
                val props = schema.optJSONObject("properties") ?: JSONObject()
                val req = schema.optJSONArray("required")
                if (req != null) {
                    for (i in 0 until req.length()) {
                        val key = req.optString(i)
                        if (!value.has(key)) return false
                    }
                }
                val allowExtra = schema.optBoolean("additionalProperties", true)
                val keys = value.keys()
                while (keys.hasNext()) {
                    val key = keys.next()
                    val propSchema = props.optJSONObject(key)
                    if (propSchema == null) {
                        if (!allowExtra) return false
                        continue
                    }
                    val propVal = if (value.isNull(key)) null else value.get(key)
                    if (!conformsSchema(propVal, propSchema)) return false
                }
                true
            }
            else -> false
        }
    }

    /** Whether [field] in [schema]'s `properties` permits `null` (fails closed as false if schema or property is absent). */
    fun schemaFieldAllowsNull(schema: JSONObject?, field: String): Boolean {
        val prop = schema?.optJSONObject("properties")?.optJSONObject(field) ?: return false
        return conformsSchema(null, prop)
    }

    private const val MAX_ICON_BYTES = 8 * 1024 * 1024

    @Volatile
    private var symbolCache: Map<String, Int>? = null

    fun resetCaches() {
        symbolCache = null
    }

    fun decodeAssetOrAppImage(
        context: Context,
        spec: String,
        maxPx: Int,
        assetRoot: AssetRoot.ResolvedRoot,
        allowAppStorage: Boolean,
    ): Bitmap? {
        if (spec.isEmpty() || '\u0000' in spec || '\\' in spec) return null
        val clean = spec.removePrefix("/")
        return runCatching {
            when {
                clean.startsWith("assets/") -> {
                    if (clean.split('/').any { it.isEmpty() || it == ".." || it == "." || it == ".exact-staging" }) return null
                    // Resolve strictly inside the active generation (never fall back to APK assets under OTA).
                    val file = AssetRoot.materializeFrom(context, assetRoot, clean) ?: return null
                    if (!file.isFile || Files.isSymbolicLink(file.toPath())) return null
                    decodeScaled(ImageDecoder.createSource(file), maxPx)
                }
                spec.startsWith("app:/") && allowAppStorage -> {
                    // Use the app's confined Rust reader enforcing declared fs.read grants (O_NOFOLLOW + active appId).
                    val pfd = try { Native.openAppGranted(spec) } catch (_: LinkageError) { null } ?: return null
                    val bytes = readBoundedBytes(pfd, MAX_ICON_BYTES) ?: return null
                    decodeScaled(ImageDecoder.createSource(ByteBuffer.wrap(bytes)), maxPx)
                }
                else -> null
            }
        }.getOrNull()
    }

    private fun readBoundedBytes(pfd: ParcelFileDescriptor, maxBytes: Int): ByteArray? =
        ParcelFileDescriptor.AutoCloseInputStream(pfd).use { input ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(8192)
            var total = 0
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                total += read
                if (total > maxBytes) return null
                out.write(buf, 0, read)
            }
            out.toByteArray()
        }

    private fun decodeScaled(source: ImageDecoder.Source, maxPx: Int): Bitmap =
        ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val w = info.size.width
            val h = info.size.height
            if (w > maxPx || h > maxPx) {
                val scale = minOf(maxPx.toFloat() / w, maxPx.toFloat() / h)
                decoder.setTargetSize((w * scale).roundToInt().coerceAtLeast(1), (h * scale).roundToInt().coerceAtLeast(1))
            }
        }

    /** Resolve `symbol:<name>` against the APK's generated `xml/exact_shortcut_symbols` lookup table. */
    fun symbolDrawable(context: Context, spec: String): Int? {
        val raw = spec.removePrefix("symbol:").takeIf { it.isNotEmpty() } ?: return null
        val map = symbolCache ?: loadSymbols(context).also { symbolCache = it }
        val normalized = if (raw.startsWith("sf/")) raw else raw.replace('.', '-').replace('_', '-')
        return map[raw] ?: map[normalized] ?: map[normalized.removeSuffix("-fill")]
    }

    private fun loadSymbols(context: Context): Map<String, Int> {
        val xmlId = context.resources.getIdentifier("exact_shortcut_symbols", "xml", context.packageName)
        if (xmlId == 0) return emptyMap()
        val out = HashMap<String, Int>()
        runCatching {
            val parser = context.resources.getXml(xmlId)
            try {
                var event = parser.eventType
                while (event != XmlPullParser.END_DOCUMENT) {
                    if (event == XmlPullParser.START_TAG && parser.name == "symbol") {
                        val name = parser.getAttributeValue(null, "name")
                        val drawable = parser.getAttributeResourceValue(null, "drawable", 0)
                        if (!name.isNullOrEmpty() && drawable != 0) out[name] = drawable
                    }
                    event = parser.next()
                }
            } finally {
                parser.close()
            }
        }
        return out
    }

    fun applyProgress(
        sdkInt: Int,
        nativeStyles: NativeStyles,
        builder: Notification.Builder,
        styledByProgress: Boolean,
        progress: Double?,
        indeterminate: Boolean,
        segments: List<SegmentSpec>,
        points: List<PointSpec>,
        trackerIcon: Icon?,
        startIcon: Icon?,
        endIcon: Icon?,
    ) {
        if (sdkInt >= 36) {
            val max = if (segments.isNotEmpty()) {
                segments.sumOf { it.length.toLong() }.coerceIn(1L, Int.MAX_VALUE.toLong()).toInt()
            } else {
                100
            }
            val styleSegments = if (indeterminate) {
                segments.firstOrNull { it.color != null }?.let { listOf(100 to it.color) }.orEmpty()
            } else {
                segments.map { it.length to it.color }
            }
            val stylePoints = if (indeterminate) {
                emptyList()
            } else {
                points.map { pt -> (pt.position.coerceIn(0.0, 1.0) * max).roundToInt().coerceIn(0, max) to pt.color }
            }
            val styleProgress = if (indeterminate) null else ((progress ?: 0.0).coerceIn(0.0, 1.0) * max).roundToInt().coerceIn(0, max)
            nativeStyles.applyProgressStyle(
                builder,
                styledByProgress = styledByProgress,
                indeterminate = indeterminate,
                progress = styleProgress,
                segments = styleSegments,
                points = stylePoints,
                trackerIcon = trackerIcon,
                startIcon = startIcon,
                endIcon = endIcon,
            )
        } else if (indeterminate) {
            builder.setProgress(0, 0, true)
        } else {
            val percent = ((progress ?: 0.0).coerceIn(0.0, 1.0) * 100).roundToInt()
            builder.setProgress(100, percent, false)
        }
    }

    fun applyMetrics(sdkInt: Int, nativeStyles: NativeStyles, builder: Notification.Builder, body: String?, metrics: List<MetricSpec>) {
        if (sdkInt >= 37) {
            nativeStyles.applyMetricStyle(builder, metrics.take(3).map { it.value to it.label })
            return
        }
        val formatted = metrics.joinToString(" · ") { "${it.label}: ${it.value}" }
        val combined = if (body.isNullOrEmpty()) formatted else "$body\n$formatted"
        if (body.isNullOrEmpty()) builder.setContentText(formatted)
        builder.setStyle(Notification.BigTextStyle().bigText(combined))
    }

    fun visibilityOf(name: String): Int = when (name) {
        "public" -> Notification.VISIBILITY_PUBLIC
        "secret" -> Notification.VISIBILITY_SECRET
        else -> Notification.VISIBILITY_PRIVATE
    }

    fun categoryOf(name: String?): String? = when (name) {
        "progress" -> Notification.CATEGORY_PROGRESS
        "navigation" -> Notification.CATEGORY_NAVIGATION
        "status" -> Notification.CATEGORY_STATUS
        "transport" -> Notification.CATEGORY_TRANSPORT
        "workout" -> if (Build.VERSION.SDK_INT >= 31) Notification.CATEGORY_WORKOUT else Notification.CATEGORY_STATUS
        "stopwatch" -> if (Build.VERSION.SDK_INT >= 31) Notification.CATEGORY_STOPWATCH else Notification.CATEGORY_STATUS
        "location_sharing" -> if (Build.VERSION.SDK_INT >= 31) Notification.CATEGORY_LOCATION_SHARING else Notification.CATEGORY_STATUS
        "call" -> Notification.CATEGORY_CALL
        "event" -> Notification.CATEGORY_EVENT
        "reminder" -> Notification.CATEGORY_REMINDER
        "service" -> Notification.CATEGORY_SERVICE
        else -> null
    }

    /** Validate that [state] conforms to [schema] (when present) and satisfies every mapped field in [row]. */
    fun validateState(row: Activities.Row, state: JSONObject, schema: JSONObject?): String? {
        fun JSONObject.optNull(k: String): Any? = if (!has(k) || isNull(k)) null else get(k)
        fun JSONArray.optNull(i: Int): Any? = if (i >= length() || isNull(i)) null else get(i)
        if (schema != null && !conformsSchema(state, schema)) {
            return "activity ${row.kind}'s state does not match its schema"
        }
        if (state.optNull(row.title) !is String) {
            return "activity ${row.kind}'s state has no string ${row.title}, which its notification's title shows"
        }
        val stringFields = listOfNotNull(row.text, row.subText, row.chip, row.url, row.largeIcon) + row.actions.mapNotNull { it.urlField }
        for (field in stringFields) {
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
                continue
            }
            if (value !is String) return "activity ${row.kind}'s $field is not a string"
        }
        for (field in listOfNotNull(row.progress, row.time)) {
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
                continue
            }
            if (value !is Number) return "activity ${row.kind}'s $field is not a number"
        }
        row.indeterminate?.let { field ->
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
            } else if (value !is Boolean) {
                return "activity ${row.kind}'s $field is not a boolean"
            }
        }
        row.segments?.let { field ->
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
            } else {
                if (value !is JSONArray) return "activity ${row.kind}'s $field is not a list"
                for (i in 0 until value.length()) {
                    val item = value.optNull(i) as? JSONObject ?: return "activity ${row.kind}'s $field[$i] is not a record"
                    val len = item.optNull("length") as? Number
                    if (len == null || !len.toDouble().isFinite() || len.toDouble() <= 0.0) {
                        return "activity ${row.kind}'s $field[$i].length must be a positive number"
                    }
                    val color = item.optNull("color")
                    if (color != null && color !is String) return "activity ${row.kind}'s $field[$i].color must be a string"
                }
            }
        }
        row.points?.let { field ->
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
            } else {
                if (value !is JSONArray) return "activity ${row.kind}'s $field is not a list"
                for (i in 0 until value.length()) {
                    val item = value.optNull(i) as? JSONObject ?: return "activity ${row.kind}'s $field[$i] is not a record"
                    val pos = item.optNull("position") as? Number
                    if (pos == null || !pos.toDouble().isFinite() || pos.toDouble() < 0.0) {
                        return "activity ${row.kind}'s $field[$i].position must be a non-negative number"
                    }
                    val color = item.optNull("color")
                    if (color != null && color !is String) return "activity ${row.kind}'s $field[$i].color must be a string"
                }
            }
        }
        row.metrics?.let { field ->
            if (!state.has(field)) return "activity ${row.kind}'s state has no field $field"
            val value = state.optNull(field)
            if (value == null) {
                if (schema != null && !schemaFieldAllowsNull(schema, field)) return "activity ${row.kind}'s $field is required and cannot be null"
            } else {
                if (value !is JSONArray) return "activity ${row.kind}'s $field is not a list"
                for (i in 0 until value.length()) {
                    val item = value.optNull(i) as? JSONObject ?: return "activity ${row.kind}'s $field[$i] is not a record"
                    if (item.optNull("label") !is String || item.optNull("value") !is String) {
                        return "activity ${row.kind}'s $field[$i] must have string label and value"
                    }
                }
            }
        }
        return null
    }

    internal data class PendingPost(
        val mark: Long,
        val stateJson: String,
        val seq: Long?,
        val ended: Boolean,
        val endedUntil: Long?,
        val wallMs: Long = 0L,
    )

    internal data class ActivityMeta(
        val instance: String,
        val token: String?,
        val root: String?,
        val shape: String?,
        val seq: Long?,
        val ended: Boolean = false,
        val endedUntil: Long? = null,
        val schemaJson: String? = null,
        val pendingPosts: List<PendingPost> = emptyList(),
        val pendingStartAtMs: Long = 0L,
        val kind: String? = null,
    )

    internal fun encodeMeta(meta: ActivityMeta): String = JSONObject()
        .put("instance", meta.instance)
        .apply {
            if (meta.token != null) put("token", meta.token)
            if (meta.root != null) put("root", meta.root)
            if (meta.shape != null) put("shape", meta.shape)
            if (meta.seq != null) put("seq", meta.seq)
            if (meta.ended) put("ended", true)
            if (meta.endedUntil != null) put("endedUntil", meta.endedUntil)
            if (meta.schemaJson != null) put("schema", meta.schemaJson)
            if (meta.pendingStartAtMs > 0L) put("startedAt", meta.pendingStartAtMs)
            if (meta.kind != null) put("kind", meta.kind)
            if (meta.pendingPosts.isNotEmpty()) {
                val arr = JSONArray()
                for (p in meta.pendingPosts) {
                    arr.put(
                        JSONObject()
                            .put("mark", p.mark)
                            .put("state", p.stateJson)
                            .apply {
                                if (p.seq != null) put("seq", p.seq)
                                if (p.ended) put("ended", true)
                                if (p.endedUntil != null) put("endedUntil", p.endedUntil)
                                if (p.wallMs > 0L) put("at", p.wallMs)
                            },
                    )
                }
                put("pendingPosts", arr)
            }
        }
        .toString()

    internal fun decodeMeta(raw: String, expectedInstance: String?): ActivityMeta? {
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return null
        val instance = optNonEmptyString(obj, "instance") ?: return null
        if (!expectedInstance.isNullOrEmpty() && instance != expectedInstance) return null
        val optLong = { src: JSONObject, key: String ->
            if (src.has(key) && !src.isNull(key)) runCatching { src.getLong(key) }.getOrNull() else null
        }
        val pendingList = ArrayList<PendingPost>()
        obj.optJSONArray("pendingPosts")?.let { arr ->
            for (i in 0 until arr.length()) {
                val p = arr.optJSONObject(i) ?: continue
                val pMark = optLong(p, "mark") ?: continue
                val pState = optNonEmptyString(p, "state") ?: continue
                pendingList.add(
                    PendingPost(
                        mark = pMark,
                        stateJson = pState,
                        seq = optLong(p, "seq"),
                        ended = p.optBoolean("ended", false),
                        endedUntil = optLong(p, "endedUntil"),
                        wallMs = p.optLong("at", 0L),
                    ),
                )
            }
        }
        return ActivityMeta(
            instance = instance,
            token = optNonEmptyString(obj, "token"),
            root = optNonEmptyString(obj, "root"),
            shape = optNonEmptyString(obj, "shape"),
            seq = optLong(obj, "seq"),
            ended = obj.optBoolean("ended", false),
            endedUntil = optLong(obj, "endedUntil"),
            schemaJson = optNonEmptyString(obj, "schema"),
            pendingPosts = pendingList,
            pendingStartAtMs = obj.optLong("startedAt", 0L),
            kind = optNonEmptyString(obj, "kind"),
        )
    }

    internal fun isSafeActivityId(id: String): Boolean =
        id.isNotEmpty() && id.length <= 128 && id.all {
            it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '.' || it == '_' || it == ':' || it == '-'
        }

    internal fun isSafeAppPath(url: String): Boolean =
        url.startsWith("/") && !url.startsWith("//") && url.any { !it.isWhitespace() } &&
            url.none { it.isISOControl() || it == '\u2028' || it == '\u2029' }

    internal fun isValidInstance(inst: String?): Boolean =
        !inst.isNullOrEmpty() && runCatching {
            UUID.fromString(inst).toString().equals(inst, ignoreCase = true)
        }.getOrDefault(false)

    /** Strip any `app:/` `largeIcon` supplied by a remote push before persisting state so a later local update/end
     * reusing reported state can never open app storage from an untrusted remote path; re-validates against [schema]. */
    internal fun sanitizeRemoteState(row: Activities.Row, state: JSONObject, schema: JSONObject?): JSONObject? {
        val field = row.largeIcon ?: return state
        val value = if (!state.has(field) || state.isNull(field)) null else state.get(field) as? String
        if (value == null || !value.trimStart().startsWith("app:/")) return state
        val sanitized = JSONObject(state.toString()).apply {
            if (schemaFieldAllowsNull(schema, field)) put(field, JSONObject.NULL) else put(field, "")
        }
        if (schema != null && !conformsSchema(sanitized, schema)) return null
        return sanitized
    }

    internal fun decodeDismissedSet(raw: String?): LinkedHashSet<String> {
        if (raw == null) return LinkedHashSet()
        val arr = runCatching { JSONArray(raw) }.getOrNull() ?: return LinkedHashSet()
        return LinkedHashSet<String>(arr.length()).apply {
            for (i in 0 until arr.length()) arr.optString(i).takeIf { it.isNotEmpty() }?.let(::add)
        }
    }

    internal fun trimDismissed(set: Set<String>, activeKeys: Set<String>, maxSize: Int): List<String> =
        if (set.size > maxSize) {
            val pinned = set.filter { it in activeKeys }
            val extra = set.filter { it !in activeKeys }
            pinned + extra.takeLast((maxSize - pinned.size).coerceAtLeast(0))
        } else {
            set.toList()
        }

    internal fun reconcilePendingPosts(
        meta: ActivityMeta,
        postedMark: Long,
        now: Long,
        hasInFlight: Boolean,
        ttlMs: Long,
    ): Triple<String?, ActivityMeta, Boolean> {
        if (meta.pendingPosts.isEmpty() && meta.pendingStartAtMs == 0L) return Triple(null, meta, false)
        val keepFresh: (PendingPost) -> Boolean = {
            hasInFlight || (it.wallMs > 0L && now - it.wallMs in 0 until ttlMs)
        }
        val idx = if (postedMark != 0L) meta.pendingPosts.indexOfFirst { it.mark == postedMark } else -1
        if (idx >= 0) {
            val matched = meta.pendingPosts[idx]
            val remaining = meta.pendingPosts.subList(idx + 1, meta.pendingPosts.size).filter(keepFresh)
            val ended = meta.ended || matched.ended
            val promotedSeq = (
                listOfNotNull(meta.seq) +
                    meta.pendingPosts.subList(0, idx + 1).mapNotNull { it.seq }
                ).maxOrNull()
            val promoted = meta.copy(
                seq = promotedSeq,
                ended = ended,
                endedUntil = matched.endedUntil ?: meta.endedUntil,
                token = if (ended) null else meta.token,
                pendingPosts = remaining,
                pendingStartAtMs = 0L,
            )
            return Triple(matched.stateJson, promoted, true)
        }
        val remaining = if (!hasInFlight) meta.pendingPosts.filter(keepFresh) else meta.pendingPosts
        if (remaining.size != meta.pendingPosts.size || meta.pendingStartAtMs != 0L) {
            return Triple(null, meta.copy(pendingPosts = remaining, pendingStartAtMs = 0L), true)
        }
        return Triple(null, meta, false)
    }

    internal fun maxSeq(meta: ActivityMeta?, pendingSeq: Long?): Long? =
        (listOfNotNull(meta?.seq, pendingSeq) + meta?.pendingPosts.orEmpty().mapNotNull { it.seq }).maxOrNull()

    internal fun isExactSummary(
        notification: Notification,
        tag: String?,
        groupPrefix: String,
        persistedIds: Set<String>,
    ): Boolean {
        val group = notification.group ?: return false
        if (group.startsWith(groupPrefix)) return true
        return tag != null && group == tag && tag in persistedIds &&
            (notification.flags and Notification.FLAG_GROUP_SUMMARY) != 0
    }

    internal fun parseRows(text: String): Map<String, Activities.Row> {
        val list = JSONArray(text)
        return (0 until list.length()).associate { i ->
            val row = list.getJSONObject(i)
            val android = row.getJSONObject("android")
            val field = { key: String -> optNonEmptyString(android, key) }
            val kind = row.getString("kind")
            val actionsArray = android.optJSONArray("actions")
            val actions = if (actionsArray == null) emptyList() else List(minOf(3, actionsArray.length())) { j ->
                val a = actionsArray.getJSONObject(j)
                Activities.Action(
                    title = a.getString("title"),
                    url = optNonEmptyString(a, "url"),
                    urlField = optNonEmptyString(a, "urlField"),
                    dismiss = a.optBoolean("dismiss", false),
                    icon = optNonEmptyString(a, "icon"),
                )
            }
            kind to Activities.Row(
                kind = kind,
                channel = field("channel") ?: Channels.DEFAULT,
                title = android.getString("title"),
                text = field("text"),
                progress = field("progress"),
                chip = field("chip"),
                time = field("when"),
                subText = field("subText"),
                indeterminate = field("indeterminate"),
                segments = field("segments"),
                points = field("points"),
                metrics = field("metrics"),
                url = field("url"),
                largeIcon = field("largeIcon"),
                category = field("category"),
                chronometer = field("chronometer") ?: "auto",
                visibility = field("visibility") ?: "private",
                styledByProgress = android.optBoolean("styledByProgress", true),
                icon = field("icon"),
                trackerIcon = field("trackerIcon"),
                startIcon = field("startIcon"),
                endIcon = field("endIcon"),
                actions = actions,
                push = row.optBoolean("push", false),
            )
        }
    }
}
