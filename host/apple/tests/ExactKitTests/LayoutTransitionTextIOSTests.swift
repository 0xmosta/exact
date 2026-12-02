#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// `tests/fixtures/narrowing-text.contract`: a box of wrapped text that an
/// action narrows under a layout transition's spring (LLP 1063).
///   bun host/apple/build.mjs --test --ios --only LayoutTransitionTextIOSTests
final class LayoutTransitionTextIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?

    override func tearDown() {
        session?.destroy()
        session = nil
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    /// The transition resizes the box's surface alone (`Surface.swift`): the
    /// paragraph takes its new width at once and is painted for it in the
    /// press's batch. No animation of UIKit's is open, so it gets no box of
    /// old lines to fade from (`TextBoxLayer`).
    func testTextInABoxNarrowedUnderALayoutTransitionIsPaintedAtItsNewWidthInThePressBatch() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the paragraph is painted in a scene's window") }
        let session = ExactApp.shared.makeSession(label: "narrowing-text")
        self.session = session
        let view = ExactView(session: session), host = UIViewController()
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: try fixturePlan("NARROWING_TEXT"), size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        func node(_ testId: String) -> NodeView? { session.presenter.views.values.first { $0.props["testId"] == testId } }
        // A frame shows it: UIKit would animate its resize, were an animation open (`Presenter.showed`)
        waitFor("the paragraph is painted and shown") { node("words").map { $0.textRasterLayer?.presentation() != nil && $0.shown == .showed } == true }
        let box = try XCTUnwrap(node("box")), words = try XCTUnwrap(node("words"))
        let wide = try XCTUnwrap(words.textRasterKey).size
        XCTAssertEqual(wide.width, 300, accuracy: 0.5)

        session.presenter.onPress?(try XCTUnwrap(node("toggle")).id)
        XCTAssertEqual(box.bounds.width, 180, accuracy: 0.5, "the box is laid out at its new width")
        XCTAssertEqual(box.layoutResize.width, 120, accuracy: 0.5, "and its surface still shows the old one")
        let narrow = try XCTUnwrap(words.textRasterKey, "the paragraph is painted in the press's batch").size
        XCTAssertTrue(words.textRasterReady)
        XCTAssertEqual(narrow, words.paragraphBox().size, "for its new box")
        XCTAssertEqual(narrow.width, 180, accuracy: 0.5)
        XCTAssertGreaterThan(narrow.height, wide.height, "on more lines")
        XCTAssertNil(words.textBoxLayer, "with no box of old lines to fade from")
    }
}
#endif
