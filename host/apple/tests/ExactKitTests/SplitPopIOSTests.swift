#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// LLP 1127 D12 on UIKit: what N0's pop of N1 is, decided once as the collapsed split first shows the list, and the
/// author's choice of the empty detail after it (`navigationSplitRestore`).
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

    /// LLP 1127 D12: with `navigationSplitRestore="none"` on the stack's first route, UIKit's Back button from the page
    /// to the folded list is the page's own Back.
    func testUIKitsBackToTheListUnderRestoreNoneClosesThePage() throws {
        try closesUnderRestoreNone { split, _ in split.list.popViewController(animated: true) }
    }

    /// LLP 1127 D12: so is the agent's `back`.
    func testTheAgentsBackToTheListUnderRestoreNoneClosesThePage() throws {
        try closesUnderRestoreNone { _, agent in XCTAssertNil(agent.back()["error"], "the agent's Back is the page's own Back") }
    }

    /// LLP 1127 D12: the root's choice is read as a Back to the list is decided, so turning it to `"none"` while UIKit
    /// keeps the page sends no Back: the router keeps the page, and the unfold shows it.
    func testARestoreThatTurnsNoneLeavesAKeptPage() throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        split.list.popViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertTrue(split.kept.first === page, "UIKit keeps the page")
        try tap(session, "row-forget")
        untilRestoreNone(session)
        waitForMainQueue("the turn a Back would follow in")
        XCTAssertEqual(navigation.selectedKey, page.key, "the router keeps the page")
        XCTAssertTrue(split.kept.first === page, "UIKit still keeps it")
        XCTAssertNil(navigation.restDifference, "at rest")
        try resize(CGSize(width: 1100, height: 800), .regular)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        XCTAssertTrue(split.detailRoutes.first === page && split.shown.count == 2, "the page shows beside the list")
    }

    /// LLP 1127 D11, D12: under `navigationSplitRestore="none"`, UIKit's history choice of the list from a book's notes
    /// is a history selection to the list, which presses no Back control: the router leaves both, and an unfold shows
    /// the empty detail.
    func testAHistoryChoiceOfTheListUnderRestoreNoneLeavesTheDetail() throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-forget")
        untilRestoreNone(session)
        try tap(session, "row-a")
        until("the book is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        try tap(session, "notes-a")
        until("the notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        let root = try XCTUnwrap(split.list.stackRoutes.first as? RouteController)
        var presses: [UInt32] = []
        let press = session.presenter.onPress
        session.presenter.onPress = { presses.append($0); press?($0) }
        defer { session.presenter.onPress = press }
        split.list.popToRootViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertEqual(navigation.selectedKey, root.key, "the router is at the list")
        XCTAssertEqual(presses, [], "no Back control is pressed")
        XCTAssertTrue(split.kept.isEmpty, "UIKit keeps nothing")
        XCTAssertNil(navigation.restDifference, "at rest")
        try resize(CGSize(width: 1100, height: 800), .regular)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        XCTAssertTrue(split.detailRoutes.isEmpty && split.shown.count == 1, "the empty detail beside the list")
    }

    /// LLP 1127 D12: a Back to the list is decided as UIKit's drag begins, so a root that turns to `"none"` while the
    /// finger is down changes nothing: the router keeps the page, and UIKit keeps it out of sight.
    func testARestoreThatTurnsNoneDuringTheDragLeavesThePage() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first), forget = try node(session, "row-forget").id
        let pop = InteractivePop()
        navigation.setAppDelegate(split.list, pop)
        defer { navigation.setAppDelegate(split.list, nil) }
        pop.interactive = true
        let library = try XCTUnwrap(split.list.viewControllers.first)
        split.list.popViewController(animated: true)
        until("UIKit's drag shows the list beneath") { library.viewIfLoaded?.window != nil }
        pop.interaction.update(0.4)
        session.presenter.press(forget)
        untilRestoreNone(session)
        pop.interaction.finish()
        pop.interactive = false
        until("back at the list") { !split.nested && split.list.transitionCoordinator == nil && !agent.nativeInFlight() }
        waitForMainQueue("the turn a Back would follow in")
        XCTAssertEqual(navigation.selectedKey, page.key, "the router keeps the page")
        XCTAssertTrue(split.kept.first === page, "UIKit keeps it")
        XCTAssertNil(navigation.restDifference, "at rest")
    }

    /// LLP 1127 D14: a row's press owes the detail a reveal even when its sync waits past the press's end, here behind
    /// UIKit's pop to the folded list: the row of the page UIKit keeps shows the page again.
    func testARowsPressWhoseSyncWaitsPastItsEndShowsTheKeptPage() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let row = try node(session, "row-page").id, list = try node(session, "books")
        split.list.popViewController(animated: true)
        XCTAssertTrue(navigation.changing, "UIKit's pop to the list is under way")
        navigation.listPress(row, in: list) { session.presenter.press(row) }
        XCTAssertFalse(session.splitPressWaiting(in: list.id), "the press's batch has applied")
        XCTAssertTrue(navigation.pendingSync, "and its sync waits for the pop")
        until("the page shows again") { split.nested && split.detailRoutes.first === page && !agent.nativeInFlight() }
    }

    /// LLP 1127 D14: a navigation an embedder makes with `navigate` while a row's press is being sent (not
    /// `followed`, as its `openURL` handler calls it) carries the row and owes the reveal, here with its sync waiting
    /// behind UIKit's pop to the folded list.
    func testANavigationInsideARowsPressShowsTheKeptPage() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let row = try node(session, "row-page").id, list = try node(session, "books")
        split.list.popViewController(animated: true)
        XCTAssertTrue(navigation.changing, "UIKit's pop to the list is under way")
        navigation.listPress(row, in: list) { XCTAssertTrue(session.navigate("/page/p"), "embedder navigates within the press") }
        XCTAssertFalse(session.splitPressWaiting(in: list.id), "the navigation's batch has applied")
        XCTAssertTrue(navigation.pendingSync, "and its sync waits for the pop")
        until("the page shows again") { split.nested && split.detailRoutes.first === page && !agent.nativeInFlight() }
    }

    /// LLP 1127 D14: a later router assignment no press of this split's rows made supersedes an unpaid reveal debt.
    /// Behind UIKit's pop to the folded list, a row's press navigates to the kept page and owes a reveal; before the
    /// pop ends, an assignment outside any press drops that debt, so the list stays in front once the pop finishes.
    func testALaterAssignmentWithNoPressDropsAnOwedReveal() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let row = try node(session, "row-page").id, list = try node(session, "books")
        split.list.popViewController(animated: true)
        XCTAssertTrue(navigation.changing, "UIKit's pop to the list is under way")
        navigation.listPress(row, in: list) { XCTAssertTrue(session.navigate("/page/p"), "row press navigates to the kept page") }
        XCTAssertEqual(split.heardAssignment?.owesReveal, true, "the row press's assignment owes a reveal")
        XCTAssertTrue(session.navigate("/page/p"), "a later assignment outside any press supersedes it")
        XCTAssertNotEqual(split.heardAssignment?.owesReveal, true, "the later assignment drops the unpaid debt")
        XCTAssertTrue(navigation.pendingSync, "the sync waits for the pop")
        until("back at the list, the sync run") {
            !split.nested && split.list.transitionCoordinator == nil && !navigation.pendingSync && !agent.nativeInFlight()
        }
        waitForMainQueue("the turn a reveal would come in")
        XCTAssertTrue(!split.nested && split.kept.first === page, "the list stays in front, the page behind it")
    }

    /// Expanded, popping the sole `RouteController` off `split.detail` empties `split.detailRoutes` and flips
    /// `split.front` (`navigation.navigation`) to `split.list` mid-swipe (as paired search does when popping back
    /// to `HeaderSearchResults`): `observation().transition.interactive` still reports the detail pop and clears
    /// once settled.
    func testObservationReportsInteractiveDuringAnExpandedDetailPop() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular)
        let agent = Agent(session: session), navigation = session.presenter.navigationHost, split = try split(session)
        try tap(session, "row-a")
        until("the book beside the list") { !split.controller.isCollapsed && split.detailRoutes.count == 1 && !agent.nativeInFlight() }
        let book = try XCTUnwrap(split.detailRoutes.first)
        let under = UIViewController()
        split.detail.setViewControllers([under, book], animated: false)
        let pop = InteractivePop()
        navigation.setAppDelegate(split.detail, pop)
        defer { navigation.setAppDelegate(split.detail, nil) }
        pop.interactive = true
        split.detail.popViewController(animated: true)
        until("UIKit's drag shows the view beneath the sole detail route") { under.viewIfLoaded?.window != nil }
        pop.interaction.update(0.4)
        XCTAssertTrue(navigation.navigation === split.list, "emptying detailRoutes flips navigation to split.list mid-swipe")
        XCTAssertNil(navigation.navigation?.transitionCoordinator, "split.list itself has no coordinator during the detail pop")
        let held = navigation.observation()["transition"] as? [String: Any]
        XCTAssertEqual(held?["interactive"] as? Bool, true, "observation reports the detail's interactive pop: \(String(describing: held))")
        XCTAssertEqual(held?["phase"] as? String, "in-progress", "observation reports the pop in progress: \(String(describing: held))")
        pop.interaction.finish()
        pop.interactive = false
        until("the detail pop finishes") { split.detail.transitionCoordinator == nil && !agent.nativeInFlight() }
        let settled = navigation.observation()["transition"] as? [String: Any]
        XCTAssertEqual(settled?["interactive"] as? Bool, false, "observation clears interactive once settled: \(String(describing: settled))")
    }

    /// An interactive modal sheet presented over the split (`presentationStyle != .none`, while `modalNavigation == nil`)
    /// must not leak `transition.interactive == true` through `SplitIOS.interactiveTransition`.
    func testObservationIgnoresInteractiveModalOverSplit() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a presentation only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular)
        let agent = Agent(session: session), navigation = session.presenter.navigationHost, split = try split(session)
        try tap(session, "row-a")
        until("the book beside the list") { !split.controller.isCollapsed && split.detailRoutes.count == 1 && !agent.nativeInFlight() }
        let delegate = InteractiveSheetModal()
        let sheet = UIViewController()
        sheet.modalPresentationStyle = .custom
        sheet.transitioningDelegate = delegate
        split.controller.present(sheet, animated: true)
        until("UIKit attaches an interactive modal coordinator to the split") {
            split.controller.transitionCoordinator?.isInteractive == true
        }
        delegate.interaction.update(0.4)
        XCTAssertNil(navigation.modalNavigation, "non-route modal presentation leaves modalNavigation nil")
        XCTAssertNotEqual(split.controller.transitionCoordinator?.presentationStyle, UIModalPresentationStyle.none)
        let held = navigation.observation()["transition"] as? [String: Any]
        XCTAssertEqual(held?["interactive"] as? Bool, false, "modal sheet coordinator does not leak into split interactive transition: \(String(describing: held))")
        delegate.interaction.cancel()
        until("the interactive presentation cancels") { split.controller.transitionCoordinator == nil && split.controller.presentedViewController == nil }
    }

    /// LLP 1127 D14: a row's press whose batch takes the row's own list away (a search's results, closed by the
    /// choice) owes its reveal all the same. Here the batch names a list no view is left for, and the page UIKit keeps
    /// behind the folded list shows again.
    func testARowsPressWhoseListIsGoneShowsTheKeptPage() throws {
        let session = try boot(), agent = Agent(session: session)
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first), row = try node(session, "row-page").id
        split.list.popViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertTrue(split.kept.first === page, "UIKit keeps the page")
        // As `listPress` leaves the split and the presenter for a row of a list no view is left for
        split.pressedLists.insert(.max)
        session.presenter.pressSplitRow = (row: row, list: .max)
        XCTAssertTrue(session.navigate("/page/p", followed: true), "the row's link is followed")
        session.presenter.pressSplitRow = nil
        until("the page shows again") { split.nested && split.detailRoutes.first === page && !agent.nativeInFlight() }
    }

    /// LLP 1127 D14: a split's record of a row's press lasts the press (`SplitIOS.pressedLists`), through a press
    /// made within it (which carries its own row until it returns) and a write of the columns while it is being sent
    /// (a field's flushed `selectionchange`, or the press's own first batch before an embedder's `navigate`), so a
    /// navigation later in the press is still this split's and shows the kept page again.
    func testARowsPressKeepsItsRecordWhileItIsSentAndShowsTheKeptPage() throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let row = try node(session, "row-page").id, other = try node(session, "row-a").id, list = try node(session, "books")
        split.list.popViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertTrue(split.kept.first === page, "UIKit keeps the page")
        navigation.listPress(row, in: list) {
            navigation.listPress(other, in: list) {
                XCTAssertEqual(session.pressSplitRow?.row, other, "a row's press made within the press carries its own row")
            }
            XCTAssertEqual(session.pressSplitRow?.row, row, "and the press carries its row again once that one returns")
            XCTAssertTrue(split.pressedLists.contains(list.id), "with the split's record of the list kept")
            // A write of the columns with no batch of the press waiting reaches `tellSidebarRow` through `syncSplit`
            navigation.sync(wireBatch([]))
            XCTAssertTrue(split.pressedLists.contains(list.id), "and so does a write of the columns while the press is sent")
            XCTAssertTrue(session.navigate("/page/p"), "a navigation made later in the press is still this split's")
        }
        XCTAssertFalse(split.pressedLists.contains(list.id), "the record ends once the press returns with no batch waiting")
        until("the page shows again") { split.nested && split.detailRoutes.first === page && !agent.nativeInFlight() }
    }

    /// LLP 1127 D14: the batch that commits a router assignment owes the reveal, so a row's press whose action can
    /// write the router and commits nothing owes none. Behind UIKit's pop to the folded list the app names the kept
    /// page again, which no act made, and then Count's dispatch is sent as the press of a row whose action writes
    /// the router: the list stays in front.
    func testARowPressThatCommitsNoRouterAssignmentOwesNoReveal() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let rowPress = try node(session, "row-press").id, count = try node(session, "row-count").id
        let list = try node(session, "books")
        split.list.popViewController(animated: true)
        XCTAssertTrue(navigation.changing, "UIKit's pop to the list is under way")
        XCTAssertTrue(session.navigate("/page/p"), "the app names the page again")
        navigation.listPress(rowPress, in: list) {
            let batch = session.runtime.press(count, splitRow: session.pressSplitRow, now: session.now())
            XCTAssertEqual(batch.splitPress?.writesRouter, true, "the row statically writes the router")
            XCTAssertFalse(batch.ops.contains { $0.op == .router }, "the press committed no router assignment")
            session.apply(batch)
        }
        XCTAssertTrue(navigation.pendingSync, "the sync waits for the pop")
        until("back at the list, the sync run") {
            !split.nested && split.list.transitionCoordinator == nil && !navigation.pendingSync && !agent.nativeInFlight()
        }
        waitForMainQueue("the turn a reveal would come in")
        XCTAssertTrue(!split.nested && split.kept.first === page, "the list stays in front, the page behind it")
    }

    /// LLP 1127 D14: a tab's split that is not selected drops the reveal a row's press owed it (`syncInactiveSplit`),
    /// where nothing of it changed too, and its folded list is in front when the person comes back to the tab.
    func testAnInactiveTabsSplitDropsItsRevealDebtAndKeepsItsList() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the tab split is iPad only") }
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit presents a selected tab in its window scene") }
        let session = try boot("SPLIT_TABS", size: CGSize(width: 402, height: 874), width: .compact)
        let navigation = session.presenter.navigationHost, agent = Agent(session: session)
        let library = try split(session)
        until("collapsed") { library.controller.isCollapsed && !agent.nativeInFlight() }
        try tap(session, "library-North")
        until("North is pushed") { library.nested && library.shown.count == 2 && !agent.nativeInFlight() }
        let north = try XCTUnwrap(library.detailRoutes.first)
        library.list.popViewController(animated: true)
        until("Library shows its list, keeping North") { !library.nested && library.kept.first === north && !agent.nativeInFlight() }
        let row = try node(session, "library-North").id, list = try node(session, "list-library")
        let browse = try node(session, "tab-browse").id
        navigation.listPress(row, in: list) { session.presenter.press(browse) }
        until("Browse is selected") { navigation.routerTab == 1 && !agent.nativeInFlight() }
        XCTAssertNil(library.heardAssignment, "an inactive tab's split forgets its heard assignment")
        XCTAssertTrue(!library.nested && library.kept.first === north, "Library keeps its list in front")
        // Where nothing of the split changed and no press waits, its sync still forgets the assignment and the heard press
        library.heardAssignment = (1, true)
        library.heardPress = (1, SplitPress(row: row, list: list.id, writesRouter: true))
        navigation.sync(wireBatch([]))
        XCTAssertNil(library.heardAssignment, "an unchanged inactive split forgets its assignment before returning early")
        XCTAssertNil(library.heardPress, "an unchanged inactive split drops its heard press before returning early")
        try tap(session, "tab-library")
        until("Library is selected again") { navigation.split === library && navigation.routerTab == 0 && !agent.nativeInFlight() }
        waitForMainQueue("the turn a reveal would come in")
        XCTAssertTrue(!library.nested && library.kept.first === north, "coming back to Library keeps its list in front, North behind it")
    }

    /// Waits until the stack's first route says `navigationSplitRestore="none"`.
    private func untilRestoreNone(_ session: ExactSession) {
        until("the root says none") { session.presenter.views.values.contains { $0.props["navigationSplitRestore"] == "none" } }
    }

    /// Under `navigationSplitRestore="none"`, `back` from the page to the folded list takes the page out of the router
    /// and UIKit, and an unfold shows the empty detail.
    private func closesUnderRestoreNone(_ back: (SplitIOS, Agent) -> Void) throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-forget")
        untilRestoreNone(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        back(split, agent)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertNotEqual(navigation.selectedKey, page.key, "the router leaves the page")
        XCTAssertTrue(split.kept.isEmpty, "UIKit keeps nothing")
        XCTAssertNil(navigation.restDifference, "at rest")
        try resize(CGSize(width: 1100, height: 800), .regular)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        XCTAssertTrue(split.detailRoutes.isEmpty && split.shown.count == 1, "the empty detail beside the list")
    }

    /// The window at `size` and the size class `width`, as an unfolding display sets them.
    func resize(_ size: CGSize, _ width: UIUserInterfaceSizeClass) throws {
        let window = try XCTUnwrap(self.window)
        window.frame = CGRect(origin: .zero, size: size)
        window.rootViewController?.view.subviews.first?.frame = window.bounds
        window.traitOverrides.horizontalSizeClass = width
    }
}

private final class InteractiveSheetModal: NSObject, UIViewControllerTransitioningDelegate, UIViewControllerAnimatedTransitioning {
    let interaction = UIPercentDrivenInteractiveTransition()
    func animationController(forPresented presented: UIViewController, presenting: UIViewController, source: UIViewController) -> UIViewControllerAnimatedTransitioning? { self }
    func interactionControllerForPresentation(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? { interaction }
    func transitionDuration(using context: UIViewControllerContextTransitioning?) -> TimeInterval { 0.2 }
    func animateTransition(using context: UIViewControllerContextTransitioning) {
        guard let to = context.viewController(forKey: .to), let view = context.view(forKey: .to) else { return context.completeTransition(false) }
        view.frame = context.finalFrame(for: to)
        view.alpha = 0
        context.containerView.addSubview(view)
        UIView.animate(withDuration: transitionDuration(using: context), animations: { view.alpha = 1 }) { _ in
            context.completeTransition(!context.transitionWasCancelled)
        }
    }
}
#endif
