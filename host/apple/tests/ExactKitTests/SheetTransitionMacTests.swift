#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

final class SheetTransitionMacTests: XCTestCase {
    private func landFill(_ f: SheetFixture) {
        f.session.publishFillForTests(1, wireBatch([]), lease: f.session.runtime.completionLease)
        f.session.landFill()
    }

    func testModalRouteStaysHiddenUntilTheSessionIsIdle() throws {
        let f = try SheetFixture(page: SheetSurfaceMacTests.routePage)
        defer { f.close() }
        let field = try XCTUnwrap(f.node("page-field").field)
        XCTAssertTrue(f.window.makeFirstResponder(field))
        let responder = try XCTUnwrap(f.window.firstResponder)
        f.session.holdFillForTests()
        f.presenter.press(try f.node("open").id)
        let route = try f.node("modal")
        XCTAssertNil(f.window.attachedSheet)
        XCTAssertTrue(f.presenter.dialogs.entries.isEmpty)
        XCTAssertTrue(route.isHidden)
        XCTAssertTrue(route.window === f.window)
        XCTAssertTrue(f.window.firstResponder === responder)

        landFill(f)
        let sheet = try XCTUnwrap(f.window.attachedSheet)
        XCTAssertTrue(route.window === sheet)
        XCTAssertFalse(route.isHidden)
        XCTAssertTrue(try f.node("page-field").inert, "the page under the sheet")
        XCTAssertEqual(sheet.frame.width, 480)
        XCTAssertGreaterThan(sheet.frame.height, 300)
    }

    private static let commandPage = """
    component Proof
      state closes = 0
      action openAndFocus
        showModal("book")
        focus("title")
      action openAndClose
        showModal("book")
        close("book")
      action closed
        closes = closes + 1
      view
        column
          button testId="open-focus" press=openAndFocus
            text "Open and focus"
          button testId="open-close" press=openAndClose
            text "Open and close"
          text `${closes}` testId="status"
          dialog id="book" width=320 close=closed
            input placeholder="Author" autofocus=true width=240 height=24
            input id="title" testId="title" placeholder="Title" width=240 height=24
    """

    func testFocusFollowsAWaitingShowModal() throws {
        let f = try SheetFixture(page: Self.commandPage)
        defer { f.close() }
        f.session.holdFillForTests()
        f.presenter.press(try f.node("open-focus").id)
        XCTAssertTrue(f.presenter.dialogs.entries.isEmpty)
        XCTAssertNil(f.window.attachedSheet)

        landFill(f)
        f.session.drainFill()
        let sheet = try XCTUnwrap(f.window.attachedSheet)
        let title = try XCTUnwrap(f.node("title").field)
        XCTAssertTrue(f.presenter.dialogs.focusOwner(sheet) === title)
    }

    func testCloseFollowsAWaitingShowModal() throws {
        let f = try SheetFixture(page: Self.commandPage)
        defer { f.close() }
        f.session.holdFillForTests()
        f.presenter.press(try f.node("open-close").id)
        XCTAssertTrue(f.presenter.dialogs.entries.isEmpty)
        XCTAssertEqual(f.status, "0")

        landFill(f)
        f.settle()
        XCTAssertNil(f.window.attachedSheet)
        XCTAssertTrue(f.presenter.dialogs.entries.isEmpty)
        XCTAssertEqual(f.status, "1")
    }

    private final class WindowDelegate: NSObject, NSWindowDelegate {
        let willBegin: () -> Void
        init(_ willBegin: @escaping () -> Void) { self.willBegin = willBegin }
        func windowWillBeginSheet(_ notification: Notification) { willBegin() }
    }

