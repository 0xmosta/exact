// @exact/calls on Apple (LLP 1133.033 D9, D10, D12, D15, D19). The runner keeps
// the call list and hands it here (`exact:listed`, Charlie's 2026-10-27 ruling).
// On iOS, the host-owned `ExactCalls` carrier owns the single `CXProvider`,
// `CXCallController`, and (under `device.calls-push`) `.voIP` `PKPushRegistry`
// from `didFinishLaunching`; this module attaches to it, hydrates any cold
// VoIP-reported call into the runner (`exact-hydrate:`), raises `callincoming`,
// relays person choices (`exact-choice:`), exposes `callsPushSubscription()`,
// and forwards Tier-3 hatches including the sticky synchronous `callAudio` hook
// for app-own transports (`RTCAudioSession` with `useManualAudio = true`).
// Under the agent no provider runs (D15), and the runner's substitute is the call.
// macOS has no CallKit provider: the call is the list alone (`systemUI: false`).
import ExactPackage
import Foundation
import Security
#if os(iOS)
import AVFoundation
import CallKit
import UIKit
#endif

public final class CallsModule: ExactPackage {
    private let context: ExactPackageContext
    #if os(iOS)
    private var carrierToken: UInt64?
    private var observers: [NSObjectProtocol] = []
    private static var installationId: String?
    #endif

    public init(context: ExactPackageContext) {
        self.context = context
        #if os(iOS)
        if !context.agent {
            let sink: (String, [String: Any]) -> Void = { [weak self] kind, payload in
                self?.handleCarrierEvent(kind, payload)
            }
            carrierToken = context.calls.call("attach", ["sink": sink]) as? UInt64
            observers.append(NotificationCenter.default.addObserver(
                forName: ExactCallsCarrier.pushTokenChanged, object: nil, queue: .main
            ) { [weak self] _ in
                self?.context.changed("calls.callsPushSubscription")
            })
            observers.append(NotificationCenter.default.addObserver(
                forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main
            ) { [weak self] _ in
                guard let self, Self.installationId == nil,
                      self.context.calls.call("pushToken") as? String != nil else { return }
                self.context.changed("calls.callsPushSubscription")
            })
        }
        #endif
    }

    deinit {
        #if os(iOS)
        observers.forEach(NotificationCenter.default.removeObserver)
        if let token = carrierToken { context.calls.call("detach", ["token": token]) }
        #endif
        context.holdReplacement(false, key: "calls")
    }

    public func later(_ name: String, _ args: [String: Any], preferred: Any?, reply: @escaping ([String: Any]) -> Void) {
        switch name {
        case "exact:listed":
            let entries = args["entries"] as? [[String: Any]] ?? []
            context.holdReplacement(entries.contains { ($0["state"] as? String) != "ended" }, key: "calls")
            #if os(iOS)
            if !context.agent { context.calls.call("follow", ["entries": entries]) }
            #endif
            reply([:])
        case "callsStatus": reply(status())
        case "callsPushSubscription":
            #if os(iOS)
            guard !context.agent,
                  (context.calls.call("pushGranted") as? Bool) == true,
                  let token = context.calls.call("pushToken") as? String, !token.isEmpty else {
                return reply(["exact:answer": NSNull()])
            }
            Self.installationId = Self.installationId ?? Self.installation()
            let sub: [String: Any] = [
                "token": token,
                "appId": Bundle.main.bundleIdentifier ?? "",
                "installationId": Self.installationId ?? "",
            ]
            reply(["exact:answer": sub])
            #else
            reply(["exact:answer": NSNull()])
            #endif
        // The list's names are the runner's (`declared/handed.rs`), never sent here.
        default: reply(["error": "NotSupportedError"])
        }
    }

    public func call(_ name: String, _ args: [String: Any]) throws -> [String: Any] {
        name == "callsStatusSync" ? status() : ["error": "NotSupportedError"]
    }

    private func status() -> [String: Any] {
        #if os(iOS)
        ["available": true, "systemUI": !context.agent]
        #else
        ["available": true, "systemUI": false]
        #endif
    }

