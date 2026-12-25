#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// LLP 1123 D14 on iOS: a scroller's edge effect per edge, a style and a visibility each, as UIKit holds them, from
/// `-exact-scroll-edge-effect-style` and `-exact-scroll-edge-effect-hidden`. A hidden edge has none of LLP 1131's
/// control bars.
final class EdgeEffectFormsIOSTests: XCTestCase {
    private let soft = "scroll_edge_effect_soft", hard = "scroll_edge_effect_hard", hidden = "scroll_edge_effect_hidden"
    // The `<edges>` bits (D13, D14)
    private let top = 1, right = 2, bottom = 4, left = 8, start = 16, end = 32

    /// A 300-by-400 scroller with `style`, which holds a form's rows only while it is set, as the Apple host sends them.
    private func scroller(_ style: [String: Any], kind: String = "scroll", overflow: String = "auto") -> (Presenter, NodeView) {
        let p = scrollers([style], kind: kind, overflow: overflow)
        return (p, p.views[2]!)
    }

    /// One presenter holding a scroller per style, ids 2 up, side by side.
    private func scrollers(_ styles: [[String: Any]], kind: String = "scroll", overflow: String = "auto") -> Presenter {
        let p = Presenter()
        let ids = styles.indices.map { $0 + 2 }
        p.apply(wireBatch([["op": "create", "id": 1, "kind": "view"]]
            + zip(ids, styles).flatMap { id, style -> [[String: Any]] in
                [["op": "create", "id": id, "kind": kind, "props": ["testId": "scroller-\(id)"], "style": scrolling(style, overflow)],
                 ["op": "frame", "id": id, "x": 300 * (id - 2), "y": 0, "w": 300, "h": 400]]
            }
            + [["op": "children", "id": 1, "ids": ids], ["op": "roots", "ids": [1]],
               ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300 * styles.count, "h": 400]]))
        return p
    }

    private func scrolling(_ style: [String: Any], _ overflow: String) -> [String: Any] {
        style.merging(["overflow_y": overflow]) { a, _ in a }
    }

    /// Each edge's effect, top, left, bottom and right, as UIKit holds it: its style, after `hidden` where it is hidden.
    @available(iOS 26, *)
    private func effects(_ v: NodeView, file: StaticString = #filePath, line: UInt = #line) throws -> [String] {
        let sv = try XCTUnwrap(v.scrollView, "a scroll view", file: file, line: line)
        return [sv.topEdgeEffect, sv.leftEdgeEffect, sv.bottomEdgeEffect, sv.rightEdgeEffect].map { e in
            let style = e.style == .soft ? "soft" : e.style == .hard ? "hard" : "automatic"
            return e.isHidden ? "hidden " + style : style
        }
    }

    /// A colour as the four bytes an authored one has
    private func bytes(_ colour: UIColor?) -> [Double] {
        var (r, g, b, a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        colour?.getRed(&r, green: &g, blue: &b, alpha: &a)
        return [r, g, b, a].map { Double(($0 * 255).rounded()) }
    }

    /// A scroller with a hard edge has its opaque colour on its scroll view too, in both looks, where iOS 26 reads a bar's
    /// look; a scroller with no such colour, or one whose box paints more, keeps a clear scroll view.
    func testAHardEdgesScrollViewHasTheBoxesOpaqueColour() throws {
        guard #available(iOS 26, *) else { throw XCTSkip("UIScrollEdgeEffect needs iOS 26") }
        let light = [250.0, 240, 230, 255], dark = [10.0, 20, 30, 255], ground = [light, dark]
        func colours(_ style: [String: Any]) throws -> [[Double]] {
            let (p, node) = scroller(style)
            return try withExtendedLifetime(p) {
                node.layer.displayIfNeeded()
                let colour = try XCTUnwrap(node.scrollView?.backgroundColor)
                return [UIUserInterfaceStyle.light, .dark].map { bytes(colour.resolvedColor(with: UITraitCollection(userInterfaceStyle: $0))) }
            }
        }
        XCTAssertEqual(try colours([hard: top, "background_color": ground]), ground)
        let clear = [[0.0, 0, 0, 0], [0, 0, 0, 0]]
        XCTAssertEqual(try colours([hard: top]), clear, "over what is behind it")
        XCTAssertEqual(try colours([soft: top, "background_color": ground]), clear, "a soft edge needs none")
        XCTAssertEqual(try colours([hard: top, hidden: top, "background_color": ground]), clear, "nor a hidden one")
        XCTAssertEqual(try colours([hard: top, "background_color": [255, 255, 255, 128]]), clear, "translucent")
        XCTAssertEqual(try colours([hard: top, "background_color": [light, [10, 20, 30, 128]]]), clear, "translucent in one look")
        XCTAssertEqual(try colours([hard: top, "background_color": ground, "border_width": 2, "border_color_top": [255, 0, 0, 255]]), clear, "a border")
        XCTAssertEqual(try colours([hard: top, "background_color": ground, "border_radius": 12]), clear, "round corners")
    }

    /// A scroller that reaches under its bars keeps the colour on its scroll view, whichever edge is hard.
    func testAHardEdgesScrollViewHasItsColourUnderTheBars() throws {
        guard #available(iOS 26, *) else { throw XCTSkip("UIScrollEdgeEffect needs iOS 26") }
        for (style, want) in [(hard, [255.0, 0, 0, 255]), (soft, [0, 0, 0, 0])] {
            let (p, node) = scroller([style: top, "background_color": [255, 0, 0, 255]])
            node.layer.displayIfNeeded()
            let sv = try XCTUnwrap(node.scrollView)
            for reach in [UIEdgeInsets(top: 50, left: 0, bottom: 30, right: 0), .zero] {
                p.setReach(2, reach)
                XCTAssertEqual(node.hasCoverPastOwn, reach != .zero)
                XCTAssertEqual(node.boxFill != nil, reach != .zero, "the box paints nothing under a bar")
                XCTAssertEqual(bytes(sv.backgroundColor?.resolvedColor(with: sv.traitCollection)), want, "\(style) \(reach)")
            }
        }
    }

    /// A restyle keeps the scroll view's colour the box's, and clears it as the edge stops being hard.
    func testAHardEdgesScrollViewFollowsTheBoxesColour() throws {
        guard #available(iOS 26, *) else { throw XCTSkip("UIScrollEdgeEffect needs iOS 26") }
        let (p, node) = scroller([hard: top, "background_color": [255, 0, 0, 255]])
        node.layer.displayIfNeeded()
        let sv = try XCTUnwrap(node.scrollView)
        for (style, want) in [([hard: top, "background_color": [0, 0, 255, 255]], [0, 0, 255, 255]), ([hard: top], [0, 0, 0, 0]),
                              ([hard: top, "background_color": [0, 255, 0, 255]], [0, 255, 0, 255]), ([soft: top, "background_color": [0, 255, 0, 255]], [0, 0, 0, 0])] as [([String: Any], [Double])] {
            p.apply(wireBatch([["op": "style", "id": 2, "style": scrolling(style, "auto")]]))
            node.layer.displayIfNeeded()
            XCTAssertEqual(bytes(sv.backgroundColor?.resolvedColor(with: sv.traitCollection)), want)
        }
    }

    /// Each edge takes the style its item names and its own visibility, and an edge the style form leaves out is
    /// `automatic`. `start` and `end` follow the
    /// scroller's direction: an edge one set names by `start` or `end` and the other by `left` or `right` takes the
    /// style of the set that names it by `start` or `end`, in either direction and whichever set that is; an edge both
    /// sets name alike, physically or by `start` or `end`, is hard.
    func testEachEdgeTakesItsStyleAndVisibilityFromTheFormThatSetsIt() throws {
        guard #available(iOS 26, *) else { throw XCTSkip("UIScrollEdgeEffect needs iOS 26") }
        let logical: [String: Any] = [soft: start, hard: left, hidden: end]
        let cases: [(style: [String: Any], effects: [String])] = [
            ([soft: top, hard: bottom, hidden: 0], ["soft", "automatic", "hard", "automatic"]),
            ([soft: 0, hard: left | right, hidden: top], ["hidden automatic", "hard", "automatic", "hard"]),
            ([soft: top | right | bottom | left, hidden: top], ["hidden soft", "soft", "soft", "soft"]),
            ([soft: left, hard: 0, hidden: top | right | bottom | left], ["hidden automatic", "hidden soft", "hidden automatic", "hidden automatic"]),
            ([hard: top | right | bottom | left], ["hard", "hard", "hard", "hard"]),
            ([:], ["automatic", "automatic", "automatic", "automatic"]),
            (logical, ["automatic", "soft", "automatic", "hidden automatic"]),
            (logical.merging(["direction": "rtl"]) { a, _ in a }, ["automatic", "hidden hard", "automatic", "soft"]),
            ([soft: left, hard: start], ["automatic", "hard", "automatic", "automatic"]),
            ([soft: start, hard: right, "direction": "rtl"], ["automatic", "automatic", "automatic", "soft"]),
            ([soft: top, hard: top], ["hard", "automatic", "automatic", "automatic"]),
            ([soft: start, hard: start], ["automatic", "hard", "automatic", "automatic"]),
        ]
        let p = scrollers(cases.map(\.style))
        for (i, c) in cases.enumerated() {
            XCTAssertEqual(try effects(try XCTUnwrap(p.views[UInt32(i + 2)])), c.effects, "case \(i): \(c.style)")
        }
    }

    /// A restyle moves each edge, and a box that comes to scroll
    /// takes its effects with its new scroll view, as does a swipe's scroller, whose scroll view waits until it is needed.
    func testARestyleMovesEachEdgeAndANewScrollViewTakesThem() throws {
        guard #available(iOS 26, *) else { throw XCTSkip("UIScrollEdgeEffect needs iOS 26") }
        let (p, v) = scroller([soft: top, hidden: bottom])
        XCTAssertEqual(try effects(v), ["soft", "automatic", "hidden automatic", "automatic"])
        p.apply(wireBatch([["op": "style", "id": 2, "style": scrolling([hidden: top | right | bottom | left], "auto")]]))
        XCTAssertEqual(try effects(v), ["hidden automatic", "hidden automatic", "hidden automatic", "hidden automatic"])
        let (q, w) = scroller([soft: top, hidden: right], kind: "view", overflow: "visible")
        XCTAssertNil(w.scrollView, "no scroll view while it does not scroll")
        q.apply(wireBatch([["op": "style", "id": 2, "style": scrolling([soft: top, hidden: right], "auto")]]))
        XCTAssertEqual(try effects(w), ["soft", "automatic", "automatic", "hidden automatic"])
        let (r, d) = scroller([:], kind: "view", overflow: "visible")
        d.swipeOwner = true
        r.apply(wireBatch([["op": "style", "id": 2, "style": scrolling([hidden: top, hard: bottom], "auto")]]))
        XCTAssertTrue(d.scrollDormant, "its scroll view waits")
        d.needScroll()
        XCTAssertEqual(try effects(d), ["hidden automatic", "automatic", "hard", "automatic"])
    }

}
#endif
