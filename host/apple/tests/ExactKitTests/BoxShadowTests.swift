import XCTest
@testable import ExactKit
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// CSS `box-shadow` (LLP 1064 D2, LLP 1077 D4): the list's outer shadows
/// cast through contentless layers in one container at the bottom of the
/// node's own, from the rounded border box (grown by a spread) and masked to
/// outside it; inset ones in a container masked to the padding box. A node
/// that clips its overflow clips its children in a box of their own, so the
/// shadow still falls outside it. AppKit runs
/// it under `bun host/apple/build.mjs --test`; UIKit as `BoxShadowIOSTests`.
class BoxShadowTests: XCTestCase {
    private let raised: NodeStyle = [
        "box_shadow": [["o": [0, 2], "b": 12, "s": 0, "c": [0, 0, 0, 51]]],
        "border_radius": 12, "border_radius_top_left": 12, "border_radius_top_right": 12,
        "border_radius_bottom_right": 12, "border_radius_bottom_left": 12,
    ]

    private func node(_ style: NodeStyle, children: Int = 0) -> NodeView {
        #if os(macOS)
        _ = NSApplication.shared
        #endif
        let p = Presenter()
        let n = NodeView(id: 1, kind: "view", presenter: p)
        p.views[n.id] = n
        n.frame = CGRect(x: 0, y: 0, width: 100, height: 40)
        for i in 0..<children {
            let child = NodeView(id: UInt32(2 + i), kind: "view", presenter: p)
            p.views[child.id] = child
            n.addSubview(child)
        }
        n.applyStyle(style)
        #if os(iOS)
        n.layer.displayIfNeeded()
        #endif
        return n
    }

    private func host(_ n: NodeView) -> CALayer {
        #if os(iOS)
        return n.layer
        #else
        return n.layer!
        #endif
    }

    func testTheRowsCastFromTheRoundedBoxOutsideIt() throws {
        let n = node(raised)
        let caster = try XCTUnwrap(n.shadowCaster)
        XCTAssertTrue(caster.superlayer === host(n))
        // One shadow: the masked container casts it.
        XCTAssertNil(caster.sublayers)
        let cast: CALayer = caster
        XCTAssertEqual(cast.shadowRadius, 6, "CSS's blur radius is twice the deviation")
        XCTAssertEqual(cast.shadowOffset, CGSize(width: 0, height: 2))
        XCTAssertEqual(cast.shadowColor?.alpha ?? 0, 0.2, accuracy: 0.002)
        XCTAssertNil(cast.contents)
        // The layer spans the reach; the path is the border box inside it.
        let path = try XCTUnwrap(cast.shadowPath)
        let box = caster.convert(path.boundingBox, to: host(n))
        for (got, want) in zip([box.minX, box.minY, box.width, box.height], [0, 0, 100, 40] as [CGFloat]) {
            XCTAssertEqual(got, want, accuracy: 1e-9)
        }
        // The mask shows what is outside the box, never the inside.
        let mask = try XCTUnwrap(caster.mask as? CAShapeLayer)
        XCTAssertEqual(mask.fillRule, .evenOdd)
        let inside = caster.convert(CGPoint(x: 50, y: 20), from: host(n))
        let outside = caster.convert(CGPoint(x: 50, y: 50), from: host(n))
        XCTAssertFalse(mask.path!.contains(inside, using: .evenOdd))
        XCTAssertTrue(mask.path!.contains(outside, using: .evenOdd))
    }

