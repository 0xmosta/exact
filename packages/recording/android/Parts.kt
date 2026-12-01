// A take that survives its process (LLP 1133.033 D5). Under `device.microphone-background` the Task Manager's Stop can
// end the app mid-take with no callback, and `MediaMuxer` writes an MP4's index only at `stop()`. So a take recorded
// where the line is granted is written as a stream readable at every frame: each AAC access unit the encoder makes,
// with the seven-byte ADTS header built from its `csd-0` (ISO/IEC 14496-3 §1.A.2), appended to `<path>.part`. At stop
// the frames go through `MediaMuxer` into `<path>.mp4.tmp`, renamed to `<path>` once the muxer's `stop` succeeds, and
// the part is deleted: `<path>` exists only complete. A part left by a process that died is made an MP4 the same way
// at the module's first call in a later process ([recoverParts]).
package exact.recording

import android.content.Context
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.ParcelFileDescriptor
import dev.exact.canvas.AppDirectory
import dev.exact.canvas.AppFiles
import java.io.IOException
import java.nio.ByteBuffer

/** The sampling frequencies an ADTS header indexes. */
private val RATES = intArrayOf(96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350)

/** The parts begun and not yet made MP4s, by logical `app:/` path, each with the [PROCESS] that writes it: what
 * [recoverParts] finds after a process died. */
private fun ledger(app: Context) = app.getSharedPreferences("exact.recording.parts", Context.MODE_PRIVATE)

/** This process, among those that wrote the ledger: a part it owns may still be written, and is never recovered. */
private val PROCESS = java.util.UUID.randomUUID().toString()

/** Held while a writer claims a path and while recovery reads and converts one, so neither sees the other half done. */
private val LEDGER = Any()

/**
 * Open [leaf] inside the held directory [dir] under [mode], refusing symbolic links. A press can expire while the
 * codec or muxer starts, so when [admit] is given the file is created under a unique temporary name inside [dir]
 * and renamed to [leaf] only if [admit] still passes.
 */
internal fun <T> openRecordingFile(
    dir: AppDirectory,
    leaf: String,
    mode: Int,
    admit: (() -> Unit)?,
    open: (ParcelFileDescriptor) -> T,
    close: (T) -> Unit,
): T {
    if (admit == null) {
        val pfd = dir.open(leaf, mode) ?: throw IOException("cannot open $leaf")
        return try {
            open(pfd)
        } catch (e: Exception) {
            runCatching { pfd.close() }
            throw e
        }
    }
    val pending = ".recording-${java.util.UUID.randomUUID()}.tmp"
    val createMode = if (mode == AppFiles.READ_WRITE_TRUNCATE) AppFiles.READ_WRITE_CREATE_NEW else AppFiles.WRITE_CREATE_NEW
    val pfd = dir.open(pending, createMode) ?: throw IOException("cannot create $pending")
    try {
        val output = try {
            open(pfd)
        } catch (e: Exception) {
            runCatching { pfd.close() }
            throw e
        }
        try {
            admit()
            if (!dir.rename(pending, leaf)) throw IOException("cannot publish $leaf")
            return output
        } catch (e: Exception) {
            runCatching { close(output) }
            throw e
        }
    } finally {
        dir.unlink(pending)
    }
}

/** The ADTS stream of one take ([Encoder]'s writer under the line), anchored to its open parent [dir]. On the
 * recorder's thread. */
internal class PartWriter(
    app: Context,
    private val dir: AppDirectory,
    val leaf: String,
    val ledgerKey: String,
    admit: (() -> Unit)? = null,
) {
    val partName = "$leaf.part"
    private val ledger = ledger(app)
    private val out: ParcelFileDescriptor.AutoCloseOutputStream
    /** AudioSpecificConfig's object type, frequency index and channel configuration. */
    private var config: IntArray? = null

    init {
        synchronized(LEDGER) {
            out = openRecordingFile(dir, partName, AppFiles.WRITE_TRUNCATE, admit,
                ParcelFileDescriptor::AutoCloseOutputStream, ParcelFileDescriptor.AutoCloseOutputStream::close)
            ledger.edit().putString(ledgerKey, PROCESS).commit()
        }
    }

    /** The encoder's `csd-0`, from its output format. */
    fun configure(format: MediaFormat) {
        val csd = format.getByteBuffer("csd-0") ?: return
        val a = csd.get(0).toInt() and 0xff
        val b = csd.get(1).toInt() and 0xff
        config = intArrayOf(a shr 3, ((a and 7) shl 1) or (b shr 7), (b shr 3) and 0xf)
    }

    /** One access unit, headed and appended; the OS has it once this returns, so a killed process keeps it. */
    fun write(frame: ByteBuffer, size: Int) {
        val (type, rate, channels) = config ?: return
        val length = size + 7
        val header = byteArrayOf(
            0xff.toByte(), 0xf1.toByte(),
            ((((type - 1) and 3) shl 6) or (rate shl 2) or (channels shr 2)).toByte(),
            (((channels and 3) shl 6) or (length shr 11)).toByte(),
            ((length shr 3) and 0xff).toByte(),
            (((length and 7) shl 5) or 0x1f).toByte(),
            0xfc.toByte(),
        )
        val body = ByteArray(size)
        frame.get(body)
        out.write(header + body)
    }

    /** The take ended: its frames made an MP4 at [leaf] inside [dir], the part deleted; returns the MP4 byte size. */
    fun finish(): Long {
        out.close()
        val size = mux(dir, leaf)
        val partGone = dir.open(partName, AppFiles.READ)?.use { false } ?: true
        if (size != null || partGone) ledger.edit().remove(ledgerKey).commit()
        if (size == null) throw IOException("the take could not be muxed to $ledgerKey")
        return size
    }

    /** The take failed before [finish]: the part stays in the ledger for a later process to recover. */
    fun close() = out.close()
}

