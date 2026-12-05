package dev.exact.widgets

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption

/**
 * The app's widget rows as its build wrote them (`res/raw/exact_widgets.json`, app/build.gradle.kts): each Android
 * widget's kind, title, description, preview props, privacy/secret flags, default preview dimensions, and configuration
 * parameters (`enum` and `entity`).
 */
internal class Row(
    val kind: String,
    val title: String,
    val description: String,
    val preview: String,
    val parameters: List<Parameter>,
    val requiresSecrets: Boolean = false,
    val defaultWidthDp: Float = 168f,
    val defaultHeightDp: Float = 180f,
) {
    sealed class Parameter(val name: String, val title: String) {
        class Enum(
            name: String,
            title: String,
            val default: String,
            val values: List<Pair<String, String>>,
        ) : Parameter(name, title)

        class Entity(
            name: String,
            title: String,
            val entity: String,
            val entityTitle: String,
            val within: String? = null,
        ) : Parameter(name, title)
    }

    /** The configuration a placement uses with no choices of its own: each enum's default and null for each entity. */
    fun defaults(): JSONObject = JSONObject().also { o ->
        for (p in parameters) {
            when (p) {
                is Parameter.Enum -> o.put(p.name, p.default)
                is Parameter.Entity -> o.put(p.name, JSONObject.NULL)
            }
        }
    }

    /**
     * Normalize [saved] against this row's current parameters into a deterministic, sorted-keys JSON string.
     * Unknown or removed parameters are dropped; removed enum choices fall back to their defaults; saved entity IDs
     * absent from [publishedEntities] are kept (e.g., across sign-out), while a child entity parameter with `within`
     * whose saved ID is published under a different parent emits `null` so runtime stays aligned with Configure.
     */
    fun canonicalize(
        saved: JSONObject?,
        publishedEntities: Map<String, List<ContentEntities.Entry>>? = null,
    ): String? {
        if (parameters.isEmpty()) return null
        val entityValues = HashMap<String, String?>()
        for (p in parameters) {
            if (p is Parameter.Entity) {
                entityValues[p.name] = saved?.takeIf { it.has(p.name) && !it.isNull(p.name) }
                    ?.optString(p.name)
                    ?.takeIf { it.isNotEmpty() }
            }
        }
        // Resolve `within` parent-child consistency iteratively (handling multi-level chains cleanly).
        if (publishedEntities != null) {
            var changed = true
            while (changed) {
                changed = false
                for (p in parameters) {
                    if (p !is Parameter.Entity || p.within == null) continue
                    val childId = entityValues[p.name] ?: continue
                    val parentParam = parameters.filterIsInstance<Parameter.Entity>()
                        .firstOrNull { it.entity == p.within && it.name != p.name } ?: continue
                    val parentId = entityValues[parentParam.name] ?: continue
                    val entry = publishedEntities[p.entity]?.firstOrNull { it.id == childId } ?: continue
                    if (entry.within != null && parentId !in entry.within) {
                        entityValues[p.name] = null
                        changed = true
                    }
                }
            }
        }
        val sb = StringBuilder("{")
        val ordered = parameters.sortedBy { it.name }
        for ((index, p) in ordered.withIndex()) {
            if (index > 0) sb.append(',')
            sb.append(JSONObject.quote(p.name)).append(':')
            when (p) {
                is Parameter.Enum -> {
                    val raw = saved?.takeIf { it.has(p.name) && !it.isNull(p.name) }?.optString(p.name)
                    val valid = raw?.takeIf { candidate -> p.values.any { it.first == candidate } } ?: p.default
                    sb.append(JSONObject.quote(valid))
                }
                is Parameter.Entity -> {
                    val raw = entityValues[p.name]
                    if (raw != null) sb.append(JSONObject.quote(raw)) else sb.append("null")
                }
            }
        }
        sb.append('}')
        return sb.toString()
    }

    companion object {
        internal var testRows: List<Row>? = null

        fun all(context: Context): List<Row> {
            testRows?.let { return it }
            val id = context.resources.getIdentifier("exact_widgets", "raw", context.packageName)
            if (id == 0) return emptyList()
            val text = context.resources.openRawResource(id).use { it.readBytes().decodeToString() }
            val rows = JSONArray(text)
            return List(rows.length()) { parse(rows.getJSONObject(it)) }
        }

        fun of(context: Context, kind: String): Row? = all(context).firstOrNull { it.kind == kind }

        private fun optNonNullString(o: JSONObject, key: String, fallback: String = ""): String =
            if (o.isNull(key)) fallback else (o.opt(key) as? String) ?: fallback

        fun parse(o: JSONObject): Row {
            val parameters = o.optJSONObject("configuration")?.optJSONArray("parameters")
            val parsed = if (parameters == null) emptyList() else buildList {
                for (i in 0 until parameters.length()) {
                    val p = parameters.getJSONObject(i)
                    val name = p.getString("name")
                    val title = optNonNullString(p, "title", name)
                    when (optNonNullString(p, "type")) {
                        "entity" -> {
                            val entity = optNonNullString(p, "entity").takeIf { it.isNotEmpty() } ?: continue
                            val entityTitle = optNonNullString(p, "entityTitle", entity).ifEmpty { entity }
                            val within = optNonNullString(p, "within").takeIf { it.isNotEmpty() }
                            add(Parameter.Entity(name, title, entity, entityTitle, within))
                        }
                        "enum" -> {
                            val values = p.optJSONArray("values") ?: continue
                            val choices = List(values.length()) { j ->
                                values.getJSONObject(j).let {
                                    val v = it.getString("value")
                                    v to optNonNullString(it, "title", v)
                                }
                            }
                            if (choices.isEmpty()) continue
                            val default = optNonNullString(p, "default", choices.first().first).ifEmpty { choices.first().first }
                            add(Parameter.Enum(name, title, default, choices))
                        }
                        else -> continue
                    }
                }
            }
            val kind = o.getString("kind")
            return Row(
                kind = kind,
                title = optNonNullString(o, "title", kind).ifEmpty { kind },
                description = optNonNullString(o, "description", ""),
                preview = o.optJSONObject("preview")?.toString() ?: "{}",
                parameters = parsed,
                requiresSecrets = o.optBoolean("requiresSecrets", false),
                defaultWidthDp = o.optDouble("defaultWidthDp", 168.0).toFloat().coerceAtLeast(60f),
                defaultHeightDp = o.optDouble("defaultHeightDp", 180.0).toFloat().coerceAtLeast(60f),
            )
        }
    }
}

