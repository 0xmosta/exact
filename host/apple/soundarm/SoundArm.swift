// @ref LLP 1096 D6, D8. The sound arm: one AVAudioEngine holding one
// AVAudioSourceNode whose render block is the C mixer (sound_render.c),
// connected to `mainMixerNode` in the output's own format, so nothing converts
// downstream of it (a sample time downstream of a converter is not valid).
// Every declared sound is read once and converted to that format: a mono file
// is copied to every output channel; a stereo file going to a mono output
// keeps its two channels, which the mixer pans and then averages. The mixer
// is told the file's own channel count, which decides how a pan places it
// (LLP 1125 D10). Loaded on demand (SoundModule.swift), never linked into ExactKit;
// the session is ExactKit's (AudioSession.swift), not the arm's.
//
// An output that cannot open is a reason, never a crash: every AVAudioEngine
// call that can raise is made inside sound_engine.m's @try, so no exception
// unwinds through Swift, and comes back from `exact_sound_open` and
// `exact_sound_engine` as text. A process abort inside CoreAudio
// (AURemoteIO's RPC timeout) cannot be caught; SoundModule.swift opens the
// output at the first voice, never at boot.
import AVFoundation
import Foundation
import QuartzCore
#if canImport(ExactSoundRender)
import ExactSoundRender
#endif

public typealias SoundLog = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void

/// A failure's text from a C reason buffer.
private func text(_ reason: [CChar]) -> String { String(cString: reason) }

/// Reference-counted decoded float planes for one sound file in one output
/// format. Retained by both `PCMBank` and every live (or leaked) `SoundArm`,
/// so evicting a cache entry never frees memory a CoreAudio render callback
/// can still read.
final class DecodedPlane {
    let buffer: UnsafeMutablePointer<Float>
    let frames: UInt32
    let channels: Int
    let sourceChannels: UInt32
    let byteCount: Int

    init(buffer: UnsafeMutablePointer<Float>, frames: UInt32, channels: Int, sourceChannels: UInt32) {
        self.buffer = buffer
        self.frames = frames
        self.channels = channels
        self.sourceChannels = sourceChannels
        self.byteCount = Int(frames) * channels * MemoryLayout<Float>.stride
    }

    deinit {
        buffer.deallocate()
    }
}

/// File identity from `stat(2)` so replacing or overwriting a sound file
/// invalidates cached PCM for that path.
struct PCMFileStamp: Hashable {
    let dev: dev_t
    let ino: ino_t
    let size: off_t
    let mtimeSec: Int
    let mtimeNsec: Int

    static func of(_ path: String) -> PCMFileStamp? {
        var st = stat()
        guard stat(path, &st) == 0 else { return nil }
        return PCMFileStamp(dev: st.st_dev, ino: st.st_ino, size: st.st_size,
                            mtimeSec: st.st_mtimespec.tv_sec, mtimeNsec: st.st_mtimespec.tv_nsec)
    }
}

/// Thread-safe, bounded LRU cache of decoded PCM planes keyed by file identity
/// and output format. Reopens after idle stops, same-format route changes, or
/// media-services resets reuse decoded planes without re-reading or resampling.
final class PCMBank {
    static let defaultMaxBytes = 32 * 1024 * 1024
    static let shared = PCMBank()

    private struct Key: Hashable {
        let path: String
        let stamp: PCMFileStamp
        let sampleRateBits: UInt64
        let outputChannels: UInt32

        init(path: String, stamp: PCMFileStamp, sampleRate: Double, outputChannels: UInt32) {
            self.path = path
            self.stamp = stamp
            self.sampleRateBits = sampleRate.bitPattern
            self.outputChannels = outputChannels
        }
    }

    private struct Entry {
        let plane: DecodedPlane
        var lastUsed: UInt64
    }

    private let lock = NSLock()
    private let maxBytes: Int
    private var entries: [Key: Entry] = [:]
    private var totalBytes = 0
    private var tick: UInt64 = 0
    private var decodeCount = 0

    init(maxBytes: Int = PCMBank.defaultMaxBytes) {
        self.maxBytes = maxBytes
    }

