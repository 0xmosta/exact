// A box's border as the web paints it, on both Apple platforms (LLP 1053
// G2): each side in its own colour, over the area between the border box's
// curve and the padding box's, with the corners joined where Chrome joins
// them. The iOS layer keeps the uniform case (`applyBoxLayer`); everything
// else — sides that differ in colour or width, over square or rounded
// corners — draws here. Coordinates are the view's own, y down.
//
// The join: each side owns the quadrilateral from its two outer corners to
// its two inner corners, so the colour boundary at a corner is the line from
// the border box's corner to the padding box's — at an angle set by the two
// adjacent widths (CSS Backgrounds 3 §5.5; Chromium's
// `BoxBorderPainter::ClipBorderSidePolygon`). Where the padding box's corner
// is itself rounded, the line runs on to the chord of that inner curve, so
// the quadrilateral covers all of the corner's border. Sides that share a
// colour are one clip, so no seam shows where they meet.
import CoreGraphics
import QuartzCore

extension CACornerMask {
    /// The four corners in the order `BorderPaint` takes radii
    package static let each: [CACornerMask] = [.layerMinXMinYCorner, .layerMaxXMinYCorner, .layerMaxXMaxYCorner, .layerMinXMaxYCorner]
}

package enum BorderPaint {
    /// The outline `layer`'s radius clips to: its bounds with `cornerRadius`
    /// on the corners of `maskedCorners`, along its `cornerCurve`, the radius
    /// held to half the shorter side as Core Animation holds it.
    package static func radiusOutline(of layer: CALayer) -> CGPath {
        let rect = layer.bounds
        let r = min(layer.cornerRadius, min(rect.width, rect.height) / 2)
        if layer.cornerCurve == .continuous { return continuousOutline(rect, radius: r, corners: layer.maskedCorners) }
        return roundedRect(rect, CACornerMask.each.map { layer.maskedCorners.contains($0) ? CGSize(width: r, height: r) : .zero })
    }

    /// `rect` with Core Animation's continuous corners (`cornerCurve =
    /// .continuous`) of `radius` on `corners` and the others square, as
    /// measured against its drawing on iOS 27 (`BoxLayerIOSTests`). Each
    /// corner is UIKit's three cubic segments reaching 1.528665 radii along
    /// each side (LLP 1077 D1). Along a side shorter than twice that, it
    /// reaches half the side, and only the control points of the segment that
    /// leaves that side move, toward the corner, in proportion. A square
    /// corner changes none of the others: Core Animation shapes them as though
    /// all four were rounded. UIKit's `UIBezierPath` instead bends a tight
    /// box's corners toward a circle, and the kernel's curve shrinks the radius.
    package static func continuousOutline(_ rect: CGRect, radius: CGFloat, corners: CACornerMask) -> CGPath {
        let r = min(radius, min(rect.width, rect.height) / 2)
        guard r > 0 else { return CGPath(rect: rect, transform: nil) }
        let path = CGMutablePath()
        // Clockwise from the top-left corner on screen: each corner, the way back along the side that reaches it, and
        // the way on along the side that leaves it
        let turns: [(CACornerMask, CGPoint, CGVector, CGVector)] = [
            (.layerMinXMinYCorner, CGPoint(x: rect.minX, y: rect.minY), CGVector(dx: 0, dy: 1), CGVector(dx: 1, dy: 0)),
            (.layerMaxXMinYCorner, CGPoint(x: rect.maxX, y: rect.minY), CGVector(dx: -1, dy: 0), CGVector(dx: 0, dy: 1)),
            (.layerMaxXMaxYCorner, CGPoint(x: rect.maxX, y: rect.maxY), CGVector(dx: 0, dy: -1), CGVector(dx: -1, dy: 0)),
            (.layerMinXMaxYCorner, CGPoint(x: rect.minX, y: rect.maxY), CGVector(dx: 1, dy: 0), CGVector(dx: 0, dy: -1)),
        ]
        for (i, (corner, at, back, on)) in turns.enumerated() {
            // A point `a` radii back along the side that reaches the corner and `b` on along the one that leaves it
            func point(_ a: CGFloat, _ b: CGFloat) -> CGPoint {
                CGPoint(x: at.x + (back.dx * a + on.dx * b) * r, y: at.y + (back.dy * a + on.dy * b) * r)
            }
            guard corners.contains(corner) else {
                if i == 0 { path.move(to: at) } else { path.addLine(to: at) }
                continue
            }
            // How far along each side the corner reaches, in radii, and its first segment's control points there
            func reach(_ side: CGFloat) -> (CGFloat, CGFloat, CGFloat) {
                let s = min(continuousReach, side / 2 / r), t = (s - 1) / (continuousReach - 1)
                return (s, 0.96 + (1.088492 - 0.96) * t, 0.82 + (0.868406 - 0.82) * t)
            }
            let (backSide, onSide) = i % 2 == 0 ? (rect.height, rect.width) : (rect.width, rect.height)
            let (s, c1, c2) = reach(backSide), (s2, d1, d2) = reach(onSide)
            if i == 0 { path.move(to: point(s, 0)) } else { path.addLine(to: point(s, 0)) }
            path.addCurve(to: point(0.631494, 0.074911), control1: point(c1, 0), control2: point(c2, 0))
            path.addCurve(to: point(0.074911, 0.631494), control1: point(0.372824, 0.169060), control2: point(0.169060, 0.372824))
            path.addCurve(to: point(0, s2), control1: point(0, d2), control2: point(0, d1))
        }
        path.closeSubpath()
        return path
    }

    /// How far UIKit's continuous corner reaches along each side, in radii
    private static let continuousReach: CGFloat = 1.528665

    private static let cornerKeys = [
        "border_radius_top_left",
        "border_radius_top_right",
        "border_radius_bottom_right",
        "border_radius_bottom_left",
    ]

    /// Whether `style` states any corner radius.
    package static func hasRadius(_ style: NodeStyle) -> Bool {
        style["border_radius"] != nil || cornerKeys.contains { style[$0] != nil }
    }

    /// Whether corner radii or corner shape changed between two style rows.
    package static func cornersChanged(from old: NodeStyle, to new: NodeStyle) -> Bool {
        old["border_radius"] != new["border_radius"] || old["corner_shape"] != new["corner_shape"]
            || cornerKeys.contains { old[$0] != new[$0] }
    }

    /// Percentages use the border box's width and height independently.
    package static func radii(_ style: NodeStyle, in rect: CGRect, inset: CGFloat = 0) -> [CGSize] {
        let fallback = style["border_radius"]
        let wBasis = rect.width + 2 * inset
        let hBasis = rect.height + 2 * inset
        return cornerKeys.map { key in
            let value = style[key] ?? fallback
            let w = max(0, (value?.length(basis: wBasis) ?? 0) - inset)
            let h = max(0, (value?.length(basis: hBasis) ?? 0) - inset)
            return CGSize(width: w, height: h)
        }
    }

    /// A private material/media layer owns its mask. Keep the circular fast
    /// path; percentages on non-square boxes need the resolved elliptical path.
    @discardableResult
    package static func clip(_ layer: CALayer, in rect: CGRect, radii: [CGSize]) -> CGFloat {
        let corners = reduced(radii, in: rect)
        let first = corners[0]
        let circular = first.width == first.height && corners.allSatisfy { $0 == first }
        let radius = circular ? first.width : 0
        layer.cornerRadius = radius
        layer.masksToBounds = true
        layer.mask = circular ? nil : ClipPath.mask(roundedRect(rect, corners))
        return radius
    }

    /// The outline `clip` masks with: nil when the radius says it.
    static func uncircular(in rect: CGRect, radii: [CGSize]) -> CGPath? {
        let corners = reduced(radii, in: rect)
        let first = corners[0]
        return first.width == first.height && corners.allSatisfy({ $0 == first }) ? nil : roundedRect(rect, corners)
    }

    /// Stroke centerline path for an authored `:focus-visible outline` at `outset`
    /// (`outline-offset + outline-width / 2`) outside `bounds` (negative moves inward).
    /// When `minSide > 0` (stroke centerline calls pass `width`), each axis clamps
    /// independently so negative offsets never collapse the stroke (CSS UI 4 §3.4).
    /// Square corners remain square; rounded corners expand/contract concentrically.
    package static func outlinePath(style: NodeStyle, in bounds: CGRect, outset: CGFloat, minSide: CGFloat = 0) -> CGPath? {
        let rw = max(minSide, bounds.width + 2 * outset)
        let rh = max(minSide, bounds.height + 2 * outset)
        guard rw > 0, rh > 0 else { return nil }
        let rect = CGRect(x: bounds.midX - rw / 2, y: bounds.midY - rh / 2, width: rw, height: rh)
        let gx = (rw - bounds.width) / 2
        let gy = (rh - bounds.height) / 2
        let base = reduced(radii(style, in: bounds), in: bounds)
        let corners = reduced(base.map { r in
            (r.width > 0 && r.height > 0)
                ? CGSize(width: max(0, r.width + gx), height: max(0, r.height + gy))
                : .zero
        }, in: rect)
        return roundedRect(rect, corners, shape: CornerShape(style["corner_shape"]))
    }

    /// A replaced element's content edge: reduce at the border edge first,
    /// remove each adjacent border/padding inset from that corner, then
    /// reduce again in the content box, as `paint` reduces the padding
    /// edge's in the padding box. So the content meets the border's inner
    /// curve, as in Chrome, which reduces both inner curves.
    static package func contentRadii(_ radii: [CGSize], outer: CGRect, inner: CGRect) -> [CGSize] {
        let r = reduced(radii, in: outer)
        let left = inner.minX - outer.minX, right = outer.maxX - inner.maxX
        let top = inner.minY - outer.minY, bottom = outer.maxY - inner.maxY
        return reduced(zip(r, [CGSize(width: left, height: top), CGSize(width: right, height: top),
                               CGSize(width: right, height: bottom), CGSize(width: left, height: bottom)])
            .map { CGSize(width: max(0, $0.width - $1.width), height: max(0, $0.height - $1.height)) }, in: inner)
    }

    /// Circle-to-cubic control distance for a quarter arc.
    private static let kappa: CGFloat = 0.5522847498

    /// CSS's radius reduction: every corner scaled by the one factor that
    /// keeps two neighbours from overlapping an edge. `radii` are top-left,
    /// top-right, bottom-right, bottom-left, as (horizontal, vertical).
    package static func reduced(_ radii: [CGSize], in rect: CGRect) -> [CGSize] {
        let rw = max(0, rect.width)
        let rh = max(0, rect.height)
        var factor: CGFloat = 1
        let s0 = radii[0].width + radii[1].width
        if s0 > 0 { factor = min(factor, rw / s0) }
        let s1 = radii[3].width + radii[2].width
        if s1 > 0 { factor = min(factor, rw / s1) }
        let s2 = radii[0].height + radii[3].height
        if s2 > 0 { factor = min(factor, rh / s2) }
        let s3 = radii[1].height + radii[2].height
        if s3 > 0 { factor = min(factor, rh / s3) }
        return radii.map { CGSize(width: max(0, $0.width * factor), height: max(0, $0.height * factor)) }
    }

    /// A rectangle with an elliptical radius per corner, clockwise on screen;
    /// with a `corner-shape`, the kernel's outline (LLP 1077 D1).
    package static func roundedRect(_ r: CGRect, _ radii: [CGSize], shape: CornerShape? = nil) -> CGMutablePath {
        if let shape { return shape.outline(r, radii) }
        let p = CGMutablePath()
        let (tl, tr, br, bl) = (radii[0], radii[1], radii[2], radii[3])
        let k = kappa
        p.move(to: CGPoint(x: r.minX + tl.width, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX - tr.width, y: r.minY))
        p.addCurve(to: CGPoint(x: r.maxX, y: r.minY + tr.height),
                   control1: CGPoint(x: r.maxX - tr.width * (1 - k), y: r.minY),
                   control2: CGPoint(x: r.maxX, y: r.minY + tr.height * (1 - k)))
        p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - br.height))
        p.addCurve(to: CGPoint(x: r.maxX - br.width, y: r.maxY),
                   control1: CGPoint(x: r.maxX, y: r.maxY - br.height * (1 - k)),
                   control2: CGPoint(x: r.maxX - br.width * (1 - k), y: r.maxY))
        p.addLine(to: CGPoint(x: r.minX + bl.width, y: r.maxY))
        p.addCurve(to: CGPoint(x: r.minX, y: r.maxY - bl.height),
                   control1: CGPoint(x: r.minX + bl.width * (1 - k), y: r.maxY),
                   control2: CGPoint(x: r.minX, y: r.maxY - bl.height * (1 - k)))
        p.addLine(to: CGPoint(x: r.minX, y: r.minY + tl.height))
        p.addCurve(to: CGPoint(x: r.minX + tl.width, y: r.minY),
                   control1: CGPoint(x: r.minX, y: r.minY + tl.height * (1 - k)),
                   control2: CGPoint(x: r.minX + tl.width * (1 - k), y: r.minY))
        p.closeSubpath()
        return p
    }

    /// Paint `box`'s border. `widths` and `colors` are top, right, bottom,
    /// left; `radii` the authored corner radii (top-left, top-right,
    /// bottom-right, bottom-left), reduced here as CSS reduces them.
    static func paint(_ ctx: CGContext, box: CGRect, widths: [CGFloat], colors: [CGColor], radii: [CGSize], styles: [String] = Array(repeating: "solid", count: 4), shape: CornerShape? = nil) {
        let w = widths.map { max(0, $0) }
        guard w.contains(where: { $0 > 0 }), box.width > 0, box.height > 0 else { return }
        let outer = reduced(radii, in: box)
        let inner = CGRect(x: box.minX + w[3], y: box.minY + w[0],
                           width: max(0, box.width - w[3] - w[1]), height: max(0, box.height - w[0] - w[2]))
        // The padding box's radii: each outer radius less the adjacent widths.
        let innerRadii = reduced([
            CGSize(width: outer[0].width - w[3], height: outer[0].height - w[0]),
            CGSize(width: outer[1].width - w[1], height: outer[1].height - w[0]),
            CGSize(width: outer[2].width - w[1], height: outer[2].height - w[2]),
            CGSize(width: outer[3].width - w[3], height: outer[3].height - w[2]),
        ].map { CGSize(width: max(0, $0.width), height: max(0, $0.height)) }, in: inner)
        let ring = roundedRect(box, outer, shape: shape)
        ring.addPath(roundedRect(inner, innerRadii, shape: shape))

        // Visible sides, grouped by colour.
        var groups: [(CGColor, [Int])] = []
        for side in 0..<4 where w[side] > 0 && colors[side].alpha > 0 && styles[side] != "dotted" && styles[side] != "dashed" {
            if let i = groups.firstIndex(where: { $0.0 == colors[side] }) { groups[i].1.append(side) }
            else { groups.append((colors[side], [side])) }
        }
        let sided = (0..<4).filter { w[$0] > 0 }
        if groups.count == 1, groups[0].1.count == sided.count {
            // One colour for every side that has width: no joins to draw.
            ctx.saveGState()
            ctx.addPath(ring); ctx.setFillColor(groups[0].0); ctx.fillPath(using: .evenOdd)
            ctx.restoreGState()
            return
        }
        let quads = sideQuads(box: box, inner: inner, innerRadii: innerRadii)
        for (color, sides) in groups {
            ctx.saveGState()
            for side in sides { ctx.addLines(between: quads[side]); ctx.closePath() }
            ctx.clip(using: .winding)
            ctx.addPath(ring); ctx.setFillColor(color); ctx.fillPath(using: .evenOdd)
            ctx.restoreGState()
        }
        for side in 0..<4 where w[side] > 0 && colors[side].alpha > 0 && (styles[side] == "dotted" || styles[side] == "dashed") {
            ctx.saveGState()
            ctx.addPath(ring); ctx.clip(using: .evenOdd)
            ctx.addLines(between: quads[side]); ctx.closePath(); ctx.clip()
            paintPattern(ctx, box: box, widths: w, outer: outer, innerRadii: innerRadii,
                         side: side, color: colors[side], style: styles[side], shape: shape)
            ctx.restoreGState()
        }
    }

    private static func bestGap(_ length: CGFloat, dash: CGFloat, gap: CGFloat, closed: Bool) -> CGFloat {
        let available = closed ? length : length + gap
        let low = max(1, floor(available / (dash + gap))), high = low + 1
        let a = (length - low * dash) / max(1, closed ? low : low - 1)
        let b = (length - high * dash) / max(1, closed ? high : high - 1)
        return b <= 0 || abs(a - gap) < abs(b - gap) ? a : b
    }

    private static func paintPattern(_ ctx: CGContext, box: CGRect, widths: [CGFloat], outer: [CGSize], innerRadii: [CGSize],
                                     side: Int, color: CGColor, style: String, shape: CornerShape?) {
        let width = widths[side]
        let curved = outer.contains { $0.width > 0 && $0.height > 0 }
        let mid = box.insetBy(left: widths[3] / 2, top: widths[0] / 2, right: widths[1] / 2, bottom: widths[2] / 2)
        let midRadii = reduced((0..<4).map { i in CGSize(width: (outer[i].width + innerRadii[i].width) / 2,
                                                          height: (outer[i].height + innerRadii[i].height) / 2) }, in: mid)
        let path = CGMutablePath()
        let length: CGFloat
        if curved {
            path.addPath(roundedRect(mid, midRadii, shape: shape))
            let straight = max(0, mid.width - midRadii[0].width - midRadii[1].width)
                + max(0, mid.width - midRadii[2].width - midRadii[3].width)
                + max(0, mid.height - midRadii[1].height - midRadii[2].height)
                + max(0, mid.height - midRadii[3].height - midRadii[0].height)
            let arcs = midRadii.reduce(CGFloat(0)) { sum, r in
                let a = r.width, b = r.height
                return sum + (a + b == 0 ? 0 : .pi / 4 * (3 * (a + b) - sqrt((3 * a + b) * (a + 3 * b))))
            }
            length = straight + arcs
        } else {
            let phase = style == "dotted" && width > 3 ? width / 2 : 0
            let thinDot = style == "dotted" && width <= 3
            let p: [CGPoint] = [CGPoint(x: thinDot ? box.maxX : box.minX + phase, y: box.minY + width / 2),
                                CGPoint(x: box.maxX - width / 2, y: thinDot ? box.maxY : box.minY + phase),
                                CGPoint(x: thinDot ? box.maxX : box.minX + phase, y: box.maxY - width / 2),
                                CGPoint(x: box.minX + width / 2, y: thinDot ? box.maxY : box.minY + phase)]
            let q: [CGPoint] = [CGPoint(x: thinDot ? box.minX : box.maxX + phase, y: p[0].y),
                                CGPoint(x: p[1].x, y: thinDot ? box.minY : box.maxY + phase),
                                CGPoint(x: thinDot ? box.minX : box.maxX + phase, y: p[2].y),
                                CGPoint(x: p[3].x, y: thinDot ? box.minY : box.maxY + phase)]
            path.move(to: p[side]); path.addLine(to: q[side])
            length = side % 2 == 0 ? abs(q[side].x - p[side].x) : abs(q[side].y - p[side].y)
        }
        let dotted = style == "dotted", round = dotted && width > 3
        var dash = round ? CGFloat(0.01) : dotted ? width : width * (width >= 3 ? 2 : 3)
        let nominalGap = dotted ? width : width * (width >= 3 ? 1 : 2)
        var gap = round ? bestGap(length, dash: width, gap: width, closed: curved) + width - dash
            : dotted ? nominalGap : bestGap(length, dash: dash, gap: nominalGap, closed: curved)
        if !round && length <= 2 * dash {
            dash = length; gap = 0
        } else if !round && length <= 2 * dash + nominalGap * (curved ? 2 : 1) {
            let scale = length / (2 * dash + nominalGap * (curved ? 2 : 1))
            dash *= scale; gap = nominalGap * scale
        }
        ctx.setStrokeColor(color)
        ctx.setLineWidth(width)
        ctx.setLineCap(round ? .round : .butt)
        ctx.setLineDash(phase: 0, lengths: gap > 0 ? [dash, max(0.01, gap)] : [])
        ctx.addPath(path); ctx.strokePath()
    }

    /// Each side's quadrilateral (top, right, bottom, left): outer corner,
    /// inner corner, inner corner, outer corner. Each corner's join line is
    /// pushed a point past both ends along itself, so the clip's own edge
    /// antialiasing never lands on the border's outer or inner edge.
    static func sideQuads(box: CGRect, inner: CGRect, innerRadii: [CGSize]) -> [[CGPoint]] {
        let outerCorners = [CGPoint(x: box.minX, y: box.minY), CGPoint(x: box.maxX, y: box.minY),
                            CGPoint(x: box.maxX, y: box.maxY), CGPoint(x: box.minX, y: box.maxY)]
        let innerCorners = [CGPoint(x: inner.minX, y: inner.minY), CGPoint(x: inner.maxX, y: inner.minY),
                            CGPoint(x: inner.maxX, y: inner.maxY), CGPoint(x: inner.minX, y: inner.maxY)]
        // Unit vectors from each inner corner along its two edges, inward.
        let along: [(CGPoint, CGPoint)] = [((1, 0), (0, 1)), ((-1, 0), (0, 1)), ((-1, 0), (0, -1)), ((1, 0), (0, -1))]
            .map { (CGPoint(x: $0.0.0, y: $0.0.1), CGPoint(x: $0.1.0, y: $0.1.1)) }
        var joins: [(CGPoint, CGPoint)] = []
        for c in 0..<4 {
            let o = outerCorners[c]
            var p = innerCorners[c]
            let r = innerRadii[c]
            if r.width > 0 || r.height > 0 {
                // The inner curve's chord, from its end on one edge to its end on the other.
                let a = CGPoint(x: p.x + along[c].0.x * r.width, y: p.y + along[c].0.y * r.width)
                let b = CGPoint(x: p.x + along[c].1.x * r.height, y: p.y + along[c].1.y * r.height)
                if let hit = intersection(o, p, a, b) { p = hit }
            }
            let dx = p.x - o.x, dy = p.y - o.y, len = (dx * dx + dy * dy).squareRoot()
            if len > 0 {
                let e: CGFloat = 1
                joins.append((CGPoint(x: o.x - dx / len * e, y: o.y - dy / len * e),
                              CGPoint(x: p.x + dx / len * e, y: p.y + dy / len * e)))
            } else {
                joins.append((o, p))
            }
        }
        return (0..<4).map { side in
            let (a, b) = (joins[side], joins[(side + 1) % 4])
            return [a.0, a.1, b.1, b.0]
        }
    }

    /// Where the line through `a`–`b` meets the line through `c`–`d`.
    static func intersection(_ a: CGPoint, _ b: CGPoint, _ c: CGPoint, _ d: CGPoint) -> CGPoint? {
        let r = CGPoint(x: b.x - a.x, y: b.y - a.y), s = CGPoint(x: d.x - c.x, y: d.y - c.y)
        let den = r.x * s.y - r.y * s.x
        guard abs(den) > 1e-9 else { return nil }
        let t = ((c.x - a.x) * s.y - (c.y - a.y) * s.x) / den
        return CGPoint(x: a.x + r.x * t, y: a.y + r.y * t)
    }
}
