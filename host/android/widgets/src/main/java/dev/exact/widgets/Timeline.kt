package dev.exact.widgets

import org.json.JSONArray
import org.json.JSONObject

/**
 * A refresh's timeline, kept as the last good copy between refreshes (LLP 1126.003 D5): each entry's date (ms since the
 * epoch) and props (JSON), dates strictly increasing.
 */
internal class Timeline(val entries: List<Entry>) {
    class Entry(val date: Double, val props: String)

    /** The entry shown at [now]: the latest not after it, else the first (a timeline that starts in the future). */
    fun current(now: Double): Entry = entries.lastOrNull { it.date <= now } ?: entries.first()

    /** When the entry shown changes next, or null after the last. */
    fun next(now: Double): Double? = entries.firstOrNull { it.date > now }?.date

    /** When the next refresh is due after a good one at [now]: past the last entry, and at least 15 minutes on, as
     * WidgetKit's `.after(max(now + 15 min, last + 1 s))` (LLP 1126 D3). */
    fun refreshDue(now: Double): Double = maxOf(now + RETRY, entries.last().date + 1_000.0)

    fun json(): String = JSONArray(entries.map { JSONObject().put("date", it.date).put("props", JSONObject(it.props)) }).toString()

    companion object {
        /** A failed refresh is tried again this much later (ms), as on iOS. */
        const val RETRY = 15 * 60_000.0

        /** Maximum encoded UTF-8 byte length of a timeline JSON payload (1 MiB). */
        const val MAX_JSON_BYTES = 1 shl 20

        /** Count UTF-8 bytes without allocating a copy, short-circuiting past [MAX_JSON_BYTES]. */
        internal fun exceedsMaxBytes(json: String): Boolean {
            if (json.length > MAX_JSON_BYTES) return true
            var bytes = 0
            var i = 0
            val n = json.length
            while (i < n) {
                val c = json[i].code
                when {
                    c < 0x80 -> bytes += 1
                    c < 0x800 -> bytes += 2
                    c in 0xD800..0xDBFF && i + 1 < n && json[i + 1].code in 0xDC00..0xDFFF -> {
                        bytes += 4
                        i++
                    }
                    else -> bytes += 3
                }
                if (bytes > MAX_JSON_BYTES) return true
                i++
            }
            return false
        }

        /** Whether a refresh explicitly answered an empty timeline `[]` (no entries to display), without parsing or copying large JSON. */
        fun isEmptyArray(json: String): Boolean {
            if (exceedsMaxBytes(json)) return false
            var start = 0
            var end = json.length - 1
            while (start <= end && json[start].isWhitespace()) start++
            while (end >= start && json[end].isWhitespace()) end--
            if (start >= end || json[start] != '[' || json[end] != ']') return false
            for (i in (start + 1) until end) {
                if (!json[i].isWhitespace()) return false
            }
            return true
        }

        /** A refresh's answer, admitted as Apple admits it (`Timeline.swift`): 1 to 100 entries within 1 MiB, dates
         * finite and strictly increasing. Throws what it refuses. */
        fun admit(json: String): Timeline {
            if (exceedsMaxBytes(json)) throw IllegalArgumentException("a timeline over 1 MiB")
            val parsed = runCatching { JSONArray(json) }.getOrElse {
                throw IllegalArgumentException(runCatching { JSONObject(json).getString("error") }.getOrDefault("not a timeline"))
            }
            if (parsed.length() !in 1..100) throw IllegalArgumentException("refresh must return 1 to 100 entries")
            val entries = try {
                List(parsed.length()) {
                    val o = parsed.getJSONObject(it)
                    Entry(o.getDouble("date"), o.getJSONObject("props").toString())
                }
            } catch (e: org.json.JSONException) {
                throw IllegalArgumentException("a timeline entry is not a date and props: ${e.message}")
            }
            for ((i, e) in entries.withIndex()) {
                if (!e.date.isFinite() || (i > 0 && e.date <= entries[i - 1].date)) {
                    throw IllegalArgumentException("timeline dates must be finite and strictly increasing")
                }
            }
            return Timeline(entries)
        }
    }
}
