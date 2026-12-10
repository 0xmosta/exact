#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactTraces

/// The agent's `perf render` (LLP 1144 D10) over a screen of known counts
/// (`tests/fixtures/render-inventory.contract`): a rounded clip around padded
/// content counts as `corner` with the card's pixels, a masked box as `mask`, a
/// fixed bar's filter as `fixed`, each in its node's row; a mask below the port
/// is mounted and not shown; a row's pixels are its raw area to a hundredth,
/// and a kind's rows add up to `features` once rounded; the read takes model
/// values where a trace's takes an animation's, and starts no measurement.
final class AgentRenderIOSTests: XCTestCase {
    private var session: ExactSession?
    override func tearDown() { session?.destroy(); session = nil; super.tearDown() }

    func testTheInventoryOfAScreenOfKnownCounts() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the inventory reads a window's layers") }
        let (agent, window) = try mounted(in: scene)
        let p = agent.session.presenter
        func node(_ testId: String) throws -> NodeView { try XCTUnwrap(p.views.values.first { $0.props["testId"] == testId }, testId) }
        // Exact gives no iOS box a Core Animation filter, so the fixture's bar takes one as UIKit's own layers do
        try node("bar").layer.compositingFilter = "multiplyBlendMode"
        let scale = Double(window.traitCollection.displayScale)
        func px(_ w: Double, _ h: Double) -> Double { (w * h * scale * scale).rounded() }
        let feed = try XCTUnwrap(try node("feed").scrollView)

        let followed = try reply(agent.render(["scroller": Int(try node("feed").id)]))
        XCTAssertEqual(followed.reply["scroller"] as? String, "feed")
        XCTAssertEqual(followed.reply["offset"] as? Double, 0)
        XCTAssertNotNil(followed.reply["ms"])
        XCTAssertNil(followed.reply["landing"] ?? followed.reply["loading"] ?? followed.reply["drawing"] ?? followed.reply["moving"] ?? followed.reply["rastering"], "the screen settled")
        XCTAssertEqual(followed.row("corner", "card"), ["corner", "content", "card", 16, 120, 1, 1, px(358, 120)] as NSArray, "the card's whole box, padding included")
        XCTAssertEqual(followed.row("mask", "faded"), ["mask", "content", "faded", 168, 100, 1, 1, px(358, 100)] as NSArray)
        XCTAssertEqual(followed.row("mask", "faded-below"), ["mask", "content", "faded-below", 2426, 100, 1, 0, 0] as NSArray, "mounted below the port, not shown")
        let bar = try XCTUnwrap(followed.row("filter", "bar"))
        XCTAssertEqual([bar[1], bar[5], bar[6], bar[7]] as NSArray, ["fixed", 1, 1, px(390, 60)] as NSArray)
        for i in 0..<45 {
            XCTAssertEqual(followed.row("mask", "dot-\(i)"), ["mask", "content", "dot-\(i)", 300 + Double(i / 12 * 30), 20, 1, 1, px(20, 20)] as NSArray, "every node keeps its row")
        }
        // Each kind's rows add up to its features: the shown layers, and their pixels once rounded
        let features = try XCTUnwrap(followed.reply["features"] as? [String: [Double]])
        for kind in FrameSampler.renderFeatures {
            let rows = followed.rows.filter { $0[0] as? String == kind }
            let hundredths = rows.reduce(0) { $0 + FrameSampler.hundredths($1[7] as? Double ?? 0) }
            XCTAssertEqual(features[kind], [rows.reduce(0) { $0 + Double($1[6] as? Int ?? 0) }, Double(FrameSampler.wholePixels(hundredths))], kind)
        }

        // A trace merges the 47 masks in the feed into one row of their sums, where the agent keeps each
        let content = p.scrollContent(of: feed).map(\.layer)
        let traced = FrameSampler.renderInventory(in: window, scroller: feed, content: content)
        let merged = try XCTUnwrap((traced["rows"] as? [[Any]])?.first { $0[0] as? String == "mask" && $0[1] as? String == "content" })
        XCTAssertEqual(merged as NSArray, ["mask", "content", "47 nodes", 168, 2358, 47, 46, px(358, 100) + 45 * px(20, 20)] as NSArray)

