// Host-owned CallKit + PushKit carrier tests (LLP 1133.033 D9, D12; expo/exact#2348).
#if os(iOS)
import AVFoundation
import CallKit
import ExactPackage
import XCTest
@testable import ExactAudioHost
@testable import ExactCalls
@testable import ExactKit

private final class MockCallBackend: CallProviderBackend {
    var configuration: CXProviderConfiguration
    var reported: [(uuid: UUID, handle: String, caller: String?, video: Bool)] = []
    var updated: [(uuid: UUID, caller: String?, video: Bool)] = []
    var ended: [(uuid: UUID, reason: CXCallEndedReason)] = []
    var transactions: [CXTransaction] = []
    var reportError: Error?
    init(configuration: CXProviderConfiguration) { self.configuration = configuration }
    func reportNewIncomingCall(with uuid: UUID, update: CXCallUpdate, completion: @escaping (Error?) -> Void) {
        reported.append((uuid, update.remoteHandle?.value ?? "", update.localizedCallerName, update.hasVideo))
        completion(reportError)
    }
    func reportCall(with uuid: UUID, updated update: CXCallUpdate) {
        updated.append((uuid, update.localizedCallerName, update.hasVideo))
    }
    func reportCall(with uuid: UUID, endedAt dateEnded: Date?, reason endedReason: CXCallEndedReason) {
        ended.append((uuid, endedReason))
    }
    func reportOutgoingCall(with uuid: UUID, startedConnectingAt dateStartedConnecting: Date?) {}
    func reportOutgoingCall(with uuid: UUID, connectedAt dateConnected: Date?) {}
    func request(_ transaction: CXTransaction, completion: @escaping (Error?) -> Void) {
        transactions.append(transaction)
        completion(nil)
    }
    func invalidate() {}
}

final class CallsCarrierIOSTests: XCTestCase {
    override func tearDown() {
        CallsCarrier.shared.resetForTest()
        AudioSession.reset()
        super.tearDown()
    }

    func testDeterministicUUIDAndStaticConfiguration() {
        let a = CallsCarrier.uuid(for: "call-42")
        let b = CallsCarrier.uuid(for: "call-42")
        let c = CallsCarrier.uuid(for: "call-43")
        XCTAssertEqual(a, b)
        XCTAssertNotEqual(a, c)

        let info: [String: Any] = [
            "ExactCalls": true,
            "ExactCallsConfiguration": [
                "supportsVideo": false,
                "includesCallsInRecents": false,
                "maximumCallGroups": 3,
                "maximumCallsPerCallGroup": 2,
                "supportedHandleTypes": ["phoneNumber"],
            ],
        ]
        CallsCarrier.shared.infoOverride = info
        let cfg = CallsCarrier.shared.makeConfiguration()
        XCTAssertFalse(cfg.supportsVideo)
        XCTAssertFalse(cfg.includesCallsInRecents)
        XCTAssertEqual(cfg.maximumCallGroups, 3)
        XCTAssertEqual(cfg.maximumCallsPerCallGroup, 2)
        XCTAssertEqual(cfg.supportedHandleTypes, [.phoneNumber])
    }

