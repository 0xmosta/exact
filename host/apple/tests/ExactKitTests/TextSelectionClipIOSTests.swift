#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactTextSelection

/// Text selection under boxes that clip it with more than their bounds (LLP 1115.000 D11.6): a box's rounded
/// corners, its `clip-path`, or both, cut the shared selection surface and its highlight rectangles.
final class TextSelectionClipIOSTests: XCTestCase {
    private var window: UIWindow?
    private var session: ExactSession?
    override func tearDown() { session?.destroy(); session = nil; window?.isHidden = true; window = nil; super.tearDown() }

    /// A box that clips with its layer's radius over its top corners alone cuts the shared selection surface at
    /// those corners, not at the square ones below, and along Apple's curve where the layer draws it.
    func testARadiusOverSomeCornersCutsTheSelectionOnlyThere() throws {
        let rect = CGRect(x: 0, y: 0, width: 100, height: 100), top = [CGSize(width: 18, height: 18), CGSize(width: 18, height: 18), .zero, .zero]
        // Along the top edge, inside a circle of the radius but not yet inside Apple's curve, which leaves the side
        // further from the corner: about a seventh of a point from each
        let curve = CornerShape.continuous.outline(rect, top), circle = BorderPaint.roundedRect(rect, top)
        let probe = CGPoint(x: 15.8, y: 0.28)
        XCTAssertTrue(circle.contains(probe))
        XCTAssertFalse(curve.contains(probe))
        for continuous in [false, true] {
            var clipping: [String: Any] = ["overflow_x": "hidden", "overflow_y": "hidden", "border_radius_top_left": 18.0, "border_radius_top_right": 18.0]
            if continuous { clipping["corner_shape"] = ["apple", "apple", "apple", "apple"] }
            let p = mounted([
                box(1, style: ["user_select": "text"]),
                text(2, "First line"),
                box(3, style: clipping),
                text(4, "Clipped"),
                ["op": "children", "id": 3, "ids": [4]],
                ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
                frame(1, 0, h: 220, w: 300), frame(2, 10, x: 10, w: 280),
                frame(3, 60, h: 100, x: 10, w: 100), frame(4, 0, h: 100, x: 0, w: 100),
            ])
            let clip = try node(p, 3)
            clip.layer.displayIfNeeded()
            XCTAssertNil(clip.layer.mask)
            XCTAssertEqual(clip.layer.maskedCorners, [.layerMinXMinYCorner, .layerMaxXMinYCorner])
            XCTAssertEqual(clip.layer.cornerCurve, continuous ? .continuous : .circular)
            let input = p.selectionHost.install(try node(p, 2))
            let doc = try XCTUnwrap(input.document)
            XCTAssertTrue(input.selectAllDocument())
            let visible = try XCTUnwrap((doc.surface.layer.mask as? CAShapeLayer)?.path)
            let shown = [CGPoint(x: 1, y: 1), CGPoint(x: 99, y: 1), CGPoint(x: 99, y: 99), CGPoint(x: 1, y: 99), probe]
                .map { visible.contains(clip.convert($0, to: doc.surface)) }
            XCTAssertEqual(shown, [false, false, true, true, !continuous], "continuous: \(continuous)")
            // A `clip-path` over the box clips with the radius, not instead of it
            let square: [[Any]] = [["M", [0, 0]], ["L", [100, 0]], ["L", [100, 100]], ["L", [0, 100]], ["Z", []]]
            p.apply(wireBatch([["op": "style", "id": 3, "style": clipping.merging(["clip_path": ["commands": square]]) { $1 }]]))
            let clipped = try XCTUnwrap((doc.surface.layer.mask as? CAShapeLayer)?.path)
            XCTAssertFalse(clipped.contains(clip.convert(CGPoint(x: 1, y: 1), to: doc.surface)), "continuous: \(continuous)")
            p.apply(wireBatch([["op": "style", "id": 3, "style": clipping]]))
            guard continuous else { continue }
            // Circular corners again with the selection up: the batch settles it before the display pass
            clipping["corner_shape"] = nil
            p.apply(wireBatch([["op": "style", "id": 3, "style": clipping]]))
            let restyled = try XCTUnwrap((doc.surface.layer.mask as? CAShapeLayer)?.path)
            XCTAssertTrue(restyled.contains(clip.convert(probe, to: doc.surface)), "follows the circle")
        }
    }

