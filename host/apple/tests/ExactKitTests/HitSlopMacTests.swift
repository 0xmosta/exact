#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// `-exact-hit-slop` (Charlie, 2026-11-10) on AppKit, whose own walk refuses
/// a point outside a view's frame: a small button takes a click past its
/// box, its frame unmoved; a sibling painted over the slop keeps its own
/// clicks; an `overflow` ancestor, or the button's own, clips it.
final class HitSlopMacTests: XCTestCase {
    private var window: NSWindow!
    override func tearDown() { window?.close(); window = nil }

    private let slop: [String: Any] = ["hit_slop_top": 10, "hit_slop_right": 10, "hit_slop_bottom": 10, "hit_slop_left": 10]

    /// A screen (1) holding a box (4) that holds a 24-point button (2) and,
    /// after it, a sibling (3) whose box starts 6 points past its right edge.
    private func presenter(_ button: [String: Any], clip: Bool = false) -> (Presenter, (CGFloat, CGFloat) -> NSView?) {
        _ = NSApplication.shared
        let p = Presenter()
        p.viewport.frame = NSRect(x: 0, y: 0, width: 400, height: 400)
        let holder: [String: Any] = clip ? ["overflow_x": "hidden", "overflow_y": "hidden"] : [:]
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 4, "kind": "view", "style": holder],
            ["op": "create", "id": 2, "kind": "view", "handlers": ["press"], "style": button],
            ["op": "create", "id": 3, "kind": "view", "handlers": ["press"]],
            ["op": "children", "id": 4, "ids": [2, 3]], ["op": "children", "id": 1, "ids": [4]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 400.0, "h": 400.0],
            ["op": "frame", "id": 4, "x": 100.0, "y": 100.0, "w": 100.0, "h": 24.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 24.0, "h": 24.0],
            ["op": "frame", "id": 3, "x": 30.0, "y": 0.0, "w": 40.0, "h": 24.0],
        ]))
        let root = p.views[1]!
        return (p, { x, y in root.hitTest(root.superview!.convert(NSPoint(x: x, y: y), from: root)) })
    }

    func testASlopTakesClicksPastTheBoxAndMovesNothing() throws {
        let (p, at) = presenter(slop)
        let button = try XCTUnwrap(p.views[2])
        XCTAssertEqual(button.frame, NSRect(x: 0, y: 0, width: 24, height: 24), "layout never sees the slop")
        for (x, y) in [(95.0, 112.0), (112.0, 92.0), (112.0, 132.0), (127.0, 112.0)] as [(CGFloat, CGFloat)] {
            XCTAssertTrue(at(x, y) === button, "in the slop: \(x), \(y)")
        }
        XCTAssertTrue(at(112, 112) === button, "its box")
        XCTAssertFalse(at(88, 112) === button, "past the slop")
        XCTAssertTrue(at(132, 112) === p.views[3], "the sibling paints over the slop where their boxes meet")
        let (plain, plainAt) = presenter([:])
        XCTAssertFalse(plainAt(95, 112) === plain.views[2], "no slop, no click")
    }

    func testAClipCutsTheSlop() throws {
        let (clipped, at) = presenter(slop, clip: true)
        XCTAssertFalse(at(95, 112) === clipped.views[2], "outside the clipping parent")
        XCTAssertTrue(at(127, 112) === clipped.views[2], "inside it")
        var own = slop
        own["overflow_x"] = "hidden"; own["overflow_y"] = "hidden"
        let (p, ownAt) = presenter(own)
        XCTAssertFalse(ownAt(95, 112) === p.views[2], "its own overflow clips its slop")
    }

    /// A row drawn as a push button (`FormRowsMac.swift`) is hit on its bezel,
    /// 150 by 24 in a row 500 by 44, so its slop is measured from the bezel.
    /// The row's own clip cuts both, and a bezel that ends past its row is hit
    /// there too. Each click is a mouse down and up sent through the application.
    func testARowBezelsSlopTakesClicksPastTheBezel() throws {
        _ = NSApplication.shared
        let p = Presenter()
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 560, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        clicksArriveAsInTheKeyWindow()
        let row: [String: Any] = ["appearance": "auto", "padding_left": 12.0, "padding_top": 10.0, "padding_bottom": 10.0]
        let four: [String: Any] = ["hit_slop_top": 4, "hit_slop_right": 4, "hit_slop_bottom": 4, "hit_slop_left": 4]
        // A ground (6) under a row with 4 points of slop (2) and a row with none (4).
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 6, "kind": "view", "handlers": ["press"]],
            ["op": "create", "id": 2, "kind": "button", "handlers": ["press"], "style": row.merging(four) { $1 }],
            ["op": "create", "id": 3, "kind": "text", "props": ["text": "Remove from Library"]],
            ["op": "create", "id": 4, "kind": "button", "handlers": ["press"], "style": row],
            ["op": "create", "id": 5, "kind": "text", "props": ["text": "Remove from Library"]],
            ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 4, "ids": [5]],
            ["op": "children", "id": 1, "ids": [6, 2, 4]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 560.0, "h": 200.0],
            ["op": "frame", "id": 6, "x": 0.0, "y": 0.0, "w": 560.0, "h": 200.0],
            ["op": "frame", "id": 2, "x": 20.0, "y": 20.0, "w": 500.0, "h": 44.0], contentOp(2, 500, 44, padding: [10, 0, 10, 12]),
            ["op": "frame", "id": 3, "x": 12.0, "y": 14.0, "w": 126.0, "h": 16.0],
            ["op": "frame", "id": 4, "x": 20.0, "y": 100.0, "w": 500.0, "h": 44.0], contentOp(4, 500, 44, padding: [10, 0, 10, 12]),
            ["op": "frame", "id": 5, "x": 12.0, "y": 14.0, "w": 126.0, "h": 16.0],
        ]))
        window.orderFrontRegardless()
        let slopped = try XCTUnwrap(p.views[2]), plain = try XCTUnwrap(p.views[4])
        slopped.layoutSubtreeIfNeeded(); plain.layoutSubtreeIfNeeded()
        XCTAssertEqual(slopped.rowBezelRect, NSRect(x: 0, y: 10, width: 150, height: 24))
        XCTAssertEqual(plain.rowBezelRect, slopped.rowBezelRect)
        var pressed: [UInt32] = []
        p.onPress = { pressed.append($0) }
        /// The press a click on `node` makes, down and up at points of the node.
        func click(_ node: NodeView, _ down: NSPoint, releasedAt up: NSPoint? = nil) -> [UInt32] {
            func event(_ type: NSEvent.EventType, _ at: NSPoint) -> NSEvent {
                NSEvent.mouseEvent(with: type, location: node.convert(at, to: nil), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                   windowNumber: window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0)!
            }
            pressed = []
            NSApp.sendEvent(event(.leftMouseDown, down))
            NSApp.sendEvent(event(.leftMouseUp, up ?? down))
            return pressed
        }
        for (x, y) in [(152.0, 22.0), (-2.0, 22.0), (75.0, 8.0), (75.0, 36.0)] as [(CGFloat, CGFloat)] {
            XCTAssertEqual(click(slopped, NSPoint(x: x, y: y)), [2], "2 points outside the bezel, in the slop: \(x), \(y)")
        }
        XCTAssertEqual(click(slopped, NSPoint(x: 75, y: 22)), [2], "its bezel")
        for (x, y) in [(156.0, 22.0), (-6.0, 22.0), (75.0, 4.0), (75.0, 40.0)] as [(CGFloat, CGFloat)] {
            XCTAssertEqual(click(slopped, NSPoint(x: x, y: y)), [6], "past the slop, what lies behind: \(x), \(y)")
        }
        XCTAssertEqual(click(slopped, NSPoint(x: 75, y: 22), releasedAt: NSPoint(x: 152, y: 22)), [2], "a release in the slop is the click")
        XCTAssertEqual(click(slopped, NSPoint(x: 152, y: 22), releasedAt: NSPoint(x: 156, y: 22)), [], "a release past the slop is none")
        XCTAssertEqual(click(plain, NSPoint(x: 75, y: 22)), [4])
        XCTAssertEqual(click(plain, NSPoint(x: 152, y: 22)), [6], "no slop: between the bezel and the row's frame is what lies behind")
        XCTAssertEqual(click(plain, NSPoint(x: 75, y: 8)), [6])
        XCTAssertEqual(click(plain, NSPoint(x: 75, y: 22), releasedAt: NSPoint(x: 152, y: 22)), [], "no slop: a release off the bezel is no click")
        // A row that clips its overflow keeps the slop inside its box and loses what is past it.
        let clipped = row.merging(four) { $1 }.merging(["overflow_x": "hidden", "overflow_y": "hidden"]) { $1 }
        p.apply(wireBatch([["op": "style", "id": 2, "style": clipped]]))
        slopped.layoutSubtreeIfNeeded()
        XCTAssertEqual(slopped.rowBezelRect, plain.rowBezelRect)
        XCTAssertEqual(click(slopped, NSPoint(x: 152, y: 22)), [2], "inside the row's own clip")
        XCTAssertEqual(click(slopped, NSPoint(x: 156, y: 22)), [6], "past the slop")
        XCTAssertEqual(click(slopped, NSPoint(x: -2, y: 22)), [6], "outside the clip")
        // Rows as wide as their titles: each bezel ends 12 points past its row.
        p.apply(wireBatch([
            ["op": "style", "id": 2, "style": row.merging(four) { $1 }],
            ["op": "frame", "id": 2, "x": 20.0, "y": 20.0, "w": 138.0, "h": 44.0], contentOp(2, 138, 44, padding: [10, 0, 10, 12]),
            ["op": "frame", "id": 4, "x": 20.0, "y": 100.0, "w": 138.0, "h": 44.0], contentOp(4, 138, 44, padding: [10, 0, 10, 12]),
        ]))
        slopped.layoutSubtreeIfNeeded(); plain.layoutSubtreeIfNeeded()
        XCTAssertEqual(slopped.rowBezelRect, NSRect(x: 0, y: 10, width: 150, height: 24))
        XCTAssertEqual(plain.rowBezelRect, slopped.rowBezelRect)
        XCTAssertEqual(click(slopped, NSPoint(x: 152, y: 22)), [2], "the slop of a bezel that ends past its row")
        XCTAssertEqual(click(slopped, NSPoint(x: 156, y: 22)), [6])
        XCTAssertEqual(click(plain, NSPoint(x: 145, y: 22)), [4], "the bezel past its row is the button still")
        XCTAssertEqual(click(plain, NSPoint(x: 152, y: 22)), [6])
        p.apply(wireBatch([["op": "style", "id": 2, "style": clipped]]))
        slopped.layoutSubtreeIfNeeded()
        XCTAssertEqual(slopped.rowBezelRect, plain.rowBezelRect)
        XCTAssertEqual(click(slopped, NSPoint(x: 145, y: 22)), [6], "a row that clips its overflow cuts its bezel's hit at its edge")
    }
}
#endif
