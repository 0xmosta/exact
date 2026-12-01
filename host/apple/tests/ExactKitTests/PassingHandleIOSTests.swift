#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactDrag

final class PassingHandleIOSTests: XCTestCase {
    private var window: UIWindow!

    override class func setUp() { super.setUp(); ExactDrag.install() }

    private func build(handleHandlers: [String]) -> (Presenter, UIWindow) {
        let p = Presenter()
        window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "button", "handlers": ["press"]],
            ["op": "create", "id": 3, "kind": "view", "handlers": handleHandlers],
            ["op": "create", "id": 4, "kind": "view"],
            ["op": "children", "id": 1, "ids": [4, 2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 4, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 44.0, "h": 44.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 0.0, "w": 32.0, "h": 814.0],
            ["op": "transform-drag", "id": 3, "runtime": "1", "handleKey": "1", "target": 4, "targetKey": "4", "clip": 1, "clipKey": "1"],
        ]))
        return (p, window)
    }

    func testATapInAHandleWithoutAPressReachesTheButtonUnderIt() throws {
        let (p, win) = build(handleHandlers: ["pointerdown"])
        let button = try XCTUnwrap(p.views[2]), handle = try XCTUnwrap(p.views[3])
        let pan = try XCTUnwrap(handle.transformRecognizer)
        let pinch = try XCTUnwrap(handle.transformContact?.pinchRecognizer)
        XCTAssertTrue(handle.passesTaps)
        XCTAssertTrue(pan.view === win, "a passing handle hosts its pan on the window")
        XCTAssertTrue(pinch.view === win, "a passing handle hosts its pinch on the window")
        let point = CGPoint(x: 16, y: 22)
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
        let (p, win) = build(handleHandlers: ["press", "pointerdown"])
        let handle = try XCTUnwrap(p.views[3])
        let pan = try XCTUnwrap(handle.transformRecognizer)
        XCTAssertFalse(handle.passesTaps)
        XCTAssertTrue(pan.view === handle)
        XCTAssertTrue(win.hitTest(CGPoint(x: 16, y: 22), with: nil) === handle)
    }
}
#endif
