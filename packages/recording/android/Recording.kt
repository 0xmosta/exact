// @exact/recording on Android (LLP 1133.009 D1, D2, D6, D8, §10): a track `@exact/media-capture` opened, reached
// through the session's track table, recorded to a file and metered.
//
// - An audio recorder is a consumer of its stream's track, so it holds the track's lease while it is not `inactive`;
//   its start is a start (D6). A level reader is a consumer too, and never a start.
// - `audio/mp4` (the unsaid default, D2) is AAC from `MediaCodec` in an MP4 from `MediaMuxer`, whose index is
//   written at `stop()`, so a take whose process ended is unreadable (D6: the recipe says so); `audio/wav` is 16-bit
//   PCM, readable up to what was written. Where `device.microphone-background` is granted the process can outlive
//   the screen and be stopped from the Task Manager, so the AAC goes to an ADTS part made an MP4 at stop, or at the
//   next process's first call (Parts.kt, LLP 1133.033 D5). From API 29 `audio/ogg` and `audio/webm` are Opus, which
//   `MediaMuxer` writes page by page, so a take whose process ended is readable up to its last page (D6);
//   `android.outputFormat` and `android.audioEncoder` beat the type's container and codec (D4).
// - Reads arrive on the capture's thread; each recorder copies what it takes and encodes on a thread of its own. A
//   writer two seconds behind stops its recorder with `error` "the writer fell behind" (D6).
// - An interruption, the capture policy's silencing or the background pauses a recording recorder (D8); a track that
//   ends stops it (`track-ended`).
// - `audioLevel` (D1): the RMS of each `interval`, computed on the capture's thread; an answer covers every interval
//   since the last.
// - `<audio-waveform>` (D13) draws a bar's height as the level in decibels, as a recorder's meter shows it
//   (`WaveformBars`).
// - Under the agent (§10) no device records: the level is the synthetic signal on the session clock, and a stopped
//   audio recorder's file is WAV of a tone that follows it, answered as `audio/wav`.
package exact.recording

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.view.Choreographer
import android.view.View
import dev.exact.canvas.AppDirectory
import dev.exact.canvas.AppFiles
import dev.exact.canvas.Cause
import dev.exact.canvas.AudioSource
import dev.exact.canvas.ExactExtension
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.TrackConsumer
import dev.exact.canvas.TrackError
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.floor
import kotlin.math.sin
import kotlin.math.sqrt

