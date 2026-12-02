// Host-owned CallKit + PushKit carrier on iOS (LLP 1133.033 D9, D10, D12, D15).
// Owns the process's single CXProvider, CXCallController, and (under
// `device.calls-push`) `.voIP` PKPushRegistry from `didFinishLaunching`,
// reports VoIP pushes synchronously inside PushKit's delegate, hydrates cold
// calls into the runner when `@exact/calls` attaches, and exposes a sticky
// synchronous Tier-3 AVAudioSession activation hook for app-own transports
// (e.g. RTCAudioSession with useManualAudio = true).
#if os(iOS)
import AVFoundation
import CallKit
import ExactAudioHost
import ExactKit
import Foundation
import OSLog
import PushKit
import UIKit

/// Provider + controller seam so unit tests exercise every PushKit, CallKit,
/// hydration, and audio-hook path deterministically without system CallKit UI.
protocol CallProviderBackend: AnyObject {
    var configuration: CXProviderConfiguration { get set }
    func reportNewIncomingCall(with uuid: UUID, update: CXCallUpdate, completion: @escaping (Error?) -> Void)
    func reportCall(with uuid: UUID, updated update: CXCallUpdate)
    func reportCall(with uuid: UUID, endedAt dateEnded: Date?, reason endedReason: CXCallEndedReason)
    func reportOutgoingCall(with uuid: UUID, startedConnectingAt dateStartedConnecting: Date?)
    func reportOutgoingCall(with uuid: UUID, connectedAt dateConnected: Date?)
    func request(_ transaction: CXTransaction, completion: @escaping (Error?) -> Void)
    func invalidate()
}

private final class SystemCallBackend: CallProviderBackend {
    let provider: CXProvider
    let controller = CXCallController()
    init(configuration: CXProviderConfiguration, delegate: CXProviderDelegate) {
        provider = CXProvider(configuration: configuration)
        provider.setDelegate(delegate, queue: .main)
    }
    var configuration: CXProviderConfiguration {
        get { provider.configuration }
        set { provider.configuration = newValue }
    }
    func reportNewIncomingCall(with uuid: UUID, update: CXCallUpdate, completion: @escaping (Error?) -> Void) {
        provider.reportNewIncomingCall(with: uuid, update: update, completion: completion)
    }
    func reportCall(with uuid: UUID, updated update: CXCallUpdate) {
        provider.reportCall(with: uuid, updated: update)
    }
    func reportCall(with uuid: UUID, endedAt dateEnded: Date?, reason endedReason: CXCallEndedReason) {
        provider.reportCall(with: uuid, endedAt: dateEnded, reason: endedReason)
    }
    func reportOutgoingCall(with uuid: UUID, startedConnectingAt dateStartedConnecting: Date?) {
        provider.reportOutgoingCall(with: uuid, startedConnectingAt: dateStartedConnecting)
    }
    func reportOutgoingCall(with uuid: UUID, connectedAt dateConnected: Date?) {
        provider.reportOutgoingCall(with: uuid, connectedAt: dateConnected)
    }
    func request(_ transaction: CXTransaction, completion: @escaping (Error?) -> Void) {
        controller.request(transaction, completion: completion)
    }
    func invalidate() { provider.invalidate() }
}

/// A call reported synchronously by the host before `@exact/calls` attached.
struct HostReportedCall {
    let id: String
    let uuid: UUID
    var entry: [String: Any]
    let data: String
    let wakeId: String
    var hydrated = false
    var synced = false
    var expiryTimer: DispatchWorkItem?
}

/// Host-owned singleton carrier for CallKit, PushKit, and Tier-3 call audio.
/// Main thread only (CallKit and PushKit delegates are pinned to `.main`).
final class CallsCarrier: NSObject, CXProviderDelegate, PKPushRegistryDelegate {
    nonisolated(unsafe) static let shared = CallsCarrier()

    /// Fixed RFC 4122 namespace UUID for deterministic call-id → CallKit UUIDv5 mapping.
    private static let uuidNamespace: [UInt8] = [
        0x6f, 0x7d, 0x8b, 0x5a, 0x2e, 0x4c, 0x4c, 0x3e,
        0x9a, 0x1b, 0x8d, 0x2f, 0x4e, 0x6a, 0x9c, 0x01,
    ]
    private static let logger = Logger(subsystem: "dev.exact", category: "calls")
    private static let defaultRingExpiryMs: Double = 60_000
    private static let minRingExpiryMs: Double = 5_000
    private static let maxRingExpiryMs: Double = 180_000

