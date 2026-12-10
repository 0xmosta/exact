#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactImages

/// A rounded overflow clip costs the render server nothing where it clips nothing (LLP 1171 D26): what the screen
/// shows is read from the render server's own picture of the window, and what it costs from the layers Core Animation
/// renders offscreen, a radius that clips sublayers (the render inventory's `corner`).
final class ClipElisionIOSTests: XCTestCase {
    private var session: ExactSession!
    private var window: UIWindow!
    private var p: Presenter { session.presenter }
    private let white: [Int] = [255, 255, 255, 255], grey: [Int] = [128, 128, 128, 255], red: [Int] = [255, 0, 0, 255]

    /// A session whose viewport fills a window of `scene`, which the render server draws.
    private func stage(in scene: UIWindowScene) {
        session = ExactApp.shared.makeSession(label: "clip-elision")
        window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 200, height: 200)
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.isHidden = false
    }

    override func tearDown() {
        window?.isHidden = true
        session?.presenter.viewport.removeFromSuperview()
        session?.destroy()
        super.tearDown()
    }

    /// A card that pads its content clips nothing its background does not round: it keeps no clip, on its own layer
    /// or, under a shadow, on the box that holds its children, and the screen is the same as with the clip on but for
    /// the anti-aliased edge of the card's own corners, which the clip's mask no longer multiplies into its fill and
    /// border. Its border stays over a divider that runs into it.
    func testAPaddedCardKeepsNoClipAndDrawsTheSame() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        for shadowed in [false, true] {
            var card: [String: Any] = ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18, "background_color": grey,
                                       "border_width": 2, "border_color_top": [0, 0, 255, 255]]
            if shadowed { card["box_shadow"] = [["o": [0, 2], "b": 12, "s": 0, "c": [0, 0, 0, 51]]] }
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": card],
                ["op": "create", "id": 3, "kind": "view", "style": ["background_color": red]],
                ["op": "create", "id": 4, "kind": "view", "style": ["background_color": [0, 160, 0, 255]]],
                ["op": "children", "id": 2, "ids": [3, 4]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 120],
                ["op": "frame", "id": 3, "x": 16, "y": 16, "w": 128, "h": 36],
                ["op": "frame", "id": 4, "x": 0, "y": 70, "w": 160, "h": 2],
            ])
            let node = try XCTUnwrap(p.views[2])
            XCTAssertEqual(node.clipBox != nil, shadowed)
            XCTAssertEqual(offscreenCorners(under: node), 0, "no radius clips sublayers, shadowed: \(shadowed)")
            let held = try picture()
            XCTAssertEqual(held.at(CGPoint(x: 21, y: 91)), [0, 0, 255], "the border over the divider's end, shadowed: \(shadowed)")
            // Drawn again while its clip is off (an appearance change redraws a box), it settles to the same picture
            node.layer.setNeedsDisplay(); node.layer.displayIfNeeded()
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
            XCTAssertFalse(node.clipBox?.layer.masksToBounds ?? node.layer.masksToBounds)
            XCTAssertEqual(try picture().differing(from: held).count, 0, "drawn again, shadowed: \(shadowed)")
            let clip = node.clipBox?.layer ?? node.layer
            CATransaction.begin(); CATransaction.setDisableActions(true)
            clip.masksToBounds = true
            CATransaction.commit()
            let clipped = try picture()
            let frame = node.convert(node.bounds, to: window)
            let changed = held.differing(from: clipped).filter { !Self.onCurve($0, of: frame, radius: 18, scale: held.scale) }
            XCTAssertTrue(changed.isEmpty, "\(changed.count) pixels the clip changes off its corners' curves, as \(changed.prefix(4)), shadowed: \(shadowed)")
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 4], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    /// A child that reaches into a corner is cut by the corner's curve: one drawn there, and one moved there after
    /// the card settled with nothing in its corners, which the card clips again in the same commit. A card rounded
    /// only at the top leaves its square corners to a child that fills them.
    func testAChildThatReachesACornerIsClipped() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        show([
            ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
            ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18, "background_color": grey]],
            ["op": "create", "id": 3, "kind": "view", "style": ["background_color": red]],
            ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
            ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 120],
            ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 160, "h": 40],
        ])
        let corner = CGPoint(x: 21, y: 21), header = CGPoint(x: 100, y: 30)
        var shown = try picture()
        XCTAssertEqual(shown.at(corner), [255, 255, 255], "the full-bleed child's corner is cut")
        XCTAssertEqual(shown.at(header), [255, 0, 0])
        show([["op": "frame", "id": 3, "x": 16, "y": 16, "w": 128, "h": 36]])
        XCTAssertEqual(offscreenCorners(under: try XCTUnwrap(p.views[2])), 0, "inside the corners it needs no clip")
        // No pass of the run loop before the picture: the clip is back in the commit that moves the child
        p.apply(wireBatch([["op": "frame", "id": 3, "x": 0, "y": 80, "w": 160, "h": 40]]))
        XCTAssertTrue(try XCTUnwrap(p.views[2]).layer.masksToBounds, "the clip is on before the run loop passes")
        shown = try picture()
        XCTAssertEqual(shown.at(CGPoint(x: 21, y: 139)), [255, 255, 255], "moved into the bottom corners, it is cut there")
        XCTAssertEqual(shown.at(CGPoint(x: 100, y: 130)), [255, 0, 0])
        show([["op": "style", "id": 2, "style": ["overflow_x": "clip", "overflow_y": "clip", "background_color": grey,
                                                  "border_radius_top_left": 18, "border_radius_top_right": 18]]])
        XCTAssertEqual(offscreenCorners(under: try XCTUnwrap(p.views[2])), 0, "the square corners cut nothing")
        shown = try picture()
        XCTAssertEqual(shown.at(CGPoint(x: 21, y: 139)), [255, 0, 0], "the bottom corners are square")
        XCTAssertEqual(shown.at(CGPoint(x: 21, y: 21)), [255, 255, 255], "the top ones round")
        // A child that reaches the corners with nothing to paint there, until a style gives it a background: the
        // clip is on as the batch that restyles it returns
        show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        show([
            ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
            ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18, "background_color": grey]],
            ["op": "create", "id": 3, "kind": "view", "style": [:], "handlers": ["press"]],
            ["op": "create", "id": 4, "kind": "view", "style": ["background_color": red]],
            ["op": "children", "id": 3, "ids": [4]], ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
            ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 120],
            ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 160, "h": 40],
            ["op": "frame", "id": 4, "x": 40, "y": 10, "w": 80, "h": 20],
        ])
        let card = try XCTUnwrap(p.views[2])
        XCTAssertFalse(card.layer.masksToBounds, "around a child with nothing to paint in the corners")
        p.apply(wireBatch([["op": "style", "id": 3, "style": ["background_color": [0, 0, 255, 255]]]]))
        XCTAssertTrue(card.layer.masksToBounds, "the clip is on before the run loop passes")
        XCTAssertEqual(try picture().at(corner), [255, 255, 255], "the restyled child's corner is cut")
    }

    /// A card keeps its clip around paint whose reach it cannot bound, though the box inside its padding: a child's
    /// shadow, a scroller's content, and an animation it does not play; the clip is off again once the animation ends.
    func testACardKeepsItsClipAroundPaintItCannotBound() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        let shadow: [String: Any] = ["background_color": red, "box_shadow": [["o": [0, 2], "b": 12, "s": 0, "c": [0, 0, 0, 51]]]]
        let scroller: [String: Any] = ["background_color": red, "overflow_x": "hidden", "overflow_y": "auto"]
        for (inner, why) in [(shadow, "a shadow"), (scroller, "a scroller"), (["background_color": red], "an animation")] as [([String: Any], String)] {
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18, "background_color": grey]],
                ["op": "create", "id": 3, "kind": "view", "style": inner, "handlers": ["press"]],
                ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 120],
                ["op": "frame", "id": 3, "x": 16, "y": 16, "w": 128, "h": 36],
            ])
            let card = try XCTUnwrap(p.views[2]), child = try XCTUnwrap(p.views[3])
            if inner.count == 1 {
                XCTAssertFalse(card.layer.masksToBounds, "inside the corners, still")
                let slide = CABasicAnimation(keyPath: "position.x")
                (slide.byValue, slide.duration) = (-40, 0.2)
                child.layer.add(slide, forKey: "slide")
                // A change the card hears while the slide runs
                show([["op": "frame", "id": 3, "x": 17, "y": 16, "w": 128, "h": 36]])
            }
            XCTAssertTrue(card.layer.masksToBounds, "around \(why)")
            if inner.count == 1 { waitFor("the clip off once the slide ends") { !card.layer.masksToBounds } }
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    /// A fill as tall as the bar that holds it, from its left end (a fuel gauge's segment), draws as a bar that clips
    /// it does, pixel for pixel: a twin of plain layers, the grey bar's radius clipping the red fill. Over the bar's
    /// own paint the bar keeps its clip; a fill that took the bar's corners there would lay its curved edge over the
    /// bar's, and the grey would show around it. With no radius of its own the twin's fill shows no grey at all.
    func testAChildOfTheSameShapeDoesNotFringe() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        for rounded in [true, false] {
            var fill: [String: Any] = ["background_color": red]
            if rounded { fill["border_radius"] = 4 }
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 4, "background_color": grey]],
                ["op": "create", "id": 3, "kind": "view", "style": fill],
                ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 100, "h": 8],
                ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 60, "h": 8],
            ])
            let twin = CALayer(), twinFill = CALayer()
            twin.frame = CGRect(x: 20, y: 60, width: 100, height: 8)
            (twin.backgroundColor, twin.cornerRadius, twin.masksToBounds) = (UIColor(white: 128 / 255, alpha: 1).cgColor, 4, true)
            twinFill.frame = CGRect(x: 0, y: 0, width: 60, height: 8)
            (twinFill.backgroundColor, twinFill.cornerRadius) = (UIColor.red.cgColor, rounded ? 4 : 0)
            // A box's corners are circular (`applyBoxLayer`); a bare layer's default curve is not
            (twin.cornerCurve, twinFill.cornerCurve) = (.circular, .circular)
            twin.addSublayer(twinFill)
            window.layer.addSublayer(twin)
            let shown = try picture()
            twin.removeFromSuperlayer()
            let scale = Int(shown.scale)
            var lowest = 255
            for y in 0..<(8 * scale) {
                for x in 0..<(100 * scale) {
                    let bar = shown.pixel(20 * scale + x, 20 * scale + y)
                    XCTAssertEqual(bar, shown.pixel(20 * scale + x, 60 * scale + y), "device pixel \(x), \(y) of the bar, its fill rounded: \(rounded)")
                    if x < 4 * scale { lowest = min(lowest, bar[0]) }
                }
            }
            if !rounded { XCTAssertGreaterThanOrEqual(lowest, 252, "no grey around the fill's end") }
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    /// Where the box paints nothing of its own, the children that meet its corners hold them: a plain box takes the
    /// radius on its layer, at no offscreen pass, and one holding content that reaches the corners clips it over its
    /// own box alone. Each corner is cut as the box's clip cut it.
    func testChildrenThatMeetTheCornersHoldThemWhereNothingPaintsUnder() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        show([
            ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
            ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 12]],
            ["op": "create", "id": 3, "kind": "view", "style": ["background_color": red]],
            ["op": "create", "id": 4, "kind": "view", "style": ["background_color": [0, 160, 0, 255]]],
            ["op": "create", "id": 5, "kind": "view", "style": ["background_color": [0, 0, 255, 255]]],
            ["op": "children", "id": 3, "ids": [5]], ["op": "children", "id": 2, "ids": [3, 4]], ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
            ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 120],
            ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 160, "h": 60],
            ["op": "frame", "id": 4, "x": 0, "y": 60, "w": 160, "h": 60],
            ["op": "frame", "id": 5, "x": 0, "y": 0, "w": 160, "h": 20],
        ])
        let card = try XCTUnwrap(p.views[2]), top = try layer(3), bottom = try layer(4)
        XCTAssertFalse(card.layer.masksToBounds)
        XCTAssertEqual(offscreenCorners(under: card), 1, "only the top half, whose blue band reaches the corners, clips")
        XCTAssertTrue(top.masksToBounds)
        XCTAssertEqual(bottom.cornerRadius, 12)
        XCTAssertEqual(bottom.maskedCorners, [.layerMinXMaxYCorner, .layerMaxXMaxYCorner])
        let shown = try picture()
        for corner in [CGPoint(x: 21, y: 21), CGPoint(x: 179, y: 21), CGPoint(x: 179, y: 139), CGPoint(x: 21, y: 139)] {
            XCTAssertEqual(shown.at(corner), [255, 255, 255], "the corner at \(corner) is cut")
        }
        XCTAssertEqual(shown.at(CGPoint(x: 100, y: 30)), [0, 0, 255])
        XCTAssertEqual(shown.at(CGPoint(x: 100, y: 130)), [0, 160, 0])
        // A child that leaves its corner gives it back and the box clips again, in the commit that moves it: the
        // first point lies outside the box's curve, the second inside it but outside the child's own corner
        p.apply(wireBatch([["op": "frame", "id": 3, "x": 4, "y": 0, "w": 156, "h": 60]]))
        XCTAssertTrue(card.layer.masksToBounds, "the clip is on before the run loop passes")
        XCTAssertEqual(bottom.cornerRadius, 0, "and the corners are back")
        let moved = try picture()
        XCTAssertEqual(moved.at(CGPoint(x: 25, y: 21)), [255, 255, 255], "cut by the box's curve")
        XCTAssertEqual(moved.at(CGPoint(x: 26, y: 23)), [0, 0, 255], "not by corners the child no longer holds")
        // A child taken to another box leaves the corners behind, though it was the box's only child, which leaving
        // puts nothing back in the box: a flat box, and one drawn as a view
        show([["op": "roots", "ids": []], ["op": "destroy", "id": 5], ["op": "destroy", "id": 4], ["op": "destroy", "id": 3],
              ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        for drawnAsView in [false, true] {
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 12]],
                ["op": "create", "id": 3, "kind": "view", "style": ["background_color": [0, 160, 0, 255]], "handlers": drawnAsView ? ["press"] : []],
                ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 60],
                ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 160, "h": 60],
            ])
            XCTAssertEqual(p.views[3] != nil, drawnAsView)
            XCTAssertEqual(try layer(3).cornerRadius, 12, "drawn as a view: \(drawnAsView)")
            p.apply(wireBatch([["op": "children", "id": 2, "ids": []], ["op": "children", "id": 1, "ids": [2, 3]],
                               ["op": "frame", "id": 3, "x": 20, "y": 100, "w": 160, "h": 60]]))
            XCTAssertEqual(try layer(3).cornerRadius, 0, "drawn as a view: \(drawnAsView)")
            XCTAssertEqual(try picture().at(CGPoint(x: 21, y: 159)), [0, 160, 0], "square in its new place, drawn as a view: \(drawnAsView)")
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    /// While a layout transition plays a box's surface at a size layout has not reached, the surface clips what the
    /// box holds at that size (LLP 1063): a card whose clip was held off clips again at once, by the surface's rounded
    /// box and not by its laid-out bounds, and holds its clip off again once the transition ends.
    func testALayoutTransitionClipsAtItsSurfacesSize() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        show([
            ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
            ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18, "background_color": grey]],
            ["op": "create", "id": 3, "kind": "view", "style": ["background_color": red]],
            ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
            ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 100],
            ["op": "frame", "id": 3, "x": 16, "y": 16, "w": 128, "h": 36],
        ])
        let card = try XCTUnwrap(p.views[2])
        XCTAssertFalse(card.layer.masksToBounds)
        // The surface 40 points taller than the laid-out card, and the child past the bottom of both
        p.apply(wireBatch([["op": "present", "id": 2, "property": "layout", "x": 0.0, "y": 0.0, "w": 0.0, "h": 40.0],
                           ["op": "frame", "id": 3, "x": 16, "y": 80, "w": 128, "h": 80]]))
        XCTAssertNotNil(card.layer.mask, "the surface's rounded box clips")
        RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
        XCTAssertFalse(card.layer.masksToBounds, "the laid-out bounds do not")
        let shown = try picture()
        XCTAssertEqual(shown.at(CGPoint(x: 100, y: 130)), [255, 0, 0], "past the laid-out card, inside the surface")
        XCTAssertEqual(shown.at(CGPoint(x: 100, y: 170)), [255, 255, 255], "past the surface")
        show([["op": "present", "id": 2, "property": "layout", "x": 0.0, "y": 0.0, "w": 0.0, "h": 0.0],
              ["op": "frame", "id": 3, "x": 16, "y": 16, "w": 128, "h": 36]])
        XCTAssertNil(card.layer.mask)
        XCTAssertFalse(card.layer.masksToBounds, "held off again once the transition ends")
        // A surface started on its own, 40 points high over a child that reaches 52, reads the clip as the style
        // sets it, not as it was held off
        card.layoutResize = CGSize(width: 0, height: -60)
        card.applySurface()
        XCTAssertNotNil(card.layer.mask, "the surface's rounded box clips from the moment it starts")
        let shrunk = try picture()
        XCTAssertEqual(shrunk.at(CGPoint(x: 100, y: 50)), [255, 0, 0], "the child inside the surface")
        XCTAssertEqual(shrunk.at(CGPoint(x: 100, y: 65)), [255, 255, 255], "cut where the surface ends")
    }

    /// A box that lends its corners and is restyled takes them back as the batch returns, and lends its new radius
    /// once it has displayed its new style, to a flat box and to a view alike: a child's corners are always those its
    /// parent's layer shows.
    func testARestyledBoxLendsTheRadiusItDisplays() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        for drawnAsView in [false, true] {
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 12]],
                ["op": "create", "id": 3, "kind": "view", "style": ["background_color": [0, 160, 0, 255]], "handlers": drawnAsView ? ["press"] : []],
                ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 160, "h": 60],
                ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 160, "h": 60],
            ])
            let card = try XCTUnwrap(p.views[2])
            XCTAssertEqual(p.views[3] != nil, drawnAsView)
            XCTAssertEqual(try layer(3).cornerRadius, 12, "drawn as a view: \(drawnAsView)")
            p.apply(wireBatch([["op": "style", "id": 2, "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 20]]]))
            XCTAssertTrue(card.layer.masksToBounds, "the clip is on before the run loop passes, drawn as a view: \(drawnAsView)")
            XCTAssertEqual(try layer(3).cornerRadius, 0, "and the corners are back, drawn as a view: \(drawnAsView)")
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
            XCTAssertFalse(card.layer.masksToBounds, "drawn as a view: \(drawnAsView)")
            XCTAssertEqual(try layer(3).cornerRadius, 20, "the radius the box displays now, drawn as a view: \(drawnAsView)")
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    /// A clip that paints nothing around an image filling it (a photo tile) leaves its corners to the image's
    /// picture, at no offscreen pass, and the corners are cut; pixelated tiles, which that picture does not draw,
    /// keep the clip.
    func testAnImageThatFillsAClipTakesItsCorners() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "the render server draws only a scene's window")
        }
        stage(in: scene)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let png = try XCTUnwrap(UIGraphicsImageRenderer(size: CGSize(width: 40, height: 40), format: format).image { context in
            UIColor.red.setFill(); context.fill(CGRect(x: 0, y: 0, width: 40, height: 40))
        }.pngData())
        let loader = RasterLoader(), resolver = AssetResolver(root: URL(fileURLWithPath: NSTemporaryDirectory()))
        defer { loader.shutdown() }
        for pixelated in [false, true] {
            show([
                ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
                ["op": "create", "id": 2, "kind": "view", "style": ["overflow_x": "clip", "overflow_y": "clip", "border_radius": 18]],
                ["op": "create", "id": 3, "kind": "image", "style": pixelated ? ["image_rendering": "pixelated"] : [:]],
                ["op": "children", "id": 2, "ids": [3]], ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 200],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 100, "h": 100],
                ["op": "frame", "id": 3, "x": 0, "y": 0, "w": 100, "h": 100],
            ])
            let tile = try XCTUnwrap(p.views[2]), image = try XCTUnwrap(p.views[3])
            image.loadGeneration = 1
            loader.load(image, source: "data:image/png;base64," + png.base64EncodedString(), resolver: resolver)
            waitFor("the picture") { image.raster != nil }
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
            XCTAssertEqual(tile.layer.masksToBounds, pixelated, "pixelated: \(pixelated)")
            if !pixelated { XCTAssertEqual(offscreenCorners(under: tile), 0) }
            let shown = try picture()
            XCTAssertEqual(shown.at(CGPoint(x: 21, y: 21)), [255, 255, 255], "the corner is cut, pixelated: \(pixelated)")
            XCTAssertEqual(shown.at(CGPoint(x: 70, y: 70)), [255, 0, 0], "pixelated: \(pixelated)")
            show([["op": "roots", "ids": []], ["op": "destroy", "id": 3], ["op": "destroy", "id": 2], ["op": "destroy", "id": 1]])
        }
    }

    // MARK: - Helpers

    /// `ops` applied as one batch, and the run loop passed once so that the clips settle as they do before a commit.
    private func show(_ ops: [[String: Any]]) {
        p.apply(wireBatch(ops))
        RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
    }

    /// Node `id`'s layer: its view's, or the bare layer it is drawn as (`FlatLeavesIOS.swift`).
    private func layer(_ id: UInt32) throws -> CALayer { try XCTUnwrap(p.views[id]?.layer ?? p.flats.leaves[id]?.layer) }

    /// Whether device pixel `pixel` lies on the anti-aliased band of one of `frame`'s corner curves.
    private static func onCurve(_ pixel: (x: Int, y: Int), of frame: CGRect, radius r: CGFloat, scale: CGFloat) -> Bool {
        let point = CGPoint(x: (CGFloat(pixel.x) + 0.5) / scale, y: (CGFloat(pixel.y) + 0.5) / scale)
        // Each corner's centre, and the side of it the curve lies on
        let corners: [(CGPoint, CGFloat, CGFloat)] = [(CGPoint(x: frame.minX + r, y: frame.minY + r), -1, -1),
            (CGPoint(x: frame.maxX - r, y: frame.minY + r), 1, -1), (CGPoint(x: frame.maxX - r, y: frame.maxY - r), 1, 1),
            (CGPoint(x: frame.minX + r, y: frame.maxY - r), -1, 1)]
        return corners.contains { c, sx, sy in
            (point.x - c.x) * sx >= 0 && (point.y - c.y) * sy >= 0 && abs(hypot(point.x - c.x, point.y - c.y) - r) <= 1.5 / scale
        }
    }

    /// Layers under `view` that Core Animation renders offscreen for a rounded corner that clips sublayers.
    private func offscreenCorners(under view: UIView) -> Int {
        func count(_ layer: CALayer) -> Int {
            let own = layer.masksToBounds && layer.cornerRadius > 0 && layer.sublayers?.isEmpty == false ? 1 : 0
            return own + (layer.sublayers ?? []).reduce(0) { $0 + count($1) }
        }
        return count(view.layer)
    }

    /// The window as the render server shows it, at the screen's scale.
    private func picture() throws -> Picture {
        let format = UIGraphicsImageRendererFormat()
        format.scale = window.screen.scale; format.opaque = true
        var drawn = false
        let shot = try XCTUnwrap(UIGraphicsImageRenderer(bounds: window.bounds, format: format).image { _ in
            drawn = window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }.cgImage)
        XCTAssertTrue(drawn, "the render server's picture")
        var bytes = [UInt8](repeating: 0, count: shot.width * shot.height * 4)
        let context = try XCTUnwrap(CGContext(data: &bytes, width: shot.width, height: shot.height, bitsPerComponent: 8, bytesPerRow: shot.width * 4,
                                              space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.draw(shot, in: CGRect(x: 0, y: 0, width: shot.width, height: shot.height))
        return Picture(bytes: bytes, width: shot.width, scale: format.scale)
    }

    private struct Picture: Equatable {
        let bytes: [UInt8], width: Int, scale: CGFloat
        /// RGB of the device pixel at `x`, `y`; rows run down from the top.
        func pixel(_ x: Int, _ y: Int) -> [Int] { (0..<3).map { Int(bytes[(y * width + x) * 4 + $0]) } }
        /// RGB of the device pixel at a point in the window.
        func at(_ point: CGPoint) -> [Int] { pixel(Int(point.x * scale), Int(point.y * scale)) }
        /// The device pixels whose colour differs from `other`'s.
        func differing(from other: Picture) -> [(x: Int, y: Int)] {
            stride(from: 0, to: bytes.count, by: 4).compactMap { i in
                bytes[i..<i + 3] == other.bytes[i..<i + 3] ? nil : (x: (i / 4) % width, y: (i / 4) / width)
            }
        }
    }
}
#endif