class RecordingModule(context: ExtensionContext) : ExactExtension(context) {
    companion object {
        /** The synthetic signal at step [i] (one step a 50 ms of the session clock): the recorder's formula (§10). */
        fun synthetic(i: Int): Double {
            val x = i.toDouble()
            return minOf(1.0, 0.12 + 0.75 * kotlin.math.abs(sin(x * 0.37)) * (0.55 + 0.45 * sin(x * 0.05)))
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private val recorders = LinkedHashMap<String, MediaTake>()
    private val meters = HashMap<String, Meter>()
    private var next = 0
    /** A take may outlive the screen: the app's lines declare the `capture` service (LLP 1133.033 D5). */
    private val outlives = !context.agent && context.foregroundService.declared("capture", "microphone")

    init {
        // The parts a process that died left are made MP4s before any take of this one begins.
        if (outlives) Thread({ recoverParts(context.application) { line -> main.post { context.log(line) } } }, "exact.recording.recover").start()
    }

    private fun error(code: String) = JSONObject().put("error", code)
    private fun announce() {
        context.changed("recording.mediaRecorderState")
        context.holdReplacement(recorders.values.any { it.state != "inactive" }, "recording")
    }

    override fun later(name: String, args: JSONObject, reply: (JSONObject) -> Unit) = later(name, args, null, Cause.none, reply)

    override fun later(name: String, args: JSONObject, preferred: Any?, cause: Cause, reply: (JSONObject) -> Unit) {
        val r = recorders[args.optString("recorder")]
        when (name) {
            "startMediaRecorder" -> reply(start(args, cause))
            "pauseMediaRecorder", "resumeMediaRecorder" -> {
                if (r == null) return reply(error("NotFoundError"))
                if (r.state == "inactive") return reply(error("InvalidStateError"))
                if (name == "pauseMediaRecorder") r.pause("requested") else if (r.state == "paused") r.resume()
                reply(r.info())
            }
            "stopMediaRecorder" -> if (r == null) reply(error("NotFoundError")) else r.finish("requested", null, reply)
            // A read of no recorder (`recorder=""`): an app reads before it holds one.
            "mediaRecorderState" -> reply(if (args.optString("recorder").isEmpty()) JSONObject().put("id", "").put("state", "inactive")
                .put("mimeType", "").put("path", "").put("duration", 0) else r?.info() ?: error("NotFoundError"))
            "isTypeSupported" -> {
                val type = args.optString("type")
                reply(JSONObject().put("type", type).put("supported", if (context.agent) type in listOf("audio/wav", "video/mp4") else type == "video/mp4" || type in TYPES))
            }
            "audioLevel" -> reply(level(args, cause))
            else -> reply(error("NotSupportedError"))
        }
    }

    private fun start(args: JSONObject, cause: Cause): JSONObject {
        val entry = context.tracks.lookup(args.optString("stream"))
        if (entry?.kind != "stream") return error("NotFoundError")
        if (args.has("maxDuration") && (!args.optDouble("maxDuration").isFinite() || args.optDouble("maxDuration") <= 0)) return error("TypeError")
        val videos = entry.tracks.filter { context.tracks.lookup(it)?.kind == "video" }
        // A control's press records audio alone, only while the press runs and an activity shows the app, which
        // Android needs to hand it the microphone (LLP 1126.004 D4, D5). The track's owner decides whether the press
        // may open its device; a stream holding anything but audio is refused here.
        if (cause.origin == "press" && (entry.tracks.any { context.tracks.lookup(it)?.kind != "audio" } || !context.visible || !cause.pressLive())) {
            return error("NotAllowedError")
        }
        if (videos.isNotEmpty()) {
            if (entry.tracks.size != 1) return error("NotSupportedError")
            val type = args.optString("mimeType").ifEmpty { "video/mp4" }
            if (!context.agent && type != "video/mp4") return error("NotSupportedError")
            val path = pathFor(args.optString("path"), "video/mp4") ?: return error("NotSupportedError")
            if (context.file(path) == null) return error("NotSupportedError")
            val r = VideoTake("recorder-${context.session}-${++next}", path, context, args.optDouble("maxDuration", 0.0), ::announce, context.tracks.lookup(videos.single()))
            try {
                r.leave = context.tracks.subscribe(videos.single(), r, true, cause)
                r.arm()
            } catch (e: Exception) {
                r.finish("error", e.message) {}
                return error((e as? TrackError)?.code ?: "NotReadableError")
            }
            recorders[r.id] = r
            announce()
            return r.info()
        }
        val track = entry.tracks.firstOrNull { context.tracks.lookup(it)?.kind == "audio" } ?: return error("NotSupportedError")
        val type = if (context.agent) "audio/wav" else args.optString("mimeType").ifEmpty { "audio/mp4" }
        if (type !in TYPES) return error("NotSupportedError")
        val form = if (context.agent) Form.WAV else Form.of(type, args.optJSONObject("android")) ?: return error("NotSupportedError")
        val path = pathFor(args.optString("path"), type) ?: return error("NotSupportedError")
        if (context.file(path) == null) return error("NotSupportedError")
        next += 1
        val admit: (() -> Unit)? = if (cause.origin == "press") ({
            if (!context.visible || !cause.pressLive()) throw TrackError("NotAllowedError")
        }) else null
        val r = Recorder("recorder-${context.session}-$next", type, form, path, args.optDouble("audioBitsPerSecond", 0.0),
            args.optDouble("maxDuration", 0.0), admit)
        try {
            r.leave = context.tracks.subscribe(track, r, true, cause)
            r.begin()
            r.arm()
        } catch (e: Exception) {
            r.refused()
            return error((e as? TrackError)?.code ?: "NotReadableError")
        }
        recorders[r.id] = r
        context.log("recording: ${r.id} recording ${args.optString("stream")} to $path")
        announce()
        return r.info()
    }

    /** The path with its container's extension: added when the app wrote none, null when it disagrees. */
    private fun pathFor(path: String, type: String): String? {
        val ext = mapOf("audio/mp4" to ".m4a", "audio/wav" to ".wav", "audio/ogg" to ".ogg", "audio/webm" to ".webm", "video/mp4" to ".mp4")[type] ?: ""
        val name = path.substringAfterLast('/')
        val dot = name.lastIndexOf('.')
        if (dot <= 0) return path + ext
        return if (name.substring(dot) == ext) path else null
    }

    private fun level(args: JSONObject, cause: Cause): JSONObject {
        val track = args.optString("track")
        // A read of no track (`track=""`) is silence: an app reads before it holds one.
        if (track.isEmpty()) return JSONObject().put("audioLevel", 0).put("totalAudioEnergy", 0).put("totalSamplesDuration", 0).put("levels", JSONArray())
        val key = "$track ${args.optDouble("interval", 0.0)} ${args.optDouble("history", 0.0)}"
        val m = meters[key] ?: Meter(args.optDouble("interval", 50.0).takeIf { it > 0 } ?: 50.0,
            args.optDouble("history", 100.0).takeIf { it > 0 }?.toInt() ?: 100, context.now(), context.agent).also { m ->
            try { m.leave = context.tracks.subscribe(track, m, false, cause) } catch (e: TrackError) { return error(e.code) }
            meters[key] = m
        }
        return m.read(context.now())
    }

    override fun release(name: String, args: JSONObject) {
        if (name != "audioLevel") return
        meters.remove("${args.optString("track")} ${args.optDouble("interval", 0.0)} ${args.optDouble("history", 0.0)}")?.stop()
    }

    override fun release(name: String) {
        if (name != "audioLevel") return
        meters.values.forEach { it.stop() }
        meters.clear()
    }

    /** `<audio-waveform>` (D13): the track's levels as bars, newest at the right, drawn each frame from a meter of its
     * own, so no level crosses into Contract; a reader of the track that never starts it. */
    override fun view(tag: String, session: String, id: String, context: Context, props: JSONObject, emit: (String, String) -> Unit): View {
        require(tag == "audio-waveform") { "no view $tag" }
        return Waveform(context, id).also { waveforms[id] = it; update(it, props) }
    }

    /** Each waveform by its node; the track each node's `track` was last bound to with the commit that bound it
     * (`bound`), and the commit that last showed it (`displayed`), each of which can come before the view is made or
     * its props reach it, and which stand when the reader makes the view again. */
    private val waveforms = HashMap<String, Waveform>()
    private val boundBy = HashMap<String, Pair<String, Cause>>()
    private val shownBy = HashMap<String, Cause>()

    override fun displayed(session: String, id: String, shown: Boolean, cause: Cause) {
        if (shown) shownBy[id] = cause else shownBy.remove(id)
        waveforms[id]?.let(::listen)
    }

    override fun bound(session: String, id: String, prop: String, value: Any?, cause: Cause) {
        if (prop != "track") return
        boundBy[id] = (value as? String ?: "") to cause
        waveforms[id]?.let(::listen)
    }

    override fun update(view: View, props: JSONObject) {
        val w = view as? Waveform ?: return
        props.optString("tint").takeIf { it.isNotEmpty() }?.let { c -> runCatching { Color.parseColor(c) }.getOrNull()?.let { w.paint.color = it } }
        val track = props.optString("track")
        if (track == w.track) return
        if (w.track == boundBy[w.id]?.first) boundBy.remove(w.id)
        w.track = track
        listen(w)
        w.bars = WaveformBars(this.context.now())
    }

    /** [w]'s meter on its track, under the less privileged of the commits that bound that track and showed the
     * waveform: until both reports come, none, so a track is never read under the cause of another. */
    private fun listen(w: Waveform) {
        val bound = boundBy[w.id]?.takeIf { it.first == w.track }?.second
        val cause = shownBy[w.id]?.let { bound?.lower(it) }
        if (w.listened == w.track && w.cause === cause && (w.meter != null) == (cause != null && w.track.isNotEmpty())) return
        val old = w.meter
        w.meter = null
        w.cause = cause
        w.listened = w.track
        // The new meter joins before the old one leaves, so a track it shares does not go idle between them.
        if (cause != null && w.track.isNotEmpty()) {
            val m = Meter(WaveformBars.STEP, WaveformBars.HISTORY, this.context.now(), this.context.agent)
            try { m.leave = this.context.tracks.subscribe(w.track, m, false, cause); w.meter = m } catch (e: TrackError) {}
        }
        old?.stop()
    }

    override fun destroyView(view: View) {
        val w = view as? Waveform ?: return
        w.gone = true
        w.meter?.stop()
        if (waveforms[w.id] === w) waveforms.remove(w.id)
    }

    private inner class Waveform(context: Context, val id: String) : View(context), Choreographer.FrameCallback {
        val paint = Paint().apply { color = Color.rgb(209, 36, 47) }
        var track = ""
        var meter: Meter? = null
        /** What [meter] was subscribed under, and to. */
        var cause: Cause? = null
        var listened = ""
        var bars = WaveformBars(0.0)
        var gone = false
        private val density = context.resources.displayMetrics.density

        init { Choreographer.getInstance().postFrameCallback(this) }

        override fun doFrame(frameTimeNanos: Long) {
            if (gone) return
            val now = this@RecordingModule.context.now()
            meter?.let { bars.advance(now, it.advance(now)) }
            invalidate()
            Choreographer.getInstance().postFrameCallback(this)
        }

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            val bar = BAR * density
            val gap = GAP * density
            // One bar more than fits: the oldest slides out at the left as the bars scroll.
            val shown = bars.bars.takeLast(((w + gap) / (bar + gap)).toInt() + 1)
            val phase = bars.phase.toFloat()
            shown.forEachIndexed { i, level ->
                val x = w - (shown.size - i + phase) * (bar + gap) + gap
                val half = maxOf(density, (level * (h / 2 - 2 * density)).toFloat())
                canvas.drawRect(x, h / 2 - half, x + bar, h / 2 + half, paint)
            }
        }
    }

    override fun dispose(ids: List<String>) { ids.mapNotNull { recorders[it] }.forEach { it.finish("requested", null) {} } }

    override fun destroy(done: () -> Unit) {
        context.holdReplacement(false, "recording")
        meters.values.forEach { it.stop() }
        val left = recorders.values.toList()
        if (left.isEmpty()) return done()
        val count = AtomicInteger(left.size)
        left.forEach { it.finish("session-ended", null) { if (count.decrementAndGet() == 0) done() } }
    }

    /** One recorder: a consumer of its track, encoding on a thread of its own. */
    private inner class Recorder(override val id: String, val type: String, val form: Form, val path: String,
                                 val bitRate: Double, val maxDuration: Double, private var admitPress: (() -> Unit)?) : TrackConsumer, MediaTake {
        override var state = "recording"
        var reason: String? = null
        var error: String? = null
        var result: JSONObject? = null
        /** What every stop is answered once it has finished: [result], or the error that kept the file from being
         * written. */
        private var answer: JSONObject? = null
        var leave: (() -> Unit)? = null
        private var limit: (() -> Unit)? = null
        fun arm() {
            limit?.invoke(); limit = null
            if (maxDuration > 0 && state == "recording") {
                limit = context.after(maxOf(0.0, maxDuration - duration)) { finish("max-duration", null) {} }
            }
        }
        private var recorded = 0.0
        private var since: Double? = context.now()
        private val spans = mutableListOf(doubleArrayOf(context.now(), Double.NaN))
        private val thread = HandlerThread("exact.recording.$id").also { it.start() }
        private val writer = Handler(thread.looper)
        private var encoder: Encoder? = null
        private var untap: (() -> Unit)? = null
        private var initialSource: AudioSource? = null
        private var subscribed = false
        private val pending = AtomicInteger(0)
        @Volatile private var taking = true
        private val waiting = mutableListOf<(JSONObject) -> Unit>()

        val duration get() = recorded + if (state == "recording") since?.let { maxOf(0.0, context.now() - it) } ?: 0.0 else 0.0

        override fun info(): JSONObject {
            val out = JSONObject().put("id", id).put("state", state).put("mimeType", type).put("path", path).put("duration", duration)
            if (bitRate > 0) out.put("audioBitsPerSecond", bitRate)
            reason?.let { out.put("reason", it) }
            error?.let { out.put("error", it) }
            result?.let { out.put("result", it) }
            return out
        }

        override fun pause(why: String) {
            if (state != "recording") return
            recorded = duration; since = null; taking = false
            if (context.agent) spans.last()[1] = context.now()
            state = "paused"; reason = why
            limit?.invoke(); limit = null
            context.log("recording: $id paused ($why)")
            announce()
        }

        override fun resume() {
            state = "recording"; reason = null; since = context.now(); taking = true
            if (context.agent) spans += doubleArrayOf(context.now(), Double.NaN)
            arm()
            announce()
        }

        override fun live(source: AudioSource?) {
            admitPress?.let { admit ->
                if (source == null) admit() else listen(source, admit)
                admitPress = null
                return
            }
            if (source == null || untap != null || state == "inactive") return
            if (!subscribed) {
                initialSource = source
                return
            }
            try {
                listen(source, null)
            } catch (e: Exception) {
                finish("error", "the file did not open: $e") {}
            }
        }

        /** A track may call live before its owner accepts the subscription. Only an accepted recorder writes. */
        fun begin() {
            if (admitPress != null) throw TrackError("NotReadableError")
            subscribed = true
            val source = initialSource
            initialSource = null
            if (source != null) listen(source, null)
        }

        fun refused() {
            untap?.invoke(); untap = null
            leave?.invoke(); leave = null
            writer.post { encoder?.abort(); encoder = null; thread.quitSafely() }
        }

        private fun listen(source: AudioSource, admit: (() -> Unit)?) {
            val limit = source.sampleRate * 2
            val ready = java.util.concurrent.atomic.AtomicBoolean(false)
            val remove = source.tap { samples, n ->
                if (!ready.get() || !taking) return@tap
                // Nothing waits here: a writer two seconds behind stops the recorder (D6).
                if (pending.addAndGet(n) > limit) { main.post { finish("error", "the writer fell behind") {} }; return@tap }
                val copy = samples.copyOf(n)
                writer.post { encoder?.write(copy); pending.addAndGet(-n) }
            }
            try {
                val (dir, leaf) = context.openParent(path, create = true) ?: throw IOException("cannot open parent of $path")
                encoder = Encoder(dir, leaf, path, form, source.sampleRate, bitRate, if (outlives) context.application else null, admit)
                untap = remove
                ready.set(true)
            } catch (e: Exception) {
                remove()
                throw e
            }
        }

        override fun muted(reason: String) {
            when (reason) {
                "idle" -> {}
                "background" -> pause("background")
                "silenced" -> pause("interrupted")
                else -> pause("interrupted")
            }
        }

        override fun unmuted() {}
        override fun ended() = finish("track-ended", null) {}

        override fun finish(why: String, failure: String?, done: (JSONObject) -> Unit) {
            answer?.let { return done(it) }
            waiting += done
            if (state == "inactive") return
            recorded = duration; since = null; taking = false
            if (context.agent && spans.last()[1].isNaN()) spans.last()[1] = context.now()
            state = "inactive"; reason = why; error = failure
            limit?.invoke(); limit = null
            untap?.invoke(); untap = null
            announce()
            val duration = recorded
            writer.post {
                var writtenSize = 0L
                val toned = if (!context.agent) null else try {
                    val data = tone(spans)
                    context.write(path, data)
                    writtenSize = data.size.toLong()
                    null
                } catch (e: IOException) { "the file was not written: $e" }
                // A failure here still answers the stop and lets the track and the thread go.
                val encoded = try {
                    encoder?.let { writtenSize = it.finish() }
                    null
                } catch (e: Exception) { "the file was not written: $e" }
                val unwritten = failure ?: toned ?: encoded
                main.post {
                    leave?.invoke(); leave = null
                    val out = if (unwritten != null) {
                        reason = "error"; error = unwritten
                        context.log("recording: $id stopped ($why), $path not written: $unwritten")
                        JSONObject().put("error", "UnknownError").put("message", unwritten)
                    } else {
                        context.log("recording: $id stopped ($why), $path, $writtenSize bytes")
                        JSONObject().put("path", path).put("mimeType", type).put("duration", duration).put("size", writtenSize).also { result = it }
                    }
                    answer = out
                    announce()
                    waiting.forEach { it(out) }
                    waiting.clear()
                    thread.quitSafely()
                }
            }
        }
    }

    /** 16-bit mono PCM WAV writer over an open descriptor, rewriting the 44-byte header at offset 0 on [finish]. */
    private class WavWriter(private val pfd: ParcelFileDescriptor, private val rate: Int) {
        private val channel = FileOutputStream(pfd.fileDescriptor).channel
        private var dataBytes = 0L

        init {
            val initial = ByteBuffer.wrap(header(0, rate))
            while (initial.hasRemaining()) channel.write(initial)
        }

        fun write(samples: ShortArray) {
            val bytes = ByteBuffer.allocate(samples.size * 2).order(ByteOrder.LITTLE_ENDIAN)
            samples.forEach { bytes.putShort(it) }
            bytes.flip()
            while (bytes.hasRemaining()) dataBytes += channel.write(bytes)
        }

        fun finish(): Long {
            try {
                val hdr = ByteBuffer.wrap(header(dataBytes.toInt(), rate))
                var pos = 0L
                while (hdr.hasRemaining()) pos += channel.write(hdr, pos)
                return channel.size()
            } finally {
                close()
            }
        }

        fun close() {
            runCatching { channel.close() }
            runCatching { pfd.close() }
        }
    }

    /** A `MediaMuxer` paired with the descriptor it writes so releasing the muxer closes the descriptor once. */
    private class MuxerHandle(val muxer: MediaMuxer, val pfd: ParcelFileDescriptor) {
        fun release() {
            try { muxer.release() } catch (_: IllegalStateException) {}
            runCatching { pfd.close() }
        }
    }

    /** A file being written: AAC in MP4, Opus in Ogg or WebM, or 16-bit PCM WAV, anchored to its held parent [dir].
     * On the recorder's thread. With [parts], AAC in MP4 goes to an ADTS part first (Parts.kt). Takes ownership of
     * [dir] and closes it on init failure, [abort], or [finish]. */
    internal class Encoder(
        private val dir: AppDirectory,
        private val leaf: String,
        ledgerKey: String,
        form: Form,
        capture: Int,
        bitRate: Double,
        parts: Context?,
        admit: (() -> Unit)? = null,
    ) {
        /** Opus takes 8, 12, 16, 24 or 48 kHz; the capture's other rates are resampled to 48 kHz. */
        private val resample = form.codec == MediaFormat.MIMETYPE_AUDIO_OPUS && capture !in OPUS_RATES
        val rate = if (resample) 48000 else capture
        private val step = capture.toDouble() / rate
        private var phase = 0.0
        private var previous: Short = 0
        private val wav: WavWriter?
        private val codec: MediaCodec?
        private val muxer: MuxerHandle?
        private val part: PartWriter?
        private var trackIndex = -1
        private var frames = 0L
        private val info = MediaCodec.BufferInfo()

        init {
            try {
                if (form == Form.WAV) {
                    wav = openRecordingFile(dir, leaf, AppFiles.READ_WRITE_TRUNCATE, admit,
                        { pfd -> WavWriter(pfd, rate) }, WavWriter::close)
                    codec = null; muxer = null; part = null
                } else {
                    wav = null
                    val format = MediaFormat.createAudioFormat(form.codec, rate, 1)
                    form.profile?.let { format.setInteger(MediaFormat.KEY_AAC_PROFILE, it) }
                    format.setInteger(MediaFormat.KEY_BIT_RATE, if (bitRate > 0) bitRate.toInt() else if (form.profile != null) 96000 else 64000)
                    codec = MediaCodec.createEncoderByType(form.codec)
                    try {
                        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                        codec.start()
                        part = if (form.container == MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4) parts?.let { PartWriter(it, dir, leaf, ledgerKey, admit) } else null
                        muxer = if (part == null) openRecordingFile(dir, leaf, AppFiles.READ_WRITE_TRUNCATE, admit,
                            { pfd -> MuxerHandle(MediaMuxer(pfd.fileDescriptor, form.container), pfd) }, MuxerHandle::release)
                        else {
                            if (dir.open(leaf, AppFiles.READ)?.use { true } == true) dir.unlink(leaf)
                            null
                        }
                    } catch (e: Exception) {
                        codec.release()
                        throw e
                    }
                }
            } catch (e: Exception) {
                runCatching { dir.close() }
                throw e
            }
        }

        fun write(captured: ShortArray) {
            val samples = if (resample) resampled(captured) else captured
            wav?.let { f ->
                f.write(samples)
                return
            }
            val codec = codec ?: return
            var at = 0
            while (at < samples.size) {
                val index = codec.dequeueInputBuffer(10_000)
                if (index < 0) { drain(false); continue }
                val buffer = codec.getInputBuffer(index)!!
                val n = minOf(samples.size - at, buffer.remaining() / 2)
                buffer.order(ByteOrder.LITTLE_ENDIAN).asShortBuffer().put(samples, at, n)
                codec.queueInputBuffer(index, 0, n * 2, frames * 1_000_000 / rate, 0)
                frames += n; at += n
                drain(false)
            }
        }

        /** [input] at [rate], by linear interpolation across calls. */
        private fun resampled(input: ShortArray): ShortArray {
            val out = ShortArray(((input.size - phase) / step).toInt().coerceAtLeast(0) + 1)
            var n = 0
            while (phase < input.size && n < out.size) {
                val i = floor(phase).toInt()
                val a = if (i == 0) previous.toDouble() else input[i - 1].toDouble()
                val f = phase - i
                out[n++] = (a + (input[i] - a) * f).toInt().toShort()
                phase += step
            }
            phase -= input.size
            if (input.isNotEmpty()) previous = input.last()
            return out.copyOf(n)
        }

        /** Writes what the codec has encoded; [end], everything up to the end of its stream, which past [deadline]
         * ([System.nanoTime]) is an error. */
        private fun drain(end: Boolean, deadline: Long = 0) {
            val codec = codec ?: return
            while (true) {
                val index = codec.dequeueOutputBuffer(info, if (end) 10_000 else 0)
                when {
                    index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        part?.configure(codec.outputFormat)
                        muxer?.muxer?.let { trackIndex = it.addTrack(codec.outputFormat); it.start() }
                    }
                    index >= 0 -> {
                        val buffer = codec.getOutputBuffer(index)!!
                        val frame = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0 && info.size > 0
                        if (frame && part != null) {
                            buffer.position(info.offset); buffer.limit(info.offset + info.size)
                            part.write(buffer, info.size)
                        } else if (frame && trackIndex >= 0) muxer?.muxer?.writeSampleData(trackIndex, buffer, info)
                        codec.releaseOutputBuffer(index, false)
                        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
                    }
                    else -> if (!end) return else if (System.nanoTime() > deadline) throw IllegalStateException("the encoder did not end its stream")
                }
            }
        }

        fun abort() {
            wav?.close()
            runCatching { codec?.release() }
            muxer?.release()
            runCatching { part?.close() }
            runCatching { dir.close() }
        }

        fun finish(): Long {
            wav?.let { f ->
                return try { f.finish() } finally { runCatching { dir.close() } }
            }
            val codec = codec ?: run { runCatching { dir.close() }; return 0L }
            // A stop answers within a bound: a codec that takes no end of stream, or never ends its output, fails it.
            val deadline = System.nanoTime() + ENDING
            try {
                try {
                    // Every input buffer can be full: one frees only as the codec's output is drained.
                    while (true) {
                        val index = codec.dequeueInputBuffer(10_000)
                        if (index >= 0) { codec.queueInputBuffer(index, 0, 0, frames * 1_000_000 / rate, MediaCodec.BUFFER_FLAG_END_OF_STREAM); break }
                        if (System.nanoTime() > deadline) throw IllegalStateException("the encoder took no end of stream")
                        drain(false)
                    }
                    drain(true, deadline)
                    codec.stop()
                    if (trackIndex >= 0) muxer?.muxer?.stop()
                } catch (e: Exception) {
                    part?.close()
                    throw e
                } finally {
                    codec.release()
                    // A muxer that was not stopped stops as it is released, which can fail too: the first failure is the answer.
                    muxer?.release()
                }
                return part?.finish() ?: (dir.open(leaf, AppFiles.READ)?.use { AppFiles.size(it) } ?: 0L)
            } finally {
                runCatching { dir.close() }
            }
        }
    }

}


