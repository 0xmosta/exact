#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactCollections

final class ReorderGroupIOSTests: XCTestCase {
    override class func setUp() { super.setUp(); ExactCollections.install() } // LLP 1047.001 D10
    private var window: UIWindow?
    override func tearDown() { window?.isHidden = true; window = nil; super.tearDown() }

    private final class Key: UIKey {
        var text = " "
        var code = UIKeyboardHIDUsage.keyboardSpacebar
        override var characters: String { text }
        override var charactersIgnoringModifiers: String { text }
        override var keyCode: UIKeyboardHIDUsage { code }
        override var modifierFlags: UIKeyModifierFlags { [] }
    }
    private final class Press: UIPress {
        let value = Key()
        override var key: UIKey? { value }
    }
    private func key(_ text: String, _ code: UIKeyboardHIDUsage, at node: NodeView) {
        let press = Press()
        press.value.text = text; press.value.code = code
        node.pressesBegan([press], with: nil)
        node.pressesEnded([press], with: nil)
    }

    private func fixture(_ calls: ReorderGroupRecorder, nested: Bool = false, gripLabel: String? = "Reorder", gripTestID: String? = "grip") -> (Presenter, NodeView) {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 300)
        p.reorderHost!.groupCalls = calls
        var gripProps = ["reorderFor": "col-a"]
        gripProps["testId"] = gripTestID
        gripProps["accessibilityLabel"] = gripLabel
        let entry = { (list: Int, wrapper: Int, root: Int) -> [String: Any] in
            ["view": list, "revision": 1, "scrollSequence": 0, "count": 1, "totalExtent": 40,
             "rows": [["view": wrapper, "root": root, "epoch": 7]], "correction": NSNull()]
        }
        p.apply(wireBatch([
            ["op": "collections", "items": [entry(1, 2, 3), entry(5, 6, 7)]],
            ["op": "create", "id": 9, "kind": "view", "style": nested ? ["overflow_y": "scroll"] : [:]],
            ["op": "create", "id": 1, "kind": "list", "props": ["id": "col-a", "reorderGroup": "cards"], "style": ["overflow_y": "scroll"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "create", "id": 3, "kind": "view", "props": gripProps],
            ["op": "create", "id": 4, "kind": "text", "props": ["text": "≡"]],
            ["op": "create", "id": 5, "kind": "list", "props": ["id": "col-b", "reorderGroup": "cards"], "style": ["overflow_y": "scroll"]],
            ["op": "create", "id": 6, "kind": "view"],
            ["op": "create", "id": 7, "kind": "view", "props": ["reorderFor": "col-b"]],
            ["op": "children", "id": 9, "ids": [1, 5]],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "children", "id": 2, "ids": [3]],
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 5, "ids": [6]],
            ["op": "children", "id": 6, "ids": [7]],
            ["op": "roots", "ids": [9]],
            ["op": "frame", "id": 9, "x": 0.0, "y": 0.0, "w": 400.0, "h": 200.0],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 150.0, "h": 200.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 150.0, "h": 40.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 0.0, "w": 150.0, "h": 40.0],
            ["op": "frame", "id": 4, "x": 10.0, "y": 10.0, "w": 100.0, "h": 20.0],
            ["op": "frame", "id": 5, "x": 200.0, "y": 0.0, "w": 150.0, "h": 200.0],
            ["op": "frame", "id": 6, "x": 0.0, "y": 0.0, "w": 150.0, "h": 40.0],
            ["op": "frame", "id": 7, "x": 0.0, "y": 0.0, "w": 150.0, "h": 40.0],
            ["op": "content", "id": 1, "w": 150.0, "h": 200.0],
            ["op": "content", "id": 5, "w": 150.0, "h": 200.0]
        ]))
        let window = UIWindow(frame: p.viewport.frame)
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        self.window = window
        return (p, p.views[3]!)
    }

    /// At its last pixel read back a ULP off the grid's value (UIKit hands
    /// 5/3 back as 1.6666666666666665), a scroller can scroll no further
    /// toward that edge, so autoscroll passes to its ancestor (PixelGrid.same;
    /// Astra's audit on the smooth-correction livelock).
    func testAScrollerAtItsLastPixelReadBackOffTheGridCannotScrollOn() throws {
        let (p, _) = fixture(ReorderGroupRecorder(), nested: true)
        let inner = try XCTUnwrap(p.views[1]?.scroll)
        inner.traitOverrides.displayScale = 3
        inner.updateTraitsIfNeeded()
        inner.contentInsetAdjustmentBehavior = .never
        inner.contentInset = .zero
        // A grid offset UIKit reads back off the grid (the precondition, shown here), made the last one.
        var last: CGFloat?
        for k in 1...600 {
            let y = CGFloat(k) / 3 // (100 + k/3 is handed back exactly on this simulator; 5/3 is not)
            inner.contentSize.height = inner.bounds.height + y
            inner.contentOffset.y = PixelGrid.offset(CGPoint(x: 0, y: y), in: inner).y
            if inner.contentOffset.y != PixelGrid.offset(CGPoint(x: 0, y: y), in: inner).y { last = y; break }
        }
        guard let y = last else { throw XCTSkip("this display hands every grid offset back exactly at 3x: nothing to drive") }
        let candidate = ReorderScroller(scroll: inner, vertical: true, rect: .zero)
        XCTAssertFalse(candidate.canScroll(toward: 1), "at its last pixel (\(y), read back \(inner.contentOffset.y))")
        XCTAssertTrue(candidate.canScroll(toward: -1))
        window?.isHidden = true
    }

    func testTheFingerCanEnterTheDestinationByFivePoints() throws {
        let calls = ReorderGroupRecorder()
        let (presenter, grip) = fixture(calls)
        let hold = try XCTUnwrap(ReorderGroupHold(grip, point: CGPoint(x: 140, y: 20), ghost: true))
        XCTAssertTrue(hold.move(CGPoint(x: 205, y: 20)))
        XCTAssertEqual(calls.log.last, "into 5")
        XCTAssertTrue(presenter.reorderHost?.group === hold)
        hold.cancel()
    }

    func testAutoscrollPassesAFractionalInnerLimitToItsAncestor() throws {
        for scale in [2, 3] as [CGFloat] {
            let (p, grip) = fixture(ReorderGroupRecorder(), nested: true)
            let inner = try XCTUnwrap(p.views[1]?.scroll), outer = try XCTUnwrap(p.views[9]?.scroll)
            for scroll in [inner, outer] {
                scroll.traitOverrides.displayScale = scale
                scroll.updateTraitsIfNeeded()
                XCTAssertEqual(scroll.traitCollection.displayScale, scale)
                scroll.contentInsetAdjustmentBehavior = .never
                scroll.contentInset.bottom = 0.3
            }
            inner.contentSize.height = 300
            outer.contentSize.height = 400
            inner.contentOffset.y = 100
            let candidate = ReorderScroller(scroll: inner, vertical: true, rect: .zero)
            XCTAssertFalse(candidate.canScroll(toward: 1), "the last reachable pixel is 100 at both scales")
            XCTAssertFalse(candidate.scroll(by: 10), "a snapped-away request did not move")
            let hold = try XCTUnwrap(ReorderGroupHold(grip, point: CGPoint(x: 75, y: 190), ghost: false))
            XCTAssertTrue(hold.move(CGPoint(x: 75, y: 190)))
            let deadline = Date(timeIntervalSinceNow: 1)
            while outer.contentOffset.y == 0 && Date() < deadline {
                RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.05))
            }
            XCTAssertGreaterThan(outer.contentOffset.y, 0, "the eligible ancestor must autoscroll")
            XCTAssertEqual(inner.contentOffset.y, 100, accuracy: 1e-6)
            hold.cancel()
            window?.isHidden = true
        }
    }

    func testAGroupedGripIsASequentialHardwareKeyboardStop() throws {
        let (p, grip) = fixture(ReorderGroupRecorder())
        XCTAssertTrue(grip.canBecomeFirstResponder)
        XCTAssertTrue(p.moveFocus(backward: false))
        XCTAssertTrue(grip.isFirstResponder)
    }

    func testAGroupedBoxGripIsOneAccessibilityButton() throws {
        guard Presenter.axRuntimeLoaded else { throw missing("accessibility", "read the reorder grip's UIKit accessibility tree") }
        let calls = ReorderGroupRecorder()
        calls.hold = false
        let (p, grip) = fixture(calls)
        let elements = try XCTUnwrap(p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]])
        let matches = elements.filter { $0["testId"] as? String == "grip" }
        XCTAssertEqual(matches.count, 1)
        let element = try XCTUnwrap(matches.first)
        XCTAssertEqual(element["role"] as? String, "button")
        XCTAssertEqual(element["name"] as? String, "Reorder")
        XCTAssertFalse(elements.contains { $0["name"] as? String == "≡" })
        XCTAssertTrue(grip.isAccessibilityElement)
        XCTAssertTrue(grip.accessibilityTraits.contains(.button))
        XCTAssertEqual(grip.accessibilityLabel, "Reorder")

        let moves = ["Move earlier", "Move later", "Move to previous list", "Move to next list"]
        XCTAssertEqual(element["actions"] as? [String], moves)
        let actions = try XCTUnwrap(grip.accessibilityCustomActions)
        XCTAssertEqual(actions.map(\.name), moves)
        let later = try XCTUnwrap(actions.first { $0.name == "Move later" })
        XCTAssertEqual(later.actionHandler?(later), true)
        XCTAssertEqual(calls.log, ["begin 3", "step 2", "drop", "finish"])

        p.views[7]?.handlers = ["press"]
        p.apply(wireBatch([
            ["op": "props", "id": 7, "set": ["id": "reset", "accessibilityLabel": "Reset"]],
            ["op": "props", "id": 4, "set": ["id": "caption", "text": "Reorder cards"]],
            ["op": "props", "id": 3, "set": ["accessibilityLabelledBy": "caption", "accessibilityActions": "reset"]]
        ]))
        XCTAssertEqual(grip.accessibilityLabel, "Reorder cards")
        XCTAssertEqual(grip.accessibilityCustomActions?.map(\.name), moves + ["Reset"])
        p.apply(wireBatch([["op": "props", "id": 4, "set": ["text": "Move this card"]]]))
        XCTAssertEqual(grip.accessibilityLabel, "Move this card")

        p.apply(wireBatch([
            ["op": "props", "id": 3, "clear": ["accessibilityLabel", "accessibilityLabelledBy"]],
            ["op": "create", "id": 8, "kind": "image", "props": ["imageSource": "symbol:sf/square.and.arrow.up", "symbolName": "square.and.arrow.up"], "style": ["font_size": 17]],
            ["op": "children", "id": 3, "ids": [8]]
        ]))
        let share = try XCTUnwrap(UIImage(systemName: "square.and.arrow.up")?.accessibilityLabel)
        XCTAssertEqual(grip.accessibilityLabel, share)
    }

    func testAGroupedBoxGripFollowsItsHandlersAndListGroup() {
        let (p, grip) = fixture(ReorderGroupRecorder(), gripLabel: nil)
        XCTAssertTrue(grip.accessibilityTraits.contains(.button))
        XCTAssertEqual(grip.accessibilityLabel, "≡")
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["accessibilityDisabled": "true"]]]))
        XCTAssertTrue(grip.accessibilityTraits.contains(.notEnabled))
        grip.handlers = ["press"]
        XCTAssertFalse(grip.isAccessibilityElement)
        XCTAssertFalse(grip.accessibilityTraits.contains(.button))
        grip.handlers = []
        XCTAssertTrue(grip.isAccessibilityElement)
        XCTAssertTrue(grip.accessibilityTraits.contains(.button))

        p.apply(wireBatch([["op": "props", "id": 1, "clear": ["reorderGroup"]]]))
        XCTAssertFalse(grip.isAccessibilityElement)
        XCTAssertFalse(grip.accessibilityTraits.contains(.button))
        XCTAssertNil(grip.accessibilityCustomActions)
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["reorderGroup": "cards"]]]))
        XCTAssertTrue(grip.isAccessibilityElement)
        XCTAssertTrue(grip.accessibilityTraits.contains(.button))

        p.apply(wireBatch([["op": "props", "id": 3, "set": ["accessibilityRole": "img", "accessibilityLabel": "Reorder"]]]))
        XCTAssertTrue(grip.isAccessibilityElement)
        XCTAssertTrue(grip.accessibilityTraits.contains(.image))
        XCTAssertFalse(grip.accessibilityTraits.contains(.button))
    }

    func testAnUnlabelledBoxGripLosesItsNameWhenItBecomesAProgressBar() {
        let (p, grip) = fixture(ReorderGroupRecorder(), gripLabel: nil, gripTestID: nil)
        XCTAssertEqual(grip.accessibilityLabel, "≡")
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["accessibilityRole": "progressbar", "accessibilityValueNow": "50"]]]))
        XCTAssertTrue(grip.isAccessibilityElement)
        XCTAssertNotNil(grip.accessibilityValue)
        XCTAssertNotEqual(grip.accessibilityLabel, "≡")
    }

    func testHardwareKeysLiftMoveAndDropWithoutAGhost() throws {
        let calls = ReorderGroupRecorder(); calls.hold = false
        let (p, grip) = fixture(calls)
        grip.applyProps(set: ["tabIndex": "0"], clear: [])
        XCTAssertTrue(grip.becomeFirstResponder())
        key(" ", .keyboardSpacebar, at: grip)
        XCTAssertEqual(calls.log, ["begin 3"])
        XCTAssertNil(p.reorderHost!.group?.ghost)
        key(UIKeyCommand.inputUpArrow, .keyboardUpArrow, at: grip)
        key(UIKeyCommand.inputDownArrow, .keyboardDownArrow, at: grip)
        key(UIKeyCommand.inputLeftArrow, .keyboardLeftArrow, at: grip)
        key(UIKeyCommand.inputRightArrow, .keyboardRightArrow, at: grip)
        key("\r", .keyboardReturnOrEnter, at: grip)
        XCTAssertEqual(calls.log, ["begin 3", "step 1", "step 2", "step 3", "step 4", "drop", "finish"])
        XCTAssertNil(p.reorderHost!.group)
        XCTAssertTrue(p.views[7]?.isFirstResponder == true, "the landed grip keeps the keyboard")
    }

    func testTheListIdCancelsItsKeyboardReorder() throws {
        let calls = ReorderGroupRecorder(), (p, grip) = fixture(calls)
        p.views[1]?.applyProps(set: ["id": "backlog"], clear: [])
        grip.applyProps(set: ["tabIndex": "0"], clear: [])
        XCTAssertTrue(grip.becomeFirstResponder())
        key(" ", .keyboardSpacebar, at: grip)
        p.reorders.cancel("done")
        XCTAssertTrue(p.reorders.groupActive)
        p.reorders.cancel("backlog")
        XCTAssertNil(p.reorderHost!.group)
        p.reorders.cancel("backlog")
        XCTAssertEqual(calls.log, ["begin 3", "cancel", "finish"])
    }

    func testEscapeCancelsAndAnAuthoredKeyHandlerKeepsItsKeys() throws {
        let calls = ReorderGroupRecorder(), (p, grip) = fixture(calls)
        grip.applyProps(set: ["tabIndex": "0"], clear: [])
        XCTAssertTrue(grip.becomeFirstResponder())
        key(" ", .keyboardSpacebar, at: grip)
        key(UIKeyCommand.inputEscape, .keyboardEscape, at: grip)
        XCTAssertEqual(calls.log, ["begin 3", "cancel", "finish"])
        XCTAssertNil(p.reorderHost!.group)
        calls.log = []
        grip.handlers = ["key"]
        var heard: [UInt32] = []
        p.onKey = { id, _ in heard.append(id) }
        key(" ", .keyboardSpacebar, at: grip)
        XCTAssertEqual(heard, [3])
        XCTAssertTrue(calls.log.isEmpty)
    }
}
#endif