    #if os(iOS)
    private func handleCarrierEvent(_ kind: String, _ payload: [String: Any]) {
        switch kind {
        case "hydrate":
            guard let entry = payload["entry"] as? [String: Any] else { return }
            let body: [String: Any] = [
                "extension": "calls", "state": "calls",
                "source": "reportIncomingCall", "entry": entry,
            ]
            guard let data = try? JSONSerialization.data(withJSONObject: body),
                  let text = String(data: data, encoding: .utf8) else { return }
            context.changed("exact-hydrate:" + text)
        case "wake":
            guard let call = payload["call"] as? [String: Any],
                  let wakeId = payload["wakeId"] as? String else { return }
            let extra = payload["data"] as? String ?? ""
            context.wake("callincoming", [call, extra], id: wakeId)
        case "choice":
            guard let id = payload["id"] as? String, let choice = payload["choice"] as? String else { return }
            let body: [String: Any] = ["extension": "calls", "state": "calls", "key": id, "choice": choice]
            guard let data = try? JSONSerialization.data(withJSONObject: body),
                  let text = String(data: data, encoding: .utf8) else { return }
            context.log("calls: \(id) \(choice) (the system's screen)")
            context.changed("exact-choice:" + text)
        case "holdReplacement":
            if let held = payload["held"] as? Bool { context.holdReplacement(held, key: "calls") }
        case "log":
            if let line = payload["line"] as? String { context.log(line) }
        default: break
        }
    }

    /// Persistent per-device installation ID in the data-protection Keychain
    /// (`AfterFirstUnlockThisDeviceOnly`), matching `@exact/push`.
    private static func installation() -> String? {
        let item: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: (Bundle.main.bundleIdentifier ?? "exact") + ".exact.calls",
            kSecAttrAccount: "installation",
            kSecUseDataProtectionKeychain: true,
        ]
        var query = item
        query[kSecReturnData] = true
        query[kSecMatchLimit] = kSecMatchLimitOne
        func read() -> (OSStatus, String?) {
            var found: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &found)
            return (status, (found as? Data).flatMap { String(data: $0, encoding: .utf8) })
        }
        let (status, kept) = read()
        if status == errSecSuccess { return kept }
        guard status == errSecItemNotFound else { return nil }
        let id = UUID().uuidString.lowercased()
        var new = item
        new[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        new[kSecValueData] = Data(id.utf8)
        switch SecItemAdd(new as CFDictionary, nil) {
        case errSecSuccess: return id
        case errSecDuplicateItem: return read().1
        default: return nil
        }
    }

    /// Tier-3 access hatch (D15): customize `CXProviderConfiguration` after the
    /// host applies its defaults and `host.ios.calls` Info.plist configuration.
    public static func providerConfiguration(_ hatch: @escaping (CXProviderConfiguration) -> Void) {
        let box = NSMutableDictionary(dictionary: ["op": "setConfigurationHatch", "hatch": hatch])
        NotificationCenter.default.post(name: Notification.Name("exact.calls"), object: box)
    }

    /// Tier-3 access hatch (D15): customize each `CXCallUpdate` before reporting;
    /// handle, caller name, and `hasVideo` stay the module's.
    public static func callUpdate(_ hatch: @escaping (CXCallUpdate, [String: Any]) -> Void) {
        let box = NSMutableDictionary(dictionary: ["op": "setUpdateHatch", "hatch": hatch])
        NotificationCenter.default.post(name: Notification.Name("exact.calls"), object: box)
    }

    /// Sticky synchronous Tier-3 `AVAudioSession` activation/deactivation/reset
    /// hook backed by the host carrier (LLP 1133.033 D12). Replays `.activated`
    /// immediately on late attachment after a fast lock-screen answer so
    /// `RTCAudioSession` (`useManualAudio = true`) never calls `setActive`.
    public static func callAudio(_ handler: @escaping (ExactCallAudioEvent) -> Void) -> ExactSubscription {
        ExactCallsCarrier.observeAudio(handler)
    }
    #endif
}
