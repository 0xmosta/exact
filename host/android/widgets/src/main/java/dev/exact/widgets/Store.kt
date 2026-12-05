package dev.exact.widgets

import android.content.Context
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.channels.FileChannel
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.FileAlreadyExistsException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.util.UUID

/**
 * Per-configuration timeline cache, store-revision tracker, delivered OTA generation pointer, preview rate-limit
 * stamp, placement instants, published-revision records, and placement configurations under
 * `noBackupFilesDir/exact-widgets`.
 */
internal class Store(private val context: Context, private val kind: String) {
    private val timelinesDir = File(root(context), "timelines/${kindSlug(kind)}").apply { mkdirs() }

    init {
        cleanupLegacy(context, kind)
    }

    private fun file(configKey: String) = File(timelinesDir, "$configKey.json")

    private fun invalidFile(configKey: String) = File(timelinesDir, ".invalid-$configKey.txt")

    fun delete(configKey: String): Boolean {
        val target = file(configKey)
        if (!target.exists() || target.delete()) return true
        // Fall back to truncating so corrupt 0-byte JSON can never be read back as a valid cached timeline.
        runCatching { FileOutputStream(target, false).close() }
        return !target.exists() || target.length() == 0L
    }

    private fun readMatchingRevision(configKey: String, storeGen: String?): JSONObject? {
        if (isStoreGenerationPending(storeGen)) return null
        val target = file(configKey)
        val obj = runCatching { JSONObject(target.readText()) }.getOrNull() ?: return null
        if (obj.optString("cohort") != cohort(context) ||
            !obj.has("storeGeneration") || obj.isNull("storeGeneration") ||
            obj.optString("storeGeneration") != storeGen
        ) {
            target.delete()
            return null
        }
        return obj
    }

    private fun read(configKey: String, expectedGenKey: String, storeGen: String?): JSONObject? {
        val obj = readMatchingRevision(configKey, storeGen) ?: return null
        // Keep valid cached timelines on generation mismatch so an unloadable OTA cohort does not wipe `"embedded"`.
        if (obj.optString("generation") != expectedGenKey) return null
        return obj
    }

    fun timeline(configKey: String, expectedGenKey: String, storeGen: String?): Timeline? =
        read(configKey, expectedGenKey, storeGen)
            ?.optJSONArray("timeline")
            ?.let { runCatching { Timeline.admit(it.toString()) }.getOrNull() }

    fun due(configKey: String, expectedGenKey: String, storeGen: String?): Double {
        val obj = readMatchingRevision(configKey, storeGen) ?: return 0.0
        return when {
            obj.optString("generation") == expectedGenKey -> obj.optDouble("due", 0.0)
            obj.optString("retryGen") == expectedGenKey -> obj.optDouble("retryDue", 0.0)
            else -> 0.0
        }
    }

    fun isEmptyTimeline(configKey: String, expectedGenKey: String, storeGen: String?): Boolean =
        read(configKey, expectedGenKey, storeGen)?.optBoolean("empty", false) == true

    fun entryId(configKey: String, expectedGenKey: String, storeGen: String?): String? =
        read(configKey, expectedGenKey, storeGen)?.optString("entry")?.ifEmpty { null }

    /** Persist a durable sibling invalidation marker keyed to [supersededEntry] when an empty clear or replacement
     * write fails, so a process restart or failed refresh cannot republish an un-deleted stale timeline. */
    fun markInvalidated(configKey: String, expectedGenKey: String, storeGen: String, supersededEntry: String?): Boolean {
        if (isStoreGenerationPending(storeGen)) return false
        val payload = "${cohort(context)}|$expectedGenKey|$storeGen|${supersededEntry.orEmpty()}"
        return writeAtomic(invalidFile(configKey), payload)
    }

    fun clearInvalidated(configKey: String): Boolean {
        val f = invalidFile(configKey)
        return !f.exists() || f.delete()
    }

    fun isInvalidated(configKey: String, expectedGenKey: String, storeGen: String?): Boolean {
        if (isStoreGenerationPending(storeGen)) return false
        val f = invalidFile(configKey)
        if (!f.exists()) return false
        val raw = runCatching { f.readText().trim() }.getOrNull() ?: return true
        val parts = raw.split('|')
        if (parts.size < 4) return true
        if (parts[0] != cohort(context) || parts[2] != storeGen) {
            clearInvalidated(configKey)
            return false
        }
        // Never delete the marker on generation mismatch: an OTA verification failure or rollback can return
        // to the invalidated generation (e.g. "embedded") while its stale entry still sits on disk.
        if (parts[1] != expectedGenKey) return false
        val current = read(configKey, expectedGenKey, storeGen) ?: return true
        if (current.optBoolean("empty", false)) {
            clearInvalidated(configKey)
            return false
        }
        val currentEntry = current.optString("entry", "")
        if (currentEntry.isNotEmpty() && currentEntry != parts[3]) {
            clearInvalidated(configKey)
            return false
        }
        return true
    }

    fun keep(configKey: String, expectedGenKey: String, storeGen: String, timeline: Timeline, due: Double): Boolean {
        if (isStoreGenerationPending(storeGen)) return false
        val payload = JSONObject()
            .put("cohort", cohort(context))
            .put("generation", expectedGenKey)
            .put("storeGeneration", storeGen)
            .put("entry", UUID.randomUUID().toString())
            .put("savedAt", System.currentTimeMillis())
            .put("due", due)
            .put("timeline", JSONArray(timeline.json()))
        val ok = writeAtomic(file(configKey), payload.toString())
        if (ok) evictOldest(keepName = "$configKey.json", allowEvictingTimelines = true)
        return ok
    }

    fun retry(configKey: String, expectedGenKey: String, storeGen: String?, due: Double, emptyTimeline: Boolean = false): Boolean {
        if (isStoreGenerationPending(storeGen)) return false
        if (!emptyTimeline) {
            val raw = runCatching { JSONObject(file(configKey).readText()) }.getOrNull()
            if (raw != null &&
                raw.optString("cohort") == cohort(context) &&
                !raw.isNull("storeGeneration") &&
                raw.optString("storeGeneration") == storeGen &&
                raw.optString("generation") != expectedGenKey &&
                raw.optJSONArray("timeline") != null
            ) {
                // Keep the valid offline timeline from another generation (e.g. "embedded") intact while recording
                // the retry backoff deadline for `expectedGenKey` so resizes and ticks honor the 15-minute backoff.
                raw.put("retryGen", expectedGenKey).put("retryDue", due)
                return writeAtomic(file(configKey), raw.toString())
            }
        }
        val existing = if (emptyTimeline) {
            JSONObject()
                .put("cohort", cohort(context))
                .put("generation", expectedGenKey)
                .put("storeGeneration", storeGen)
                .put("empty", true)
        } else {
            read(configKey, expectedGenKey, storeGen)
                ?: JSONObject()
                    .put("cohort", cohort(context))
                    .put("generation", expectedGenKey)
                    .put("storeGeneration", storeGen)
        }
        existing.put("savedAt", System.currentTimeMillis()).put("due", due)
        val hasTimeline = existing.optJSONArray("timeline") != null
        val ok = writeAtomic(file(configKey), existing.toString())
        if (ok) evictOldest(keepName = "$configKey.json", allowEvictingTimelines = hasTimeline)
        return ok
    }