/** A level on one track with one argument group (D1). */
internal class Meter(val interval: Double, val history: Int, var at: Double, private val agent: Boolean) : TrackConsumer {
    var leave: (() -> Unit)? = null
    private var untap: (() -> Unit)? = null
    private val levels = ArrayList<Double>()
    private var energy = 0.0
    private var duration = 0.0
    private var last = 0.0
    private var running = false
    private var quiet = false
    private val measured = java.util.concurrent.ConcurrentLinkedQueue<Double>()

    override fun live(source: AudioSource?) {
        running = true
        if (source == null || untap != null) return
        val window = maxOf(1, (source.sampleRate * interval / 1000).toInt())
        var sum = 0.0
        var count = 0
        untap = source.tap { samples, n ->
            for (i in 0 until n) {
                val s = samples[i] / 32768.0
                sum += s * s; count += 1
                if (count >= window) { measured.add(minOf(1.0, sqrt(sum / count))); sum = 0.0; count = 0 }
            }
            while (measured.size > 4096) measured.poll()
        }
    }

    override fun muted(reason: String) { quiet = true }
    override fun unmuted() { quiet = false }
    override fun ended() { running = false; untap?.invoke(); untap = null }
    fun stop() { untap?.invoke(); untap = null; leave?.invoke(); leave = null }

