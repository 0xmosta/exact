#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// LLP 1012.000 D3 (#689): attached tool `call` runs under the Input grant without
/// requiring the app to be foreground-active or the window key, and ignores global
/// `NSEvent` mouse/modifier state while inactive; attached UI input (`tap`/`type`)
/// stays strictly foreground-only with an actionable refusal.
final class AgentAttachMacTests: XCTestCase {
    #if EXACT_ATTACH
    func testBackgroundToolCallAllowedAndIgnoresGlobalInputWhileInactive() {
        XCTAssertNil(
            AttachSurface.callRefusal(
                hasWindow: true,
                hasSheet: false,
                isActive: false,
                pressedMouseButtons: 0,
                modifiers: [],
                gesturing: false,
                scrolling: false,
                recentGesture: false
            )
        )
        // Holding Shift or a mouse button in another app must not block a background tool call.
        XCTAssertNil(
            AttachSurface.callRefusal(
                hasWindow: true,
                hasSheet: false,
                isActive: false,
                pressedMouseButtons: 1,
                modifiers: [.shift, .command],
                gesturing: false,
                scrolling: false,
                recentGesture: false
            )
        )
    }

    func testToolCallRefusesActivePersonInputSheetClosedWindowAndInAppGestures() {
        let activeMouse = AttachSurface.callRefusal(
            hasWindow: true, hasSheet: false, isActive: true,
            pressedMouseButtons: 1, modifiers: [],
            gesturing: false, scrolling: false, recentGesture: false
        )
        XCTAssertEqual(activeMouse?["refused"] as? String, "person-input")

        let activeModifier = AttachSurface.callRefusal(
            hasWindow: true, hasSheet: false, isActive: true,
            pressedMouseButtons: 0, modifiers: [.shift],
            gesturing: false, scrolling: false, recentGesture: false
        )
        XCTAssertEqual(activeModifier?["refused"] as? String, "person-input")

        let inAppGesture = AttachSurface.callRefusal(
            hasWindow: true, hasSheet: false, isActive: false,
            pressedMouseButtons: 0, modifiers: [],
            gesturing: true, scrolling: false, recentGesture: false
        )
        XCTAssertEqual(inAppGesture?["refused"] as? String, "person-input")

        let sheetUp = AttachSurface.callRefusal(
            hasWindow: true, hasSheet: true, isActive: false,
            pressedMouseButtons: 0, modifiers: [],
            gesturing: false, scrolling: false, recentGesture: false
        )
        XCTAssertEqual(sheetUp?["refused"] as? String, "background")

        let closedWindow = AttachSurface.callRefusal(
            hasWindow: false, hasSheet: false, isActive: true,
            pressedMouseButtons: 0, modifiers: [],
            gesturing: false, scrolling: false, recentGesture: false
        )
        XCTAssertEqual(closedWindow?["refused"] as? String, "window")
    }

    func testBackgroundUiInputRefusalNamesAlternatives() {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 240),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        defer { window.close() }
        // Unfocused test window is never key in a headless xctest run.
        let session = ExactSession(app: ExactApp.shared, label: "attach-bg", launchPlace: LaunchPlace(environment: [:]))
        let view = ExactView(session: session)
        window.contentView = view
        window.orderBack(nil)
        guard case let .success(surface) = AttachSurface.pin("attach-bg") else {
            XCTFail("expected to pin the visible titled session window")
            return
        }
        defer { surface.end() }

        let uiRefusal = surface.inputRefusal()
        XCTAssertEqual(uiRefusal?["refused"] as? String, "background")
        let message = uiRefusal?["error"] as? String ?? ""
        XCTAssertTrue(message.contains("call <tool>"), "unexpected refusal: \(message)")
        XCTAssertTrue(message.contains("agent macos"), "unexpected refusal: \(message)")

        // Same unfocused window still permits a declared tool call.
        XCTAssertNil(surface.callRefusal())
    }
    #endif
}
#endif
