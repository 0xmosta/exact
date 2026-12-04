#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// LLP 1039 D11 on macOS: `keyboard height <points|clear>` commits through D9
/// and delivers `keyboardgeometrychange` to root `main` after D9 agrees;
/// `await keyboard [no] overlap` fails immediately naming `keyboard height`.
final class KeyboardGeometryMacTests: XCTestCase {
    private func state(_ session: ExactSession) throws -> [String: Any] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: Data(session.runtime.agent("{\"op\":\"state\"}").utf8)) as? [String: Any])
    }

    private func numbers(_ state: [String: Any], _ key: String) -> [Double] {
        let s = state["slots"] as? [String: Any]
        return (s?[key] as? [NSNumber] ?? []).map(\.doubleValue)
    }

    private func viewportKeyboardHeight(_ state: [String: Any]) -> Double? {
        ((state["resources"] as? [String: Any])?["viewport"] as? [String: Any])?["keyboardHeight"] as? Double
    }

    private func callKeyboard(_ agent: Agent, _ req: [String: Any]) -> [String: Any] {
        var reply: [String: Any] = [:]
        _ = agent.handleKeyboard(req, emit: { reply = $0 }, completed: {})
        return reply
    }

    func testSyntheticKeyboardHeightClearAndAwaitRefusal() throws {
        _ = NSApplication.shared
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_KEYBOARD_GEOMETRY_PLAN"])
        let plan = try Data(contentsOf: URL(fileURLWithPath: path))
        let session = ExactApp.shared.makeSession(label: "keyboard-geometry-mac")
        let window = NSWindow(contentRect: NSRect(x: 100, y: 100, width: 600, height: 400), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = ExactView(session: session)
        defer { window.close(); session.destroy() }

        XCTAssertNil(session.boot(plan: plan, size: CGSize(width: 600, height: 400)).error)
        let agent = session.agentInstance

        var s = try state(session)
        XCTAssertEqual(numbers(s, "events"), [])
        XCTAssertEqual(viewportKeyboardHeight(s), 0)

        // Synthetic overlap commits D9 first, then dispatches keyboardgeometrychange.
        XCTAssertNil(callKeyboard(agent, ["op": "keyboard", "height": 291])["error"])
        s = try state(session)
        XCTAssertEqual(numbers(s, "events"), [291])
        XCTAssertEqual(numbers(s, "seenViewport"), [291])
        XCTAssertEqual(viewportKeyboardHeight(s), 291)

        // Setting the same synthetic height sends no duplicate event.
        XCTAssertNil(callKeyboard(agent, ["op": "keyboard", "height": 291])["error"])
        s = try state(session)
        XCTAssertEqual(numbers(s, "events"), [291])

        // Synthetic zero is a distinct overlap change.
        XCTAssertNil(callKeyboard(agent, ["op": "keyboard", "height": 0])["error"])
        s = try state(session)
        XCTAssertEqual(numbers(s, "events"), [291, 0])
        XCTAssertEqual(numbers(s, "seenViewport"), [291, 0])
        XCTAssertEqual(viewportKeyboardHeight(s), 0)

        // Raising again and clearing restores host 0 and fires keyboardgeometrychange(0).
        XCTAssertNil(callKeyboard(agent, ["op": "keyboard", "height": 180])["error"])
        XCTAssertNil(callKeyboard(agent, ["op": "keyboard", "clear": true])["error"])
        s = try state(session)
        XCTAssertEqual(numbers(s, "events"), [291, 0, 180, 0])
        XCTAssertEqual(numbers(s, "seenViewport"), [291, 0, 180, 0])
        XCTAssertEqual(viewportKeyboardHeight(s), 0)

        // macOS has no resting samples: await keyboard fails immediately naming `keyboard height`.
        for mode in ["overlap", "no-overlap"] {
            let reply = callKeyboard(agent, ["op": "keyboard", "await": mode])
            let error = try XCTUnwrap(reply["error"] as? String, "expected immediate refusal for \(mode)")
            XCTAssertTrue(error.contains("keyboard height"), "expected refusal to name keyboard height: \(error)")
        }
    }
}
#endif