    private fun hasCachedTimeline(f: File): Boolean =
        runCatching { JSONObject(f.readText()).optJSONArray("timeline") != null }.getOrDefault(false)

    private fun evictOldest(keepName: String, allowEvictingTimelines: Boolean) {
        val files = timelinesDir.listFiles { f -> f.isFile && f.name.endsWith(".json") && !f.name.startsWith(".") }
            ?: return
        val timelines = ArrayList<File>()
        val stubs = ArrayList<File>()
        for (f in files) {
            if (hasCachedTimeline(f)) timelines += f else stubs += f
        }
        if (allowEvictingTimelines && timelines.size > MAX_CONFIGS) {
            val excess = timelines.size - MAX_CONFIGS
            for (old in timelines.filter { it.name != keepName }.sortedBy { it.lastModified() }.take(excess)) {
                old.delete()
            }
        }
        if (stubs.size > MAX_RETRY_STUBS) {
            val excess = stubs.size - MAX_RETRY_STUBS
            for (old in stubs.filter { it.name != keepName }.sortedBy { it.lastModified() }.take(excess)) {
                old.delete()
            }
        }
    }

    /** A delivered OTA generation location confined to `noBackupFilesDir`, passed to Rust as `(base, rel)`. */
    data class DeliveredGeneration(val base: File, val rel: String) {
        val dir: File get() = File(base, rel)
    }

    data class RetryState(
        val attempts: Int = 0,
        val deferred: Set<Int> = emptySet(),
        val forceRefresh: Boolean = false,
        val retryAt: Double = 0.0,
    )