    /// A nonrectangular `clip-path` masks the shared selection surface and clips highlight rectangles to its shape,
    /// and a new one with the paragraph's frame unchanged invalidates the document's geometry.
    func testANonrectangularClipPathCutsTheSelectionAndItsChangeIsGeometry() throws {
        let p = mounted([
            box(1, style: ["user_select": "text"]),
            text(2, "First line"),
            box(3, style: ["overflow_x": "hidden", "overflow_y": "hidden",
                           "clip_path": ["commands": [["M", [50, 30]], ["L", [70, 50]], ["L", [50, 70]], ["L", [30, 50]], ["Z", []]]]]),
            text(4, "Top"),
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
            frame(1, 0, h: 220, w: 300), frame(2, 10, x: 10, w: 280),
            frame(3, 60, h: 100, x: 10, w: 100), frame(4, 0, h: 24, x: 0, w: 100),
        ])
        let clipBox = try node(p, 3)
        let docInput = p.selectionHost.install(try node(p, 2))
        let doc = try XCTUnwrap(docInput.document)
        XCTAssertTrue(docInput.selectAllDocument())
        XCTAssertNotNil(doc.surface.layer.mask, "nonrectangular clip masks the shared selection surface")
        let topRects = doc.rects(doc.parts[1].range)
        XCTAssertTrue(topRects.allSatisfy { $0.rect.width == 0 }, "text outside the diamond at y=0..25 gets no highlight rects")
        XCTAssertFalse(doc.geometryChanged(), "baseline fingerprint matches")
        clipBox.applyStyle(["overflow_x": "hidden", "overflow_y": "hidden",
                            "clip_path": ["commands": [["M", [50, -50]], ["L", [150, 50]], ["L", [50, 150]], ["L", [-50, 50]], ["Z", []]]]])
        XCTAssertTrue(doc.geometryChanged(), "changing clip path with fixed paragraph frame invalidates geometry")
        let fullRects = doc.rects(doc.parts[1].range)
        XCTAssertTrue(fullRects.contains { $0.rect.width > 0 }, "a larger diamond admits highlight rects")
    }

    /// A box's `clip-path` and its rounded corners clip together: where the two have no area in common the paragraph
    /// shows no highlight, though their bounds overlap, whether the box clips its overflow itself or an outer shadow's
    /// clip box does.
    func testAClipPathAndCornersWithNothingInCommonShowNoHighlight() throws {
        // Two islands wholly in the top-left corner's cutout, whose bounds together reach inside its curve
        let islands: [[Any]] = [["M", [10.75, 0.75]], ["L", [11.25, 0.75]], ["L", [11.25, 1.25]], ["L", [10.75, 1.25]], ["Z", []],
                                ["M", [0.75, 10.75]], ["L", [1.25, 10.75]], ["L", [1.25, 11.25]], ["L", [0.75, 11.25]], ["Z", []]]
        for shadow in [false, true] {
            var clipped: [String: Any] = ["overflow_x": "hidden", "overflow_y": "hidden", "border_radius_top_left": 18.0, "clip_path": ["commands": islands]]
            if shadow { clipped["box_shadow"] = [["o": [0, 2], "b": 4, "s": 0, "c": [0, 0, 0, 128]]] }
            let p = mounted([
                box(1, style: ["user_select": "text"]),
                text(2, "First line"),
                box(3, style: clipped),
                text(4, "Clipped"),
                ["op": "children", "id": 3, "ids": [4]],
                ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
                frame(1, 0, h: 220, w: 300), frame(2, 10, x: 10, w: 280),
                frame(3, 60, h: 100, x: 10, w: 100), frame(4, 0, h: 24, x: 0, w: 100),
            ])
            XCTAssertEqual(try node(p, 3).clipBox != nil, shadow)
            let input = p.selectionHost.install(try node(p, 2))
            let doc = try XCTUnwrap(input.document)
            XCTAssertTrue(input.selectAllDocument())
            XCTAssertTrue(doc.rects(doc.parts[1].range).allSatisfy { $0.rect.width == 0 }, "shadow: \(shadow)")
        }
    }

