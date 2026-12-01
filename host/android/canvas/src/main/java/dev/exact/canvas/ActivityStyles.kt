package dev.exact.canvas

import android.app.Notification
import android.graphics.Color
import android.graphics.drawable.Icon
import org.json.JSONArray
import org.json.JSONObject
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
}
