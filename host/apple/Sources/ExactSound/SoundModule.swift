// @ref LLP 1096 D6, D8. The runner's voice table, played: a session's `sound`
// batch op names the plan's files at a boot and carries `play` (with its
// `playbackRate` and `pan` when not 1 and 0, LLP 1125 D10) and `end` ops
// in runner milliseconds, which become host seconds — runner time is
// `(CACurrentMediaTime() - t0) × 1000` — for the sound arm's mixer. The arm
// (soundarm/, AVFAudio) is a dylib loaded on demand, never ExactKit's link
// graph; nothing loads or plays under the agent, whose clock is virtual (D10).
import Foundation
import ExactAudioHost
import ExactKit
import QuartzCore
#if os(iOS) || os(tvOS)
import AVFoundation
import UIKit
#endif

typealias SoundLogCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void

/// The arm's five entry points: the dylib's, or a test's stand-in.
final class SoundLibrary {
    typealias Open = @convention(c) (UnsafePointer<UnsafePointer<CChar>?>?, Int, UnsafeMutableRawPointer?, SoundLogCallback?, Bool, UnsafeMutablePointer<CChar>?, Int) -> UnsafeMutableRawPointer?
    typealias Op = @convention(c) (UnsafeMutableRawPointer?, UInt32, UInt64, UInt32, Double, Float, Float, Float, Double) -> Bool
    typealias Counts = @convention(c) (UnsafeMutableRawPointer?, UnsafeMutablePointer<UInt64>?) -> Void
    typealias Engine = @convention(c) (UnsafeMutableRawPointer?, UInt32, UnsafeMutablePointer<CChar>?, Int) -> Bool
    typealias Close = @convention(c) (UnsafeMutableRawPointer?) -> Void
    let open: Open, op: Op, counts: Counts, engine: Engine, close: Close
    init(open: Open, op: Op, counts: Counts, engine: Engine, close: Close) {
        self.open = open; self.op = op; self.counts = counts; self.engine = engine; self.close = close
    }
    private convenience init(_ library: UnsafeMutableRawPointer) {
        func symbol<T>(_ name: String, _: T.Type) -> T { unsafeBitCast(dlsym(library, name)!, to: T.self) }
        self.init(open: symbol("exact_sound_open", Open.self), op: symbol("exact_sound_op", Op.self),
                  counts: symbol("exact_sound_counts", Counts.self), engine: symbol("exact_sound_engine", Engine.self),
                  close: symbol("exact_sound_close", Close.self))
    }
    static let shared: SoundLibrary? = {
        // As the video arm is loaded (VideoModule.swift): beside the Mac
        // executable; on iOS and tvOS, the app's Frameworks.
        #if os(macOS)
        let path = Bundle.main.executableURL!.deletingLastPathComponent().path + "/libexact_sound.dylib"
        #else
        let path = embeddedModule(framework: "ExactSound", dylib: "libexact_sound.dylib")
        #endif
        guard let library = dlopen(path, RTLD_NOW | RTLD_LOCAL) else {
            FileHandle.standardError.write(Data("exact sound: \(String(cString: dlerror()))\n".utf8)); return nil
        }
        guard ["open", "op", "counts", "engine", "close"].allSatisfy({ dlsym(library, "exact_sound_" + $0) != nil }) else {
            dlclose(library); return nil
        }
        return SoundLibrary(library)
    }()
}


/// One session's output, opened at its first voice, never at boot: an app
/// that plays nothing never loads the arm or touches the audio session or
/// AURemoteIO, whose RPC timeout aborts the process. The audio session (iOS
/// and tvOS) activates on the main thread, then loading the dylib, decoding
/// sounds and starting the engine run on a dedicated serial background queue
/// while ops arriving meanwhile queue on the same monotonic timeline (D6).
/// A failure is journaled and reported in `state`, its voices are skipped,
/// and the first voice `retryAfter` or more later tries again.
final class SoundOutput: AudioOutputting {
    /// The arm, its log context (+1 on `journal`, released after `close`), and its library.
    private struct Arm {
        let handle: UnsafeMutableRawPointer
        let context: UnsafeMutableRawPointer
        let library: SoundLibrary
    }
    /// What the arm's log lines reach: it outlives every arm made with it.
    private final class Journal { weak var output: SoundOutput? }
    /// One mixer op waiting behind an in-flight open or a full ring, on `now()`'s timeline.
    private struct PendingOp {
        let op: MixerOp
        let submitted: Double
    }
    /// Coordinates cancellation and media-services-reset orphaning between the
    /// main thread and `openQueue` without holding a strong reference to `SoundOutput`.
    private final class OpenGate {
        enum Status { case current, cancelled, orphaned }
        private let lock = NSLock()
        private var generation: UInt64 = 0
        private var orphaned: Set<UInt64> = []

