#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// Tests for UIKit navigation-bar Back projection (`UINavigationItem.backAction`, the font the named
/// control writes) and agent Back button aiming across inline-title shifts and mixed `appearance: none` headers.
final class NavigationBackIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?

    override func tearDown() {
        session?.destroy()
        session = nil
        window?.isHidden = true
        window = nil
        UIView.setAnimationsEnabled(true)
        super.tearDown()
    }

    private func until(_ what: String, _ seconds: Double = 8, file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) {
        let deadline = Date().addingTimeInterval(seconds)
        while !done(), Date() < deadline { RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01)) }
        XCTAssertTrue(done(), what, file: file, line: line)
    }

    private func node(_ testId: String) -> NodeView? {
        session?.presenter.views.values.first { $0.props["testId"] == testId }
    }

    private func stateInt(_ session: ExactSession, _ name: String) -> Int? {
        guard let data = session.agent("{\"op\":\"state\"}").data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let values = json["slots"] as? [String: Any] else { return nil }
        return values[name] as? Int
    }

    private func boot(_ fixture: String, in scene: UIWindowScene, compact: Bool = false) throws -> ExactSession {
        let plan = try fixturePlan(fixture)
        let session = ExactApp.shared.makeSession(label: fixture)
        self.session = session
        let view = ExactView(session: session)
        let host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.frame = compact ? CGRect(x: 0, y: 0, width: 402, height: 874) : CGRect(x: 0, y: 0, width: 393, height: 852)
        if compact { window.traitOverrides.horizontalSizeClass = .compact }
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        if session.firstDrawMs == nil { session.firstDrawMs = ExactEnv.wall() }
        return session
    }

    private func fixture(_ scene: UIWindowScene) throws -> (ExactSession, UITabBarController, UINavigationController) {
        let session = try boot("NAV_BACK_GUARD", in: scene)
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        session.presenter.press(try XCTUnwrap(node("tab-sessions")).id)
        until("sessions tab selected") { tabs.selectedIndex == 1 && session.presenter.navigationHost.primaryNavigation != nil }
        let nav = try XCTUnwrap(tabs.selectedViewController as? UINavigationController)
        until("sessions root settled") {
            nav.viewControllers.count == 1 && nav.transitionCoordinator == nil && !session.presenter.navigationHost.transitioning
                && nav.topViewController?.viewIfLoaded?.window != nil
        }
        return (session, tabs, nav)
    }

    private func pushRoute(_ testId: String, in nav: UINavigationController) throws {
        let session = try XCTUnwrap(self.session)
        let button = try XCTUnwrap(node(testId))
        session.presenter.press(button.id)
        until("\(testId) pushed and settled") {
            nav.viewControllers.count == 2 && nav.transitionCoordinator == nil && !session.presenter.navigationHost.transitioning
                && nav.topViewController?.viewIfLoaded?.window != nil
        }
        window?.layoutIfNeeded()
    }

    /// Presses UIKit's rendered navigation-bar Back control (`drawnBackControl`) through
    /// UIKit's real control dispatch so both `backAction` and any native pop behavior run.
    private func pressRenderedBackControl(on nav: UINavigationController, file: StaticString = #filePath, line: UInt = #line) throws {
        nav.navigationBar.layoutIfNeeded()
        let control = try XCTUnwrap(nav.navigationBar.drawnBackControl(), "navigation bar must render a Back control", file: file, line: line)
        let events: UIControl.Event = control.allControlEvents.contains(.primaryActionTriggered) ? .primaryActionTriggered : .touchUpInside
        control.sendActions(for: events)
    }

    func testBackActionRefusingWithConfirmationKeepsControllerAndOpensAlert() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar back button and confirmation dialogs require a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        try pushRoute("open-detail", in: nav)
        let detail = try XCTUnwrap(nav.topViewController)
        let home = nav.viewControllers[0]
        XCTAssertEqual(home.navigationItem.backButtonDisplayMode, .minimal)
        XCTAssertNil(home.navigationItem.backButtonTitle)
        XCTAssertNotNil(detail.navigationItem.backAction, "pushed route must own backAction")

        try pressRenderedBackControl(on: nav)
        until("confirmation dialog presented without popping") {
            self.stateInt(session, "leaves") == 1 && session.presenter.menus.confirmation != nil
        }
        XCTAssertEqual(nav.viewControllers.count, 2, "UIKit must not pop while handler refuses")
        XCTAssertIdentical(nav.topViewController, detail, "same pushed controller stays mounted")
        // If a transition coordinator is active, it belongs to presenting the confirmation alert, never popping detail -> home.
        if let tc = nav.transitionCoordinator {
            XCTAssertFalse(tc.viewController(forKey: .from) === detail && tc.viewController(forKey: .to) === home,
                           "no pop transition should have started")
        }
        until("alert presentation settled without popping") { nav.transitionCoordinator == nil }
        XCTAssertEqual(nav.viewControllers.count, 2)
        XCTAssertIdentical(nav.topViewController, detail)

        // Choosing Stay closes the dialog while keeping the pushed route mounted.
        session.presenter.press(try XCTUnwrap(node("cancel-leave")).id)
        until("stay closes alert while keeping detail mounted") {
            session.presenter.menus.confirmation == nil && nav.transitionCoordinator == nil
        }
        XCTAssertEqual(nav.viewControllers.count, 2)
        XCTAssertIdentical(nav.topViewController, detail)
        XCTAssertEqual(stateInt(session, "leaves"), 1)

        // Pressing Back again and confirming Leave pops once to root.
        try pressRenderedBackControl(on: nav)
        until("second confirmation dialog presented") {
            self.stateInt(session, "leaves") == 2 && session.presenter.menus.confirmation != nil
        }
        session.presenter.press(try XCTUnwrap(node("confirm-leave")).id)
        until("confirmed leave pops to root") {
            nav.viewControllers.count == 1 && nav.transitionCoordinator == nil && session.presenter.menus.confirmation == nil
        }
        XCTAssertEqual(stateInt(session, "leaves"), 2, "confirming must not invoke leaveSession twice")
    }

    func testBackActionRedirectingToAnotherTabSwitchesCleanlyOnce() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar back button requires a hosted window scene") }
        let (session, tabs, nav) = try fixture(scene)
        session.presenter.press(try XCTUnwrap(node("mode-redirect")).id)
        try pushRoute("open-detail", in: nav)
        let detail = try XCTUnwrap(nav.topViewController)

        try pressRenderedBackControl(on: nav)
        until("redirected to agents tab") {
            tabs.selectedIndex == 0 && self.stateInt(session, "leaves") == 1 && !session.presenter.navigationHost.transitioning
        }
        XCTAssertEqual(stateInt(session, "leaves"), 1, "leaveSession runs exactly once")
        XCTAssertEqual(tabs.selectedIndex, 0)
        XCTAssertEqual(nav.viewControllers.count, 2, "source tab stack stays intact after redirect")
        XCTAssertIdentical(nav.topViewController, detail)
    }

    func testBackActionNormalPopPressesOnceAndPreservesTitledAppearance() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar back button requires a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        session.presenter.press(try XCTUnwrap(node("mode-pop")).id)
        session.presenter.press(try XCTUnwrap(node("toggle-titled")).id)
        try pushRoute("open-detail", in: nav)
        let home = nav.viewControllers[0]
        XCTAssertEqual(home.navigationItem.backButtonDisplayMode, .default)
        XCTAssertEqual(home.navigationItem.backButtonTitle, "Agents")

        try pressRenderedBackControl(on: nav)
        until("normal pop completes") {
            nav.viewControllers.count == 1 && nav.transitionCoordinator == nil && !session.presenter.navigationHost.transitioning
        }
        XCTAssertEqual(stateInt(session, "leaves"), 1, "followPops must not fire a second press")
        XCTAssertNil(home.navigationItem.backAction, "root item must never keep a backAction")
    }

    func testBackActionWithoutAuthoredControlRoutesThroughRootNavigateBeforePop() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar back button requires a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        try pushRoute("open-plain", in: nav)
        let plain = try XCTUnwrap(nav.topViewController)

        try pressRenderedBackControl(on: nav)
        until("root navigate invoked and confirmation shown") {
            self.stateInt(session, "navigated") == 1 && session.presenter.menus.confirmation != nil
        }
        XCTAssertEqual(nav.viewControllers.count, 2)
        XCTAssertIdentical(nav.topViewController, plain)
    }

    func testRouteHatchBackActionIsNotClobberedByReprojection() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar back button requires a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        try pushRoute("open-detail", in: nav)
        let detail = try XCTUnwrap(nav.topViewController)
        let hatchID = UIAction.Identifier("app.custom.hatch.back")
        detail.navigationItem.backAction = UIAction(title: "Custom", identifier: hatchID) { _ in }

        // Force a re-projection pass (toggling Back title mutates `barSource`).
        session.presenter.press(try XCTUnwrap(node("detail-toggle-titled")).id)
        until("reprojection completes") { nav.viewControllers[0].navigationItem.backButtonTitle == "Agents" }
        XCTAssertEqual(detail.navigationItem.backAction?.identifier, hatchID, "hatch-owned backAction must survive reprojection")
    }

    func testAgentTapOnBackButtonSucceedsWithTwoTrailingButtonsShiftingInlineTitle() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar layout requires a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        try pushRoute("open-detail", in: nav)
        let bar = nav.navigationBar
        let agent = Agent(session: session)
        let back = try XCTUnwrap(node("back-detail"))

        if !bar.traitCollection.placesVerticalBar {
            let control = try XCTUnwrap(bar.drawnBackControl(), "drawnBackControl must locate Back")
            XCTAssertGreaterThanOrEqual(control.convert(control.bounds, to: bar).width, 20)
            let fallback = try XCTUnwrap(bar.drawnBackControlPublicFallback(), "public-API fallback must ignore the left-shifted inline title control")
            XCTAssertIdentical(fallback, control)
            let crowd = UIView(frame: bar.bounds)
            for _ in 0...TitleLookupLimit.limit { crowd.addSubview(UIView()) }
            bar.insertSubview(crowd, at: 0)
            defer { crowd.removeFromSuperview() }
            let itemTitle = try XCTUnwrap(nav.topViewController?.navigationItem.title)
            XCTAssertNil(try? bar.drawnTitleLabel(itemTitle)?.get(), "precondition: whole-bar title lookup hits its bound")
            let crowdedFallback = try XCTUnwrap(bar.drawnBackControlPublicFallback(), "public-API fallback must still ignore the shifted inline title in a crowded bar")
            XCTAssertIdentical(crowdedFallback, control)
            crowd.removeFromSuperview()
            // Crowding inside the shifted inline title control itself must not classify it as a second Back candidate.
            let titleLabel = try XCTUnwrap(bar.drawnTitleLabel(itemTitle)?.get())
            let titleControl = try XCTUnwrap(sequence(first: titleLabel as UIView, next: \.superview)
                .prefix(while: { $0 !== bar }).first(where: { $0 is UIControl }) as? UIControl)
            let innerCrowd = UIView(frame: titleControl.bounds)
            for _ in 0...TitleLookupLimit.limit { innerCrowd.addSubview(UIView()) }
            titleControl.addSubview(innerCrowd)
            defer { innerCrowd.removeFromSuperview() }
            let crowdedTitleFallback = try XCTUnwrap(bar.drawnBackControlPublicFallback(), "public-API fallback must prefer the positively identified Back button over an indeterminate title control")
            XCTAssertIdentical(crowdedTitleFallback, control)
            control.isHidden = true
            XCTAssertNil(bar.drawnBackControlPublicFallback(), "an indeterminate title control alone must not be returned as Back")
            control.isHidden = false
            innerCrowd.removeFromSuperview()
        }
        let reply = agent.tap(["id": Int(back.id)])
        XCTAssertNil(reply["error"], "agent tap on back must succeed: \(reply)")
        XCTAssertEqual(reply["pressed"] as? Int, Int(back.id))
        until("agent tap ran leaveSession") {
            self.stateInt(session, "leaves") == 1 && session.presenter.menus.confirmation != nil
        }
    }

    func testAgentTapOnBackButtonSucceedsWithAppearanceNoneSibling() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar layout requires a hosted window scene") }
        let (session, _, nav) = try fixture(scene)
        try pushRoute("open-mixed", in: nav)
        let agent = Agent(session: session)
        let back = try XCTUnwrap(node("back-mixed"))

        let reply = agent.tap(["id": Int(back.id)])
        XCTAssertNil(reply["error"], "agent tap on mixed header back must succeed: \(reply)")
        XCTAssertEqual(reply["pressed"] as? Int, Int(back.id))
        until("mixed back tap ran leaveSession") {
            self.stateInt(session, "leaves") == 1
        }
    }

    private func drawnBackFont(_ title: String, in bar: UINavigationBar) -> UIFont? {
        func find(in view: UIView) -> UIFont? {
            guard !view.isHidden, view.alpha > 0 else { return nil }
            if let label = view as? UILabel, label.text == title, !label.bounds.isEmpty, bar.bounds.intersects(label.convert(label.bounds, to: bar)) {
                return label.font
            }
            return view.subviews.lazy.compactMap { find(in: $0) }.first
        }
        bar.layoutIfNeeded()
        return find(in: bar)
    }

    private func appearances(_ item: UINavigationItem) -> [UINavigationBarAppearance?] {
        [item.standardAppearance, item.compactAppearance, item.scrollEdgeAppearance, item.compactScrollEdgeAppearance]
    }

    /// Back's title font in every state of each of `appearances`, and the one UIKit draws.
    private func assertBackFonts(in appearances: [UINavigationBarAppearance?], drawn: UIFont?, size: CGFloat, weight: Int? = nil, family: String? = nil,
                                 file: StaticString = #filePath, line: UInt = #line) throws {
        var fonts = [("drawn", try XCTUnwrap(drawn, "UIKit draws the Back title", file: file, line: line))]
        for (slot, appearance) in appearances.enumerated() {
            let back = try XCTUnwrap(appearance, "appearance \(slot)", file: file, line: line).backButtonAppearance
            for (state, attributes) in [("normal", back.normal), ("highlighted", back.highlighted), ("disabled", back.disabled), ("focused", back.focused)] {
                let what = "appearance \(slot), \(state)"
                fonts.append((what, try XCTUnwrap(attributes.titleTextAttributes[.font] as? UIFont, what, file: file, line: line)))
            }
        }
        for (what, font) in fonts {
            XCTAssertEqual(font.pointSize, size, what, file: file, line: line)
            if let weight { XCTAssertEqual(TextEngine.controlWeight(font), weight, what, file: file, line: line) }
            if let family { XCTAssertEqual(font.familyName, family, what, file: file, line: line) }
        }
    }

    /// Back's title on a route with no header family, as its control's size is written, changed in place and
    /// taken away: `drawn` reads the font UIKit draws it in. Returns UIKit's own font.
    private func walkBackSizes(of item: UINavigationItem, drawn: () -> UIFont?) throws -> UIFont {
        until("UIKit draws Back's title") { drawn() != nil }
        let stock = try XCTUnwrap(drawn())
        XCTAssertTrue(appearances(item).allSatisfy { $0 == nil })

        try press("size-28")
        until("UIKit draws the 28 pt Back title") { drawn()?.pointSize == 28 }
        try assertBackFonts(in: appearances(item), drawn: drawn(), size: 28, weight: 700)
        let sized = try XCTUnwrap(node("back"))

        try press("size-22")
        until("UIKit draws the 22 pt Back title") { drawn()?.pointSize == 22 }
        XCTAssertIdentical(node("back"), sized, "the size changed on the control in place")
        try assertBackFonts(in: appearances(item), drawn: drawn(), size: 22, weight: 700)

        try press("size-unsaid")
        until("UIKit draws its own Back title again") { drawn() == stock }
        XCTAssertTrue(appearances(item).allSatisfy { $0 == nil }, "an unsaid font leaves the item's appearances alone")
        return stock
    }

    private func press(_ testId: String) throws { session?.presenter.press(try XCTUnwrap(node(testId)).id) }

    /// LLP 1115, "what the author writes wins", and LLP 1069.011.001 D4: the size and weight written on the stack's
    /// named Back control are UIKit's Back title's, in the header's family where it writes one (LLP 1141.004 D1).
    func testANamedBackControlsWrittenFontIsUIKitsBackTitles() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit draws the bar's Back title in a hosted window scene") }
        let session = try boot("BACK_FONT", in: scene)
        until("home shown") { session.presenter.navigationHost.primaryNavigation?.topViewController?.viewIfLoaded?.window != nil }
        let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
        func drawn() -> UIFont? { drawnBackFont("Shelf", in: nav.navigationBar) }
        func home() throws {
            try pressRenderedBackControl(on: nav)
            until("home is visible again") {
                nav.viewControllers.count == 1 && nav.transitionCoordinator == nil && !session.presenter.navigationHost.transitioning
            }
        }
        try pushRoute("open-detail", in: nav)
        let stock = try walkBackSizes(of: try XCTUnwrap(nav.topViewController).navigationItem, drawn: drawn)

        try home()
        try pushRoute("open-branded", in: nav)
        let branded = try XCTUnwrap(nav.topViewController?.navigationItem)
        until("UIKit draws Back's title in the header's family") { drawn()?.familyName == "Georgia" }
        // A family alone brands the appearances the bar has; a written size makes all four the item's own.
        let inherited = appearances(branded).map { $0 == nil }
        XCTAssertEqual(inherited.first, false)
        try assertBackFonts(in: appearances(branded).filter { $0 != nil }, drawn: drawn(), size: stock.pointSize, family: "Georgia")

        try press("size-28")
        until("UIKit draws the 28 pt Back title in the family") { drawn()?.pointSize == 28 }
        try assertBackFonts(in: appearances(branded), drawn: drawn(), size: 28, family: "Georgia")
        let window = try XCTUnwrap(self.window)
        func titleSize() -> CGFloat? { (branded.standardAppearance?.titleTextAttributes[.font] as? UIFont)?.pointSize }
        window.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge
        until("Dynamic Type scales the header's family to UIKit's inline limit, and Back keeps its size") { titleSize() == 21 && drawn()?.pointSize == 28 }
        try assertBackFonts(in: appearances(branded), drawn: drawn(), size: 28, family: "Georgia")
        window.traitOverrides.preferredContentSizeCategory = .large
        until("the header's family returns to the default size") { titleSize() == 17 && drawn()?.pointSize == 28 }

        try press("size-unsaid")
        until("UIKit draws the family at its own Back size again") { drawn()?.pointSize == stock.pointSize }
        XCTAssertEqual(appearances(branded).map { $0 == nil }, inherited, "the appearances the size made the item's own are the bar's again")
        try assertBackFonts(in: appearances(branded).filter { $0 != nil }, drawn: drawn(), size: stock.pointSize, family: "Georgia")

        try home()
        try pushRoute("open-sized", in: nav)
        until("a size written before the push is Back's title's as the route arrives") { drawn()?.pointSize == 28 }
        try assertBackFonts(in: appearances(try XCTUnwrap(nav.topViewController).navigationItem), drawn: drawn(), size: 28, weight: 700)

        try home()
        try pushRoute("open-weighted", in: nav)
        let weighted = try XCTUnwrap(nav.topViewController).navigationItem
        until("a weight alone keeps UIKit's Back size") { drawn().map(TextEngine.controlWeight) == 700 }
        try assertBackFonts(in: appearances(weighted), drawn: drawn(), size: stock.pointSize, weight: 700)
        window.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge
        until("and takes UIKit's size for a text size that changes while the route shows") { drawn()?.pointSize == 21 }
        try assertBackFonts(in: appearances(weighted), drawn: drawn(), size: 21, weight: 700)
    }

    /// A collapsed split's list bar shows the detail column's first route, with its Back.
    func testANamedBackControlsWrittenFontIsUIKitsBackTitlesInACollapsedSplit() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit draws the bar's Back title in a hosted window scene") }
        let session = try boot("BACK_FONT_SPLIT", in: scene, compact: true)
        let navHost = session.presenter.navigationHost
        until("collapsed split installed") { navHost.split?.controller.isCollapsed == true && !navHost.transitioning }
        let columns = try XCTUnwrap(navHost.split)
        try press("open-detail")
        until("detail pushed in collapsed split") {
            columns.detailRoutes.count == 1 && columns.nested && columns.list.transitionCoordinator == nil
                && columns.detail.transitionCoordinator == nil && !navHost.transitioning
        }
        _ = try walkBackSizes(of: try XCTUnwrap(columns.detailRoutes.first).navigationItem) { drawnBackFont("Shelf", in: columns.list.navigationBar) }
    }

    func testCollapsedSplitDetailBackRunsNavigationBackWithoutDisturbingBarItems() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "collapsed split bar requires a hosted window scene") }
        let session = try boot("SPLIT_BACK_GUARD", in: scene, compact: true)

        let navHost = session.presenter.navigationHost
        until("collapsed split installed") {
            navHost.split != nil && navHost.split?.controller.isCollapsed == true && !navHost.transitioning
        }
        let columns = try XCTUnwrap(navHost.split)
        let listRoot = try XCTUnwrap(columns.list.stackRoutes.first as? RouteController)
        // A vertical bar's Back is named only by `backButtonTitle`, so there the host fills it from the route's heading (`BackHistory`)
        let unauthored: String? = columns.list.traitCollection.placesVerticalBar ? "Library" : nil
        XCTAssertEqual(listRoot.navigationItem.backButtonTitle, unauthored, "empty detail stack leaves list root Back default")

        session.presenter.press(try XCTUnwrap(node("open-split-detail")).id)
        until("detail pushed in collapsed split") {
            columns.detailRoutes.count == 1 && columns.nested && columns.list.transitionCoordinator == nil
                && columns.detail.transitionCoordinator == nil && !navHost.transitioning
        }
        window?.layoutIfNeeded()

        let detail = try XCTUnwrap(columns.detailRoutes.first)
        XCTAssertEqual(listRoot.navigationItem.backButtonDisplayMode, .default)
        XCTAssertEqual(listRoot.navigationItem.backButtonTitle, "Shelves")
        XCTAssertEqual(detail.navigationItem.backAction?.identifier, NavigationHost.exactBackActionID)
        XCTAssertEqual(detail.navigationItem.leftBarButtonItems?.count, 1, "detail leading item stays intact")
        XCTAssertEqual(detail.navigationItem.rightBarButtonItems?.count, 1, "detail trailing item stays intact")
        XCTAssertTrue(detail.navigationItem.leftItemsSupplementBackButton)
        let backControl = try XCTUnwrap(columns.list.navigationBar.drawnBackControl(), "collapsed split list bar must show one Back control")
        XCTAssertGreaterThanOrEqual(backControl.convert(backControl.bounds, to: columns.list.navigationBar).width, 20)

        // Pressing UIKit's rendered Back control runs leaveSession without popping the detail column.
        try pressRenderedBackControl(on: columns.list)
        until("collapsed split confirmation dialog opened without popping") {
            self.stateInt(session, "leaves") == 1 && session.presenter.menus.confirmation != nil
        }
        XCTAssertEqual(columns.detailRoutes.count, 1)
        XCTAssertTrue(columns.nested)
        XCTAssertIdentical(columns.detailRoutes.first, detail)
        XCTAssertEqual(detail.navigationItem.leftBarButtonItems?.count, 1)
        XCTAssertEqual(detail.navigationItem.rightBarButtonItems?.count, 1)

        // Confirming Leave pops detail cleanly, takes the detail's Back title off the list root and clears detail's backAction.
        session.presenter.press(try XCTUnwrap(node("confirm-leave")).id)
        until("collapsed split detail popped and list root Back cleared") {
            columns.shown.count == 1 && !columns.nested && !columns.showsDetail && session.presenter.menus.confirmation == nil
                && columns.list.transitionCoordinator == nil && !navHost.transitioning
                && detail.navigationItem.backAction == nil
        }
        XCTAssertEqual(stateInt(session, "leaves"), 1, "confirmed split leave must not double-invoke leaveSession")
        XCTAssertEqual(listRoot.navigationItem.backButtonDisplayMode, .default)
        XCTAssertEqual(listRoot.navigationItem.backButtonTitle, unauthored, "clearing detail stack must reset list root Back title")
        XCTAssertNil(detail.navigationItem.backAction, "popped detail must clear Exact's backAction once unnested")
    }

    /// Issue #3610: on an unnamed root (`navigationBack=""`), a pushed route's header button whose
    /// `id` computes to `""` stays an ordinary bar item, never sets UIKit's Back title, and is hit
    /// as its own item while the separate system Back returns home.
    func testEmptyIDHeaderButtonStaysOrdinaryBarItemAndSystemBackReturnsHome() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "navigation bar projection requires a hosted window scene") }
        let session = try boot("EMPTY_ID_BACK", in: scene)
        until("home shown") { session.presenter.navigationHost.primaryNavigation?.topViewController?.viewIfLoaded?.window != nil }
        let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
        let home = try XCTUnwrap(nav.topViewController as? RouteController)
        try pushRoute("open-detail", in: nav)
        let detail = try XCTUnwrap(nav.topViewController as? RouteController)
        let photo = try XCTUnwrap(node("photo"))
        let navHost = session.presenter.navigationHost

        // Header projection, Back title, list-row dependencies and hit testing all treat `""` as unnamed.
        XCTAssertEqual(detail.navigationItem.rightBarButtonItems?.count, 1, "Photo stays an ordinary bar item")
        XCTAssertFalse(detail.navigationItem.hidesBackButton, "system Back stays shown")
        XCTAssertNil(navHost.namedBackControl(in: detail), "empty navigationBack names no Back title source")
        let unauthored: String? = nav.traitCollection.placesVerticalBar ? "Home" : nil
        XCTAssertEqual(home.navigationItem.backButtonTitle, unauthored, "Back title does not come from Photo")
        XCTAssertNil(navHost.backButtonBar(photo), "Photo is not aimed as UIKit's Back button")
        XCTAssertNotNil(navHost.barButtonItem(photo), "Photo resolves to its own bar button item")
        XCTAssertNil(ListRowDependencies(session.presenter, routeTargets: []).back)
        XCTAssertFalse(try XCTUnwrap(HeaderShape.bar(of: detail.node, back: "", backIsUIKits: true)).authoredBack)

        // Tapping Photo through the agent hits its own bar item and increments `zooms` without popping.
        let reply = Agent(session: session).tap(["id": Int(photo.id)])
        XCTAssertNil(reply["error"], "tapping Photo in the header must succeed: \(reply)")
        until("Photo incremented zooms while staying on detail") { self.stateInt(session, "zooms") == 1 }
        XCTAssertEqual(nav.viewControllers.count, 2)

        // Even with appearance="none", an empty-id header button is never the authored Back control.
        session.presenter.apply(wireBatch([["op": "style", "id": Int(photo.id), "style": ["appearance": "none", "written": ["appearance"]]]]))
        XCTAssertFalse(try XCTUnwrap(HeaderShape.bar(of: detail.node, back: "", backIsUIKits: true)).authoredBack)
        XCTAssertFalse(detail.navigationItem.hidesBackButton, "system Back stays shown beside an appearance=none empty-id button")
        session.presenter.apply(wireBatch([["op": "style", "id": Int(photo.id), "style": ["appearance": "auto", "written": ["appearance"]]]]))

        // Pressing UIKit's rendered Back control returns home without invoking Photo.
        try pressRenderedBackControl(on: nav)
        until("system Back returns home") {
            nav.viewControllers.count == 1 && nav.transitionCoordinator == nil && !navHost.transitioning
        }
        XCTAssertEqual(stateInt(session, "zooms"), 1, "system Back must not invoke Photo")
    }
}
#endif