    var cachedBytes: Int {
        lock.lock(); defer { lock.unlock() }
        return totalBytes
    }

    var cachedCount: Int {
        lock.lock(); defer { lock.unlock() }
        return entries.count
    }

    var decodes: Int {
        lock.lock(); defer { lock.unlock() }
        return decodeCount
    }

    func load(_ path: String, sampleRate: Double, outputChannels: UInt32) -> DecodedPlane? {
        guard sampleRate > 0, outputChannels > 0, let stamp = PCMFileStamp.of(path) else { return nil }
        let key = Key(path: path, stamp: stamp, sampleRate: sampleRate, outputChannels: outputChannels)
        lock.lock()
        if var hit = entries[key] {
            tick &+= 1
            hit.lastUsed = tick
            entries[key] = hit
            lock.unlock()
            return hit.plane
        }
        lock.unlock()

        guard let plane = Self.decode(path, sampleRate: sampleRate, outputChannels: outputChannels) else { return nil }

        lock.lock()
        decodeCount += 1
        // Drop stale entries for this path whose file stamp changed.
        for oldKey in Array(entries.keys) where oldKey.path == path && oldKey.stamp != stamp {
            if let removed = entries.removeValue(forKey: oldKey) {
                totalBytes -= removed.plane.byteCount
            }
        }
        if var existing = entries[key] {
            tick &+= 1
            existing.lastUsed = tick
            entries[key] = existing
            lock.unlock()
            return existing.plane
        }
        if plane.byteCount <= maxBytes {
            tick &+= 1
            entries[key] = Entry(plane: plane, lastUsed: tick)
            totalBytes += plane.byteCount
            while totalBytes > maxBytes,
                  let oldest = entries.min(by: { $0.value.lastUsed < $1.value.lastUsed })?.key,
                  let removed = entries.removeValue(forKey: oldest) {
                totalBytes -= removed.plane.byteCount
            }
        }
        lock.unlock()
        return plane
    }

    /// Reads `path`, converts its sample rate when it differs from `sampleRate`,
    /// and bulk-copies its float planes as `exact_sound_set` reads them.
    static func decode(_ path: String, sampleRate: Double, outputChannels: UInt32) -> DecodedPlane? {
        guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: path)),
              file.length > 0, file.length <= Int64(AVAudioFrameCount.max),
              let read = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)),
              (try? file.read(into: read)) != nil else { return nil }
        // The rate converted once, the channels mapped here.
        var pcm = read
        if file.processingFormat.sampleRate != sampleRate {
            guard let target = AVAudioFormat(standardFormatWithSampleRate: sampleRate, channels: file.processingFormat.channelCount),
                  let converter = AVAudioConverter(from: file.processingFormat, to: target),
                  let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: AVAudioFrameCount(ceil(Double(read.frameLength) * sampleRate / file.processingFormat.sampleRate)) + 64) else { return nil }
            var given = false
            var error: NSError?
            _ = converter.convert(to: out, error: &error) { _, status in
                if given { status.pointee = .endOfStream; return nil }
                given = true
                status.pointee = .haveData
                return read
            }
            guard error == nil else { return nil }
            pcm = out
        }
        guard let data = pcm.floatChannelData, pcm.frameLength > 0, pcm.format.channelCount > 0 else { return nil }
        let frames = Int(pcm.frameLength), inChannels = Int(pcm.format.channelCount)
        // Planes as sound_render.h's `exact_sound_set` reads them.
        let channels = outputChannels == 1 && inChannels >= 2 ? 2 : Int(outputChannels)
        let plane = UnsafeMutablePointer<Float>.allocate(capacity: frames * channels)
        let stride = pcm.stride
        if stride == 1 {
            for c in 0..<channels {
                plane.advanced(by: c * frames).initialize(from: data[min(c, inChannels - 1)], count: frames)
            }
        } else {
            for c in 0..<channels {
                let src = data[min(c, inChannels - 1)]
                let dst = plane.advanced(by: c * frames)
                for f in 0..<frames { dst[f] = src[f * stride] }
            }
        }
        return DecodedPlane(buffer: plane, frames: UInt32(frames), channels: channels, sourceChannels: UInt32(file.processingFormat.channelCount))
    }
}

