// @exact/maps on Android (LLP 1133.021 D1-D5, §12; amended 2026-12-02): `exact-map` is the Maps SDK's `MapView`,
// its pins the SDK's default red `Marker`s and its badged markers density- and appearance-aware pills drawn into
// cached bitmaps anchored at their centre. The key is the app's configuration `apiKey`, which the build writes from
// the variable `app.json` names into `context.config` and the manifest's `com.google.android.geo.API_KEY`, where the
// SDK reads it. Without one the SDK throws `IllegalStateException` ("API key not found") as a `MapView` is made; a
// release build cannot lack it (`maps-key-missing`), so a development build's map box says the key is missing, the log
// says so too, and no `load` is raised.
//
// - The camera is a centre and a zoom, which is Google's own zoom (D1); a camera prop moves the map only when its
//   value changes, and only that prop: a new `zoomLevel` zooms about the centre the map shows now.
// - `moveend` is the camera-idle listener, whoever moved the map, raised as the declared event (a message whose text
//   is `{"exact:event": "moveend", "args": [camera]}`, LLP 1133.021 §9 item 2); `change` is a marker the person
//   tapped, or `""` when they tap the map away from one, never a selection a prop asked for.
// - Under the agent (unless bound with `--bind maps`) the map type is `none` under a tile overlay of plain tiles
//   (§12), so nothing is fetched and a screenshot is stable; the markers stay the SDK's and plain tiles win over
//   authored `android.mapType`.
// - `android.mapId` passes through `GoogleMapOptions().mapId(id)` at creation (changes after mount are refused once);
//   `android.mapType` validates before creation, applies before `MapsModule.hatch`, and restores its snapshot on clear.
// - The reader forwards each hosted view's activity lifecycle, including saved state (LLP 1133.021 §9 item 4).
// - The hatch (D5) is given the `GoogleMap` at `onMapReady`, after the module's own setup.
package exact.maps

import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import android.text.TextUtils
import android.util.LruCache
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import com.google.android.gms.maps.CameraUpdateFactory
import com.google.android.gms.maps.GoogleMap
import com.google.android.gms.maps.GoogleMapOptions
import com.google.android.gms.maps.MapView
import com.google.android.gms.maps.model.BitmapDescriptor
import com.google.android.gms.maps.model.BitmapDescriptorFactory
import com.google.android.gms.maps.model.CameraPosition
import com.google.android.gms.maps.model.LatLng
import com.google.android.gms.maps.model.Marker
import com.google.android.gms.maps.model.MarkerOptions
import com.google.android.gms.maps.model.Tile
import com.google.android.gms.maps.model.TileOverlayOptions
import com.google.android.gms.maps.model.TileProvider
import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ViewLifecycle
import dev.exact.canvas.ExtensionContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.roundToLong

class MapsModule(context: ExtensionContext) : ExactExtension(context) {
    companion object {
        /** The app's access hatch (D5): each map at `onMapReady`, after the module's own setup. */
        @JvmStatic var hatch: ((GoogleMap) -> Unit)? = null
    }

