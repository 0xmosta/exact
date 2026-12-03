#if os(macOS) || os(iOS)
import ExactCore
import UserNotifications
import XCTest
#if os(macOS)
import AppKit
#else
import UIKit
#endif
@testable import ExactKit
@testable import ExactNotifications

/// Regression tests for #3016: every committed replacement activates
/// `data_ready`, including in-place replacements whose views stay clean,
/// pre-first-pixel in-place replacements, replacements committed during
/// launch activation (`evaluateFromDraw`, `declareCategories`), windowless
/// replacements, and `batch.busy` collisions.
final class ReplacementActivationTests: XCTestCase {
    private let app = ExactApp.shared
    private var sessions: [ExactSession] = []
    private var suite = ""
    private var restorePresenter: (() -> Void)?
    #if os(macOS)
    private var windows: [NSWindow] = []
    #else
    private var windows: [UIWindow] = []
    #endif

    override func setUp() {
        super.setUp()
        let presenter = NotificationPresenter.shared
        let categories = presenter.categories, current = presenter.currentCategories, priorRegistered = presenter.registeredCategories
        let priorApp = presenter.app
        restorePresenter = {
            presenter.categories = categories
            presenter.currentCategories = current
            presenter.registeredCategories = priorRegistered
            presenter.app = priorApp
        }
        presenter.app = app
        presenter.currentCategories = [:]
        presenter.registeredCategories = [:]
        var registered: Set<UNNotificationCategory> = []
        presenter.categories = (read: { $0(registered) }, write: { registered = $0 })
        suite = "exact.tests.replacement-activation.\(UUID().uuidString)"
        DeclaredCategories.defaults = UserDefaults(suiteName: suite)!
    }

    override func tearDown() {
        for session in sessions { session.destroy() }
        sessions = []
        #if os(macOS)
        for window in windows { window.close() }
        #else
        for window in windows { window.isHidden = true }
        #endif
        windows = []
        restorePresenter?()
        DeclaredCategories.defaults.removePersistentDomain(forName: suite)
        DeclaredCategories.defaults = .standard
        super.tearDown()
    }

    private let size = CGSize(width: 320, height: 240)

    private func mount(_ session: ExactSession) {
        #if os(macOS)
        _ = NSApplication.shared
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = ExactView(session: session)
        window.orderFrontRegardless()
        window.displayIfNeeded()
        windows.append(window)
        #else
        let window = UIWindow(frame: CGRect(origin: .zero, size: size))
        let view = ExactView(session: session)
        view.frame = window.bounds
        window.addSubview(view)
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        windows.append(window)
        #endif
    }

    private func makeMountedSession(label: String, plan: Data, evaluatesFromDraw: Bool = true) -> ExactSession {
        let session = app.makeSession(label: "\(label)-\(UUID().uuidString)")
        sessions.append(session)
        XCTAssertNil(session.boot(plan: plan, size: size).error)
        session.runtime.evaluatesFromDraw = evaluatesFromDraw
        mount(session)
        return session
    }