    fun read(now: Double): JSONObject {
        advance(now)
        return JSONObject().put("audioLevel", last).put("totalAudioEnergy", energy).put("totalSamplesDuration", duration)
            .put("levels", JSONArray(levels))
    }

    /** The levels of the intervals since the meter last advanced, kept in its history: silence by the clock, the
     * measured audio as the capture delivers it, each window once. */
    fun advance(now: Double): List<Double> {
        val steps = floor((now - at) / interval).toInt()
        val fresh = ArrayList<Double>()
        val measuredNow = generateSequence { measured.poll() }.toList()
        val silent = !running || quiet
        when {
            // Silence adds no energy: its whole span is counted, and only the levels the history keeps are made.
            silent -> if (steps > 0) {
                repeat(minOf(steps, history)) { fresh += 0.0 }
                duration += steps * interval / 1000
                last = 0.0
            }
            agent -> for (k in 1..steps) fresh += RecordingModule.synthetic(floor((at + k * interval) / 50).toInt())
            else -> fresh += measuredNow
        }
        if (steps > 0) at += steps * interval
        if (!silent) for (level in fresh) { energy += level * level * interval / 1000; duration += interval / 1000; last = level }
        levels += fresh.takeLast(history)
        while (levels.size > history) levels.removeAt(0)
        return fresh
    }
}