/** Muxer operations [mux] drives, so tests can inject write, stop and release failures. */
internal interface SampleMuxer {
    fun addTrack(format: MediaFormat): Int
    fun start()
    fun writeSampleData(trackIndex: Int, byteBuf: ByteBuffer, bufferInfo: MediaCodec.BufferInfo)
    fun stop()
    fun release()
}

private fun mp4Muxer(pfd: ParcelFileDescriptor): SampleMuxer {
    val muxer = MediaMuxer(pfd.fileDescriptor, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
    return object : SampleMuxer {
        override fun addTrack(format: MediaFormat) = muxer.addTrack(format)
        override fun start() = muxer.start()
        override fun writeSampleData(trackIndex: Int, byteBuf: ByteBuffer, bufferInfo: MediaCodec.BufferInfo) =
            muxer.writeSampleData(trackIndex, byteBuf, bufferInfo)
        override fun stop() = muxer.stop()
        override fun release() = muxer.release()
    }
}

/** Make `<leaf>.part`'s ADTS frames the MP4 `<leaf>` inside [dir], through `<leaf>.mp4.tmp`; returns the final byte
 * size, or null when the part is missing, has no whole frame, or a symbolic link blocks the write or rename. */
internal fun mux(
    dir: AppDirectory,
    leaf: String,
    openMuxer: (ParcelFileDescriptor) -> SampleMuxer = ::mp4Muxer,
): Long? {
    val partName = "$leaf.part"
    val bytes = dir.open(partName, AppFiles.READ)?.use { pfd ->
        ParcelFileDescriptor.AutoCloseInputStream(pfd).use { it.readBytes() }
    } ?: return null
    val frames = ArrayList<IntArray>()
    var at = 0
    while (at + 7 <= bytes.size && (bytes[at].toInt() and 0xff) == 0xff && (bytes[at + 1].toInt() and 0xf0) == 0xf0) {
        val length = ((bytes[at + 3].toInt() and 3) shl 11) or ((bytes[at + 4].toInt() and 0xff) shl 3) or ((bytes[at + 5].toInt() and 0xff) shr 5)
        if (length < 7 || at + length > bytes.size) break
        frames += intArrayOf(at + 7, length - 7)
        at += length
    }
    if (frames.isEmpty()) {
        dir.unlink(partName)
        return null
    }
    val b2 = bytes[2].toInt() and 0xff
    val b3 = bytes[3].toInt() and 0xff
    val type = (b2 shr 6) + 1
    val index = (b2 shr 2) and 0xf
    val channels = ((b2 and 1) shl 2) or (b3 shr 6)
    val rate = RATES.getOrElse(index) { 44100 }
    val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, channels)
    val csd = ByteBuffer.wrap(byteArrayOf(((type shl 3) or (index shr 1)).toByte(), (((index and 1) shl 7) or (channels shl 3)).toByte()))
    format.setByteBuffer("csd-0", csd)
    val tmpName = "$leaf.mp4.tmp"
    val tmpPfd = dir.open(tmpName, AppFiles.READ_WRITE_TRUNCATE) ?: return null
    var muxer: SampleMuxer? = null
    var muxed = false
    try {
        muxer = openMuxer(tmpPfd)
        val track = muxer.addTrack(format)
        muxer.start()
        val info = MediaCodec.BufferInfo()
        // The whole array, each frame at its offset: the muxer reads a heap buffer from its array's start plus the
        // info's offset, and not from a slice's own offset.
        val all = ByteBuffer.wrap(bytes)
        frames.forEachIndexed { i, (start, size) ->
            // 1,024 samples a frame (AAC-LC): the times are rebuilt from the count.
            info.set(start, size, i * 1024L * 1_000_000L / rate, MediaCodec.BUFFER_FLAG_KEY_FRAME)
            muxer.writeSampleData(track, all, info)
        }
        muxer.stop()
        muxed = true
    } finally {
        try {
            // A muxer that was not stopped stops as it is released, which can fail too: the first failure is the answer.
            try { muxer?.release() } catch (_: IllegalStateException) {}
        } finally {
            runCatching { tmpPfd.close() }
            if (!muxed) dir.unlink(tmpName)
        }
    }
    if (!dir.rename(tmpName, leaf)) {
        dir.unlink(tmpName)
        return null
    }
    dir.unlink(partName)
    return dir.open(leaf, AppFiles.READ)?.use { AppFiles.size(it) } ?: 0L
}

/** Each part a process that died left, made an MP4 (D5), [log] naming each: `recovered <path>`. A part this process
 * writes is a take under way, perhaps begun before recovery ran, and is left alone. */
internal fun recoverParts(
    app: Context,
    openParent: (String) -> Pair<AppDirectory, String>? = AppFiles::openParentExisting,
    log: (String) -> Unit,
) {
    val ledger = ledger(app)
    for (path in ledger.all.keys.toList()) synchronized(LEDGER) {
        val owners = ledger.all
        if (path !in owners || owners[path] == PROCESS) return@synchronized
        try {
            val opened = openParent(path)
            if (opened != null) {
                val (dir, leaf) = opened
                dir.use { if (mux(it, leaf) != null) log("recording: recovered $path") }
            }
        } catch (e: Exception) {
            log("recording: $path did not recover: $e")
        }
        ledger.edit().remove(path).commit()
    }
}
