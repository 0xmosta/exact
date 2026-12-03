#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// `check` on UIKit (LLP 1116.003 D8) observes a control where it takes a touch
/// in the window: by slop alone when its box is off the screen or empty. The
/// boxes and the answers are those of the tap-area fixture in
/// `host/web/agent-check.test.mjs`.
final class AgentCheckTapAreaIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?
    override func tearDown() { session?.destroy(); session = nil; window?.isHidden = true; window = nil; super.tearDown() }

    func testAControlWhoseTapAreaAloneIsInTheWindowIsObserved() throws {
        let session = ExactApp.shared.makeSession(label: "agent-check-tap-area")
        self.session = session
        let p = session.presenter
        let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        window.frame = CGRect(x: 0, y: 0, width: 400, height: 800)
        window.rootViewController = UIViewController()
        window.makeKeyAndVisible()
        self.window = window
        p.viewport.frame = window.bounds
        window.rootViewController?.view.addSubview(p.viewport)
        let right: [String: Any] = ["hit_slop_right": 12]
        let around: [String: Any] = ["hit_slop_top": 22, "hit_slop_right": 22, "hit_slop_bottom": 22, "hit_slop_left": 22]
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view", "handlers": ["press"], "style": right],
            ["op": "create", "id": 3, "kind": "view", "handlers": ["press"]],
            ["op": "create", "id": 4, "kind": "view", "handlers": ["press"], "style": around],
            ["op": "create", "id": 5, "kind": "view", "handlers": ["press"], "style": right],
            ["op": "create", "id": 6, "kind": "view", "style": ["overflow_x": "hidden", "overflow_y": "hidden"]],
            ["op": "create", "id": 7, "kind": "view", "handlers": ["press"], "style": right],
            ["op": "create", "id": 8, "kind": "view"],
            ["op": "create", "id": 9, "kind": "view", "handlers": ["press"], "style": right],
            ["op": "create", "id": 10, "kind": "text", "props": ["text": "Tap"], "handlers": ["press"], "style": around],
            ["op": "children", "id": 6, "ids": [7]], ["op": "children", "id": 8, "ids": [9]],
            ["op": "children", "id": 1, "ids": [2, 3, 4, 5, 6, 8, 10]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 400, "h": 800],
            ["op": "frame", "id": 2, "x": -16, "y": 20, "w": 16, "h": 16],
            ["op": "frame", "id": 3, "x": 14, "y": 20, "w": 16, "h": 16],
            ["op": "frame", "id": 4, "x": 100, "y": 100, "w": 0, "h": 0],
            ["op": "frame", "id": 5, "x": -40, "y": 60, "w": 16, "h": 16],
            ["op": "frame", "id": 6, "x": -16, "y": 140, "w": 16, "h": 16],
            ["op": "frame", "id": 7, "x": 0, "y": 0, "w": 16, "h": 16],
            ["op": "frame", "id": 8, "x": -200, "y": 160, "w": 188, "h": 16],
            ["op": "frame", "id": 9, "x": 0, "y": 0, "w": 200, "h": 16],
            ["op": "frame", "id": 10, "x": 300, "y": 100, "w": 0, "h": 16],
        ]))
        p.viewport.layoutIfNeeded()
        let items = try XCTUnwrap(Agent(session: session).check([:])["items"] as? [[String: Any]])
        let controls = items.filter { $0["control"] != nil }
        XCTAssertEqual(controls.compactMap { $0["id"] as? Int }, [2, 3, 4, 9, 10], "5's slop ends before the window, and 6 clips 7's")
        guard controls.count == 5 else { return }
        let press: [String: Any] = ["control": "press", "sized": "author", "tapAreaOnly": true]
        XCTAssertEqual(controls[0] as NSDictionary, press.merging(["id": 2, "x": -16, "y": 20, "w": 16, "h": 16, "reach": [[0, 20, 12, 36]]]) { x, _ in x } as NSDictionary)
        XCTAssertEqual(["x", "y", "w", "h"].map { controls[1][$0] as? Double }, [14, 20, 16, 16])
        XCTAssertNil(controls[1]["reach"])
        XCTAssertNil(controls[1]["tapAreaOnly"])
        XCTAssertEqual(controls[2] as NSDictionary, press.merging(["id": 4, "x": 100, "y": 100, "w": 0, "h": 0, "reach": [[78, 78, 122, 122]]]) { x, _ in x } as NSDictionary)
        XCTAssertEqual(controls[3] as NSDictionary, press.merging(["id": 9, "x": -200, "y": 160, "w": 200, "h": 16, "reach": [[0, 160, 12, 176]]]) { x, _ in x } as NSDictionary)
        // A paragraph squeezed to no width keeps that item beside its control's.
        XCTAssertEqual(controls[4] as NSDictionary, press.merging(["id": 10, "x": 300, "y": 100, "w": 0, "h": 16, "reach": [[278, 78, 322, 138]]]) { x, _ in x } as NSDictionary)
        XCTAssertTrue(items.contains { $0["id"] as? Int == 10 && $0["squeezed"] as? Bool == true && $0["control"] == nil })
        XCTAssertTrue(window.hitTest(CGPoint(x: 6, y: 28), with: nil) === p.views[2])
        XCTAssertTrue(window.hitTest(CGPoint(x: 110, y: 90), with: nil) === p.views[4])
    }
}
#endif
