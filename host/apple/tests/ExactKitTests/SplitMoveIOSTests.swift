#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation
@testable import ExactGroupedLists

/// LLP 1127 D15, D23 on UIKit: at a split's collapse or expansion question the
/// host reads the person's pops, finishes each column's own push or pop, N0's
/// and then N1's, and writes nothing else to the split until UIKit settles,
/// when it projects the router's visits. Each Back the person
/// committed reaches the app once:
/// bun host/apple/build.mjs --test --ios --only SplitIOSTests
extension SplitIOSTests {
    /// Collapse the split now, as a fold or a narrowing window does, with
    /// whatever its columns are doing in flight; `.regular` expands it.
    private func resizeNow(_ width: UIUserInterfaceSizeClass) throws {
        let window = try XCTUnwrap(self.window)
        window.traitOverrides.horizontalSizeClass = width
        window.updateTraitsIfNeeded()
        window.layoutIfNeeded()
    }

    /// The presses the controls `ids` receive from here on, in order.
    private func pressesOf(_ session: ExactSession, _ ids: [UInt32]) -> () -> [UInt32] {
        var presses: [UInt32] = []
        let press = session.presenter.onPress
        session.presenter.onPress = { id in
            if ids.contains(id) { presses.append(id) }
            press?(id)
        }
        addTeardownBlock { [weak session] in session?.presenter.onPress = press }
        return { presses }
    }

    /// Settled: the split is at rest, the pass after its move has run, and UIKit moves nothing.
    private func settled(_ session: ExactSession, _ split: SplitIOS, _ what: String, _ done: () -> Bool) {
        let agent = Agent(session: session), navigation = session.presenter.navigationHost
        until(what) { done() && split.atRest && !navigation.splitRest.owed && !agent.nativeInFlight() }
        waitForMainQueue("a Back the pass pressed")
    }

    /// The book's notes over the book, beside the list.
    private func notesBeside(_ session: ExactSession) throws -> SplitIOS {
        let split = try split(session), agent = Agent(session: session)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        try tap(session, "row-a")
        until("the book is in the detail") { split.shown.count == 2 && !agent.nativeInFlight() }
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        return split
    }