private final class SoundArm {
    /// Let go in `deinit` before the mixer it renders from is freed.
    var engine: AVAudioEngine!
    let format: AVAudioFormat
    let mixer: OpaquePointer
    var source: AVAudioSourceNode?
    /// Strong references to the ref-counted planes handed to `mixer`, kept alive
    /// for as long as this arm lives (including if `letGo` leaks it).
    var planes: [DecodedPlane] = []
    let context: UnsafeMutableRawPointer?
    let log: SoundLog?
    var started: [UInt64: Double] = [:]
    var checking = false
    var silentFor = 1.0
    /// The media services were reset: the engine is invalid (Apple QA1749),
    /// so a raise from its disposal is ignored rather than kept as a reason
    /// to leave the mixer allocated.
    var orphaned = false

    private init(engine: AVAudioEngine, format: AVAudioFormat, mixer: OpaquePointer, context: UnsafeMutableRawPointer?, log: SoundLog?) {
        self.engine = engine
        self.format = format
        self.mixer = mixer
        self.context = context
        self.log = log
    }

    /// The arm with every sound read and its graph prepared, its engine
    /// running when `start`, or why not.
    static func open(_ paths: [String], start: Bool, context: UnsafeMutableRawPointer?, log: SoundLog?) -> (SoundArm?, String?) {
        let began = CACurrentMediaTime()
        var reason = [CChar](repeating: 0, count: 512), rate = 0.0, channels: UInt32 = 0
        guard let engine = exact_sound_engine_new(&rate, &channels, &reason, reason.count) else { return (nil, text(reason)) }
        guard rate > 0, channels > 0 else { return (nil, "the output has no channels (no audio device)") }
        guard let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: channels),
              let mixer = exact_sound_mixer(channels, rate) else { return (nil, "the output's format (\(rate) Hz, \(channels) channels) is not one the mixer takes") }
        let arm = SoundArm(engine: engine, format: format, mixer: mixer, context: context, log: log)
        if let failure = arm.build(paths, began: began) ?? (start ? arm.start() : nil) { letGo(arm); return (nil, failure) }
        return (arm, nil)
    }

    /// Releases `arm` once its engine is let go safely; otherwise keeps it,
    /// engine and mixer included, for good.
    static func letGo(_ arm: SoundArm) {
        if !arm.dispose() { _ = Unmanaged.passRetained(arm) }
    }

    /// Lets the engine go before the arm is released: false for a live
    /// engine whose stop raised, which may still render from the mixer and
    /// whose deallocation would be outside any @try; that arm is kept (rare
    /// enough that the kit left behind costs less than a crash). An orphan
    /// is disposed of whatever its stop says (QA1749: dispose of orphaned
    /// objects, then make new ones), its engine and source node stopped and
    /// released inside sound_engine.m's @try.
    func dispose() -> Bool {
        guard orphaned else { return exact_sound_engine_stop(engine) }
        let engine = Unmanaged.passRetained(engine!).toOpaque(), source = source.map { Unmanaged.passRetained($0).toOpaque() }
        self.engine = nil
        self.source = nil
        exact_sound_engine_dispose(engine, source)
        return true
    }

    /// Reads the sounds, connects the source and prepares the engine: nil, or why not.
    private func build(_ paths: [String], began: Double) -> String? {
        let output = CACurrentMediaTime()
        for (i, path) in paths.enumerated() {
            if let decoded = PCMBank.shared.load(path, sampleRate: format.sampleRate, outputChannels: format.channelCount) {
                planes.append(decoded)
                exact_sound_set(mixer, UInt32(i), decoded.buffer, decoded.frames, decoded.sourceChannels)
            } else {
                say("sound: \((path as NSString).lastPathComponent) could not be read")
            }
        }
        let read = CACurrentMediaTime()
        var reason = [CChar](repeating: 0, count: 512)
        guard let source = exact_sound_engine_connect(engine, mixer, format.sampleRate, format.channelCount, &reason, reason.count) else { return text(reason) }
        self.source = source
        // A route or format change stops the engine; the next voice finds it
        // stopped and opens a new one in the new format. Nothing observes
        // AVAudioEngineConfigurationChangeNotification: an observer waited on
        // by the engine's queue while the main thread tears the engine down
        // is the deadlock AVAudioEngine.h warns of.
        say(String(format: "sound: the output was made at %.0f Hz, %u channels, in %.0f ms (%d sounds read in %.0f ms)", format.sampleRate, format.channelCount, (CACurrentMediaTime() - began) * 1000, planes.count, (read - output) * 1000))
        return nil
    }

    /// Reached only after `dispose`: the engine is stopped or gone.
    deinit {
        source = nil
        engine = nil
        exact_sound_mixer_free(mixer)
        planes = []
    }

    /// Starts the engine: nil, or why it did not.
    func start() -> String? {
        let began = CACurrentMediaTime()
        var reason = [CChar](repeating: 0, count: 512)
        guard exact_sound_engine_start(engine, &reason, reason.count) else { return text(reason) }
        // The source node's delay to the speaker: the mixer, the output's
        // processing and the device (AVAudioNode.outputPresentationLatency).
        exact_sound_latency(mixer, source?.outputPresentationLatency ?? 0)
        say(String(format: "sound: the output started in %.0f ms", (CACurrentMediaTime() - began) * 1000))
        return nil
    }

    func pause() -> String? {
        var reason = [CChar](repeating: 0, count: 512)
        return exact_sound_engine_pause(engine, &reason, reason.count) ? nil : text(reason)
    }

    func say(_ line: String) {
        let bytes = Array(line.utf8)
        bytes.withUnsafeBufferPointer { log?(context, $0.baseAddress, $0.count) }
    }

    /// False, the op not taken, while the ring has no room: the caller
    /// keeps it for the next render (SoundOutput's pending queue).
    func push(_ kind: UInt32, _ id: UInt64, _ sound: UInt32, _ at: Double, _ gain: Float, _ rate: Float, _ pan: Float, _ ramp: Double) -> Bool {
        guard exact_sound_room(mixer) > 0 else { return false }
        guard kind == 4 ? exact_sound_change(mixer, id, at, gain, rate, pan, ramp) : exact_sound_push(mixer, kind, id, sound, at, gain, rate, pan) else { return false }
        // Only the device check reads a voice's start, so none is kept otherwise.
        if kind == 1 && checking { started[id] = at }
        return true
    }

    /// The device check (LLP 1096 §5): a tap on `mainMixerNode` finds each
    /// onset after a silence and journals its speaker time — the tap
    /// buffer's host time, plus its frame's offset, plus the latency still
    /// downstream of the tap — against the time its voice was aimed at.
    func check() -> String? {
        guard !checking else { return nil }
        checking = true
        let node = engine.mainMixerNode
        say(String(format: "sound check: presentation latency %.3f ms from the source, %.3f ms from the mixer, at %.0f Hz", (source?.outputPresentationLatency ?? 0) * 1000, node.outputPresentationLatency * 1000, format.sampleRate))
        let rate = node.outputFormat(forBus: 0).sampleRate
        var reason = [CChar](repeating: 0, count: 512)
        let tapped = exact_sound_engine_tap(engine, { [weak self] buffer, when in
            guard let self, let buffer, let when, let data = buffer.floatChannelData, when.isHostTimeValid else { return }
            let host = exact_sound_seconds(when.hostTime)
            let downstream = node.outputPresentationLatency
            for f in 0..<Int(buffer.frameLength) {
                if abs(data[0][f]) > 1e-4 {
                    if self.silentFor >= 0.05 {
                        let onset = host + Double(f) / rate + downstream
                        DispatchQueue.main.async { self.report(onset) }
                    }
                    self.silentFor = 0
                } else {
                    self.silentFor += 1 / rate
                }
            }
        }, &reason, reason.count)
        return tapped ? nil : text(reason)
    }

    func report(_ onset: Double) {
        guard let (id, aimed) = started.filter({ $0.value <= onset + 0.1 }).max(by: { $0.value < $1.value }) else { return }
        // A later onset follows a silence after this one, so it is never a
        // voice aimed at or before this voice: those went unheard, or sounded
        // without a silence before them.
        started = started.filter { $0.value > aimed }
        say(String(format: "sound check: voice %llu reached the speaker %+.3f ms from its time", id, (onset - aimed) * 1000))
    }
}

