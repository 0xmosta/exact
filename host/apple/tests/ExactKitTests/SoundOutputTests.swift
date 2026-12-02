// @ref LLP 1096 D8: the sound output is never opened at boot; the first
// voice opens it off the main thread while queuing ops on the same monotonic
// timeline. An open that fails is journaled, reported in `state.sounds.output`,
// skips its voices, gives back its session claim and is tried again by a voice
// a second later; an engine the system stopped is opened again by the next
// voice, and one that stops again within a second is a failure; an interruption
// resumes only with `shouldResume`; a media services reset disposes of the
// engine; a destroyed session lets its output go; races during an in-flight
// open discard stale handles off-main without leaking the session; AVAudioEngine's
// raises come back as reasons; and the arm caches bulk-copied PCM planes.
import AVFAudio
import ExactSoundRender
import XCTest
@testable import ExactAudioHost
@testable import ExactKit
@testable import ExactSound
@testable import ExactSoundArm

/// A stand-in for the arm: thread-safe so tests can exercise real off-main opens.
private enum Arm {
    private static let lock = NSLock()
    /// Each open's `start`.
    nonisolated(unsafe) private static var _opens: [Bool] = []
    /// Each open's resolved paths.
    nonisolated(unsafe) private static var _openPaths: [[String]] = []
    /// Whether each open ran on the main thread.
    nonisolated(unsafe) private static var _openThreads: [Bool] = []
    /// Whether each close ran on the main thread.
    nonisolated(unsafe) private static var _closeThreads: [Bool] = []
    /// Optional hook run inside `open` outside the lock (e.g. a semaphore gate).
    nonisolated(unsafe) private static var _onOpen: (() -> Void)?
    /// An open's failure, while set.
    nonisolated(unsafe) private static var _refuse: String?
    /// A start's failure, while set.
    nonisolated(unsafe) private static var _refuseStart: String?
    nonisolated(unsafe) private static var _running: UInt64 = 0
    nonisolated(unsafe) private static var _plays: [UInt64] = []
    /// Each play's playback rate and pan.
    nonisolated(unsafe) private static var _placed: [[Float]] = []
    /// Every engine call's `what`.
    nonisolated(unsafe) private static var _engine: [UInt32] = []
    nonisolated(unsafe) private static var _closes = 0
    /// Ops the ring takes before it is full; nil is room for all.
    nonisolated(unsafe) private static var _room: Int?
    /// Every op taken: its kind and id.
    nonisolated(unsafe) private static var _taken: [[UInt64]] = []
    nonisolated(unsafe) private static var _nextHandle: UInt = 0x5011

    static var opens: [Bool] { lock.withLock { _opens } }
    static var openPaths: [[String]] { lock.withLock { _openPaths } }
    static var openThreads: [Bool] { lock.withLock { _openThreads } }
    static var closeThreads: [Bool] { lock.withLock { _closeThreads } }
    static var onOpen: (() -> Void)? {
        get { lock.withLock { _onOpen } }
        set { lock.withLock { _onOpen = newValue } }
    }
    static var refuse: String? {
        get { lock.withLock { _refuse } }
        set { lock.withLock { _refuse = newValue } }
    }
    static var refuseStart: String? {
        get { lock.withLock { _refuseStart } }
        set { lock.withLock { _refuseStart = newValue } }
    }
    static var running: UInt64 {
        get { lock.withLock { _running } }
        set { lock.withLock { _running = newValue } }
    }
    static var plays: [UInt64] { lock.withLock { _plays } }
    static var placed: [[Float]] { lock.withLock { _placed } }
    static var engine: [UInt32] { lock.withLock { _engine } }
    static var closes: Int { lock.withLock { _closes } }
    static var room: Int? {
        get { lock.withLock { _room } }
        set { lock.withLock { _room = newValue } }
    }
    static var taken: [[UInt64]] { lock.withLock { _taken } }

    static func reset() {
        lock.withLock {
            _opens = []; _openPaths = []; _openThreads = []; _closeThreads = []
            _onOpen = nil; _refuse = nil; _refuseStart = nil; _running = 0
            _plays = []; _placed = []; _engine = []; _closes = 0; _room = nil
            _taken = []; _nextHandle = 0x5011
        }
    }

