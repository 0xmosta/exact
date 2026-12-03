#if os(iOS)
@testable import ExactKit
import UIKit
import XCTest

/// LLP 1131: a row of controls over a page's scroller is its control bar. What the row holds is read as
/// layout has it, and the bar's lift and registration end with its node or its sibling's.
@MainActor
final class ControlBarsIOSTests: XCTestCase {
    private var window: UIWindow?

    override func tearDown() {
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    /// A closed `dialog` or popover is no part of its row (LLP 1131 D1): the batch that mounts one holding an
    /// image beside the row's button leaves the row a bar, though the menus hide it only after the edges are
    /// reached.
    func testAClosedDialogMountedIntoABarLeavesItABar() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "a control bar is found for a scroller in a window") }
        guard #available(iOS 26.0, *) else { throw XCTSkip("control bars are iOS 26's, where UIKit draws the edge effect over them") }
        for (kind, props) in [("dialog", ["id": "confirm", "semanticTag": "dialog"]), ("popover", ["id": "more", "popover": "auto"])] {
            let p = page(in: scene)
            let row = try view(p, 2), column = try view(p, 4), list = try view(p, 5)
            XCTAssertTrue(row.bandOver === column, "the row is a bar over the column")
            XCTAssertEqual(list.pageBand.top, 50, "and the list runs under it")
            p.apply(wireBatch([
                ["op": "create", "id": 6, "kind": "view", "props": props],
                ["op": "create", "id": 7, "kind": "image"],
                ["op": "children", "id": 6, "ids": [7]],
                ["op": "children", "id": 2, "ids": [3, 6]],
            ]))
            let closed = try view(p, 6)
            XCTAssertTrue(closed.superview === row.container && closed.isHidden && !p.menus.isLaidOut(closed), "the \(kind) is in the row, closed")
            XCTAssertTrue(row.bandOver === column, "the row is still a bar in the batch that mounts the \(kind)")
            XCTAssertEqual(list.pageBand.top, 50, "\(kind): and the list still runs under it")
        }
    }

    /// A bar's node that is parked for another row (`NodePool`) or destroyed is no bar at once, and a bar whose
    /// lifted sibling goes the same way is lifted over nothing: no reach pass has to come first, and one that
    /// keeps an unsettled route's bands as last read finds neither view in them.
    func testABarsLiftEndsWithItsNodeAndItsSiblings() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "a control bar is found for a scroller in a window") }
        guard #available(iOS 26.0, *) else { throw XCTSkip("control bars are iOS 26's, where UIKit draws the edge effect over them") }
        for leave in ["parked", "destroyed"] {
            let leaving = { (v: NodeView) in leave == "parked" ? v.recycle() : v.forget() }
            // The bar goes
            var p = page(in: scene)
            var row = try view(p, 2), column = try view(p, 4)
            var viewport = try XCTUnwrap(p.viewport as? Viewport)
            XCTAssertTrue(row.bandOver === column && viewport.controlBars[ObjectIdentifier(row)] != nil, "the row is a bar over the column")
            XCTAssertGreaterThan(row.paintZPosition, column.paintZPosition)
            XCTAssertNotNil(viewport.edgeBars[ObjectIdentifier(row)], "with UIKit's edge effect")
            let read = Presenter.Bands(band: UIEdgeInsets(top: 50, left: 0, bottom: 0, right: 0), top: [(row, column)], bottom: [])
            p.routeBandsRead[5] = read
            p.release(row.id, leaving)
            XCTAssertNil(row.bandOver, "\(leave): the bar's view is lifted over nothing")
            XCTAssertEqual(row.paintZPosition, column.paintZPosition, "\(leave): and is back at its own place")
            XCTAssertNil(viewport.controlBars[ObjectIdentifier(row)], "\(leave): and is no bar")
            XCTAssertNil(viewport.edgeBars[ObjectIdentifier(row)], "\(leave): nor holds an edge effect")
            XCTAssertNil(p.routeBandsRead[5], "\(leave): nor do the bands a route holds name it")
            // Its sibling goes
            p = page(in: scene)
            row = try view(p, 2); column = try view(p, 4)
            viewport = try XCTUnwrap(p.viewport as? Viewport)
            XCTAssertTrue(row.bandOver === column)
            p.routeBandsRead[5] = Presenter.Bands(band: read.band, top: [(row, column)], bottom: [])
            p.release(column.id, leaving)
            XCTAssertNil(row.bandOver, "\(leave): the bar is lifted over no view that is another node's now")
            XCTAssertEqual(row.paintZPosition, column.paintZPosition, "\(leave): and is back at its own place beside it")
            XCTAssertNil(p.routeBandsRead[5], "\(leave): nor do the bands a route holds name its sibling")
        }
    }

    /// A presenter of its own in a scene window, 300 by 400: a page (1) holding a 50-point row (2) with a
    /// button (3), then a column (4) that takes the rest and holds a scroller (5).
    private func page(in scene: UIWindowScene) -> Presenter {
        window?.isHidden = true
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 300, height: 400)
        window.makeKeyAndVisible()
        self.window = window
        let p = Presenter()
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "create", "id": 3, "kind": "button", "handlers": ["press"]],
            ["op": "create", "id": 4, "kind": "view", "props": ["flexGrows": "true"]],
            ["op": "create", "id": 5, "kind": "view", "style": ["overflow_y": "auto"]],
            ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 4, "ids": [5]],
            ["op": "children", "id": 1, "ids": [2, 4]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 400.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 300.0, "h": 50.0],
            ["op": "frame", "id": 3, "x": 10.0, "y": 5.0, "w": 60.0, "h": 40.0],
            ["op": "frame", "id": 4, "x": 0.0, "y": 50.0, "w": 300.0, "h": 350.0],
            ["op": "frame", "id": 5, "x": 0.0, "y": 0.0, "w": 300.0, "h": 350.0],
            ["op": "content", "id": 5, "w": 300.0, "h": 2000.0],
        ]))
        return p
    }

    private func view(_ p: Presenter, _ id: UInt32) throws -> NodeView { try XCTUnwrap(p.views[id], "node \(id)") }
}
#endif
