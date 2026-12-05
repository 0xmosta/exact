#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// Regression and fresh-build differential tests for #3324: after any commit that
/// changes a tab route's bottom-edge scroller, the mounted route's frame and
/// scroller insets match a fresh build of the same tree.
final class NavigationBottomEdgeIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?
    private var plan = Data()

    override func tearDown() {
        session?.destroy()
        session = nil
        window?.isHidden = true
        window = nil
        UIView.setAnimationsEnabled(true)
        super.tearDown()
    }

    private func fixture(_ scene: UIWindowScene) throws -> (ExactSession, UITabBarController) {
        let path = try XCTUnwrap(
            ProcessInfo.processInfo.environment["EXACT_BOTTOM_EDGE_SWAP_PLAN"],
            "build.mjs --test --ios compiles bottom-edge-swap.contract"
        )
        let bytes = try Data(contentsOf: URL(fileURLWithPath: path))
        plan = bytes
        let session = ExactApp.shared.makeSession(label: "bottom-edge-swap")
        self.session = session
        let view = ExactView(session: session)
        let host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: bytes, size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        try settle(route: "home")
        return (session, tabs)
    }

    private func shown(_ testId: String) -> NodeView? {
        session?.presenter.views.values.first { $0.props["testId"] == testId && $0.window != nil }
    }

    private func node(_ testId: String) throws -> NodeView {
        try XCTUnwrap(
            shown(testId) ?? session?.presenter.views.values.first { $0.props["testId"] == testId },
            "missing \(testId)"
        )
    }

    private func box(_ view: UIView) -> CGRect { view.convert(view.bounds, to: nil) }

    private func settle(route name: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let session = try XCTUnwrap(session, file: file, line: line)
        let agent = Agent(session: session)
        waitFor("route \(name) settled") {
            self.window?.layoutIfNeeded()
            let nav = session.presenter.navigationHost
            let active = nav.activeRoute
            return active?.node.props["testId"] == "route-\(name)"
                && active?.viewIfLoaded?.window != nil
                && active?.navigationController?.transitionCoordinator == nil
                && !nav.transitioning
                && !agent.nativeInFlight()
                && !nav.coversAnswerOwed
                && !session.ownerInFlight
                && active?.bottomEdge.probe == .idle
        }
        window?.layoutIfNeeded()
    }

    private func press(_ testId: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let session = try XCTUnwrap(session, file: file, line: line)
        session.presenter.press(try node(testId).id)
    }

    private func pressAndSettle(_ testId: String, route name: String = "home", file: StaticString = #filePath, line: UInt = #line) throws {
        try press(testId, file: file, line: line)
        try settle(route: name, file: file, line: line)
    }

    /// Reads the currently mounted runner's journal before any rebuild and fails if
    /// covers exhausted their 8-pass bound.
    private func assertCoversSettled(_ context: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let session = try XCTUnwrap(session, file: file, line: line)
        let logs = session.agent(#"{"op":"logs","since":0}"#)
        XCTAssertFalse(
            logs.contains("did not settle in 8 passes"),
            "\(context): mounted runner logged unsettled covers: \(logs)",
            file: file, line: line
        )
    }

    private func rebuild(route name: String, file: StaticString = #filePath, line: UInt = #line) throws {
        try assertCoversSettled("mounted runner before rebuild (\(name))", file: file, line: line)
        let session = try XCTUnwrap(session, file: file, line: line)
        let applied: Bool = session.apply(plan, label: "rebuild")
        XCTAssertTrue(applied, "fresh rebuild succeeded", file: file, line: line)
        try settle(route: name, file: file, line: line)
    }

    private struct Snapshot {
        let routeBox: CGRect
        let nodeBox: CGRect
        let scrollInsets: UIEdgeInsets?
        let endLineMaxY: CGFloat?
        let absFooterMaxY: CGFloat?
        let edgeOwned: Bool
    }

    private func capture(_ testId: String, route name: String = "home", file: StaticString = #filePath, line: UInt = #line) throws -> Snapshot {
        let session = try XCTUnwrap(session, file: file, line: line)
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute, file: file, line: line)
        let target = try node(testId)
        return Snapshot(
            routeBox: box(route.node),
            nodeBox: box(target),
            scrollInsets: target.scrollView?.adjustedContentInset,
            endLineMaxY: shown("end-line").map { box($0).maxY },
            absFooterMaxY: shown("abs-footer").map { box($0).maxY },
            edgeOwned: route.edgeScroll === target
        )
    }

    /// Asserts that `testId`'s route frame, scroller frame, scroll insets, and any
    /// inner end-line or absolute footer match a fresh build of the exact same state.
    private func assertMatchesFreshBuild(
        _ testId: String,
        route name: String = "home",
        underBar: Bool? = nil,
        file: StaticString = #filePath,
        line: UInt = #line
    ) throws {
        try assertCoversSettled("\(name)/\(testId) before rebuild", file: file, line: line)
        let session = try XCTUnwrap(session, file: file, line: line)
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute, file: file, line: line)
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController, file: file, line: line)
        let before = try capture(testId, route: name, file: file, line: line)
        let surfaceBox = box(route.surface)
        let stack = try XCTUnwrap(route.stack, file: file, line: line)
        let tabBarAtFoot = session.presenter.navigationHost.bottomTabBar(route, in: stack) == .reached
        if let underBar {
            if underBar {
                XCTAssertTrue(before.edgeOwned, "\(testId) owns the route's bottom edge before rebuild", file: file, line: line)
                XCTAssertEqual(before.nodeBox.maxY, before.routeBox.maxY, accuracy: 0.5, "\(testId) reaches the route's bottom", file: file, line: line)
                if tabBarAtFoot {
                    XCTAssertEqual(before.nodeBox.maxY, box(tabs.tabBar).maxY, accuracy: 0.5, "\(testId) runs under the bottom tab bar", file: file, line: line)
                }
            } else {
                XCTAssertLessThanOrEqual(
                    before.nodeBox.maxY, surfaceBox.maxY - route.surface.safeAreaInsets.bottom + 0.5,
                    "\(testId) ends above the route's bottom safe area", file: file, line: line
                )
            }
        }

        try rebuild(route: name, file: file, line: line)

        let fresh = try capture(testId, route: name, file: file, line: line)
        XCTAssertEqual(before.routeBox.height, fresh.routeBox.height, accuracy: 0.5,
                       "route height after swap (\(before.routeBox.height)) must match fresh build (\(fresh.routeBox.height))", file: file, line: line)
        XCTAssertEqual(before.routeBox.maxY, fresh.routeBox.maxY, accuracy: 0.5,
                       "route bottom after swap (\(before.routeBox.maxY)) must match fresh build (\(fresh.routeBox.maxY))", file: file, line: line)
        XCTAssertEqual(before.nodeBox.height, fresh.nodeBox.height, accuracy: 0.5,
                       "\(testId) height after swap (\(before.nodeBox.height)) must match fresh build (\(fresh.nodeBox.height))", file: file, line: line)
        XCTAssertEqual(before.nodeBox.maxY, fresh.nodeBox.maxY, accuracy: 0.5,
                       "\(testId) bottom after swap (\(before.nodeBox.maxY)) must match fresh build (\(fresh.nodeBox.maxY))", file: file, line: line)
        if let beforeInsets = before.scrollInsets, let freshInsets = fresh.scrollInsets {
            XCTAssertEqual(beforeInsets.top, freshInsets.top, accuracy: 0.5,
                           "\(testId) top inset after swap (\(beforeInsets.top)) must match fresh build (\(freshInsets.top))", file: file, line: line)
            XCTAssertEqual(beforeInsets.bottom, freshInsets.bottom, accuracy: 0.5,
                           "\(testId) bottom inset after swap (\(beforeInsets.bottom)) must match fresh build (\(freshInsets.bottom))", file: file, line: line)
        }
        if let beforeEnd = before.endLineMaxY, let freshEnd = fresh.endLineMaxY {
            XCTAssertEqual(beforeEnd, freshEnd, accuracy: 0.5,
                           "end-line maxY after swap (\(beforeEnd)) must match fresh build (\(freshEnd))", file: file, line: line)
        }
        if let beforeAbs = before.absFooterMaxY, let freshAbs = fresh.absFooterMaxY {
            XCTAssertEqual(beforeAbs, freshAbs, accuracy: 0.5,
                           "abs-footer maxY after swap (\(beforeAbs)) must match fresh build (\(freshAbs))", file: file, line: line)
        }
    }

    func testReplacingAScrollerWithAnotherOrVirtualizedListKeepsTheBottomEdge() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        _ = try fixture(scene)
        let initial = try node("content")
        try pressAndSettle("load")
        let replaced = try node("content")
        XCTAssertNotEqual(initial.id, replaced.id, "loading scroll was replaced by a new scroll")
        try assertMatchesFreshBuild("content", underBar: true)

        // Same id ("content") -> virtualized list.
        try pressAndSettle("home-loading")
        try pressAndSettle("home-list-same")
        try assertMatchesFreshBuild("content", underBar: true)

        // Different id ("feed") -> virtualized list.
        try pressAndSettle("home-loading")
        try pressAndSettle("home-list-diff")
        XCTAssertEqual(try node("content").props["id"], "feed")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    func testReplacingAScrollerBelowAButtonKeepsTheBottomEdgeAcrossNavigation() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, tabs) = try fixture(scene)
        try pressAndSettle("toggle-button")
        let initial = try node("content")
        try pressAndSettle("above-button")
        let replaced = try node("content")
        XCTAssertNotEqual(initial.id, replaced.id)

        let immediate = try capture("content")
        let immediateRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        XCTAssertTrue(immediate.edgeOwned, "replacement owns the bottom edge immediately after swap")
        XCTAssertNil(immediateRoute.collapseScroll, "the button above keeps the scroller off the top collapse edge")
        XCTAssertEqual(immediate.nodeBox.maxY, box(immediateRoute.surface).maxY, accuracy: 0.5, "replacement reaches the route's bottom immediately")

        // Push and Back, then tab round trip: the replaced scroller stays at full height throughout.
        try pressAndSettle("open-detail", route: "detail")
        try pressAndSettle("detail-back", route: "home")
        try pressAndSettle("tab-other", route: "other")
        try pressAndSettle("tab-home", route: "home")
        XCTAssertFalse(tabs.tabBar.isHidden)
        try assertMatchesFreshBuild("content", underBar: true)

        let fresh = try capture("content")
        XCTAssertEqual(immediate.nodeBox.height, fresh.nodeBox.height, accuracy: 0.5, "immediate height matches fresh build")
        XCTAssertEqual(immediate.nodeBox.maxY, fresh.nodeBox.maxY, accuracy: 0.5, "immediate bottom matches fresh build")
    }

    /// Fresh-build differential across all tree shapes raised in rounds 4–6:
    /// wrapping flex column, `calc(200% - 100vh)`, two equal flex items,
    /// `content-box` route with `100vh` scroller and absolute footer, partway
    /// min-height/fixed/min+max gaps, fixed height at the bar, and binding/unbinding `max-height`.
    func testFreshBuildDifferentialAcrossLayoutShapes() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)

        // 1. Wrapping flex column (round 6 finding 1): 32 pt row + min-height calc(100vh - 60px).
        try pressAndSettle("toggle-wrap-column")
        try pressAndSettle("home-wrap-column")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("home-loading")
        try pressAndSettle("toggle-wrap-column")

        // 2. height="calc(200% - 100vh)" flex-shrink=0 (round 6 finding 2).
        try pressAndSettle("home-calc-200")
        try assertMatchesFreshBuild("content", underBar: true)

        // 3. Two equal flex items in the tabpanel column (round 6 finding 3).
        try pressAndSettle("home-loading")
        try pressAndSettle("toggle-split-flex")
        try pressAndSettle("home-split-half")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("home-loading")
        try pressAndSettle("toggle-split-flex")

        // 4. height="100%" box-sizing="content-box" route + 100vh scroller + absolute bottom=0 footer (round 5 finding 2).
        try pressAndSettle("toggle-content-box")
        try pressAndSettle("toggle-abs-footer")
        try pressAndSettle("home-plain")
        try pressAndSettle("home-overflow-footer")
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let stack = try XCTUnwrap(route.stack)
        if session.presenter.navigationHost.bottomTabBar(route, in: stack) == .reached {
            XCTAssertEqual(box(try node("abs-footer")).maxY, box(route.surface).maxY - route.surface.safeAreaInsets.bottom, accuracy: 0.5,
                           "absolute bottom=0 footer sits above the tab bar")
        }
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-abs-footer")
        try pressAndSettle("toggle-content-box")

        // 5. Partway gaps: growing min-height (reaches), fixed height (short), and min+binding max (short) (round 5 finding 1).
        try pressAndSettle("home-loading")
        try pressAndSettle("home-min-partway")
        try assertMatchesFreshBuild("content", underBar: true)

        try pressAndSettle("home-loading")
        try pressAndSettle("home-fixed-partway")
        let partwayRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let partwaySafeEdge = box(partwayRoute.surface).maxY - partwayRoute.surface.safeAreaInsets.bottom
        let partwayContent = try node("content")
        let partwayOverlap = max(0, box(partwayContent).maxY - partwaySafeEdge)
        if partwayRoute.surface.safeAreaInsets.bottom > 20 {
            XCTAssertGreaterThan(partwayOverlap, 10, "partway fixed-height scroller overlaps the bottom safe area")
            XCTAssertEqual(box(try node("end-line")).maxY, partwaySafeEdge - 12, accuracy: 0.5,
                           "partway fixed-height scroller keeps its measured bottom safe-area inset so bottom-aligned content clears the tab bar")
            if case .inset(_, let bottom)? = session.presenter.navigationHost.covers[partwayContent.id] {
                XCTAssertEqual(bottom, partwayOverlap, accuracy: 0.5, "reported bottom cover inset preserves measured safe-area overlap")
            } else {
                XCTFail("expected bottom cover inset on partway fixed-height scroller")
            }
        }
        try assertMatchesFreshBuild("content")
        if partwayRoute.surface.safeAreaInsets.bottom > 20 {
            let freshPartwayRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
            let freshSafeEdge = box(freshPartwayRoute.surface).maxY - freshPartwayRoute.surface.safeAreaInsets.bottom
            XCTAssertEqual(box(try node("end-line")).maxY, freshSafeEdge - 12, accuracy: 0.5,
                           "fresh build of partway fixed-height scroller keeps bottom-aligned content clear of the tab bar")
        }

        try pressAndSettle("home-loading")
        try pressAndSettle("home-min-max-partway")
        let minMaxRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let minMaxSafeEdge = box(minMaxRoute.surface).maxY - minMaxRoute.surface.safeAreaInsets.bottom
        let minMaxContent = try node("content")
        let minMaxOverlap = max(0, box(minMaxContent).maxY - minMaxSafeEdge)
        if minMaxRoute.surface.safeAreaInsets.bottom > 45 {
            XCTAssertGreaterThan(minMaxOverlap, 30, "min-max partway scroller grows to its max-height into the bottom safe area")
            if case .inset(_, let bottom)? = session.presenter.navigationHost.covers[minMaxContent.id] {
                XCTAssertEqual(bottom, minMaxOverlap, accuracy: 0.5, "min-max partway scroller reports measured safe-area overlap")
            } else {
                XCTFail("expected bottom cover inset on min-max partway scroller")
            }
        }
        try assertMatchesFreshBuild("content")

        // 6. Fixed height at the bar and binding/unbinding max-height (round 4 finding 1).
        try pressAndSettle("home-loading")
        try pressAndSettle("home-fixed-at-bar")
        let fixedBox = box(try node("content"))
        let fixedEnd = box(try node("end-line"))
        XCTAssertEqual(fixedEnd.maxY, fixedBox.maxY - 12, accuracy: 0.5, "fixed-height scroller at bar keeps 12 pt inner padding without extra gutter")
        try assertMatchesFreshBuild("content", underBar: false)

        try pressAndSettle("home-scroll")
        try pressAndSettle("toggle-button")
        try pressAndSettle("home-max-binding")
        try assertCoversSettled("binding max-height after swap")
        try pressAndSettle("open-detail", route: "detail")
        try pressAndSettle("detail-back", route: "home")
        try pressAndSettle("tab-other", route: "other")
        try pressAndSettle("tab-home", route: "home")
        try assertMatchesFreshBuild("content", underBar: false)

        try pressAndSettle("home-scroll")
        try pressAndSettle("home-wrapped-max-binding")
        try assertMatchesFreshBuild("content", underBar: false)

        try pressAndSettle("home-max-unbinding")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    func testRemovingAddingMovingAndCreditedPaddingMatchFreshBuild() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)

        // Scroller removed -> ends above bar; scroller added later -> runs under bar.
        try pressAndSettle("home-plain")
        try assertMatchesFreshBuild("content", underBar: false)
        try pressAndSettle("home-scroll")
        try assertMatchesFreshBuild("content", underBar: true)

        // Footer added under scroller -> ends above bar; footer removed -> runs under bar.
        try pressAndSettle("toggle-footer")
        try assertMatchesFreshBuild("content", underBar: false)
        try pressAndSettle("toggle-footer")
        try assertMatchesFreshBuild("content", underBar: true)

        // Scroller moved out of last place (trailing sibling), then back to last place.
        try pressAndSettle("home-reordered")
        try assertMatchesFreshBuild("content", underBar: false)
        try pressAndSettle("home-scroll")
        try assertMatchesFreshBuild("content", underBar: true)

        // Wrapped collapseScroll (no button above) with wrapper bottom padding flushes its
        // ancestor chain before reading safeAreaInsets and keeps bottom content clear of the tab bar.
        try pressAndSettle("home-wrapped")
        try pressAndSettle("toggle-pad-wrap")
        let wrappedRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        if wrappedRoute.surface.safeAreaInsets.bottom > 25 {
            let wrappedSafeEdge = box(wrappedRoute.surface).maxY - wrappedRoute.surface.safeAreaInsets.bottom
            XCTAssertEqual(box(try node("end-line")).maxY, wrappedSafeEdge - 12, accuracy: 0.5,
                           "wrapped collapseScroll with wrapper bottom padding keeps bottom-aligned content clear of the tab bar")
        }
        try assertMatchesFreshBuild("content")
        try pressAndSettle("home-loading")
        try pressAndSettle("home-wrapped")
        try assertMatchesFreshBuild("content")
        try pressAndSettle("toggle-pad-wrap")
        try assertMatchesFreshBuild("content", underBar: true)

        // Wrapper bottom padding added and removed below a button.
        try pressAndSettle("toggle-button")
        try pressAndSettle("home-wrapped")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-pad-wrap")
        try assertMatchesFreshBuild("content", underBar: false)
        try pressAndSettle("toggle-pad-wrap")
        try assertMatchesFreshBuild("content", underBar: true)

        // Credited authored bottom padding clears the safe area once, and removing it restores full height.
        try pressAndSettle("toggle-pad-bottom-safe")
        try pressAndSettle("home-filled")
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let expectedEndMaxY = box(route.surface).maxY - route.surface.safeAreaInsets.bottom - 12
        XCTAssertEqual(box(try node("end-line")).maxY, expectedEndMaxY, accuracy: 0.5, "credited padding clears safe area once")
        try assertMatchesFreshBuild("content")
        try pressAndSettle("toggle-pad-bottom-safe")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-button")

        // Overflowing title scroller with footer keeps UIKit's real bottom inset.
        try pressAndSettle("toggle-header")
        try pressAndSettle("toggle-footer")
        try pressAndSettle("home-overflow-footer")
        try assertMatchesFreshBuild("content")
    }

    func testSwappingOnAnUnselectedTabAndDuringPushKeepsTheBottomEdge() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)

        // Visit the other tab once so its route holds settled covers, then return to home.
        try pressAndSettle("tab-other", route: "other")
        try pressAndSettle("tab-home", route: "home")

        // Swap the unselected tab's scroller, then select it.
        try pressAndSettle("other-scroll", route: "home")
        try pressAndSettle("tab-other", route: "other")
        try assertMatchesFreshBuild("other-content", route: "other", underBar: true)

        // Repeat with a button above the unselected tab's scroller, swapped to a virtualized list.
        try pressAndSettle("tab-home", route: "home")
        try pressAndSettle("toggle-other-button", route: "home")
        try pressAndSettle("other-list", route: "home")
        try pressAndSettle("tab-other", route: "other")
        try assertMatchesFreshBuild("other-content", route: "other", underBar: true)

        // Mid-push swap on home -> detail while the push transition coordinator is active.
        try pressAndSettle("tab-home", route: "home")
        let currentTabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let nav = try XCTUnwrap(currentTabs.selectedViewController as? UINavigationController)
        let navigation = session.presenter.navigationHost
        var originalDetailId: UInt32?
        var pressSent = false
        var swappedDuringPush = false
        let ticker = SwapFrameTicker { [weak self] in
            guard let self, !swappedDuringPush,
                  let top = nav.topViewController as? RouteController,
                  top.node.props["testId"] == "route-detail",
                  nav.transitionCoordinator != nil,
                  top.view.window != nil else { return }
            if originalDetailId == nil {
                originalDetailId = self.shown("detail-content")?.id
            }
            if !pressSent, originalDetailId != nil, !session.ownerInFlight,
               let button = try? self.node("detail-scroll") {
                pressSent = true
                session.presenter.press(button.id)
                return
            }
            if pressSent, let orig = originalDetailId,
               let current = self.shown("detail-content"),
               current.id != orig,
               top.edgeScroll === current {
                swappedDuringPush = true
            }
        }
        let link = CADisplayLink(target: ticker, selector: #selector(SwapFrameTicker.tick))
        link.add(to: .main, forMode: .common)
        defer { link.invalidate() }

        try press("open-detail")
        waitFor("detail push started") { nav.viewControllers.count == 2 }
        XCTAssertNotNil(nav.transitionCoordinator, "push is animated")
        XCTAssertTrue(navigation.changing, "navigation reports transition in progress")

        try settle(route: "detail")
        link.invalidate()

        let orig = try XCTUnwrap(originalDetailId, "captured original detail scroller during push")
        XCTAssertTrue(swappedDuringPush, "replacement detail scroller mounted and owned the bottom edge during push")
        XCTAssertNotEqual(try node("detail-content").id, orig)
        try assertMatchesFreshBuild("detail-content", route: "detail", underBar: true)
    }

    /// Reviewer A round 7 finding 1 / round 8 finding 3: route padding masks `flex-grow`
    /// or intrinsic content size changes on a rejected scroller, with binding and nonbinding
    /// limits derived from the route's measured available height.
    func testMaskedConstraintAndContentGrowthInvalidateRejection() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let bottomInset = route.surface.safeAreaInsets.bottom
        let unpaddedAvail = route.surface.bounds.height - route.surface.safeAreaInsets.top - 32
        let paddedAvail = unpaddedAvail - bottomInset
        let bindingCap = Int(floor((paddedAvail + unpaddedAvail) / 2))
        let nonbindingCap = Int(ceil(unpaddedAvail + 200))
        let shortUnderBar: Bool? = bottomInset > 4 ? false : nil
        session.presenter.onInput?(try node("short-cap").id, "\(bindingCap)")
        session.presenter.onInput?(try node("tall-cap").id, "\(nonbindingCap)")
        try settle(route: "home")

        // 1. Scroller with derived binding height and flex-grow 0 -> 1 -> 0 below a 32 pt row.
        try pressAndSettle("home-masked-flex-grow")
        try assertMatchesFreshBuild("content", underBar: shortUnderBar)
        try pressAndSettle("toggle-raise-max")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-raise-max")
        try assertMatchesFreshBuild("content", underBar: shortUnderBar)

        // 2. Growing and shrinking child inside a max-height="100%" scroller.
        try pressAndSettle("home-loading")
        try pressAndSettle("home-masked-child-growth")
        try assertMatchesFreshBuild("content", underBar: shortUnderBar)
        try pressAndSettle("toggle-tall-child")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-tall-child")
        try assertMatchesFreshBuild("content", underBar: shortUnderBar)
    }

    /// Reviewer A round 7 finding 2: discovery traverses past 64 nested flex columns
    /// for both replacement `scroll` and virtualized `list`.
    func testDeeplyNestedReplacementScrollerAndListKeepTheBottomEdge() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        _ = try fixture(scene)

        try pressAndSettle("home-deep-scroll")
        try assertMatchesFreshBuild("content", underBar: true)

        try pressAndSettle("home-loading")
        try pressAndSettle("home-deep-list")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    /// Reviewer A round 7 finding 3: paint-only style updates and color transitions
    /// on a rejected fixed-height scroller keep the rejection without re-probing covers.
    func testPaintOnlyUpdatesAndColorTransitionsKeepRejectionWithoutProbing() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)

        try pressAndSettle("home-fixed-paint")
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let content = try node("content")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id)
        XCTAssertNil(route.edgeScroll)

        let reportsBeforePaint = session.presenter.navigationHost.coversReported
        try pressAndSettle("toggle-tint")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id, "paint-only update keeps rejection")
        XCTAssertEqual(session.presenter.navigationHost.coversReported, reportsBeforePaint,
                       "paint-only update must not clear and restore covers")

        // Moving or toggling flow on an absolutely positioned sibling settles at the fresh-build layout.
        let absBeforeX = box(try node("abs-nudge")).minX
        try pressAndSettle("nudge-abs")
        XCTAssertEqual(box(try node("abs-nudge")).minX, absBeforeX + 1, accuracy: 0.5,
                       "absolutely positioned sibling moved 1 pt horizontally")
        try assertMatchesFreshBuild("content", underBar: false)

        // Transitioning that sibling into and out of flow still matches a fresh build.
        try pressAndSettle("toggle-abs-in-flow")
        try assertMatchesFreshBuild("content", underBar: false)
        try pressAndSettle("toggle-abs-in-flow")
        try assertMatchesFreshBuild("content", underBar: false)

        // Color transition delivers intermediate style frames; none may clear rejection or report covers.
        try pressAndSettle("home-loading")
        try pressAndSettle("home-fixed-paint-transition")
        let transRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let transContent = try node("content")
        XCTAssertEqual(transRoute.bottomEdge.rejectedID, transContent.id)
        let startColor = transContent.style["background_color"]
        let reportsBeforeTransition = session.presenter.navigationHost.coversReported
        let t0 = session.now()
        session.clock = t0
        defer { session.clock = nil }
        try press("toggle-animated-tint")

        session.clock = t0 + 40
        session.apply(session.runtime.tick(now: t0 + 40))
        let midColor = transContent.style["background_color"]
        XCTAssertNotEqual(midColor, startColor, "mid-transition tick delivered an intermediate background color")
        XCTAssertEqual(transRoute.bottomEdge.rejectedID, transContent.id, "mid-transition style frame keeps rejection")
        XCTAssertEqual(session.presenter.navigationHost.coversReported, reportsBeforeTransition,
                       "mid-transition style frame must not re-probe covers")

        session.clock = t0 + 80
        session.apply(session.runtime.tick(now: t0 + 80))
        let lateColor = transContent.style["background_color"]
        XCTAssertNotEqual(lateColor, midColor, "later transition tick delivered another style frame")
        XCTAssertEqual(transRoute.bottomEdge.rejectedID, transContent.id, "later transition style frame keeps rejection")
        XCTAssertEqual(session.presenter.navigationHost.coversReported, reportsBeforeTransition,
                       "later transition style frame must not re-probe covers")

        session.clock = t0 + 160
        session.apply(session.runtime.tick(now: t0 + 160))
        session.clock = nil
        try settle(route: "home")
        XCTAssertNotEqual(transContent.style["background_color"], lateColor, "transition settled at target color")
        XCTAssertEqual(transRoute.bottomEdge.rejectedID, transContent.id, "completed color transition keeps rejection")
        XCTAssertEqual(session.presenter.navigationHost.coversReported, reportsBeforeTransition,
                       "color transition must not trigger any cover probe")
        try assertMatchesFreshBuild("content", underBar: false)
    }

    /// Reviewer A round 8 finding 1: a cover page with a large title and a riding filter
    /// row keeps its banded scroller layout height and native scroll-view bottom across a
    /// scroller replacement and a fresh rebuild, with zero unsettled-cover passes.
    func testCoverPageWithLargeTitleAndRidingBarMatchesFreshBuildOnRebuild() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        guard #available(iOS 26.0, *) else {
            throw XCTSkip("riding control bars require iOS 26")
        }
        let coverPlan = try fixturePlan("COVER_TABS")
        plan = coverPlan
        let session = ExactApp.shared.makeSession(label: "cover-tabs-riding-rebuild")
        self.session = session
        let view = ExactView(session: session)
        let host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: coverPlan, size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        try settle(route: "home")

        // Replace the cover route's scroller (`list` -> `riding` scroll under large title + filter row).
        try pressAndSettle("use-list")
        try pressAndSettle("use-riding")
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let stack = try XCTUnwrap(route.stack)
        guard session.presenter.navigationHost.bottomTabBar(route, in: stack) == .reached else {
            throw XCTSkip("bottom tab bar is not at the route's foot on this idiom")
        }
        waitFor("riding bar and bottom band settled") {
            let list = self.shown("list")
            return !route.ridingBars.isEmpty
                && (list?.pageBand.bottom ?? 0) > 0.5
                && !Agent(session: session).nativeInFlight()
                && !session.presenter.navigationHost.coversAnswerOwed
        }
        try assertCoversSettled("cover-tabs riding before rebuild")
        let beforeList = try node("list")
        let beforeSv = try XCTUnwrap(beforeList.scrollView)
        let beforeBox = box(beforeList)
        let beforeSvBox = box(beforeSv)
        XCTAssertEqual(beforeSvBox.maxY, box(route.surface).maxY, accuracy: 0.5,
                       "native scroll view extends under tab bar before rebuild")

        // Fresh rebuild of the riding cover page must preserve both layout height and native scroll-view bottom.
        try rebuild(route: "home")
        try assertCoversSettled("cover-tabs riding after rebuild")
        let freshRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let freshList = try node("list")
        let freshSv = try XCTUnwrap(freshList.scrollView)
        let freshBox = box(freshList)
        let freshSvBox = box(freshSv)
        XCTAssertFalse(freshRoute.ridingBars.isEmpty, "riding filter bar remains active after rebuild")
        XCTAssertGreaterThan(freshList.pageBand.bottom, 0.5, "bottom band remains active after rebuild")
        XCTAssertEqual(beforeBox.height, freshBox.height, accuracy: 0.5,
                       "riding scroller layout height after swap (\(beforeBox.height)) must match rebuild (\(freshBox.height))")
        XCTAssertEqual(freshSvBox.maxY, box(freshRoute.surface).maxY, accuracy: 0.5,
                       "native scroll view bottom (\(freshSvBox.maxY)) must reach route foot after rebuild")
        XCTAssertEqual(beforeSv.adjustedContentInset.bottom, freshSv.adjustedContentInset.bottom, accuracy: 0.5,
                       "bottom inset must match rebuild")
    }

    /// Reviewer A round 9 finding 1: shrinking or hiding an in-flow flat-leaf sibling beside a
    /// rejected scroller (both without `testId` as a `FlatLeaf` and with `testId` as a `NodeView`)
    /// forgets the remembered rejection and matches a fresh build, while paint-only style changes
    /// on that flat leaf keep the rejection without re-probing covers.
    func testFlatLeafSiblingShrinkAndVisibilityInvalidateRejection() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)

        // 1. Without `testId`: the painted box beside the scroller is a `FlatLeaf`.
        try pressAndSettle("home-flat-beside")
        let row = try node("beside-row")
        let leafIDs = try XCTUnwrap(session.presenter.flats.children(of: row.id), "beside-row holds a flat leaf")
        XCTAssertTrue(leafIDs.contains { session.presenter.flats.leaves[$0] != nil }, "painted box without testId is drawn as a FlatLeaf")
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let content = try node("content")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id, "20 pt flat box beside scroller rejects bottom-edge ownership")

        // Paint-only color change on the flat leaf keeps rejection without probing.
        let reportsBeforeFlatPaint = session.presenter.navigationHost.coversReported
        try pressAndSettle("toggle-flat-tint")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id, "paint-only update on flat leaf keeps rejection")
        XCTAssertEqual(session.presenter.navigationHost.coversReported, reportsBeforeFlatPaint,
                       "paint-only update on flat leaf must not re-probe covers")

        // Shrink the flat leaf from 20 pt to 0 pt while `rejectedID` is latched -> runs under tab bar.
        try pressAndSettle("toggle-flat-shrink")
        try assertMatchesFreshBuild("content", underBar: true)
        // Grow back 0 pt -> 20 pt -> scroller yields the bottom edge and latches `rejectedID`.
        try pressAndSettle("toggle-flat-shrink")
        let routeRegrown = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let contentRegrown = try node("content")
        XCTAssertEqual(routeRegrown.bottomEdge.rejectedID, contentRegrown.id)

        // Hide a zero-width flat leaf via `display: none` (style-only change on FlatLeaf, no frame op on scroller).
        try pressAndSettle("home-flat-beside-zero-w")
        let zeroWRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let zeroWContent = try node("content")
        XCTAssertEqual(zeroWRoute.bottomEdge.rejectedID, zeroWContent.id)
        try pressAndSettle("toggle-flat-hide")
        try assertMatchesFreshBuild("content", underBar: true)
        // Restore `display: flex` -> scroller returns above tab bar.
        try pressAndSettle("toggle-flat-hide")
        try assertMatchesFreshBuild("content", underBar: false)

        // 2. With `testId`: the same painted box is a `NodeView`.
        try pressAndSettle("home-view-beside")
        XCTAssertNotNil(shown("beside-box"), "painted box with testId is a NodeView")
        let viewRoute = try XCTUnwrap(session.presenter.navigationHost.activeRoute)
        let viewContent = try node("content")
        XCTAssertEqual(viewRoute.bottomEdge.rejectedID, viewContent.id)
        try pressAndSettle("toggle-flat-shrink")
        try assertMatchesFreshBuild("content", underBar: true)
        try pressAndSettle("toggle-flat-shrink")
        try assertMatchesFreshBuild("content", underBar: false)
    }

    /// Reviewer A round 10 finding 1: a translate transition that returns a rejected
    /// replacement scroller or its wrapper to its foot—through either `applyPresentOnly`
    /// or full `apply`—invalidates the rejection and replays the bottom-edge choice,
    /// while intermediate off-foot frames and horizontal-only translate ticks do not
    /// re-probe covers.
    func testTranslateTransitionOnScrollerAndWrapperReplaysBottomEdge() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let navigation = session.presenter.navigationHost

        // 1. Replacement flex scroller below a button (padded route) translated -40 pt off its foot -> transitions to 0.
        try pressAndSettle("toggle-button")
        try pressAndSettle("home-translate-scroller")
        let route = try XCTUnwrap(navigation.activeRoute)
        let content = try node("content")
        XCTAssertNil(route.collapseScroll)
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id, "initial vertical translate rejects scroller")
        XCTAssertNil(route.edgeScroll)
        try assertMatchesFreshBuild("content", underBar: false)

        // Direct `applyPresentOnly` path (controlReads == nil): off-foot tick skips navigation and covers;
        // zero-translate tick triggers `presentFootChanged` and reclaims the bottom edge.
        let fastRoute = try XCTUnwrap(navigation.activeRoute)
        let fastContent = try node("content")
        let syncsBeforeFast = navigation.syncCalls
        let reportsBeforeFast = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": fastContent.id, "property": "translate", "x": 0.0, "y": -20.0]]))
        XCTAssertEqual(navigation.syncCalls, syncsBeforeFast, "pure .present batch takes applyPresentOnly fast path")
        XCTAssertEqual(navigation.coversReported, reportsBeforeFast, "off-foot applyPresentOnly tick must not re-probe covers")
        session.presenter.apply(wireBatch([["op": "present", "id": fastContent.id, "property": "translate", "x": 0.0, "y": 0.0]]))
        try settle(route: "home")
        XCTAssertTrue(fastRoute.edgeScroll === fastContent, "applyPresentOnly returning translate to zero claims bottom edge")
        XCTAssertEqual(box(fastContent).maxY, box(fastRoute.surface).maxY, accuracy: 0.5, "reclaimed scroller reaches route foot")
        // Restore off-foot via `applyPresentOnly` -> drops bottom edge.
        session.presenter.apply(wireBatch([["op": "present", "id": fastContent.id, "property": "translate", "x": 0.0, "y": -40.0]]))
        try settle(route: "home")
        XCTAssertNil(fastRoute.edgeScroll, "applyPresentOnly moving off foot drops bottom edge")
        XCTAssertEqual(fastRoute.bottomEdge.rejectedID, fastContent.id)

        // Live runtime transition ticks (`-40 -> 0`, then reverse `0 -> -40`).
        let t0 = session.now()
        session.clock = t0
        defer { session.clock = nil }
        try press("toggle-shift-scroller")
        try settle(route: "home")

        // Intermediate frames stay off-foot and must not re-probe covers.
        let reportsMid = navigation.coversReported
        session.clock = t0 + 40
        session.apply(session.runtime.tick(now: t0 + 40))
        XCTAssertLessThan(fastContent.translatePx.y, -1, "mid-transition tick keeps vertical translate")
        XCTAssertEqual(navigation.coversReported, reportsMid, "off-foot intermediate tick must not re-probe covers")

        session.clock = t0 + 80
        session.apply(session.runtime.tick(now: t0 + 80))
        XCTAssertLessThan(fastContent.translatePx.y, -1)
        XCTAssertEqual(navigation.coversReported, reportsMid, "later off-foot tick must not re-probe covers")

        // Final tick reaches zero translate and reclaims the bottom edge.
        session.clock = t0 + 160
        session.apply(session.runtime.tick(now: t0 + 160))
        session.clock = nil
        try settle(route: "home")
        XCTAssertEqual(fastContent.translatePx.y, 0, accuracy: 0.01)
        XCTAssertTrue(fastRoute.edgeScroll === fastContent, "returning translate to zero claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // Reverse transition (`0 -> -40 pt`) releases the bottom edge and matches a fresh build.
        let t1 = session.now()
        session.clock = t1
        try press("toggle-shift-scroller")
        try settle(route: "home")
        session.clock = t1 + 40
        session.apply(session.runtime.tick(now: t1 + 40))
        try settle(route: "home")
        let reportsOff = navigation.coversReported
        session.clock = t1 + 80
        session.apply(session.runtime.tick(now: t1 + 80))
        XCTAssertEqual(navigation.coversReported, reportsOff, "subsequent off-foot ticks must not re-probe covers")
        session.clock = t1 + 160
        session.apply(session.runtime.tick(now: t1 + 160))
        session.clock = nil
        try settle(route: "home")
        try assertMatchesFreshBuild("content", underBar: false)

        // 2. Wrapper column around a replacement flex scroller transitioning translate `-40 -> 0`
        // via both `applyPresentOnly` and live runtime ticks.
        try pressAndSettle("home-translate-wrapper")
        let wrapRoute = try XCTUnwrap(navigation.activeRoute)
        let wrapNode = try node("translate-wrap")
        let wrapContent = try node("content")
        XCTAssertEqual(wrapRoute.bottomEdge.rejectedID, wrapContent.id, "translated wrapper rejects scroller")
        let wrapSyncs = navigation.syncCalls
        let wrapReportsFast = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": wrapNode.id, "property": "translate", "x": 0.0, "y": -20.0]]))
        XCTAssertEqual(navigation.syncCalls, wrapSyncs, "wrapper pure .present batch takes applyPresentOnly fast path")
        XCTAssertEqual(navigation.coversReported, wrapReportsFast, "off-foot wrapper applyPresentOnly tick must not probe")
        session.presenter.apply(wireBatch([["op": "present", "id": wrapNode.id, "property": "translate", "x": 0.0, "y": 0.0]]))
        try settle(route: "home")
        XCTAssertTrue(wrapRoute.edgeScroll === wrapContent, "applyPresentOnly wrapper returning to zero claims bottom edge")
        session.presenter.apply(wireBatch([["op": "present", "id": wrapNode.id, "property": "translate", "x": 0.0, "y": -40.0]]))
        try settle(route: "home")
        XCTAssertNil(wrapRoute.edgeScroll)

        let t2 = session.now()
        session.clock = t2
        try press("toggle-shift-wrap")
        try settle(route: "home")
        let wrapReportsMid = navigation.coversReported
        session.clock = t2 + 60
        session.apply(session.runtime.tick(now: t2 + 60))
        XCTAssertEqual(navigation.coversReported, wrapReportsMid, "off-foot wrapper tick must not re-probe covers")
        session.clock = t2 + 160
        session.apply(session.runtime.tick(now: t2 + 160))
        session.clock = nil
        try settle(route: "home")
        XCTAssertTrue(wrapRoute.edgeScroll === wrapContent, "wrapper returning to zero translate claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 3. Unpadded collapseScroll (no button above) returning translate `-40 -> 0` also claims `edgeScroll`.
        try pressAndSettle("toggle-button")
        try pressAndSettle("home-translate-scroller")
        let topRoute = try XCTUnwrap(navigation.activeRoute)
        let topContent = try node("content")
        XCTAssertEqual(topRoute.bottomEdge.rejectedID, topContent.id)
        XCTAssertNil(topRoute.edgeScroll)
        let tTop = session.now()
        session.clock = tTop
        try press("toggle-shift-scroller")
        try settle(route: "home")
        session.clock = tTop + 160
        session.apply(session.runtime.tick(now: tTop + 160))
        session.clock = nil
        try settle(route: "home")
        XCTAssertTrue(topRoute.edgeScroll === topContent, "unpadded collapseScroll returning translate to zero claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 4. Horizontal-only translateX on a rejected fixed-height scroller does not re-probe covers
        // on either live ticks or `applyPresentOnly`.
        try pressAndSettle("home-fixed-slide-x")
        let fixedRoute = try XCTUnwrap(navigation.activeRoute)
        let fixedContent = try node("content")
        XCTAssertEqual(fixedRoute.bottomEdge.rejectedID, fixedContent.id)
        let fixedSyncs = navigation.syncCalls
        let fixedReportsFast = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": fixedContent.id, "property": "translate", "x": 20.0, "y": 0.0]]))
        XCTAssertEqual(navigation.syncCalls, fixedSyncs)
        XCTAssertEqual(navigation.coversReported, fixedReportsFast, "horizontal translateX in applyPresentOnly must not probe")
        let t3 = session.now()
        session.clock = t3
        try press("toggle-slide-fixed-x")
        try settle(route: "home")
        let fixedReportsMid = navigation.coversReported
        session.clock = t3 + 40
        session.apply(session.runtime.tick(now: t3 + 40))
        session.clock = t3 + 80
        session.apply(session.runtime.tick(now: t3 + 80))
        session.clock = t3 + 160
        session.apply(session.runtime.tick(now: t3 + 160))
        session.clock = nil
        try settle(route: "home")
        XCTAssertEqual(navigation.coversReported, fixedReportsMid, "horizontal translateX ticks keep rejection without probing")
        try assertMatchesFreshBuild("content", underBar: false)
    }

    /// Reviewer A round 10 finding 2: shrinking the 20 pt flat-leaf sibling to zero during a
    /// reentrant navigation sync preserves the route invalidation across `heldSync` filtering
    /// and settles at the fresh-build height under the tab bar.
    func testReentrantSyncPreservesFlatLeafSiblingShrinkInvalidation() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let navigation = session.presenter.navigationHost
        let nav = try XCTUnwrap(navigation.primaryNavigation)

        try pressAndSettle("home-flat-beside")
        let row = try node("beside-row")
        let leafIDs = try XCTUnwrap(session.presenter.flats.children(of: row.id))
        XCTAssertTrue(leafIDs.contains { session.presenter.flats.leaves[$0] != nil }, "20 pt sibling is a FlatLeaf")
        let route = try XCTUnwrap(navigation.activeRoute)
        let content = try node("content")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id)
        XCTAssertNil(route.edgeScroll)

        let shrinkID = try node("toggle-flat-shrink").id
        let probe = NavigationLayoutProbe(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
        nav.view.addSubview(probe)
        defer { probe.removeFromSuperview() }
        var ranReentrant = false
        probe.run = {
            XCTAssertTrue(navigation.syncing, "layout callback runs reentrantly inside navigation sync")
            ranReentrant = true
            session.presenter.press(shrinkID)
        }
        probe.setNeedsLayout()
        nav.view.setNeedsLayout()

        navigation.resync()
        XCTAssertTrue(ranReentrant, "reentrant layout callback executed during sync")
        try settle(route: "home")
        XCTAssertTrue(route.edgeScroll === content, "reentrant flat-leaf shrink invalidates rejection and claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    /// Reviewer A round 11 finding 1: authored mutations committed inside a cover response
    /// by `Host::resize_rounds` (removing or shrinking a 20 pt sibling when the probe restores
    /// bottom padding) invalidate the retained rejection and settle at the fresh-build height,
    /// while a resize handler that updates prose on every height change beside a permanent
    /// sibling settles cleanly without exhausting the 8-pass cover bound.
    func testCoverResponseResizeHandlerMutationsReconsiderRejection() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let navigation = session.presenter.navigationHost

        // 1. Row `resize` handler removes the 20 pt sibling when Pass 2 restores bottom padding.
        try pressAndSettle("reset-resize")
        try pressAndSettle("home-resize-remove-beside")
        let removeRoute = try XCTUnwrap(navigation.activeRoute)
        let removeContent = try node("content")
        XCTAssertTrue(removeRoute.edgeScroll === removeContent,
                      "removing the 20 pt sibling in a cover response reconsiders rejection and claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 2. Row `resize` handler shrinks the 20 pt sibling's height 20 -> 0 (frame-only) in Pass 2.
        try pressAndSettle("home-loading")
        try pressAndSettle("reset-resize")
        try pressAndSettle("home-resize-shrink-beside")
        let shrinkRoute = try XCTUnwrap(navigation.activeRoute)
        let shrinkContent = try node("content")
        XCTAssertTrue(shrinkRoute.edgeScroll === shrinkContent,
                      "shrinking the 20 pt sibling to zero height in a cover response claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 3. Row `resize` handler updates text on every height change beside a permanent 20 pt sibling:
        // must settle without oscillating through 8 cover passes and match a fresh build.
        try pressAndSettle("home-loading")
        try pressAndSettle("reset-resize")
        try pressAndSettle("home-resize-observe-beside")
        let observeRoute = try XCTUnwrap(navigation.activeRoute)
        XCTAssertNil(observeRoute.edgeScroll, "permanent 20 pt sibling keeps scroller off the bottom edge")
        try assertMatchesFreshBuild("content", underBar: false)

        // 4. After rejection settles with a 20 pt sibling, increasing `additionalSafeAreaInsets.top`
        // fires the row's `resize` handler to shrink that sibling to zero (a single `.frame` op in
        // a cover response); the mounted scroller must claim the bottom edge.
        try pressAndSettle("home-loading")
        try pressAndSettle("reset-resize")
        try pressAndSettle("home-resize-settled-shrink-beside")
        let settledRoute = try XCTUnwrap(navigation.activeRoute)
        let settledContent = try node("content")
        XCTAssertNil(settledRoute.edgeScroll, "20 pt sibling initially rejects scroller")
        XCTAssertEqual(settledRoute.bottomEdge.rejectedID, settledContent.id)
        XCTAssertFalse(settledRoute.bottomEdge.refreshBandsAfterRestore, "rejection has settled")
        settledRoute.additionalSafeAreaInsets.top += 50
        settledRoute.view.setNeedsLayout()
        settledRoute.view.layoutIfNeeded()
        try settle(route: "home")
        try assertCoversSettled("settled additionalSafeAreaInsets.top resize shrink")
        let mountedAfterTop = try capture("content")
        XCTAssertTrue(mountedAfterTop.edgeOwned, "shrinking 20 pt sibling in settled cover response claims bottom edge")
        XCTAssertEqual(mountedAfterTop.nodeBox.maxY, box(settledRoute.surface).maxY, accuracy: 0.5)
        try rebuild(route: "home")
        let freshAfterTopRoute = try XCTUnwrap(navigation.activeRoute)
        freshAfterTopRoute.additionalSafeAreaInsets.top += 50
        freshAfterTopRoute.view.setNeedsLayout()
        freshAfterTopRoute.view.layoutIfNeeded()
        try settle(route: "home")
        let freshAfterTop = try capture("content")
        XCTAssertEqual(mountedAfterTop.nodeBox.height, freshAfterTop.nodeBox.height, accuracy: 0.5)
        XCTAssertEqual(mountedAfterTop.scrollInsets?.bottom ?? 0, freshAfterTop.scrollInsets?.bottom ?? 0, accuracy: 0.5)
        freshAfterTopRoute.additionalSafeAreaInsets.top = 0
        freshAfterTopRoute.view.setNeedsLayout()
        freshAfterTopRoute.view.layoutIfNeeded()
        try settle(route: "home")

        // 5. Two 20 pt siblings removed one per padding restore by the row's `resize` handler must
        // both be reconsidered within the 8-pass cover bound.
        try pressAndSettle("home-loading")
        try pressAndSettle("reset-resize")
        try pressAndSettle("home-resize-remove-two-beside")
        let twoRoute = try XCTUnwrap(navigation.activeRoute)
        let twoContent = try node("content")
        XCTAssertTrue(twoRoute.edgeScroll === twoContent,
                      "removing two 20 pt siblings across consecutive cover responses claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    /// Reviewer A round 11 finding 2: a height-dependent vertical transform (e.g. `scale="1 0.5"`
    /// whose `translateY` cancels the scale at the unpadded route height, or `scale` / `rotate`
    /// landing at that alignment, or a nested spine under such a wrapper) reconsiders a rejected
    /// scroller through both `applyPresentOnly` and live runtime ticks, while horizontal-only
    /// `translateX` on that scaled wrapper does not probe covers.
    func testHeightDependentVerticalTransformReconsidersRejectedScroller() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let navigation = session.presenter.navigationHost

        // 1. Flex wrapper with `scale="1 0.5"` and `translateY` animating 300 -> 0.25 * unpaddedH.
        try pressAndSettle("home-scale-translate-wrapper")
        let route = try XCTUnwrap(navigation.activeRoute)
        let wrap = try node("scale-wrap")
        let content = try node("content")
        let laidWrapMinY = route.node.convert(ControlBars.laid(wrap), from: wrap.superview).minY
        let unpaddedWrapH = route.node.bounds.maxY - laidWrapMinY
        let targetQuarter = Int(round(unpaddedWrapH))
        let targetY = CGFloat(targetQuarter) / 4.0
        session.presenter.onInput?(try node("scale-target").id, "\(targetQuarter)")
        try settle(route: "home")
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id, "initial 300 pt vertical translate rejects scroller")
        XCTAssertNil(route.edgeScroll)
        XCTAssertFalse(wrap.keepsFoot(scale: session.presenter.gridScale))

        // Horizontal-only translateX on the scaled wrapper must not re-probe covers in applyPresentOnly.
        let syncsBeforeX = navigation.syncCalls
        let reportsBeforeX = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": wrap.id, "property": "translate", "x": 20.0, "y": 300.0]]))
        XCTAssertEqual(navigation.syncCalls, syncsBeforeX, "pure .present takes applyPresentOnly fast path")
        XCTAssertEqual(navigation.coversReported, reportsBeforeX, "horizontal translateX on scaled wrapper must not probe")
        session.presenter.apply(wireBatch([["op": "present", "id": wrap.id, "property": "translate", "x": 0.0, "y": 300.0]]))
        XCTAssertEqual(navigation.coversReported, reportsBeforeX)

        // Direct `applyPresentOnly`: moving translateY to `targetY` (still displaced by 20.75 pt at padded height)
        // must reconsider the rejected candidate and claim the bottom edge at the unpadded height.
        session.presenter.apply(wireBatch([["op": "present", "id": wrap.id, "property": "translate", "x": 0.0, "y": Double(targetY)]]))
        try settle(route: "home")
        XCTAssertTrue(route.edgeScroll === content, "applyPresentOnly scaled wrapper landing at unpadded foot claims bottom edge")
        XCTAssertEqual(box(content).maxY, box(route.surface).maxY, accuracy: 0.5)
        // Move back to 300 via `applyPresentOnly` -> yields bottom edge.
        session.presenter.apply(wireBatch([["op": "present", "id": wrap.id, "property": "translate", "x": 0.0, "y": 300.0]]))
        try settle(route: "home")
        XCTAssertNil(route.edgeScroll)
        XCTAssertEqual(route.bottomEdge.rejectedID, content.id)

        // Horizontal-only runtime transition on the scaled wrapper must not probe covers.
        var clock = session.now()
        session.clock = clock
        defer { session.clock = nil }
        try press("toggle-scale-slide-x")
        try settle(route: "home")
        let reportsMidX = navigation.coversReported
        clock += 60
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        clock += 100
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertEqual(navigation.coversReported, reportsMidX, "horizontal translateX runtime ticks on scaled wrapper must not probe")

        // Live runtime transition `300 -> targetY` -> claims bottom edge and matches fresh build.
        clock += 10
        session.clock = clock
        try press("toggle-scale-shift")
        try settle(route: "home")
        clock += 60
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertNil(route.edgeScroll, "mid-transition scaled wrapper stays off bottom edge")
        clock += 100
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertTrue(route.edgeScroll === content, "runtime translate transition on scaled wrapper claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // Reverse transition `targetY -> 300` -> yields bottom edge and matches fresh build.
        let reverseRoute = try XCTUnwrap(navigation.activeRoute)
        clock = max(clock + 10, session.now())
        session.clock = clock
        try press("toggle-scale-shift")
        try settle(route: "home")
        clock += 160
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertNil(reverseRoute.edgeScroll, "reverse translate transition drops bottom edge")
        try assertMatchesFreshBuild("content")

        // 2. `scale` animating `0.8 -> 0.5` with `translateY = targetY` claims bottom edge.
        try pressAndSettle("home-scale-animate-wrapper")
        let scaleRoute = try XCTUnwrap(navigation.activeRoute)
        let scaleContent = try node("content")
        XCTAssertEqual(scaleRoute.bottomEdge.rejectedID, scaleContent.id)
        clock = max(clock + 10, session.now())
        session.clock = clock
        try press("toggle-scale-y-wide")
        try settle(route: "home")
        clock += 160
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertTrue(scaleRoute.edgeScroll === scaleContent, "scale transition landing on unpadded foot claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 3. `rotate` animating `45deg -> 0deg` on `scale="1 0.5"` wrapper with `translateY = targetY`.
        try pressAndSettle("home-scale-rotate-wrapper")
        let rotRoute = try XCTUnwrap(navigation.activeRoute)
        let rotContent = try node("content")
        XCTAssertEqual(rotRoute.bottomEdge.rejectedID, rotContent.id)
        clock = max(clock + 10, session.now())
        session.clock = clock
        try press("toggle-scale-rotate")
        try settle(route: "home")
        let reportsRotMid = navigation.coversReported
        clock += 60
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        XCTAssertEqual(navigation.coversReported, reportsRotMid, "mid-rotation tick stays off-foot and must not probe")
        clock += 100
        session.clock = clock
        session.apply(session.runtime.tick(now: clock))
        try settle(route: "home")
        XCTAssertTrue(rotRoute.edgeScroll === rotContent, "rotate returning to zero on scaled wrapper claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // 4. Nested spine: outer wrapper has fixed `scale="1 0.5"` + `translateY = targetY`,
        // inner wrapper animates `translateY: -40 -> 0` through `applyPresentOnly`.
        session.clock = nil
        try pressAndSettle("home-scale-nested-wrapper")
        let nestRoute = try XCTUnwrap(navigation.activeRoute)
        let nestInner = try node("scale-inner")
        let nestContent = try node("content")
        XCTAssertEqual(nestRoute.bottomEdge.rejectedID, nestContent.id)
        let nestReportsMid = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": nestInner.id, "property": "translate", "x": 0.0, "y": -20.0]]))
        XCTAssertEqual(navigation.coversReported, nestReportsMid, "off-foot inner wrapper tick must not probe")
        session.presenter.apply(wireBatch([["op": "present", "id": nestInner.id, "property": "translate", "x": 0.0, "y": 0.0]]))
        try settle(route: "home")
        XCTAssertTrue(nestRoute.edgeScroll === nestContent, "inner wrapper returning to foot under height-dependent outer claims bottom edge")
        XCTAssertEqual(box(nestContent).maxY, box(nestRoute.surface).maxY, accuracy: 0.5)

        // 5. 200 tiny scaleY ticks (`0.499 -> 0.500`, step `0.000005 < 0.00001`) on a centered wrapper
        // with `translateY = 0.25 * unpaddedH` must not lose the accumulated change in either
        // `applyPresentOnly` or a live runtime transition, while horizontal `scaleX` does not probe.
        try pressAndSettle("toggle-scale-y-wide") // reset `scaleYWide` back to true (`0.499`)
        try pressAndSettle("home-scale-tiny-wrapper")
        let tinyRoute = try XCTUnwrap(navigation.activeRoute)
        let tinyWrap = try node("scale-wrap")
        let tinyContent = try node("content")
        XCTAssertEqual(tinyWrap.scale.y, 0.499, accuracy: 0.0001)
        XCTAssertEqual(tinyRoute.bottomEdge.rejectedID, tinyContent.id, "scaleY=0.499 is 0.4 pt short at full height and rejected")
        XCTAssertNil(tinyRoute.edgeScroll)

        // Horizontal-only scaleX change on scaled wrapper must not probe covers.
        let exactScaleY = Double(tinyWrap.scale.y)
        let reportsBeforeScaleX = navigation.coversReported
        session.presenter.apply(wireBatch([["op": "present", "id": tinyWrap.id, "property": "scale", "x": 0.9, "y": exactScaleY]]))
        XCTAssertEqual(navigation.coversReported, reportsBeforeScaleX, "horizontal scaleX on scaled wrapper must not probe")
        session.presenter.apply(wireBatch([["op": "present", "id": tinyWrap.id, "property": "scale", "x": 1.0, "y": exactScaleY]]))
        XCTAssertEqual(navigation.coversReported, reportsBeforeScaleX)

        // 200 equal `applyPresentOnly` steps of +0.000005 from 0.499 to 0.500.
        for step in 1...200 {
            let sy = 0.499 + Double(step) * (0.001 / 200.0)
            session.presenter.apply(wireBatch([["op": "present", "id": tinyWrap.id, "property": "scale", "x": 1.0, "y": sy]]))
        }
        try settle(route: "home")
        XCTAssertTrue(tinyRoute.edgeScroll === tinyContent, "200 tiny scaleY ticks in applyPresentOnly claim bottom edge at 0.500")
        XCTAssertEqual(box(tinyContent).maxY, box(tinyRoute.surface).maxY, accuracy: 0.5)

        // Reset via `applyPresentOnly` to 0.499, then run 200 live 1 ms runtime ticks (`0.499 -> 0.500`).
        session.presenter.apply(wireBatch([["op": "present", "id": tinyWrap.id, "property": "scale", "x": 1.0, "y": 0.499]]))
        try settle(route: "home")
        XCTAssertNil(tinyRoute.edgeScroll)
        XCTAssertEqual(tinyRoute.bottomEdge.rejectedID, tinyContent.id)
        clock = max(clock + 10, session.now())
        session.clock = clock
        try press("toggle-scale-y-wide")
        try settle(route: "home")
        for _ in 1...200 {
            clock += 1
            session.clock = clock
            session.apply(session.runtime.tick(now: clock))
        }
        session.clock = nil
        try settle(route: "home")
        XCTAssertTrue(tinyRoute.edgeScroll === tinyContent, "200 tiny live scaleY ticks claim bottom edge at 0.500")
        try assertMatchesFreshBuild("content", underBar: true)
    }

    /// Holding a pressable flex wrapper (`-exact-press-scale < 1`) while a data commit replaces its
    /// loading scroller causes the unpadded probe to reject it; releasing or cancelling the press
    /// restores the wrapper's transform through `applyTransform` without a `.present` op, and must
    /// reconsider the rejection and reclaim the bottom edge.
    func testReleasingPressedWrapperReconsidersRejectedScroller() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "a floating tab bar and safe area require a hosted window scene")
        }
        let (session, _) = try fixture(scene)
        let navigation = session.presenter.navigationHost

        try pressAndSettle("home-press-wrap-swap")
        let route = try XCTUnwrap(navigation.activeRoute)
        let pressWrap = try node("press-wrap")
        let loading = try node("content")
        XCTAssertTrue(route.edgeScroll === loading, "unpressed wrapper lets loading scroller own bottom edge")

        // Hold press on the wrapper, then swap loading -> loaded while scaled below 1.
        pressWrap.pressed = true
        XCTAssertEqual(pressWrap.transform.d, 0.95, accuracy: 0.001, "held press scales wrapper below 1")
        try pressAndSettle("toggle-press-swap")
        let loaded = try node("content")
        XCTAssertFalse(loaded === loading, "loading scroller replaced by loaded scroller")
        XCTAssertNil(route.edgeScroll, "unpadded probe rejects scroller under pressed scaled wrapper")
        XCTAssertEqual(route.bottomEdge.rejectedID, loaded.id)

        // Cancel the press (no `.present` op); wrapper restores identity and scroller reclaims bottom edge.
        pressWrap.pressed = false
        waitFor("press release settled") { pressWrap.press.to == 1 && pressWrap.transform == .identity }
        try settle(route: "home")
        XCTAssertTrue(route.edgeScroll === loaded, "cancelling press on wrapper reconsiders rejection and claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)

        // Also cover deferred quick-tap release (`releaseWhenSeen` when released within `PressFeedback.unseen`).
        let route2 = try XCTUnwrap(navigation.activeRoute)
        let pressWrap2 = try node("press-wrap")
        pressWrap2.pressed = true
        try pressAndSettle("toggle-press-swap")
        let swappedBack = try node("content")
        XCTAssertNil(route2.edgeScroll)
        pressWrap2.press.start = CACurrentMediaTime()
        pressWrap2.pressed = false
        waitFor("deferred press release settled") { pressWrap2.press.to == 1 && pressWrap2.transform == .identity }
        try settle(route: "home")
        XCTAssertTrue(route2.edgeScroll === swappedBack, "deferred press release reconsiders rejection and claims bottom edge")
        try assertMatchesFreshBuild("content", underBar: true)
    }
}

private final class SwapFrameTicker: NSObject {
    private let body: () -> Void
    init(_ body: @escaping () -> Void) { self.body = body }
    @objc func tick() { body() }
}
#endif