    private val entries = LinkedHashMap<View, Entry>()
    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) = reply(JSONObject().put("error", "NotSupportedError"))

    private fun refuse(line: String) {
        this.context.log(line)
        try { this.context.journal(line) } catch (_: UnsatisfiedLinkError) {}
    }

    private fun validate(entry: Entry, props: JSONObject, checkMapId: Boolean): Boolean {
        if (checkMapId) {
            val next = parseMapId(props)
            if (next != entry.lastMapId) {
                entry.lastMapId = next
                if (next != entry.mapId) refuse("map ${entry.id}: android.mapId is set only at creation and cannot change after mount")
            }
        }
        val raw = if (props.isNull("android.mapType")) null else props.opt("android.mapType")?.toString() ?: ""
        val parsed = raw?.let(MAP_TYPES::get)
        if (raw != null && parsed == null) {
            if (entry.lastBadType != raw) {
                entry.lastBadType = raw
                refuse("map ${entry.id}: invalid android.mapType `$raw`: expected normal, satellite, hybrid, or terrain")
            }
            return false
        }
        entry.lastBadType = null
        entry.mapType = parsed
        return true
    }

    private fun attachMap(entry: Entry, context: Context, container: FrameLayout?, props: JSONObject): OneMap {
        val mapId = parseMapId(props).also { entry.mapId = it; entry.lastMapId = it }
        val view = if (mapId != null) HostedMapView(context, GoogleMapOptions().mapId(mapId)) else HostedMapView(context)
        container?.addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        return OneMap(entry.id, view, this.context.agent, props, entry.mapType, entry.emit!!, this.context::log).also {
            view.owner = it
            entry.map = it
            entries[container ?: view] = entry
        }
    }

    private fun startMap(host: View, map: OneMap, state: android.os.Bundle?) {
        map.restore(state)
        map.view.onCreate(state)
        map.view.getMapAsync(map::ready)
        if (entries[host]?.map === map) map.emit("load", "")
    }

    override fun view(tag: String, session: String, id: String, context: Context, props: JSONObject, emit: (String, String) -> Unit): View {
        require(tag == "exact-map") { "no view $tag" }
        val entry = Entry(id, parseMapId(props), emit.takeIf { this.context.config.has("apiKey") })
        val valid = validate(entry, props, checkMapId = false)
        if (entry.emit == null) {
            this.context.log("map $id: no Maps SDK key in this build, so no map")
            return TextView(context).apply {
                text = "No Google Maps key in this development build: set the variable app.json names for @exact/maps' apiKey"
                gravity = Gravity.CENTER
                setPadding(32, 32, 32, 32)
            }.also { entries[it] = entry }
        }
        return if (valid) attachMap(entry, context, null, props).view else FrameLayout(context).also { entries[it] = entry }
    }

    override fun update(view: View, props: JSONObject) {
        val entry = entries[view] ?: return
        val pending = entry.map == null && entry.emit != null
        if (pending && entry.phase < 0 || !validate(entry, props, checkMapId = !pending)) return
        entry.map?.let { it.set(props, entry.mapType); return }
        if (!pending) return
        val created = attachMap(entry, view.context, view as FrameLayout, props)
        if (entry.phase >= 1) {
            startMap(view, created, entry.savedState.also { entry.savedState = null })
            if (entries[view]?.map === created && entry.phase >= 2) created.view.onStart()
            if (entries[view]?.map === created && entry.phase >= 3) created.view.onResume()
        }
    }

    override fun destroyView(view: View) { entries.remove(view) }

    override fun viewLifecycle(view: View, event: ViewLifecycle, state: android.os.Bundle?) {
        val entry = entries[view] ?: return
        val map = entry.map ?: run { if (entry.emit != null) entry.pendingLifecycle(event, state); return }
        when (event) {
            ViewLifecycle.CREATE -> startMap(view, map, state)
            ViewLifecycle.START -> map.view.onStart()
            ViewLifecycle.RESUME -> map.view.onResume()
            ViewLifecycle.PAUSE -> map.view.onPause()
            ViewLifecycle.STOP -> map.view.onStop()
            ViewLifecycle.DESTROY -> map.view.onDestroy()
            ViewLifecycle.SAVE_INSTANCE_STATE -> state?.let { map.view.onSaveInstanceState(it); map.save(it) }
            ViewLifecycle.LOW_MEMORY -> map.view.onLowMemory()
        }
    }
}

// MARK: CSS color and badge helpers (internal for Robolectric unit tests)

data class SchemeColor(val light: Int, val dark: Int) {
    fun resolve(night: Boolean): Int = if (night) dark else light
}

data class BadgeColorsSpec(val backgroundColor: SchemeColor?, val color: SchemeColor?, val borderColor: SchemeColor?) {
    val any: Boolean get() = backgroundColor != null || color != null || borderColor != null
}

data class BadgeSpec(val label: String, val base: BadgeColorsSpec, val selected: BadgeColorsSpec?)

data class MarkerSpec(
    val id: String,
    val latitude: Double,
    val longitude: Double,
    val title: String?,
    val badge: BadgeSpec?,
    val zIndex: Float,
)

