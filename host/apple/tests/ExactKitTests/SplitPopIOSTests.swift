#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// LLP 1127 D12 on UIKit: what N0's pop of N1 is, decided once as the collapsed split first shows the list.
extension SplitIOSTests {
    /// LLP 1127 D4, D12: a fold UIKit answers with the list while a book is selected is no Back, though the book
    /// declares one: N0's pop of N1 is decided as the collapsed split first shows the list after nesting N1, and a
    /// collapse nests none, so the router keeps the book and the unfold shows it again.
    func testAFoldAnsweredWithTheListIsNoBack() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular)
        let agent = Agent(session: session), navigation = session.presenter.navigationHost, split = try split(session)
        try tap(session, "row-a")
        until("a book beside the list") { split.detailRoutes.count == 1 && !agent.nativeInFlight() }
        let book = try XCTUnwrap(split.detailRoutes.first)
        proposals?.collapse = .primary
        try resize(CGSize(width: 402, height: 874), .compact)
        until("folded to the list") { split.controller.isCollapsed && !split.nested && !agent.nativeInFlight() }
        waitForMainQueue("the turn a Back would follow in")
        XCTAssertEqual(navigation.selectedKey, book.key, "the router keeps the book")
        XCTAssertTrue(split.kept.first === book, "UIKit holds it out of sight")
        XCTAssertNil(navigation.restDifference, "at rest")
        try resize(CGSize(width: 1100, height: 800), .regular)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        XCTAssertTrue(split.detailRoutes.first === book && split.shown.count == 2, "the book shows beside the list again")
    }

    /// LLP 1127 D12, §3: a Back the router refuses from an r1 that declares one leaves the router on r1, so UIKit's
    /// pop of N1 is undone and r1 shows again, nested in the list's stack; each later Back is r1's again, pressed once,
    /// and the one the router takes closes r1.
    func testABackTheRouterRefusesShowsTheDetailAgain() throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-stuck")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let stuck = try XCTUnwrap(split.detailRoutes.first), back = try node(session, "back-stuck").id
        var presses: [UInt32] = []
        let press = session.presenter.onPress
        session.presenter.onPress = { presses.append($0); press?($0) }
        defer { session.presenter.onPress = press }
        for refusal in 1...2 {
            split.list.popViewController(animated: true)
            until("UIKit's Back \(refusal) took the page off the list") { !split.nested }
            until("the page shows again") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
            XCTAssertEqual(presses, Array(repeating: back, count: refusal), "its Back, once for each")
            XCTAssertEqual(navigation.selectedKey, stuck.key, "the router keeps the page")
            XCTAssertNil(navigation.restDifference, "at rest")
        }
        split.list.popViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertEqual(presses, [back, back, back], "its Back, a third time")
        XCTAssertNotEqual(navigation.selectedKey, stuck.key, "the router leaves the page")
        XCTAssertTrue(split.kept.isEmpty, "UIKit keeps nothing")
    }

    /// The window at `size` and the size class `width`, as an unfolding display sets them.
    func resize(_ size: CGSize, _ width: UIUserInterfaceSizeClass) throws {
        let window = try XCTUnwrap(self.window)
        window.frame = CGRect(origin: .zero, size: size)
        window.rootViewController?.view.subviews.first?.frame = window.bounds
        window.traitOverrides.horizontalSizeClass = width
    }
}
#endif