    static let library = SoundLibrary(
        open: { paths, count, _, _, start, reason, size in
            let list = (0..<count).compactMap { paths?[$0].map { String(cString: $0) } }
            let hook: (() -> Void)? = lock.withLock {
                _opens.append(start)
                _openPaths.append(list)
                _openThreads.append(Thread.isMainThread)
                return _onOpen
            }
            hook?()
            return lock.withLock {
                if let refuse = _refuse { _ = strlcpy(reason, refuse, size); return nil }
                _running = start ? 1 : 0
                let handle = _nextHandle
                _nextHandle += 8
                return UnsafeMutableRawPointer(bitPattern: handle)
            }
        },
        op: { _, kind, id, _, _, _, rate, pan, _ in
            lock.withLock {
                if let room = _room { guard room > 0 else { return false }; _room = room - 1 }
                _taken.append([UInt64(kind), id])
                if kind == 1 { _plays.append(id); _placed.append([rate, pan]) }
                return true
            }
        },
        counts: { _, out in
            out?[3] = lock.withLock { _running }
        },
        engine: { _, what, reason, size in
            lock.withLock {
                _engine.append(what)
                if what == 0 { _running = 0 }
                guard what == 1 else { return true }
                if let refuse = _refuseStart { _ = strlcpy(reason, refuse, size); return false }
                _running = 1
                return true
            }
        },
        close: { _ in
            lock.withLock {
                _closes += 1
                _closeThreads.append(Thread.isMainThread)
                _running = 0
            }
        })
}

final class SoundOutputTests: XCTestCase {
    private var journal: [String] = []
    private var clock = 100.0
    #if os(iOS) || os(tvOS)
    private let configuration = AudioSession.configuration
    #endif

    override func setUp() {
        Arm.reset(); journal = []; clock = 100
        #if os(iOS) || os(tvOS)
        AudioSession.reset()
        #endif
    }
    override func tearDown() {
        Arm.reset()
        #if os(iOS) || os(tvOS)
        AudioSession.reset()
        AudioSession.configuration = configuration
        #endif
    }

    private func output(queue: DispatchQueue? = nil) -> SoundOutput {
        let output = queue.map {
            SoundOutput(log: { [weak self] in self?.journal.append($0) }, resolve: { $0 }, library: { Arm.library }, openQueue: $0)
        } ?? SoundOutput(log: { [weak self] in self?.journal.append($0) }, resolve: { $0 }, library: { Arm.library })
        output.now = { [unowned self] in clock }
        output.apply(["files": ["assets/kick.wav"], "ops": []])
        return output
    }

    private func play(_ output: SoundOutput, _ id: Int) {
        output.apply(["ops": [["op": "play", "id": id, "sound": 0, "at": 0, "gain": 1]]])
    }

    private func state(_ output: SoundOutput) -> String? { output.state["state"] as? String }

    private func waitForOpen(_ output: SoundOutput) {
        waitFor("sound output open", facts: { "state=\(self.state(output) ?? "nil")" }) {
            self.state(output) != "opening"
        }
    }

