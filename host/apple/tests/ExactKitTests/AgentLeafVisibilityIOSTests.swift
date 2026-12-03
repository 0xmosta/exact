#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// The agent's `layout <node>` for a flat leaf (LLP 1068 §6.1) answers `visible` from the leaf,
/// the flat boxes it is drawn in and the views above them, as it does for a view.
///   bun host/apple/build.mjs --test --ios --only AgentLeafVisibilityIOSTests
final class AgentLeafVisibilityIOSTests: XCTestCase {
    private var window: UIWindow!
    private var session: ExactSession!
    override func tearDown() { MainActor.assumeIsolated { session?.destroy(); session = nil; window = nil } }

    @MainActor @discardableResult private func boot() throws -> Presenter {
        session = ExactApp.shared.makeSession(label: "leaf-visibility")
        window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        session.presenter.viewport.frame = window.bounds
        window.addSubview(session.presenter.viewport)
        window.makeKeyAndVisible()
        XCTAssertNil(session.boot(plan: try fixturePlan("LEAF_VISIBILITY"), size: CGSize(width: 400, height: 400)).error)
        return session.presenter
    }
    @MainActor private func view(_ testId: String) throws -> NodeView {
        try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == testId }, testId)
    }
    @MainActor private func leaf(in parent: UInt32) throws -> UInt32 {
        let leaves = session.presenter.flats.leaves
        return try XCTUnwrap(leaves.values.first { $0.parent == parent }?.id, "#\(parent) holds a flat leaf: \(leaves.keys.sorted())")
    }
    @MainActor private func visible(_ id: UInt32, flat: Bool = true) throws -> [String: Any] {
        let node = try XCTUnwrap(Agent(session: session).layout(["id": Int(id)])["node"] as? [String: Any])
        XCTAssertEqual((node["native"] as? [String: Any])?["flatLeaf"] as? Bool, flat ? true : nil, "\(node)")
        return try XCTUnwrap(node["visible"] as? [String: Any], "\(node)")
    }

    @MainActor func testALeafIsHiddenUnderAHiddenAncestor() throws {
        let p = try boot()
        let shown = try visible(leaf(in: view("shown").id))
        XCTAssertEqual(shown["hidden"] as? Bool, false, "\(shown)")
        XCTAssertNil(shown["hiddenBy"], "\(shown)")
        XCTAssertEqual(shown["inert"] as? Bool, false, "\(shown)")
        XCTAssertEqual(shown["inViewport"] as? Bool, true, "\(shown)")
        XCTAssertEqual(shown["clipped"] as? Bool, false, "\(shown)")
        let clear = try visible(leaf(in: view("inside").id))
        XCTAssertEqual(clear["hidden"] as? Bool, true, "\(clear)")
        XCTAssertEqual(clear["hiddenBy"] as? String, "#\(try view("clear").id)", "the box above the one it is drawn in: \(clear)")
        let gone = try visible(leaf(in: view("gone").id))
        XCTAssertEqual(gone["hidden"] as? Bool, true, "\(gone)")
        XCTAssertEqual(gone["hiddenBy"] as? String, "#\(try view("gone").id)", "\(gone)")
        // A flat box at `opacity: 0`, as motion leaves one, hides the leaf drawn in it.
        let box = try leaf(in: view("strip").id), inner = try leaf(in: box)
        XCTAssertEqual(try visible(inner)["hidden"] as? Bool, false)
        p.flats.opacity(box, 0)
        let faded = try visible(inner)
        XCTAssertEqual(faded["hidden"] as? Bool, true, "\(faded)")
        XCTAssertEqual(faded["hiddenBy"] as? String, "#\(box)", "\(faded)")
        XCTAssertEqual(try visible(box)["hiddenBy"] as? String, "#\(box)")
    }

    /// A clipped blur draws its children in its effect's content view. The effect view takes no
    /// touches and the blur hands them to its children, so neither a view nor a leaf in it is inert.
    @MainActor func testAClippedBlursChildrenAreNotInertAndHideWithItsContentView() throws {
        try boot()
        let blurred = try view("blurred"), content = blurred.container, beside = try view("beside"), leaf = try leaf(in: blurred.id)
        XCTAssertFalse(content === blurred)
        window.layoutIfNeeded()
        XCTAssertTrue(window.hitTest(beside.convert(CGPoint(x: 10, y: 10), to: window), with: nil) === beside, "a touch reaches the view")
        let besides = try visible(beside.id, flat: false)
        XCTAssertEqual(besides["inert"] as? Bool, false, "\(besides)")
        let inBlur = try visible(leaf)
        XCTAssertEqual(inBlur["inert"] as? Bool, false, "\(inBlur)")
        XCTAssertEqual(inBlur["hidden"] as? Bool, false, "\(inBlur)")
        content.isHidden = true
        XCTAssertEqual(try visible(leaf)["hidden"] as? Bool, true, "hidden with the view its layer is in")
    }
}
#endif