        func next() -> UInt64 {
            lock.lock(); defer { lock.unlock() }
            generation &+= 1
            return generation
        }

        func cancel(orphan: Bool) -> UInt64 {
            lock.lock(); defer { lock.unlock() }
            if orphan { orphaned.insert(generation) }
            generation &+= 1
            return generation
        }

        func takeStatus(for gen: UInt64) -> Status {
            lock.lock(); defer { lock.unlock() }
            if gen == generation { return .current }
            return orphaned.remove(gen) != nil ? .orphaned : .cancelled
        }

        func takeOrphaned(_ gen: UInt64) -> Bool {
            lock.lock(); defer { lock.unlock() }
            return orphaned.remove(gen) != nil
        }
    }
    private enum Ready {
        case running(Arm)
        case opening
        case unavailable
    }

    private static let defaultOpenQueue = DispatchQueue(label: "dev.exact.sound.open", qos: .userInitiated)

    private let log: (String) -> Void
    private let resolve: (String) -> String
    private let library: () -> SoundLibrary?
    let openQueue: DispatchQueue
    private let journal = Journal()
    private let gate = OpenGate()
    private var arm: Arm?
    /// Whether `arm`'s engine runs as far as this output knows: false after
    /// an interruption that did not resume it.
    private var started = false
    /// Whether a background open is in flight for `openingGen`.
    private var opening = false
    private var openingGen: UInt64 = 0
    private var files: [String] = []
    private var interrupted = false
    /// The session must be activated again before the engine starts: an
    /// interruption ended without `shouldResume`, or its end never came.
    private var reactivate = false
    /// Why the last open failed, and when (host seconds), until one succeeds.
    private var failure: (reason: String, at: Double)?
    /// When the output last opened: one that stops again within `retryAfter`
    /// of it is a failure.
    private var opened: Double?
    /// Voices skipped because the output was not open.
    private var skipped: UInt64 = 0
    /// A sequence's timed haptics not yet played, by id (LLP 1125 D3), and
    /// how many played more than 10 ms late: UIKit's feedback generators
    /// cannot be scheduled ahead, so a blocked main thread delays them.
    private var haptics: [UInt64: DispatchWorkItem] = [:]
    private var hapticsLate: UInt64 = 0
    /// Ops waiting behind an in-flight open or a full mixer ring, in arrival
    /// order, pushed from the main queue once the arm is open and renders
    /// empty the ring.
    private var pending: [PendingOp] = []
    private var draining = false
    /// Plays submitted strictly before this host time are dropped when an open lands.
    private var discardedBefore = -Double.infinity
    /// The latest start of a voice handed to or queued for the arm, host seconds:
    /// a voice still ahead keeps the output from counting as idle.
    private var latestStart = -Double.infinity
    /// A running transport keeps the engine between hits (LLP 1125 D4).
    private var sequencePlaying = false
    /// Seconds after a failure before a voice tries again; settable for tests.
    var retryAfter = 1.0
    /// The host clock, on CACurrentMediaTime's timebase; settable for tests.
    var now: () -> Double = CACurrentMediaTime

    convenience init(_ session: ExactSession) {
        self.init(log: { [weak session] in session?.log($0) },
                  resolve: { [weak session] in NodeView.resolveSource($0, app: session?.app)?.path ?? $0 })
    }

    init(log: @escaping (String) -> Void, resolve: @escaping (String) -> String,
         library: @escaping () -> SoundLibrary? = { SoundLibrary.shared },
         openQueue: DispatchQueue = SoundOutput.defaultOpenQueue) {
        self.log = log
        self.resolve = resolve
        self.library = library
        self.openQueue = openQueue
        journal.output = self
    }

    deinit { shutdown() }