private val TYPES = listOf("audio/mp4", "audio/wav") + if (android.os.Build.VERSION.SDK_INT >= 29) listOf("audio/ogg", "audio/webm") else emptyList()
private val OPUS_RATES = setOf(8000, 12000, 16000, 24000, 48000)
/** How long a stop waits for the encoder to take the end of its stream and drain to it, in nanoseconds. */
private const val ENDING = 5_000_000_000L

/** A take's container and codec: the type's (D2), or the platform's words (D4). Null for what this API cannot write. */
internal data class Form(val container: Int, val codec: String, val profile: Int?) {
    companion object {
        val WAV = Form(-1, "audio/raw", null)
        private val AAC = MediaCodecInfo.CodecProfileLevel.AACObjectLC
        private val HE_AAC = MediaCodecInfo.CodecProfileLevel.AACObjectHE

        fun of(type: String, words: JSONObject?): Form? {
            if (type == "audio/wav") return WAV
            val opus = android.os.Build.VERSION.SDK_INT >= 29
            val container = when (words?.optString("outputFormat")?.ifEmpty { null } ?: mapOf("audio/mp4" to "mpeg4", "audio/ogg" to "ogg", "audio/webm" to "webm")[type]) {
                "mpeg4" -> MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4
                "ogg" -> if (opus) MediaMuxer.OutputFormat.MUXER_OUTPUT_OGG else return null
                "webm" -> MediaMuxer.OutputFormat.MUXER_OUTPUT_WEBM
                else -> return null
            }
            val encoder = words?.optString("audioEncoder")?.ifEmpty { null } ?: if (container == MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4) "aac" else "opus"
            val form = when (encoder) {
                "aac" -> Form(container, MediaFormat.MIMETYPE_AUDIO_AAC, AAC)
                "heAac" -> Form(container, MediaFormat.MIMETYPE_AUDIO_AAC, HE_AAC)
                "opus" -> if (opus) Form(container, MediaFormat.MIMETYPE_AUDIO_OPUS, null) else return null
                else -> return null
            }
            // `MediaMuxer` puts AAC in MP4 and Opus in Ogg and WebM.
            return form.takeIf { (container == MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4) == (it.codec == MediaFormat.MIMETYPE_AUDIO_AAC) }
        }
    }
}