/**
 * Reads published content-index entries from `filesDir/exact-content-index.json` written by `@exact/search-index`
 * so widget configuration offers the app's own entities without starting the app process.
 */
internal object ContentEntities {
    private const val MAX_INDEX_BYTES = 10L * 1024L * 1024L

    data class Entry(
        val id: String,
        val title: String,
        val description: String,
        /** `null` when `"within"` is absent/null (belongs to every parent); `emptyList()` when `"within": []` (none). */
        val within: List<String>? = null,
    )

    /** Parse `exact-content-index.json` once from a single opened stream (bounded at 10 MiB) and group by entity kind.
     * Returns `emptyMap()` when no index file exists yet, or `null` when an existing file is unreadable, oversized,
     * symlinked, or malformed so scoped `within` validation fails closed rather than trusting an empty map. */
    fun readAll(context: Context): Map<String, List<Entry>>? {
        val path = File(context.filesDir, "exact-content-index.json").toPath()
        if (!Files.exists(path, LinkOption.NOFOLLOW_LINKS)) return emptyMap()
        val raw = runCatching {
            if (Files.isSymbolicLink(path) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return null
            Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { input ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(16 * 1024)
                var total = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n
                    if (total > MAX_INDEX_BYTES) return null
                    out.write(buf, 0, n)
                }
                out.toString(Charsets.UTF_8.name())
            }
        }.getOrNull() ?: return null
        val entries = runCatching { JSONObject(raw).optJSONArray("entries") }.getOrNull()
            ?: return null
        val grouped = LinkedHashMap<String, MutableList<Entry>>()
        for (i in 0 until entries.length()) {
            val e = entries.optJSONObject(i) ?: continue
            val kind = if (e.isNull("kind")) "" else (e.opt("kind") as? String).orEmpty()
            val id = if (e.isNull("id")) "" else (e.opt("id") as? String).orEmpty()
            val title = if (e.isNull("title")) "" else (e.opt("title") as? String).orEmpty()
            if (kind.isEmpty() || id.isEmpty() || title.isEmpty()) continue
            val parents = if (!e.has("within") || e.isNull("within")) {
                null
            } else {
                val withinArr = e.optJSONArray("within") ?: return null
                buildList<String>(withinArr.length()) {
                    for (j in 0 until withinArr.length()) {
                        if (withinArr.isNull(j)) return null
                        val p = (withinArr.opt(j) as? String)?.takeIf { it.isNotEmpty() } ?: return null
                        add(p)
                    }
                }
            }
            val description = if (e.isNull("description")) "" else (e.opt("description") as? String).orEmpty()
            grouped.getOrPut(kind) { ArrayList() }
                .add(Entry(id = id, title = title, description = description, within = parents))
        }
        return grouped
    }

    fun read(context: Context, entityKind: String): List<Entry> = readAll(context)?.get(entityKind).orEmpty()

    fun filter(entries: List<Entry>, query: String): List<Entry> {
        val needle = query.trim()
        if (needle.isEmpty()) return entries
        return entries.filter {
            it.title.contains(needle, ignoreCase = true) ||
                it.description.contains(needle, ignoreCase = true)
        }
    }
}