data class BadgeKey(
    val label: String,
    val bg: Int,
    val fg: Int,
    val border: Int,
    val borderWidthDp: Float,
    val selected: Boolean,
    val densityBucket: Int,
    val fontScaleBucket: Int,
    val night: Boolean,
)

data class RenderedBadge(val bitmap: Bitmap, val infoWindowAnchorV: Float)

internal object BadgeStyle {
    private val whitespace = Regex("\\s+")
    private val hexRegex = Regex("^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$")
    private val rgbRegex = Regex("^rgba?\\(\\s*(\\d{1,3})\\s*[,\\s]\\s*(\\d{1,3})\\s*[,\\s]\\s*(\\d{1,3})(?:\\s*[,/]\\s*([0-9]*\\.?[0-9]+%?))?\\s*\\)$", RegexOption.IGNORE_CASE)

    fun normalizeLabel(raw: String?): String = raw?.replace(whitespace, " ")?.trim() ?: ""

    fun accessibleName(title: String?, badgeLabel: String?, id: String): String {
        val t = title?.trim() ?: ""
        val b = normalizeLabel(badgeLabel)
        if (t.isNotEmpty() && b.isNotEmpty()) {
            return if (t.equals(b, ignoreCase = true)) t else "$t, $b"
        }
        return t.ifEmpty { b.ifEmpty { id } }
    }

    fun parseCssColor(raw: String?): SchemeColor? {
        val s = raw?.trim() ?: return null
        if (s.isEmpty()) return null
        if (s.startsWith("light-dark(", ignoreCase = true) && s.endsWith(")")) {
            val inner = s.substring("light-dark(".length, s.length - 1)
            var depth = 0
            var split = -1
            for (i in inner.indices) {
                when (inner[i]) {
                    '(' -> depth++
                    ')' -> depth--
                    ',' -> if (depth == 0) {
                        if (split != -1) return null
                        split = i
                    }
                }
            }
            if (split < 0 || depth != 0) return null
            val light = parseAtomic(inner.substring(0, split)) ?: return null
            val dark = parseAtomic(inner.substring(split + 1)) ?: return null
            return SchemeColor(light, dark)
        }
        val single = parseAtomic(s) ?: return null
        return SchemeColor(single, single)
    }

    private fun parseAtomic(raw: String): Int? {
        val s = raw.trim()
        hexRegex.matchEntire(s)?.let { m ->
            val h = m.groupValues[1]
            fun b(i: Int, j: Int) = "${h[i]}${h[j]}".toInt(16)
            return when (h.length) {
                3 -> Color.argb(255, b(0, 0), b(1, 1), b(2, 2))
                4 -> Color.argb(b(3, 3), b(0, 0), b(1, 1), b(2, 2))
                6 -> Color.argb(255, b(0, 1), b(2, 3), b(4, 5))
                8 -> Color.argb(b(6, 7), b(0, 1), b(2, 3), b(4, 5))
                else -> null
            }
        }
        rgbRegex.matchEntire(s)?.let { m ->
            val r = m.groupValues[1].toIntOrNull() ?: return null
            val g = m.groupValues[2].toIntOrNull() ?: return null
            val b = m.groupValues[3].toIntOrNull() ?: return null
            if (r > 255 || g > 255 || b > 255) return null
            val rawA = m.groupValues[4]
            val a = when {
                rawA.isEmpty() -> 1.0
                rawA.endsWith("%") -> (rawA.dropLast(1).toDoubleOrNull() ?: return null) / 100.0
                else -> rawA.toDoubleOrNull() ?: return null
            }
            if (a < 0.0 || a > 1.0) return null
            return Color.argb((a * 255.0).roundToInt().coerceIn(0, 255), r, g, b)
        }
        return null
    }

    fun contrastInk(bgArgb: Int): Int {
        fun lin(c: Int): Double {
            val v = c / 255.0
            return if (v <= 0.03928) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
        }
        val lum = 0.2126 * lin(Color.red(bgArgb)) + 0.7152 * lin(Color.green(bgArgb)) + 0.0722 * lin(Color.blue(bgArgb))
        return if (lum > 0.36) 0xFF15171C.toInt() else 0xFFFFFFFF.toInt()
    }