    private func waitBriefly(until condition: () -> Bool, seconds: TimeInterval = 1.5) -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while !condition(), Date() < deadline {
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
        }
        return condition()
    }

    func testSettledInPlaceReplacementWithSameStructureActivatesData() throws {
        let plan = try fixturePlan("REPLACEMENT_HOLD")
        let session = makeMountedSession(label: "settled-same-replace", plan: plan)
        XCTAssertTrue(waitBriefly { session.dataActivated }, "gen 1 activated")
        let gen1 = session.generation
        let viewsBefore = Set(session.presenter.views.values.map(ObjectIdentifier.init))
        XCTAssertFalse(viewsBefore.isEmpty)

        XCTAssertEqual(app.applyGeneration(ExactGeneration(plan: plan, assets: app.resolver)) { true }, .applied)
        XCTAssertNotEqual(session.generation, gen1)
        #if os(macOS)
        XCTAssertEqual(Set(session.presenter.views.values.map(ObjectIdentifier.init)), viewsBefore,
                       "macOS same-structure replacement keeps existing NodeViews in place")
        #endif
        for node in session.presenter.views.values {
            XCTAssertEqual(node.firstDraw?.generation, session.generation, "live views hold the new generation's draw receipt")
        }
        XCTAssertTrue(waitBriefly { session.dataActivated },
                      "gen 2 activated (gen=\(session.generation) act=\(String(describing: session.activatedGeneration)) prep=\(String(describing: session.preparedGeneration)) data=\(String(describing: session.dataGeneration)) preparing=\(session.dataPreparing))")
    }

    func testPreFirstPixelReplacementRefreshesDrawReceiptsAndWaitsForFirstPixel() throws {
        let plan = try fixturePlan("REPLACEMENT_HOLD")
        let session = app.makeSession(label: "pre-pixel-replace-\(UUID().uuidString)")
        sessions.append(session)
        XCTAssertNil(session.boot(plan: plan, size: size).error)
        XCTAssertNil(session.firstDrawMs)
        let viewsBefore = Set(session.presenter.views.values.map(ObjectIdentifier.init))
        XCTAssertFalse(viewsBefore.isEmpty)

        let candidate = try XCTUnwrap(session.prepare(plan, resolver: app.resolver, size: size))
        let batch = try XCTUnwrap(session.commit(candidate))
        #if os(macOS)
        XCTAssertTrue(batch.replacesTree)
        #endif
        session.presentCommitted(batch, label: "pre-pixel replacement")
        XCTAssertNil(session.firstDrawMs, "pre-first-pixel replacement still waits for first pixel")
        XCTAssertFalse(session.dataActivated)
        #if os(macOS)
        XCTAssertEqual(Set(session.presenter.views.values.map(ObjectIdentifier.init)), viewsBefore)
        #endif

        let node = try XCTUnwrap(session.presenter.views.values.first)
        XCTAssertEqual(node.firstDraw?.generation, session.generation)
        node.firstDraw?.drawn()
        XCTAssertTrue(waitBriefly { session.dataActivated }, "view's first draw activates the replacement")
    }

    func testReplacementDuringEvaluateFromDrawActivatesData() throws {
        let held = DispatchSemaphore(value: 0)
        var released = false
        defer { if !released { held.signal() } }
        let plan = try fixturePlan("REPLACEMENT_HOLD")
        let session = app.makeSession(label: "eval-replace-\(UUID().uuidString)")
        sessions.append(session)
        XCTAssertNil(session.boot(plan: plan, size: size).error)
        session.runtime.evaluatesFromDraw = true
        let staleLease = session.runtime.completionLease

        // Hold Owner before triggering gen 1's first draw, then mount after releasing.
        Owner.shared.post { _ = held.wait(timeout: .now() + 10) }
        session.drawReceipt().drawn()
        XCTAssertEqual(session.preparedGeneration, session.generation)
        XCTAssertTrue(session.dataPreparing)
        let gen1 = session.generation
        held.signal()
        released = true
        // Wait for Owner to finish gen 1's prepareData, leaving gen 1's afterFirstDraw queued on main.
        Owner.shared.sync {}
        mount(session)
        XCTAssertEqual(app.applyGeneration(ExactGeneration(plan: plan, assets: app.resolver)) { true }, .applied)
        XCTAssertNotEqual(session.generation, gen1)
        XCTAssertFalse(session.runtime.accepts(staleLease), "stale lease is rejected after replacement")
        session.runtime.prepareData(lease: staleLease)
        XCTAssertTrue(waitBriefly { session.dataActivated },
                      "gen 2 activated after eval-time replace (gen=\(session.generation) act=\(String(describing: session.activatedGeneration)) prep=\(String(describing: session.preparedGeneration)) data=\(String(describing: session.dataGeneration)) preparing=\(session.dataPreparing))")
        XCTAssertFalse(session.dataPreparing)
    }

    func testReplacementDuringDeclareCategoriesClearsPreparingAndActivatesData() throws {
        var heldRead: ((Set<UNNotificationCategory>) -> Void)?
        NotificationPresenter.shared.categories = (
            read: { done in heldRead = done },
            write: { _ in }
        )
        let session = makeMountedSession(label: "cat-replace", plan: try fixturePlan("NOTIFICATION_ACTIONS"), evaluatesFromDraw: true)
        XCTAssertTrue(waitBriefly { heldRead != nil },
                      "gen 1 waiting on declareCategories (act=\(String(describing: session.activatedGeneration)) data=\(String(describing: session.dataGeneration)))")
        session.loadCanvases()
        let gen1 = session.generation
        XCTAssertEqual(app.applyGeneration(ExactGeneration(plan: try fixturePlan("NOTIFICATION_NO_ACTIONS"), assets: app.resolver)) { true }, .applied)
        XCTAssertNotEqual(session.generation, gen1)
        // Release gen 1's declareCategories callback after gen 2 committed.
        let finish = heldRead
        heldRead = nil
        finish?([])
        XCTAssertTrue(waitBriefly { session.dataActivated },
                      "gen 2 activated after declareCategories replace (gen=\(session.generation) act=\(String(describing: session.activatedGeneration)) data=\(String(describing: session.dataGeneration)) preparing=\(session.dataPreparing))")
        XCTAssertFalse(session.dataPreparing, "dataPreparing must not leak true after gen 1's declareCategories returns")
        XCTAssertFalse(session.canvasesHeld, "canvasesHeld must not leak true")
    }

    func testActivateDataRetriesWhenOwnerIsServingMain() throws {
        let session = app.makeSession(label: "busy-activate-\(UUID().uuidString)")
        sessions.append(session)
        XCTAssertNil(session.boot(plan: try fixturePlan("REPLACEMENT_HOLD"), size: size).error)
        let gen = session.generation
        // Call activateData from inside Owner.shared.callMain so runtime.dataReady() returns Runtime.busy.
        var markedWhileBusy = false
        Owner.shared.sync {
            Owner.shared.callMain {
                session.activateData(gen, token: 0)
                markedWhileBusy = session.dataGeneration == gen
            }
        }
        XCTAssertFalse(markedWhileBusy, "busy dataReady() must not mark dataGeneration as activated")
        XCTAssertTrue(waitBriefly { session.dataActivated }, "retried activateData after busy")
    }

    #if os(macOS)
    func testPresentWithoutWindowReplacementActivatesData() throws {
        _ = NSApplication.shared
        let plan = try fixturePlan("REPLACEMENT_HOLD")
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        windows.append(window)
        let session = app.makeSession(label: "no-window-replace-\(UUID().uuidString)")
        sessions.append(session)
        XCTAssertNil(session.boot(plan: plan, size: size).error)
        session.presentWithoutWindow(window)
        XCTAssertTrue(waitBriefly { session.dataActivated }, "windowless gen 1 activated")
        let gen1 = session.generation

        let candidate = try XCTUnwrap(session.prepare(plan, resolver: app.resolver, size: size))
        let batch = try XCTUnwrap(session.commit(candidate))
        session.presentCommitted(batch, label: "windowless replacement")
        XCTAssertNotEqual(session.generation, gen1)
        XCTAssertNil(session.view)
        XCTAssertTrue(waitBriefly { session.dataActivated }, "windowless gen 2 activated without a drawn window")
    }
    #endif
}
#endif