    companion object {
        /** Maximum distinct configurations cached per widget kind (matching Apple's WidgetTimelineCache.kept). */
        const val MAX_CONFIGS = 8
        /** Separate cap for small retry/empty metadata records so a 9th config never loses its backoff or empty state. */
        private const val MAX_RETRY_STUBS = 64
        internal const val PUBLISHED_UNAVAILABLE = "unavailable"
        private const val TAG = "exact-widgets"
        private const val APP_REVISION_FILE = "app-revision"
        private const val WRITE_PENDING_FILE = "store-write-pending"
        private const val DRAIN_PENDING_FILE = "store-drain-pending"
        private const val SEARCH_PENDING_FILE = "search-index-write-pending"

        internal fun root(context: Context) = File(context.noBackupFilesDir, "exact-widgets").apply { mkdirs() }

        fun cohort(context: Context): String {
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            return "${info.longVersionCode}-${info.lastUpdateTime}"
        }

        fun publishedToken(
            cohort: String,
            genKey: String,
            storeGen: String,
            configKey: String = "default",
        ): String = "$cohort|$genKey|$storeGen|$configKey"

        fun isStoreGenerationPending(gen: String?): Boolean = gen.isNullOrEmpty()

        private fun hasAnyPendingMarker(dir: File): Boolean =
            File(dir, WRITE_PENDING_FILE).exists() ||
                File(dir, DRAIN_PENDING_FILE).exists() ||
                File(dir, SEARCH_PENDING_FILE).exists()

        /**
         * Current non-repeating app revision token:
         * - `null` if any store/secret/storage/drain/search-index write is pending or `app-revision` is corrupt/0-byte;
         * - non-empty unique UUID token otherwise (atomically initialized without overwriting concurrent writes if absent).
         */
        fun storeGeneration(context: Context): String? {
            val dir = root(context)
            if (hasAnyPendingMarker(dir)) return null
            val f = File(dir, APP_REVISION_FILE)
            if (!f.exists()) {
                val initToken = UUID.randomUUID().toString()
                val tmp = File(dir, ".app-revision-init-$initToken.tmp")
                val initialized = runCatching {
                    FileOutputStream(tmp).use { out ->
                        out.write(initToken.toByteArray(Charsets.UTF_8))
                        out.fd.sync()
                    }
                    try {
                        Files.createLink(f.toPath(), tmp.toPath())
                        true
                    } catch (_: FileAlreadyExistsException) {
                        true
                    } catch (_: Throwable) {
                        val lockFile = File(dir, ".app-revision-init.lock")
                        RandomAccessFile(lockFile, "rw").use { raf ->
                            raf.channel.lock().use {
                                if (hasAnyPendingMarker(dir)) false
                                else if (f.exists()) true
                                else tmp.renameTo(f) || f.exists()
                            }
                        }
                    }
                }.getOrDefault(false)
                tmp.delete()
                if (hasAnyPendingMarker(dir)) return null
                if (!initialized && !f.exists()) return null
            }
            return runCatching { f.readText().trim().ifEmpty { null } }.getOrNull()
        }

        private fun isSha256Hex(s: String): Boolean =
            s.length == 64 && s.all { it in '0'..'9' || it in 'a'..'f' }

        /** Verified delivered OTA generation location if published by this exact APK cohort and confined to
         * `noBackupFilesDir` (`.../entries/<64-hex>/assets`), checking every raw path component for symlinks. */
        fun deliveredGeneration(context: Context): DeliveredGeneration? {
            val file = File(root(context), "generation.json")
            if (!file.exists()) return null
            val obj = runCatching { JSONObject(file.readText()) }.getOrNull() ?: return null
            if (obj.optString("apk") != cohort(context)) return null
            val rawDir = obj.optString("dir").takeIf { it.isNotEmpty() } ?: return null
            val rawBase = context.noBackupFilesDir.toPath()
            val canonBase = runCatching { context.noBackupFilesDir.canonicalFile.toPath() }.getOrNull() ?: return null
            val rawPath = runCatching { File(rawDir).toPath() }.getOrNull() ?: return null
            if (!rawPath.isAbsolute) return null
            for (i in 0 until rawPath.nameCount) {
                val seg = rawPath.getName(i).toString()
                if (seg == "." || seg == ".." || seg == ".exact-staging") return null
            }
            val relPath = when {
                rawPath.startsWith(canonBase) -> canonBase.relativize(rawPath)
                rawPath.startsWith(rawBase) -> rawBase.relativize(rawPath)
                else -> return null
            }
            if (relPath.nameCount < 3) return null
            val segs = ArrayList<String>(relPath.nameCount)
            var walk = canonBase
            for (i in 0 until relPath.nameCount) {
                val seg = relPath.getName(i).toString()
                if (seg.isEmpty() || seg == "." || seg == ".." || seg == ".exact-staging") return null
                segs.add(seg)
                walk = walk.resolve(seg)
                if (runCatching { Files.isSymbolicLink(walk) }.getOrDefault(true)) return null
            }
            val n = segs.size
            if (segs[n - 3] != "entries" || !isSha256Hex(segs[n - 2]) || segs[n - 1] != "assets") return null
            if (!Files.isDirectory(walk, LinkOption.NOFOLLOW_LINKS)) return null
            val resolved = runCatching { walk.toFile().canonicalFile }.getOrNull() ?: return null
            if (resolved.toPath() != walk) return null
            return DeliveredGeneration(canonBase.toFile(), segs.joinToString("/"))
        }

        fun generationKey(gen: DeliveredGeneration?): String =
            if (gen == null) "embedded" else "gen-${sha256(gen.rel)}"

        fun configKey(canonicalConfig: String?): String =
            if (canonicalConfig == null) "default" else sha256(canonicalConfig)

        /** Bounded filename-safe disk-cache slug for [kind]. */
        internal fun kindSlug(kind: String): String {
            val bytes = kind.toByteArray(Charsets.UTF_8)
            return if (bytes.size <= 48) {
                bytes.joinToString("") { "%02x".format(it) }
            } else {
                "h" + MessageDigest.getInstance("SHA-256").digest(bytes).take(16).joinToString("") { "%02x".format(it) }
            }
        }

        fun previewStamp(context: Context, kind: String, category: String): String? =
            runCatching { File(root(context), "preview-$category-${kindSlug(kind)}.txt").readText() }.getOrNull()

        fun recordPreviewStamp(context: Context, kind: String, category: String, stamp: String) {
            writeAtomic(File(root(context), "preview-$category-${kindSlug(kind)}.txt"), stamp)
        }

        fun previewCooldownUntil(context: Context, kind: String): Long =
            runCatching { File(root(context), "preview-cooldown-${kindSlug(kind)}.txt").readText().trim().toLong() }.getOrDefault(0L)

        fun hasPendingPreviewRetry(context: Context, kind: String): Boolean =
            File(root(context), "preview-cooldown-${kindSlug(kind)}.txt").isFile

        fun recordPreviewCooldown(context: Context, kind: String, untilMs: Long) =
            writeAtomic(File(root(context), "preview-cooldown-${kindSlug(kind)}.txt"), untilMs.toString())

        fun clearPreviewCooldown(context: Context, kind: String) {
            File(root(context), "preview-cooldown-${kindSlug(kind)}.txt").delete()
        }

        private fun retryStateFile(context: Context, kind: String) =
            File(root(context), "retry-state-${kindSlug(kind)}.json")

        fun retryState(context: Context, kind: String): RetryState = synchronized(restoreLock) {
            val f = retryStateFile(context, kind)
            if (!f.isFile) return RetryState()
            runCatching {
                val o = JSONObject(f.readText())
                val attempts = parseStrictInt(o.opt("attempts"))?.coerceIn(0, 8) ?: 0
                val forceRefresh = o.optBoolean("forceRefresh", false)
                val retryAt = o.optDouble("retryAt", 0.0).takeIf { it.isFinite() && it > 0.0 } ?: 0.0
                val deferred = LinkedHashSet<Int>()
                o.optJSONArray("deferred")?.let { arr ->
                    for (i in 0 until arr.length()) parseStrictInt(arr.opt(i))?.let { deferred.add(it) }
                }
                RetryState(attempts = attempts, deferred = deferred, forceRefresh = forceRefresh, retryAt = retryAt)
            }.getOrDefault(RetryState())
        }

        fun saveRetryState(context: Context, kind: String, state: RetryState) {
            synchronized(restoreLock) {
                val f = retryStateFile(context, kind)
                if (state.attempts <= 0 && state.deferred.isEmpty() && !state.forceRefresh) {
                    f.delete()
                    return
                }
                val obj = JSONObject()
                    .put("attempts", state.attempts.coerceIn(0, 8))
                    .put("forceRefresh", state.forceRefresh)
                    .put("deferred", JSONArray().apply { state.deferred.forEach(::put) })
                if (state.retryAt.isFinite() && state.retryAt > 0.0) obj.put("retryAt", state.retryAt)
                writeAtomic(f, obj.toString())
            }
        }

        fun clearRetryState(context: Context, kind: String) = synchronized(restoreLock) {
            retryStateFile(context, kind).delete()
        }

        fun clearKind(context: Context, kind: String, clearRetry: Boolean = false) {
            File(root(context), "timelines/${kindSlug(kind)}").deleteRecursively()
            if (clearRetry) clearRetryState(context, kind)
            cleanupLegacy(context, kind)
        }

        private fun isReservedPlatformStem(kind: String): Boolean =
            kind == "generation" ||
                kind == "pending-restore" ||
                kind.startsWith("configuration-") ||
                kind.startsWith("instant-") ||
                kind.startsWith("published-") ||
                kind.startsWith("preview-stamp-") ||
                kind.startsWith("preview-cooldown-") ||
                kind.startsWith("retry-state-") ||
                kind == "preview-refresh-pending" ||
                kind == "completed-restores" ||
                kind == "app-revision" ||
                kind == "last-broadcast-revision" ||
                kind == "last-broadcast-generation" ||
                kind == "store-write-pending" ||
                kind == "store-drain-pending" ||
                kind == "search-index-write-pending" ||
                kind == "search-index-pending"

        /** Remove legacy pre-platform `<kind>.json` / `.invalid-<kind>.txt` files left behind by an APK upgrade,
         * never touching live platform state files if a widget kind shares a reserved stem. */
        fun cleanupLegacy(context: Context, kind: String) {
            if (kind.isEmpty() || kind.contains('/') || kind.contains('\\') || kind == "." || kind == "..") return
            val dir = root(context)
            val names = if (isReservedPlatformStem(kind)) {
                listOf(".invalid-$kind.txt", "..invalid-$kind.txt.tmp")
            } else {
                listOf("$kind.json", ".$kind.json.tmp", ".invalid-$kind.txt", "..invalid-$kind.txt.tmp")
            }
            for (name in names) {
                val f = File(dir, name)
                if (f.isFile) f.delete()
            }
        }

        private fun configurationFile(dir: File, id: Int) = File(dir, "configuration-$id.json")
        private fun configurationFile(context: Context, id: Int) = configurationFile(root(context), id)
        private fun instantFile(dir: File, id: Int) = File(dir, "instant-$id.txt")
        private fun instantFile(context: Context, id: Int) = instantFile(root(context), id)
        private fun publishedFile(dir: File, id: Int) = File(dir, "published-$id.txt")

        fun configuration(context: Context, id: Int): String? = synchronized(restoreLock) {
            runCatching { configurationFile(context, id).readText() }.getOrNull()
        }

        fun configure(context: Context, id: Int, choices: JSONObject): Boolean = synchronized(restoreLock) {
            if (!recoverPendingRestoreLocked(context, root(context))) return false
            writeAtomic(configurationFile(context, id), choices.toString())
        }

        fun publishedRevision(context: Context, id: Int): String? = synchronized(restoreLock) {
            runCatching { publishedFile(root(context), id).readText().trim().ifEmpty { null } }.getOrNull()
        }

        fun savePublishedRevision(context: Context, id: Int, revision: String?): Boolean = synchronized(restoreLock) {
            runCatching {
                val f = publishedFile(root(context), id)
                if (revision.isNullOrEmpty()) !f.exists() || f.delete() else writeAtomic(f, revision)
            }.getOrDefault(false)
        }

        fun instant(context: Context, id: Int): Double? = synchronized(restoreLock) {
            runCatching { instantFile(context, id).readText().trim().toDouble() }.getOrNull()?.takeIf { it.isFinite() }
        }

        fun saveInstant(context: Context, id: Int, instant: Double?) = synchronized(restoreLock) {
            val f = instantFile(context, id)
            if (instant == null || !instant.isFinite()) f.delete() else writeAtomic(f, instant.toString())
        }

        internal fun forget(context: Context, id: Int) = synchronized(restoreLock) {
            val dir = root(context)
            if (enqueueForgetLocked(dir, intArrayOf(id), UUID.randomUUID().toString(), isRetry = false)) {
                recoverPendingRestoreLocked(context, dir)
            }
        }

        /** Synchronously enqueue a widget deletion onto the FIFO restore/delete journal so a subsequent `onRestored`
         * mapping cannot overtake an earlier `onDeleted` queued behind busy worker work. */
        fun enqueueForget(
            context: Context,
            ids: IntArray,
            token: String = UUID.randomUUID().toString(),
            isRetry: Boolean = false,
        ): Boolean = synchronized(restoreLock) {
            enqueueForgetLocked(root(context), ids, token, isRetry)
        }

        private fun enqueueForgetLocked(dir: File, ids: IntArray, token: String, isRetry: Boolean): Boolean {
            if (ids.isEmpty()) return true
            if (unpersistedRestores.any { it.token == token }) {
                return flushUnpersistedRestoresLocked(dir) != null
            }
            val completed = readCompletedTokensLocked(dir)
            if (completed == null) {
                val op = RestoreOp(token = token, phase = "forget", oldIds = ids.copyOf(), newIds = IntArray(0))
                if (isRetry) {
                    // Retried forget cannot verify whether it already completed and the widget ID was reused: fail closed.
                    unpersistedRestores.add(op)
                    Log.w(TAG, "enqueueForget: completed-restores unreadable; buffered retry forget op in memory")
                    return false
                }
                // Fresh onDeleted (never a duplicate retry): preserve deletion durably even while completed-restores
                // is unreadable by unlinking unreferenced slots immediately and journaling any disk-queue-referenced
                // IDs directly into pending-restore.json behind their disk moves.
                val queue = readRestoreQueue(dir)
                if (queue == null) {
                    unpersistedRestores.add(op)
                    Log.w(TAG, "enqueueForget: completed-restores and journal unreadable; buffered forget op in memory")
                    return false
                }
                val diskQueueIds = ArrayList<Int>()
                val memBufferedIds = ArrayList<Int>()
                var unlinkedAny = false
                for (id in ids) {
                    val refByMem = isIdReferencedByPendingMoveLocked(id, unpersistedRestores)
                    val refByDisk = isIdReferencedByPendingMoveLocked(id, queue)
                    when {
                        refByMem -> memBufferedIds += id
                        refByDisk -> diskQueueIds += id
                        else -> if (deleteSlotFilesLocked(dir, id)) unlinkedAny = true else memBufferedIds += id
                    }
                }
                val synced = !unlinkedAny || syncDir(dir)
                if (!synced) {
                    for (id in ids) {
                        if (id !in diskQueueIds && id !in memBufferedIds) memBufferedIds += id
                    }
                }
                if (diskQueueIds.isNotEmpty()) {
                    val diskOp = RestoreOp(
                        token = if (memBufferedIds.isEmpty()) token else UUID.randomUUID().toString(),
                        phase = "forget",
                        oldIds = diskQueueIds.toIntArray(),
                        newIds = IntArray(0),
                    )
                    queue.add(diskOp)
                    if (!writeRestoreQueue(dir, queue)) {
                        queue.removeAt(queue.lastIndex)
                        memBufferedIds.addAll(diskQueueIds)
                    }
                }
                if (memBufferedIds.isEmpty()) return true
                unpersistedRestores.add(
                    RestoreOp(token = token, phase = "forget", oldIds = memBufferedIds.toIntArray(), newIds = IntArray(0)),
                )
                Log.w(TAG, "enqueueForget: completed-restores unreadable; buffered remaining forget op in memory")
                return false
            }
            if (completed.any { it.token == token }) return true
            return appendForgetOpLocked(dir, ids.copyOf(), token, completed.mapTo(HashSet()) { it.token })
        }

        private fun isIdReferencedByPendingMoveLocked(id: Int, ops: List<RestoreOp>): Boolean =
            ops.any { it.phase != "forget" && (id in it.oldIds || id in it.newIds) }

        private fun appendForgetOpLocked(
            dir: File,
            ids: IntArray,
            token: String,
            completed: Set<String> = emptySet(),
        ): Boolean {
            val op = RestoreOp(
                token = token,
                phase = "forget",
                oldIds = ids,
                newIds = IntArray(0),
            )
            val queue = readRestoreQueue(dir)
            if (queue == null) {
                unpersistedRestores.add(op)
                Log.w(TAG, "enqueueForget: journal unreadable; buffered forget op in memory")
                return false
            }
            if (queue.any { it.token == token }) return true
            mergeUnpersistedIntoQueueLocked(queue, completed)
            if (queue.none { it.token == op.token }) queue.add(op)
            if (!writeRestoreQueue(dir, queue)) {
                // If journal write fails (e.g. disk full) before rename, immediately delete any target slot not
                // referenced by an earlier pending move so a later process's onRestored cannot resurrect it.
                for (id in ids) {
                    if (!isIdReferencedByPendingMoveLocked(id, queue) && !isIdReferencedByPendingMoveLocked(id, unpersistedRestores)) {
                        deleteSlotFilesLocked(dir, id)
                    }
                }
                if (unpersistedRestores.none { it.token == op.token }) unpersistedRestores.add(op)
                Log.w(TAG, "enqueueForget: failed to persist journal; buffered forget op in memory")
                return false
            }
            unpersistedRestores.clear()
            return true
        }

        private fun deleteSlotFilesLocked(dir: File, id: Int): Boolean {
            var ok = true
            for (f in listOf(configurationFile(dir, id), instantFile(dir, id), publishedFile(dir, id))) {
                if (f.exists() && !f.delete()) ok = false
            }
            return ok
        }

        private val MOVE_SERIES = listOf(
            "configuration-" to ".json",
            "instant-" to ".txt",
            "published-" to ".txt",
        )

        internal var dirSyncer: (File) -> Boolean = { dir ->
            runCatching {
                FileChannel.open(dir.toPath(), StandardOpenOption.READ).use { it.force(true) }
                true
            }.getOrElse { e ->
                Log.w(TAG, "syncDir(${dir.name}): $e")
                false
            }
        }

        private fun syncDir(dir: File?): Boolean {
            if (dir == null || !dir.isDirectory) return false
            return dirSyncer(dir)
        }

        private fun copyFileAtomic(src: File, dst: File): Boolean {
            var tmp: File? = null
            return runCatching {
                val parent = dst.parentFile
                if (parent != null && !parent.isDirectory && !parent.mkdirs()) return false
                val staging = File(parent, ".${dst.name}.${UUID.randomUUID()}.tmp")
                tmp = staging
                FileInputStream(src).use { input ->
                    FileOutputStream(staging).use { out ->
                        input.copyTo(out)
                        out.fd.sync()
                    }
                }
                try {
                    Files.move(staging.toPath(), dst.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                } catch (_: AtomicMoveNotSupportedException) {
                    if (!staging.renameTo(dst)) {
                        staging.delete()
                        return false
                    }
                }
                syncDir(parent)
            }.getOrElse {
                runCatching { tmp?.delete() }
                false
            }
        }

        internal var stageMover: (File, File) -> Boolean = { src, dst -> copyFileAtomic(src, dst) }
        internal var commitMover: (File, File) -> Boolean = { src, dst -> copyFileAtomic(src, dst) }

        private val restoreLock = Any()
        private const val PENDING_RESTORE_FILE = "pending-restore.json"
        private const val COMPLETED_RESTORES_FILE = "completed-restores.json"
        /** In-memory fallback for restore/forget ops whose initial journal write failed transiently so mappings are never lost. */
        private val unpersistedRestores = ArrayList<RestoreOp>()

        internal fun clearUnpersistedRestoresForTests() = synchronized(restoreLock) {
            unpersistedRestores.clear()
        }

        internal fun hasUnpersistedRestores(): Boolean = synchronized(restoreLock) {
            unpersistedRestores.isNotEmpty()
        }

        internal fun bufferedForgetIdsLocked(token: String): IntArray? = synchronized(restoreLock) {
            unpersistedRestores.firstOrNull { it.token == token && it.phase == "forget" }?.oldIds?.copyOf()
        }

        internal fun <T> withRestoreLock(block: () -> T): T = synchronized(restoreLock) { block() }

        internal fun hasPendingRestoreWork(context: Context): Boolean = synchronized(restoreLock) {
            if (unpersistedRestores.isNotEmpty()) return true
            val path = File(root(context), PENDING_RESTORE_FILE).toPath()
            Files.exists(path, LinkOption.NOFOLLOW_LINKS)
        }

        internal fun isRestoreTokenPersistedOrDone(context: Context, token: String): Boolean = synchronized(restoreLock) {
            val dir = root(context)
            if (unpersistedRestores.any { it.token == token }) return false
            val queue = readRestoreQueue(dir)
            if (queue != null && queue.any { it.token == token }) return true
            val completed = readCompletedTokensLocked(dir) ?: return false
            completed.any { it.token == token }
        }

        private const val MAX_COMPLETED_TOKENS = 64
        internal const val DEFAULT_COMPLETED_TOKEN_GRACE_MS = 60_000L
        @Volatile internal var completedTokenGraceMsForTests: Long = DEFAULT_COMPLETED_TOKEN_GRACE_MS
        @Volatile internal var restoreClockMsForTests: (() -> Long)? = null

        private fun restoreNowMs(): Long = restoreClockMsForTests?.invoke() ?: System.currentTimeMillis()

        private data class CompletedToken(
            val token: String,
            var safeSinceMs: Long,
            var cancelPending: Boolean = false,
        )

        private fun parseStrictLong(v: Any?): Long? = when (v) {
            is Int -> v.toLong()
            is Long -> v
            else -> null
        }

        private fun parseStrictJsonArray(raw: String): JSONArray? = runCatching {
            if (!WidgetAssets.isStrictRfc8259Array(raw)) return null
            org.json.JSONTokener(raw).nextValue() as? JSONArray
        }.getOrNull()

        /** Read `completed-restores.json`. Returns an empty list only when the path does not exist (without following
         * symlinks); returns `null` (fail-closed) for symlinks (including dangling), non-regular files, or malformed JSON. */
        private fun readCompletedTokensLocked(dir: File): MutableList<CompletedToken>? {
            val f = File(dir, COMPLETED_RESTORES_FILE)
            val path = f.toPath()
            if (!Files.exists(path, LinkOption.NOFOLLOW_LINKS)) return ArrayList()
            if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return null
            val raw = runCatching { f.readText() }.getOrNull() ?: return null
            val arr = parseStrictJsonArray(raw) ?: return null
            val out = ArrayList<CompletedToken>(arr.length())
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i) ?: return null
                val tok = if (obj.isNull("t")) null else (obj.opt("t") as? String)
                val at = parseStrictLong(obj.opt("at"))
                val cancelPending = if (obj.has("c")) (obj.opt("c") as? Boolean ?: return null) else false
                if (tok.isNullOrEmpty() || at == null || at < 0L) return null
                out.add(CompletedToken(tok, at, cancelPending))
            }
            return out
        }