    fun resolveKey(spec: BadgeSpec, selected: Boolean, night: Boolean, density: Float, fontScale: Float): BadgeKey {
        val defaultRestBg = if (night) 0xFF1F242C.toInt() else 0xFFFFFFFF.toInt()
        val defaultRestFg = if (night) 0xFFF5F7FA.toInt() else 0xFF15171C.toInt()
        val defaultRestBorder = if (night) 0x38FFFFFF.toInt() else 0x24000000.toInt()
        val defaultSelBg = if (night) 0xFFFFFFFF.toInt() else 0xFF15171C.toInt()
        val defaultSelFg = if (night) 0xFF15171C.toInt() else 0xFFFFFFFF.toInt()
        val ringColor = if (night) 0xFF60A5FA.toInt() else 0xFF0A66FF.toInt()

        val authored = spec.base.any
        val restBg = spec.base.backgroundColor?.resolve(night) ?: defaultRestBg
        val restFg = spec.base.color?.resolve(night) ?: if (spec.base.backgroundColor != null) contrastInk(restBg) else defaultRestFg
        val restBorder = spec.base.borderColor?.resolve(night) ?: defaultRestBorder

        val bg: Int
        val fg: Int
        val border: Int
        val borderWidthDp: Float
        if (selected) {
            val sel = spec.selected
            if (sel != null && sel.any) {
                bg = sel.backgroundColor?.resolve(night) ?: restBg
                fg = sel.color?.resolve(night) ?: if (sel.backgroundColor != null) contrastInk(bg) else restFg
                border = sel.borderColor?.resolve(night) ?: restBorder
                borderWidthDp = 1f
            } else if (authored) {
                bg = restBg
                fg = restFg
                border = ringColor
                borderWidthDp = 2f
            } else {
                bg = defaultSelBg
                fg = defaultSelFg
                border = defaultSelBg
                borderWidthDp = 1f
            }
        } else {
            bg = restBg
            fg = restFg
            border = restBorder
            borderWidthDp = 1f
        }
        val clampedScale = fontScale.coerceIn(0.85f, 1.5f)
        return BadgeKey(
            label = spec.label,
            bg = bg,
            fg = fg,
            border = border,
            borderWidthDp = borderWidthDp,
            selected = selected,
            densityBucket = (density * 100f).roundToInt(),
            fontScaleBucket = (clampedScale * 100f).roundToInt(),
            night = night,
        )
    }

    fun renderBitmap(key: BadgeKey): RenderedBadge {
        val density = key.densityBucket / 100f
        val fontScale = key.fontScaleBucket / 100f
        val scaleBoost = if (key.selected) 1.06f else 1f
        val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
            color = key.fg
            textSize = 13f * density * fontScale * scaleBoost
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            fontFeatureSettings = "tnum"
        }
        val padH = 10f * density * scaleBoost
        val padV = 5f * density * scaleBoost
        val maxTextW = max(24f * density, 180f * density - padH * 2f)
        val ellipsized = TextUtils.ellipsize(key.label, textPaint, maxTextW, TextUtils.TruncateAt.END).toString()
        val textW = min(maxTextW, textPaint.measureText(ellipsized))
        val fm = textPaint.fontMetrics
        val textH = fm.descent - fm.ascent
        val pillW = max(28f * density * scaleBoost, ceil(textW + padH * 2f))
        val pillH = max(28f * density * scaleBoost, ceil(textH + padV * 2f))
        val shadowPad = ceil(4f * density)
        val minTouch = ceil(48f * density)
        val bmpW = max(minTouch, ceil(pillW + shadowPad * 2f)).toInt()
        val bmpH = max(minTouch, ceil(pillH + shadowPad * 2f)).toInt()

