#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// #2494: a drawn tablist (`appearance="none"`) with more than five tabs uses
/// `DrawnTabContainer` rather than `UITabBarController`, so tabs 5+ open directly
/// with no UIKit "More" list or injected Back/Edit chrome, while preserving each
/// tab's stack across switches and reshaping cleanly if `appearance` changes.
final class DrawnTabsIOSTests: XCTestCase {
    private var window: UIWindow?
    private var sessions: [ExactSession] = []
    private var animationsWereEnabled = true

    override func setUp() {
        super.setUp()
        animationsWereEnabled = UIView.areAnimationsEnabled
        UIView.setAnimationsEnabled(false)
    }

    override func tearDown() {
        for session in sessions { session.destroy() }
        sessions = []
        window?.isHidden = true
        window = nil
        UIView.setAnimationsEnabled(animationsWereEnabled)
        super.tearDown()
    }

    func testSixTabsWithAppearanceNoneShowTabsFiveAndSixDirectlyWithoutMore() throws {
        let env = ProcessInfo.processInfo.environment
        let plan = try Data(contentsOf: URL(fileURLWithPath: try XCTUnwrap(
            env["EXACT_MORE_TABS_PLAN"], "build.mjs --test --ios compiles the more-tabs fixture")))
        let session = ExactApp.shared.makeSession(label: "drawn-six-tabs")
        sessions.append(session)
        let view = ExactView(session: session)
        let host = UIViewController()
        let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene
        let iPhone17 = CGRect(x: 0, y: 0, width: 402, height: 874)
        let win = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: iPhone17)
        win.frame = iPhone17
        win.rootViewController = host
        win.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = win
        XCTAssertNil(session.boot(plan: plan, size: iPhone17.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()

        let p = session.presenter
        let navigation = p.navigationHost
        waitFor("initial 6-tab container mounts") {
            navigation.tabController?.viewIfLoaded?.window != nil
                && navigation.tabController?.selectedViewController?.viewIfLoaded?.window != nil
        }

        let tablist = try XCTUnwrap(navigation.adoptedTablist.flatMap { p.views[$0] })
        let savedStyle = tablist.style

        // Switch the 6-tab bar to a drawn tablist (`appearance="none"`).
        p.apply(wireBatch([["op": "style", "id": Int(tablist.id),
                            "style": ["appearance": "none", "written": ["appearance"]]]]))
        view.layoutIfNeeded()

        XCTAssertNil(navigation.tabController, "6-tab drawn tablist must not mount UITabBarController")
        XCTAssertNil(navigation.more, "no moreNavigationController exists for drawn tabs")
        let drawn = try XCTUnwrap(navigation.tabOwner as? DrawnTabContainer, "tabOwner is DrawnTabContainer")
        XCTAssertEqual(drawn.controllers.count, 6)
        XCTAssertTrue(navigation.tablistAppearanceNone)
        XCTAssertFalse(navigation.adopts(tablist: tablist))
        XCTAssertFalse(tablist.isHidden)
        XCTAssertFalse(navigation.hasAppTabContainer)
        XCTAssertFalse(navigation.tabIntent(0, ""), "DrawnTabContainer must not impersonate a tabContainer hatch")

        func node(_ testId: String) throws -> NodeView {
            try XCTUnwrap(p.views.values.first { $0.props["testId"] == testId }, "no \(testId)")
        }

        // Select tab 5 ("five"): opens directly with no More bar or Back button.
        let tabFive = try node("tab-five")
        p.press(tabFive.id)
        waitFor("tab five mounts directly in DrawnTabContainer") {
            navigation.routerTab == 4
                && drawn.selectedIndex == 4
                && (drawn.selectedViewController as? UINavigationController)?.viewControllers.count == 1
                && drawn.selectedViewController?.viewIfLoaded?.window != nil
        }
        let fiveNav = try XCTUnwrap(drawn.selectedViewController as? UINavigationController)
        XCTAssertTrue(fiveNav.isNavigationBarHidden, "barless tab 5 keeps its bar hidden without More's Back button")
        XCTAssertEqual(fiveNav.viewControllers.count, 1)
        XCTAssertNil(fiveNav.topViewController?.navigationItem.backBarButtonItem)

        // Push a detail screen inside tab 5's own stack.
        let openDeeper = try node("open-deeper")
        p.press(openDeeper.id)
        waitFor("tab five pushes deeper") { fiveNav.viewControllers.count == 2 }
        XCTAssertFalse(fiveNav.isNavigationBarHidden, "pushed route with header shows its bar")

        // Select tab 6 ("six"): plain tab opens directly with no navigation controller or More chrome.
        let tabSix = try node("tab-six")
        p.press(tabSix.id)
        waitFor("tab six mounts directly in DrawnTabContainer") {
            navigation.routerTab == 5
                && drawn.selectedIndex == 5
                && drawn.selectedViewController?.viewIfLoaded?.window != nil
        }
        let sixOwner = try XCTUnwrap(drawn.selectedViewController)
        XCTAssertFalse(sixOwner is UINavigationController, "plain tab 6 is not wrapped in More's navigation controller")
        XCTAssertNil(sixOwner.navigationController, "tab 6 has no parent More navigation controller")
        let sixRoute = try node("route-six")
        XCTAssertTrue(sixRoute.isDescendant(of: sixOwner.view))
        XCTAssertNotNil(sixRoute.window)

        // Return to tab 5: its pushed stack is preserved across tab switches.
        p.press(tabFive.id)
        waitFor("returning to tab five keeps its pushed stack") {
            navigation.routerTab == 4
                && drawn.selectedIndex == 4
                && drawn.selectedViewController === fiveNav
                && fiveNav.viewIfLoaded?.window != nil
        }
        XCTAssertEqual(fiveNav.viewControllers.count, 2, "tab 5 retains its pushed stack across switches")

        // Restoring native appearance reshapes cleanly back to UITabBarController.
        tablist.applyStyle(savedStyle)
        navigation.sync(wireBatch([]))
        view.layoutIfNeeded()
        XCTAssertNotNil(navigation.tabController, "restoring appearance=auto rebuilds UITabBarController")
        XCTAssertFalse(navigation.tabOwner is DrawnTabContainer)
        XCTAssertTrue(navigation.adopts(tablist: tablist))
    }

    private func waitFor(_ what: String, timeout: TimeInterval = 5, _ condition: () -> Bool) {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition(), Date() < deadline {
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
        }
        XCTAssertTrue(condition(), "timed out waiting for: \(what)")
    }
}
#endif