        private fun writeCompletedTokensLocked(dir: File, tokens: List<CompletedToken>): Boolean {
            val arr = JSONArray().apply {
                for (entry in tokens) {
                    val obj = JSONObject().put("t", entry.token).put("at", entry.safeSinceMs)
                    if (entry.cancelPending) obj.put("c", true)
                    put(obj)
                }
            }
            return writeAtomic(File(dir, COMPLETED_RESTORES_FILE), arr.toString())
        }

        private fun markCompletedTokenCancelledLocked(dir: File, token: String): Boolean {
            val tokens = readCompletedTokensLocked(dir) ?: return false
            val entry = tokens.firstOrNull { it.token == token } ?: return true
            entry.safeSinceMs = restoreNowMs()
            entry.cancelPending = false
            return writeCompletedTokensLocked(dir, tokens)
        }

        private fun recordCompletedTokenLocked(
            context: Context,
            dir: File,
            token: String,
            drainStartMs: Long,
            cancelledDuringDrain: MutableSet<String>,
        ): Boolean {
            val tokens = readCompletedTokensLocked(dir) ?: return false
            val existing = tokens.firstOrNull { it.token == token }
            if (existing != null) {
                // Durably mark cancelPending=true and refresh safeSinceMs before popping so even if the post-pop
                // timestamp write later fails or crashes, the next drain cannot evict before a full 60s grace period.
                existing.safeSinceMs = restoreNowMs()
                existing.cancelPending = true
                return writeCompletedTokensLocked(dir, tokens)
            }
            val graceMs = completedTokenGraceMsForTests
            tokens.add(CompletedToken(token, restoreNowMs(), cancelPending = true))
            // Never evict an older token while its payload retry PendingIntent still exists, IPC fails, a post-pop
            // cancel refresh is still durably owed (cancelPending), it was cancelled during this restoreLock
            // acquisition, or its post-cancellation grace window has not elapsed prior to drainStartMs.
            var i = 0
            while (tokens.size > MAX_COMPLETED_TOKENS && i < tokens.size - 1) {
                val candidate = tokens[i]
                val (probeOk, hasActive) = WidgetAssets.hasRestoreRetryAll(context, candidate.token)
                if (!probeOk) break
                val needsRefresh = hasActive || candidate.cancelPending
                if (needsRefresh) {
                    if (!candidate.cancelPending) {
                        // Persist the refresh obligation BEFORE cancelling an active PendingIntent so a crash or
                        // write failure after cancellation cannot leave an aged token without "c":true on disk.
                        candidate.cancelPending = true
                        candidate.safeSinceMs = restoreNowMs()
                        if (!writeCompletedTokensLocked(dir, tokens)) return false
                    }
                    val (cancelOk, _) = WidgetAssets.cancelRestoreRetryAll(context, candidate.token)
                    val afterCancelMs = restoreNowMs()
                    candidate.safeSinceMs = afterCancelMs
                    cancelledDuringDrain.add(candidate.token)
                    if (!cancelOk) break
                    candidate.cancelPending = false
                    i++
                } else {
                    val elapsedBeforeDrain = drainStartMs - candidate.safeSinceMs
                    if (candidate.token in cancelledDuringDrain || elapsedBeforeDrain < graceMs) {
                        val checkNowMs = restoreNowMs()
                        if (candidate.safeSinceMs > checkNowMs) candidate.safeSinceMs = checkNowMs
                        i++
                    } else {
                        tokens.removeAt(i)
                    }
                }
            }
            return writeCompletedTokensLocked(dir, tokens)
        }