    private var installed = false
    private var bridgeObserver: NSObjectProtocol?
    private var boot: (() -> Void)?
    private var backend: (any CallProviderBackend)?
    private var pushRegistry: PKPushRegistry?
    /// Latest PushKit VoIP device token (lowercase hex); nil until issued or after invalidation.
    private(set) var voipToken: String?
    /// Attached `@exact/calls` module event sink (`op`, payload).
    private var moduleSink: ((String, [String: Any]) -> Void)?
    private var moduleToken: UInt64 = 0

    /// Call id → CallKit UUID, and last observed entry fields.
    private var uuids: [String: UUID] = [:]
    private var last: [String: [String: Any]] = [:]
    private var hostCalls: [String: HostReportedCall] = [:]
    /// Pending `callincoming` wakes waiting for `@exact/calls` to attach.
    private var pendingWakes: [(id: String, entry: [String: Any], data: String, wakeId: String)] = []
    /// Pending person/system choices (`answer`, `hangup`, `hold`, `mute`, `activated`, …) before attach.
    private var pendingChoices: [(id: String, choice: String)] = []
    /// Actions our own `CXTransaction`s requested, by UUID, so `perform` does not echo them back.
    private var asked: [UUID: Set<String>] = [:]

    /// Host AudioSession call claim id (0 when none) and current CallKit audio activation state.
    private var audioClaimId: UInt64 = 0
    private(set) var audioActive = false
    private var activeAudioSession: AVAudioSession?
    /// Sticky synchronous Tier-3 call-audio observers (e.g. WebRTC RTCAudioSession).
    private var audioObservers: [UInt64: (String, AVAudioSession?) -> Void] = [:]
    private var nextObserverId: UInt64 = 0
    /// Ringing background task preventing suspension between `reportNewIncomingCall` and `didActivate`.
    private var ringTask: UIBackgroundTaskIdentifier = .invalid
    private var nextWakeSeq: UInt64 = 0

    /// Optional Tier-3 hatches registered by app Swift once loaded.
    private var configurationHatch: ((CXProviderConfiguration) -> Void)?
    private var updateHatch: ((CXCallUpdate, [String: Any]) -> Void)?
    /// Test hook overriding `Bundle.main.infoDictionary` reads.
    var infoOverride: [String: Any]?

