#if os(iOS)
import ObjectiveC.runtime
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation
import ExactGroupedLists

/// The keyboard guide's first constraint makes UIKit lay the window out at
/// once, inside the fit that adds it, and that layout fits the view again.
/// A re-entered fit queues one layout: marking the view dirty in place would
/// keep UIKit in the same pass without end, wherever the fit came from. Each
/// way a fit adds the guide settles.
final class KeyboardProbeIOSTests: XCTestCase {
    fileprivate static var passes = 0
    fileprivate static weak var counted: ExactView?

    private func until(_ what: String, _ seconds: Double = 5, _ done: () -> Bool) {
        let deadline = Date().addingTimeInterval(seconds)
        while !done(), Date() < deadline { RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.02)) }
        XCTAssertTrue(done(), what)
    }

    private func spin(_ seconds: Double) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    /// Whether a quiet 0.3 s, with no layout of the view, comes within
    /// `seconds`. The keyboard's own work may lay it out for a while; a
    /// re-entered fit that queued a layout for every pass never stops.
    private func settles(_ view: ExactView, within seconds: Double = 5) throws -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        repeat { if try passes(of: view, { spin(0.3) }) == 0 { return true } } while Date() < deadline
        return false
    }

    /// One turn of the main queue, then a layout: what a fit queued with
    /// `DispatchQueue.main.async` before this has run.
    private func turn(_ view: UIView) {
        let turned = expectation(description: "a turn of the main queue")
        DispatchQueue.main.async { turned.fulfill() }
        wait(for: [turned], timeout: 5)
        view.layoutIfNeeded()
    }

    /// How many times UIKit laid `view` out while `body` ran. Only `view`'s
    /// passes count: an earlier test's views, in windows UIKit releases a
    /// little after that test ends, are laid out as the keyboard moves too.
    private func passes(of view: ExactView, _ body: () throws -> Void) throws -> Int {
        let original = try XCTUnwrap(class_getInstanceMethod(ExactView.self, #selector(UIView.layoutSubviews)))
        let counted = try XCTUnwrap(class_getInstanceMethod(ExactView.self, #selector(UIView.countedExactLayout)))
        method_exchangeImplementations(original, counted)
        defer { method_exchangeImplementations(original, counted) }
        Self.counted = view
        Self.passes = 0
        try body()
        return Self.passes
    }

    /// A booted session's view in a scene window, with a prompt of the
    /// session's outside the view: it edits for the session whether or not
    /// the view is in the window, and focusing it adds no guide by itself.
    private func fixture(_ label: String) throws -> (ExactSession, ExactView, UIViewController, UITextField) {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let session = ExactApp.shared.makeSession(label: label)
        let view = ExactView(session: session)
        let host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.frame = window.screen.bounds
        window.rootViewController = host
        window.makeKeyAndVisible()
        view.frame = host.view.bounds
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        host.view.addSubview(view)
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_FIXTURE_PLAN"])
        XCTAssertNil(session.boot(plan: try Data(contentsOf: URL(fileURLWithPath: path)), size: view.bounds.size).error)
        view.fit()
        let prompt = UITextField(frame: CGRect(x: 20, y: 80, width: 180, height: 40))
        host.view.addSubview(prompt)
        session.presenter.keyboardPrompt = prompt
        addTeardownBlock { window.endEditing(true); window.isHidden = true; session.destroy() }
        return (session, view, host, prompt)
    }

    /// A fit called while an editor has the keys and the view has no guide yet.
    func testAFitThatAddsTheKeyboardGuideSettles() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "the keyboard guide is a scene window's") }
        let (session, view, _, prompt) = try fixture("keyboard-probe-fit")
        XCTAssertTrue(prompt.becomeFirstResponder())
        XCTAssertTrue(session.presenter.hasKeyboardEditor)
        XCTAssertFalse(view.hasKeyboardGuide, "nothing has added the guide before the fit")
        XCTAssertFalse(view.fitPending, "nothing is queued before the fit")
        let inFit = try passes(of: view) { view.fit() }
        XCTAssertTrue(view.hasKeyboardGuide)
        XCTAssertEqual(inFit, 0, "adding the keyboard guide on its leaf host does not lay out ExactView: \(inFit) passes")
        XCTAssertFalse(view.fitPending, "no re-entered fit is queued")
        turn(view)
        XCTAssertFalse(view.fitPending, "the next turn ran it")
        XCTAssertTrue(try settles(view), "the view settles")
    }

    /// A queued layout cannot take the place of the resize at batch completion.
    func testABatchFitsBeforeTheQueuedLayoutTurn() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "the keyboard guide is a scene window's") }
        let (session, view, _, prompt) = try fixture("keyboard-probe-batch-fit")
        let presenter = session.presenter
        presenter.whileResetting { view.fit() }
        XCTAssertTrue(view.fitPending, "a deferred fit queues a layout for the next main-queue turn")
        let oldWidth = presenter.viewport.frame.width
        view.autoresizingMask = []
        let command = presenter.onCommand
        defer { presenter.onCommand = command }
        presenter.onCommand = { name, _, _ in
            guard name == "test-fit" else { return }
            XCTAssertTrue(presenter.applying)
            view.bounds.size.width -= 40
            view.fit()
            XCTAssertEqual(presenter.viewport.frame.width, oldWidth)
        }

        presenter.apply(wireBatch([["op": "command", "name": "test-fit", "args": []]]))

        XCTAssertEqual(presenter.viewport.frame.width, oldWidth - 40, accuracy: 0.5)
        XCTAssertTrue(view.fitPending, "the separate layout still waits for the main queue")
    }

    /// The view moved into a window while its session's editor has the keys:
    /// `didMoveToWindow` fits, and that fit adds the guide.
    func testAViewMovedIntoAWindowWhileEditingSettles() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "the keyboard guide is a scene window's") }
        let (session, view, host, prompt) = try fixture("keyboard-probe-window")
        view.removeFromSuperview()
        XCTAssertTrue(prompt.becomeFirstResponder())
        XCTAssertTrue(session.presenter.hasKeyboardEditor)
        XCTAssertFalse(view.hasKeyboardGuide, "a view outside a window adds no guide")
        let moved = try passes(of: view) { host.view.addSubview(view) }
        XCTAssertTrue(view.hasKeyboardGuide)
        XCTAssertLessThanOrEqual(moved, 3, "the guide's layout inside the move ends")
        XCTAssertTrue(try settles(view), "the view settles")
    }

    /// A push whose route's search takes the keys as it arrives settles.
    /// The transition's end fits the view (`NavigationHost.completeTransition`),
    /// and that fit can be the one that adds the guide, as when the keyboard's
    /// notification comes after it: a re-entered fit that marked the view
    /// dirty in place would hang here.
    func testAPushEndingOnAnEditingRouteSettles() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "native search editing needs the hosted app responder lifecycle") }
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_PUSHED_TITLE_PLAN"], "build.mjs --test --ios compiles the pushed-title fixture")
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        ExactGroupedLists.install()
        let session = ExactApp.shared.makeSession(label: "keyboard-probe-push")
        let view = ExactView(session: session)
        let host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        addTeardownBlock { window.endEditing(true); window.isHidden = true; session.destroy() }
        XCTAssertNil(session.boot(plan: try Data(contentsOf: URL(fileURLWithPath: path)), size: CGSize(width: 402, height: 874)).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        let p = session.presenter
        let nav = try XCTUnwrap(p.navigationHost.tabController?.selectedViewController as? UINavigationController)
        let rests = { nav.viewControllers.count == 2 && nav.transitionCoordinator == nil && !p.navigationHost.transitioning }
        until("Home shown") { nav.topViewController?.viewIfLoaded?.window != nil }
        XCTAssertFalse(view.hasKeyboardGuide)
        let open = try XCTUnwrap(p.views.values.first { $0.props["testId"] == "home-open-seek" })
        p.press(open.id)
        until("the pushed route rests with its search editing") {
            rests() && nav.topViewController?.navigationItem.searchController?.searchBar.searchTextField.isFirstResponder == true
        }
        XCTAssertTrue(view.hasKeyboardGuide)
        XCTAssertTrue(try settles(view), "the view settles")
    }

    /// Re-entering `KeyboardSampleIOS.install(in:)` via a synchronous keyboard
    /// transition during probe insertion keeps one sampler per window, inserts
    /// each probe once, and keeps owner and session keyboard reports equal to
    /// their pre-install `.unreported` state until both probes belong to the
    /// window (#3329). Covers both `ExactView.installKeyboardProbe()` (whose
    /// `defer` installs the sampler) and a direct `KeyboardSampleIOS.install(in:)`
    /// call before `ExactView` has its own guide host.
    func testReenteringKeyboardSamplerInstallDuringProbeInsertionInstallsOnce() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the keyboard sampler lives in a scene window") }
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_FIXTURE_PLAN"])
        let plan = try Data(contentsOf: URL(fileURLWithPath: path))
        for (label, directSamplerFirst) in [("keyboard-sampler-reentry-probe", false), ("keyboard-sampler-reentry-direct", true)] {
            let session = ExactApp.shared.makeSession(label: label)
            let view = ExactView(session: session)
            let host = UIViewController()
            let window = ReenteringWindow(windowScene: scene)
            window.frame = window.screen.bounds
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer {
                window.onAddSubview = nil
                window.endEditing(true)
                window.isHidden = true
                window.windowScene = nil
                window.rootViewController = nil
                session.destroy()
            }
            view.frame = host.view.bounds
            view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            host.view.addSubview(view)
            XCTAssertNil(session.boot(plan: plan, size: view.bounds.size).error)
            view.fit()
            let prompt = UITextField(frame: CGRect(x: 20, y: 80, width: 180, height: 40))
            host.view.addSubview(prompt)
            session.presenter.keyboardPrompt = prompt

            XCTAssertNil(KeyboardSampleIOS.existing(in: window), "\(label): no sampler before install")
            XCTAssertFalse(view.hasKeyboardGuide, "\(label): no keyboard guide before install")
            let preInstallOwnerKeyboard = OwnerUpdateIOS.sample(controller: host, view: view, session: view).keyboard
            let preInstallSessionKeyboard = session.presenter.sessionUpdate(of: view).keyboard
            XCTAssertEqual(preInstallOwnerKeyboard, .unreported, "\(label): owner keyboard is unreported before install")
            XCTAssertEqual(preInstallSessionKeyboard, .unreported, "\(label): session keyboard is unreported before install")

            let initialSubviews = Set(window.subviews.map(ObjectIdentifier.init))
            var addedProbes: [UIView] = []
            var depth = 0, maxDepth = 0, transitionsDelivered = 0
            var existingOnFirstProbe: KeyboardSampleIOS?
            var existingOnSecondProbe: KeyboardSampleIOS?
            var reenteredSamplerOnFirstProbe: KeyboardSampleIOS?
            var sampleOnFirstProbe: KeyboardSampleIOS.Sample?
            var ownerKeyboardOnFirstProbe: OwnerUpdateIOS.KeyboardReport?
            var sessionKeyboardOnFirstProbe: OwnerUpdateWire.Keyboard?
            var ownerKeyboardAfterFirstReentry: OwnerUpdateIOS.KeyboardReport?
            var sessionKeyboardAfterFirstReentry: OwnerUpdateWire.Keyboard?
            var sampledOnFirstProbe = false
            // Explicit bound so a re-entering implementation fails assertions instead of overflowing the stack.
            let reentryLimit = 6

            window.onAddSubview = { subview in
                guard !initialSubviews.contains(ObjectIdentifier(subview)) else { return }
                addedProbes.append(subview)
                depth += 1
                maxDepth = max(maxDepth, depth)
                defer { depth -= 1 }
                if addedProbes.count == 1 {
                    existingOnFirstProbe = KeyboardSampleIOS.existing(in: window)
                    ownerKeyboardOnFirstProbe = OwnerUpdateIOS.sample(controller: host, view: view, session: view).keyboard
                    sessionKeyboardOnFirstProbe = session.presenter.sessionUpdate(of: view).keyboard
                    sampledOnFirstProbe = true
                } else if addedProbes.count == 2 {
                    existingOnSecondProbe = KeyboardSampleIOS.existing(in: window)
                }
                if transitionsDelivered < reentryLimit {
                    transitionsDelivered += 1
                    let bounds = window.screen.bounds
                    session.presenter.keyboardChanged(Notification(
                        name: UIResponder.keyboardWillChangeFrameNotification,
                        object: window.screen,
                        userInfo: [
                            UIResponder.keyboardFrameEndUserInfoKey: CGRect(x: 0, y: bounds.height - 300, width: bounds.width, height: 300),
                            UIResponder.keyboardAnimationDurationUserInfoKey: 0.0,
                            UIResponder.keyboardIsLocalUserInfoKey: true,
                        ]
                    ))
                    if addedProbes.count == 1 {
                        reenteredSamplerOnFirstProbe = KeyboardSampleIOS.install(in: window)
                        sampleOnFirstProbe = reenteredSamplerOnFirstProbe?.sample
                        ownerKeyboardAfterFirstReentry = OwnerUpdateIOS.sample(controller: host, view: view, session: view).keyboard
                        sessionKeyboardAfterFirstReentry = session.presenter.sessionUpdate(of: view).keyboard
                    }
                }
            }

            if directSamplerFirst {
                _ = KeyboardSampleIOS.install(in: window)
            } else {
                view.installKeyboardProbe()
            }

            let sampler = try XCTUnwrap(KeyboardSampleIOS.existing(in: window), "\(label): sampler recorded")
            XCTAssertTrue(sampledOnFirstProbe, "\(label): first probe insertion ran")
            XCTAssertNil(existingOnFirstProbe, "\(label): readers see no sampler until both probes are attached")
            XCTAssertTrue(reenteredSamplerOnFirstProbe === sampler, "\(label): early association preserves sampler identity on re-entry")
            XCTAssertNil(sampleOnFirstProbe, "\(label): between probe insertions, sample answers nil")
            XCTAssertEqual(ownerKeyboardOnFirstProbe, preInstallOwnerKeyboard, "\(label): mid-install owner report matches pre-install")
            XCTAssertEqual(sessionKeyboardOnFirstProbe, preInstallSessionKeyboard, "\(label): mid-install session report matches pre-install")
            XCTAssertEqual(ownerKeyboardAfterFirstReentry, preInstallOwnerKeyboard, "\(label): mid-install owner report stays unreported after re-entry")
            XCTAssertEqual(sessionKeyboardAfterFirstReentry, preInstallSessionKeyboard, "\(label): mid-install session report stays unreported after re-entry")
            XCTAssertTrue(existingOnSecondProbe === sampler, "\(label): once both probes are attached, readers see the sampler")
            XCTAssertEqual(OwnerUpdateIOS.sample(controller: host, view: view, session: view).keyboard, .dismissed, "\(label): post-install owner report transitions to dismissed")
            XCTAssertEqual(session.presenter.sessionUpdate(of: view).keyboard, .dismissed, "\(label): post-install session report transitions to dismissed")
            XCTAssertEqual(maxDepth, 1, "\(label): re-entering during probe insertion must not recurse into insertSubview")
            XCTAssertEqual(addedProbes.count, 2, "\(label): each of the two probes is inserted once")
            XCTAssertTrue(addedProbes.allSatisfy { sampler.isProbe($0) }, "\(label): only the sampler's probes are inserted")
            XCTAssertEqual(window.subviews.filter { !initialSubviews.contains(ObjectIdentifier($0)) }.count, 2, "\(label): two probe subviews in window")
            XCTAssertEqual(window.subviews.filter { sampler.isProbe($0) }.count, 2, "\(label): both probes belong to the one sampler")
            XCTAssertEqual(transitionsDelivered, 2, "\(label): both probe insertions delivered the transition without extra installs")
            XCTAssertTrue(view.hasKeyboardGuide, "\(label): view installed its keyboard guide")
            XCTAssertTrue(KeyboardSampleIOS.install(in: window) === sampler, "\(label): repeat install returns the same sampler")
            XCTAssertEqual(addedProbes.count, 2, "\(label): repeat install adds no probes")
        }
    }
}

/// Observes `UIWindow.didAddSubview(_:)` through public UIKit API so tests can
/// trigger synchronous keyboard notifications during probe insertion.
private final class ReenteringWindow: UIWindow {
    var onAddSubview: ((UIView) -> Void)?
    override func didAddSubview(_ subview: UIView) {
        super.didAddSubview(subview)
        onAddSubview?(subview)
    }
}

extension UIView {
    /// `KeyboardProbeIOSTests.passes`: exchanged with ExactView's `layoutSubviews`.
    @objc fileprivate func countedExactLayout() {
        if self === KeyboardProbeIOSTests.counted { KeyboardProbeIOSTests.passes += 1 }
        countedExactLayout()
    }
}
#endif
