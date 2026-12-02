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

    /// The system lays a scene out again for its snapshots while it is in the background, where UIKit left a resting
    /// field short on a folded iPhone Duo (iOS 27.3): the whole field does not hide while its scene is away with the
    /// content at rest at its top, and hides again when that scene is active.
    func testASearchFieldHoldsOpenWhileItsSceneIsInTheBackground() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "a route's scene moves to the background") }
        let session = try fixture("lazy-tab-title", wholeScreen: true, plan: "EXACT_LAZY_TAB_TITLE_PLAN")
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        let route = try XCTUnwrap((tabs.selectedViewController as? UINavigationController)?.topViewController as? RouteController)
        let scroll = try XCTUnwrap(try node(session, "content-places").scroll)
        waitFor("the launch tab has appeared at rest") {
            route.viewIfLoaded?.window != nil && NavigationHost.restsAtTop(scroll) && !Agent(session: session).nativeInFlight()
        }
        let item = route.navigationItem, scene = try XCTUnwrap(route.view.window?.windowScene)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling)
        route.sceneMoved(scene, toBackground: true)
        XCTAssertFalse(item.hidesSearchBarWhenScrolling, "held open while the scene is away")
        route.sceneMoved(scene, toBackground: false)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "hides again once the scene is active")
        let search = try XCTUnwrap(route.search), bar = try XCTUnwrap(item.searchController?.searchBar)
        let open = scroll.adjustedContentInset.top
        // A field a scroll left partly hidden takes no hold, the content still at rest at its top: held, it would open
        // whole. Only a stacked field hides as the content scrolls: at regular width, as on an open iPhone Duo, UIKit sets
        // the field in the bar's row and ignores `hidesSearchBarWhenScrolling` (UINavigationItem.h)
        if item.searchBarPlacement == .stacked {
            let partly = stride(from: 4.0, to: bar.frame.height, by: 4).contains { scrolled in
                scroll.contentOffset.y = scrolled - open
                route.navigationController?.view.layoutIfNeeded()
                return NavigationHost.restsAtTop(scroll) && bar.frame.height > 0.5 && !search.showsWholeField
            }
            XCTAssertTrue(partly, "a scroll leaves the field partly hidden, the content at rest at its top")
            route.sceneMoved(scene, toBackground: true)
            XCTAssertTrue(item.hidesSearchBarWhenScrolling, "a field partly hidden is left to UIKit")
            route.sceneMoved(scene, toBackground: false)
        }
        // A scrolled list takes no hold
        scroll.contentOffset.y = 120 - open
        route.sceneMoved(scene, toBackground: true)
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "a scrolled list is left to UIKit")
        route.sceneMoved(scene, toBackground: false)
        scroll.contentOffset.y = -open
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