    func testABootOpensNothingAndTheFirstVoiceOpensIt() {
        let output = output()
        XCTAssertEqual(Arm.opens, [], "a boot touches no audio")
        XCTAssertEqual(state(output), "closed")
        play(output, 1)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens, [true], "the first voice opens and starts it")
        XCTAssertEqual(Arm.openThreads, [false], "opening runs off the main thread")
        XCTAssertEqual(Arm.plays, [1])
        XCTAssertEqual(state(output), "running")
        play(output, 2)
        XCTAssertEqual(Arm.opens.count, 1, "once")
        XCTAssertEqual(Arm.plays, [1, 2])
    }

    /// LLP 1125 D3: an advance across several of a sequence's fills hands
    /// over more ops than the ring holds; each is taken, in order, as renders
    /// make room, and none is dropped.
    func testOpsTheRingHasNoRoomForWaitAndGoInOrder() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        Arm.room = 3
        output.apply(["ops": (2...6).map { ["op": "play", "id": $0, "sound": 0, "at": 0, "gain": 1] } + [["op": "end", "id": 2, "at": 0]]])
        XCTAssertEqual(Arm.plays, [1, 2, 3, 4])
        play(output, 7)
        XCTAssertEqual(Arm.plays, [1, 2, 3, 4], "behind the ops still waiting")
        Arm.room = 2
        output.drain()
        XCTAssertEqual(Arm.plays, [1, 2, 3, 4, 5, 6])
        Arm.room = nil
        output.drain()
        XCTAssertEqual(Arm.taken.suffix(3), [[1, 6], [2, 2], [1, 7]], "the end, then the later play, in the order given")
        XCTAssertEqual(Arm.plays, [1, 2, 3, 4, 5, 6, 7])
    }

    /// A boot with the same files stops the last boot's voices: the stop
    /// waits its turn when the ring is full, never skipped.
    func testABootsStopWaitsForRoom() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        Arm.room = 0
        output.apply(["files": ["assets/kick.wav"], "ops": []])
        XCTAssertFalse(Arm.taken.contains([3, 0]))
        Arm.room = nil
        output.drain()
        XCTAssertEqual(Arm.taken.last, [3, 0])
    }

    func testAPlayCarriesItsPlaybackRateAndPanToTheMixer() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.apply(["ops": [["op": "play", "id": 2, "sound": 0, "at": 0, "gain": 1, "playbackRate": 1.5, "pan": -0.25]]])
        XCTAssertEqual(Arm.placed, [[1, 0], [1.5, -0.25]], "a play without them is at rate 1, unpanned (LLP 1125 D10)")
    }

    func testAFailedOpenIsJournaledReportedSkippedAndTriedAgainASecondLater() {
        let output = output()
        Arm.refuse = "the output has no channels (no audio device)"
        play(output, 1)
        waitForOpen(output)
        XCTAssertEqual(Arm.plays, [])
        XCTAssertEqual(state(output), "failed")
        XCTAssertEqual(output.state["error"] as? String, "the output has no channels (no audio device)")
        XCTAssertEqual(output.state["skipped"] as? UInt64, 1)
        XCTAssertTrue(journal.contains { $0.hasPrefix("sound: the output did not open: the output has no channels (no audio device);") }, "\(journal)")
        clock += 0.5
        play(output, 2)
        XCTAssertEqual(Arm.opens.count, 1, "not tried again within the second")
        XCTAssertEqual(output.state["skipped"] as? UInt64, 2)
        clock += 0.5
        Arm.refuse = nil
        play(output, 3)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens.count, 2, "tried again a second later")
        XCTAssertEqual(Arm.plays, [3])
        XCTAssertEqual(state(output), "running")
        XCTAssertNil(output.state["error"])
    }

    func testAnEngineTheSystemStoppedIsOpenedAgainAndOneThatStopsAgainWithinASecondFails() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        clock += 2
        Arm.running = 0 // a route change, say
        XCTAssertEqual(state(output), "stopped")
        play(output, 2)
        waitForOpen(output)
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(Arm.opens, [true, true], "opened again at once")
        XCTAssertTrue(journal.contains("sound: the output had stopped; opening it again"), "\(journal)")
        Arm.running = 0
        clock += 0.5
        play(output, 3)
        XCTAssertEqual(Arm.opens.count, 2, "stopped again within the second of opening: a failure")
        XCTAssertEqual(state(output), "failed")
        clock += 1
        play(output, 4)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens.count, 3, "the cooldown's retry opens it")
        Arm.running = 0
        clock += 0.5
        play(output, 5)
        XCTAssertEqual(Arm.opens.count, 3, "the retry counts as an opening: stopped within its second, a failure")
        XCTAssertEqual(Arm.plays, [1, 2, 4])
    }

    func testNewFilesLetTheOutputGoAndTheNextVoiceOpensThem() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.apply(["files": ["assets/kick.wav", "assets/hat.wav"]])
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(state(output), "closed")
        play(output, 2)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens, [true, true])
    }

    func testShutdownLetsTheOutputGo() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.shutdown()
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(state(output), "closed")
    }

    func testOpenRunsOffMainAndDrainsQueuedOpsInArrivalOrder() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            entered.signal()
            release.wait()
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(state(output), "opening", "main returns immediately while open runs off-main")
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.apply(["ops": [
            ["op": "set", "id": 1, "at": 10, "gain": 0.5, "ramp": 20],
            ["op": "play", "id": 2, "sound": 0, "at": 20, "gain": 1],
            ["op": "end", "id": 1, "at": 30],
        ]])
        XCTAssertEqual(Arm.opens.count, 1, "ops arriving while opening do not start a second open")
        XCTAssertEqual(Arm.taken, [], "no op reaches the mixer until open completes")
        released = true
        release.signal()
        waitForOpen(output)
        XCTAssertEqual(state(output), "running")
        XCTAssertEqual(Arm.openThreads, [false])
        XCTAssertEqual(Arm.taken, [[1, 1], [4, 1], [1, 2], [2, 1]], "queued ops drain in strict arrival order")
    }

    func testSameFilesRebootWhileOpeningDropsPreviousOpsAndKeepsNewOnes() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            entered.signal()
            release.wait()
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.apply(["files": ["assets/kick.wav"], "ops": [["op": "play", "id": 2, "sound": 0, "at": 0, "gain": 1]]])
        released = true
        release.signal()
        waitForOpen(output)
        XCTAssertEqual(Arm.opens.count, 1)
        XCTAssertEqual(Arm.plays, [2], "the old boot's queued play is dropped while the new boot's plays")
    }

    func testShutdownAndDeinitWhileOpeningCloseStaleHandlesOffMain() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            entered.signal()
            release.wait()
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.shutdown()
        XCTAssertEqual(state(output), "closed")
        released = true
        release.signal()
        waitFor("stale handle closed off-main after shutdown") { Arm.closes == 1 }
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])

        // Deallocating SoundOutput while open is in flight closes the stale handle off-main.
        Arm.reset()
        let enteredDeinit = DispatchSemaphore(value: 0)
        let releaseDeinit = DispatchSemaphore(value: 0)
        var releasedDeinit = false
        defer { if !releasedDeinit { releaseDeinit.signal() } }
        Arm.onOpen = {
            enteredDeinit.signal()
            releaseDeinit.wait()
        }
        var transient: SoundOutput? = self.output()
        play(transient!, 9)
        XCTAssertEqual(enteredDeinit.wait(timeout: .now() + 5), .success)
        transient = nil
        releasedDeinit = true
        releaseDeinit.signal()
        waitFor("stale handle closed off-main after deinit") { Arm.closes == 1 }
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])

        // Shutdown after open finishes on openQueue but before main runs the completion block.
        Arm.reset()
        let queue = DispatchQueue(label: "dev.exact.sound.test.main-race")
        let raced = self.output(queue: queue)
        play(raced, 10)
        queue.sync {} // open finished and posted completion to main, which has not turned yet.
        XCTAssertEqual(Arm.opens.count, 1)
        raced.shutdown()
        waitFor("main-rejected stale handle closed off-main") { Arm.closes == 1 }
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])
    }

    func testReplacingFilesWhileOpeningDiscardsStaleHandleAndOpensNewFiles() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            if Arm.opens.count == 1 {
                entered.signal()
                release.wait()
            }
        }
        #if os(iOS) || os(tvOS)
        AudioSession.configuration = .init("playback")
        #endif
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.apply(["files": ["assets/hat.wav"], "ops": []])
        XCTAssertEqual(state(output), "closed")
        #if os(iOS) || os(tvOS)
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient, "replacing files while opening gives back the session")
        #endif
        play(output, 2)
        XCTAssertEqual(state(output), "opening")
        released = true
        release.signal()
        waitForOpen(output)
        XCTAssertEqual(state(output), "running")
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.openPaths, [["assets/kick.wav"], ["assets/hat.wav"]])
        XCTAssertEqual(Arm.plays, [2])
    }

    func testStopIfIdleWhileOpeningRefusesActivePlayAndCancelsIdleOpen() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            entered.signal()
            release.wait()
        }
        #if os(iOS) || os(tvOS)
        AudioSession.configuration = .init("playback")
        #endif
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        XCTAssertFalse(output.stopIfIdle(), "a queued play keeps the in-flight open alive")
        // Same-files reboot clears pending ops so the in-flight open becomes idle.
        output.apply(["files": ["assets/kick.wav"], "playing": false, "ops": []])
        XCTAssertTrue(output.stopIfIdle(), "an idle in-flight open cancels cleanly")
        XCTAssertEqual(state(output), "closed")
        #if os(iOS) || os(tvOS)
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient, "cancelling an idle open releases the audio session")
        #endif
        released = true
        release.signal()
        waitFor("cancelled idle open closed off-main") { Arm.closes == 1 }
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])
    }

    func testFailedOpenCountsAllQueuedPlaysAsSkippedAndMissingModuleFailsCleanly() {
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.refuse = "the output has no channels (no audio device)"
        Arm.onOpen = {
            entered.signal()
            release.wait()
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.apply(["ops": [
            ["op": "play", "id": 2, "sound": 0, "at": 10, "gain": 1],
            ["op": "end", "id": 1, "at": 20],
        ]])
        released = true
        release.signal()
        waitForOpen(output)
        XCTAssertEqual(state(output), "failed")
        XCTAssertEqual(output.state["skipped"] as? UInt64, 2, "both queued plays are counted as skipped")
        XCTAssertEqual(Arm.plays, [])

        let missing = SoundOutput(log: { [weak self] in self?.journal.append($0) }, resolve: { $0 }, library: { nil })
        missing.now = { [unowned self] in clock }
        missing.apply(["files": ["assets/kick.wav"], "ops": []])
        play(missing, 3)
        waitForOpen(missing)
        XCTAssertEqual(state(missing), "failed")
        XCTAssertEqual(missing.state["error"] as? String, "no sound module in this build")
        XCTAssertEqual(missing.state["skipped"] as? UInt64, 1)
    }

    #if os(iOS) || os(tvOS)
    func testASessionThatDoesNotActivateLeavesTheEngineUntouched() {
        let output = output()
        struct Busy: Error {}
        AudioSession.nextHoldFailure = Busy()
        play(output, 1)
        XCTAssertEqual(Arm.opens, [], "no output made with no active session")
        XCTAssertEqual(state(output), "failed")
        XCTAssertTrue((output.state["error"] as? String)?.hasPrefix("the audio session did not activate") == true)
    }

    /// A playback app's failed output gives the session back, so other
    /// apps' audio is not left paused.
    func testAFailedOpenGivesTheSessionBack() {
        AudioSession.configuration = .init("playback")
        let output = output()
        Arm.refuse = "the output has no channels (no audio device)"
        play(output, 1)
        waitForOpen(output)
        XCTAssertEqual(state(output), "failed")
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient)
    }

    func testInterruptionDuringOpenDropsQueuedPlaysReleasesSessionAndClosesStaleHandleOffMain() {
        AudioSession.configuration = .init("playback")
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            if Arm.opens.count == 1 {
                entered.signal()
                release.wait()
            }
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .playback)
        output.interruption(began: true, resume: false)
        XCTAssertEqual(state(output), "closed")
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient, "interrupted in-flight open releases the session")
        XCTAssertTrue(journal.contains("sound skipped: interrupted"))
        released = true
        release.signal()
        waitFor("interrupted in-flight open closed off-main") { Arm.closes == 1 }
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])
        output.interruption(began: false, resume: false)
        play(output, 2)
        waitForOpen(output)
        XCTAssertEqual(state(output), "running")
        XCTAssertEqual(Arm.plays, [2])
    }

    func testMediaServicesResetDuringOpenOrphansAndClosesStaleHandleOffMain() {
        AudioSession.configuration = .init("playback")
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { release.signal() } }
        Arm.onOpen = {
            if Arm.opens.count == 1 {
                entered.signal()
                release.wait()
            }
        }
        let output = output()
        play(output, 1)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
        output.mediaServicesWereReset()
        XCTAssertEqual(state(output), "closed")
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient, "reset during open releases the session")
        released = true
        release.signal()
        waitFor("orphaned in-flight open closed off-main") { Arm.closes == 1 }
        XCTAssertEqual(Arm.engine, [3], "stale handle marked orphaned before close (QA1749)")
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])
        play(output, 2)
        waitForOpen(output)
        XCTAssertEqual(state(output), "running")
        XCTAssertEqual(Arm.plays, [2])

        // Reset after open finishes on openQueue but before main runs the completion block.
        Arm.reset()
        let queue = DispatchQueue(label: "dev.exact.sound.test.reset-main-race")
        let raced = self.output(queue: queue)
        play(raced, 3)
        queue.sync {}
        raced.mediaServicesWereReset()
        waitFor("main-rejected reset handle orphaned and closed off-main") { Arm.closes == 1 }
        XCTAssertEqual(Arm.engine, [3])
        XCTAssertEqual(Arm.closeThreads, [false])
        XCTAssertEqual(Arm.plays, [])
    }

    func testARestartThatFailsAfterAnInterruptionFailsTheOutputUntilASecondLater() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.interruption(began: true, resume: false)
        XCTAssertEqual(Arm.engine, [0])
        play(output, 2)
        XCTAssertTrue(journal.contains("sound skipped: interrupted"))
        Arm.refuseStart = "the engine did not start: still in a call"
        output.interruption(began: false, resume: true)
        XCTAssertEqual(state(output), "failed")
        XCTAssertEqual(output.state["error"] as? String, "the engine did not start: still in a call")
        XCTAssertEqual(Arm.closes, 1)
        Arm.refuseStart = nil
        play(output, 3)
        XCTAssertEqual(Arm.opens.count, 1, "not opened again within the second")
        clock += 1
        play(output, 4)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens.count, 2)
        XCTAssertEqual(Arm.plays, [1, 4])
    }

    /// Without `shouldResume` (the person started other audio) nothing
    /// restarts; the next voice activates the session and starts the engine.
    func testAnInterruptionEndedWithoutResumeWaitsForTheNextVoice() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.interruption(began: true, resume: false)
        output.interruption(began: false, resume: false)
        XCTAssertEqual(Arm.engine, [0], "not restarted")
        XCTAssertEqual(state(output), "stopped")
        play(output, 2)
        XCTAssertEqual(Arm.engine, [0, 1], "the voice starts it")
        XCTAssertEqual(Arm.plays, [1, 2])
        XCTAssertEqual(state(output), "running")
    }

    /// An interruption's end that never came (the app was suspended) is
    /// over when the app is active again, unless another app's primary
    /// audio (a call still under way) plays.
    func testBecomingActiveEndsAnInterruptionWhoseEndNeverCameOnceNothingElsePlays() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.interruption(began: true, resume: false)
        output.becameActive(othersPlaying: true)
        play(output, 2)
        XCTAssertEqual(Arm.engine, [0], "the call keeps the interruption: nothing activated")
        output.becameActive(othersPlaying: false)
        play(output, 3)
        XCTAssertEqual(Arm.plays, [1, 3])
    }

    /// A boot with other files gives the session back with the engine.
    func testNewFilesGiveTheSessionBack() {
        AudioSession.configuration = .init("playback")
        let output = output()
        play(output, 1)
        waitForOpen(output)
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .playback)
        output.apply(["files": ["assets/hat.wav"]])
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(AVAudioSession.sharedInstance().category, .ambient)
    }

    func testAMediaServicesResetDisposesOfTheEngine() {
        let output = output()
        play(output, 1)
        waitForOpen(output)
        output.mediaServicesWereReset()
        XCTAssertEqual(Arm.engine, [3], "orphaned before its close")
        XCTAssertEqual(Arm.closes, 1)
        XCTAssertEqual(state(output), "closed")
        play(output, 2)
        waitForOpen(output)
        XCTAssertEqual(Arm.opens.count, 2)
    }
    #endif

    func testPCMBankBulkCopiesMonoAndStereoFramesAndCachesAcrossReopens() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pcm-bank-" + UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let monoSamples: [Int16] = [0, 8_192, 16_384, -8_192, -16_384, 24_576, -24_576, 4_096]
        let monoURL = dir.appendingPathComponent("mono.wav")
        try wav16(channels: [monoSamples], sampleRate: 48_000).write(to: monoURL)

        let leftSamples: [Int16] = [1_024, 2_048, 4_096, 8_192, 16_384, -16_384, -8_192, -4_096]
        let rightSamples: [Int16] = [-1_024, -2_048, -4_096, -8_192, -16_384, 16_384, 8_192, 4_096]
        let stereoURL = dir.appendingPathComponent("stereo.wav")
        try wav16(channels: [leftSamples, rightSamples], sampleRate: 48_000).write(to: stereoURL)

        let bank = PCMBank()

        // Mono -> mono output: 1 plane matching exact input samples.
        let monoToMono = try XCTUnwrap(bank.load(monoURL.path, sampleRate: 48_000, outputChannels: 1))
        XCTAssertEqual(monoToMono.frames, UInt32(monoSamples.count))
        XCTAssertEqual(monoToMono.channels, 1)
        XCTAssertEqual(monoToMono.sourceChannels, 1)
        for (i, s) in monoSamples.enumerated() {
            XCTAssertEqual(monoToMono.buffer[i], Float(s) / 32_768.0, accuracy: 1e-5)
        }
        XCTAssertEqual(bank.decodes, 1)

        // Same path + same format reuses the exact cached DecodedPlane without re-decoding.
        let monoHit = try XCTUnwrap(bank.load(monoURL.path, sampleRate: 48_000, outputChannels: 1))
        XCTAssertTrue(monoHit === monoToMono)
        XCTAssertEqual(bank.decodes, 1)

        // Mono -> stereo output: 2 planes, both equal to mono samples, invalidates by channel count.
        let monoToStereo = try XCTUnwrap(bank.load(monoURL.path, sampleRate: 48_000, outputChannels: 2))
        XCTAssertEqual(monoToStereo.channels, 2)
        XCTAssertEqual(monoToStereo.sourceChannels, 1)
        XCTAssertEqual(bank.decodes, 2)
        for c in 0..<2 {
            for (i, s) in monoSamples.enumerated() {
                XCTAssertEqual(monoToStereo.buffer[c * monoSamples.count + i], Float(s) / 32_768.0, accuracy: 1e-5)
            }
        }

        // Stereo -> stereo and stereo -> mono both keep distinct L and R planes.
        for outputChannels in [UInt32(2), UInt32(1)] {
            let decoded = try XCTUnwrap(bank.load(stereoURL.path, sampleRate: 48_000, outputChannels: outputChannels))
            XCTAssertEqual(decoded.frames, UInt32(leftSamples.count))
            XCTAssertEqual(decoded.channels, 2)
            XCTAssertEqual(decoded.sourceChannels, 2)
            for (i, s) in leftSamples.enumerated() {
                XCTAssertEqual(decoded.buffer[i], Float(s) / 32_768.0, accuracy: 1e-5)
            }
            for (i, s) in rightSamples.enumerated() {
                XCTAssertEqual(decoded.buffer[leftSamples.count + i], Float(s) / 32_768.0, accuracy: 1e-5)
            }
        }
        XCTAssertEqual(bank.decodes, 4)

        // Different sample rate invalidates and resamples.
        let resampled = try XCTUnwrap(bank.load(monoURL.path, sampleRate: 24_000, outputChannels: 2))
        XCTAssertEqual(bank.decodes, 5)
        XCTAssertEqual(resampled.channels, 2)
        XCTAssertGreaterThan(resampled.frames, 0)
        XCTAssertLessThan(resampled.frames, UInt32(monoSamples.count))

        // Replacing the file invalidates cached entries for that path and returns new samples.
        let updatedSamples: [Int16] = [16_384, 16_384, 16_384, 16_384, 16_384, 16_384, 16_384, 16_384, 16_384, 16_384]
        try wav16(channels: [updatedSamples], sampleRate: 48_000).write(to: monoURL, options: .atomic)
        let reloaded = try XCTUnwrap(bank.load(monoURL.path, sampleRate: 48_000, outputChannels: 1))
        XCTAssertEqual(bank.decodes, 6)
        XCTAssertFalse(reloaded === monoToMono)
        XCTAssertEqual(reloaded.frames, UInt32(updatedSamples.count))
        XCTAssertEqual(reloaded.buffer[0], 0.5, accuracy: 1e-5)
        // The previously retained DecodedPlane stays intact despite its cache entry being evicted.
        XCTAssertEqual(monoToMono.buffer[2], 0.5, accuracy: 1e-5)
    }

    func testPCMBankLRUEvictionBoundsMemoryWhileKeepingRetainedPlanesAlive() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pcm-lru-" + UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let frames = 64
        let oneEntryBytes = frames * 2 * MemoryLayout<Float>.stride
        let bank = PCMBank(maxBytes: oneEntryBytes * 2)

        func makeFile(_ name: String, _ sample: Int16) throws -> URL {
            let url = dir.appendingPathComponent(name)
            try wav16(channels: [[Int16](repeating: sample, count: frames)], sampleRate: 48_000).write(to: url)
            return url
        }
        let a = try makeFile("a.wav", 8_192)
        let b = try makeFile("b.wav", 16_384)
        let c = try makeFile("c.wav", 24_576)

        let planeA = try XCTUnwrap(bank.load(a.path, sampleRate: 48_000, outputChannels: 2))
        let planeB = try XCTUnwrap(bank.load(b.path, sampleRate: 48_000, outputChannels: 2))
        // Touch A so B becomes least recently used.
        XCTAssertTrue(bank.load(a.path, sampleRate: 48_000, outputChannels: 2) === planeA)
        _ = try XCTUnwrap(bank.load(c.path, sampleRate: 48_000, outputChannels: 2))
        XCTAssertEqual(bank.cachedCount, 2)
        XCTAssertLessThanOrEqual(bank.cachedBytes, oneEntryBytes * 2)
        XCTAssertEqual(bank.decodes, 3)
        // A is still cached; B was evicted and re-decodes on next load.
        XCTAssertTrue(bank.load(a.path, sampleRate: 48_000, outputChannels: 2) === planeA)
        XCTAssertEqual(bank.decodes, 3)
        // Retained planeB remains safely readable after eviction (guards leaked SoundArms).
        XCTAssertEqual(planeB.buffer[0], 0.5, accuracy: 1e-5)
        XCTAssertEqual(planeB.buffer[frames], 0.5, accuracy: 1e-5)
        let reloadedB = try XCTUnwrap(bank.load(b.path, sampleRate: 48_000, outputChannels: 2))
        XCTAssertFalse(reloadedB === planeB)
        XCTAssertEqual(bank.decodes, 4)
    }

    func testAnAVAudioEngineRaiseComesBackAsAReason() {
        var reason = [CChar](repeating: 0, count: 512)
        // Starting an engine with neither an input nor an output node raises,
        // and touches no audio device.
        XCTAssertFalse(exact_sound_engine_start(AVAudioEngine(), &reason, reason.count))
        XCTAssertTrue(String(cString: reason).hasPrefix("AVAudioEngine raised "), String(cString: reason))
    }

    /// An orphan's disposal releases the engine handed over, inside its @try.
    func testDisposingAnOrphanReleasesItsEngine() {
        weak var gone: AVAudioEngine?
        autoreleasepool {
            let engine = AVAudioEngine()
            gone = engine
            exact_sound_engine_dispose(Unmanaged.passRetained(engine).toOpaque(), nil)
        }
        XCTAssertNil(gone)
    }

    /// Builds a 16-bit PCM WAV from per-channel sample arrays.
    private func wav16(channels: [[Int16]], sampleRate: Int) -> Data {
        let ch = channels.count, frames = channels[0].count, bytes = frames * ch * 2
        var d = Data()
        func u32(_ v: Int) { withUnsafeBytes(of: UInt32(v).littleEndian) { d.append(contentsOf: $0) } }
        func u16(_ v: Int) { withUnsafeBytes(of: UInt16(v).littleEndian) { d.append(contentsOf: $0) } }
        func i16(_ v: Int16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        d.append(contentsOf: Array("RIFF".utf8)); u32(36 + bytes); d.append(contentsOf: Array("WAVE".utf8))
        d.append(contentsOf: Array("fmt ".utf8)); u32(16); u16(1); u16(ch); u32(sampleRate); u32(sampleRate * ch * 2); u16(ch * 2); u16(16)
        d.append(contentsOf: Array("data".utf8)); u32(bytes)
        for f in 0..<frames {
            for c in 0..<ch { i16(channels[c][f]) }
        }
        return d
    }

    #if os(macOS)
    /// The agent's `state` fills `sounds.output` from the session's output,
    /// and its journal has the failure: a boot opens nothing, a press opens.
    func testTheAgentsStateReportsTheOutputAndTheJournalItsFailure() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("assets"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try wav().write(to: dir.appendingPathComponent("assets/tick.wav"))
        try """
        sound "assets/tick.wav"
        component App
          action go
            playSound("assets/tick.wav")
          view
            column
              button "Go" press=go testId="go"
        """.write(to: dir.appendingPathComponent("app.contract"), atomically: true, encoding: .utf8)
        let compiler = Process(), said = Pipe()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", dir.appendingPathComponent("app.contract").path, "-o", dir.appendingPathComponent("app.plan").path]
        compiler.standardError = said
        try compiler.run(); compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0, String(decoding: said.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self))

        let session = ExactApp.shared.makeSession(label: "sound-" + UUID().uuidString)
        defer { session.destroy() }
        let output = SoundOutput(log: { [weak session] in session?.log($0) }, resolve: { $0 }, library: { Arm.library })
        session.sound = output
        Arm.refuse = "the output has no channels (no audio device)"
        XCTAssertNil(session.boot(plan: try Data(contentsOf: dir.appendingPathComponent("app.plan")), size: CGSize(width: 300, height: 200)).error)
        XCTAssertEqual(Arm.opens, [], "the boot opened no output")
        XCTAssertEqual(try self.output(session)["state"] as? String, "closed")

        let go = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "go" })
        session.apply(session.runtime.press(go.id, now: session.now()))
        waitForOpen(output)
        XCTAssertEqual(try self.output(session)["state"] as? String, "failed")
        XCTAssertEqual(try self.output(session)["error"] as? String, "the output has no channels (no audio device)")
        XCTAssertTrue(session.agent(#"{"op":"logs","since":0}"#).contains("sound: the output did not open: the output has no channels (no audio device)"))

        Arm.refuse = nil
        output.retryAfter = 0
        session.apply(session.runtime.press(go.id, now: session.now()))
        waitForOpen(output)
        XCTAssertEqual(try self.output(session)["state"] as? String, "running")
        XCTAssertEqual(Arm.plays.count, 1)
        session.destroy()
        XCTAssertEqual(Arm.closes, 1, "a destroyed session lets its output go")
    }

    /// `state.sounds.output` as the agent replies it.
    private func output(_ session: ExactSession) throws -> [String: Any] {
        let pipe = Pipe(), savedOut = Agent.out, savedRoutes = Agent.routes
        Agent.out = pipe.fileHandleForWriting
        Agent.routes = [("sound", session)]
        defer { Agent.out = savedOut; Agent.routes = savedRoutes }
        Agent.handle(#"{"op":"state"}"#)
        try pipe.fileHandleForWriting.close()
        let reply = try XCTUnwrap(try JSONSerialization.jsonObject(with: pipe.fileHandleForReading.readDataToEndOfFile()) as? [String: Any])
        return try XCTUnwrap((reply["sounds"] as? [String: Any])?["output"] as? [String: Any], "\(reply["sounds"] ?? "no sounds")")
    }

    /// A tenth of a second of 16-bit mono silence at 48 kHz.
    private func wav() -> Data {
        wav16(channels: [[Int16](repeating: 0, count: 4_800)], sampleRate: 48_000)
    }
    #endif
}