/// The output, its engine started when `start` (else by `exact_sound_engine`
/// 1), or nil with why not in `reason` (`size` bytes, NUL-terminated).
/// `exact_sound_open` and `exact_sound_close` may run off the main thread;
/// once attached, `exact_sound_op`, `exact_sound_counts` and
/// `exact_sound_engine` run on the main thread, the mixer ring's one producer.
@_cdecl("exact_sound_open")
public func exact_sound_open(_ paths: UnsafePointer<UnsafePointer<CChar>?>?, _ count: Int, _ context: UnsafeMutableRawPointer?, _ log: SoundLog?, _ start: Bool, _ reason: UnsafeMutablePointer<CChar>?, _ size: Int) -> UnsafeMutableRawPointer? {
    let list = (0..<count).compactMap { paths?[$0].map { String(cString: $0) } }
    let (arm, failure) = SoundArm.open(list, start: start, context: context, log: log)
    guard let arm else {
        if let reason, size > 0 { _ = strlcpy(reason, failure ?? "the output did not open", size) }
        return nil
    }
    return Unmanaged.passRetained(arm).toOpaque()
}

/// `kind` 1 plays `sound` from host second `at` times `gain`, at playback
/// rate `rate` and pan `pan`; 2 ends voice `id` at `at`; 3 ends every voice now;
/// 4 changes voice `id`'s gain, rate and pan (each NaN when not given) from
/// `at`, over `ramp` seconds (LLP 1096 D14). False while the mixer's ring has
/// no room: the op was not taken.
@_cdecl("exact_sound_op")
public func exact_sound_op(_ handle: UnsafeMutableRawPointer?, _ kind: UInt32, _ id: UInt64, _ sound: UInt32, _ at: Double, _ gain: Float, _ rate: Float, _ pan: Float, _ ramp: Double) -> Bool {
    guard let handle else { return true }
    return Unmanaged<SoundArm>.fromOpaque(handle).takeUnretainedValue().push(kind, id, sound, at, gain, rate, pan, ramp)
}