private const val BAR = 3f
private const val GAP = 2f

/** What `<audio-waveform>` draws, as the web's `WaveformBars` draws it (`web/index.js`): one bar a [STEP] of the
 * session's time, newest last, each the height of a level as the meter's ballistics carry it, and how far the newest
 * bar has moved on from its place ([phase], 0 to 1), so the bars scroll with time between steps. Levels that arrive
 * together are queued and drawn a step apart; when none has arrived by its step the bars wait at a full step. */
internal class WaveformBars(private var at: Double) {
    companion object {
        const val STEP = 50.0
        const val HISTORY = 1000
        private const val FLOOR = -50.0
        /** A meter's ballistics, each the share of the way a step goes: a bar rises within the step (20 ms) and falls
         * back over a few (120 ms). */
        private val ATTACK = 1 - kotlin.math.exp(-STEP / 20)
        private val RELEASE = 1 - kotlin.math.exp(-STEP / 120)
        /** Levels at most this many steps behind the time are drawn at once. */
        private const val LAG = 4

        /** A bar's height, 0 to 1, for a level (an interval's RMS, 0 to 1): its decibels over the last 50 dB below
         * full scale. Speech at an RMS near 0.03 is −30 dBFS, two fifths of the height, where the linear level drew it
         * a thirtieth. */
        fun height(level: Double): Double =
            if (level > 0) minOf(1.0, maxOf(0.0, (20 * kotlin.math.log10(level) - FLOOR) / -FLOOR)) else 0.0
    }

