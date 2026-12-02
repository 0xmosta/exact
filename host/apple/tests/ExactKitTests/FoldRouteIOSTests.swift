#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// `host/apple/tests/fixtures/fold-route.contract`: a route with no bar that a laptop fold's lower segment places
/// (`top="env(viewport-segment-top 0 1)"`) starts at that segment's top, and no cover pads it for the window's top inset.
final class FoldRouteIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?

    override func tearDown() {
        session?.destroy()
        session = nil
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    private func node(_ testId: String) throws -> NodeView {
        try XCTUnwrap(session?.presenter.views.values.first { $0.props["testId"] == testId }, "no \(testId)")
    }

    private func box(_ v: UIView) -> CGRect { v.convert(v.bounds, to: nil) }

    /// The route and its header start at the lower segment's top, the route ends within `ends` and the box at its foot
    /// at `foot`, `how` the route is placed.
    private func assertOnLowerSegment(_ lower: CGRect, ends: ClosedRange<CGFloat>, foot: CGFloat, _ how: String, line: UInt = #line) throws {
        let session = try XCTUnwrap(session), agent = Agent(session: session), navigation = session.presenter.navigationHost
        let route = try node("route"), header = try node("header"), marker = try node("foot")
        func facts() -> String { "route \(box(route)), header \(box(header)), foot \(box(marker)), lower segment \(lower)" }
        waitFor("the route placed by \(how) starts at the lower segment's top and ends within \(ends), its foot at \(foot)", cap: 5, facts: facts,
                onFailure: { XCTFail($0, line: line) }) {
            abs(self.box(route).minY - lower.minY) < 0.5 && ends.contains(self.box(route).maxY) && abs(self.box(marker).maxY - foot) < 0.5
                && !navigation.coversAnswerOwed && !agent.nativeInFlight()
        }
        XCTAssertNotNil(header.window, "\(how): the header is shown", line: line)
        XCTAssertGreaterThan(box(header).height, 0, "\(how): the header takes room: \(facts())", line: line)
        XCTAssertEqual(box(header).minY, lower.minY, accuracy: 0.5, "\(how): the header starts at the segment's top: \(facts())", line: line)
    }

    /// The fixture over the whole screen of a device with no fold, folded in two rows as a laptop fold divides a
    /// turned iPhone Duo. Placed by a height of its own, the route's content ends at the window's bottom; placed by
    /// `bottom`, above the home indicator.
    private func routeStartsAtTheLowerSegment(in scene: UIWindowScene, ownerLayout: Bool) throws {
        let plan = try fixturePlan("FOLD_ROUTE")
        let session = ExactApp.shared.makeSession(label: "fold-route", ownerLayout: ownerLayout)
        self.session = session
        let view = ExactView(session: session), host = UIViewController(), window = UIWindow(windowScene: scene)
        window.frame = scene.screen.bounds
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        let p = session.presenter
        waitFor("the route is shown") { p.navigationHost.activeRoute?.node.props["testId"] == "route" }
        // Whether the device folds is known once UIKit 27.1 has reported its hinge, or that it has none
        if #available(iOS 27.1, *) { waitFor("the device's fold is known", cap: 5) { p.hingeReported } }
        guard !p.hasFold else { throw XCTSkip("this device's own fold divides it; the test folds a device that has none") }
        let safe = view.safeAreaInsets, end = window.bounds.maxY
        guard safe.top > 0, safe.bottom > 0 else { throw XCTSkip("this screen has no top and bottom inset as it is held: \(safe)") }
        let rows = try Segments.even(viewport: window.bounds.size, cols: 1, rows: 2, gap: 40)
        XCTAssertNil(view.prefer(ViewportFold(posture: "folded", cols: 1, rows: 2, rects: rows)))
        let lower = rows[1]
        XCTAssertGreaterThan(lower.minY, safe.top, "the lower segment starts below the window's top inset")
        // Without the owner layout the home indicator's cover adds to the route's padding, which grows a box with a
        // height of its own by it
        try assertOnLowerSegment(lower, ends: (end - 0.5)...(end + (ownerLayout ? 0 : safe.bottom) + 0.5), foot: end, "a height of its own")
        p.press(try node("pin").id)
        let bottom = ownerLayout ? end - safe.bottom : end
        try assertOnLowerSegment(lower, ends: (bottom - 0.5)...(bottom + 0.5), foot: end - safe.bottom, "`bottom`")
    }

    /// The route's box clears the window's top inset, so no cover pads its top (`NavigationHost.routeSafe`).
    func testARouteOnALaptopFoldsLowerSegmentStartsAtTheSegmentsTop() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the window's top inset is a scene window's") }
        try routeStartsAtTheLowerSegment(in: scene, ownerLayout: false)
    }

    /// Under the owner layout the route's own placement clears the top band (LLP 1123 D3, "A root its own placement
    /// sets in"), and no cover grows the box of a route with a height of its own.
    func testUnderTheOwnerLayoutARouteOnALaptopFoldsLowerSegmentStartsAtTheSegmentsTop() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the window's top inset is a scene window's") }
        try routeStartsAtTheLowerSegment(in: scene, ownerLayout: true)
    }
}
#endif