        val bitmap = Bitmap.createBitmap(bmpW, bmpH, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val left = (bmpW - pillW) / 2f
        val top = (bmpH - pillH) / 2f
        val rect = RectF(left, top, left + pillW, top + pillH)
        val radius = pillH / 2f

        val shadowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = if (key.selected) 0x44000000 else 0x2E000000
            style = Paint.Style.FILL
        }
        val shadowRect = RectF(rect).apply { offset(0f, 1.5f * density) }
        canvas.drawRoundRect(shadowRect, radius, radius, shadowPaint)

        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = key.bg
            style = Paint.Style.FILL
        }
        canvas.drawRoundRect(rect, radius, radius, fillPaint)

        val borderPx = key.borderWidthDp * density
        if (Color.alpha(key.border) > 0 && borderPx > 0f) {
            val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = key.border
                style = Paint.Style.STROKE
                strokeWidth = borderPx
            }
            val inset = borderPx / 2f
            val strokeRect = RectF(rect.left + inset, rect.top + inset, rect.right - inset, rect.bottom - inset)
            canvas.drawRoundRect(strokeRect, max(0f, radius - inset), max(0f, radius - inset), strokePaint)
        }

        val textX = left + (pillW - textW) / 2f
        val baseline = top + (pillH - textH) / 2f - fm.ascent
        canvas.drawText(ellipsized, textX, baseline, textPaint)

        return RenderedBadge(bitmap, (top / bmpH.toFloat()).coerceIn(0f, 1f))
    }
}

private val MAP_TYPES = mapOf(
    "normal" to GoogleMap.MAP_TYPE_NORMAL, "satellite" to GoogleMap.MAP_TYPE_SATELLITE,
    "hybrid" to GoogleMap.MAP_TYPE_HYBRID, "terrain" to GoogleMap.MAP_TYPE_TERRAIN,
)

private fun parseMapId(props: JSONObject): String? =
    if (props.isNull("android.mapId")) null else props.opt("android.mapId")?.toString()?.trim()?.ifEmpty { null }

private class Entry(val id: String, var mapId: String?, val emit: ((String, String) -> Unit)?) {
    var lastMapId: String? = mapId
    var lastBadType: String? = null
    var mapType: Int? = null
    var map: OneMap? = null
    var phase = 0 // Pending lifecycle: 0=uncreated, 1=created, 2=started, 3=resumed, -1=destroyed.
    var savedState: android.os.Bundle? = null
    fun pendingLifecycle(event: ViewLifecycle, state: android.os.Bundle?) {
        if (phase < 0) return
        when (event) {
            ViewLifecycle.CREATE -> if (phase == 0) { phase = 1; savedState = state?.let { android.os.Bundle(it) } }
            ViewLifecycle.START -> if (phase == 1) phase = 2
            ViewLifecycle.RESUME -> if (phase >= 1) phase = 3
            ViewLifecycle.PAUSE -> if (phase == 3) phase = 2
            ViewLifecycle.STOP -> if (phase >= 2) phase = 1
            ViewLifecycle.DESTROY -> { phase = -1; savedState = null }
            ViewLifecycle.SAVE_INSTANCE_STATE -> if (state != null) savedState?.let(state::putAll)
            ViewLifecycle.LOW_MEMORY -> {}
        }
    }
}

private class HostedMapView : MapView {
    var owner: OneMap? = null
    constructor(context: Context) : super(context)
    constructor(context: Context, options: GoogleMapOptions) : super(context, options)
    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        // Reserve the map's pan before a parent can intercept the move that crosses touch slop.
        if (event.actionMasked == MotionEvent.ACTION_DOWN) parent?.requestDisallowInterceptTouchEvent(true)
        return super.dispatchTouchEvent(event)
    }
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        owner?.refreshBadges(newConfig)
    }
}