    val bars = ArrayList<Double>()
    var phase = 0.0
        private set
    private val queue = ArrayDeque<Double>()
    private var shown = 0.0

    /** Take [levels], the meter's since the last frame, and move to [now]. */
    fun advance(now: Double, levels: List<Double>) {
        levels.forEach { queue.addLast(height(it)) }
        while (now - at >= STEP && queue.isNotEmpty()) { take(); at += STEP }
        while (queue.size > LAG) take()
        if (now - at > STEP) at = now - STEP
        phase = minOf(1.0, maxOf(0.0, (now - at) / STEP))
    }

    private fun take() {
        val target = queue.removeFirst()
        shown += (target - shown) * (if (target > shown) ATTACK else RELEASE)
        bars += shown
        while (bars.size > HISTORY) bars.removeAt(0)
    }
}

/** A WAV header for [length] bytes of 16-bit mono PCM at [rate]. */
private fun header(length: Int, rate: Int): ByteArray {
    val b = java.nio.ByteBuffer.allocate(44).order(java.nio.ByteOrder.LITTLE_ENDIAN)
    b.put("RIFF".toByteArray()); b.putInt(36 + length); b.put("WAVE".toByteArray())
    b.put("fmt ".toByteArray()); b.putInt(16); b.putShort(1); b.putShort(1); b.putInt(rate); b.putInt(rate * 2); b.putShort(2); b.putShort(16)
    b.put("data".toByteArray()); b.putInt(length)
    return b.array()
}

/** The agent's take: WAV at 8 kHz of a 440 Hz tone whose amplitude follows the signal over its spans (§10). */
private fun tone(spans: List<DoubleArray>, rate: Int = 8000): ByteArray {
    val samples = ArrayList<Short>()
    for (span in spans) {
        var t = span[0]
        while (t < span[1]) {
            val level = RecordingModule.synthetic(floor(t / 50).toInt())
            samples += (maxOf(-1.0, minOf(1.0, 0.8 * level * sin(2 * Math.PI * 440 * t / 1000))) * 32767).toInt().toShort()
            t += 1000.0 / rate
        }
    }
    val body = java.nio.ByteBuffer.allocate(samples.size * 2).order(java.nio.ByteOrder.LITTLE_ENDIAN)
    samples.forEach { body.putShort(it) }
    return header(samples.size * 2, rate) + body.array()
}
