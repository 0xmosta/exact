#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// LLP 1005 §Events (#3002): multi-touch `pointerdown`/`pointermove`/`pointerup`/`pointercancel`
/// across sibling nodes and on a single node with unique presenter-scoped `pointerId >= 2`,
/// while keeping `press` strictly single-pointer.
final class MultiTouchPointerIOSTests: XCTestCase {
    private final class MockTouch: UITouch {
        let target: UIView
        var point: CGPoint
        var mockPhase: UITouch.Phase = .began
        init(_ target: UIView, at point: CGPoint) {
            self.target = target
            self.point = point
            super.init()
        }
        override var view: UIView? { target }
        override var phase: UITouch.Phase { mockPhase }
        override func location(in view: UIView?) -> CGPoint {
            target.convert(point, to: view)
        }
    }

    private final class MockEvent: UIEvent {
        var active: Set<UITouch>
        init(_ active: Set<UITouch>) { self.active = active; super.init() }
        override var allTouches: Set<UITouch>? { active }
    }

    private var window: UIWindow?

    override func tearDown() {
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    private func fixture() -> (Presenter, NodeView, NodeView, NodeView) {
        let p = Presenter()
        let win = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 300))
        win.rootViewController = UIViewController()
        win.rootViewController?.view.addSubview(p.viewport)
        p.viewport.frame = win.bounds
        win.isHidden = false
        window = win
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view", "handlers": ["pointerdown", "pointermove", "pointerup", "pointercancel", "press"]],
            ["op": "create", "id": 3, "kind": "view", "handlers": ["pointerdown", "pointermove", "pointerup", "pointercancel"]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 400, "h": 300],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 150, "h": 100],
            ["op": "frame", "id": 3, "x": 160, "y": 0, "w": 150, "h": 100],
        ]))
        let root = p.views[1]!
        let a = p.views[2]!
        let b = p.views[3]!
        return (p, root, a, b)
    }

    func testSiblingBoxesGetDistinctPresenterScopedPointerIdsAndIndependentLifecycles() throws {
        let (p, _, a, b) = fixture()
        XCTAssertTrue(a.isMultipleTouchEnabled)
        XCTAssertTrue(b.isMultipleTouchEnabled)
        var events: [(UInt32, PointerKind, Int)] = []
        p.onPointer = { id, kind, sample in events.append((id, kind, sample.id)) }
        let recA = try XCTUnwrap(a.gestureRecognizers?.first { $0 is PointerRecognizer } as? PointerRecognizer)
        let recB = try XCTUnwrap(b.gestureRecognizers?.first { $0 is PointerRecognizer } as? PointerRecognizer)

        let t1 = MockTouch(a, at: CGPoint(x: 20, y: 20))
        let t2 = MockTouch(b, at: CGPoint(x: 20, y: 20))
        recA.touchesBegan([t1], with: MockEvent([t1]))
        recB.touchesBegan([t2], with: MockEvent([t1, t2]))

        t2.mockPhase = .moved
        t2.point = CGPoint(x: 40, y: 30)
        recB.touchesMoved([t2], with: MockEvent([t1, t2]))

        // Lifting t1 on A must not affect t2 on B.
        t1.mockPhase = .ended
        recA.touchesEnded([t1], with: MockEvent([t1, t2]))
        XCTAssertTrue(recA.idle)
        XCTAssertFalse(recB.idle)

        t2.mockPhase = .moved
        t2.point = CGPoint(x: 55, y: 35)
        recB.touchesMoved([t2], with: MockEvent([t2]))
        t2.mockPhase = .ended
        recB.touchesEnded([t2], with: MockEvent([t2]))
        XCTAssertTrue(recB.idle)

        XCTAssertEqual(events.map { "\($0.0):\($0.1):\($0.2)" }, [
            "2:down:2",
            "3:down:3",
            "3:move:3",
            "2:up:2",
            "3:move:3",
            "3:up:3",
        ])
    }

    func testTwoFingersOnSameNodeStayIndependentAndKeepPressSinglePointer() throws {
        let (p, _, a, _) = fixture()
        var events: [(UInt32, PointerKind, Int)] = []
        var presses: [UInt32] = []
        p.onPointer = { id, kind, sample in events.append((id, kind, sample.id)) }
        p.onPress = { id in presses.append(id) }
        let recA = try XCTUnwrap(a.gestureRecognizers?.first { $0 is PointerRecognizer } as? PointerRecognizer)

        let t1 = MockTouch(a, at: CGPoint(x: 20, y: 20))
        let t2 = MockTouch(a, at: CGPoint(x: 80, y: 20))
        recA.touchesBegan([t1], with: MockEvent([t1]))
        a.touchesBegan([t1], with: MockEvent([t1]))

        // Second finger lands on the same node: gets pointerId 3 and must not clobber t1's pressContact.
        recA.touchesBegan([t2], with: MockEvent([t1, t2]))
        a.touchesBegan([t2], with: MockEvent([t1, t2]))
        XCTAssertTrue(a.hasPressContact)

        // Lifting t2 fires pointerup for 3, keeps recognizer ready (not failed), and does not fire press.
        t2.mockPhase = .ended
        recA.touchesEnded([t2], with: MockEvent([t1, t2]))
        a.touchesEnded([t2], with: MockEvent([t1, t2]))
        XCTAssertEqual(presses, [])
        XCTAssertNotEqual(recA.state, .failed)
        XCTAssertFalse(recA.idle)

        // Lifting t1 fires pointerup for 2 and completes the single-pointer press once.
        t1.mockPhase = .ended
        recA.touchesEnded([t1], with: MockEvent([t1]))
        a.touchesEnded([t1], with: MockEvent([t1]))
        XCTAssertTrue(recA.idle)
        XCTAssertEqual(presses, [2])
        XCTAssertEqual(events.map { "\($0.0):\($0.1):\($0.2)" }, [
            "2:down:2",
            "2:down:3",
            "2:up:3",
            "2:up:2",
        ])
    }
}
#endif
