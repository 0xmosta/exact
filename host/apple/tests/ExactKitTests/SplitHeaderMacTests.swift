// @ref LLP 1115.002 D2 — the header beside the window's, in a window that shows a list beside its detail: the
// bar takes its buttons, and one `visibility` hides whole leaves the pane with them and is no item.
#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

extension SplitMacTests {
    func testAButtonVisibilityHidesInTheHeaderBesideTheWindowsIsNoItemAndKeepsNoBox() throws {
        let session = try boot(tabs: true, size: CGSize(width: 1100, height: 500))
        _ = compose(ExactView(session: session), width: 1100, sidebar: true)
        session.presenter.press(try node("row-a").id)
        let p = session.presenter, button = try node("notes-a")
        let ids = [button.id] + button.childNodes.map(\.id)
        let item = "exact.command.\(button.id)"
        func hasItem() -> Bool { window?.toolbar?.items.contains { $0.itemIdentifier.rawValue == item } == true }
        func setVisibility(_ visibility: String) {
            p.apply(wireBatch(ids.map { ["op": "style", "id": $0, "style": ["visibility": visibility]] }))
        }

        XCTAssertTrue(hasItem())
        setVisibility("hidden")
        XCTAssertFalse(hasItem())
        XCTAssertFalse(p.toolbar.contains(button))
        XCTAssertTrue(button.isHidden)
        XCTAssertTrue(button.isAccessibilityHidden())
        XCTAssertEqual(p.covers.delivered[button.id], .whole)

        setVisibility("visible")
        XCTAssertTrue(hasItem())
        XCTAssertTrue(p.toolbar.contains(button))
        XCTAssertTrue(button.isHidden)
        XCTAssertEqual(p.covers.delivered[button.id], .whole)
    }
}
#endif
