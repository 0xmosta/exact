#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// Where the bar places a hosted readout (LLP 1141.004 D3): the room it is laid out in and the device pixels
/// it is drawn on.
final class BarHostedPlacementIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?
    private var turned = false

    override func tearDown() {
        session?.destroy()
        session = nil
        if turned { XCTAssertNoThrow(try turn(landscape: false)) }
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    private func makeSession() -> ExactSession {
        let session = ExactApp.shared.makeSession(label: "bar-placement-\(UUID().uuidString)")
        self.session = session
        return session
    }

    private func show(_ controller: UIViewController, in scene: UIWindowScene) -> UIWindow {
        let window = UIWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        window.rootViewController = controller
        window.makeKeyAndVisible()
        self.window = window
        return window
    }

    private func fixture(in scene: UIWindowScene) throws -> (ExactSession, UINavigationController) {
        let plan = try fixturePlan("BAR_HOSTED"), session = makeSession()
        let host = UIViewController(), view = ExactView(session: session)
        let window = show(host, in: scene)
        view.frame = host.view.bounds
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        host.view.addSubview(view)
        XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
        view.layoutIfNeeded()
        waitFor("both readouts enter the fixture's bar") {
            guard let item = session.presenter.navigationHost.primaryNavigation?.topViewController?.navigationItem else { return false }
            let items = (item.leftBarButtonItems ?? []) + (item.rightBarButtonItems ?? [])
            return ["sync-status", "syncing"].allSatisfy { id in
                items.contains { ($0.customView as? HostedItemView)?.node.props["testId"] == id && $0.customView?.window === window }
            }
        }
        return (session, try XCTUnwrap(session.presenter.navigationHost.primaryNavigation))
    }

    private func route(_ ops: [[String: Any]], header: [Int]) throws -> (Presenter, RouteController, UINavigationController) {
        let p = makeSession().presenter
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["navigationKey": "log"]],
            ["op": "create", "id": 2, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 3, "kind": "text", "props": ["text": "Log", "accessibilityRole": "heading"]],
        ] + ops + [
            ["op": "children", "id": 2, "ids": header],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[1]))
        let nav = UINavigationController(navigationBarClass: RouteNavigationBar.self, toolbarClass: nil)
        route.host = p.navigationHost
        nav.setViewControllers([route], animated: false)
        p.navigationHost.registerStack(nav)
        return (p, route, nav)
    }

    private func status(_ id: Int) -> [String: Any] {
        ["op": "create", "id": id, "kind": "view", "props": ["accessibilityRole": "status"]]
    }

    private func frame(_ id: Int, _ width: CGFloat, _ height: CGFloat, x: CGFloat = 0, y: CGFloat = 0) -> [String: Any] {
        ["op": "frame", "id": id, "x": x, "y": y, "w": width, "h": height]
    }

    private func node(_ testId: String, in p: Presenter) throws -> NodeView {
        try XCTUnwrap(p.views.values.first { $0.props["testId"] == testId }, testId)
    }

    private func item(for node: NodeView, on route: RouteController) throws -> UIBarButtonItem {
        let items = (route.navigationItem.leftBarButtonItems ?? []) + (route.navigationItem.rightBarButtonItems ?? [])
        return try XCTUnwrap(items.first { ($0.customView as? HostedItemView)?.node === node }, "readout #\(node.id)")
    }

    private func assertWholePixelEdges(_ readout: NodeView, scale: CGFloat) {
        let rect = readout.convert(readout.bounds, to: nil)
        for (edge, point) in [("left", rect.minX), ("top", rect.minY), ("right", rect.maxX), ("bottom", rect.maxY)] {
            let pixel = point * scale
            XCTAssertEqual(pixel, pixel.rounded(), accuracy: 0.01, "readout #\(readout.id)'s \(edge) edge at \(scale)x")
        }
    }

    private func waitForItems(_ views: [HostedItemView], in window: UIWindow, scale: CGFloat) {
        waitFor("UIKit finishes placing the items at their laid-out sizes") {
            views.allSatisfy { view in
                guard view.window === window, let layer = view.layer.presentation(),
                      abs(view.bounds.height - view.size.height) <= 1.01 / scale,
                      view.bounds.width >= view.size.width - 0.01 else { return false }
                let model = view.layer.convert(view.layer.bounds, to: nil)
                let shown = layer.convert(layer.bounds, to: nil)
                return [shown.minX - model.minX, shown.minY - model.minY, shown.width - model.width,
                        shown.height - model.height, model.width - view.bounds.width,
                        model.height - view.bounds.height].allSatisfy { abs($0) < 0.01 }
            }
        }
    }

    private func turn(landscape: Bool) throws {
        let touch = try TouchRunner(self)
        defer { touch.connection.cancel() }
        // The device's landscapeLeft is the interface's landscapeRight.
        let (device, interface): (String, UIInterfaceOrientation) = landscape ? ("landscapeLeft", .landscapeRight) : ("portrait", .portrait)
        turned = true
        let reply = try touch.ask(["op": "orientation", "to": device])
        XCTAssertEqual(reply["device"] as? String, device, "the device's orientation")
        let scene = try XCTUnwrap(hostedWindowScene(), "no scene to turn")
        let now = { scene.effectiveGeometry.interfaceOrientation }
        waitFor("the scene turns with the device", facts: { "its orientation \(now().rawValue), asked \(interface.rawValue)" }) { now() == interface }
        guard now() == interface else { throw XCTestError(.timeoutWhileWaiting) }
        turned = landscape
    }

    /// The device turned by the touch runner, as a person turns it (`docs/testing.md`): UIKit lays the bar out at a
    /// width it does not keep on the way, and the room is the settled bar's.
    func testAReadoutsRoomIsAThirdOfItsBarAfterATurnAndBack() throws {
        guard ProcessInfo.processInfo.environment["EXACT_TOUCH_PORT"] != nil else {
            throw missing("touch", "the device turns to landscape and back")
        }
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "UIKit lays out the bar in the app window")
        }
        let (session, nav) = try fixture(in: scene), p = session.presenter
        let window = try XCTUnwrap(window), bar = nav.navigationBar
        let id = try node("syncing", in: p).id, agent = Agent(session: session)

        for landscape in [true, false] {
            let previous = bar.bounds.width
            try turn(landscape: landscape)
            let direction = landscape ? "landscape" : "portrait"
            waitFor("UIKit lays out the \(direction) bar") {
                bar.bounds.width != previous && abs(bar.bounds.width - window.bounds.width) < 0.01
                    && nav.transitionCoordinator == nil
            }
            waitForMainQueue()
            waitFor("the owner reports settle at the new window width") {
                !agent.nativeInFlight() && !session.ownerInFlight
            }
            guard case .fit(let room)? = p.navigationHost.barItemBlocks[id]?.width,
                  case .fit(let told)? = p.owners.told[id]?.block.width else {
                return XCTFail("the readout has no reported fit block")
            }
            XCTAssertEqual(room, bar.bounds.width / 3, accuracy: 0.01, "\(direction) block for a \(bar.bounds.width)-point bar")
            XCTAssertEqual(told, bar.bounds.width / 3, accuracy: 0.01, "\(direction) room last reported to the kernel")
        }
    }

    /// A window's resize projects no bar.
    func testAReadoutsRoomFollowsItsBarWithNoProjection() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "UIKit lays out the bar in the app window")
        }
        let (p, route, nav) = try route([status(4), frame(4, 32, 20)], header: [3, 4])
        let window = show(nav, in: scene)
        window.layoutIfNeeded()
        p.navigationHost.prepareRoutes([route], in: nav)

        let bar = nav.navigationBar, initial = bar.bounds.width
        guard case .fit(let before)? = p.navigationHost.barItemBlocks[4]?.width else { return XCTFail("the readout has no fit block") }
        XCTAssertEqual(before, initial / 3, accuracy: 0.01)
        window.frame.size.width = (initial * 0.75).rounded()
        window.layoutIfNeeded()
        waitFor("the bar narrows with the window") { abs(bar.bounds.width - window.bounds.width) < 0.01 }
        XCTAssertLessThan(bar.bounds.width, initial, "the bar actually narrowed")
        guard case .fit(let after)? = p.navigationHost.barItemBlocks[4]?.width else { return XCTFail("the readout has no fit block after resize") }
        XCTAssertEqual(after, bar.bounds.width / 3, accuracy: 0.01, "fit block for the narrowed \(bar.bounds.width)-point bar")
    }

    /// UIKit puts a centred item's edges on whole pixels, so one holding a readout an odd number of pixels tall is
    /// a pixel taller than it. The header's frame is fractional here, which no readout's pixels follow.
    func testAHostedReadoutIsDrawnOnWholePixelsFromItsStand() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "UIKit lays out the bar in the app window")
        }
        let scale = scene.screen.scale
        let (p, route, nav) = try route([status(4), status(5), status(6)], header: [3, 4, 5, 6])
        let window = show(nav, in: scene)
        p.viewport.frame = window.bounds
        window.insertSubview(p.viewport, at: 0)
        p.apply(wireBatch([
            frame(2, 200, 44, x: 1.2 / scale, y: 0.9 / scale),
            frame(4, 61.4 / scale, 61 / scale), frame(5, 60 / scale, 63 / scale), frame(6, 61 / scale, 61 / scale),
        ]))
        p.navigationHost.prepareRoutes([route], in: nav)
        let ids: [UInt32] = [4, 5, 6]
        let views = try ids.map { id -> HostedItemView in
            let node = try XCTUnwrap(p.views[id])
            return try XCTUnwrap(item(for: node, on: route).customView as? HostedItemView)
        }
        waitForItems(views, in: window, scale: scale)
        for view in views { assertWholePixelEdges(view.node, scale: scale) }
        let inner = try XCTUnwrap(views.first { $0.edge == nil }, "an item that centres its readout")
        let original = inner.bounds
        inner.bounds.size = CGSize(width: inner.size.width + 1 / scale, height: inner.size.height + 1 / scale)
        inner.setNeedsLayout()
        inner.layoutIfNeeded()
        let origin = inner.stand.frame.origin
        XCTAssertEqual(origin.x * scale, (origin.x * scale).rounded(), accuracy: 0.01, "the stand centres across one pixel of slack")
        XCTAssertEqual(origin.y * scale, (origin.y * scale).rounded(), accuracy: 0.01, "the stand centres down one pixel of slack")
        inner.bounds = original
        inner.setNeedsLayout()
        inner.layoutIfNeeded()
        let readout = views[0].node
        XCTAssertEqual(readout.bounds.width * scale, 61, accuracy: 0.01, "a readout is snapped from its stand, not the fractional header")
        XCTAssertEqual(readout.grid?.origin.layoutX, 0)
        XCTAssertEqual(readout.grid?.origin.layoutY, 0)
        p.apply(wireBatch([frame(2, 200, 44, x: 0.05 / scale, y: 0.3 / scale)]))
        XCTAssertEqual(readout.bounds.width * scale, 61, accuracy: 0.01, "moving the hidden header does not regrid the readout")
        XCTAssertEqual(readout.grid?.origin.layoutX, 0)
        XCTAssertEqual(readout.grid?.origin.layoutY, 0)
    }

    /// A window that moves to a display of another scale is drawn again on its grid (`regridAll`), and no batch
    /// need follow: the item takes its readout's size there.
    func testAHostedItemFollowsItsReadoutOntoAnotherDisplaysGrid() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "UIKit lays out the bar in the app window")
        }
        let (session, nav) = try fixture(in: scene), p = session.presenter
        let window = try XCTUnwrap(window), route = try XCTUnwrap(nav.topViewController as? RouteController)
        let readout = try node("syncing", in: p)
        let view = try XCTUnwrap(item(for: readout, on: route).customView as? HostedItemView)
        waitForItems([view], in: window, scale: p.gridScale)
        let scale: CGFloat = p.gridScale == 3 ? 2 : 3
        // These far edges round differently at 2x and 3x.
        p.apply(wireBatch([frame(Int(readout.id), 75.34, 21.34)]))
        let layout = try XCTUnwrap(readout.grid?.layout)
        let next = PixelGrid.place(layout, in: .zero, scale: scale).drawn
        XCTAssertNotEqual(view.size, CGSize(width: next.maxX, height: next.maxY), "the new grid changes the readout's size")
        window.traitOverrides.displayScale = scale
        window.updateTraitsIfNeeded()
        waitFor("the presenter redraws the readout at \(scale)x", facts: {
            "presenter \(p.gridScale)x, readout drawn at \(readout.grid?.origin.scale ?? 0)x, item trait \(view.traitCollection.displayScale)x"
        }) {
            p.gridScale == scale && readout.grid?.origin.scale == Int(scale) && view.traitCollection.displayScale == scale
        }
        let drawn = try XCTUnwrap(readout.grid?.drawn)
        let size = CGSize(width: drawn.maxX, height: drawn.maxY)
        XCTAssertEqual(view.size, size, "the item refits to the readout on the new grid")
        guard view.size == size else { return }
        waitForItems([view], in: window, scale: scale)
        assertWholePixelEdges(readout, scale: scale)
    }
}
#endif