    /// A presenter with no session in a window, and two dialogs on its page.
    private func twoDialogs() throws -> (Presenter, NSWindow, NodeView, NodeView) {
        _ = NSApplication.shared
        let p = Presenter()
        p.dialogs.painted = false
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 400),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view", "props": ["semanticTag": "dialog"]],
            ["op": "create", "id": 3, "kind": "view", "props": ["semanticTag": "dialog"]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 240, "h": 150],
            ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 200, "h": 100],
        ]))
        return (p, window, try XCTUnwrap(p.views[2]), try XCTUnwrap(p.views[3]))
    }

    func testAResetInsideASheetsArrivalTakesItDownWhenAppKitReturns() throws {
        let (p, window, first, second) = try twoDialogs()
        defer { p.dialogs.reset(); window.close() }
        var nested = false, pictured = false
        let delegate = WindowDelegate {
            nested = true
            p.dialogs.reset()
            pictured = first.window?.contentView?.subviews.contains { $0 is NSImageView } == true
        }
        window.delegate = delegate
        p.dialogs.show(first)
        withExtendedLifetime(delegate) { XCTAssertTrue(nested) }
        XCTAssertTrue(pictured, "the sheet keeps what it showed while it waits to end")
        XCTAssertNil(window.attachedSheet, "the sheet AppKit was bringing in has ended")
        XCTAssertTrue(p.dialogs.entries.isEmpty)
        XCTAssertTrue(first.window === window, "the dialog is back in the page")

        window.delegate = nil
        p.dialogs.show(second)
        XCTAssertTrue(second.window === window.attachedSheet)
    }

    func testADialogClosedAndShownAgainInOneBatchLeavesAndComesBack() throws {
        let (p, window, first, _) = try twoDialogs()
        defer { p.dialogs.reset(); window.close() }
        p.dialogs.show(first)
        let sheet = try XCTUnwrap(window.attachedSheet)
        p.onCommand = { _, _, _ in
            p.dialogs.close(first)
            XCTAssertTrue(window.attachedSheet === sheet, "its sheet leaves once the batch has committed")
            XCTAssertFalse(p.dialogs.isOpen(first), "and it is closed from here")
            p.dialogs.show(first)
        }
        defer { p.onCommand = nil }
        p.apply(wireBatch([["op": "command", "name": "again"]]))
        let again = try XCTUnwrap(window.attachedSheet)
        XCTAssertFalse(again === sheet)
        XCTAssertTrue(first.window === again)
    }

    func testWhatAWaitingCommandAsksAfterItsOwnSheetFollowsThatSheet() throws {
        let (p, window, first, second) = try twoDialogs()
        defer { p.dialogs.reset(); window.close() }
        var began = 0
        let observer = NotificationCenter.default.addObserver(forName: NSWindow.willBeginSheetNotification, object: nil, queue: nil) { _ in began += 1 }
        defer { NotificationCenter.default.removeObserver(observer) }
        p.onCommand = { _, _, _ in
            p.dialogs.show(first)
            // What the action asked after its `showModal`: another sheet, and that sheet's close.
            p.dialogs.afterArrivals {
                p.dialogs.show(second)
                p.dialogs.afterArrivals { p.dialogs.close(second) }
            }
        }
        defer { p.onCommand = nil }
        p.apply(wireBatch([["op": "command", "name": "open"]]))
        XCTAssertEqual(began, 2, "both sheets came")
        XCTAssertTrue(first.window === window.attachedSheet)
        XCTAssertNil(window.attachedSheet?.attachedSheet, "and the second went, closed after it arrived")
        XCTAssertFalse(p.dialogs.owns(second))
    }

    func testTwoSessionsSheetsOnOneWindowAttachInTheOrderAsked() throws {
        _ = NSApplication.shared
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 400),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        func pane(_ x: CGFloat) -> (Presenter, NodeView, NodeView) {
            let p = Presenter()
            p.dialogs.painted = false
            p.viewport.frame = NSRect(x: x, y: 0, width: 300, height: 400)
            window.contentView?.addSubview(p.viewport)
            p.apply(wireBatch([
                ["op": "create", "id": 1, "kind": "view"],
                ["op": "create", "id": 2, "kind": "view", "props": ["semanticTag": "dialog"]],
                ["op": "create", "id": 3, "kind": "view", "props": ["semanticTag": "dialog"]],
                ["op": "children", "id": 1, "ids": [2, 3]],
                ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 200, "h": 120],
                ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 180, "h": 100],
            ]))
            return (p, p.views[2]!, p.views[3]!)
        }
        let (a, a1, a2) = pane(0), (b, b1, _) = pane(300)
        defer { a.dialogs.reset(); b.dialogs.reset(); window.close() }
        // While AppKit brings the first session's sheet in, the second asks for one, and then the first again.
        var asked = false
        let delegate = WindowDelegate {
            guard !asked else { return }
            asked = true
            b.dialogs.show(b1)
            a.dialogs.show(a2)
        }
        window.delegate = delegate
        a.dialogs.show(a1)
        withExtendedLifetime(delegate) { XCTAssertTrue(asked) }
        let first = try XCTUnwrap(window.attachedSheet), second = try XCTUnwrap(first.attachedSheet)
        let third = try XCTUnwrap(second.attachedSheet)
        XCTAssertTrue(a1.window === first)
        XCTAssertTrue(b1.window === second, "asked for second, it stands second")
        XCTAssertTrue(a2.window === third)
    }

    func testBatchAndReentrantBatchAttachTheirSheetsInOrder() throws {
        let (p, window, first, second) = try twoDialogs()
        defer { p.dialogs.reset(); window.close() }
        p.onCommand = { name, _, _ in
            let dialog = name == "first" ? first : second
            p.dialogs.show(dialog)
            XCTAssertFalse(p.dialogs.owns(dialog))
            if name == "first" { XCTAssertNil(window.attachedSheet) }
        }
        defer { p.onCommand = nil }
        var nested = false
        let delegate = WindowDelegate {
            nested = true
            p.apply(wireBatch([["op": "command", "name": "second"]]))
            XCTAssertFalse(p.dialogs.owns(second))
        }
        window.delegate = delegate
        p.apply(wireBatch([["op": "command", "name": "first"]]))
        withExtendedLifetime(delegate) { XCTAssertTrue(nested) }
        let firstSheet = try XCTUnwrap(window.attachedSheet)
        let secondSheet = try XCTUnwrap(firstSheet.attachedSheet)
        XCTAssertTrue(first.window === firstSheet)
        XCTAssertTrue(second.window === secondSheet)
    }
}