/// What `state.sounds.output` reports: live voices, dropped ops and plays, late starts.
@_cdecl("exact_sound_counts")
public func exact_sound_counts(_ handle: UnsafeMutableRawPointer?, _ out: UnsafeMutablePointer<UInt64>?) {
    guard let handle, let out else { return }
    let arm = Unmanaged<SoundArm>.fromOpaque(handle).takeUnretainedValue()
    out[0] = UInt64(exact_sound_live(arm.mixer)); out[1] = exact_sound_dropped(arm.mixer); out[2] = exact_sound_late(arm.mixer)
    out[3] = arm.engine.isRunning ? 1 : 0
}

/// 0 pauses the engine (an interruption began), 1 starts it, 2 starts the
/// device check, 3 marks it orphaned (the media services were reset), so its
/// close disposes of it inside a @try: false, with why in `reason`, when it
/// failed.
@_cdecl("exact_sound_engine")
public func exact_sound_engine(_ handle: UnsafeMutableRawPointer?, _ what: UInt32, _ reason: UnsafeMutablePointer<CChar>?, _ size: Int) -> Bool {
    guard let handle else { return false }
    let arm = Unmanaged<SoundArm>.fromOpaque(handle).takeUnretainedValue()
    if what == 3 { arm.orphaned = true; return true }
    guard let failure = what == 0 ? arm.pause() : what == 1 ? arm.start() : arm.check() else { return true }
    if let reason, size > 0 { _ = strlcpy(reason, failure, size) }
    return false
}

@_cdecl("exact_sound_close")
public func exact_sound_close(_ handle: UnsafeMutableRawPointer?) {
    guard let handle else { return }
    SoundArm.letGo(Unmanaged<SoundArm>.fromOpaque(handle).takeRetainedValue())
}