/** One map: its props, its markers, and what it tells the app. */
private class OneMap(
    val id: String, val view: MapView, val plain: Boolean, initialProps: JSONObject,
    private var pendingMapType: Int?, val emit: (String, String) -> Unit, val log: (String) -> Unit,
) {
    private var map: GoogleMap? = null
    private var props = JSONObject(initialProps.toString())
    private var first = true
    private var restoredCameraProps: JSONObject? = null
    private val markers = LinkedHashMap<String, Marker>()
    private val specs = LinkedHashMap<String, MarkerSpec>()
    private val iconCache = LruCache<BadgeKey, Pair<BitmapDescriptor, Float>>(256)
    private val warnedColors = HashSet<String>()
    private var currentSelected = ""
    private var appliedMapType: Int? = null
    private var savedMapType: Int? = null
    init { check(pendingMapType == null || pendingMapType in MAP_TYPES.values) }

    // Compare authored camera values across reader replacement, independently of the SDK's saved camera.
    fun restore(state: android.os.Bundle?) {
        restoredCameraProps = state?.getString("exact.maps.cameraProps")?.let(::JSONObject)
        savedMapType = if (state?.containsKey("exact.maps.savedMapType") == true) state.getInt("exact.maps.savedMapType") else null
    }

    fun save(state: android.os.Bundle) {
        val camera = if (first) restoredCameraProps else JSONObject().also { saved ->
            for (key in listOf("latitude", "longitude", "zoomLevel")) props.opt(key)?.let { saved.put(key, it) }
        }
        camera?.let { state.putString("exact.maps.cameraProps", it.toString()) }
        savedMapType?.let { state.putInt("exact.maps.savedMapType", it) }
    }

    fun ready(m: GoogleMap) {
        map = m
        if (plain) {
            m.mapType = GoogleMap.MAP_TYPE_NONE
            m.addTileOverlay(TileOverlayOptions().tileProvider(PlainTiles).zIndex(-1f))
        }
        m.setOnMarkerClickListener { marker ->
            val id = marker.tag as? String ?: return@setOnMarkerClickListener false
            if (id != currentSelected) {
                log("map ${this.id}: selected $id")
                props.put("selected", id)
                applySelection(id, fromUser = true)
                emit("change", id)
            }
            specs[id]?.badge != null && specs[id]?.title.isNullOrEmpty()
        }
        m.setOnMapClickListener {
            if (currentSelected.isNotEmpty()) {
                log("map $id: selected none")
                props.put("selected", "")
                applySelection("", fromUser = true)
                emit("change", "")
            }
        }
        m.setOnCameraIdleListener {
            val c = m.cameraPosition
            val round = { v: Double, places: Int -> Math.pow(10.0, places.toDouble()).let { k -> (v * k).roundToLong() / k } }
            val camera = JSONObject().put("latitude", round(c.target.latitude, 6)).put("longitude", round(c.target.longitude, 6))
                .put("zoom", round(c.zoom.toDouble(), 3))
                .put("android", JSONObject().put("bearing", round(c.bearing.toDouble(), 2)).put("tilt", round(c.tilt.toDouble(), 2)))
            log("map $id: moveend ${camera.get("latitude")} ${camera.get("longitude")} ${camera.get("zoom")}")
            emit("message", JSONObject().put("exact:event", "moveend").put("args", JSONArray().put(camera)).toString())
        }
        log("map $id: ${if (plain) "plain" else "live"} tiles")
        val kept = props
        props = JSONObject()
        first = true
        set(kept, pendingMapType)
        MapsModule.hatch?.invoke(m)
    }

    fun refreshBadges(config: Configuration) {
        iconCache.evictAll()
        for ((markerId, spec) in specs) {
            if (spec.badge != null) {
                markers[markerId]?.let { updateMarkerVisual(it, spec, markerId == currentSelected, config) }
            }
        }
    }

    private fun parseColor(raw: String?): SchemeColor? {
        if (raw.isNullOrEmpty()) return null
        val parsed = BadgeStyle.parseCssColor(raw)
        if (parsed == null && warnedColors.add(raw)) {
            log("map $id: invalid badge color $raw")
        }
        return parsed
    }

    private fun parseBadgeColors(obj: JSONObject?): BadgeColorsSpec? {
        if (obj == null) return null
        return BadgeColorsSpec(
            backgroundColor = parseColor(obj.optString("backgroundColor").ifEmpty { null }),
            color = parseColor(obj.optString("color").ifEmpty { null }),
            borderColor = parseColor(obj.optString("borderColor").ifEmpty { null }),
        )
    }

    private fun parseBadge(obj: JSONObject?): BadgeSpec? {
        if (obj == null) return null
        val label = BadgeStyle.normalizeLabel(obj.optString("label"))
        if (label.isEmpty()) return null
        val base = parseBadgeColors(obj) ?: BadgeColorsSpec(null, null, null)
        return BadgeSpec(label = label, base = base, selected = parseBadgeColors(obj.optJSONObject("selected")))
    }

    private fun parseMarkers(raw: String): List<MarkerSpec> {
        val list = try { JSONArray(raw) } catch (_: Exception) { JSONArray() }
        val out = ArrayList<MarkerSpec>(list.length())
        for (i in 0 until list.length()) {
            val o = list.optJSONObject(i) ?: continue
            val id = o.optString("id")
            if (id.isEmpty()) continue
            val lat = o.optDouble("latitude")
            val lon = o.optDouble("longitude")
            if (lat.isNaN() || lon.isNaN()) continue
            val z = o.optDouble("zIndex").let { if (it.isNaN()) 0f else it.toFloat() }
            out.add(MarkerSpec(
                id = id,
                latitude = lat,
                longitude = lon,
                title = o.optString("title").ifEmpty { null },
                badge = parseBadge(o.optJSONObject("badge")),
                zIndex = z,
            ))
        }
        return out
    }

    private fun badgeDescriptor(spec: BadgeSpec, selected: Boolean, config: Configuration): Pair<BitmapDescriptor, Float>? {
        val dm = view.resources.displayMetrics
        val night = (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        val key = BadgeStyle.resolveKey(spec, selected, night, dm.density, config.fontScale)
        iconCache.get(key)?.let { return it }
        val rendered = BadgeStyle.renderBitmap(key)
        return try {
            val desc = BitmapDescriptorFactory.fromBitmap(rendered.bitmap)
            val entry = desc to rendered.infoWindowAnchorV
            iconCache.put(key, entry)
            entry
        } catch (_: Exception) {
            null
        }
    }

    private fun updateMarkerVisual(marker: Marker, spec: MarkerSpec, selected: Boolean, config: Configuration = view.resources.configuration) {
        marker.position = LatLng(spec.latitude, spec.longitude)
        marker.title = spec.title
        marker.zIndex = spec.zIndex + if (selected) 100000f else 0f
        if (spec.badge != null) {
            badgeDescriptor(spec.badge, selected, config)?.let { (icon, infoV) ->
                marker.setIcon(icon)
                marker.setAnchor(0.5f, 0.5f)
                marker.setInfoWindowAnchor(0.5f, infoV)
            }
        } else {
            try { marker.setIcon(BitmapDescriptorFactory.defaultMarker()) } catch (_: Exception) {}
            marker.setAnchor(0.5f, 1.0f)
            marker.setInfoWindowAnchor(0.5f, 0.0f)
        }
    }

    private fun applySelection(nextSelected: String, fromUser: Boolean) {
        val prev = currentSelected
        currentSelected = nextSelected
        if (prev.isNotEmpty() && prev != nextSelected) {
            specs[prev]?.let { s -> markers[prev]?.let { updateMarkerVisual(it, s, false) } }
            markers[prev]?.hideInfoWindow()
        }
        if (nextSelected.isNotEmpty()) {
            specs[nextSelected]?.let { s ->
                markers[nextSelected]?.let { m ->
                    updateMarkerVisual(m, s, true)
                    if (!fromUser && !s.title.isNullOrEmpty()) m.showInfoWindow()
                }
            }
        }
    }

    private fun applyMapType(m: GoogleMap, nextType: Int?) {
        if (plain) return
        if (nextType != null && nextType != appliedMapType) {
            if (savedMapType == null) savedMapType = m.mapType
            m.mapType = nextType
        } else if (nextType == null && savedMapType != null) {
            m.mapType = savedMapType!!
            savedMapType = null
        }
        appliedMapType = nextType
        check((savedMapType != null) == (appliedMapType != null))
    }

    fun set(next: JSONObject, nextMapType: Int?) {
        check(nextMapType == null || nextMapType in MAP_TYPES.values)
        pendingMapType = nextMapType
        val m = map
        if (m == null) { props = JSONObject(next.toString()); return }
        applyMapType(m, nextMapType)
        val changed = { k: String -> first || next.opt(k)?.toString() != props.opt(k)?.toString() }
        val restored = restoredCameraProps
        val cameraChanged = { k: String ->
            val previous = restored ?: props
            val before = previous.optDouble(k)
            val after = next.optDouble(k)
            (first && restored == null) || if (!before.isNaN() && !after.isNaN()) before != after
                else next.opt(k)?.toString() != previous.opt(k)?.toString()
        }
        val animate = !first
        val latitude = if (cameraChanged("latitude")) next.optDouble("latitude").takeIf { !it.isNaN() } else null
        val longitude = if (cameraChanged("longitude")) next.optDouble("longitude").takeIf { !it.isNaN() } else null
        val centre = if (latitude != null || longitude != null) m.cameraPosition.target.let {
            LatLng(latitude ?: it.latitude, longitude ?: it.longitude)
        } else null
        val zoom = if (cameraChanged("zoomLevel")) next.optString("zoomLevel").toFloatOrNull() ?: (if (first && restored == null) 12f else null) else null
        val update = if (centre != null || zoom != null) CameraUpdateFactory.newCameraPosition(
            CameraPosition.Builder(m.cameraPosition).apply {
                centre?.let { target(it) }
                zoom?.let { zoom(it) }
            }.build()
        ) else null
        if (update != null) if (animate) m.animateCamera(update) else m.moveCamera(update)
        val selected = next.optString("selected")
        if (changed("markers")) {
            val incoming = parseMarkers(next.optString("markers", "[]"))
            val nextIds = incoming.mapTo(HashSet()) { it.id }
            val removed = markers.keys.filter { it !in nextIds }
            for (id in removed) {
                markers.remove(id)?.remove()
                specs.remove(id)
            }
            val config = view.resources.configuration
            for (spec in incoming) {
                val isSelected = spec.id == selected
                val oldSpec = specs[spec.id]
                val existing = markers[spec.id]
                val name = BadgeStyle.accessibleName(spec.title, spec.badge?.label, spec.id)
                if (existing != null && oldSpec != null && BadgeStyle.accessibleName(oldSpec.title, oldSpec.badge?.label, oldSpec.id) == name) {
                    specs[spec.id] = spec
                    if (oldSpec != spec || isSelected != (spec.id == currentSelected)) {
                        updateMarkerVisual(existing, spec, isSelected, config)
                    }
                } else {
                    existing?.remove()
                    val options = MarkerOptions()
                        .position(LatLng(spec.latitude, spec.longitude))
                        .title(spec.title)
                        .contentDescription(name)
                        .zIndex(spec.zIndex + if (isSelected) 100000f else 0f)
                    if (spec.badge != null) {
                        badgeDescriptor(spec.badge, isSelected, config)?.let { (icon, infoV) ->
                            options.icon(icon).anchor(0.5f, 0.5f).infoWindowAnchor(0.5f, infoV)
                        }
                    }
                    m.addMarker(options)?.let {
                        it.tag = spec.id
                        markers[spec.id] = it
                        specs[spec.id] = spec
                    }
                }
            }
        }
        if (changed("selected") || changed("markers")) {
            applySelection(selected, fromUser = false)
            markers.forEach { (id, marker) ->
                if (id == selected && !specs[id]?.title.isNullOrEmpty()) marker.showInfoWindow()
                else marker.hideInfoWindow()
            }
        }
        next.optString("aria-label").ifEmpty { null }?.let { view.contentDescription = it }
        props = JSONObject(next.toString())
        first = false
        restoredCameraProps = null
    }
}

/** §12's plain tiles: a flat colour with each tile's top and left edges, the same at every zoom. */
private object PlainTiles : TileProvider {
    private val png: ByteArray by lazy {
        val side = 256
        val bitmap = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(0xFFE8ECEF.toInt())
        val edge = Paint().apply { color = 0xFFC9D1D8.toInt(); strokeWidth = 1f }
        canvas.drawLine(0f, 0f, side.toFloat(), 0f, edge)
        canvas.drawLine(0f, 0f, 0f, side.toFloat(), edge)
        ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }

    override fun getTile(x: Int, y: Int, zoom: Int): Tile = Tile(256, 256, png)
}