extension SplitMacTests {
    /// LLP 1115.002 D7.5: until its sheet arrives a modal route changes nothing a person can see or use, the
    /// split's list beside the detail included.
    func testTheListsFieldKeepsTheKeyboardWhileASheetWaitsToArrive() throws {
        let source = replacing(#"list testId="books" flex=1 min-height=0"#, with: [
            #"input testId="list-field" width=200 height=24"#, #"list testId="books" flex=1 min-height=0"#,
        ], in: app(tabs: false))
        let session = try boot(tabs: false, size: CGSize(width: 900, height: 500), source: source)
        _ = compose(ExactView(session: session), width: 900, sidebar: false)
        let window = try XCTUnwrap(self.window)
        session.presenter.press(try node("row-a").id)
        settle("the detail") { session.presenter.navigationHost.split.shown?.detail != nil }
        let field = try XCTUnwrap(try node("list-field").field)
        XCTAssertTrue(window.makeFirstResponder(field))
        let editor = try XCTUnwrap(window.firstResponder)

        session.holdFillForTests()
        session.presenter.press(try node("add-book").id)
        XCTAssertNil(window.attachedSheet)
        XCTAssertTrue(window.firstResponder === editor, "the list's field still holds the keyboard")
        XCTAssertFalse(try node("list-field").inert)

        session.publishFillForTests(1, wireBatch([]), lease: session.runtime.completionLease)
        session.landFill()
        settle("the sheet") { window.attachedSheet != nil }
        XCTAssertTrue(try node("list-field").inert, "the list is under the sheet")
    }
}
#endif
