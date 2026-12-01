#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// Lifetime invariants for iOS sessions and navigation hosts:
/// 1. Destroying a session breaks its cached agent reference cycle so the session and presenter deallocate.
/// 2. Queued navigation blocks, transition completions and UIKit delegate callbacks bail out cleanly if
///    `NavigationHost` or `ModalHost` outlives its `Presenter` (for example via Objective-C autorelease).
final class NavigationSessionLifetimeIOSTests: XCTestCase {
    private func loadPlan(_ envKey: String = "EXACT_FIXTURE_PLAN") throws -> Data {
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment[envKey],
                                 "build.mjs --test --ios compiles the fixtures' plans")
        return try Data(contentsOf: URL(fileURLWithPath: path))
    }

    func testCompleteTransitionQueuedBlockAndDelegatesAfterPresenterDealloc() {
        let root = UIViewController()
        let nav = UINavigationController(rootViewController: root)
        let proxy = NavigationDelegateProxy()
        let recognizer = UIScreenEdgePanGestureRecognizer()
        weak var weakPresenter: Presenter?
        var retainedNavHost: NavigationHost?
        var retainedModalHost: ModalHost?

        autoreleasepool {
            let presenter = Presenter()
            weakPresenter = presenter
            let host = presenter.navigationHost
            let modals = presenter.modalHost
            retainedNavHost = host
            retainedModalHost = modals
            proxy.host = host
            host.primaryNavigation = nav
            host.transitionEnded(nav, swipe: nil, cancelled: false)
        }

        XCTAssertNil(weakPresenter, "Presenter must already be deallocated before queued work runs")
        XCTAssertNotNil(retainedNavHost)
        XCTAssertNotNil(retainedModalHost)
        XCTAssertNil(proxy.host, "delegate proxy drops host once its presenter is gone")
        XCTAssertFalse(retainedNavHost!.gestureRecognizerShouldBegin(recognizer))
        retainedNavHost!.navigationController(nav, willShow: root, animated: false)
        retainedNavHost!.navigationController(nav, didShow: root, animated: false)
        proxy.navigationController(nav, willShow: root, animated: false)
        proxy.navigationController(nav, didShow: root, animated: false)
        retainedModalHost!.presentationControllerDidDismiss(UIPresentationController(presentedViewController: root, presenting: nil))

        waitForMainQueue("completeTransition queued block runs safely after Presenter deallocated")

        weak var weakNavHost = retainedNavHost
        weak var weakModalHost = retainedModalHost
        retainedNavHost = nil
        retainedModalHost = nil
        XCTAssertNil(weakNavHost)
        XCTAssertNil(weakModalHost)
    }

    func testDestroyedSessionWithAgentInstanceDeallocates() throws {
        let plan = try loadPlan()
        weak var weakSession: ExactSession?
        weak var weakPresenter: Presenter?

        autoreleasepool {
            let session = ExactApp.shared.makeSession(label: "agent-cycle-\(UUID().uuidString)")
            weakSession = session
            weakPresenter = session.presenter
            XCTAssertNil(session.boot(plan: plan, size: CGSize(width: 402, height: 874)).error)
            _ = session.agentInstance
            session.destroy()
        }

        waitFor("destroyed session with cached agent deallocates", facts: {
            "session=\(weakSession != nil) presenter=\(weakPresenter != nil)"
        }) {
            weakSession == nil && weakPresenter == nil
        }
    }

    func testHostedDestroyedSessionDeallocatesAfterAnimatedPush() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "UIKit animates pushes in a hosted window scene")
        }
        let animationsWereEnabled = UIView.areAnimationsEnabled
        UIView.setAnimationsEnabled(true)
        defer { UIView.setAnimationsEnabled(animationsWereEnabled) }

        let plan = try loadPlan()
        weak var weakView: ExactView?
        weak var weakSession: ExactSession?
        weak var weakPresenter: Presenter?
        weak var weakNavHost: NavigationHost?
        weak var weakNav: UINavigationController?

        try autoreleasepool {
            let session = ExactApp.shared.makeSession(label: "hosted-push-dealloc-\(UUID().uuidString)")
            let view = ExactView(session: session)
            let host = UIViewController()
            let window = UIWindow(windowScene: scene)
            window.frame = scene.coordinateSpace.bounds
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.view.addSubview(view)
            XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
            view.frame = host.view.bounds
            view.layoutIfNeeded()
            waitFor("primary navigation installs and scene activates") {
                guard let nav = session.presenter.navigationHost.primaryNavigation else { return false }
                return nav.topViewController?.viewIfLoaded?.window != nil
                    && nav.transitionCoordinator == nil
                    && !session.presenter.navigationHost.inTransition
                    && window.windowScene?.activationState == .foregroundActive
            }
            waitForMainQueue("initial root presentation completes")
            CATransaction.flush()

            weakView = view
            weakSession = session
            weakPresenter = session.presenter
            weakNavHost = session.presenter.navigationHost
            let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
            weakNav = nav
            _ = session.agentInstance

            let button = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "open-plain" })
            session.presenter.press(button.id)
            waitFor("open-plain starts an animated push", facts: {
                "count=\(nav.viewControllers.count) liftHeld=\(session.presenter.navigationHost.liftHeld) inTransition=\(nav.transitionCoordinator != nil)"
            }) {
                nav.viewControllers.count == 2 && nav.transitionCoordinator != nil
            }

            session.destroy()
            XCTAssertNil(nav.interactivePopGestureRecognizer?.delegate, "retireStack clears pop gesture delegate")
            window.isHidden = true
            window.windowScene = nil
            window.rootViewController = nil
        }

        waitFor("destroyed hosted session and presenter deallocate", facts: {
            "view=\(weakView != nil) session=\(weakSession != nil) presenter=\(weakPresenter != nil) navHost=\(weakNavHost != nil) inTransition=\(weakNav?.transitionCoordinator != nil)"
        }) {
            weakView == nil && weakSession == nil && weakPresenter == nil && weakNavHost == nil
        }
        waitForMainQueue("post-dealloc queued navigation work drains")
    }

    func testHostedDestroyedSessionMidAnimatedPushWithRetainedNavigationHostDoesNotCrash() throws {
        guard let scene = hostedWindowScene() else {
            throw missing("scene", "UIKit animates pushes in a hosted window scene")
        }
        let animationsWereEnabled = UIView.areAnimationsEnabled
        UIView.setAnimationsEnabled(true)
        defer { UIView.setAnimationsEnabled(animationsWereEnabled) }

        let plan = try loadPlan()
        weak var weakSession: ExactSession?
        weak var weakPresenter: Presenter?
        weak var weakNav: UINavigationController?
        var retainedNavHost: NavigationHost?

        try autoreleasepool {
            let session = ExactApp.shared.makeSession(label: "hosted-push-uaf-\(UUID().uuidString)")
            let view = ExactView(session: session)
            let host = UIViewController()
            let window = UIWindow(windowScene: scene)
            window.frame = scene.coordinateSpace.bounds
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.view.addSubview(view)
            XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
            view.frame = host.view.bounds
            view.layoutIfNeeded()
            waitFor("primary navigation installs and scene activates") {
                guard let nav = session.presenter.navigationHost.primaryNavigation else { return false }
                return nav.topViewController?.viewIfLoaded?.window != nil
                    && nav.transitionCoordinator == nil
                    && !session.presenter.navigationHost.inTransition
                    && window.windowScene?.activationState == .foregroundActive
            }
            waitForMainQueue("initial root presentation completes")
            CATransaction.flush()

            weakSession = session
            weakPresenter = session.presenter
            retainedNavHost = session.presenter.navigationHost
            let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
            weakNav = nav

            let button = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "open-plain" })
            session.presenter.press(button.id)
            waitFor("open-plain starts an animated push", facts: {
                "count=\(nav.viewControllers.count) liftHeld=\(session.presenter.navigationHost.liftHeld) inTransition=\(nav.transitionCoordinator != nil)"
            }) {
                nav.viewControllers.count == 2 && nav.transitionCoordinator != nil
            }

            session.destroy()
            window.isHidden = true
            window.windowScene = nil
            window.rootViewController = nil
        }

        waitFor("session and presenter deallocate while NavigationHost is still retained", facts: {
            "session=\(weakSession != nil) presenter=\(weakPresenter != nil) nav=\(weakNav != nil) inTransition=\(weakNav?.transitionCoordinator != nil)"
        }) {
            weakSession == nil && weakPresenter == nil
        }
        waitFor("animated push transition settles after Presenter deallocated") {
            weakNav?.transitionCoordinator == nil
        }
        waitForMainQueue("queued transition work drains safely after Presenter deallocated")

        weak var weakNavHost = retainedNavHost
        retainedNavHost = nil
        XCTAssertNil(weakNavHost)
    }
}
#endif