        private data class RestoreOp(
            val token: String,
            var phase: String, // "pending", "committing", or "forget"
            val oldIds: IntArray,
            val newIds: IntArray,
            val forgetAfter: MutableSet<Int> = LinkedHashSet(),
            val stagedKeys: MutableSet<String> = LinkedHashSet(),
        )

        private fun parseStrictInt(v: Any?): Int? = when (v) {
            is Int -> v
            is Long -> if (v in Int.MIN_VALUE..Int.MAX_VALUE) v.toInt() else null
            else -> null
        }

        private fun isValidStagedKey(key: String, oldIds: IntArray, newIds: IntArray): Boolean {
            val colon = key.indexOf(':')
            if (colon <= 0 || colon >= key.length - 1) return false
            val sIdx = key.substring(0, colon).toIntOrNull() ?: return false
            val pIdx = key.substring(colon + 1).toIntOrNull() ?: return false
            return key == "$sIdx:$pIdx" && sIdx in MOVE_SERIES.indices && pIdx in oldIds.indices && oldIds[pIdx] != newIds[pIdx]
        }

        /** Read `pending-restore.json`. Returns an empty list only when the path does not exist (without following
         * symlinks); returns `null` (fail-closed) for symlinks (including dangling), non-regular files, or malformed JSON. */
        private fun readRestoreQueue(dir: File): MutableList<RestoreOp>? {
            val f = File(dir, PENDING_RESTORE_FILE)
            val path = f.toPath()
            if (!Files.exists(path, LinkOption.NOFOLLOW_LINKS)) return ArrayList()
            if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return null
            val raw = runCatching { f.readText() }.getOrNull() ?: return null
            val arr = parseStrictJsonArray(raw) ?: return null
            val out = ArrayList<RestoreOp>(arr.length())
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: return null
                val token = if (o.isNull("token")) null else (o.opt("token") as? String)
                if (token.isNullOrEmpty() || token.contains('/') || token.contains('\\') || token == "." || token == "..") {
                    return null
                }
                val phase = if (o.isNull("phase")) null else (o.opt("phase") as? String)
                if (phase == "forget") {
                    val idsArr = o.optJSONArray("ids") ?: return null
                    if (idsArr.length() == 0) return null
                    val ids = IntArray(idsArr.length())
                    for (j in 0 until idsArr.length()) {
                        ids[j] = parseStrictInt(idsArr.opt(j)) ?: return null
                    }
                    out += RestoreOp(
                        token = token,
                        phase = "forget",
                        oldIds = ids,
                        newIds = IntArray(0),
                    )
                    continue
                }
                if (phase != "pending" && phase != "committing") return null
                val oldArr = o.optJSONArray("old") ?: return null
                val newArr = o.optJSONArray("new") ?: return null
                if (oldArr.length() == 0 || oldArr.length() != newArr.length()) return null
                val n = oldArr.length()
                val oldIds = IntArray(n)
                val newIds = IntArray(n)
                for (j in 0 until n) {
                    oldIds[j] = parseStrictInt(oldArr.opt(j)) ?: return null
                    newIds[j] = parseStrictInt(newArr.opt(j)) ?: return null
                }
                val forgetAfter = LinkedHashSet<Int>()
                if (o.has("forgetAfter") && !o.isNull("forgetAfter")) {
                    val fArr = o.optJSONArray("forgetAfter") ?: return null
                    for (j in 0 until fArr.length()) {
                        forgetAfter.add(parseStrictInt(fArr.opt(j)) ?: return null)
                    }
                }
                val stagedKeys = LinkedHashSet<String>()
                if (phase == "committing") {
                    val sArr = o.optJSONArray("staged") ?: return null
                    for (j in 0 until sArr.length()) {
                        val key = if (sArr.isNull(j)) null else (sArr.opt(j) as? String)
                        if (key.isNullOrEmpty() || !isValidStagedKey(key, oldIds, newIds)) return null
                        stagedKeys.add(key)
                    }
                } else if (o.has("staged") && !o.isNull("staged")) {
                    val sArr = o.optJSONArray("staged") ?: return null
                    for (j in 0 until sArr.length()) {
                        val key = if (sArr.isNull(j)) null else (sArr.opt(j) as? String)
                        if (key.isNullOrEmpty() || !isValidStagedKey(key, oldIds, newIds)) return null
                        stagedKeys.add(key)
                    }
                }
                out += RestoreOp(
                    token = token,
                    phase = phase,
                    oldIds = oldIds,
                    newIds = newIds,
                    forgetAfter = forgetAfter,
                    stagedKeys = stagedKeys,
                )
            }
            return out
        }

        private fun writeRestoreQueue(dir: File, ops: List<RestoreOp>): Boolean {
            val f = File(dir, PENDING_RESTORE_FILE)
            if (ops.isEmpty()) {
                if (!f.exists()) return true
                if (!f.delete()) return false
                return syncDir(dir)
            }
            val arr = JSONArray()
            for (op in ops) {
                val obj = JSONObject()
                    .put("token", op.token)
                    .put("phase", op.phase)
                if (op.phase == "forget") {
                    obj.put("ids", JSONArray().apply { op.oldIds.forEach(::put) })
                } else {
                    obj.put("old", JSONArray().apply { op.oldIds.forEach(::put) })
                    obj.put("new", JSONArray().apply { op.newIds.forEach(::put) })
                    if (op.forgetAfter.isNotEmpty()) {
                        obj.put("forgetAfter", JSONArray().apply { op.forgetAfter.forEach(::put) })
                    }
                    if (op.phase == "committing" || op.stagedKeys.isNotEmpty()) {
                        obj.put("staged", JSONArray().apply { op.stagedKeys.forEach(::put) })
                    }
                }
                arr.put(obj)
            }
            return writeAtomic(f, arr.toString())
        }

        private fun cleanupOrphanStageDirs(dir: File, activeTokens: Set<String>) {
            dir.listFiles()?.forEach { f ->
                if (f.isDirectory && f.name.startsWith(".restore-")) {
                    val tok = f.name.removePrefix(".restore-")
                    if (tok !in activeTokens) f.deleteRecursively()
                }
            }
        }

        private fun drainRestoreQueueLocked(context: Context, dir: File, queue: MutableList<RestoreOp>): Boolean {
            if (queue.isNotEmpty() && readCompletedTokensLocked(dir) == null) return false
            val drainStartMs = restoreNowMs()
            val cancelledDuringDrain = HashSet<String>()
            while (queue.isNotEmpty()) {
                val op = queue.first()
                val ok = if (op.phase == "forget") {
                    var deleted = true
                    for (id in op.oldIds) {
                        if (!deleteSlotFilesLocked(dir, id)) deleted = false
                    }
                    deleted && syncDir(dir)
                } else {
                    executeMoveOp(dir, op, queue)
                }
                if (!ok) return false
                // Always record every completed op token BEFORE popping pending-restore.json so an outstanding
                // ACTION_RESTORE_RETRY alarm (including after syncDir failure + process death or multi-op failure)
                // can never replay a completed op against now-empty sources and wipe restored slots.
                if (!recordCompletedTokenLocked(context, dir, op.token, drainStartMs, cancelledDuringDrain)) {
                    return false
                }
                queue.removeAt(0)
                if (!writeRestoreQueue(dir, queue)) {
                    // Keep stageDir intact while op remains "committing" on disk so recovery can replay Phase 2.
                    queue.add(0, op)
                    return false
                }
                // Delete stageDir and cancel any armed payload retry alarm ONLY after durable pop.
                if (op.phase != "forget") File(dir, ".restore-${op.token}").deleteRecursively()
                val (ipcOk, hadActive) = WidgetAssets.cancelRestoreRetryAll(context, op.token)
                if (hadActive) cancelledDuringDrain.add(op.token)
                if (ipcOk) markCompletedTokenCancelledLocked(dir, op.token)
            }
            cleanupOrphanStageDirs(dir, emptySet())
            return true
        }

        private fun mergeUnpersistedIntoQueueLocked(queue: MutableList<RestoreOp>, completed: Set<String>): Boolean {
            val existingTokens = queue.mapTo(HashSet()) { it.token }
            var added = false
            for (op in unpersistedRestores) {
                if (op.token in completed) continue
                if (existingTokens.add(op.token)) {
                    queue.add(op)
                    added = true
                }
            }
            return added
        }

        private fun flushUnpersistedRestoresLocked(dir: File): MutableList<RestoreOp>? {
            val queue = readRestoreQueue(dir) ?: return null
            if (unpersistedRestores.isEmpty()) return queue
            val completed = readCompletedTokensLocked(dir) ?: return null
            val added = mergeUnpersistedIntoQueueLocked(queue, completed.mapTo(HashSet()) { it.token })
            if (added) {
                if (!writeRestoreQueue(dir, queue)) {
                    Log.w(TAG, "restore: failed to flush ${unpersistedRestores.size} buffered restore op(s) to journal")
                    return null
                }
            } else if (queue.isNotEmpty() && !syncDir(dir)) {
                return null
            }
            unpersistedRestores.clear()
            return queue
        }

        private fun recoverPendingRestoreLocked(context: Context, dir: File): Boolean {
            val queue = flushUnpersistedRestoresLocked(dir) ?: return false
            if (queue.isEmpty()) {
                val hasOrphanStages = dir.listFiles()?.any { it.isDirectory && it.name.startsWith(".restore-") } == true
                if (hasOrphanStages) {
                    if (!syncDir(dir)) return false
                    cleanupOrphanStageDirs(dir, emptySet())
                }
                return true
            }
            return drainRestoreQueueLocked(context, dir, queue)
        }

        /** Replay any pending widget-ID restore journal left behind by a failed write or process death.
         * Returns `true` if no pending restores remain, or `false` if recovery could not finish yet or the journal is unreadable. */
        fun recoverPendingRestore(context: Context): Boolean = synchronized(restoreLock) {
            recoverPendingRestoreLocked(context, root(context))
        }

        /** Durably persist a `"pending"` restore mapping in `pending-restore.json` before queueing worker execution
         * so `Configure` and process death can never lose or race ahead of the mapping. Buffers in memory if disk
         * persistence fails transiently so later recovery/Configure/forget fail closed and retry without losing the mapping. */
        fun enqueueMove(
            context: Context,
            old: IntArray,
            new: IntArray,
            token: String = UUID.randomUUID().toString(),
        ): Boolean = synchronized(restoreLock) {
            val pairs = old.zip(new)
            if (pairs.isEmpty()) return true
            val dir = root(context)
            if (unpersistedRestores.any { it.token == token }) {
                return flushUnpersistedRestoresLocked(dir) != null
            }
            val completed = readCompletedTokensLocked(dir)
            val op = RestoreOp(
                token = token,
                phase = "pending",
                oldIds = IntArray(pairs.size) { pairs[it].first },
                newIds = IntArray(pairs.size) { pairs[it].second },
            )
            if (completed == null) {
                unpersistedRestores.add(op)
                Log.w(TAG, "enqueueMove: completed-restores unreadable; buffered restore op in memory")
                return false
            }
            if (completed.any { it.token == token }) return true
            val queue = readRestoreQueue(dir)
            if (queue == null) {
                unpersistedRestores.add(op)
                Log.w(TAG, "enqueueMove: journal unreadable; buffered restore op in memory")
                return false
            }
            if (queue.any { it.token == token }) return true
            mergeUnpersistedIntoQueueLocked(queue, completed.mapTo(HashSet()) { it.token })
            if (queue.none { it.token == op.token }) queue.add(op)
            if (!writeRestoreQueue(dir, queue)) {
                if (unpersistedRestores.none { it.token == op.token }) unpersistedRestores.add(op)
                Log.w(TAG, "enqueueMove: failed to persist pending-restore journal; buffered in memory")
                return false
            }
            unpersistedRestores.clear()
            true
        }

        /** Remap restored configurations, instants, and published revisions atomically across all three series with a
         * crash-safe persistent journal so overlapping shifts, cycles, mid-commit failures, or process death never
         * lose the old->new ID mapping or leave half-migrated slots. */
        internal fun move(context: Context, old: IntArray, new: IntArray): Boolean = synchronized(restoreLock) {
            if (!enqueueMove(context, old, new)) return false
            recoverPendingRestoreLocked(context, root(context))
        }

        private fun executeMoveOp(dir: File, op: RestoreOp, queue: List<RestoreOp>): Boolean {
            val pairs = op.oldIds.zip(op.newIds)
            if (pairs.isEmpty()) return true
            val stageDir = File(dir, ".restore-${op.token}")
            data class SeriesPlan(
                val seriesIndex: Int,
                val prefix: String,
                val suffix: String,
                val staged: MutableList<Triple<File, Int, Int>> = ArrayList(),
                val backups: MutableMap<Int, File> = HashMap(),
                val clear: MutableList<Int> = ArrayList(),
                val keep: MutableSet<Int> = HashSet(),
            )
            val plans = ArrayList<SeriesPlan>(MOVE_SERIES.size)

            if (op.phase == "committing") {
                if (!stageDir.isDirectory) {
                    Log.w(TAG, "move recovery: committing journal entry ${op.token} missing staging dir; failing closed")
                    return false
                }
                // Crash-recovery path: Phase 1 staging already completed before process death; verify every recorded
                // staged file exists (never misinterpreting a missing staged file as clear) and replay Phase 2 idempotently.
                for ((sIdx, series) in MOVE_SERIES.withIndex()) {
                    val (prefix, suffix) = series
                    val plan = SeriesPlan(sIdx, prefix, suffix)
                    plans += plan
                    for ((pIdx, pair) in pairs.withIndex()) {
                        val (from, to) = pair
                        if (from == to) {
                            plan.keep += to
                            continue
                        }
                        val key = "$sIdx:$pIdx"
                        if (key in op.stagedKeys) {
                            val stagedFile = File(stageDir, "src-$sIdx-$pIdx")
                            if (!stagedFile.isFile) {
                                Log.w(TAG, "move recovery: missing recorded staged file ${stagedFile.name}; failing closed")
                                return false
                            }
                            plan.staged += Triple(stagedFile, from, to)
                        } else {
                            plan.clear += to
                        }
                    }
                }
                for (plan in plans) {
                    for ((stagedFile, _, to) in plan.staged) {
                        val target = File(dir, "${plan.prefix}$to${plan.suffix}")
                        if (!commitMover(stagedFile, target)) {
                            Log.w(TAG, "move recovery: failed to commit ${stagedFile.name} -> ${target.name}")
                            return false
                        }
                    }
                }
            } else {
                stageDir.deleteRecursively()
                if (!stageDir.mkdirs()) {
                    Log.w(TAG, "move: failed to create staging dir ${stageDir.name}")
                    return false
                }
                fun rollbackAll(writtenTargets: List<Pair<File, File?>>, journalAdvanced: Boolean) {
                    var allRestored = true
                    var unlinkedAny = false
                    for ((target, backup) in writtenTargets.asReversed()) {
                        if (backup != null && backup.exists()) {
                            if (!copyFileAtomic(backup, target)) allRestored = false
                        } else {
                            if (target.exists()) {
                                if (target.delete()) unlinkedAny = true else allRestored = false
                            }
                        }
                    }
                    for (plan in plans) {
                        for ((stagedTemp, from, _) in plan.staged) {
                            val original = File(dir, "${plan.prefix}$from${plan.suffix}")
                            if (!original.exists() && stagedTemp.exists()) {
                                if (!copyFileAtomic(stagedTemp, original)) allRestored = false
                            }
                        }
                    }
                    if (unlinkedAny && !syncDir(dir)) allRestored = false
                    if (!allRestored) {
                        // Preserve committing journal and intact stageDir so forward recovery can complete Phase 2.
                        Log.w(TAG, "move rollback incomplete; keeping committing journal and staging dir for forward recovery")
                        return
                    }
                    if (journalAdvanced) {
                        val prevStaged = ArrayList(op.stagedKeys)
                        op.phase = "pending"
                        op.stagedKeys.clear()
                        if (!writeRestoreQueue(dir, queue)) {
                            op.phase = "committing"
                            op.stagedKeys.addAll(prevStaged)
                            Log.w(TAG, "move rollback: failed to revert journal to pending; keeping staging dir for forward recovery")
                            return
                        }
                    }
                    stageDir.deleteRecursively()
                }

                // Phase 1: Stage every moving source and back up every destination into .restore-<token>/.
                op.stagedKeys.clear()
                for ((sIdx, series) in MOVE_SERIES.withIndex()) {
                    val (prefix, suffix) = series
                    val plan = SeriesPlan(sIdx, prefix, suffix)
                    plans += plan
                    val sourceCopyBySlot = HashMap<Int, File>()
                    for ((pIdx, pair) in pairs.withIndex()) {
                        val (from, to) = pair
                        if (from == to) {
                            plan.keep += to
                            continue
                        }
                        val src = File(dir, "$prefix$from$suffix")
                        if (!src.exists()) {
                            plan.clear += to
                            continue
                        }
                        val temp = File(stageDir, "src-$sIdx-$pIdx")
                        if (!stageMover(src, temp)) {
                            Log.w(TAG, "move: failed to stage ${src.name}; rolling back all series")
                            rollbackAll(emptyList(), journalAdvanced = false)
                            return false
                        }
                        plan.staged += Triple(temp, from, to)
                        op.stagedKeys.add("$sIdx:$pIdx")
                        sourceCopyBySlot[from] = temp
                    }
                    for ((pIdx, pair) in pairs.withIndex()) {
                        val (from, to) = pair
                        if (from == to || to in plan.keep || to in plan.backups) continue
                        val existingCopy = sourceCopyBySlot[to]
                        if (existingCopy != null) {
                            plan.backups[to] = existingCopy
                        } else {
                            val dst = File(dir, "$prefix$to$suffix")
                            if (dst.exists()) {
                                val backup = File(stageDir, "bak-$sIdx-$pIdx")
                                if (!copyFileAtomic(dst, backup)) {
                                    Log.w(TAG, "move: failed to back up ${dst.name}; rolling back all series")
                                    rollbackAll(emptyList(), journalAdvanced = false)
                                    return false
                                }
                                plan.backups[to] = backup
                            }
                        }
                    }
                }
                if (!syncDir(stageDir)) {
                    Log.w(TAG, "move: failed to sync staging dir ${stageDir.name}; rolling back")
                    rollbackAll(emptyList(), journalAdvanced = false)
                    return false
                }

                // Commit point: mark journal "committing" with recorded stagedKeys BEFORE mutating any destination slot.
                // Never delete stageDir if writeRestoreQueue returns false: Files.move may have already persisted
                // "committing" on disk before syncDir failed, so forward recovery requires stageDir intact.
                op.phase = "committing"
                if (!writeRestoreQueue(dir, queue)) {
                    op.phase = "pending"
                    op.stagedKeys.clear()
                    Log.w(TAG, "move: failed to advance pending-restore journal to committing; preserving staging dir")
                    return false
                }

                // Phase 2: Commit destinations across all three series while preserving recoverable copies until complete.
                val writtenTargets = ArrayList<Pair<File, File?>>()
                for (plan in plans) {
                    for ((temp, _, to) in plan.staged) {
                        val target = File(dir, "${plan.prefix}$to${plan.suffix}")
                        // Record BEFORE commitMover so a failure after Files.move (e.g. failed syncDir) still restores backup.
                        writtenTargets += target to plan.backups[to]
                        if (!commitMover(temp, target)) {
                            Log.w(TAG, "move: failed to commit ${temp.name} -> ${target.name}; rolling back all series")
                            rollbackAll(writtenTargets, journalAdvanced = true)
                            return false
                        }
                    }
                }
            }

            // Phase 3: Remove now-vacated sources/cleared slots and any deferred deletions. Fail if any deletion fails
            // so stale slots cannot survive after the journal and staging directory are removed.
            var allDeleted = true
            for (plan in plans) {
                val targets = plan.staged.map { it.third }.toSet()
                for ((_, from, _) in plan.staged) {
                    if (from !in targets && from !in plan.keep) {
                        val f = File(dir, "${plan.prefix}$from${plan.suffix}")
                        if (f.exists() && !f.delete()) allDeleted = false
                    }
                }
                for (to in plan.clear) {
                    if (to !in targets && to !in plan.keep) {
                        val f = File(dir, "${plan.prefix}$to${plan.suffix}")
                        if (f.exists() && !f.delete()) allDeleted = false
                    }
                }
            }
            for (forgottenId in op.forgetAfter) {
                if (!deleteSlotFilesLocked(dir, forgottenId)) allDeleted = false
            }
            return allDeleted && syncDir(dir)
        }

        private fun writeAtomic(target: File, text: String): Boolean {
            var temp: File? = null
            return runCatching {
                val parent = target.parentFile
                if (parent != null && !parent.isDirectory && !parent.mkdirs()) return false
                val tmp = File(parent, ".${target.name}.${UUID.randomUUID()}.tmp")
                temp = tmp
                FileOutputStream(tmp).use { out ->
                    out.write(text.toByteArray(Charsets.UTF_8))
                    out.fd.sync()
                }
                val moved = try {
                    Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                    true
                } catch (_: AtomicMoveNotSupportedException) {
                    tmp.renameTo(target)
                }
                if (!moved) {
                    tmp.delete()
                    return false
                }
                syncDir(parent)
            }.getOrElse { e ->
                Log.w(TAG, "writeAtomic(${target.name}): $e")
                runCatching { temp?.delete() }
                false
            }
        }

        private fun sha256(text: String): String =
            MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
                .joinToString("") { "%02x".format(it) }
    }
}
