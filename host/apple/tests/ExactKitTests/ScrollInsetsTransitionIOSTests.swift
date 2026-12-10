#if os(iOS)
@testable import ExactKit
import UIKit
import XCTest

/// D14's writer while a navigation transition moves a route's view (LLP 1123): UIKit gives the view its band at rest
/// meanwhile, and the writer reads the device's band where the view stands.
@MainActor
final class ScrollInsetsTransitionIOSTests: XCTestCase {
    /// A route a pop uncovers enters the window beside where it rests, and its scroller writes its insets there, as a
    /// node's scroller does: once the pop's animation is under way, before the pop ends, its indicators are the ones it
    /// has at rest, as a reader can scroll it from then on. A window with an 84-point side band stands for the closed
    /// iPhone Duo's side strip, which the route's indicators lie over at rest.
    func testARouteAPopUncoversHasItsIndicatorsAtRestOnceThePopMoves() throws {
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
        let rest = scroll.verticalScrollIndicatorInsets
        navigation.pushViewController(UIViewController(), animated: false)
        window.layoutIfNeeded()
        navigation.popViewController(animated: true)
        let pop = try XCTUnwrap(navigation.transitionCoordinator)
        var moving = false
        pop.animate(alongsideTransition: { _ in moving = true })
        waitFor("the pop's animation to begin") { moving }
        window.layoutIfNeeded()
        XCTAssertNotNil(navigation.transitionCoordinator, "the pop is under way")
        XCTAssertEqual(scroll.verticalScrollIndicatorInsets, rest)
        waitFor("the pop to end") { navigation.transitionCoordinator == nil }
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
