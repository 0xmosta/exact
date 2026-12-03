#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactDrag

final class PassingHandleIOSTests: XCTestCase {
    private var window: UIWindow!
    private var session: ExactSession?

    override class func setUp() { super.setUp(); ExactDrag.install() }
    override func tearDown() { session?.destroy(); session = nil; super.tearDown() }

    private func build(handleHandlers: [String] = ["pointerdown"], in scene: UIWindowScene? = nil) -> (Presenter, Agent) {
        let session = ExactApp.shared.makeSession(label: "passing-handle")
        self.session = session
        let p = session.presenter
        window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow()
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let root = UIViewController()
        window.rootViewController = root
        p.viewport.frame = window.bounds
        root.view.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "button", "handlers": ["press", "pointerdown"]],
            ["op": "create", "id": 3, "kind": "view", "handlers": handleHandlers],
            ["op": "create", "id": 4, "kind": "view"],
            ["op": "children", "id": 1, "ids": [4, 2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 4, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 385.0, "w": 44.0, "h": 44.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 0.0, "w": 32.0, "h": 814.0],
            ["op": "transform-drag", "id": 3, "runtime": "1", "handleKey": "1", "target": 4, "targetKey": "4", "clip": 1, "clipKey": "1"],
        ]))
        p.viewport.layoutIfNeeded()
        return (p, Agent(session: session))
    }

    func testATapInAHandleWithoutAPressReachesTheButtonUnderIt() throws {
        let (p, _) = build(), win = try XCTUnwrap(window)
        let button = try XCTUnwrap(p.views[2]), handle = try XCTUnwrap(p.views[3])
        let pan = try XCTUnwrap(handle.transformRecognizer)
        let pinch = try XCTUnwrap(handle.transformContact?.pinchRecognizer)
        XCTAssertTrue(handle.passesTaps)
        XCTAssertTrue(pan.view === win, "a passing handle hosts its pan on the window")
        XCTAssertTrue(pinch.view === win, "a passing handle hosts its pinch on the window")
        let point = CGPoint(x: 16, y: 407)
        XCTAssertTrue(win.hitTest(point, with: nil) === button, "taps pass through to the button underneath")
        XCTAssertTrue(handle.wouldTake(at: point), "the window pan still sees touches starting in the handle")
        XCTAssertFalse(handle.wouldTake(at: CGPoint(x: 100, y: 22)), "touches outside the handle are declined")

        // Leaving the window returns gestures off the window; forgetting detaches them cleanly.
        handle.removeFromSuperview()
        XCTAssertTrue(pan.view === handle)
        XCTAssertFalse((win.gestureRecognizers ?? []).contains(pan))
        try XCTUnwrap(p.views[1]).addSubview(handle)
        XCTAssertTrue(pan.view === win)
        handle.forget()
        XCTAssertNil(pan.view)
        XCTAssertNil(pinch.view)
        XCTAssertFalse((win.gestureRecognizers ?? []).contains(pan))
    }

    func testAHandleWithAPressKeepsTheHit() throws {
        let (p, _) = build(handleHandlers: ["press", "pointerdown"]), win = try XCTUnwrap(window)
        let handle = try XCTUnwrap(p.views[3])
        let pan = try XCTUnwrap(handle.transformRecognizer)
        XCTAssertFalse(handle.passesTaps)
        XCTAssertTrue(pan.view === handle)
        XCTAssertTrue(win.hitTest(CGPoint(x: 16, y: 407), with: nil) === handle)
    }

    func testTouchAimReportsTheButtonThroughAnUncoveredHandle() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "touch aim requires a foreground window scene") }
        let (p, agent) = build(in: scene)
        try requireFront(window)
        let request: [String: Any] = ["op": "tap", "id": 3, "aim": true]
        let reply = agent.tap(request)
        XCTAssertNil(reply["error"], "\(reply)")
        XCTAssertEqual((reply["aim"] as? [String: Any])?["hit"] as? Int, 2)

        p.apply(wireBatch([
            ["op": "create", "id": 5, "kind": "view", "style": ["position_type": "absolute", "z_index": 1]],
            ["op": "children", "id": 1, "ids": [4, 2, 3, 5]],
            ["op": "rank", "id": 5, "rank": 2],
            ["op": "frame", "id": 5, "x": 0.0, "y": 385.0, "w": 44.0, "h": 44.0],
        ]))
        let covered = agent.tap(request)
        XCTAssertEqual(covered["error"] as? String, "tap #3: node #5 covers its middle")
    }

    func testRecognizedTapsOnTheHandleAndButtonBothSendTheHandleDown() {
        let (p, agent) = build()
        var events: [String] = []
        p.onPointer = { [weak p] id, kind, _ in
            guard kind == .down else { return }
            events.append("down #\(id)")
            if id == 3 { p?.propagationStopped = true }
        }
        p.onPress = { events.append("press #\($0)") }
        for id in [3, 2] {
            events.removeAll()
            let reply = agent.tap(["op": "tap", "id": id])
            XCTAssertEqual(reply["pressed"] as? Int, 2, "tap #\(id): \(reply)")
            XCTAssertEqual(events, ["down #3", "down #2", "press #2"], "tap #\(id)")
        }
        events.removeAll()
        let beside = agent.tap(["op": "tap", "id": 2, "at": [38.0, 22.0]])
        XCTAssertEqual(beside["pressed"] as? Int, 2, "\(beside)")
        XCTAssertEqual(events, ["down #2", "press #2"], "a tap beside the handle")
    }

    func testTheHandlesDownRunsBeforeTheHitViewsPathAndPressAreResolved() {
        let (p, agent) = build()
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["disabled": "true"]]]))
        var events: [String] = []
        p.onPointer = { [weak p] id, kind, _ in
            guard kind == .down else { return }
            events.append("down #\(id)")
            if id == 3 { p?.apply(wireBatch([["op": "props", "id": 2, "clear": ["disabled"]]])) }
        }
        p.onPress = { events.append("press #\($0)") }
        let reply = agent.tap(["op": "tap", "id": 3])
        XCTAssertEqual(reply["pressed"] as? Int, 2, "\(reply)")
        XCTAssertEqual(events, ["down #3", "down #2", "press #2"])
    }

    func testAHeldContactThatBeginsInTheHandleIsLeftToUIKit() {
        let (_, agent) = build()
        let under = agent.tap(["id": 2, "phase": "down", "x": 16.0, "y": 407.0])
        XCTAssertEqual(under["delivery"] as? String, "unsupported", "\(under)")
        let beside = agent.tap(["id": 2, "phase": "down", "x": 38.0, "y": 407.0])
        XCTAssertNil(beside["error"], "\(beside)")
        XCTAssertEqual(agent.tap(["phase": "up"])["pressed"] as? Int, 2)
    }

    func testRecognizedPinchReachesTheHandleOverItsSibling() {
        let (_, agent) = build()
        let reply = agent.tap(["op": "tap", "id": 3, "pinch": 2.0, "at": [16.0, 200.0]])
        // No plan runs here to give the handle its geometry: the binding's own refusal shows the pinch reached it.
        XCTAssertTrue((reply["error"] as? String ?? "").hasPrefix("the photo binding on view 3 refused to begin"), "\(reply)")
    }
}
#endif