    func testColdVoIPPushReportsSynchronouslyHydratesAndReplaysStickyAudioHook() {
        let carrier = CallsCarrier.shared
        let backend = MockCallBackend(configuration: CXProviderConfiguration())
        var bootCount = 0
        carrier.installForTest(backend: backend) { bootCount += 1 }

        // JSON-string `exact-call` (Android FCM compatibility) + opaque signaling data.
        let payload: [AnyHashable: Any] = [
            "exact-call": #"{"id":"cold-1","handle":"+15555550100","handleType":"phoneNumber","displayName":"Alice","video":true}"#,
            "data": ["roomId": "r-7"],
        ]
        let pushDone = expectation(description: "PushKit completion called")
        carrier.receiveVoIPPush(payload: payload, mustReport: true) { pushDone.fulfill() }
        // CallKit must be reported synchronously before receiveVoIPPush returns.
        XCTAssertEqual(backend.reported.count, 1)
        XCTAssertEqual(backend.reported[0].uuid, CallsCarrier.uuid(for: "cold-1"))
        XCTAssertEqual(backend.reported[0].caller, "Alice")
        XCTAssertTrue(backend.reported[0].video)
        XCTAssertTrue(AudioSession.callAlive)
        wait(for: [pushDone], timeout: 1)

        // Drain main queue so async boot trigger runs.
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        XCTAssertEqual(bootCount, 1)

        // Fast lock-screen answer + didActivate BEFORE CallsModule or WebRTC attaches!
        let answerAction = CXAnswerCallAction(call: CallsCarrier.uuid(for: "cold-1"))
        carrier.handleAnswer(answerAction)
        carrier.handleAudioActivated(AVAudioSession.sharedInstance())
        XCTAssertTrue(carrier.audioActive)
        XCTAssertTrue(AudioSession.callActive)

        // Late-attaching WebRTC Tier-3 observer must IMMEDIATELY and SYNCHRONOUSLY replay .activated!
        var audioEvents: [String] = []
        let sub = ExactCallsCarrier.observeAudio { event in
            switch event {
            case .activated: audioEvents.append("activated")
            case .deactivated: audioEvents.append("deactivated")
            case .reset: audioEvents.append("reset")
            }
        }
        XCTAssertEqual(audioEvents, ["activated"], "sticky replay on late registration")

        // CallsModule attaches: must flush hydrate -> wake(callincoming) -> choice(answer) -> activated!
        var events: [String] = []
        let sink: (String, [String: Any]) -> Void = { kind, body in
            if kind == "choice", let c = body["choice"] as? String { events.append("choice:\(c)") }
            else { events.append(kind) }
        }
        let box = NSMutableDictionary(dictionary: ["op": "attach", "sink": sink])
        NotificationCenter.default.post(name: Notification.Name("exact.calls"), object: box)
        XCTAssertTrue(events.contains("hydrate"))
        XCTAssertTrue(events.contains("wake"))
        XCTAssertTrue(events.contains("choice:answer"))
        XCTAssertTrue(events.contains("choice:activated"))
        XCTAssertLessThan(events.firstIndex(of: "hydrate")!, events.firstIndex(of: "choice:answer")!)

        // Initial empty `exact:listed` before runner echoes hydration must NOT end the cold call.
        carrier.follow([])
        XCTAssertTrue(backend.ended.isEmpty, "unsynced cold host call must survive initial empty snapshot")

        // Runner echoes hydrated entry with decrypted caller name -> updates CallKit without re-reporting!
        carrier.follow([[
            "id": "cold-1", "handle": "+15555550100", "handleType": "phoneNumber",
            "displayName": "Alice Verified", "direction": "incoming", "video": true,
            "state": "connected", "muted": false, "audio": true,
        ]])
        XCTAssertEqual(backend.reported.count, 1, "must not re-report adopted cold call")
        XCTAssertEqual(backend.updated.count, 1)
        XCTAssertEqual(backend.updated[0].caller, "Alice Verified")

        // Deactivate and reset notify observer synchronously.
        carrier.handleAudioDeactivated(AVAudioSession.sharedInstance())
        carrier.handleReset()
        XCTAssertEqual(audioEvents, ["activated", "deactivated", "reset"])
        sub.cancel()
    }

    func testMalformedAndDuplicateVoIPPushesHonorMustReportWithoutBooting() {
        let carrier = CallsCarrier.shared
        let backend = MockCallBackend(configuration: CXProviderConfiguration())
        var bootCount = 0
        carrier.installForTest(backend: backend) { bootCount += 1 }

        // Malformed with mustReport=true -> reports dummy call & immediately ends .failed, no boot.
        let done1 = expectation(description: "malformed mustReport")
        carrier.receiveVoIPPush(payload: ["junk": 1], mustReport: true) { done1.fulfill() }
        wait(for: [done1], timeout: 1)
        XCTAssertEqual(backend.reported.count, 1)
        XCTAssertEqual(backend.ended.count, 1)
        XCTAssertEqual(backend.ended[0].reason, .failed)
        XCTAssertEqual(bootCount, 0)

        // Malformed with mustReport=false (iOS 26.4+) -> ignored cleanly without dummy call.
        let done2 = expectation(description: "malformed !mustReport")
        carrier.receiveVoIPPush(payload: ["junk": 2], mustReport: false) { done2.fulfill() }
        wait(for: [done2], timeout: 1)
        XCTAssertEqual(backend.reported.count, 1, "must not report dummy when mustReport == false")
        XCTAssertEqual(bootCount, 0)

        // Token update & invalidation post pushTokenChanged notification.
        var tokenNotes = 0
        let obs = NotificationCenter.default.addObserver(forName: ExactCallsCarrier.pushTokenChanged, object: nil, queue: nil) { _ in
            tokenNotes += 1
        }
        defer { NotificationCenter.default.removeObserver(obs) }
        carrier.updateVoIPToken("deadbeef")
        XCTAssertEqual(carrier.voipToken, "deadbeef")
        carrier.updateVoIPToken(nil)
        XCTAssertNil(carrier.voipToken)
        XCTAssertEqual(tokenNotes, 2)
    }
}
#endif