    /// The session is destroyed, or a boot names other files: any open in
    /// flight is invalidated, the arm is stopped and let go, and the session
    /// claim is given back.
    func shutdown() {
        sequencePlaying = false
        haptics.values.forEach { $0.cancel() }
        haptics = [:]
        cancelOpen(releaseSession: false)
        close()
        #if os(iOS) || os(tvOS)
        AudioSession.forgetIdle(ObjectIdentifier(self))
        AudioSession.release(ObjectIdentifier(self))
        #endif
    }

    /// The owner is about to change the session for speech (LLP 1133.012
    /// D4): an output with no playing sequence or unended voice stops and gives
    /// its hold back; the next voice opens it again, as after a route
    /// change. Whether it let the hold go.
    func stopIfIdle() -> Bool {
        guard !sequencePlaying else { return false }
        if opening {
            guard pending.isEmpty, now() > latestStart + 0.05 else { return false }
            say("sound: the idle output stopped so the audio session can change; the next sound opens it again")
            cancelOpen(releaseSession: true)
            return true
        }
        guard let arm else { return true }
        guard pending.isEmpty, counts(arm)[0] == 0, now() > latestStart + 0.05 else { return false }
        say("sound: the idle output stopped so the audio session can change; the next sound opens it again")
        close()
        #if os(iOS) || os(tvOS)
        AudioSession.release(ObjectIdentifier(self))
        #endif
        return true
    }

    /// A batch's `sound` op: the files at a boot (the last boot's voices end
    /// now), then its ops in order.
    func apply(_ payload: [String: Any]) {
        #if os(iOS) || os(tvOS)
        defer { AudioSession.playbackChanged() }
        #endif
        guard !ExactEnv.agentMode else { return }
        let submitted = now()
        if let files = payload["files"] as? [String] {
            // New files let the output and its session claim go; the next voice takes both again.
            if files != self.files {
                shutdown()
                self.files = files
                failure = nil
            } else if opening {
                // Drop ops queued for the previous boot while keeping the in-flight decode of the same files.
                pending = []
                latestStart = -.infinity
                discardedBefore = max(discardedBefore, submitted)
            } else if let arm {
                // The last boot's ops still waiting are let go; the stop of its
                // voices waits its turn like any op, so a full ring never skips it.
                pending = []
                latestStart = -.infinity
                send(arm, (3, 0, 0, 0, 0, 1, 0, 0), submitted: submitted)
            }
        }
        if let playing = payload["playing"] as? Bool { sequencePlaying = playing }
        for op in payload["ops"] as? [[String: Any]] ?? [] {
            let id = UInt64((op["id"] as? NSNumber)?.int64Value ?? 0), at = (op["at"] as? NSNumber)?.doubleValue ?? 0
            // Runner time to host seconds on CACurrentMediaTime's timebase (D6).
            let host = ExactEnv.t0 + at / 1000
            switch op["op"] as? String {
            case "play":
                if interrupted { say("sound skipped: interrupted"); continue }
                let mixerOp: MixerOp = (1, id, UInt32((op["sound"] as? NSNumber)?.intValue ?? 0), host,
                                        (op["gain"] as? NSNumber)?.floatValue ?? 1,
                                        (op["playbackRate"] as? NSNumber)?.floatValue ?? 1,
                                        (op["pan"] as? NSNumber)?.floatValue ?? 0, 0)
                switch ready() {
                case let .running(arm):
                    latestStart = max(latestStart, host)
                    send(arm, mixerOp, submitted: submitted)
                case .opening:
                    latestStart = max(latestStart, host)
                    pending.append(PendingOp(op: mixerOp, submitted: submitted))
                case .unavailable:
                    skipped += 1
                }
            // A change to a playing voice (LLP 1096 D14): a value not given is NaN.
            case "set":
                func given(_ key: String) -> Float { (op[key] as? NSNumber)?.floatValue ?? .nan }
                let mixerOp: MixerOp = (4, id, 0, host, given("gain"), given("playbackRate"), given("pan"),
                                        ((op["ramp"] as? NSNumber)?.doubleValue ?? 0) / 1000)
                if opening {
                    pending.append(PendingOp(op: mixerOp, submitted: submitted))
                } else if let arm {
                    send(arm, mixerOp, submitted: submitted)
                }
            case "end":
                let mixerOp: MixerOp = (2, id, 0, host, 0, 1, 0, 0)
                if opening {
                    pending.append(PendingOp(op: mixerOp, submitted: submitted))
                } else if let arm {
                    send(arm, mixerOp, submitted: submitted)
                }
            // A sequence step's haptic plays on the main thread at its time; it never opens the output.
            case "haptic":
                guard let kind = op["kind"] as? String else { continue }
                let item = DispatchWorkItem { [weak self] in
                    guard let self else { return }
                    self.haptics[id] = nil
                    if self.now() - host > 0.010 { self.hapticsLate += 1 }
                    Haptics.play(kind)
                }
                haptics[id] = item
                DispatchQueue.main.asyncAfter(deadline: .now() + max(0, host - now()), execute: item)
            case "unhaptic":
                haptics.removeValue(forKey: id)?.cancel()
            default:
                continue
            }
        }
    }