    #if os(iOS)
    func testAnOpaqueBoxCastsUnmaskedAndATranslucentOneMasked() throws {
        var opaque = raised
        opaque["background_color"] = [255, 255, 255, 255]
        let single = node(opaque)
        XCTAssertNil(single.shadowCaster, "a lone outer shadow on an opaque unclipped box casts on its own layer")
        XCTAssertTrue(single.hasOwnBoxShadow)
        XCTAssertNil(single.layer.sublayers, "no ShadowCaster or cover CAShapeLayer sublayers")
        XCTAssertEqual(single.layer.shadowOpacity, 1)
        XCTAssertEqual(single.layer.shadowRadius, 6)
        XCTAssertEqual(single.layer.shadowOffset, CGSize(width: 0, height: 2))
        XCTAssertEqual(single.layer.shadowColor?.alpha ?? 0, 0.2, accuracy: 0.002)
        XCTAssertEqual(try XCTUnwrap(single.layer.shadowPath).boundingBox, single.bounds)
        // Clearing both shadow and fill clears the layer's own shadow (fast-path guard).
        single.applyStyle([:])
        single.layer.setNeedsDisplay(); single.layer.displayIfNeeded()
        XCTAssertFalse(single.hasOwnBoxShadow)
        XCTAssertEqual(single.layer.shadowOpacity, 0)
        XCTAssertNil(single.layer.shadowPath)
        // Two outer shadows on an opaque box still share an unmasked ShadowCaster with a fill cover.
        var multi = opaque
        multi["box_shadow"] = [["o": [0, 2], "b": 12, "s": 0, "c": [0, 0, 0, 51]],
                               ["o": [0, 8], "b": 4, "s": 0, "c": [255, 0, 0, 128]]]
        let multiNode = node(multi)
        XCTAssertFalse(multiNode.hasOwnBoxShadow)
        XCTAssertEqual(multiNode.layer.shadowOpacity, 0)
        let caster = try XCTUnwrap(multiNode.shadowCaster)
        XCTAssertNil(caster.mask, "an opaque border box hides the shadow under it: no offscreen mask")
        let fill = try XCTUnwrap(caster.sublayers?.last as? CAShapeLayer, "the box's fill paints over the shadow under it")
        XCTAssertEqual(fill.fillColor?.components, [1, 1, 1, 1])
        // Spread on a lone outer shadow still casts on the node's own layer.
        var spread = opaque
        spread["box_shadow"] = [["o": [0, 2], "b": 8, "s": 4, "c": [0, 0, 0, 128]]]
        let spreadNode = node(spread)
        XCTAssertNil(spreadNode.shadowCaster)
        XCTAssertEqual(try XCTUnwrap(spreadNode.layer.shadowPath).boundingBox, spreadNode.bounds.insetBy(dx: -4, dy: -4))
        // Recycling clears the layer's direct shadow.
        spreadNode.recycle()
        XCTAssertFalse(spreadNode.hasOwnBoxShadow)
        XCTAssertEqual(spreadNode.layer.shadowOpacity, 0)
        XCTAssertNil(spreadNode.layer.shadowPath)
        var translucent = raised
        translucent["background_color"] = [255, 255, 255, 128]
        let translucentNode = node(translucent)
        XCTAssertFalse(translucentNode.hasOwnBoxShadow)
        XCTAssertNotNil(try XCTUnwrap(translucentNode.shadowCaster).mask)
        var bordered = opaque
        bordered["border_width"] = 1
        let borderedNode = node(bordered)
        XCTAssertFalse(borderedNode.hasOwnBoxShadow)
        XCTAssertNotNil(try XCTUnwrap(borderedNode.shadowCaster).mask, "a border may be translucent")
        // A node that paints into its layer backing store keeps the mask so a sublayer fill cannot cover its content.
        let prevCapturing = Capture.capturing
        Capture.capturing = true
        defer { Capture.capturing = prevCapturing }
        let textNode = NodeView(id: 99, kind: "text", presenter: Presenter())
        textNode.props["text"] = "Hello"
        textNode.frame = CGRect(x: 0, y: 0, width: 100, height: 40)
        textNode.applyStyle(opaque)
        textNode.layer.setNeedsDisplay(); textNode.layer.displayIfNeeded()
        XCTAssertFalse(textNode.hasOwnBoxShadow)
        XCTAssertNotNil(try XCTUnwrap(textNode.shadowCaster).mask, "backing-store content stays masked")
    }
    #endif

