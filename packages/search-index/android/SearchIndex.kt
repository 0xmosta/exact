// @exact/search-index on Android (LLP 1133.023 D4, §9): the mirror only. Android documents no system search that a
// third-party app's content reaches (AppSearch's platform storage names no surface), so the entries are kept in the
// app's files, where they answer `contentIndexEntries` and will resolve AppFunctions' entity parameters (D9). The file
// and its limits are the Apple host's (`ContentIndex.swift`): an entry's identity is its kind and id, at most 5,000
// entries, and at most 1,024 bytes of title, description and URL each; a change past them refuses whole.
package exact.searchindex

import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.WidgetNotify
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

class SearchIndexModule(context: ExtensionContext) : ExactExtension(context) {
    private companion object {
        const val MOST = 5_000
        const val TEXT_BYTES = 1_024
        const val MAX_INDEX_BYTES = 10 * 1024 * 1024
    }

    private val file get() = File(context.application.filesDir, "exact-content-index.json")

    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) {
        var changed = true
        val refused = when (name) {
            "setContentIndex" -> set(args.optString("kind").takeIf { args.has("kind") }, args.optJSONArray("entries") ?: JSONArray(), args.opt("within"))
            "addContentIndexEntry" -> add(args.optJSONObject("description") ?: JSONObject(), args.opt("within"))
            "deleteContentIndexEntry" -> {
                val (err, didChange) = delete(args.optString("id"))
                changed = didChange
                err
            }
            "contentIndexEntries" -> return reply(JSONObject().put("exact:answer", JSONArray(load().map { JSONObject(it.toString()).apply { remove("within") } })))
            else -> return reply(JSONObject().put("error", "NotSupportedError"))
        }
        if (refused != null) return reply(JSONObject().put("error", refused))
        if (changed) context.changed("search-index.contentIndexEntries")
        reply(JSONObject())
    }

    private fun key(e: JSONObject) = e.optString("kind") + ":" + e.optString("id")

    private fun load(): List<JSONObject> = try {
        val entries = JSONObject(file.readText()).getJSONArray("entries")
        (0 until entries.length()).map { entries.getJSONObject(it) }
    } catch (_: Exception) { emptyList() }

    /** Persist [entries] atomically without ever deleting the existing index on rename failure, wrapped in a
     * pre-mutation widget invalidation guard so `:widgets` never serves stale entity timelines across crashes. */
    private fun persist(entries: List<JSONObject>): String? {
        val app = context.application
        if (!WidgetNotify.beginSearchIndexWrite(app)) return "IOError"
        var saved = false
        var ended = false
        try {
            saved = save(entries)
        } finally {
            ended = WidgetNotify.endSearchIndexWrite(app, saved)
        }
        return if (saved && ended) null else "IOError"
    }

    private fun save(entries: List<JSONObject>): Boolean {
        val parent = file.parentFile ?: return false
        if (!parent.isDirectory && !parent.mkdirs()) return false
        // Stage inside a backup-excluded sibling directory on the same filesystem so an interrupted write
        // can never leave a temp file eligible for Android Auto Backup while preserving ATOMIC_MOVE.
        val stagingDir = File(parent, ".exact-content-index.tmp")
        if (!stagingDir.isDirectory && !stagingDir.mkdirs()) return false
        stagingDir.listFiles()?.forEach { runCatching { it.delete() } }
        // Clean up any legacy pre-staging temp file left by an interrupted write on an earlier install.
        runCatching { File(parent, "${file.name}.new").delete() }
        val next = File(stagingDir, "${java.util.UUID.randomUUID()}.tmp")
        return try {
            FileOutputStream(next).use { out ->
                out.write(JSONObject().put("entries", JSONArray(entries)).toString().toByteArray(Charsets.UTF_8))
                out.fd.sync()
            }
            try {
                Files.move(next.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                true
            } catch (_: AtomicMoveNotSupportedException) {
                next.renameTo(file)
            }
        } catch (_: Exception) {
            false
        } finally {
            if (next.exists()) runCatching { next.delete() }
        }
    }

    private fun refusal(entries: List<JSONObject>): String? {
        if (entries.size > MOST) return "QuotaExceededError"
        for (e in entries) {
            val url = e.optString("url")
            if (e.optString("id").isEmpty() || e.optString("title").isEmpty() || !url.startsWith("/") || url.startsWith("//")) return "TypeError"
            if (e.has("within") && !e.isNull("within")) {
                val parents = e.optJSONArray("within") ?: return "TypeError"
                if ((0 until parents.length()).any { parents.optString(it).isEmpty() || parents.get(it) !is String }) return "TypeError"
            }
            val text = listOf("title", "description", "url").joinToString("") { e.optString(it) }
            if (text.toByteArray(Charsets.UTF_8).size > TEXT_BYTES) return "QuotaExceededError"
        }
        if (JSONObject().put("entries", JSONArray(entries)).toString().toByteArray(Charsets.UTF_8).size > MAX_INDEX_BYTES) {
            return "QuotaExceededError"
        }
        return null
    }

    /** The entries of `kind` replaced by `entries`, in their order; the other kinds kept. */
    private fun set(kind: String?, entries: JSONArray, within: Any?): String? {
        val copies = (0 until entries.length()).map { i -> JSONObject(entries.getJSONObject(i).toString()).also { if (kind != null) it.put("kind", kind) } }
        val tagged = placed(copies, within) ?: return "TypeError"
        val all = load().filter { it.optString("kind") != (kind ?: "") } + tagged
        return refusal(all) ?: persist(all)
    }

    private fun placed(entries: List<JSONObject>, within: Any?): List<JSONObject>? {
        if (within == null || within == JSONObject.NULL) return entries
        val rows = within as? JSONArray ?: return null
        for (i in 0 until rows.length()) {
            val row = rows.optJSONObject(i) ?: return null
            val parents = row.optJSONArray("within") ?: return null
            if ((0 until parents.length()).any { parents.optString(it).isEmpty() || parents.get(it) !is String }) return null
            val entry = entries.firstOrNull { it.optString("id") == row.optString("id") } ?: return null
            entry.put("within", parents)
        }
        return entries
    }

    private fun add(description: JSONObject, within: Any?): String? {
        val entry = JSONObject(description.toString())
        if (within != null && within != JSONObject.NULL) entry.put("within", within)
        val all = load().filter { key(it) != key(entry) } + entry
        return refusal(all) ?: persist(all)
    }

    private fun delete(id: String): Pair<String?, Boolean> {
        val was = load()
        val now = was.filter { it.optString("id") != id }
        if (now.size == was.size) return null to false
        val err = persist(now)
        return err to (err == null)
    }
}
