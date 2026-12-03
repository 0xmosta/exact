#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// LLP 1083.000 D4 and LLP 1075.003 §9.17 over `scripts/fixtures/tab-edge.contract`: the rows below the panels and
/// the accessory UIKit keeps where the tab bar was while the bar hides.
extension TabEdgeIOSTests {
    /// While the bar hides, by select mode's hidden tablist or an app's hatch, UIKit moves the accessory into the
    /// bar's place and the tablist keeps its room: the rows end at the accessory's top, each takes its own touches,
    /// the accessory takes its own, and the route's stack ends at the highest row. The room is the shown bar's again
    /// once the bar is back.
    func testRowsClearTheAccessoryWhenSelectModeOrAHatchHidesTheBar() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("bottomAccessory is iOS 26") }
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("an iPhone's bottom tab bar") }
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit lays out the accessory in a scene's window") }
        let session = try fixture(wholeScreen: true), navigation = session.presenter.navigationHost
        try tap("tab-grid", route: "grid")
        let tabs = try XCTUnwrap(navigation.tabController), win = try XCTUnwrap(tabs.view.window)
        let bar = box(tabs.tabBar)
        guard !tabs.tabBar.traitCollection.placesVerticalBar, bar.width > bar.height,
              abs(bar.maxY - win.bounds.maxY) < 1 else { throw XCTSkip("the tab bar is away from the window's bottom") }
        try press("show-rows", route: "grid")
        try press("use-bare-accessory", route: "grid")
        let bare = try node("bare-player"), list = try node("tabs"), area = try node("player-area")
        let nav = try XCTUnwrap(navigation.primaryNavigation), route = try node("route-grid")
        func scroller(_ view: UIView) -> UIScrollView? { (view as? UIScrollView) ?? view.subviews.lazy.compactMap(scroller).first }
        let scroll = try XCTUnwrap(scroller(route))
        let id = ContributionsIOS.Identity(node: try XCTUnwrap(navigation.container).id, operation: .containerClearance)
        waitFor("UIKit lays out the bare player in the accessory") {
            guard let content = tabs.bottomAccessory?.contentView, content.window === win,
                  bare.superview === content, !content.bounds.isEmpty else { return false }
            return bare.frame.size == content.bounds.size
        }
        let content = try XCTUnwrap(tabs.bottomAccessory?.contentView), play = try node("mini-play")

        func hit(_ view: UIView, _ facts: String) {
            let point = view.convert(CGPoint(x: view.bounds.midX, y: view.bounds.midY), to: win)
            let hit = win.hitTest(point, with: nil)
            XCTAssertTrue(hit?.isDescendant(of: view) == true, "hit at \(point) in \(box(view)) reached \(String(describing: hit)), \(facts)")
        }

        func ownBottom(_ controller: UIViewController) -> CGFloat {
            ContributionsIOS.existing(on: controller)?.insets(of: id).bottom ?? 0
        }
        let stackEnd = { self.box(nav.view).maxY - nav.view.safeAreaInsets.bottom }
        let scrollEnd = { self.box(scroll).maxY - scroll.adjustedContentInset.bottom }

        func waitForRows(_ rows: [NodeView], _ phase: String) {
            let highest = rows[0], lowest = rows[rows.count - 1]
            let facts = {
                "accessory \(self.box(content)), rows \(rows.map(self.box)), stack end \(stackEnd()), scroll end \(scrollEnd()), container inset \(ownBottom(tabs)), stack inset \(ownBottom(nav)), cover \(String(describing: navigation.covers[list.id])), tablist \(list.bounds.height), lifted \(navigation.siblings.holds(area))"
            }
            waitFor("rows end at the accessory and the route ends above the rows \(phase)", facts: facts) {
                guard case .room(let room)? = navigation.covers[list.id], abs(list.bounds.height - room) < 0.5 else { return false }
                let top = self.box(highest).minY, accessoryTop = self.box(content).minY
                return navigation.siblings.holds(area)
                    && abs(self.box(lowest).maxY - accessoryTop) < 0.5
                    && abs(stackEnd() - top) < 0.5 && abs(scrollEnd() - top) < 0.5
                    && abs(ownBottom(nav) - (accessoryTop - top)) < 0.5 && ownBottom(tabs) == 0
            }
            let measured = facts()
            for row in rows {
                XCTAssertTrue(box(row).intersection(box(content)).isEmpty, measured)
            }
            hit(content, measured)
            hit(play, measured)
            if highest !== lowest { hit(lowest, measured) }
        }

        waitForRows([area], "with the bar shown")
        let shown = box(content)
        func waitForBar(hidden: Bool) {
            waitFor("UIKit moves the retained accessory with the tab bar", facts: { "hidden \(tabs.isTabBarHidden), accessory \(self.box(content)), shown \(shown)" }) {
                guard tabs.isTabBarHidden == hidden, tabs.bottomAccessory?.contentView === content,
                      content.window === win, bare.superview === content else { return false }
                let top = self.box(content).minY
                return hidden ? top > shown.minY : abs(top - shown.minY) < 0.5
            }
        }

        try press("select-grid", route: "grid")
        waitForBar(hidden: true)
        XCTAssertEqual(list.style["display"]?.string, "none")
        waitForRows([area, try node("selection-bar")], "in select mode")
        // The runner samples UIKit's presentation geometry, which follows its layout during the animation.
        let presented = { NativeGeometry.bounds(of: content, in: win) }
        waitFor("the accessory is presented at its new position", facts: { "presented \(presented()), laid out \(self.box(content))" }) {
            abs(presented().minY - self.box(content).minY) < 0.5
        }
        try probeAgrees(content, "bare-player", by: "probe-bare", "in select mode")
        // A hatch that shows the bar while the tablist stays hidden: the rows sit on the bar and the accessory above it
        tabs.setTabBarHidden(false, animated: false)
        waitForBar(hidden: false)
        waitForRows([area, try node("selection-bar")], "with the bar a hatch shows in select mode")
        tabs.setTabBarHidden(true, animated: false)
        waitForBar(hidden: true)
        waitForRows([area, try node("selection-bar")], "in select mode again")
        try press("select-grid", route: "grid")
        waitForBar(hidden: false)
        waitForRows([area], "after select mode")

        tabs.setTabBarHidden(true, animated: false)
        waitForBar(hidden: true)
        XCTAssertEqual(list.style["display"]?.string, "flex")
        waitForRows([area], "with the bar hidden by the hatch")
        tabs.setTabBarHidden(false, animated: false)
        waitForBar(hidden: false)
        waitForRows([area], "after the hatch shows the bar")

        // The accessory leaving while the bar hides takes the room with it: the rows, the bare player among them
        // again, lie at the page's bottom and bound the routes through the container
        tabs.setTabBarHidden(true, animated: false)
        waitForBar(hidden: true)
        try press("drop-accessory", route: "grid")
        let hatched = UIView()
        let left = {
            "accessory \(self.box(hatched)), bare \(self.box(bare)), area \(self.box(area)), stack end \(stackEnd()), container inset \(ownBottom(tabs)), stack inset \(ownBottom(nav)), cover \(String(describing: navigation.covers[list.id]))"
        }
        waitFor("the room goes with the accessory", facts: left) {
            tabs.bottomAccessory == nil && navigation.covers[list.id] == .whole && navigation.siblings.holds(area)
                && abs(self.box(area).maxY - win.bounds.maxY) < 0.5 && ownBottom(nav) == 0
                && abs(stackEnd() - self.box(bare).minY) < 0.5
        }
        hit(play, left())
        // An accessory an app's hatch sets, which UIKit keeps the same way, is cleared the same way
        tabs.setBottomAccessory(UITabAccessory(contentView: hatched), animated: false)
        waitFor("the rows end at the hatch's accessory in the bar's place", facts: left) {
            hatched.window === win && navigation.siblings.holds(area) && abs(self.box(area).maxY - self.box(hatched).minY) < 0.5
                && abs(stackEnd() - self.box(bare).minY) < 0.5 && ownBottom(tabs) == 0
        }
        hit(hatched, left())
        hit(play, left())
    }

    /// UIKit's bar shown over a hidden tablist, as an app's hatch shows it in select mode, keeps its room as it does
    /// over a shown one: the rows sit on the bar and take their touches.
    func testRowsSitOnABarAHatchShowsOverAHiddenTablist() throws {
        guard #available(iOS 18.0, *) else { throw XCTSkip("isTabBarHidden is iOS 18") }
        guard hostedWindowScene() != nil else { throw missing("scene", "UIKit lays out the tab bar as in an app only in a scene's window") }
        let navigation = try fixture(wholeScreen: true).presenter.navigationHost
        try tap("tab-grid", route: "grid")
        let tabs = try XCTUnwrap(navigation.tabController), win = try XCTUnwrap(tabs.view.window)
        let along = box(tabs.tabBar)
        guard !tabs.tabBar.traitCollection.placesVerticalBar, along.width > along.height,
              abs(along.maxY - win.bounds.maxY) < 1 else { throw XCTSkip("the tab bar is away from the window's bottom") }
        try press("show-rows", route: "grid")
        let list = try node("tabs"), area = try node("player-area")
        try press("select-grid", route: "grid")
        let facts = {
            "bar \(self.box(tabs.tabBar)) hidden \(tabs.isTabBarHidden), row \(self.box(area)), cover \(String(describing: navigation.covers[list.id])), lifted \(navigation.siblings.holds(area))"
        }
        func waitForNoRoom(_ phase: String) {
            waitFor("the tablist takes no room \(phase)", facts: facts) {
                tabs.isTabBarHidden && navigation.covers[list.id] == .whole && navigation.siblings.holds(area)
            }
        }
        waitForNoRoom("while select mode hides the bar")
        XCTAssertEqual(list.style["display"]?.string, "none")
        let lowest = try node("selection-bar")
        tabs.setTabBarHidden(false, animated: false)
        waitFor("the rows sit on the bar the hatch shows", facts: facts) {
            guard !tabs.isTabBarHidden, case .room(let room)? = navigation.covers[list.id] else { return false }
            let top = self.box(tabs.tabBar).minY
            return abs(room - (win.bounds.maxY - top)) < 0.5 && abs(self.box(lowest).maxY - top) < 0.5 && navigation.siblings.holds(area)
        }
        let play = try node("mini-play"), point = play.convert(CGPoint(x: play.bounds.midX, y: play.bounds.midY), to: win)
        XCTAssertTrue(win.hitTest(point, with: nil)?.isDescendant(of: play) == true, facts())
        tabs.setTabBarHidden(true, animated: false)
        waitForNoRoom("once the hatch hides the bar again")
    }
}
#endif