    func testNoneAndATransparentColourCastNothing() {
        var none = raised
        none["box_shadow"] = nil
        XCTAssertNil(node(none).shadowCaster)
        var clear = raised
        clear["box_shadow"] = [["o": [0, 2], "b": 12, "s": 0, "c": [0, 0, 0, 0]]]
        XCTAssertNil(node(clear).shadowCaster)
        // Removing the rows removes the layer.
        let n = node(raised)
        n.applyStyle([:])
        #if os(iOS)
        n.layer.setNeedsDisplay(); n.layer.displayIfNeeded()
        #endif
        XCTAssertNil(n.shadowCaster)
    }

    func testAClippingNodeClipsItsChildrenInABoxSoTheShadowFallsOutside() throws {
        var clipped = raised
        clipped["overflow_x"] = "hidden"; clipped["overflow_y"] = "hidden"
        let n = node(clipped, children: 2)
        let box = try XCTUnwrap(n.clipBox)
        XCTAssertFalse(n.clipsToBounds, "the node's own layer would clip its shadow")
        XCTAssertTrue(box.clipsToBounds)
        XCTAssertEqual(box.subviews.compactMap { ($0 as? NodeView)?.id }, [2, 3])
        XCTAssertTrue(n.container === box)
        #if os(iOS)
        XCTAssertEqual(box.layer.cornerRadius, 12)
        #else
        XCTAssertEqual(box.layer?.cornerRadius, 12)
        #endif
        XCTAssertNotNil(n.shadowCaster)
        // Without a shadow the node clips itself again, children back home.
        var plain = clipped
        plain["box_shadow"] = nil
        n.applyStyle(plain)
        XCTAssertNil(n.clipBox)
        XCTAssertTrue(n.clipsToBounds)
        XCTAssertEqual(n.subviews.compactMap { ($0 as? NodeView)?.id }, [2, 3])
    }

    /// `clip` beside `visible` clips one axis, square (CSS Overflow 3 §3.1):
    /// the children's box spans the node on that axis and their overflow
    /// on the other, in the node's coordinates.
    func testAOneAxisClipClipsItsChildrenInABoxAcrossThatAxisOnly() throws {
        var style = raised
        style["box_shadow"] = nil
        style["overflow_x"] = "clip"; style["overflow_y"] = "visible"
        let n = node(style, children: 1)
        let box = try XCTUnwrap(n.clipBox)
        let child = try XCTUnwrap(box.subviews.first as? NodeView)
        child.frame = CGRect(x: -20, y: -20, width: 220, height: 220)
        XCTAssertFalse(n.clipsToBounds)
        XCTAssertTrue(box.clipsToBounds)
        XCTAssertEqual(box.subviews.compactMap { ($0 as? NodeView)?.id }, [2])
        XCTAssertEqual(box.frame.minX, 0)
        XCTAssertEqual(box.frame.width, 100)
        XCTAssertLessThanOrEqual(box.frame.minY, -20)
        XCTAssertGreaterThanOrEqual(box.frame.maxY, 200)
        XCTAssertEqual(box.convert(CGPoint(x: 5, y: 7), to: n), CGPoint(x: 5, y: 7))
        #if os(iOS)
        XCTAssertEqual(box.layer.cornerRadius, 0)
        XCTAssertNil(box.layer.mask)
        #else
        XCTAssertEqual(box.layer?.cornerRadius, 0)
        XCTAssertNil(box.layer?.mask)
        #endif
        #if os(macOS)
        // The child is hit below the node, where it shows, and not beside it.
        let page = FlippedView(frame: CGRect(x: 0, y: 0, width: 300, height: 300))
        page.addSubview(n)
        XCTAssertTrue(n.hitTest(NSPoint(x: 50, y: 100)) === child)
        XCTAssertFalse(n.hitTest(NSPoint(x: 150, y: 20)) === child)
        #endif
        // The box follows the node's size.
        n.frame = CGRect(x: 0, y: 0, width: 150, height: 40)
        XCTAssertEqual(box.frame.width, 150)
        XCTAssertLessThanOrEqual(box.frame.minY, -20)
        // The other axis.
        style["overflow_x"] = "visible"; style["overflow_y"] = "clip"
        n.applyStyle(style)
        XCTAssertTrue(n.clipBox === box)
        XCTAssertEqual(box.frame.minY, 0)
        XCTAssertEqual(box.frame.height, 40)
        XCTAssertLessThanOrEqual(box.frame.minX, -20)
        XCTAssertEqual(box.convert(CGPoint(x: 5, y: 7), to: n), CGPoint(x: 5, y: 7))
        // Both axes: the node clips itself again, children back home.
        style["overflow_x"] = "clip"
        n.applyStyle(style)
        XCTAssertNil(n.clipBox)
        XCTAssertTrue(n.clipsToBounds)
        XCTAssertEqual(n.subviews.compactMap { ($0 as? NodeView)?.id }, [2])
    }

