#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// A page that scrolls only down, under side bands it takes as insets (LLP 1123 D14), and a strip that scrolls only
/// sideways, under the bottom band (`scripts/fixtures/side-band-range.contract`). Content that fits the axis a scroller
/// does not scroll gives UIKit no range there, so a person's fling ends where UIKit's own deceleration takes it: the
/// scroller leaves the rest UIKit proposes as it is, whichever way the finger drifted. Its checks read UIKit's public
/// state alone (the content size, the adjusted insets and the rest the scroll view's delegate leaves), so they hold
/// however the host clears the bands.
final class SideBandRangeIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?

    override func tearDown() {
        session?.destroy()
        session = nil
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    func testAFlingKeepsUIKitsRestUnderEverySideBand() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the safe area is a scene window's") }
        let session = ExactApp.shared.makeSession(label: "side-band-range")
        self.session = session
        let view = ExactView(session: session), host = UIViewController(), window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        self.window = window
        host.view.addSubview(view)
        XCTAssertNil(session.boot(plan: try fixturePlan("SIDE_BAND_RANGE"), size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        let p = session.presenter, agent = Agent(session: session)
        func node(_ testId: String) throws -> NodeView { try XCTUnwrap(p.views.values.first { $0.props["testId"] == testId }, testId) }
        func scroll(_ testId: String) throws -> ScrollView { try XCTUnwrap(try node(testId).scroll, testId) }
        func windowBox(_ testId: String) -> CGRect? { (try? node(testId)).map { $0.convert($0.bounds, to: nil) } }
        // The writer has written the bands over both scrollers
        func settled() -> Bool {
            guard !agent.nativeInFlight(), let page = try? scroll("page"), let strip = try? scroll("strip") else { return false }
            let band = host.view.safeAreaInsets, i = page.adjustedContentInset
            return abs(i.left - band.left) < 0.5 && abs(i.right - band.right) < 0.5 && abs(strip.adjustedContentInset.bottom - band.bottom) < 0.5
        }
        // A lift drifting toward each side of each axis, UIKit's projection of it clamped to the range UIKit has
        func lifts(_ sv: ScrollView, _ name: String) {
            let i = sv.adjustedContentInset, rate = sv.decelerationRate.rawValue, reach = rate / (1 - rate)
            let clamp = { (at: CGFloat, low: CGFloat, high: CGFloat) in min(max(at, low), max(low, high)) }
            for velocity in [CGPoint(x: 0.8, y: -1.5), CGPoint(x: -0.8, y: 1.5), CGPoint(x: 1.5, y: 0.8), CGPoint(x: -1.5, y: -0.8)] {
                let proposed = CGPoint(x: clamp(sv.contentOffset.x + velocity.x * reach, -i.left, sv.contentSize.width + i.right - sv.bounds.width),
                                       y: clamp(sv.contentOffset.y + velocity.y * reach, -i.top, sv.contentSize.height + i.bottom - sv.bounds.height))
                var rest = proposed
                sv.delegate?.scrollViewWillEndDragging?(sv, withVelocity: velocity, targetContentOffset: &rest)
                XCTAssertEqual(rest, proposed, "\(name): a lift at \(velocity) keeps the rest UIKit proposes")
            }
        }

        let base = host.view.safeAreaInsets
        // Bands added to the screen's own: one on the left, one on the right, a turned iPhone's on both sides, and the
        // tab bar's rail beside an open iPhone Duo's routes
        let bands: [(String, UIEdgeInsets)] = [
            ("a left band", UIEdgeInsets(top: 0, left: 84, bottom: 0, right: 0)),
            ("a right band", UIEdgeInsets(top: 0, left: 0, bottom: 0, right: 84)),
            ("a turned iPhone's bands", UIEdgeInsets(top: 0, left: 59, bottom: 0, right: 59)),
            ("a tab rail's band", UIEdgeInsets(top: max(0, 82 - base.top), left: 0, bottom: max(0, 34 - base.bottom), right: max(0, 84 - base.right))),
        ]
        for ignore in ["container", "container left right"] {
            if ignore != "container" {
                let route = try node("route"), was = route.style["safe_area_ignore"]
                p.press(try node("sides").id)
                waitFor("the route takes \(ignore)", cap: 5) { route.style["safe_area_ignore"] != was }
            }
            for (added, extra) in bands {
                host.additionalSafeAreaInsets = extra
                waitFor("the route ignoring \(ignore) under \(added)", cap: 5, facts: {
                    "safe area \(host.view.safeAreaInsets), page \(String(describing: (try? scroll("page"))?.adjustedContentInset)), strip \(String(describing: (try? scroll("strip"))?.adjustedContentInset))"
                }) { settled() }
                let name = "under \(added), \(host.view.safeAreaInsets), in a route ignoring \(ignore)"
                let page = try scroll("page"), strip = try scroll("strip"), i = page.adjustedContentInset, s = strip.adjustedContentInset
                XCTAssertLessThanOrEqual(page.contentSize.width + i.left + i.right, page.bounds.width + 0.5, "\(name): the page has no sideways range")
                XCTAssertLessThanOrEqual(strip.contentSize.height + s.top + s.bottom, strip.bounds.height + 0.5, "\(name): the strip has no range down")
                XCTAssertEqual(try XCTUnwrap(windowBox("content")).minX, host.view.safeAreaInsets.left, accuracy: 0.5, "\(name): the page's content rests past the left band")
                page.contentOffset.y = page.contentSize.height / 2
                strip.contentOffset.x = strip.contentSize.width / 2
                lifts(page, "the page \(name)")
                lifts(strip, "the strip \(name)")
            }
        }

        // Content wider than the port keeps that range for a script, and a lift drifting along it still leaves UIKit's
        // rest as it is
        p.press(try node("wide").id)
        waitFor("the page's content is wide", cap: 5) { !agent.nativeInFlight() && abs(((try? scroll("page"))?.contentSize.width ?? 0) - 2000) < 0.5 }
        let page = try scroll("page")
        page.contentOffset.y = page.contentSize.height / 2
        lifts(page, "the page with wide content")
    }
}
#endif
