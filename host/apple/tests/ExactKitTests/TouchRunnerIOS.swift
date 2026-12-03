#if os(iOS)
import Network
import UIKit
import XCTest
@testable import ExactKit

/// The XCTest touch runner (`host/apple/touches.swift`): taps and drags from
/// the HID system, which reach the app through UIKit's own hit-testing and
/// gesture recognizers. `build.mjs --test --ios` starts it for a test that
/// throws `missing` for a touch (`xctest.mjs`, `hostedTests`).
final class TouchRunner {
    let connection: NWConnection
    let test: XCTestCase

    init(_ test: XCTestCase) throws {
        self.test = test
        let env = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(env["EXACT_TOUCH_PORT"].flatMap(UInt16.init).flatMap(NWEndpoint.Port.init(rawValue:)))
        connection = NWConnection(host: "127.0.0.1", port: port, using: .tcp)
        connection.start(queue: .main)
        _ = try ask(["token": try XCTUnwrap(env["EXACT_TOUCH_TOKEN"]), "app": try XCTUnwrap(Bundle.main.bundleIdentifier)])
    }

    /// Hangs up as the test lets the runner go, a throw included: the runner serves one connection at a time and
    /// takes the next test's only once this one closes, which releasing an `NWConnection` does not do.
    deinit { connection.cancel() }

    /// `point` in `window`'s scene as a request names it: in the scene and
    /// in the screen's fixed space, on its display.
    static func aim(_ point: CGPoint, in window: UIWindow) throws -> [String: Any] {
        let scene = try XCTUnwrap(window.windowScene)
        let fixed = window.screen.fixedCoordinateSpace.convert(point, from: scene.coordinateSpace)
        return ["point": [point.x, point.y], "screen": [fixed.x, fixed.y],
                "display": [window.screen.bounds.width, window.screen.bounds.height]]
    }

    private final class DisplayTicks: NSObject {
        let window: UIWindow
        var count = 0

        init(_ window: UIWindow) { self.window = window }

        @objc func tick() { count = Agent.frontRefusal(window) == nil ? count + 1 : 0 }
    }

    /// Waits for two consecutive frames with `window` key in an active scene. A gesture sent as a new key
    /// window was shown missed it 16 times in 30, and none in 30 after the two frames (iPhone 17 simulator, iOS 26.5).
    func waitForWindow(_ window: UIWindow) {
        let ticks = DisplayTicks(window)
        let link = CADisplayLink(target: ticks, selector: #selector(DisplayTicks.tick))
        link.add(to: .main, forMode: .common)
        defer { link.invalidate() }
        test.waitFor("the touch window is ready", facts: {
            "\(ticks.count) consecutive ready frames, \(Agent.frontRefusal(window) ?? "window is key in an active scene")"
        }) {
            ticks.count >= 2
        }
    }

    func ask(_ request: [String: Any]) throws -> [String: Any] { try begin(request)() }

    /// Sends `request` and returns what waits for its answer: a test acts while the gesture plays, the main run loop
    /// turning as it waits for what it acts on.
    func begin(_ request: [String: Any]) throws -> () throws -> [String: Any] {
        // The reads hold the connection, not the runner, so a runner let go mid-read still hangs up
        let connection = connection
        var reply: [String: Any]?, failure: Error?, bytes = Data()
        var data = try JSONSerialization.data(withJSONObject: request)
        data.append(10)
        connection.send(content: data, completion: .contentProcessed { if let error = $0 { failure = error } })
        func receive() {
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, ended, error in
                if let data { bytes.append(data) }
                if let end = bytes.firstIndex(of: 10) {
                    do { reply = try JSONSerialization.jsonObject(with: bytes.prefix(upTo: end)) as? [String: Any] }
                    catch { failure = error }
                } else if let error { failure = error }
                else if ended { failure = NSError(domain: "TouchRunner", code: 1, userInfo: [NSLocalizedDescriptionKey: "XCTest touch runner disconnected"]) }
                else { receive() }
            }
        }
        receive()
        // The wait holds the runner, so the session lasts until its answer
        return { [self] in
            test.waitFor("XCTest answers \(request["op"] ?? "hello")", cap: 150) { reply != nil || failure != nil }
            if let failure { throw failure }
            let result = try XCTUnwrap(reply)
            XCTAssertNil(result["error"], "\(result)")
            return result
        }
    }
}
#endif