    func testAListCastsEachShadowAndAnInsetOneInsideThePaddingBox() throws {
        var listed = raised
        listed["border_width"] = 2
        listed["box_shadow"] = [["o": [0, 2], "b": 12, "s": 4, "c": [0, 0, 0, 51]],
                                ["o": [0, 8], "b": 0, "s": 0, "c": [255, 0, 0, 255]],
                                ["o": [1, 1], "b": 2, "s": 3, "i": 1, "c": [0, 0, 255, 255]]]
        let n = node(listed)
        let caster = try XCTUnwrap(n.shadowCaster)
        XCTAssertEqual(caster.sublayers?.count, 2)
        // The first shadow is on top, its outline grown by the spread.
        let top = try XCTUnwrap(caster.sublayers?.last)
        let grown = caster.convert(try XCTUnwrap(top.shadowPath).boundingBox, to: host(n))
        XCTAssertEqual(grown.minX, -4, accuracy: 1e-9)
        XCTAssertEqual(grown.width, 108, accuracy: 1e-9)
        XCTAssertEqual(caster.sublayers?.first?.shadowOffset, CGSize(width: 0, height: 8))
        let inset = try XCTUnwrap(n.insetCaster)
        XCTAssertTrue(inset.superlayer === host(n))
        XCTAssertEqual(inset.sublayers?.count, 1)
        // Masked to the padding box: the border's band is outside it.
        let mask = try XCTUnwrap(inset.mask as? CAShapeLayer)
        XCTAssertFalse(mask.path!.contains(inset.convert(CGPoint(x: 1, y: 20), from: host(n))))
        XCTAssertTrue(mask.path!.contains(inset.convert(CGPoint(x: 50, y: 20), from: host(n))))
    }

    #if os(iOS)
    /// A colour token inside a shadow crosses as its light/dark pair (the
    /// euxy port's LED glow, `eu.labelglow`); the cast follows the view's
    /// appearance.
    func testALightDarkShadowCastsTheAppearancesColour() throws {
        var glow = raised
        glow["box_shadow"] = [["o": [0, 0], "b": 8, "s": 0, "c": [[10, 10, 12, 140], [246, 244, 244, 140]]]]
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
        let n = node(glow)
        window.addSubview(n); window.makeKeyAndVisible()
        func cast(_ style: UIUserInterfaceStyle) throws -> [CGFloat] {
            window.overrideUserInterfaceStyle = style
            window.layoutIfNeeded(); n.layer.displayIfNeeded()
            let c = try XCTUnwrap(n.shadowCaster?.firstColor?.components)
            return c.map { ($0 * 255).rounded() }
        }
        XCTAssertEqual(try cast(.light), [10, 10, 12, 140])
        XCTAssertEqual(try cast(.dark), [246, 244, 244, 140])
    }
    #endif
}