    /// An op to the mixer, after any it had no room for.
    typealias MixerOp = (kind: UInt32, id: UInt64, sound: UInt32, at: Double, gain: Float, rate: Float, pan: Float, ramp: Double)

    private func send(_ arm: Arm, _ op: MixerOp, submitted: Double) {
        if pending.isEmpty && arm.library.op(arm.handle, op.kind, op.id, op.sound, op.at, op.gain, op.rate, op.pan, op.ramp) { return }
        pending.append(PendingOp(op: op, submitted: submitted))
        scheduleDrain()
    }

    private func scheduleDrain() {
        guard !draining, !opening else { return }
        draining = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.005) { [weak self] in self?.drain() }
    }

    /// Push what waited for open or ring room, in order, until the ring is full
    /// again; what is left waits for the next render. Internal for tests.
    func drain() {
        draining = false
        guard !opening else { return }
        guard let arm else { pending = []; return }
        while let item = pending.first,
              arm.library.op(arm.handle, item.op.kind, item.op.id, item.op.sound, item.op.at, item.op.gain, item.op.rate, item.op.pan, item.op.ramp) {
            pending.removeFirst()
        }
        if !pending.isEmpty { scheduleDrain() }
    }

    #if os(iOS) || os(tvOS)
    private var hasLiveSound: Bool {
        if opening {
            return sequencePlaying || !pending.isEmpty || now() < latestStart + 0.05
        }
        guard let arm, started else { return false }
        let c = counts(arm)
        return c[3] == 1 && (sequencePlaying || c[0] > 0 || !pending.isEmpty || now() < latestStart + 0.05)
    }
    #endif

    /// The running output, opened asynchronously when there is none: at the
    /// first voice, after the system stopped the engine, or `retryAfter` after
    /// a failure.
    private func ready() -> Ready {
        if opening { return .opening }
        if let arm {
            if !started {
                // An interruption that did not resume: this voice resumes it.
                if let failed = start(arm) { fail(failed); close(); return .unavailable }
                return .running(arm)
            } else if counts(arm)[3] == 1 {
                return .running(arm)
            } else {
                close()
                // Stopped again within `retryAfter` of opening: a failure, so a route
                // that keeps stopping the engine costs one rebuild a second, not one a voice.
                if let opened, now() - opened < retryAfter {
                    fail("the output stopped again within \(String(format: "%g", retryAfter)) s of opening")
                } else {
                    say("sound: the output had stopped; opening it again")
                }
            }
        }
        if let failure, now() - failure.at < retryAfter { return .unavailable }
        return beginOpen() ? .opening : .unavailable
    }

    private func beginOpen() -> Bool {
        #if os(iOS) || os(tvOS)
        // The session before the engine: an output made with no active session is AURemoteIO's to fail.
        do { try AudioSession.hold(ObjectIdentifier(self), running: { [weak self] in self?.hasLiveSound ?? false }) } catch {
            fail("the audio session did not activate: \(error.localizedDescription)")
            return false
        }
        AudioSession.stopsWhenIdle(ObjectIdentifier(self)) { [weak self] in self?.stopIfIdle() ?? true }
        observe()
        #endif
        let resolvedPaths = files.map { resolve($0) }
        let gen = gate.next()
        openingGen = gen
        opening = true
        failure = nil
        let getLibrary = self.library
        let journal = self.journal
        let gate = self.gate
        let openQueue = self.openQueue
        openQueue.async { [weak self] in
            if gate.takeStatus(for: gen) != .current { return }
            guard let library = getLibrary() else {
                DispatchQueue.main.async { [weak self] in
                    self?.finishOpen(gen: gen, arm: nil, reason: "no sound module in this build")
                }
                return
            }
            let c = resolvedPaths.map { strdup($0) }
            defer { c.forEach { free($0) } }
            let context = Unmanaged.passRetained(journal).toOpaque()
            var reason = [CChar](repeating: 0, count: 512)
            let handle = c.map { UnsafePointer($0) }.withUnsafeBufferPointer {
                library.open($0.baseAddress, $0.count, context, { context, bytes, count in
                    guard let context, let bytes else { return }
                    let line = String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
                    let journal = Unmanaged<Journal>.fromOpaque(context).takeUnretainedValue()
                    DispatchQueue.main.async { journal.output?.say(line) }
                }, true, &reason, reason.count)
            }
            guard let handle else {
                Unmanaged<Journal>.fromOpaque(context).release()
                if gate.takeStatus(for: gen) != .current { return }
                let message = String(cString: reason)
                DispatchQueue.main.async { [weak self] in
                    self?.finishOpen(gen: gen, arm: nil, reason: message)
                }
                return
            }
            let opened = Arm(handle: handle, context: context, library: library)
            switch gate.takeStatus(for: gen) {
            case .cancelled:
                Self.discard(opened, orphan: false)
                return
            case .orphaned:
                Self.discard(opened, orphan: true)
                return
            case .current:
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.opening, self.openingGen == gen, !self.interrupted else {
                        let shouldOrphan = gate.takeOrphaned(gen)
                        openQueue.async { Self.discard(opened, orphan: shouldOrphan) }
                        return
                    }
                    self.finishOpen(gen: gen, arm: opened, reason: nil)
                }
            }
        }
        return true
    }

    private static func discard(_ arm: Arm, orphan: Bool) {
        if orphan { _ = arm.library.engine(arm.handle, 3, nil, 0) }
        arm.library.close(arm.handle)
        Unmanaged<Journal>.fromOpaque(arm.context).release()
    }

    private func finishOpen(gen: UInt64, arm opened: Arm?, reason: String?) {
        guard opening, openingGen == gen else { return }
        #if os(iOS) || os(tvOS)
        defer { AudioSession.playbackChanged() }
        #endif
        opening = false
        guard let opened else {
            skipped += UInt64(pending.filter { $0.op.kind == 1 }.count)
            pending = []
            latestStart = -.infinity
            fail(reason ?? "the output did not open")
            return
        }
        self.arm = opened
        started = true
        reactivate = false
        failure = nil
        self.opened = now()
        // The device check (LLP 1096 §5), when a development run asks for it.
        if ExactEnv.environment["EXACT_SOUND_CHECK"] == "1" { _ = opened.library.engine(opened.handle, 2, nil, 0) }
        if discardedBefore.isFinite {
            var kept: [PendingOp] = []
            kept.reserveCapacity(pending.count)
            var dropped = 0
            for item in pending {
                if item.op.kind == 1 && item.submitted < discardedBefore {
                    skipped += 1
                    dropped += 1
                } else {
                    kept.append(item)
                }
            }
            pending = kept
            if dropped > 0, !pending.contains(where: { $0.op.kind == 1 }) { latestStart = -.infinity }
        }
        drain()
    }

    private func cancelOpen(releaseSession: Bool, orphan: Bool = false) {
        let wasOpening = opening
        opening = false
        openingGen = gate.cancel(orphan: orphan && wasOpening)
        pending = []
        latestStart = -.infinity
        discardedBefore = max(discardedBefore, now())
        #if os(iOS) || os(tvOS)
        if wasOpening && releaseSession {
            AudioSession.release(ObjectIdentifier(self))
        } else if wasOpening {
            AudioSession.playbackChanged()
        }
        #endif
    }

    /// Starts `arm`'s engine again after an interruption, the session first
    /// when it must be activated again: nil, or why not.
    private func start(_ arm: Arm) -> String? {
        #if os(iOS) || os(tvOS)
        if reactivate { do { try AudioSession.hold(ObjectIdentifier(self), running: { [weak self] in self?.hasLiveSound ?? false }) } catch { return "the audio session did not activate again: \(error.localizedDescription)" } }
        #endif
        var reason = [CChar](repeating: 0, count: 512)
        guard arm.library.engine(arm.handle, 1, &reason, reason.count) else { return String(cString: reason) }
        started = true
        reactivate = false
        return nil
    }

    /// Journaled and reported; the session claim is given back, so a
    /// `playback` app's failed output leaves other apps' audio playing.
    private func fail(_ reason: String) {
        failure = (reason, now())
        #if os(iOS) || os(tvOS)
        AudioSession.release(ObjectIdentifier(self))
        #endif
        say("sound: the output did not open: \(reason); the app plays on silent, and a sound \(String(format: "%g", retryAfter)) s later tries again")
    }

    private func close() {
        #if os(iOS) || os(tvOS)
        defer { AudioSession.playbackChanged() }
        #endif
        pending = []
        latestStart = -.infinity
        guard let arm else { return }
        self.arm = nil
        started = false
        arm.library.close(arm.handle)
        Unmanaged<Journal>.fromOpaque(arm.context).release()
    }

    /// A line for the journal, and for stderr: a run outside the agent, the
    /// only one that plays, has no journal reader.
    private func say(_ line: String) {
        fputs(line + "\n", stderr)
        log(line)
    }

    /// The arm's live voices, dropped ops and plays, late starts, and whether its engine runs.
    private func counts(_ arm: Arm) -> [UInt64] {
        var c = [UInt64](repeating: 0, count: 4)
        arm.library.counts(arm.handle, &c)
        return c
    }

    /// `state.sounds.output` outside the agent: `closed` until the first
    /// voice, `opening` while the background open runs, `running` or `stopped`
    /// after it (`stopped` too while an interruption holds it); `failed`, with
    /// its `error`, after a failure.
    var state: [String: Any] {
        var state: [String: Any] = ["kind": "avaudioengine", "skipped": skipped, "hapticsLate": hapticsLate]
        if let arm {
            let c = counts(arm)
            state.merge(["state": started && c[3] == 1 ? "running" : "stopped", "live": c[0], "dropped": c[1], "late": c[2], "decoded": "\(files.count)/\(files.count)"]) { $1 }
        } else if opening {
            state["state"] = "opening"
        } else if let failure {
            state.merge(["state": "failed", "error": failure.reason]) { $1 }
        } else {
            state["state"] = "closed"
        }
        return state
    }

    #if os(iOS) || os(tvOS)
    /// The session's events, which the owner observes (LLP 1133.009 D7). An
    /// interruption pauses the engine. When it ends with `shouldResume`
    /// the session is activated and the engine started again, and a failure
    /// fails the output as a first open's does. Without it (the person
    /// started other audio), the next voice does that. An end that never
    /// came (the app was suspended) is taken as over when the app is active
    /// again and no other app's primary audio plays.
    /// Voices due between are not played (D8). A media services reset
    /// invalidates the engine: it is disposed of, and the next voice opens a
    /// new one (Apple QA1749).
    private func observe() {
        AudioSession.listen(ObjectIdentifier(self)) { [weak self] event in
            switch event {
            case .background: break
            case let .interruption(began, resume): self?.interruption(began: began, resume: resume)
            case let .appActive(othersPlaying): self?.becameActive(othersPlaying: othersPlaying)
            case .reset: self?.mediaServicesWereReset()
            }
        }
    }

    /// Internal for tests.
    func interruption(began: Bool, resume: Bool) {
        interrupted = began
        if began {
            if opening {
                for item in pending where item.op.kind == 1 { say("sound skipped: interrupted") }
                cancelOpen(releaseSession: true)
                return
            }
            guard let arm else { return }
            pending = []
            latestStart = -.infinity
            discardedBefore = max(discardedBefore, now())
            if started { _ = arm.library.engine(arm.handle, 0, nil, 0) }
            started = false
            return
        }
        guard let arm else { return }
        reactivate = true
        if resume, let failed = start(arm) { fail(failed); close() }
    }

    /// Internal for tests: an interruption whose end never came is over
    /// once no other app's primary audio plays; a call still under way keeps
    /// it, so the next voice does not take the session from the call.
    func becameActive(othersPlaying: Bool) {
        guard interrupted, !othersPlaying else { return }
        interrupted = false
        reactivate = true
    }

    /// Internal for tests.
    func mediaServicesWereReset() {
        if opening {
            say("sound: the media services were reset; the next sound opens the output again")
            cancelOpen(releaseSession: true, orphan: true)
            return
        }
        guard let arm else { return }
        say("sound: the media services were reset; the next sound opens the output again")
        _ = arm.library.engine(arm.handle, 3, nil, 0)
        close()
        AudioSession.release(ObjectIdentifier(self))
    }
    #endif
}