        // Held by an animation, the card is drawn 50 points down and the bar below the window: a trace reads where
        // they are drawn, the card in the feed's content coordinates, and the agent their model values
        for (view, by) in [(try node("card"), 50.0), (try node("bar"), 1000)] {
            let held = CABasicAnimation(keyPath: "position.y")
            held.fromValue = view.layer.position.y + by; held.toValue = held.fromValue; held.duration = 1000
            view.layer.add(held, forKey: "held")
        }
        let card = try node("card").layer
        let end = Date(timeIntervalSinceNow: 5)
        while card.presentation()?.position.y != card.position.y + 50, Date() < end { RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.05)) }
        let drawnRows = try XCTUnwrap(FrameSampler.renderInventory(in: window, scroller: feed, content: content, collapse: false)["rows"] as? [[Any]])
        func drawn(_ kind: String, _ node: String) -> [Any]? { drawnRows.first { $0[0] as? String == kind && $0[2] as? String == node } }
        XCTAssertEqual(drawn("corner", "card")?[3] as? Double, 66)
        XCTAssertNil(drawn("filter", "bar"), "the bar is drawn outside the window")
        let model = try reply(agent.render(["scroller": Int(try node("feed").id)]))
        XCTAssertEqual(model.row("corner", "card")?[3] as? Double, 16)
        XCTAssertEqual(model.row("filter", "bar")?[7] as? Double, px(390, 60))
        for name in ["card", "bar"] { try node(name).layer.removeAnimation(forKey: "held") }

        // What UIKit adds to a scroller beside its content view (an edge effect, its indicators) stays fixed
        let chrome = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 40))
        chrome.layer.mask = CALayer()
        chrome.layer.mask?.frame = chrome.bounds
        feed.addSubview(chrome)
        XCTAssertEqual(try reply(agent.render(["scroller": Int(try node("feed").id)])).row("mask", "feed")?[1] as? String, "fixed")
        chrome.removeFromSuperview()
        // So does what it adds to the document's scroller beside the document, its pixels to a hundredth
        let pageChrome = UIView(frame: CGRect(x: 0, y: 0, width: 10.1, height: 10.1))
        pageChrome.layer.mask = CALayer()
        pageChrome.layer.mask?.frame = pageChrome.bounds
        p.viewport.addSubview(pageChrome)
        let top = (pageChrome.convert(pageChrome.bounds, to: window).minY * 10).rounded() / 10
        let unnamed = try reply(agent.render(["scroller": "page"])).rows.filter { $0[0] as? String == "mask" && $0[2] as? String == "" }
        XCTAssertEqual(unnamed as NSArray, [["mask", "fixed", "", top, 10.1, 1, 1, (10.1 * 10.1 * scale * scale * 100).rounded() / 100]] as NSArray)
        pageChrome.removeFromSuperview()

        // With no scroller followed every row is the window's, and what lies outside it has none
        let unfollowed = try reply(agent.render([:]))
        XCTAssertNil(unfollowed.reply["scroller"])
        XCTAssertEqual(unfollowed.row("corner", "card")?[1] as? String, "fixed")
        XCTAssertEqual(unfollowed.row("corner", "card")?[7] as? Double, px(358, 120))
        XCTAssertNil(unfollowed.row("mask", "faded-below"))
        // The document's own scroller holds the bar too
        let page = try reply(agent.render(["scroller": "page"]))
        XCTAssertEqual(page.reply["scroller"] as? String, "page")
        XCTAssertEqual(page.row("filter", "bar")?[1] as? String, "content")

        // A read changes nothing: where any other request outside a driver's launch starts measuring work, and `perf`
        // always does, `perf render` starts none
        let measuring = HatchDiagnosticsLink.measuring, out = Agent.out
        defer { HatchDiagnosticsLink.measuring = measuring; Agent.out = out }
        Agent.out = FileHandle.nullDevice
        HatchDiagnosticsLink.measuring = false
        agent.handle(op: "perf", ["op": "perf", "render": true], line: "")
        XCTAssertFalse(HatchDiagnosticsLink.measuring, "perf render starts no measurement")
        agent.handle(op: "perf", ["op": "perf"], line: "")
        XCTAssertTrue(HatchDiagnosticsLink.measuring, "perf starts it")

        XCTAssertEqual(agent.render(["scroller": Int(try node("bar").id)])["error"] as? String,
                       "perf render: view \(try node("bar").id) does not scroll; name the node whose overflow scrolls, or page for the document's own scroller")
        XCTAssertEqual(agent.render(["scroller": 999_999])["error"] as? String, "perf render: no view 999999 is mounted")
        XCTAssertEqual(agent.render(["scroller": "feed"])["malformed"] as? Bool, true)
        let installed = TraceLink.renderInventory
        TraceLink.renderInventory = nil
        defer { TraceLink.renderInventory = installed }
        XCTAssertTrue((agent.render([:])["error"] as? String)?.contains("ExactTraces.install()") == true)
    }

    /// A read waits for drawing within its deadline and says when drawing outlasts it, and drawing whose completion
    /// starts motion is read after that motion, since the read takes motion and pending work from the same turns
    func testDrawingIsWaitedForWithinTheDeadlineAndItsMotionAfterIt() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the inventory reads a window's layers") }
        let (agent, _) = try mounted(in: scene)
        let card = try XCTUnwrap(agent.session.presenter.views.values.first { $0.props["testId"] == "card" }).layer
        let drawing = SvgLink.drawing
        defer { SvgLink.drawing = drawing }
        // An SVG picture that never draws holds the read to its deadline, which the reply names
        SvgLink.drawing = { 1 }
        let began = ContinuousClock.now
        let held = agent.render([:], until: began + .milliseconds(400))
        XCTAssertEqual(held["drawing"] as? Bool, true)
        XCTAssertLessThan(ContinuousClock.now - began, .seconds(1), "the read ends by its deadline")
        // One that draws on the read's third sample and fades the card in as it does
        var samples = 0, faded: ContinuousClock.Instant?
        SvgLink.drawing = {
            samples += 1
            guard samples == 3 else { return samples < 3 ? 1 : 0 }
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0.5; fade.toValue = 1; fade.duration = 0.3
            card.add(fade, forKey: "drawn")
            faded = .now
            return 0
        }
        let read = agent.render([:])
        XCTAssertNil(read["drawing"] ?? read["moving"])
        let fadedAt = try XCTUnwrap(faded, "the drawing finished during the read")
        XCTAssertGreaterThanOrEqual(ContinuousClock.now - fadedAt, .milliseconds(300), "the read came after the fade its drawing started")
        card.removeAnimation(forKey: "drawn")
    }

    /// Each layer's area is kept in whole hundredths of a device pixel, as the scroll-feel recorder keeps it, and a
    /// sum of them rounds half up once: 100.497 px is 10,050 hundredths, so 101 px
    func testAreasAreWholeHundredthsRoundedOnce() {
        XCTAssertEqual(FrameSampler.hundredths(100.497), 10_050)
        XCTAssertEqual([10_049, 10_050].map(FrameSampler.wholePixels), [100, 101])
    }

    /// A native list's content is its cells (`Presenter.scrollContent`), in its content coordinates, and what lies
    /// beside them in it, as UIKit's edge effects and indicators do, is fixed
    func testANativeListsCellsAreItsContent() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the inventory reads a window's layers") }
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        window.rootViewController = UIViewController()
        window.makeKeyAndVisible()
        let session = ExactApp.shared.makeSession(label: "render-inventory-list")
        self.session = session
        let layout = UICollectionViewFlowLayout()
        layout.itemSize = CGSize(width: 100, height: 50)
        let list = UICollectionView(frame: CGRect(x: 0, y: 100, width: 390, height: 300), collectionViewLayout: layout)
        list.contentInsetAdjustmentBehavior = .never
        let cells = OneMaskedCell()
        list.register(UICollectionViewCell.self, forCellWithReuseIdentifier: OneMaskedCell.reuse)
        list.dataSource = cells
        window.rootViewController?.view.addSubview(list)
        let chrome = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 40))
        chrome.layer.mask = CALayer()
        chrome.layer.mask?.frame = chrome.bounds
        list.addSubview(chrome)
        list.layoutIfNeeded()
        let scale = Double(window.traitCollection.displayScale)
        let rows = try XCTUnwrap(FrameSampler.renderInventory(in: window, scroller: list, content: session.presenter.scrollContent(of: list).map(\.layer),
                                                              collapse: false, presentation: false)["rows"] as? [[Any]])
        XCTAssertEqual(rows.filter { $0[0] as? String == "mask" } as NSArray,
                       [["mask", "fixed", "", 100, 40, 1, 1, 390 * 40 * scale * scale], ["mask", "content", "", 0, 50, 1, 1, 100 * 50 * scale * scale]] as NSArray)
        withExtendedLifetime(cells) {}
    }

    private final class OneMaskedCell: NSObject, UICollectionViewDataSource {
        static let reuse = "cell"
        func collectionView(_ view: UICollectionView, numberOfItemsInSection section: Int) -> Int { 1 }
        func collectionView(_ view: UICollectionView, cellForItemAt path: IndexPath) -> UICollectionViewCell {
            let cell = view.dequeueReusableCell(withReuseIdentifier: Self.reuse, for: path)
            cell.layer.mask = CALayer()
            cell.layer.mask?.frame = cell.bounds
            return cell
        }
    }

    private struct Reply {
        let reply: [String: Any], rows: [[Any]]
        func row(_ kind: String, _ node: String) -> NSArray? { rows.first { $0[0] as? String == kind && $0[2] as? String == node }.map { $0 as NSArray } }
    }

    private func reply(_ r: [String: Any]) throws -> Reply {
        XCTAssertNil(r["error"], "\(r["error"] ?? "")")
        XCTAssertEqual(r["columns"] as? [String], ["kind", "place", "node", "top", "height", "count", "shown", "pixels"])
        return Reply(reply: r, rows: try XCTUnwrap(r["rows"] as? [[Any]]))
    }

    private func mounted(in scene: UIWindowScene) throws -> (Agent, UIWindow) {
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        window.rootViewController = UIViewController()
        window.makeKeyAndVisible()
        let session = ExactApp.shared.makeSession(label: "render-inventory")
        self.session = session
        XCTAssertNil(session.boot(plan: try fixturePlan("RENDER_INVENTORY"), size: window.bounds.size).error)
        session.presenter.viewport.frame = window.bounds
        window.rootViewController?.view.addSubview(session.presenter.viewport)
        session.presenter.viewport.layoutIfNeeded()
        return (Agent(session: session), window)
    }
}
#endif
