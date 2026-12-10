#if os(iOS)
@testable import ExactKit
import UIKit
import XCTest

/// D14 leaves the indicators to UIKit as a navigation transition moves a route (LLP 1123).
@MainActor
final class ScrollInsetsTransitionIOSTests: XCTestCase {
    /// A route a pop uncovers enters the window beside where it rests, and its scroller writes its insets there, as a
    /// node's scroller does. UIKit still owns its indicators while the pop is under way and the reader can scroll it.
    /// A window with an 84-point side band stands for the closed iPhone Duo's side strip.
    func testUIKitOwnsARoutesIndicatorsThroughoutANavigationPop() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the device's band is a scene window's") }
        let window = SideStripWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        let route = UIViewController(), navigation = UINavigationController(rootViewController: route)
        window.rootViewController = navigation
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let scroll = WritesOnEntering(frame: route.view.bounds)
        scroll.contentSize = CGSize(width: route.view.bounds.width, height: route.view.bounds.height * 4)
        route.view.addSubview(scroll)
        window.layoutIfNeeded()
        var rows = ScrollInsetsIOS.Rows()
        rows.adjustment = .never
        ScrollInsetsIOS.write(scroll, in: route.view, terms: .init(), rows: rows)
        assertUIKitOwnsIndicators(scroll)
        let rightAtRest = try indicatorRightInset(scroll)
        navigation.pushViewController(UIViewController(), animated: false)
        window.layoutIfNeeded()
        navigation.popViewController(animated: true)
        let pop = try XCTUnwrap(navigation.transitionCoordinator)
        var moving = false
        pop.animate(alongsideTransition: { _ in moving = true })
        waitFor("the pop's animation to begin") { moving }
        window.layoutIfNeeded()
        XCTAssertNotNil(navigation.transitionCoordinator, "the pop is under way")
        assertUIKitOwnsIndicators(scroll)
        XCTAssertEqual(try indicatorRightInset(scroll), rightAtRest, accuracy: 0.5)
        waitFor("the pop to end") { navigation.transitionCoordinator == nil }
        assertUIKitOwnsIndicators(scroll)
        XCTAssertEqual(try indicatorRightInset(scroll), rightAtRest, accuracy: 0.5)
    }

    func testAnExactObstructionTakesTheIndicatorsUntilItClears() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the writer needs a window") }
        let window = SideStripWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        let owner = UIViewController()
        window.rootViewController = owner
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let scroll = ScrollView(frame: owner.view.bounds)
        scroll.contentSize = CGSize(width: scroll.bounds.width, height: scroll.bounds.height * 4)
        owner.view.addSubview(scroll)
        window.layoutIfNeeded()

        var rows = ScrollInsetsIOS.Rows()
        rows.adjustment = .never
        ScrollInsetsIOS.write(scroll, in: owner.view, terms: .init(), rows: rows)
        scroll.contentOffset.y = 100 - scroll.adjustedContentInset.top
        assertUIKitOwnsIndicators(scroll)

        let terms = ScrollInsetsIOS.Terms(keyboard: [0, 0, 280, 0])
        ScrollInsetsIOS.write(scroll, in: owner.view, terms: terms, rows: rows)
        XCTAssertFalse(scroll.automaticallyAdjustsScrollIndicatorInsets)
        XCTAssertEqual(scroll.verticalScrollIndicatorInsets.bottom, 280)
        XCTAssertEqual(scroll.horizontalScrollIndicatorInsets.bottom, 280)
        XCTAssertEqual(scroll.contentOffset.y + scroll.adjustedContentInset.top, 100, accuracy: 0.5)

        ScrollInsetsIOS.write(scroll, in: owner.view, terms: .init(), rows: rows)
        assertUIKitOwnsIndicators(scroll)
        XCTAssertEqual(scroll.contentOffset.y + scroll.adjustedContentInset.top, 100, accuracy: 0.5)

        rows.indicatorsFollow = false
        rows.verticalIndicator[1] = 17
        ScrollInsetsIOS.write(scroll, in: owner.view, terms: .init(), rows: rows)
        XCTAssertFalse(scroll.automaticallyAdjustsScrollIndicatorInsets)
        XCTAssertEqual(scroll.verticalScrollIndicatorInsets.right, 17)
        XCTAssertEqual(scroll.horizontalScrollIndicatorInsets, .zero)

        rows = .init()
        ScrollInsetsIOS.write(scroll, in: owner.view, terms: .init(), rows: rows)
        assertUIKitOwnsIndicators(scroll)
    }

    private func assertUIKitOwnsIndicators(_ scroll: UIScrollView, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(scroll.automaticallyAdjustsScrollIndicatorInsets, file: file, line: line)
        XCTAssertEqual(scroll.verticalScrollIndicatorInsets, .zero, file: file, line: line)
        XCTAssertEqual(scroll.horizontalScrollIndicatorInsets, .zero, file: file, line: line)
    }

    private func indicatorRightInset(_ scroll: UIScrollView) throws -> CGFloat {
        scroll.flashScrollIndicators()
        scroll.layoutIfNeeded()
        let indicator = try XCTUnwrap(scroll.subviews.first {
            String(describing: type(of: $0)) == "_UIScrollViewScrollIndicator" && $0.bounds.height > $0.bounds.width
        })
        return scroll.bounds.maxX - indicator.frame.maxX
    }
}

/// A window with the closed iPhone Duo's 84-point side strip on its right.
private final class SideStripWindow: UIWindow {
    override var safeAreaInsets: UIEdgeInsets {
        var insets = super.safeAreaInsets
        insets.right = 84
        return insets
    }
}

/// A scroll view that writes its insets as it enters a window, as a node's scroller does (`NodeView.writeKeptTerms`).
private final class WritesOnEntering: ScrollView {
    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { rewrite?() }
    }
}
#endif
