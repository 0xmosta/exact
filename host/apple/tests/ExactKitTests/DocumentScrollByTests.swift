import XCTest
@testable import ExactKit
@testable import ExactNavigation
#if os(macOS)
import AppKit
#else
import UIKit
#endif

final class DocumentScrollByTests: XCTestCase {
    private final class CommandRecorder: ExactSessionDelegate {
        var commands: [(name: String, args: [Any])] = []
        func exactSession(_ session: ExactSession, command name: String, args: [Any]) {
            commands.append((name, args))
        }
    }

    private func documentOffset(of p: Presenter) -> CGPoint {
        #if os(macOS)
        p.viewport.contentView.bounds.origin
        #else
        p.viewport.contentOffset
        #endif
    }

    private func attach(_ p: Presenter, size: CGSize) -> AnyObject {
        #if os(macOS)
        _ = NSApplication.shared
        p.viewport.frame = NSRect(origin: .zero, size: size)
        p.viewport.scrollerStyle = .overlay
        p.viewport.tile()
        let window = NSWindow(contentRect: p.viewport.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        return window
        #else
        p.viewport.frame = CGRect(origin: .zero, size: size)
        let window = UIWindow(frame: p.viewport.frame)
        window.addSubview(p.viewport)
        return window
        #endif
    }

    func testScrollDocumentByMovesClampsAndHandlesZeroTravel() {
        let p = Presenter()
        let window = attach(p, size: CGSize(width: 300, height: 200))
        defer { withExtendedLifetime(window) {} }

        var scrolled: [(Double, Double)] = []
        p.onScrolled = { id, x, y in
            if id == nil { scrolled.append((x, y)) }
        }

        // Short document: zero travel moves zero and emits no scroll notification or refusal.
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 200.0],
        ]))
        p.scrollDocumentBy([50, 200])
        XCTAssertEqual(documentOffset(of: p), .zero)
        XCTAssertTrue(scrolled.isEmpty)

        // Grow document past the viewport on both axes (travel: 500 x 1800).
        p.apply(wireBatch([
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 800.0, "h": 2000.0],
        ]))

        p.scrollDocumentBy([50, 200])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 50, y: 200))
        XCTAssertEqual(scrolled.last?.0, 50)
        XCTAssertEqual(scrolled.last?.1, 200)

        p.scrollDocumentBy([25, 100])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 75, y: 300))

        // Clamp at far end; repeating past the end is a no-op.
        p.scrollDocumentBy([99999, 99999])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 500, y: 1800))
        let countAtMax = scrolled.count
        p.scrollDocumentBy([100, 100])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 500, y: 1800))
        XCTAssertEqual(scrolled.count, countAtMax)

        // Clamp back to origin.
        p.scrollDocumentBy([-99999, -99999])
        XCTAssertEqual(documentOffset(of: p), .zero)

        // Extreme finite deltas clamp cleanly without overflowing pixel snapping.
        p.scrollDocumentBy([1e308, 1e308])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 500, y: 1800))
        p.scrollDocumentBy([-1e308, -1e308])
        XCTAssertEqual(documentOffset(of: p), .zero)
    }

    func testNonFiniteAndBooleanDeltasMoveZeroWhileFiniteAxisStillScrolls() {
        let p = Presenter()
        let window = attach(p, size: CGSize(width: 300, height: 200))
        defer { withExtendedLifetime(window) {} }

        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 800.0, "h": 2000.0],
        ]))

        // Rust's JSON batch encodes non-finite numbers as `null` (`NSNull`).
        p.scrollDocumentBy([NSNull(), 120])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 0, y: 120))

        p.scrollDocumentBy([Double.nan, Double.infinity])
        p.scrollDocumentBy([-Double.infinity, Double.nan])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 0, y: 120))

        p.scrollDocumentBy([80, NSNull()])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 80, y: 120))

        // Booleans bridged as CFBoolean must not coerce to numeric 1.
        p.scrollDocumentBy([true, false])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 80, y: 120))
    }

    func testTwoArgScrollByRunsInSessionWhileThreeArgForwardsToDelegate() throws {
        let session = ExactApp.shared.makeSession(label: "scroll-by-session")
        let recorder = CommandRecorder()
        session.delegate = recorder
        defer { session.destroy() }

        let p = session.presenter
        let window = attach(p, size: CGSize(width: 300, height: 200))
        defer { withExtendedLifetime(window) {} }

        session.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view", "props": ["id": "port"], "style": ["overflow_y": "scroll"]],
            ["op": "create", "id": 3, "kind": "view"],
            ["op": "children", "id": 2, "ids": [3]],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 800.0, "h": 2000.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 200.0, "h": 100.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 0.0, "w": 200.0, "h": 500.0],
            ["op": "content", "id": 2, "w": 200.0, "h": 500.0],
            ["op": "command", "name": "scrollBy", "args": [50, 200]],
        ]))

        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 50, y: 200))
        XCTAssertTrue(recorder.commands.isEmpty, "2-arg scrollBy must be handled by ExactKit")
        let port = try XCTUnwrap(p.views[2])
        #if os(macOS)
        XCTAssertEqual(port.scroll?.contentView.bounds.origin, .zero)
        #else
        XCTAssertEqual(port.scrollView?.contentOffset, .zero)
        #endif

        // 3-arg scrollBy(id, x, y) keeps its existing delegation path and leaves the document viewport untouched.
        session.apply(wireBatch([
            ["op": "command", "name": "scrollBy", "args": ["port", 0, 150]],
        ]))
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 50, y: 200))
        XCTAssertEqual(recorder.commands.count, 1)
        XCTAssertEqual(recorder.commands.first?.name, "scrollBy")
        XCTAssertEqual(recorder.commands.first?.args.count, 3)
        XCTAssertEqual(recorder.commands.first?.args.first as? String, "port")
    }

    func testDocumentScrollByCancelsHeldFragmentWithoutDisarmingPendingFragment() throws {
        let p = Presenter()
        let window = attach(p, size: CGSize(width: 300, height: 200))
        defer { withExtendedLifetime(window) {} }

        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["navigationKey": "1"]],
            ["op": "create", "id": 2, "kind": "view", "props": ["id": "target"]],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 1800.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 800.0, "w": 100.0, "h": 40.0],
        ]))

        let route = try XCTUnwrap(p.views[1])
        let target = try XCTUnwrap(p.views[2])
        p.armFragment(NSNumber(value: 1))
        p.fragmentHeld = FragmentHold(route: route, target: target, name: "target", scrolls: p.personScrolls)
        XCTAssertNotNil(p.fragmentArm)
        XCTAssertNotNil(p.fragmentHeld)
        XCTAssertEqual(p.personScrolls, 0)

        p.scrollDocumentBy([0, 100])
        XCTAssertEqual(documentOffset(of: p), CGPoint(x: 0, y: 100))
        XCTAssertNil(p.fragmentHeld, "document scrollBy clears an already-held fragment")
        XCTAssertEqual(p.fragmentArm?.activation, 1, "a pending route fragment stays armed")
        XCTAssertEqual(p.personScrolls, 0, "programmatic scrollBy does not count as a person scroll")
    }

    #if os(iOS)
    func testDocumentScrollByUnderNavigationScrollsActiveRouteContentViewport() throws {
        let session = ExactApp.shared.makeSession(label: "scroll-by-nav")
        defer { session.destroy() }
        let p = session.presenter
        let size = CGSize(width: 320, height: 480)
        let host = UIViewController()
        let window = UIWindow(frame: CGRect(origin: .zero, size: size))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }

        let view = ExactView(session: session)
        view.frame = host.view.bounds
        host.view.addSubview(view)
        view.layoutIfNeeded()

        session.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["navigationKey": "home", "navigationBack": "back"], "style": ["overflow_y": "auto"]],
            ["op": "create", "id": 2, "kind": "view", "props": ["navigationKey": "home", "navigationBar": "none"]],
            ["op": "create", "id": 3, "kind": "view"],
            ["op": "children", "id": 2, "ids": [3]],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 320.0, "h": 480.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 320.0, "h": 480.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 0.0, "w": 600.0, "h": 1600.0],
            ["op": "content", "id": 2, "w": 600.0, "h": 1600.0],
        ]))
        view.layoutIfNeeded()

        XCTAssertTrue(p.documentFixed)
        let route = try XCTUnwrap(p.navigation.activeRouteSurface)
        let contentViewport = try XCTUnwrap(route.contentViewport)
        route.view.layoutIfNeeded()

        let inset = contentViewport.adjustedContentInset
        let maxX = max(-inset.left, contentViewport.contentSize.width + inset.right - contentViewport.bounds.width)
        let maxY = max(-inset.top, contentViewport.contentSize.height + inset.bottom - contentViewport.bounds.height)
        XCTAssertGreaterThan(maxX, 100)
        XCTAssertGreaterThan(maxY, 500)

        p.scrollDocumentBy([40, 180])
        XCTAssertEqual(contentViewport.contentOffset.x, 40 - inset.left, accuracy: 1)
        XCTAssertEqual(contentViewport.contentOffset.y, 180 - inset.top, accuracy: 1)
        // `perf render` follows the same scroller, with the active route's document as its content
        let masked = UIView(frame: CGRect(x: 0, y: 20, width: 100, height: 40))
        masked.layer.mask = CALayer()
        masked.layer.mask?.frame = masked.bounds
        try XCTUnwrap(p.views[3]).addSubview(masked)
        let render = Agent(session: session).render(["scroller": "page"])
        masked.removeFromSuperview()
        XCTAssertEqual(render["offset"] as? Double, (contentViewport.contentOffset.y * 100).rounded() / 100)
        let mask = try XCTUnwrap((render["rows"] as? [[Any]])?.first { $0[0] as? String == "mask" }, "\(render)")
        XCTAssertEqual([mask[1], mask[3], mask[4]] as NSArray, ["content", 20, 40] as NSArray, "in the document's coordinates")
        p.scrollDocumentBy([99999, 99999])
        XCTAssertEqual(contentViewport.contentOffset.x, maxX, accuracy: 1)
        XCTAssertEqual(contentViewport.contentOffset.y, maxY, accuracy: 1)
        p.scrollDocumentBy([-99999, -99999])
        XCTAssertEqual(contentViewport.contentOffset.x, -inset.left, accuracy: 1)
        XCTAssertEqual(contentViewport.contentOffset.y, -inset.top, accuracy: 1)
    }
    #endif

    #if os(macOS)
    func testCompiledContractPlanRunsDocumentScrollByEndToEnd() throws {
        _ = NSApplication.shared
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let source = """
        component App
          state tall = false
          state zero = 0
          action down
            scrollBy(50, 200)
          action show
            tall = true
            scrollBy(50, 200)
          action nonfinite
            scrollBy(1 / zero, 0 / zero)
            scrollBy(0 / zero, 50)
          action bottom
            scrollBy(99999, 99999)
          action top
            scrollBy(-99999, -99999)
          action child
            scrollBy("child", 0, 80)
          view
            column
              button "Down" testId="down" press=down
              button "Show" testId="show" press=show
              button "Nonfinite" testId="nonfinite" press=nonfinite
              button "Bottom" testId="bottom" press=bottom
              button "Top" testId="top" press=top
              button "Child" testId="child-down" press=child
              scroll id="child" height=80
                box height=400
              if tall
                box width=800 height=2000
        """
        let contractFile = dir.appendingPathComponent("app.contract")
        let planFile = dir.appendingPathComponent("app.plan")
        try source.write(to: contractFile, atomically: true, encoding: .utf8)

        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", contractFile.path, "-o", planFile.path]
        try compiler.run()
        compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)

        let session = ExactApp.shared.makeSession(label: "doc-scroll-by-e2e")
        let recorder = CommandRecorder()
        session.delegate = recorder
        let size = NSSize(width: 400, height: 600)
        XCTAssertNil(session.boot(plan: try Data(contentsOf: planFile), size: size).error)
        let view = ExactView(session: session)
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        defer { window.close(); session.destroy() }
        session.presenter.viewport.scrollerStyle = .overlay
        view.layoutSubtreeIfNeeded()

        func press(_ testId: String) throws {
            let button = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == testId })
            session.apply(session.runtime.press(button.id, now: session.now()))
        }
        let origin = { session.presenter.viewport.contentView.bounds.origin }

        // Zero travel on initial short page.
        try press("down")
        XCTAssertEqual(origin(), .zero)

        // Grow document and scroll in the same action.
        try press("show")
        XCTAssertEqual(origin(), CGPoint(x: 50, y: 200))

        // Non-finite values move 0 while the finite y axis still scrolls +50.
        try press("nonfinite")
        XCTAssertEqual(origin(), CGPoint(x: 50, y: 250))

        // Clamp to both ends.
        let range = session.presenter.viewport.scrollRange
        XCTAssertGreaterThan(range.maxX, 0)
        XCTAssertGreaterThan(range.maxY, 1000)
        try press("bottom")
        XCTAssertEqual(origin(), CGPoint(x: range.maxX, y: range.maxY))
        try press("top")
        XCTAssertEqual(origin(), .zero)

        // 3-arg scrollBy still forwards to delegate and leaves document at origin.
        try press("child-down")
        XCTAssertEqual(origin(), .zero)
        XCTAssertEqual(recorder.commands.count, 1)
        XCTAssertEqual(recorder.commands.first?.name, "scrollBy")
        XCTAssertEqual(recorder.commands.first?.args.first as? String, "child")
        let journal = session.agent(#"{"op":"logs","since":0}"#)
        XCTAssertFalse(journal.contains("refused") || journal.contains("unknown"), journal)
    }
    #endif
}
