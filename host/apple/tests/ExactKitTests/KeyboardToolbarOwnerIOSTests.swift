#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// LLP 1123 D7 under the owner layout, over `host/apple/tests/fixtures/keyboard-toolbar.contract`: under
/// `overlays-content` the keyboard toolbar rides the keys, and the transcript ending on it, which D14's writer holds,
/// takes the kernel's term for the lift as its bottom inset, so its content ends on the raised toolbar. A transcript
/// that follows its end and rests there keeps its content on the toolbar in every frame the keys' animation shows.
final class KeyboardToolbarOwnerIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?

    override func tearDown() {
        session?.destroy()
        window?.isHidden = true
        (window, session) = (nil, nil)
        super.tearDown()
    }

    func testUnderTheOwnerLayoutATranscriptOnAKeyboardToolbarTakesItsLift() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the system keyboard needs the hosted app's window scene") }
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_KEYBOARD_TOOLBAR_PLAN"], "build.mjs --test --ios compiles the fixture")
        let session = ExactApp.shared.makeSession(label: "keyboard-toolbar-owner", ownerLayout: true)
        self.session = session
        let view = ExactView(session: session), host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        window.rootViewController = host
        window.makeKeyAndVisible()
        self.window = window
        view.frame = host.view.bounds
        host.view.addSubview(view)
        XCTAssertNil(session.boot(plan: try Data(contentsOf: URL(fileURLWithPath: path)), size: view.bounds.size).error)
        view.layoutIfNeeded()
        let p = session.presenter
        func named(_ id: String) -> NodeView? { p.views.values.first { $0.props["testId"] == id && $0.window != nil } }
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: nil) }
        waitFor("the route shows its transcript and composer") { named("transcript")?.scrollView?.window != nil && named("message")?.field != nil }
        let bar = try XCTUnwrap(named("composer")), field = try XCTUnwrap(named("message")?.field)
        let transcript = try XCTUnwrap(named("transcript")?.scrollView)
        let facts = { "lift \(bar.keyboardLift) inset \(transcript.adjustedContentInset) transcript \(screen(transcript)) composer \(screen(bar)) keys \(String(describing: p.keyboardTop))" }
        // At rest at its end, which it follows
        let end = { transcript.contentSize.height + transcript.adjustedContentInset.bottom - transcript.bounds.height }
        transcript.contentOffset.y = end()
        // Where the content ends and where the composer's top lies in each presented frame, in the window
        let frames = PresentedFrames {
            let composer = bar.layer.presentation()?.affineTransform().ty ?? bar.transform.ty
            let top = screen(bar).minY - bar.transform.ty + composer
            let content = screen(transcript).minY + transcript.contentSize.height - (transcript.layer.presentation()?.bounds.origin.y ?? transcript.contentOffset.y)
            return (composer, top - content)
        }
        let settled = { bar.layer.presentation()?.affineTransform().ty == bar.transform.ty && transcript.layer.presentation()?.bounds.origin.y == transcript.contentOffset.y }
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        XCTAssertTrue(field.becomeFirstResponder())
        wait(for: [shown], timeout: 10)
        waitFor("the composer rides the keys and the transcript's content ends on it", facts: facts) {
            bar.keyboardLift > 0 && abs(screen(transcript).maxY - transcript.adjustedContentInset.bottom - screen(bar).minY) < 1 && settled()
        }
        frames.check("as the keys come")
        let hidden = expectation(forNotification: UIResponder.keyboardDidHideNotification, object: nil)
        XCTAssertTrue(field.resignFirstResponder())
        wait(for: [hidden], timeout: 10)
        waitFor("the composer and the transcript's inset come back", facts: facts) {
            bar.keyboardLift == 0 && abs(screen(transcript).maxY - transcript.adjustedContentInset.bottom - screen(bar).minY) < 1 && settled()
        }
        frames.check("as the keys go")
        frames.stop()
    }
}

/// Samples, in each frame the display link shows, the composer's presented translation and the gap between its top and
/// the transcript's presented content end; `check` asserts the gap stays shut in every frame since the last check and
/// that the frames saw the composer move.
private final class PresentedFrames: NSObject {
    private var link: CADisplayLink?, seen: [(composer: CGFloat, gap: CGFloat)] = []
    private let sample: () -> (CGFloat, CGFloat)
    init(_ sample: @escaping () -> (CGFloat, CGFloat)) {
        self.sample = sample
        super.init()
        link = CADisplayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
    }
    @objc private func tick() { seen.append(sample()) }
    func check(_ when: String) {
        let moving = Set(seen.map { ($0.composer * 2).rounded() }).count
        XCTAssertGreaterThan(moving, 5, "the frames saw the composer move \(when)")
        for (i, frame) in seen.enumerated() where abs(frame.gap) > 0.5 {
            XCTFail("frame \(i) \(when): the content ends \(frame.gap) pt from the composer's top at its translation \(frame.composer)")
            break
        }
        seen = []
    }
    func stop() { link?.invalidate() }
}
#endif
