#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

final class FirstLayoutIOSTests: XCTestCase {
    func testANativeStackIsLaidOutAtOneSizeBeforeItsFirstFrame() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "a navigation owner is installed in a window scene") }
        try nativeContainerIsLaidOutOnce("BARLESS_ROUTE", in: scene)
    }

    func testNativeTabsAreLaidOutAtOneSizeBeforeTheirFirstFrame() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "a navigation owner is installed in a window scene") }
        try nativeContainerIsLaidOutOnce("BOOT_TABS", in: scene)
    }

    /// Boots `key`'s plan as the launch generation at the view's first layout, in a window whose safe area is inset,
    /// and checks every size its first root is laid out at until the navigation owner is installed.
    private func nativeContainerIsLaidOutOnce(_ key: String, in scene: UIWindowScene) throws {
        let app = ExactApp.shared
        let plan = try fixturePlan(key)
        let previous = app.lastPlan.map { ExactGeneration(plan: $0, assets: app.resolver, token: app.selectedToken, module: app.lastModule) }
        app.installInitial(ExactGeneration(plan: plan, assets: app.resolver))
        let session = app.makeSession(label: "first-layout-\(key)")
        defer {
            session.destroy()
            if let previous { app.installInitial(previous) }
            else {
                app.installInitial(ExactGeneration(plan: plan, assets: app.resolver, token: 2306))
                XCTAssertTrue(app.fallBackFromInitial(reason: "first layout test finished"))
            }
        }
        let view = ExactView(session: session), host = UIViewController()
        host.additionalSafeAreaInsets = UIEdgeInsets(top: 24, left: 12, bottom: 16, right: 18)
        let window = UIWindow(windowScene: scene)
        window.frame = scene.screen.bounds
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        host.view.addSubview(view)
        var root: UInt32?, sizes: [CGSize] = [], safeArea: CGSize?
        session.onApplyForTests = { batch in
            root = root ?? batch.ops.first(where: { $0.op == .roots })?.ids.first
            if root != nil, safeArea == nil { safeArea = view.bounds.inset(by: view.safeAreaInsets).size }
            for rect in batch.ops where rect.op == .frame && rect.id == root {
                let size = CGSize(width: rect.w, height: rect.h)
                if sizes.last != size { sizes.append(size) }
            }
        }
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        XCTAssertTrue(session.booted, session.bootError ?? "the view boots at its first layout")
        let navigation = session.presenter.navigationHost
        waitFor("the navigation owner to install") { navigation.primaryOwner != nil }
        view.layoutIfNeeded()
        XCTAssertNotEqual(safeArea, view.bounds.size, "the safe area is inset as the first batch is applied")
        XCTAssertEqual(sizes, [view.bounds.size], "a native container's root is laid out once, at the whole view")
    }

    func testTheViewBootsItsLaunchPlanAtTheCurrentFold() throws {
        let session = ExactApp.shared.makeSession(label: "file-plan-fold")
        defer {
            session.onApplyForTests = nil
            session.destroy()
        }
        session.launchPlan = try fixturePlan("COVER_SCROLL")
        XCTAssertTrue(session.launchCoversViewport)
        session.launchPlan = try fixturePlan("LAUNCH_FOLD")
        XCTAssertFalse(session.launchCoversViewport)

        let view = ExactView(session: session)
        let size = CGSize(width: 390, height: 844)
        view.frame = CGRect(origin: .zero, size: size)
        let rects = try Segments.even(viewport: size, cols: 2, rows: 1, gap: 10)
        XCTAssertNil(view.prefer(ViewportFold(posture: "folded", cols: 2, rows: 1, rects: rects)))
        var firstTree: Set<String>?
        session.onApplyForTests = { batch in
            guard firstTree == nil, batch.ops.contains(where: { $0.op == .roots }) else { return }
            firstTree = Set(batch.ops.filter { $0.op == .create }.compactMap { $0.props["testId"] })
        }

        view.fit()
        XCTAssertTrue(session.booted, session.bootError ?? "the view boots at its first layout")
        XCTAssertNil(session.launchPlan)
        XCTAssertEqual(firstTree, ["left-pane", "right-pane"])
    }

    func testALaunchPlanGivenAfterARefusedOneIsBooted() throws {
        let session = ExactApp.shared.makeSession(label: "file-plan-again")
        defer { session.destroy() }
        let view = ExactView(session: session)
        view.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        session.launchPlan = Data("no plan".utf8)
        view.fit()
        XCTAssertNotNil(session.bootError)
        XCTAssertNil(session.launchPlan, "a refused plan is not kept to boot again")
        view.fit()
        XCTAssertFalse(session.booted, "nor replaced by the baked one")
        session.launchPlan = try fixturePlan("LAUNCH_FOLD")
        view.fit()
        XCTAssertTrue(session.booted, session.bootError ?? "the view boots the plan it was given since")
        XCTAssertTrue(session.presenter.views.values.contains { $0.props["testId"] == "left-pane" })
    }

    /// A scene that reconnects gets a new view for its running session, whose runner holds what the view before it
    /// told: here a book fold and insets, where the new view reads a flat window with none.
    func testAViewMadeForARunningSessionTellsWhatItReads() throws {
        let plan = try fixturePlan("LAUNCH_FOLD")
        let session = ExactApp.shared.makeSession(label: "fold-reconnect")
        defer { session.destroy() }
        let size = CGSize(width: 390, height: 844)
        let folded = ExactView(session: session)
        folded.frame = CGRect(origin: .zero, size: size)
        let rects = try Segments.even(viewport: size, cols: 2, rows: 1, gap: 10)
        XCTAssertNil(folded.prefer(ViewportFold(posture: "folded", cols: 2, rows: 1, rects: rects)))
        folded.fit(boot: false)
        XCTAssertNil(session.boot(plan: plan, size: size).error)
        func panes() -> Set<String> { Set(session.presenter.views.values.compactMap { $0.props["testId"] }) }
        XCTAssertEqual(panes(), ["left-pane", "right-pane"])
        // The fixture pads its column by the top inset.
        func top() -> CGFloat? { session.presenter.views.values.first { $0.props["testId"] == "left-pane" }?.frame.minY }
        session.insets(top: 24, right: 0, bottom: 16, left: 0)
        XCTAssertEqual(top(), 24)

        let flat = ExactView(session: session)
        flat.frame = CGRect(origin: .zero, size: size)
        flat.fit()
        XCTAssertEqual(session.presenter.fold, .flat)
        XCTAssertEqual(panes(), ["left-pane"], "the session lays out for the flat view")
        XCTAssertEqual(top(), 0, "and with its insets")
    }
}
#endif