    /// An even-odd `clip-path` cuts the selection where its rule leaves a hole, though its contours turn the same way.
    func testAnEvenOddClipPathCutsTheSelectionInItsHole() throws {
        let ring: [[Any]] = [["M", [0, 0]], ["L", [100, 0]], ["L", [100, 100]], ["L", [0, 100]], ["Z", []],
                             ["M", [20, 20]], ["L", [80, 20]], ["L", [80, 80]], ["L", [20, 80]], ["Z", []]]
        let p = mounted([
            box(1, style: ["user_select": "text"]),
            text(2, "First line"),
            box(3, style: ["clip_path": ["rule": "evenodd", "commands": ring]]),
            text(4, "Clipped"),
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
            frame(1, 0, h: 220, w: 300), frame(2, 10, x: 10, w: 280),
            frame(3, 60, h: 100, x: 10, w: 100), frame(4, 0, h: 100, x: 0, w: 100),
        ])
        let clip = try node(p, 3)
        let input = p.selectionHost.install(try node(p, 2))
        let doc = try XCTUnwrap(input.document)
        XCTAssertTrue(input.selectAllDocument())
        let visible = try XCTUnwrap((doc.surface.layer.mask as? CAShapeLayer)?.path)
        XCTAssertTrue(visible.contains(clip.convert(CGPoint(x: 10, y: 10), to: doc.surface)), "the ring")
        XCTAssertFalse(visible.contains(clip.convert(CGPoint(x: 50, y: 50), to: doc.surface)), "the hole")
    }

    /// While a layout transition's surface clips a box in place of its own clip, selection is cut by the outline the
    /// surface shows at each sample, not the one before.
    func testALayoutTransitionsClipCutsTheSelection() throws {
        let p = mounted([
            box(1, style: ["user_select": "text"]),
            text(2, "First line"),
            box(3, style: ["overflow_x": "hidden", "overflow_y": "hidden", "border_radius_top_left": 18.0, "border_radius_top_right": 18.0]),
            text(4, "Clipped"),
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
            frame(1, 0, h: 220, w: 300), frame(2, 10, x: 10, w: 280),
            frame(3, 60, h: 100, x: 10, w: 100), frame(4, 0, h: 100, x: 0, w: 100),
        ])
        func sample(width: Double) { p.apply(wireBatch([["op": "present", "id": 3, "property": "layout", "x": 0.0, "y": 0.0, "w": width - 100, "h": 0.0]])) }
        sample(width: 90)
        let clip = try node(p, 3)
        XCTAssertNotNil(clip.surface)
        XCTAssertFalse(clip.clipsToBounds, "the surface clips in its place")
        let input = p.selectionHost.install(try node(p, 2))
        let doc = try XCTUnwrap(input.document)
        XCTAssertTrue(input.selectAllDocument())
        func shows(_ point: CGPoint) throws -> Bool {
            try XCTUnwrap((doc.surface.layer.mask as? CAShapeLayer)?.path).contains(clip.convert(point, to: doc.surface))
        }
        XCTAssertFalse(try shows(CGPoint(x: 1, y: 1)), "the corner")
        XCTAssertTrue(try shows(CGPoint(x: 80, y: 50)), "within the 90 points shown")
        sample(width: 70)
        XCTAssertFalse(try shows(CGPoint(x: 80, y: 50)), "past the 70 points shown next")
    }

    private func mounted(_ ops: [[String: Any]]) -> Presenter {
        let session = ExactApp.shared.makeSession(label: "text-selection-clip")
        self.session = session
        let p = session.presenter
        let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        window.frame = CGRect(x: 0, y: 0, width: 400, height: 800)
        window.rootViewController = UIViewController()
        window.makeKeyAndVisible()
        self.window = window
        p.viewport.frame = window.bounds
        window.rootViewController?.view.addSubview(p.viewport)
        p.apply(wireBatch(ops))
        p.viewport.layoutIfNeeded()
        return p
    }
    private func text(_ id: Int, _ value: String) -> [String: Any] {
        ["op": "create", "id": id, "kind": "text", "props": ["text": value, "testId": "t\(id)"], "style": ["font_size": 17.0, "line_height": "22px"]]
    }
    private func box(_ id: Int, style: [String: Any] = [:]) -> [String: Any] { ["op": "create", "id": id, "kind": "view", "style": style] }
    private func frame(_ id: Int, _ y: Double, h: Double = 22, x: Double = 0, w: Double = 360) -> [String: Any] {
        ["op": "frame", "id": id, "x": x, "y": y, "w": w, "h": h]
    }
    private func node(_ p: Presenter, _ id: UInt32) throws -> NodeView { try XCTUnwrap(p.views[id], "node \(id)") }
}
#endif
