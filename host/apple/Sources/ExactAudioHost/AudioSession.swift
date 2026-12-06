// @ref LLP 1096 D8, LLP 1133.009 D7. The app's one AVAudioSession owner: the
// only `setCategory` caller, so the sound arm, a video with sound, a canvas's
// audio and a package's capture all run in one session the owner composes.
// iOS and tvOS only: AVAudioSession is unavailable on the Mac, where the arm
// starts its engine with no category and a capture's claim composes nothing.
//
// The app holds `.ambient`, `.playback`, or `.playback` with `.mixWithOthers`
// (`playback-mix`). With no holder, claim or active call it rests: `.ambient`, or for
// `playback-mix` the app's own configuration, which already mixes, so its
// category never changes under output that is running. Before a GPU module
// makes a surface, an unclaimed session takes its resting configuration
// without activation, so an output opened before its `exact:audio` request
// mixes (and, under `playback-mix`, is already in the category the request
// asks for: a change while that output plays interrupts other apps' audio).
// A media player takes it too, when it is made. A muted video never holds the
// session, but AVPlayer activates the session as it finds it once it plays,
// and iOS's default category, `.soloAmbient`, does not mix: left there, a
// silent background video would stop other apps' audio.
//
// A capture (a microphone, LLP 1133.009) claims the session: while any claim
// is held the category is `.playAndRecord`, with the mode and options of the
// claim that started the running capture, so the app's own sound still plays
// (`.record` would silence it); the category changes when the first claim
// comes and when the last goes, and nowhere else while one is held. Each claim
// hears the owner's interruptions, their ends, media-services resets and
// route changes, observed once for the process on the main queue; so does
// each holder of sound that listens (the sound arm).
//
// Speech claims too (LLP 1133.012 D4): a queue that speaks holds one, of a
// spoken type, and the process's speech configuration is the strongest held
// (`playback` over `transient-solo` over `transient`), all `.playback`. The
// session changes for speech only while no other I/O runs (no capture, no
// live player, no holder left once an idle sound arm has been asked to stop),
// since a change stops a running engine or player; until then speech plays in
// the session as it stands, and the next boundary at which nothing runs
// applies it. When the last speech claim goes and nothing else runs, the
// session is given up with `.notifyOthersOnDeactivation`, so what a prompt
// ducked or interrupted comes back.
//
// A call claims too (LLP 1133.033 D10), made by `@exact/calls` when CallKit
// starts or answers a call: `.playAndRecord` in `.voiceChat` (`.videoChat`
// for a video call), set before the action is fulfilled, and never
// activated here: the system activates a call's session
// (`provider(_:didActivate:)`), and an app that activates first blocks the
// phone session. Until its last claim ends and the system deactivates it,
// no other path changes the category or activation: captures and the app's
// own sound use the call's configuration. The claim lasts while any call
// does; when the last ends, the app's category comes back at the deactivation
// that follows, or at once, without activating, when already inactive.
//
// Every category and activation change runs on one serial queue, in the
// order the owner decided it on the main thread. Activating can take hundreds
// of milliseconds (Apple flags it as a hang risk on the main thread), so a
// capture's claim made `deferred` returns at once and changes the session on
// that queue; its claimant hears 5 once the session is active, or 6 when it
// would not activate, before starting its engine. Every other change waits
// on the queue from the main thread, as it always waited for the session.
#if os(iOS) || os(tvOS)
import AVFoundation
import ExactKit
import Foundation
import UIKit

protocol AudioSessionBackend: AnyObject {
    var category: AVAudioSession.Category { get }
    var categoryOptions: AVAudioSession.CategoryOptions { get }
    var mode: AVAudioSession.Mode { get }
    var secondaryAudioShouldBeSilencedHint: Bool { get }
    func setCategory(_ category: AVAudioSession.Category, mode: AVAudioSession.Mode, options: AVAudioSession.CategoryOptions) throws
    func setActive(_ active: Bool, options: AVAudioSession.SetActiveOptions) throws
}

extension AVAudioSession: AudioSessionBackend {}

