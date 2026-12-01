#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

extension NavigationTabsIOSTests {
    func testALazyTabWithShortScrollContentOpensWithItsLargeTitle() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "a tab's large title needs UIKit appearance and layout") }
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let navigation = session.presenter.navigationHost
        let tabs = try XCTUnwrap(navigation.tabController)
        let home = try XCTUnwrap(tabs.selectedViewController as? UINavigationController)
        guard !home.traitCollection.placesVerticalBar else { throw XCTSkip("a vertical bar has no expanding title") }
        waitFor("the launch tab's large title is visible") { self.showsLargeTitle(home) }
        XCTAssertEqual(tabs.tabControllers?[1].stackRoutes.count, 0, "the second tab waits for selection")
        tapTab(tabs, 1)
        waitFor("the lazy tab settles") { tabs.selectedIndex == 1 && !Agent(session: session).nativeInFlight() }
        let saved = try XCTUnwrap(tabs.selectedViewController as? UINavigationController)
        waitFor("the lazy tab's large title is visible") { self.showsLargeTitle(saved) }
        let route = try XCTUnwrap(saved.topViewController as? RouteController)
        let scroll = try XCTUnwrap(try node(session, "content-saved").scroll)
        XCTAssertTrue(route.contentScrollView(for: .top) === scroll)
        XCTAssertEqual(scroll.contentOffset.y + scroll.adjustedContentInset.top, 0, accuracy: 0.5)
        tapTab(tabs, 0)
        tapTab(tabs, 1)
        waitFor("the returning tab settles") { !Agent(session: session).nativeInFlight() }
        XCTAssertTrue(showsLargeTitle(saved), "the title stays open on return")
        tapTab(tabs, 1)
        waitFor("the reselected tab settles") { !Agent(session: session).nativeInFlight() }
        XCTAssertTrue(showsLargeTitle(saved), "reselection keeps the resting title open")
    }

    /// iOS 27 collapses a search field that hides as the content scrolls when its tab is selected again, though the
    /// content rests at its top, and moves the content up with the bar. The field stays open: no layout moves the
    /// content.
    func testATabSelectedAgainKeepsItsSearchFieldOpenAtRest() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "a tab's search field needs UIKit appearance and layout") }
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let home = try XCTUnwrap(tabs.selectedViewController as? UINavigationController)
        let route = try XCTUnwrap(home.topViewController as? RouteController)
        XCTAssertNotNil(route.navigationItem.searchController, "the launch tab's header has a search field")
        let scroll = try XCTUnwrap(try node(session, "content-places").scroll)
        waitFor("the launch tab rests at its top") { NavigationHost.restsAtTop(scroll) && !Agent(session: session).nativeInFlight() }
        let open = scroll.adjustedContentInset.top
        tapTab(tabs, 1)
        waitFor("the other tab settles") { tabs.selectedIndex == 1 && !Agent(session: session).nativeInFlight() }
        var collapsed: [CGFloat] = []
        let observation = scroll.observe(\.contentOffset, options: [.new]) { _, _ in
            if scroll.adjustedContentInset.top < open - 0.5 { collapsed.append(scroll.adjustedContentInset.top) }
        }
        defer { observation.invalidate() }
        tapTab(tabs, 0)
        waitFor("the search tab has appeared") {
            tabs.selectedIndex == 0 && route.viewIfLoaded?.window != nil && route.search?.appearingAtTop == false
                && !Agent(session: session).nativeInFlight()
        }
        waitForMainQueue()
        XCTAssertEqual(collapsed, [], "no layout moves the content up under a collapsed field (open: \(open))")
        XCTAssertTrue(route.navigationItem.hidesSearchBarWhenScrolling, "the field hides as the content scrolls again")
        XCTAssertEqual(scroll.adjustedContentInset.top, open, accuracy: 0.5, "the bar keeps the open field's height")
        XCTAssertTrue(NavigationHost.restsAtTop(scroll))
    }

    /// The system lays a scene out again for its snapshots while it is in the background, where UIKit leaves a resting
    /// field short on a folded iPhone Duo: the field does not hide while its scene is away with the content at rest at
    /// its top under the whole field, and hides again when that scene is active.
    func testASearchFieldHoldsOpenWhileItsSceneIsInTheBackground() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "a route's scene moves to the background") }
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let route = try XCTUnwrap((tabs.selectedViewController as? UINavigationController)?.topViewController as? RouteController)
        let scroll = try XCTUnwrap(try node(session, "content-places").scroll)
        waitFor("the launch tab has appeared at rest") {
            route.search?.appearingAtTop == false && NavigationHost.restsAtTop(scroll) && !Agent(session: session).nativeInFlight()
        }
        let item = route.navigationItem, scene = try XCTUnwrap(route.view.window?.windowScene)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling)
        route.sceneMoved(scene, toBackground: true)
        XCTAssertFalse(item.hidesSearchBarWhenScrolling, "held open while the scene is away")
        route.sceneMoved(scene, toBackground: false)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "hides again once the scene is active")
        // A field a scroll left partly hidden takes no hold, the content still at rest at its top: held, it would open whole
        let search = try XCTUnwrap(route.search), bar = try XCTUnwrap(item.searchController?.searchBar)
        let open = scroll.adjustedContentInset.top
        let partly = stride(from: 4.0, to: bar.frame.height, by: 4).contains { scrolled in
            scroll.contentOffset.y = scrolled - open
            route.navigationController?.view.layoutIfNeeded()
            return NavigationHost.restsAtTop(scroll) && bar.frame.height > 0.5 && !search.showsWholeField
        }
        XCTAssertTrue(partly, "a scroll leaves the field partly hidden, the content at rest at its top")
        route.sceneMoved(scene, toBackground: true)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "a field partly hidden is left to UIKit")
        route.sceneMoved(scene, toBackground: false)
        // A scrolled list takes no hold
        scroll.contentOffset.y = 120 - open
        route.sceneMoved(scene, toBackground: true)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "a scrolled list is left to UIKit")
        route.sceneMoved(scene, toBackground: false)
        scroll.contentOffset.y = -open
    }

    /// The system lays a scene in the background out again for its snapshots, and the runtime's answer to a report from
    /// one of those layouts landed in a later one. Nothing is told while the scene is away, and its return tells what
    /// differs: nothing when the screen comes back as it went, and once what it kept.
    func testNoGeometryIsToldWhileTheSceneIsInTheBackground() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "a session's scene moves to the background") }
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let route = try XCTUnwrap((tabs.selectedViewController as? UINavigationController)?.topViewController as? RouteController)
        let scroll = try XCTUnwrap(try node(session, "content-places").scroll)
        waitFor("the launch tab has appeared") { route.search?.appearingAtTop == false && !Agent(session: session).nativeInFlight() }
        let view = try XCTUnwrap(session.view), scene = try XCTUnwrap(view.window?.windowScene)
        let width = view.frame.width, frame = scroll.frame, owners = session.presenter.owners
        let blocks = { owners.told.mapValues(\.block) }
        var told = blocks()
        func away(_ layouts: () -> Void) {
            NotificationCenter.default.post(name: UIScene.didEnterBackgroundNotification, object: scene)
            layouts()
            waitForMainQueue()
            XCTAssertEqual(blocks(), told, "no block told while the scene is away")
            XCTAssertEqual(scroll.frame, frame, "the list keeps its frame")
            NotificationCenter.default.post(name: UIScene.willEnterForegroundNotification, object: scene)
            NotificationCenter.default.post(name: UIScene.didActivateNotification, object: scene)
            waitFor("the return settles") { !Agent(session: session).nativeInFlight() }
        }
        // The view sized for another display, then back
        func size(_ to: CGFloat) {
            view.frame.size.width = to
            view.window?.layoutIfNeeded()
        }
        away { size(width + 84); size(width) }
        XCTAssertEqual(blocks(), told, "the screen came back as it went: nothing to tell")
        XCTAssertEqual(scroll.frame, frame)
        away { size(width + 84); size(width - 20) }
        XCTAssertNotEqual(blocks(), told, "the size the return kept, told")
        XCTAssertNotEqual(scroll.frame, frame, "and laid out")
        told = blocks()
        size(width)
        waitFor("the view's own size is back") { blocks() != told && !Agent(session: session).nativeInFlight() }
    }

    func testARootTabsSymbolIsFilledInBothStates() throws {
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let items = try XCTUnwrap(tabs.tabControllers).compactMap(\.tabBarItem)
        XCTAssertEqual(items.count, 2)
        let house = UIImage(systemName: "house.fill")?.pngData(), bookmark = UIImage(systemName: "bookmark.fill")?.pngData()
        XCTAssertEqual(items[0].image?.pngData(), house, "the selected tab's own image")
        XCTAssertEqual(items[0].selectedImage?.pngData(), house)
        XCTAssertEqual(items[1].image?.pngData(), bookmark, "an unselected tab, written `bookmark`")
        XCTAssertEqual(items[1].selectedImage?.pngData(), bookmark)
    }

    func showsLargeTitle(_ nav: UINavigationController) -> Bool {
        guard let window = nav.view.window else { return false }
        func visible(_ view: UIView) -> Bool {
            if let label = view as? UILabel, label.text == nav.topViewController?.navigationItem.title,
               label.bounds.height > 0,
               label.font.pointSize > UIFont.preferredFont(forTextStyle: .headline).pointSize {
                var rect = label.convert(label.bounds, to: window)
                var ancestor: UIView? = label
                while let parent = ancestor {
                    if parent.isHidden || parent.alpha < 0.01 { return false }
                    if parent.clipsToBounds { rect = rect.intersection(parent.convert(parent.bounds, to: window)) }
                    ancestor = parent.superview
                }
                return rect.intersection(window.bounds).height >= label.bounds.height - 0.5
            }
            return view.subviews.contains(where: visible)
        }
        return visible(nav.view)
    }
}
#endif