    /// @ref LLP 1127 D23 — the split collapses during N1's own animated pop,
    /// once it has begun, which crashes plain UIKit ("Layout requested for
    /// visible navigation bar"). The question finishes the pop, the notes'
    /// Back reaches the app once, and the book shows.
    func testACollapseDuringTheDetailsPopFinishesItAndBacksOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        try collapseDuringTheNotesPop(begun: true)
    }

    /// The same in the turn the pop is asked for, before it has begun: it
    /// would begin at UIKit's next layout with N1 nested, which crashes too.
    func testACollapseInTheTurnOfTheDetailsPopFinishesItAndBacksOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        try collapseDuringTheNotesPop(begun: false)
    }

    private func collapseDuringTheNotesPop(begun: Bool) throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular)
        let split = try notesBeside(session)
        let notesBack = try node(session, "back-notes-a").id
        let backs = pressesOf(session, [notesBack, try node(session, "back-a").id])
        let book = try XCTUnwrap(split.detail.viewControllers.first)
        split.detail.popViewController(animated: true)
        if begun { until("the pop has begun") { book.viewIfLoaded?.window != nil } }
        XCTAssertNotNil(NavigationHost.pushOrPop(on: split.detail), "N1's own pop is in flight")
        try resizeNow(.compact)
        XCTAssertNil(NavigationHost.pushOrPop(on: split.detail), "the collapse's question finished the pop")
        settled(session, split, "collapsed at the book") { split.controller.isCollapsed && split.shown.count == 2 }
        XCTAssertEqual(backs(), [notesBack], "the notes' Back, once")
        XCTAssertTrue(has(session, "book-a") && !has(session, "notes-page"), "the router is at the book")
    }

    /// @ref LLP 1127 D23 — the split collapses during N1's own push of the
    /// notes, which plain UIKit crashes on too: the push ends at once and the
    /// notes show, with no Back.
    func testACollapseDuringTheDetailsPushFinishesItWithNoBack() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a push only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular)
        let split = try split(session), agent = Agent(session: session)
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        try tap(session, "row-a")
        until("the book is in the detail") { split.shown.count == 2 && !agent.nativeInFlight() }
        let backs = pressesOf(session, [try node(session, "back-a").id])
        try tap(session, "notes-a")
        until("the notes' push is in flight") { NavigationHost.pushOrPop(on: split.detail) != nil }
        try resizeNow(.compact)
        XCTAssertNil(NavigationHost.pushOrPop(on: split.detail), "the collapse's question finished the push")
        settled(session, split, "collapsed at the notes") { split.controller.isCollapsed && split.shown.count == 3 }
        XCTAssertEqual(backs(), [], "a push owes no Back")
        XCTAssertTrue(has(session, "notes-page"))
    }

    /// @ref LLP 1127 D23 — collapsed, N1 pops its notes and the split expands
    /// once the pop has begun, which crashes plain UIKit: the expansion's
    /// question finishes N1's pop, its Back reaches the app once, and the book
    /// shows beside the list.
    func testAnExpansionDuringTheDetailsPopFinishesItAndBacksOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session)
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        let notesBack = try node(session, "back-notes-a").id
        let backs = pressesOf(session, [notesBack, try node(session, "back-a").id])
        let book = try XCTUnwrap(split.detail.viewControllers.first)
        split.detail.popViewController(animated: true)
        until("N1's pop has begun") { book.viewIfLoaded?.window != nil && NavigationHost.pushOrPop(on: split.detail) != nil }
        try resizeNow(.regular)
        settled(session, split, "expanded at the book") { !split.controller.isCollapsed && split.shown.count == 2 }
        XCTAssertEqual(backs(), [notesBack], "the notes' Back, once")
        XCTAssertTrue(has(session, "book-a") && !has(session, "notes-page"))
    }

    /// The same in the turn the pop is asked for, before it has begun. The
    /// question does not lay N1 out to begin it: inside an expansion's question
    /// that layout runs UIKit's scheduled expansion early, and UIKit traps
    /// ("expected scheduled transition"). UIKit then leaves the pop and its
    /// expansion waiting on a layout N1 never gets in no window; the next
    /// turn's check gives it one, the pop runs, the split expands with the book
    /// beside the list, and the notes' Back reaches the app once.
    func testAnExpansionInTheTurnOfTheDetailsPopBacksOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session)
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        let notesBack = try node(session, "back-notes-a").id
        let backs = pressesOf(session, [notesBack, try node(session, "back-a").id])
        split.detail.popViewController(animated: true)
        try resizeNow(.regular)
        settled(session, split, "expanded at the book") { !split.controller.isCollapsed && split.shown.count == 2 }
        XCTAssertEqual(backs(), [notesBack], "the notes' Back, once")
        XCTAssertTrue(has(session, "book-a") && !has(session, "notes-page"), "the router is at the book")
        let window = try XCTUnwrap(self.window)
        XCTAssertLessThan(split.list.view.frame.width, window.bounds.width / 2, "the list in its column")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the book beside it")
    }

    /// @ref LLP 1127 D12, D23 — collapsed, the person's Back pops N1 off N0
    /// to the list, which is the book's own Back since the book declares one
    /// (D12), and the split expands once that pop has begun. The expansion's
    /// question ends N0's pop as completed: the book's Back reaches the app
    /// once, and the list shows beside the empty detail.
    func testAnExpansionDuringTheListsPopOfTheDetailBacksOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session)
        let backs = pressesOf(session, [try node(session, "back-a").id])
        split.list.popViewController(animated: true)
        until("N0's pop of N1 has begun") {
            NavigationHost.pushOrPop(on: split.list)?.viewController(forKey: .to)?.viewIfLoaded?.window != nil
        }
        try resizeNow(.regular)
        settled(session, split, "expanded at the list") { !split.controller.isCollapsed && split.detailRoutes.isEmpty }
        XCTAssertEqual(backs().count, 1, "the book's Back, once")
        XCTAssertFalse(has(session, "book-a"), "the router is at the list")
        let window = try XCTUnwrap(self.window)
        XCTAssertLessThan(split.list.view.frame.width, window.bounds.width / 2, "the list in its column")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the empty detail beside it")
    }

    /// The same pop asked for in the expansion's turn, before it has begun,
    /// which crashes plain UIKit as it expands
    /// ("UIViewControllerHierarchyInconsistency": N1's parent is still N0).
    /// The expansion's question ends N0's pop without laying it out, and
    /// UIKit's expansion then cancels it: the collapsed split never showed the
    /// list, so no Back reaches the app (D12), and the book shows beside the
    /// list.
    func testAnExpansionInTheTurnOfTheListsPopOfTheDetailKeepsTheBook() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session)
        let backs = pressesOf(session, [try node(session, "back-a").id])
        split.list.popViewController(animated: true)
        try resizeNow(.regular)
        settled(session, split, "expanded at the book") { !split.controller.isCollapsed && split.detailRoutes.count == 1 }
        XCTAssertEqual(backs().count, 0, "no Back")
        XCTAssertTrue(has(session, "book-a"), "the router keeps the book")
        let window = try XCTUnwrap(self.window)
        XCTAssertLessThan(split.list.view.frame.width, window.bounds.width / 2, "the list in its column")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the book beside the list")
    }

    /// @ref LLP 1127 D23 — collapsed, N1 pops its notes and the split expands
    /// once the pop has begun. As the question's call ends that pop, the app's
    /// own delegate hears N1 show the book and pops N1 off N0: a pop asked for
    /// in the expansion's turn, which crashes plain UIKit unless N0 is finished
    /// too. The question tests N0 again after N1's call, UIKit then cancels the
    /// app's pop, and the book shows beside the list with only the notes' Back.
    func testAnExpansionFinishesAPopTheAppAsksForAsTheDetailsPopEnds() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session), navigation = session.presenter.navigationHost
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        let notesBack = try node(session, "back-notes-a").id
        let backs = pressesOf(session, [notesBack, try node(session, "back-a").id])
        let app = PopsTheDetailOffTheList(split.list)
        navigation.setAppDelegate(split.detail, app)
        defer { navigation.setAppDelegate(split.detail, nil) }
        let book = try XCTUnwrap(split.detail.viewControllers.first)
        split.detail.popViewController(animated: true)
        until("N1's pop has begun") { book.viewIfLoaded?.window != nil && NavigationHost.pushOrPop(on: split.detail) != nil }
        app.armed = true
        try resizeNow(.regular)
        XCTAssertTrue(app.popped, "the app popped N1 off N0 as the question's call ended N1's pop")
        settled(session, split, "expanded at the book") { !split.controller.isCollapsed && split.shown.count == 2 }
        XCTAssertEqual(backs(), [notesBack], "the notes' Back, once")
        XCTAssertTrue(has(session, "book-a"), "the router keeps the book")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the book beside the list")
    }

    /// @ref LLP 1127 D12, D15 — collapsed, the person's Back pops N1 off N0
    /// to the list, and the split expands in the turn that pop begins, before
    /// any call has told the router of it (as when its `willShow` comes during
    /// a sync, which follows no pop). The expansion's question reads the pop
    /// before UIKit moves N1, while N1's routes are not yet shown beside the
    /// list again: the book's Back reaches the app once.
    func testAnExpansionReadsTheListsPopOfTheDetailNoCallReported() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), navigation = session.presenter.navigationHost
        let backs = pressesOf(session, [try node(session, "back-a").id])
        let proxy = try XCTUnwrap(navigation.stacks[ObjectIdentifier(split.list)]?.proxy)
        let host = proxy.host
        // Exact hears none of N0's calls as its pop begins
        proxy.host = nil
        split.list.popViewController(animated: true)
        UIView.performWithoutAnimation { split.list.view.layoutIfNeeded() }
        proxy.host = host
        XCTAssertNotNil(NavigationHost.pushOrPop(on: split.list)?.viewController(forKey: .to)?.viewIfLoaded?.window, "N0's pop of N1 has begun")
        XCTAssertTrue(has(session, "book-a"), "no call told the router")
        try resizeNow(.regular)
        settled(session, split, "expanded at the list") { !split.controller.isCollapsed && split.detailRoutes.isEmpty }
        XCTAssertEqual(backs().count, 1, "the book's Back, once")
        XCTAssertFalse(has(session, "book-a"), "the router is at the list")
    }

    /// @ref LLP 1127 D15 — collapsed at book b over book a, N1's pop of book b
    /// is asked for in the turn the split expands, so it runs only once the
    /// pass ends UIKit's stuck expansion, while the split still adapts. Before
    /// that, while UIKit's expansion waits, the app writes both books anew
    /// under their keys, a batch the move holds. The pass replays the pop
    /// against the routes that batch left: the new book b's Back reaches the
    /// app once, and book a shows.
    func testAnExpansionReplaysAPopAgainstTheRoutesAHeldBatchWroteAnew() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session)
        try tap(session, "push-b-a")
        until("book b is pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        let renew = try node(session, "renew-b").id
        var backs: [String] = []
        let press = session.presenter.onPress
        session.presenter.onPress = { id in
            if id != renew, let pressed = session.presenter.views[id]?.props["testId"] { backs.append(pressed) }
            press?(id)
        }
        defer { session.presenter.onPress = press }
        split.detail.popViewController(animated: true)
        try resizeNow(.regular)
        XCTAssertTrue(split.adapting && NavigationHost.pushOrPop(on: split.detail) != nil, "UIKit's expansion waits on N1's pop")
        session.presenter.press(renew)
        XCTAssertTrue(session.presenter.navigationHost.projectionHeld && backs.isEmpty, "the move holds the renewal, and no Back has gone yet")
        settled(session, split, "expanded at book a") { !split.controller.isCollapsed && split.shown.count == 2 }
        XCTAssertEqual(backs, ["back-b"], "the new book b's Back, once")
        XCTAssertTrue(has(session, "book-a") && !has(session, "book-b"), "the router is at book a")
    }

    /// LLP 1127 D15 (Feedback report 2) — collapsed at the notes, the router
    /// goes back to the list in one batch, and the split then expands. Only
    /// N0's pop of N1 begins (N1 keeps its routes until it has left N0), so
    /// UIKit expands to the list in its column beside the detail, not to the
    /// list across the window with the detail in no window.
    func testAReturnToTheListThenAnExpansionShowsBothColumns() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session)
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        try tap(session, "home-a")
        settled(session, split, "back at the list, collapsed") { split.shown.count == 1 }
        try resizeNow(.regular)
        settled(session, split, "expanded") { !split.controller.isCollapsed }
        let window = try XCTUnwrap(self.window)
        XCTAssertLessThan(split.list.view.frame.width, window.bounds.width / 2, "the list in its column")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the detail in the window")
    }

    /// The same return, and the split expands while N0's pop of N1 still
    /// runs. The pass after the move projects the router, at the list, so
    /// the detail beside it is the empty one, not the book.
    func testAnExpansionDuringAReturnToTheListShowsTheEmptyDetail() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact)
        let split = try collapsedBook(session), agent = Agent(session: session)
        try tap(session, "notes-a")
        until("its notes are pushed") { split.shown.count == 3 && !agent.nativeInFlight() }
        try tap(session, "home-a")
        until("N0's pop of N1 has begun") {
            NavigationHost.pushOrPop(on: split.list)?.viewController(forKey: .to)?.viewIfLoaded?.window != nil
        }
        try resizeNow(.regular)
        settled(session, split, "expanded at the list") { !split.controller.isCollapsed && split.detailRoutes.isEmpty }
        XCTAssertFalse(has(session, "book-a") || has(session, "notes-page"), "the router is at the list")
        let window = try XCTUnwrap(self.window)
        XCTAssertLessThan(split.list.view.frame.width, window.bounds.width / 2, "the list in its column")
        XCTAssertNotNil(split.detail.viewIfLoaded?.window, "the empty detail beside it")
    }

    /// @ref LLP 1127 D15, D16 — collapsed at the list, two row presses land
    /// inside UIKit's expansion question: the count's, which opens nothing,
    /// with its batch behind a fill, then book c's, whose batch applies as the
    /// press runs. Each batch is held whole and credited with the stack it
    /// left, so the pass after the move shows book c and selects its row, not
    /// the count's.
    func testRowsPressesDuringAnExpansionSelectTheRowThatOpenedTheDetail() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates an expansion only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .compact), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        until("collapsed at the list") { split.controller.isCollapsed && split.shown.count == 1 && !agent.nativeInFlight() }
        let list = try booksList(session)
        let rowCount = try node(session, "row-count").id, rowPress = try node(session, "row-press").id
        // The count's batch is made and held, as one behind a fill is, and lands inside UIKit's expansion
        var counted: Batch?
        navigation.listPress(rowCount, in: list.owner) {
            let batch = session.runtime.press(rowCount, splitRow: session.pressSplitRow, now: session.now())
            counted = batch
            session.pending.append(PendingBatch(batch: batch))
        }
        let batch = try XCTUnwrap(counted)
        var held = false
        let asked = split.columnsWillChange
        split.columnsWillChange = {
            asked()
            guard !held else { return }
            session.pending.removeAll()
            session.apply(batch)
            navigation.listPress(rowPress, in: list.owner) { session.presenter.press(rowPress) }
            held = self.has(session, "book-c") && split.detailRoutes.isEmpty
        }
        try resizeNow(.regular)
        split.columnsWillChange = asked
        XCTAssertTrue(held, "both batches applied and held during the move")
        settled(session, split, "book c beside the list") { !split.controller.isCollapsed && has(session, "book-c") && split.detailRoutes.count == 1 }
        until("the row that opened book c selected") { selectedRows(list) == [rowPress] }
    }

    /// @ref LLP 1127 D14, D15 — a page shows beside the list, and its row's press lands inside UIKit's collapse
    /// question, which UIKit's proposal answers with the list. The batch's projection is held with its reveal owed,
    /// so the pass after the move shows the page over the folded list. The reveal is paid once: after a Back to the
    /// list, a batch that opens nothing leaves the list in front.
    func testARowsPressDuringACollapseShowsItsPageOnceTheSplitRests() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit animates a pop only in a window a scene holds") }
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        try tap(session, "row-page")
        until("the page is beside the list") { has(session, "page-page") && split.detailRoutes.count == 1 && !agent.nativeInFlight() }
        let page = try XCTUnwrap(split.detailRoutes.first)
        let row = try node(session, "row-page").id, list = try node(session, "books")
        proposals?.collapse = .primary
        var held = false
        let asked = split.columnsWillChange
        split.columnsWillChange = {
            asked()
            guard !held else { return }
            navigation.listPress(row, in: list) { session.presenter.press(row) }
            held = navigation.pendingSync
        }
        try resizeNow(.compact)
        split.columnsWillChange = asked
        XCTAssertTrue(held, "the batch's projection is held during the move")
        settled(session, split, "the page over the folded list") { split.controller.isCollapsed && split.nested && split.detailRoutes.first === page }
        split.list.popViewController(animated: true)
        until("back at the list") { !split.nested && split.list.transitionCoordinator == nil && !agent.nativeInFlight() }
        try tap(session, "row-forget")
        until("the root says none") { session.presenter.views.values.contains { $0.props["navigationSplitRestore"] == "none" } }
        waitForMainQueue("the turn a reveal would come in")
        XCTAssertTrue(!split.nested && split.kept.first === page, "the list stays in front, the page behind it")
    }

    /// @ref LLP 1127 D16 — beside book a, Count's row is tapped while the session lands other batches, so its batch
    /// waits and UIKit's selection stays on Count. The batch changes no row and no view; once it lands, the sidebar
    /// selects book a's row again.
    func testASidebarRestoresTheDetailRowWhenACountPressLands() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), list = try booksList(session)
        let rowA = try node(session, "row-a").id, rowCount = try node(session, "row-count").id
        until("expanded") { !split.controller.isCollapsed && !agent.nativeInFlight() }
        try tap(session, "row-a")
        until("book a beside the list, its row selected") { selectedRows(list) == [rowA] && !agent.nativeInFlight() }
        let detail = try XCTUnwrap(split.detailRoutes.first)
        let path = try XCTUnwrap(list.source.indexPath(for: rowCount))

        // Hold the batch in the session's normal input queue while UIKit selects Count.
        session.landing = true
        list.collection.selectItem(at: path, animated: false, scrollPosition: [])
        list.collectionView(list.collection, didSelectItemAt: path)
        session.landing = false
        XCTAssertTrue(session.splitPressWaiting(in: list.owner.id))
        XCTAssertEqual(selectedRows(list), [rowCount], "UIKit keeps Count selected while the batch waits")

        session.landFill()
        XCTAssertFalse(session.splitPressWaiting(in: list.owner.id))
        XCTAssertTrue(split.detailRoutes.first === detail, "Count leaves book a in the detail")
        XCTAssertEqual(selectedRows(list), [rowA], "landing Count restores the detail's selection")
    }

    /// What a split hears from a batch (`NavigationHost.hearPress`): of assignments (a `router` op) and presses of
    /// its own rows (`SplitIOS.pressedLists`), the newest numbered one is heard for the next sync, while a batch
    /// that is neither is ignored; the newest assignment heard decides the reveal (`SplitIOS.heardAssignment`): a
    /// press's assignment owes a reveal under its number, a newer assignment no press of this split made takes the
    /// debt and keeps out an older press's assignment, a press with no assignment leaves it, and an older assignment
    /// leaves a newer held one.
    func testASplitHearsTheNewestAssignmentOrPressAndNamesItsRevealDebt() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        until("expanded") { !split.controller.isCollapsed && !navigation.syncOwed && !agent.nativeInFlight() }
        let books = try node(session, "books").id
        let rowA = try node(session, "row-a").id, rowB = try node(session, "row-b").id
        func batch(_ sequence: UInt64, row: UInt32?, router: Bool) -> Batch {
            var batch = wireBatch(router ? [["op": "router", "location": "/x"]] : [])
            batch.sequence = sequence
            batch.splitPress = row.map { SplitPress(row: $0, list: books, writesRouter: router) }
            return batch
        }
        let debt = { split.heardAssignment.flatMap { $0.owesReveal ? $0.sequence : nil } }
        split.pressedLists.insert(books) // as `listPress` leaves it
        XCTAssertNil(split.heardPress)
        XCTAssertNil(split.heardAssignment)

        navigation.hearPress(batch(70, row: rowA, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 70)
        XCTAssertEqual(split.heardPress?.press?.row, rowA, "a press's router batch is heard")
        XCTAssertEqual(debt(), 70, "and owes a reveal under its number")

        navigation.hearPress(batch(20, row: rowB, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 70)
        XCTAssertEqual(split.heardPress?.press?.row, rowA, "an older numbered router batch leaves the newer press")
        XCTAssertEqual(debt(), 70, "and leaves the debt")

        navigation.hearPress(batch(75, row: nil, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 70)
        XCTAssertEqual(split.heardPress?.press?.row, rowA, "a batch with neither a router op nor a split row press is not heard")
        XCTAssertEqual(debt(), 70)

        navigation.hearPress(batch(80, row: rowB, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 80)
        XCTAssertEqual(split.heardPress?.press?.row, rowB, "a newer press with no router op takes the credit from an older assignment")
        XCTAssertEqual(debt(), 70, "and leaves the debt")

        navigation.hearPress(batch(65, row: rowA, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 80)
        XCTAssertEqual(split.heardPress?.press?.row, rowB, "an older press with no router op leaves the newer press")
        XCTAssertEqual(debt(), 70, "and leaves the debt")

        navigation.hearPress(batch(50, row: rowA, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 80)
        XCTAssertEqual(split.heardPress?.press?.row, rowB, "an older assignment leaves a newer press with no router op")
        XCTAssertEqual(debt(), 70, "and leaves the newer debt")

        navigation.hearPress(batch(90, row: nil, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 90)
        XCTAssertNil(split.heardPress?.press, "a newer router batch no press made takes the press away")
        XCTAssertEqual(split.heardAssignment?.sequence, 90)
        XCTAssertEqual(split.heardAssignment?.owesReveal, false, "and takes the debt")

        navigation.hearPress(batch(88, row: rowB, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 90)
        XCTAssertNil(split.heardPress?.press, "an older press's assignment leaves the newer press-less assignment")
        XCTAssertEqual(split.heardAssignment?.sequence, 90)
        XCTAssertEqual(split.heardAssignment?.owesReveal, false, "and brings back no reveal debt")

        navigation.hearPress(batch(88, row: rowB, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 90)
        XCTAssertNil(split.heardPress?.press, "an older press does not overwrite a newer press-less assignment")
        XCTAssertEqual(split.heardAssignment?.sequence, 90)
        XCTAssertEqual(split.heardAssignment?.owesReveal, false)

        split.heardPress = nil
        navigation.hearPress(batch(100, row: rowA, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 100)
        XCTAssertEqual(split.heardPress?.press?.row, rowA, "with nothing heard, a press with no router op is heard")
        XCTAssertNil(debt(), "and owes no reveal")

        split.heardAssignment = (70, true)
        split.heardPress = nil
        navigation.hearPress(batch(60, row: nil, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 60)
        XCTAssertNil(split.heardPress?.press)
        XCTAssertEqual(debt(), 70, "an older assignment leaves a newer held reveal debt")

        // A press of a list the split does not record is not the split's
        split.pressedLists.remove(books)
        navigation.hearPress(batch(110, row: rowA, router: true))
        XCTAssertEqual(split.heardPress?.sequence, 110)
        XCTAssertNil(split.heardPress?.press, "with the list unrecorded, a press's router batch is heard as an assignment with no press")
        XCTAssertEqual(split.heardAssignment?.sequence, 110)
        XCTAssertEqual(split.heardAssignment?.owesReveal, false, "and clears the held debt")

        navigation.hearPress(batch(120, row: rowA, router: false))
        XCTAssertEqual(split.heardPress?.sequence, 110)
        XCTAssertNil(split.heardPress?.press, "with the list unrecorded, a press with no router op is not heard")
        XCTAssertEqual(split.heardAssignment?.sequence, 110)
        XCTAssertEqual(split.heardAssignment?.owesReveal, false)
    }

    /// LLP 1127 D14: `SplitIOS.show` forgets the heard assignment it read. UIKit calls out during a column's write,
    /// and a press's assignment whose batch is applied there owes a reveal of its own, which that projection leaves.
    func testAProjectionLeavesARevealDebtHeardDuringItsWrite() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        try tap(session, "row-a")
        until("the book beside the list") {
            !split.controller.isCollapsed && split.detailRoutes.count == 1 && !navigation.syncOwed && !agent.nativeInFlight()
        }
        let list = try XCTUnwrap(split.shown.first), books = try node(session, "books").id
        var newer = wireBatch([["op": "router", "location": "/x"]])
        newer.sequence = 9
        newer.splitPress = SplitPress(row: try node(session, "row-b").id, list: books, writesRouter: true)
        split.pressedLists.insert(books) // as `listPress` leaves it
        split.heardAssignment = (5, true)
        var heard = false
        try withNavigationStackWrites(shouldRefuse: { _, _ in false }, observe: { nav, _, _ in
            guard nav === split.detail, !heard else { return }
            heard = true
            navigation.hearPress(newer)
        }) {
            XCTAssertTrue(split.show([list], animated: false), "the projection went through")
        }
        XCTAssertTrue(heard, "the projection wrote the detail column")
        XCTAssertEqual(split.heardAssignment?.sequence, 9, "the assignment heard during the write stays")
        XCTAssertEqual(split.heardAssignment?.owesReveal, true, "and still owes its reveal")
    }

    /// LLP 1127 D14: `SplitIOS.show` pays the reveal it read only while that assignment is still the newest heard.
    /// An assignment no press made, heard during a column's write, takes the reveal away, so the folded list stays
    /// in front with the page kept behind it and that assignment left for the next projection.
    func testAProjectionPaysNoRevealAnAssignmentHeardDuringItsWriteTook() throws {
        let session = try boot(), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let split = try split(session)
        try tap(session, "row-page")
        until("the page is pushed") { split.nested && split.shown.count == 2 && !agent.nativeInFlight() }
        let root = try XCTUnwrap(split.shown.first), page = try XCTUnwrap(split.detailRoutes.first)
        split.list.popViewController(animated: true)
        until("the list shows") { !split.nested && !agent.nativeInFlight() }
        XCTAssertTrue(split.kept.first === page, "UIKit keeps the page")
        let listDelegate = split.list.delegate, detailDelegate = split.detail.delegate
        split.list.delegate = nil
        split.detail.delegate = nil
        defer { split.list.delegate = listDelegate; split.detail.delegate = detailDelegate }
        split.list.setViewControllers([root, UIViewController()], animated: false)
        var newer = wireBatch([["op": "router", "location": "/x"]])
        newer.sequence = 9
        split.heardAssignment = (5, true)
        var heard = false
        try withNavigationStackWrites(shouldRefuse: { _, _ in false }, observe: { nav, _, _ in
            guard nav === split.list, !heard else { return }
            heard = true
            navigation.hearPress(newer)
        }) {
            XCTAssertTrue(split.show([root, page], animated: false), "the projection went through")
        }
        XCTAssertTrue(heard, "the projection wrote the list column")
        waitForMainQueue("the turn a reveal would come in")
        XCTAssertTrue(!split.nested && split.kept.first === page, "the list stays in front, the page behind it")
        XCTAssertEqual(split.heardAssignment?.sequence, 9, "the assignment heard during the write stays")
        XCTAssertEqual(split.heardAssignment?.owesReveal, false, "and owes no reveal")
    }

    /// LLP 1127 D3, D14: a detail route keyed by state rather than a router arrives in a batch with no `router` op;
    /// the press of the split's row that made the batch still credits that base and owes no reveal.
    func testADetailArrivingWithoutARouterOpCreditsItsPressedRow() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        until("expanded") { !split.controller.isCollapsed && !navigation.syncOwed && !agent.nativeInFlight() }
        let root = try XCTUnwrap(navigation.container)
        let list = try XCTUnwrap(split.shown.first)
        let books = try node(session, "books").id, row = try node(session, "row-press").id
        session.presenter.onCovers = nil
        let detail: UInt32 = 900_001
        var batch = wireBatch([
            ["op": "create", "id": detail, "kind": "column", "props": ["navigationKey": "requested-detail"]],
            ["op": "children", "id": root.id, "ids": [list.node.id, detail]],
            ["op": "props", "id": root.id, "set": ["navigationKey": "requested-detail"]]
        ])
        batch.sequence = session.runtime.sequence.newest + 1
        batch.splitPress = SplitPress(row: row, list: books, writesRouter: false)
        split.pressedLists.insert(books) // as `listPress` leaves it
        session.presenter.apply(batch)
        XCTAssertEqual(split.detailRoutes.last?.key, "requested-detail")
        XCTAssertEqual(split.pressedRows[detail]?.row, row, "the pressed row is credited without a router op")
        XCTAssertNil(split.heardAssignment, "a batch with no router op owes no reveal")
    }

    /// A batch of collection snapshots alone, or of `present` ops alone, skips the presenter's passes and the
    /// projection (`applySnapshots`, `applyPresentOnly`); one a split's row's press made is projected all the same,
    /// since the columns' write of its sync tells the sidebar the detail's row again.
    func testABatchARowsPressMadeIsProjected() throws {
        let session = try boot(size: CGSize(width: 1100, height: 800), width: .regular), agent = Agent(session: session)
        let split = try split(session), navigation = session.presenter.navigationHost
        until("expanded") { !split.controller.isCollapsed && !navigation.syncOwed && !agent.nativeInFlight() }
        let press = SplitPress(row: try node(session, "row-count").id, list: try node(session, "books").id, writesRouter: false)

        var snapshots = wireBatch([["op": "collections", "items": []]])
        var synced = navigation.syncCalls
        session.presenter.apply(snapshots)
        XCTAssertEqual(navigation.syncCalls, synced, "snapshots alone are not projected")
        split.pressedLists.insert(press.list) // as `listPress` leaves it
        snapshots.splitPress = press
        session.presenter.apply(snapshots)
        XCTAssertGreaterThan(navigation.syncCalls, synced, "a row's press's snapshot batch is")
        XCTAssertFalse(split.pressedLists.contains(press.list), "and its column write clears the record")

        var present = wireBatch([["op": "present", "id": Int(press.list), "property": "opacity", "x": 1.0, "y": 0.0]])
        synced = navigation.syncCalls
        session.presenter.apply(present)
        XCTAssertEqual(navigation.syncCalls, synced, "present ops alone are not projected")
        split.pressedLists.insert(press.list) // as `listPress` leaves it
        present.splitPress = press
        session.presenter.apply(present)
        XCTAssertGreaterThan(navigation.syncCalls, synced, "a row's press's present batch is")
        XCTAssertFalse(split.pressedLists.contains(press.list), "and its column write clears the record")
    }

    private func booksList(_ session: ExactSession) throws -> GroupedListView {
        let books = try node(session, "books").id
        let host = try XCTUnwrap(session.presenter.groupedLists as? GroupedListHost)
        until("the list is laid out") { host.lists[books] != nil }
        return try XCTUnwrap(host.lists[books])
    }

    private func selectedRows(_ list: GroupedListView) -> [UInt32] {
        (list.collection.indexPathsForSelectedItems ?? []).compactMap { list.source.itemIdentifier(for: $0) }
    }
}

/// An app's navigation delegate for N1 that, once armed, pops N1 off N0 when N1 shows its first route.
private final class PopsTheDetailOffTheList: NSObject, UINavigationControllerDelegate {
    private let list: UINavigationController
    var armed = false
    private(set) var popped = false

    init(_ list: UINavigationController) { self.list = list }

    func navigationController(_ nav: UINavigationController, didShow viewController: UIViewController, animated: Bool) {
        guard armed, nav.viewControllers.first === viewController else { return }
        armed = false
        popped = true
        list.popViewController(animated: true)
    }
}
#endif