package enum AudioSession {
    /// Wire the audio session and AVFoundation layer checks into ExactKit's core hooks.
    package static func claim() {
        MediaLink.audioSession = AudioSessionCalls(
            beginPresentation: beginPresentation,
            endPresentation: endPresentation,
            backgroundExecutionEligible: backgroundExecutionEligible,
            enteredBackground: enteredBackground
        )
        MediaLink.isRenderServerMediaLayer = { layer in
            #if os(iOS)
            layer is AVPlayerLayer || layer is AVSampleBufferDisplayLayer || layer is AVCaptureVideoPreviewLayer
            #else
            layer is AVPlayerLayer || layer is AVSampleBufferDisplayLayer
            #endif
        }
    }
    nonisolated(unsafe) static var session: any AudioSessionBackend = AVAudioSession.sharedInstance()
    nonisolated(unsafe) static var notifications = NotificationCenter.default {
        didSet {
            guard notifications !== oldValue else { return }
            observers.forEach(oldValue.removeObserver)
            observers.removeAll()
            applied = nil
        }
    }
    /// Where the session is changed, in order (file doc).
    static let queue = DispatchQueue(label: "exact.audio-session", qos: .userInitiated)
    /// Tracks whether the latest deferred capture activation failed, shared by claims that join it.
    private final class DeferredActivation { var failed = false }
    nonisolated(unsafe) private static var pendingActivation: DeferredActivation?
    /// `app.json`'s `audio_session`, baked into the Info.plist as
    /// `ExactAudioSession`. Both playback values ignore the ring/silent
    /// switch; `playback-mix` also leaves other apps' audio at its level.
    struct Configuration: Equatable {
        let category: AVAudioSession.Category
        let mode: AVAudioSession.Mode
        let options: AVAudioSession.CategoryOptions
        init(_ value: String?) {
            self.init(category: value == "playback" || value == "playback-mix" ? .playback : .ambient,
                      options: value == "playback-mix" ? [.mixWithOthers] : [])
        }
        init(category: AVAudioSession.Category, mode: AVAudioSession.Mode = .default,
             options: AVAudioSession.CategoryOptions) {
            self.category = category; self.mode = mode; self.options = options
        }
    }
    // This owner is the only category writer. A reset makes its last successful
    // configuration unknown; joining holders otherwise need no media-server reads.
    nonisolated(unsafe) private static var applied: Configuration? {
        willSet { if newValue != nil { observe() } }
    }
    nonisolated(unsafe) private static var activatedConfiguration: Configuration?
    /// The app's category and options, settable together for tests.
    nonisolated(unsafe) static var configuration = Configuration(Bundle.main.object(forInfoDictionaryKey: "ExactAudioSession") as? String)
    /// The session with nothing holding it. Returning to ambient exists to stop
    /// interrupting other apps' audio, which a mixing configuration never does.
    static var resting: Configuration {
        configuration.options.contains(.mixWithOthers) ? configuration : Configuration(nil)
    }
    /// What wants the app's category now: the sound arm and a canvas's audio
    /// for as long as they run, and each video while it has sound. A want
    /// whose activation failed (during a call) stays, and is activated again
    /// when the interruption ends with `shouldResume`.
    nonisolated(unsafe) private static var holders: Set<ObjectIdentifier> = []
    /// Every live media player, muted or not: deactivating the session would
    /// stop a running one, so the session is only given up when none is left.
    nonisolated(unsafe) private static var players: Set<ObjectIdentifier> = []
    nonisolated(unsafe) private static var observers: [NSObjectProtocol] = []

    /// A capture's claim: its mode, options, whether it may run in the
    /// background, and what it is told (1 interrupted, 2 the interruption
    /// ended, 3 media services were reset, 4 the route changed).
    struct Capture {
        let mode: AVAudioSession.Mode, options: AVAudioSession.CategoryOptions, background: Bool
        let events: (UInt32) -> Void
    }
    nonisolated(unsafe) private static var captures: [UInt64: Capture] = [:]
    nonisolated(unsafe) private static var nextCapture: UInt64 = 0
    /// The first capture's mode and options, kept until the last capture ends
    /// (LLP 1133.009 D3, D7), including while a call defers applying them.
    nonisolated(unsafe) private static var configuring: Capture?

    /// A queue's speech claim (LLP 1133.012 D4): its spoken type and what it is told.
    struct Speech {
        let type: String, events: (UInt32) -> Void
    }
    nonisolated(unsafe) private static var speeches: [UInt64: Speech] = [:]
    /// The spoken type whose configuration the session has now, if any.
    nonisolated(unsafe) package private(set) static var spoken: String?
    /// Holders that stop when idle: the sound arm's engine with no voice
    /// submitted and not ended. Each answers whether it let its hold go.
    nonisolated(unsafe) private static var idlers: [ObjectIdentifier: () -> Bool] = [:]
    nonisolated(unsafe) private static var composing = false
    /// The calls' claims, and whether the system has activated their session.
    nonisolated(unsafe) private static var calls: Set<UInt64> = []
    nonisolated(unsafe) private(set) static var callActive = false
    /// Whether any call is ringing, active, or on hold (keeps `PageFacts.frozen`
    /// false from `reportNewIncomingCall` until the last call ends; LLP 1133.033 D12).
    nonisolated(unsafe) private(set) static var callAlive = false
    /// Kept through system deactivation so a media-services reset can restore it.
    nonisolated(unsafe) private static var callMode: AVAudioSession.Mode?
    /// The call owns the session until its last claim ends and the system deactivates it.
    static var inCall: Bool { !calls.isEmpty || callActive }
    package static let spokenTypes = ["transient", "transient-solo", "playback"]

    /// Activation alone grants no background execution: an owner must be
    /// running, under a category and mode eligible for background audio.
    nonisolated(unsafe) private static var active = false
    nonisolated(unsafe) private static var activated: Set<ObjectIdentifier> = []
    nonisolated(unsafe) private static var running: [ObjectIdentifier: () -> Bool] = [:]
    nonisolated(unsafe) private static var lastEligibility = false
    nonisolated(unsafe) private static var backgroundCheck: DispatchWorkItem?
    nonisolated(unsafe) private static var backgrounding = false
    /// Background execution sources (iOS/tvOS): a system-activated call; an activated
    /// background capture or playback speech claim; or an activated, running sound
    /// or audible AVPlayer owner. Canvas audio releases on the background edge.
    /// All require the audio background mode;
    /// non-call owners use the effective playback/playAndRecord category. Video
    /// owners report timeControlStatus == .playing, never waiting or merely unpaused.
    static func backgroundExecutionEligible() -> Bool {
        guard (Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String] ?? []).contains("audio") else { return false }
        if callActive || callAlive { return true }
        guard active, !inCall else { return false }
        let category = applied?.category
        guard category == .playback || category == .playAndRecord else { return false }
        return holders.contains { activated.contains($0) && running[$0]?() == true }
            || captures.values.contains { $0.background }
            || speeches.values.contains { $0.type == "playback" }
    }

    nonisolated(unsafe) private static var presentationDepth = 0
    nonisolated(unsafe) private static var eligibilityOwed = false

    /// A sound op can change eligibility before its tree is presented. Publish
    /// that change only after every enclosing presentation has finished.
    static func beginPresentation() { presentationDepth += 1 }
    static func endPresentation() {
        presentationDepth -= 1
        if presentationDepth == 0, eligibilityOwed {
            eligibilityOwed = false
            playbackChanged()
        }
    }

    /// Owners report pause, end and failure on main. The mixer's live count
    /// is atomic, with no main-thread callback; while hidden, sample it through
    /// sequences and until the final finite voice ends.
    package static func playbackChanged() {
        guard !backgrounding else { return }
        guard presentationDepth == 0 else { eligibilityOwed = true; return }
        if AppBackground.now {
            for holder in Array(holders) where running[holder]?() == false { _ = idlers[holder]?() }
        }
        let eligible = backgroundExecutionEligible()
        if eligible != lastEligibility {
            lastEligibility = eligible
            if AppBackground.now { PageFacts.changed() }
        }
        if AppBackground.now, eligible, !running.isEmpty, backgroundCheck == nil {
            let check = DispatchWorkItem {
                backgroundCheck = nil
                playbackChanged()
            }
            backgroundCheck = check
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05, execute: check)
        } else if !AppBackground.now || !eligible {
            backgroundCheck?.cancel()
            backgroundCheck = nil
        }
    }
    /// For tests: the next activation fails with this, as it can during a call.
    nonisolated(unsafe) static var nextHoldFailure: Error?
    private static var unclaimed: Bool { holders.isEmpty && captures.isEmpty && configuring == nil && speeches.isEmpty && !inCall }

    /// Prepare for output that can start before anything holds the session (a
    /// GPU module's before its `exact:audio` request, a new media player's):
    /// the resting configuration. No activation, and no change to a held or
    /// claimed session. The driver's frozen clock opens no output; platform
    /// timing does.
    package static func prepareForOutput() {
        guard !ExactEnv.agentFreezes else { return }
        observe()
        guard unclaimed, spoken == nil else { return }
        try? apply(resting)
    }

    /// `holder` plays sound: the session takes the app's category and options and is
    /// active while anything wants it. A failure to activate throws, and the
    /// want stays for the interruption's end to activate.
    package static func hold(_ holder: ObjectIdentifier, running plays: @escaping () -> Bool = { true }) throws {
        defer { playbackChanged() }
        running[holder] = plays
        holders.insert(holder)
        observe()
        try reconcile()
    }

    /// `holder` no longer plays sound. With nothing left wanting it, a
    /// playback app goes back to `.ambient`, which mixes with other apps'
    /// audio, as Bluesky's player does on re-mute; `playback-mix` already
    /// mixes, so it stays. A muted player keeps
    /// running, so the session itself is given up (telling other apps they
    /// may resume) only once no player is left. A capture's category stays;
    /// a call keeps its category and activation.
    package static func release(_ holder: ObjectIdentifier) {
        defer { playbackChanged() }
        running[holder] = nil
        activated.remove(holder)
        guard holders.remove(holder) != nil, holders.isEmpty, captures.isEmpty, !inCall else { return }
        // A boundary at which nothing may run: speech takes its configuration, or gives it up.
        if !speeches.isEmpty || spoken != nil { return composeSpeech() }
        guard configuration.category != .ambient else { return }
        try? apply(resting)
        giveUpIfIdle()
    }

    /// `holder` stops itself when the owner asks and it has nothing to play
    /// (the sound arm's engine): `stop` answers whether it let its hold go.
    package static func stopsWhenIdle(_ holder: ObjectIdentifier, _ stop: @escaping () -> Bool) { idlers[holder] = stop }
    package static func forgetIdle(_ holder: ObjectIdentifier) { idlers[holder] = nil }

    /// A media player exists, muted or not. It is made before it plays.
    package static func playerCame(_ player: ObjectIdentifier) {
        players.insert(player)
        prepareForOutput()
    }
    /// A media player is gone; with no player and no holder left, a
    /// playback app's session is given up unless a claim keeps it.
    package static func playerWent(_ player: ObjectIdentifier) {
        guard players.remove(player) != nil else { return }
        if !speeches.isEmpty || spoken != nil { return composeSpeech() }
        giveUpIfIdle()
    }

    /// A queue's speech claim (LLP 1133.012 D4) of `type`, one of
    /// `spokenTypes`. 0 when the session would not activate (a call).
    package static func claimSpeech(type: String, events: @escaping (UInt32) -> Void) -> UInt64 {
        defer { playbackChanged() }
        observe()
        nextCapture += 1
        let id = nextCapture
        speeches[id] = Speech(type: type, events: events)
        do { try composeSpeechThrowing() } catch {
            speeches[id] = nil
            composeSpeech()
            return 0
        }
        return id
    }

    /// A speech claim ends: with none left and nothing else running, the
    /// session is given up and other apps' audio returns.
    package static func releaseSpeech(_ id: UInt64) {
        defer { playbackChanged() }
        guard speeches.removeValue(forKey: id) != nil else { return }
        composeSpeech()
    }

    /// Whether `id` is a speech claim (the claim and release hatches take both kinds).
    package static func isSpeech(_ id: UInt64) -> Bool { speeches[id] != nil }

    /// The strongest spoken type held, if any.
    private static var strongestSpeech: String? {
        speeches.values.compactMap { spokenTypes.firstIndex(of: $0.type) }.max().map { spokenTypes[$0] }
    }

    /// What the session takes for a spoken type (D4's table).
    static func speechConfiguration(_ type: String) -> (AVAudioSession.Mode, AVAudioSession.CategoryOptions) {
        switch type {
        case "transient": (.voicePrompt, [.duckOthers, .interruptSpokenAudioAndMixWithOthers])
        case "playback": (.spokenAudio, [])
        default: (.default, [])
        }
    }

    /// Whether I/O other than speech runs: a capture, a live player, or a
    /// holder that would not stop. Idle holders are asked to stop first.
    private static var othersRun: Bool {
        if !captures.isEmpty || !players.isEmpty { return true }
        for (holder, stop) in idlers where holders.contains(holder) { _ = stop() }
        return !holders.isEmpty
    }

    private static func composeSpeech() {
        do { try composeSpeechThrowing() } catch {}
    }

    /// The speech configuration, at a boundary: applied, kept, or given up,
    /// only while nothing else runs.
    private static func composeSpeechThrowing() throws {
        guard !composing, !inCall else { return }
        composing = true
        defer { composing = false }
        // A capture's configuration holds for its whole length; speech plays under it.
        guard captures.isEmpty else { return }
        let want = strongestSpeech
        if want == spoken {
            if want != nil { try activate() }
            return
        }
        if othersRun {
            // Speech plays in the session as it stands; the next boundary applies it.
            if want != nil { try activate() }
            return
        }
        if let want {
            if let failure = nextHoldFailure { nextHoldFailure = nil; throw failure }
            let (mode, options) = speechConfiguration(want)
            try apply(.init(category: .playback, mode: mode, options: options))
            try activate()
            spoken = want
        } else {
            spoken = nil
            try? apply(resting)
            deactivate()
        }
    }

    private static func change(_ work: () throws -> Void) throws {
        try queue.sync(execute: work)
    }

    private static func activate() throws {
        if let failure = nextHoldFailure { nextHoldFailure = nil; throw failure }
        if !active || activatedConfiguration != applied {
            active = false
            try change { try session.setActive(true, options: []) }
            active = true
            activatedConfiguration = applied
        }
        activated = holders
    }

    private static func deactivate() {
        // Even a failed deactivation can leave the session inactive (isBusy):
        // https://developer.apple.com/documentation/avfaudio/avaudiosession/setactive(_:options:)
        active = false
        activated.removeAll()
        try? change { try session.setActive(false, options: .notifyOthersOnDeactivation) }
    }

    /// A capture claims the session (LLP 1133.009 D7): `.playAndRecord`
    /// from the first claim, activated. 0 when the session would not
    /// activate (a call), and then nothing is held. A `deferred` claim
    /// returns before the session changes (file doc): it hears 5 once the
    /// session is active, or 6 and `failure` when it would not activate.
    package static func claimCapture(mode: AVAudioSession.Mode, options: AVAudioSession.CategoryOptions, background: Bool,
                                     deferred: Bool = false,
                                     failure: @escaping (Error) -> Void = { _ in },
                                     events: @escaping (UInt32) -> Void) -> UInt64 {
        defer { playbackChanged() }
        observe()
        let claim = Capture(mode: mode, options: options, background: background, events: events)
        let id = nextCapture + 1
        var startedDeferred = false
        if captures.isEmpty {
            if !inCall {
                let want = Configuration(category: .playAndRecord, mode: mode, options: options)
                if deferred {
                    if let held = nextHoldFailure {
                        nextHoldFailure = nil
                        failure(held)
                        restoreAfterCaptures()
                        return 0
                    }
                    let token = DeferredActivation()
                    pendingActivation = token
                    let checkCategory = applied == nil
                    let needsApply = applied != want
                    let needsActivate = !active || activatedConfiguration != want
                    spoken = nil
                    applied = want
                    active = true
                    activatedConfiguration = want
                    activated = holders
                    configuring = claim
                    nextCapture = id
                    captures[id] = claim
                    startedDeferred = true
                    queue.async {
                        var caught: Error?
                        do {
                            if needsApply {
                                let matches = checkCategory && session.category == want.category && session.mode == want.mode
                                    && (session.category == .ambient ? session.categoryOptions.subtracting(.mixWithOthers) : session.categoryOptions) == want.options
                                if !matches {
                                    try session.setCategory(want.category, mode: want.mode, options: want.options)
                                }
                            }
                            if needsActivate {
                                try session.setActive(true, options: [])
                            }
                        } catch {
                            caught = error
                        }
                        DispatchQueue.main.async {
                            if pendingActivation === token { pendingActivation = nil }
                            if let caught {
                                token.failed = true
                                active = false
                                applied = nil
                                activatedConfiguration = nil
                                failure(caught)
                                if captures[id] != nil { events(6) }
                            } else if captures[id] != nil {
                                events(5)
                            }
                        }
                    }
                } else {
                    do {
                        if let failure = nextHoldFailure { nextHoldFailure = nil; throw failure }
                        // The session is the capture's now: speech after it applies its own configuration again.
                        spoken = nil
                        try apply(want)
                        try activate()
                    } catch {
                        failure(error)
                        restoreAfterCaptures()
                        return 0
                    }
                    configuring = claim
                }
            } else {
                configuring = claim
            }
        }
        if !startedDeferred {
            nextCapture = id
            captures[id] = claim
            if deferred {
                // After every change queued so far, so a claim joining one still activating hears the outcome once settled.
                let token = pendingActivation
                queue.async {
                    DispatchQueue.main.async {
                        guard captures[id] != nil else { return }
                        events(token?.failed == true ? 6 : 5)
                    }
                }
            }
        }
        return id
    }

    /// A capture's claim ends; with none left the session goes back to what
    /// the app's sound wants.
    package static func releaseCapture(_ id: UInt64) {
        defer { playbackChanged() }
        guard captures.removeValue(forKey: id) != nil, captures.isEmpty else { return }
        configuring = nil
        pendingActivation = nil
        restoreAfterCaptures()
    }

    /// The configuration the app's own sound wants, or the session given up.
    private static func restoreAfterCaptures() {
        guard !inCall else { return }
        if !speeches.isEmpty, holders.isEmpty { return composeSpeech() }
        if holders.isEmpty {
            try? apply(resting)
            if players.isEmpty { deactivate() }
        } else {
            try? apply(configuration)
            try? activate()
        }
    }

    /// A call's claim (file doc): the call's category and mode, set now and
    /// not activated. Every claim made meanwhile hears the session's events.
    package static func claimCall(video: Bool, events: @escaping (UInt32) -> Void) -> UInt64 {
        defer { playbackChanged() }
        observe()
        if calls.isEmpty {
            callMode = video ? .videoChat : .voiceChat
            spoken = nil
            configureCall()
        }
        nextCapture += 1
        calls.insert(nextCapture)
        callEvents[nextCapture] = events
        return nextCapture
    }
    nonisolated(unsafe) private static var callEvents: [UInt64: (UInt32) -> Void] = [:]

    private static func configureCall() {
        guard let callMode else { return }
        try? apply(.init(category: .playAndRecord, mode: callMode, options: [.allowBluetoothHFP]))
    }

    /// Whether `id` is a call's claim.
    package static func isCall(_ id: UInt64) -> Bool { calls.contains(id) }

    /// A call's claim ends. With none left, the app's own configuration
    /// comes back now only if the session is already inactive; else at
    /// `callActivated(false)`.
    package static func releaseCall(_ id: UInt64) {
        defer { playbackChanged() }
        guard calls.remove(id) != nil else { return }
        callEvents[id] = nil
        if calls.isEmpty && !callActive { restoreAfterCall() }
    }

    /// The host calls carrier reports whether any call is alive (ringing,
    /// dialing, connecting, connected, or held) so `PageFacts.frozen` stays
    /// false throughout the call lifecycle (LLP 1133.033 D12).
    package static func setCallAlive(_ alive: Bool) {
        guard callAlive != alive else { return }
        callAlive = alive
        playbackChanged()
    }

    /// The system activated (`provider(_:didActivate:)`) or deactivated the
    /// calls' session: every claim hears it, as an interruption's end (2) or
    /// beginning (1) would tell it.
    package static func callActivated(_ active: Bool) {
        defer { playbackChanged() }
        callActive = active
        self.active = false
        tell(active ? 2 : 1)
        for e in Array(callEvents.values) { e(active ? 2 : 1) }
        if !active && calls.isEmpty { restoreAfterCall() }
    }

    /// The app's category and options back, without activating: activation waits for
    /// the app's next sound or an interruption's end (D10).
    private static func restoreAfterCall() {
        callMode = nil
        spoken = nil
        if !captures.isEmpty, let claim = configuring {
            try? apply(.init(category: .playAndRecord, mode: claim.mode, options: claim.options))
        } else if let type = strongestSpeech, holders.isEmpty, players.isEmpty {
            let (mode, options) = speechConfiguration(type)
            do {
                try apply(.init(category: .playback, mode: mode, options: options))
                spoken = type
            } catch {}
        } else {
            try? apply(holders.isEmpty ? resting : configuration)
        }
    }

    /// For tests: nothing held, no player, no capture, the category back to ambient.
    static func reset() {
        active = false
        activated.removeAll()
        running.removeAll()
        backgroundCheck?.cancel()
        backgroundCheck = nil
        defer { playbackChanged() }
        holders.removeAll()
        players.removeAll()
        captures.removeAll()
        calls.removeAll()
        callEvents.removeAll()
        callActive = false
        callAlive = false
        callMode = nil
        configuring = nil
        speeches.removeAll()
        spoken = nil
        pendingActivation = nil
        idlers.removeAll()
        listeners.removeAll()
        nextHoldFailure = nil
        try? change { try session.setCategory(.ambient, mode: .default, options: []) }
        applied = nil
        activatedConfiguration = nil
    }

    private static func reconcile() throws {
        guard !holders.isEmpty || !captures.isEmpty, !inCall else { return }
        if let failure = nextHoldFailure { nextHoldFailure = nil; throw failure }
        // A sound started during speech plays in the configuration in force (LLP 1133.012 D4).
        if captures.isEmpty, spoken == nil { try apply(configuration) }
        try activate()
    }

    private static func apply(_ configuration: Configuration) throws {
        guard applied != configuration else { return }
        if applied == nil {
            // Ambient mixes inherently; its implicit mix bit is not an app option.
            let category = session.category
            let options = category == .ambient ? session.categoryOptions.subtracting(.mixWithOthers) : session.categoryOptions
            if category == configuration.category, options == configuration.options, session.mode == configuration.mode {
                applied = configuration
                return
            }
        }
        // A failed setter leaves no configuration we can safely reuse.
        applied = nil
        try change { try session.setCategory(configuration.category, mode: configuration.mode, options: configuration.options) }
        applied = configuration
    }

    private static func giveUpIfIdle() {
        guard holders.isEmpty, players.isEmpty, captures.isEmpty, speeches.isEmpty,
              !inCall, configuration.category != .ambient else { return }
        deactivate()
    }

    private static func tell(_ event: UInt32) {
        for claim in Array(captures.values) { claim.events(event) }
        for claim in Array(speeches.values) { claim.events(event) }
    }

    /// What a holder of sound hears of the session (D7): the owner observes
    /// once for the process and tells each, before the claims.
    package enum Heard {
        /// Canvas output stops before the background page commit reads eligibility.
        case background
        /// An interruption began, or ended with or without the system's recommendation to resume.
        case interruption(began: Bool, resume: Bool)
        /// The app became active, and whether another app's primary audio plays.
        case appActive(othersPlaying: Bool)
        /// The media services were reset.
        case reset
    }
    nonisolated(unsafe) private static var listeners: [ObjectIdentifier: (Heard) -> Void] = [:]

    /// `holder` hears the session's events, through `hear`, from now on.
    package static func listen(_ holder: ObjectIdentifier, _ hear: @escaping (Heard) -> Void) {
        observe()
        listeners[holder] = hear
    }

    private static func heard(_ event: Heard) { for hear in Array(listeners.values) { hear(event) } }

    static func enteredBackground() {
        backgrounding = true
        heard(.background)
        backgrounding = false
        playbackChanged()
    }

    /// An interruption began (the session was deactivated by the system).
    static func interrupted() {
        active = false
        defer { playbackChanged() }
        heard(.interruption(began: true, resume: false))
        tell(1)
    }

    /// An interruption ended. The session is taken back only with
    /// `shouldResume`: without it the person started other audio, and the
    /// next want activates the session instead; a capture's tracks hear the
    /// end either way, and its recorders stay paused for the app (D8).
    private static func resumable(_ resume: Bool) {
        defer { playbackChanged() }
        if resume { try? reconcile() }
        heard(.interruption(began: false, resume: resume))
        tell(2)
    }

    /// The process's observers, on the main queue. From iOS 27 an
    /// interruption is the session's life cycle: `didBecomeInactive` from
    /// the system and the `resumptionRecommendation` that follows, which
    /// replace the interruption notification
    /// ([AVAudioSession](https://developer.apple.com/documentation/avfaudio/avaudiosession)).
    /// A media-services reset restores the owning call, capture or speech
    /// configuration, or the resting one for a live player, without activating (D7).
    private static func observe() {
        guard observers.isEmpty else { return }
        func add(_ name: Notification.Name, _ body: @escaping @Sendable (Notification) -> Void) {
            observers.append(notifications.addObserver(forName: name, object: nil, queue: .main, using: body))
        }
        if #available(iOS 27, tvOS 27, *) {
            add(AVAudioSession.didBecomeInactiveNotification) { note in
                // The app's own deactivation is not an interruption.
                let context = note.userInfo?[AVAudioSession.deactivationContextKey] as? AVAudioSession.DeactivationContext
                if context?.source == .system { interrupted() }
            }
            add(AVAudioSession.resumptionRecommendationNotification) { note in
                let context = note.userInfo?[AVAudioSession.resumptionContextKey] as? AVAudioSession.ResumptionContext
                resumable(context?.recommendation == .shouldResume)
            }
        } else {
            add(AVAudioSession.interruptionNotification) { note in
                guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                      let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
                if type == .began { return interrupted() }
                resumable(AVAudioSession.InterruptionOptions(rawValue: note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0).contains(.shouldResume))
            }
        }
        for name in [UIApplication.didEnterBackgroundNotification, UIApplication.willEnterForegroundNotification] {
            add(name) { _ in
                AppBackground.heard(name)
                playbackChanged()
            }
        }
        add(UIApplication.didBecomeActiveNotification) { _ in
            heard(.appActive(othersPlaying: session.secondaryAudioShouldBeSilencedHint))
        }
        add(AVAudioSession.mediaServicesWereResetNotification) { _ in
            active = false
            applied = nil
            activatedConfiguration = nil
            defer { playbackChanged() }
            if speeches.isEmpty, holders.isEmpty { spoken = nil }
            if inCall { configureCall() }
            else if let claim = configuring { try? apply(.init(category: .playAndRecord, mode: claim.mode, options: claim.options)) }
            else if let type = spoken {
                let (mode, options) = speechConfiguration(type)
                try? apply(.init(category: .playback, mode: mode, options: options))
            }
            heard(.reset)
            tell(3)
            if !players.isEmpty, !ExactEnv.agentFreezes, unclaimed { spoken = nil; prepareForOutput() }
        }
        add(AVAudioSession.routeChangeNotification) { _ in tell(4) }
    }
}
#endif