    /// Deterministic RFC 4122 UUIDv5 for `id` so host VoIP reports and runner
    /// follow-up snapshots always address the same CallKit call.
    static func uuid(for id: String) -> UUID {
        var input = uuidNamespace
        input.append(contentsOf: id.utf8)
        var bytes = sha1(input)
        bytes[6] = (bytes[6] & 0x0f) | 0x50 // version 5
        bytes[8] = (bytes[8] & 0x3f) | 0x80 // RFC 4122 variant
        return UUID(uuid: (
            bytes[0], bytes[1], bytes[2], bytes[3],
            bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11],
            bytes[12], bytes[13], bytes[14], bytes[15]
        ))
    }

    func install(boot: (() -> Void)? = nil) {
        if let boot { self.boot = boot }
        ensureBridge()
        guard !installed else { return }
        installed = true
        guard !ExactEnv.agentMode else { return }
        let callsGranted = infoBool("ExactCalls") || infoBool("ExactCallsPush")
        if callsGranted { ensureBackend() }
        if infoBool("ExactCallsPush"), pushRegistry == nil {
            let registry = PKPushRegistry(queue: .main)
            registry.delegate = self
            registry.desiredPushTypes = [.voIP]
            pushRegistry = registry
            log("calls: PushKit .voIP registry started at launch")
        }
    }

    /// Test helper: attach a mock backend and clear carrier state cleanly.
    func installForTest(backend: any CallProviderBackend, info: [String: Any] = ["ExactCalls": true, "ExactCallsPush": true], boot: (() -> Void)? = nil) {
        resetForTest()
        self.infoOverride = info
        self.boot = boot
        self.backend = backend
        self.installed = true
        ensureBridge()
    }

    func resetForTest() {
        for call in hostCalls.values { call.expiryTimer?.cancel() }
        hostCalls.removeAll()
        uuids.removeAll()
        last.removeAll()
        pendingWakes.removeAll()
        pendingChoices.removeAll()
        asked.removeAll()
        audioObservers.removeAll()
        voipToken = nil
        moduleSink = nil
        configurationHatch = nil
        updateHatch = nil
        infoOverride = nil
        boot = nil
        endRingTask()
        releaseAudioClaim()
        audioActive = false
        activeAudioSession = nil
        AudioSession.setCallAlive(false)
        backend?.invalidate()
        backend = nil
        pushRegistry?.delegate = nil
        pushRegistry = nil
        installed = false
    }

    private func ensureBridge() {
        guard bridgeObserver == nil else { return }
        bridgeObserver = NotificationCenter.default.addObserver(
            forName: Notification.Name("exact.calls"), object: nil, queue: nil
        ) { [weak self] note in
            guard let self, let box = note.object as? NSMutableDictionary,
                  let op = box["op"] as? String else { return }
            box["reply"] = self.handleBridge(op, box)
        }
    }

    private func ensureBackend() {
        guard backend == nil else { return }
        backend = SystemCallBackend(configuration: makeConfiguration(), delegate: self)
        log("calls: CallKit provider created by host")
    }

    private func infoDict() -> [String: Any] {
        infoOverride ?? Bundle.main.infoDictionary ?? [:]
    }

    private func infoBool(_ key: String) -> Bool {
        (infoDict()[key] as? Bool) == true
    }

    func makeConfiguration() -> CXProviderConfiguration {
        let c = CXProviderConfiguration()
        c.supportsVideo = true
        c.includesCallsInRecents = true
        c.maximumCallGroups = 2
        c.maximumCallsPerCallGroup = 1
        c.supportedHandleTypes = [.generic, .phoneNumber, .emailAddress]
        if let raw = infoDict()["ExactCallsConfiguration"] as? [String: Any] {
            if let v = raw["supportsVideo"] as? Bool { c.supportsVideo = v }
            if let v = raw["includesCallsInRecents"] as? Bool { c.includesCallsInRecents = v }
            if let v = raw["maximumCallGroups"] as? Int, v >= 1 { c.maximumCallGroups = v }
            if let v = raw["maximumCallsPerCallGroup"] as? Int, v >= 1 { c.maximumCallsPerCallGroup = v }
            if let list = raw["supportedHandleTypes"] as? [String], !list.isEmpty {
                var types = Set<CXHandle.HandleType>()
                for name in list {
                    switch name {
                    case "phoneNumber": types.insert(.phoneNumber)
                    case "emailAddress": types.insert(.emailAddress)
                    default: types.insert(.generic)
                    }
                }
                c.supportedHandleTypes = types
            }
            if let sound = raw["ringtoneSound"] as? String, !sound.isEmpty { c.ringtoneSound = sound }
            if let icon = raw["iconTemplateImage"] as? String, !icon.isEmpty,
               let image = UIImage(named: icon), let png = image.pngData() {
                c.iconTemplateImageData = png
            }
        }
        configurationHatch?(c)
        return c
    }

    // MARK: Bridge from ExactPackage / @exact/calls / app-own Swift modules

    private func handleBridge(_ op: String, _ box: NSMutableDictionary) -> Any? {
        switch op {
        case "attach":
            guard let sink = box["sink"] as? (String, [String: Any]) -> Void else { return nil }
            if !ExactEnv.agentMode { ensureBackend() }
            moduleToken &+= 1
            let token = moduleToken
            moduleSink = sink
            flushToAttachedModule()
            return token
        case "detach":
            if let token = box["token"] as? UInt64, token == moduleToken { moduleSink = nil }
            return nil
        case "follow":
            guard let entries = box["entries"] as? [[String: Any]] else { return nil }
            if !ExactEnv.agentMode { ensureBackend() }
            follow(entries)
            return nil
        case "pushToken":
            return voipToken as Any
        case "pushGranted":
            return infoBool("ExactCallsPush")
        case "setConfigurationHatch":
            configurationHatch = box["hatch"] as? (CXProviderConfiguration) -> Void
            backend?.configuration = makeConfiguration()
            return nil
        case "setUpdateHatch":
            updateHatch = box["hatch"] as? (CXCallUpdate, [String: Any]) -> Void
            return nil
        case "observeAudio":
            guard let handler = box["handler"] as? (String, AVAudioSession?) -> Void else { return nil }
            return observeAudio(handler)
        default:
            return nil
        }
    }

    /// Register a sticky synchronous Tier-3 call-audio observer. Immediately
    /// replays `("activated", session)` if CallKit audio is already active.
    func observeAudio(_ handler: @escaping (String, AVAudioSession?) -> Void) -> () -> Void {
        nextObserverId &+= 1
        let id = nextObserverId
        audioObservers[id] = handler
        if audioActive {
            handler("activated", activeAudioSession ?? AVAudioSession.sharedInstance())
        }
        return { [weak self] in
            self?.audioObservers[id] = nil
        }
    }

    private func flushToAttachedModule() {
        guard let sink = moduleSink else { return }
        if hasNonEndedCall() { sink("holdReplacement", ["held": true]) }
        // 1. Hydrate host-reported calls first so runner's list contains them
        //    before `callincoming` or any lock-screen choices replay.
        for id in hostCalls.keys.sorted() {
            guard var hc = hostCalls[id], !hc.hydrated else { continue }
            hc.hydrated = true
            hostCalls[id] = hc
            sink("hydrate", ["entry": hc.entry])
        }
        // 2. Deliver queued `callincoming` wakes.
        let wakes = pendingWakes
        pendingWakes.removeAll()
        for w in wakes {
            sink("wake", ["call": w.entry, "data": w.data, "wakeId": w.wakeId])
        }
        // 3. Replay any person/system choices that fired before attach.
        let choices = pendingChoices
        pendingChoices.removeAll()
        for c in choices {
            sink("choice", ["id": c.id, "choice": c.choice])
        }
        // 4. Reconcile audio activation if `didActivate` fired before attach.
        if audioActive {
            for (id, e) in last where (e["state"] as? String) != "ended" {
                sink("choice", ["id": id, "choice": "activated"])
            }
        }
    }

    // MARK: PKPushRegistryDelegate

    func pushRegistry(_ registry: PKPushRegistry, didUpdate pushCredentials: PKPushCredentials, for type: PKPushType) {
        guard type == .voIP else { return }
        let hex = pushCredentials.token.map { String(format: "%02x", $0) }.joined()
        updateVoIPToken(hex)
    }

    func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) {
        guard type == .voIP else { return }
        updateVoIPToken(nil)
    }

    func updateVoIPToken(_ token: String?) {
        voipToken = token
        log(token == nil ? "calls: VoIP push token invalidated" : "calls: VoIP push token updated")
        NotificationCenter.default.post(name: Notification.Name("exact.calls.pushToken"), object: nil)
    }

    @available(iOS 26.4, *)
    func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingVoIPPushWith payload: PKPushPayload, metadata: PKVoIPPushMetadata, completion: @escaping () -> Void) {
        receiveVoIPPush(payload: payload.dictionaryPayload, mustReport: metadata.mustReport, completion: completion)
    }

    func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingPushWith payload: PKPushPayload, for type: PKPushType, completion: @escaping () -> Void) {
        guard type == .voIP else { return completion() }
        receiveVoIPPush(payload: payload.dictionaryPayload, mustReport: true, completion: completion)
    }

    /// Parse `exact-call` payload, report synchronously to CallKit before
    /// returning, invoke PushKit's `completion` when CallKit answers, and
    /// hydrate/wake the session. Public to tests within `ExactCalls`.
    func receiveVoIPPush(payload: [AnyHashable: Any], mustReport: Bool, completion: @escaping () -> Void) {
        ensureBackend()
        guard let parsed = Self.parseVoIPPayload(payload) else {
            return handleUnusableVoIPPush(reason: "malformed exact-call payload", mustReport: mustReport, completion: completion)
        }
        if let existing = last[parsed.id], (existing["state"] as? String) != "ended" {
            return handleUnusableVoIPPush(reason: "duplicate live call id \(parsed.id)", mustReport: mustReport, completion: completion)
        }
        let id = parsed.id
        let uuid = Self.uuid(for: id)
        let startedAt = Int64((Date().timeIntervalSince1970 * 1000).rounded())
        let entry: [String: Any] = [
            "id": id,
            "handle": parsed.handle,
            "handleType": parsed.handleType,
            "displayName": parsed.displayName,
            "direction": "incoming",
            "video": parsed.video,
            "state": "ringing",
            "muted": false,
            "audio": false,
            "endedReason": NSNull(),
            "startedAt": startedAt,
            "connectedAt": NSNull(),
        ]
        nextWakeSeq &+= 1
        let wakeId = "call-\(nextWakeSeq)-\(id)"
        let expiryTimer = DispatchWorkItem { [weak self] in
            self?.ringExpired(id: id)
        }
        var hc = HostReportedCall(id: id, uuid: uuid, entry: entry, data: parsed.data, wakeId: wakeId)
        hc.expiryTimer = expiryTimer
        hostCalls[id] = hc
        uuids[id] = uuid
        last[id] = entry
        AudioSession.setCallAlive(true)
        beginRingTaskIfNeeded()
        DispatchQueue.main.asyncAfter(deadline: .now() + parsed.expiryMs / 1000, execute: expiryTimer)

        guard let backend else {
            cleanupFailedHostCall(id: id)
            return completion()
        }
        backend.reportNewIncomingCall(with: uuid, update: makeUpdate(entry)) { [weak self] error in
            // Always invoke PushKit's completion immediately once CallKit answers.
            completion()
            DispatchQueue.main.async {
                guard let self else { return }
                if let error {
                    self.log("calls: VoIP reportNewIncomingCall failed for \(id): \(error.localizedDescription)")
                    self.cleanupFailedHostCall(id: id)
                    return
                }
                self.pendingWakes.append((id: id, entry: entry, data: parsed.data, wakeId: wakeId))
                if self.moduleSink != nil {
                    self.flushToAttachedModule()
                } else {
                    self.log("calls: VoIP call \(id) reported; booting session for wake")
                    self.boot?()
                }
            }
        }
    }

    private func handleUnusableVoIPPush(reason: String, mustReport: Bool, completion: @escaping () -> Void) {
        log("calls: unusable VoIP push (\(reason)), mustReport=\(mustReport)")
        guard mustReport, let backend else { return completion() }
        let dummy = UUID()
        let placeholder = CXCallUpdate()
        placeholder.remoteHandle = CXHandle(type: .generic, value: "")
        backend.reportNewIncomingCall(with: dummy, update: placeholder) { _ in
            backend.reportCall(with: dummy, endedAt: Date(), reason: .failed)
            completion()
        }
    }

    private func cleanupFailedHostCall(id: String) {
        hostCalls[id]?.expiryTimer?.cancel()
        hostCalls[id] = nil
        uuids[id] = nil
        last[id] = nil
        pendingWakes.removeAll { $0.id == id }
        reconcileLifecycle()
    }

    private func ringExpired(id: String) {
        guard let hc = hostCalls[id], (last[id]?["state"] as? String) == "ringing" else { return }
        log("calls: ringing timeout expired for \(id); ending unanswered")
        backend?.reportCall(with: hc.uuid, endedAt: Date(), reason: .unanswered)
        hostCalls[id]?.expiryTimer = nil
        last[id]?["state"] = "ended"
        last[id]?["endedReason"] = "unanswered"
        emitChoice(id, "failed")
        reconcileLifecycle()
    }

    struct ParsedVoIPPayload {
        let id: String
        let handle: String
        let handleType: String
        let displayName: String
        let video: Bool
        let expiryMs: Double
        let data: String
    }

    static func parseVoIPPayload(_ payload: [AnyHashable: Any]) -> ParsedVoIPPayload? {
        let rawCall: [String: Any]?
        if let dict = payload["exact-call"] as? [String: Any] {
            rawCall = dict
        } else if let str = payload["exact-call"] as? String,
                  let data = str.data(using: .utf8),
                  let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            rawCall = dict
        } else {
            rawCall = nil
        }
        guard let call = rawCall,
              let id = call["id"] as? String, !id.isEmpty,
              let handle = call["handle"] as? String else { return nil }
        let rawType = call["handleType"] as? String
        let handleType = (rawType == "phoneNumber" || rawType == "emailAddress") ? rawType! : "generic"
        let displayName = call["displayName"] as? String ?? ""
        let video = call["video"] as? Bool ?? false
        let rawExpiry = (call["expiry"] as? NSNumber)?.doubleValue ?? defaultRingExpiryMs
        let expiryMs = min(max(rawExpiry, minRingExpiryMs), maxRingExpiryMs)
        let rawData: Any? = call["data"] ?? payload["data"]
        let dataStr: String
        if let s = rawData as? String {
            dataStr = s
        } else if let obj = rawData, !(obj is NSNull), JSONSerialization.isValidJSONObject(obj),
                  let bytes = try? JSONSerialization.data(withJSONObject: obj),
                  let text = String(data: bytes, encoding: .utf8) {
            dataStr = text
        } else if let n = rawData as? NSNumber {
            dataStr = n.stringValue
        } else {
            dataStr = ""
        }
        return ParsedVoIPPayload(id: id, handle: handle, handleType: handleType, displayName: displayName, video: video, expiryMs: expiryMs, data: dataStr)
    }

    // MARK: Following runner's call list (`exact:listed`)

    func follow(_ entries: [[String: Any]]) {
        var seen = Set<String>()
        for e in entries {
            guard let id = e["id"] as? String, let state = e["state"] as? String else { continue }
            seen.insert(id)
            if var hc = hostCalls[id] {
                hc.synced = true
                if state != "ringing" { hc.expiryTimer?.cancel(); hc.expiryTimer = nil }
                hostCalls[id] = hc
            }
            let was = last[id], before = was?["state"] as? String
            last[id] = e
            if was == nil || uuids[id] == nil {
                guard state != "ended" else { continue }
                let uuid = Self.uuid(for: id)
                uuids[id] = uuid
                if e["direction"] as? String == "incoming" {
                    AudioSession.setCallAlive(true)
                    backend?.reportNewIncomingCall(with: uuid, update: makeUpdate(e)) { [weak self] error in
                        guard let error else { return }
                        DispatchQueue.main.async {
                            self?.log("calls: \(id) not reported: \(error.localizedDescription)")
                            self?.emitChoice(id, "failed")
                        }
                    }
                } else {
                    AudioSession.setCallAlive(true)
                    let start = CXStartCallAction(call: uuid, handle: makeHandle(e))
                    start.isVideo = e["video"] as? Bool ?? false
                    start.contactIdentifier = e["displayName"] as? String
                    request(start, "start", id: id)
                }
                if state == "connected" { connected(id, e) }
                continue
            }
            guard let uuid = uuids[id] else { continue }
            if state != "ended", metadataChanged(was, e) {
                backend?.reportCall(with: uuid, updated: makeUpdate(e))
            }
            if state != before {
                switch (before, state) {
                case (_, "ended"): ended(id, uuid, e)
                case ("ringing", "connected"):
                    if !ours(uuid, "answer-person") { request(CXAnswerCallAction(call: uuid), "answer", id: id) }
                case (_, "connecting"): backend?.reportOutgoingCall(with: uuid, startedConnectingAt: Date())
                case ("held", "connected"):
                    if !ours(uuid, "unhold-person") { request(CXSetHeldCallAction(call: uuid, onHold: false), "held", id: id) }
                case (_, "held"):
                    if !ours(uuid, "hold-person") { request(CXSetHeldCallAction(call: uuid, onHold: true), "held", id: id) }
                case (_, "connected"): connected(id, e)
                default: break
                }
            }
            if let muted = e["muted"] as? Bool, muted != (was?["muted"] as? Bool ?? false), !ours(uuid, "mute-person") {
                request(CXSetMutedCallAction(call: uuid, muted: muted), "muted", id: id)
            }
            if audioActive, state != "ended", (e["audio"] as? Bool) != true {
                emitChoice(id, "activated")
            }
        }
        // Entries removed from runner's list have ended — EXCEPT cold host-reported
        // calls not yet echoed back by the runner's first post-hydration snapshot.
        for (id, uuid) in uuids where !seen.contains(id) {
            if let hc = hostCalls[id], !hc.synced { continue }
            if last[id]?["state"] as? String != "ended" { ended(id, uuid, ["endedReason": "remote"]) }
            hostCalls[id]?.expiryTimer?.cancel()
            hostCalls[id] = nil
            uuids[id] = nil
            last[id] = nil
            asked[uuid] = nil
        }
        reconcileLifecycle()
    }

    private func metadataChanged(_ old: [String: Any]?, _ new: [String: Any]) -> Bool {
        guard let old else { return false }
        return (old["handle"] as? String) != (new["handle"] as? String)
            || (old["handleType"] as? String) != (new["handleType"] as? String)
            || (old["displayName"] as? String) != (new["displayName"] as? String)
            || (old["video"] as? Bool) != (new["video"] as? Bool)
    }

    private func hasNonEndedCall() -> Bool {
        last.values.contains { ($0["state"] as? String) != "ended" }
    }

    private func hasRingingCall() -> Bool {
        last.values.contains { ($0["state"] as? String) == "ringing" }
    }

    private func reconcileLifecycle() {
        let alive = hasNonEndedCall()
        AudioSession.setCallAlive(alive)
        moduleSink?("holdReplacement", ["held": alive])
        if !hasRingingCall() { endRingTask() }
        if !alive && !audioActive { releaseAudioClaim() }
    }

    private func id(of uuid: UUID) -> String? { uuids.first { $0.value == uuid }?.key }
    private func expect(_ uuid: UUID, _ action: String) { asked[uuid, default: []].insert(action) }
    private func ours(_ uuid: UUID, _ action: String) -> Bool { asked[uuid]?.remove(action) != nil }

    private func request(_ action: CXCallAction, _ word: String, id: String) {
        expect(action.callUUID, word)
        backend?.request(CXTransaction(action: action)) { [weak self] error in
            guard let error, let self else { return }
            DispatchQueue.main.async {
                _ = self.ours(action.callUUID, word)
                self.log("calls: \(id) \(word) refused by CallKit: \(error.localizedDescription)")
                self.emitChoice(id, "failed")
            }
        }
    }

    private func makeHandle(_ e: [String: Any]) -> CXHandle {
        let type: CXHandle.HandleType = switch e["handleType"] as? String {
        case "phoneNumber": .phoneNumber
        case "emailAddress": .emailAddress
        default: .generic
        }
        return CXHandle(type: type, value: e["handle"] as? String ?? "")
    }

    private func makeUpdate(_ e: [String: Any]) -> CXCallUpdate {
        let u = CXCallUpdate()
        updateHatch?(u, e)
        u.remoteHandle = makeHandle(e)
        u.localizedCallerName = e["displayName"] as? String
        u.hasVideo = e["video"] as? Bool ?? false
        return u
    }

    private func connected(_ id: String, _ e: [String: Any]) {
        guard let uuid = uuids[id], e["direction"] as? String != "incoming", asked[uuid]?.contains("start") != true else { return }
        backend?.reportOutgoingCall(with: uuid, connectedAt: Date())
    }

    private func ended(_ id: String, _ uuid: UUID, _ e: [String: Any]) {
        hostCalls[id]?.expiryTimer?.cancel()
        hostCalls[id]?.expiryTimer = nil
        if ours(uuid, "end-person") { return }
        let reason = e["endedReason"] as? String ?? "local"
        switch reason {
        case "local", "declined": request(CXEndCallAction(call: uuid), "end", id: id)
        default:
            let r: CXCallEndedReason = switch reason {
            case "remote": .remoteEnded
            case "unanswered": .unanswered
            case "answeredElsewhere": .answeredElsewhere
            case "declinedElsewhere": .declinedElsewhere
            default: .failed
            }
            backend?.reportCall(with: uuid, endedAt: Date(), reason: r)
        }
    }

    private func claimAudio(video: Bool) {
        guard audioClaimId == 0 else { return }
        audioClaimId = AudioSession.claimCall(video: video) { _ in }
    }

    private func releaseAudioClaim() {
        guard audioClaimId != 0 else { return }
        let id = audioClaimId
        audioClaimId = 0
        AudioSession.releaseCall(id)
    }

    private func beginRingTaskIfNeeded() {
        guard ringTask == .invalid else { return }
        ringTask = UIApplication.shared.beginBackgroundTask(withName: "exact.calls.ring") { [weak self] in
            DispatchQueue.main.async {
                guard let self else { return }
                for (id, e) in self.last where (e["state"] as? String) == "ringing" {
                    self.ringExpired(id: id)
                }
                self.endRingTask()
            }
        }
    }

    private func endRingTask() {
        guard ringTask != .invalid else { return }
        let id = ringTask
        ringTask = .invalid
        UIApplication.shared.endBackgroundTask(id)
    }

    private func emitChoice(_ id: String, _ choice: String) {
        if let sink = moduleSink {
            sink("choice", ["id": id, "choice": choice])
        } else {
            pendingChoices.append((id: id, choice: choice))
        }
    }

    private func log(_ line: String) {
        if let sink = moduleSink { sink("log", ["line": line]) }
        Self.logger.notice("\(line, privacy: .public)")
    }

    // MARK: CXProviderDelegate (and testable entry points)

    func providerDidReset(_ provider: CXProvider) { handleReset() }
    func provider(_ provider: CXProvider, perform action: CXStartCallAction) { handleStart(action) }
    func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) { handleAnswer(action) }
    func provider(_ provider: CXProvider, perform action: CXEndCallAction) { handleEnd(action) }
    func provider(_ provider: CXProvider, perform action: CXSetHeldCallAction) { handleHeld(action) }
    func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) { handleMuted(action) }
    func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) { handleAudioActivated(audioSession) }
    func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) { handleAudioDeactivated(audioSession) }

    func handleReset() {
        for call in hostCalls.values { call.expiryTimer?.cancel() }
        hostCalls.removeAll()
        audioActive = false
        activeAudioSession = nil
        AudioSession.callActivated(false)
        for observer in Array(audioObservers.values) { observer("reset", nil) }
        for (id, e) in last where (e["state"] as? String) != "ended" {
            last[id]?["state"] = "ended"
            emitChoice(id, "failed")
        }
        releaseAudioClaim()
        endRingTask()
        reconcileLifecycle()
    }

    func handleStart(_ action: CXStartCallAction) {
        claimAudio(video: action.isVideo)
        action.fulfill()
        _ = ours(action.callUUID, "start")
        backend?.reportOutgoingCall(with: action.callUUID, startedConnectingAt: nil)
        if let id = id(of: action.callUUID), last[id]?["state"] as? String == "connected" {
            backend?.reportOutgoingCall(with: action.callUUID, connectedAt: Date())
        }
    }

    func handleAnswer(_ action: CXAnswerCallAction) {
        guard let id = id(of: action.callUUID) else { return action.fail() }
        hostCalls[id]?.expiryTimer?.cancel()
        hostCalls[id]?.expiryTimer = nil
        claimAudio(video: last[id]?["video"] as? Bool ?? false)
        action.fulfill()
        last[id]?["state"] = "connected"
        endRingTask()
        if !ours(action.callUUID, "answer") {
            expect(action.callUUID, "answer-person")
            emitChoice(id, "answer")
        }
    }

    func handleEnd(_ action: CXEndCallAction) {
        guard let id = id(of: action.callUUID) else { return action.fail() }
        hostCalls[id]?.expiryTimer?.cancel()
        hostCalls[id]?.expiryTimer = nil
        action.fulfill()
        last[id]?["state"] = "ended"
        if !ours(action.callUUID, "end") {
            expect(action.callUUID, "end-person")
            emitChoice(id, "hangup")
        }
        reconcileLifecycle()
    }

    func handleHeld(_ action: CXSetHeldCallAction) {
        guard let id = id(of: action.callUUID) else { return action.fail() }
        action.fulfill()
        last[id]?["state"] = action.isOnHold ? "held" : "connected"
        if !ours(action.callUUID, "held") {
            expect(action.callUUID, action.isOnHold ? "hold-person" : "unhold-person")
            emitChoice(id, action.isOnHold ? "hold" : "unhold")
        }
    }

    func handleMuted(_ action: CXSetMutedCallAction) {
        guard let id = id(of: action.callUUID) else { return action.fail() }
        action.fulfill()
        last[id]?["muted"] = action.isMuted
        if !ours(action.callUUID, "muted") {
            expect(action.callUUID, "mute-person")
            emitChoice(id, action.isMuted ? "mute" : "unmute")
        }
    }

    func handleAudioActivated(_ audioSession: AVAudioSession) {
        audioActive = true
        activeAudioSession = audioSession
        AudioSession.callActivated(true)
        endRingTask()
        // Synchronous Tier-3 hook delivery (WebRTC RTCAudioSession.audioSessionDidActivate).
        for observer in Array(audioObservers.values) { observer("activated", audioSession) }
        // Notify every non-ended call (not only `state == "connected"`), avoiding the
        // race where `didActivate` precedes runner echoing the state transition.
        for (id, e) in last where (e["state"] as? String) != "ended" {
            emitChoice(id, "activated")
        }
    }

    func handleAudioDeactivated(_ audioSession: AVAudioSession) {
        audioActive = false
        activeAudioSession = nil
        AudioSession.callActivated(false)
        for observer in Array(audioObservers.values) { observer("deactivated", audioSession) }
        for (id, e) in last where (e["state"] as? String) != "ended" {
            emitChoice(id, "deactivated")
        }
        reconcileLifecycle()
    }

    /// Minimal RFC 3174 SHA-1 for deterministic UUIDv5 without adding a framework link.
    private static func sha1(_ message: [UInt8]) -> [UInt8] {
        var bytes = message
        let bitLen = UInt64(bytes.count) * 8
        bytes.append(0x80)
        while bytes.count % 64 != 56 { bytes.append(0) }
        for shift in stride(from: 56, through: 0, by: -8) { bytes.append(UInt8((bitLen >> shift) & 0xff)) }
        var h0: UInt32 = 0x67452301, h1: UInt32 = 0xEFCDAB89, h2: UInt32 = 0x98BADCFE, h3: UInt32 = 0x10325476, h4: UInt32 = 0xC3D2E1F0
        func rotl(_ x: UInt32, _ n: UInt32) -> UInt32 { (x << n) | (x >> (32 - n)) }
        for chunk in stride(from: 0, to: bytes.count, by: 64) {
            var w = [UInt32](repeating: 0, count: 80)
            for i in 0..<16 {
                let o = chunk + i * 4
                w[i] = (UInt32(bytes[o]) << 24) | (UInt32(bytes[o + 1]) << 16) | (UInt32(bytes[o + 2]) << 8) | UInt32(bytes[o + 3])
            }
            for i in 16..<80 { w[i] = rotl(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1) }
            var a = h0, b = h1, c = h2, d = h3, e = h4
            for i in 0..<80 {
                let (f, k): (UInt32, UInt32) = switch i {
                case 0..<20: ((b & c) | ((~b) & d), 0x5A827999)
                case 20..<40: (b ^ c ^ d, 0x6ED9EBA1)
                case 40..<60: ((b & c) | (b & d) | (c & d), 0x8F1BBCDC)
                default: (b ^ c ^ d, 0xCA62C1D6)
                }
                let temp = rotl(a, 5) &+ f &+ e &+ k &+ w[i]
                e = d; d = c; c = rotl(b, 30); b = a; a = temp
            }
            h0 = h0 &+ a; h1 = h1 &+ b; h2 = h2 &+ c; h3 = h3 &+ d; h4 = h4 &+ e
        }
        var out: [UInt8] = []
        out.reserveCapacity(20)
        for v in [h0, h1, h2, h3, h4] {
            out.append(UInt8((v >> 24) & 0xff))
            out.append(UInt8((v >> 16) & 0xff))
            out.append(UInt8((v >> 8) & 0xff))
            out.append(UInt8(v & 0xff))
        }
        return out
    }
}
#endif
