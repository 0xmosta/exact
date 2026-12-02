// Host-owned CallKit & PushKit carrier (LLP 1133.033 D9, D12; expo/exact#2348).
// Linked when `device.calls` or `device.calls-push` is granted; installed in
// `application(_:didFinishLaunchingWithOptions:)` so a single CXProvider and
// (under `device.calls-push`) `.voIP` PKPushRegistry exist before any lazy
// package Swift loads.
import ExactAudioHost
import ExactKit
import Foundation

public enum ExactCalls {
    /// Wire the audio session claim; CallKit/PushKit launch registration runs
    /// from `ExactComposition.installCalls(on:boot:)` in `didFinishLaunching`.
    public static func install() {
        #if os(iOS) || os(tvOS)
        AudioSession.claim()
        #endif
    }
}

extension ExactApp {
    /// Install the host CallKit provider and (when `device.calls-push` is
    /// granted) VoIP PushKit registry before `didFinishLaunching` returns
    /// (LLP 1133.033 D9, D12). `boot` opens a headless session when a VoIP
    /// push arrives with no `@exact/calls` module ready.
    public func installCalls(boot: (() -> Void)? = nil) {
        #if os(iOS)
        CallsCarrier.shared.install(boot: boot)
        #endif
    }
}
