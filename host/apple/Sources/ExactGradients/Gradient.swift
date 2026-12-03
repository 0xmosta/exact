// CSS `background-image` gradients (LLP 1066), shared by UIKit and AppKit.
// The host's Rust side sends the shape and stops (`style.rs` gradient_json),
// stops already expanded to mix as CSS's premultiplied ones do. Length and
// repeating stops cross as CSS and resolve through the kernel once the
// presenter knows the box; percentage-only placement is computed here.
import CExact
import ExactCore
import ExactKit
import CoreGraphics
import Foundation
import QuartzCore

struct Gradient: BoxGradient {
    enum Shape: Equatable {
        case angle(CGFloat)
        case corner(right: Bool, bottom: Bool)
        /// `at`: x%, xpx, y%, ypx. `extent`: closest-side, closest-corner,
        /// farthest-side, farthest-corner.
        case radial(circle: Bool, extent: Int, at: [CGFloat])
        /// `conic-gradient()` (LLP 1077 D5): `from` CSS degrees (0 up,
        /// clockwise), `at` x%, xpx, y%, ypx.
        case conic(from: CGFloat, at: [CGFloat])
    }
    enum Placement: Equatable {
        /// Stop 0 at the first point, stop 1 at the second.
        case axial(CGPoint, CGPoint)
        /// Stop 0 at the centre, stop 1 on the ellipse of these radii.
        case radial(CGPoint, CGSize)
        /// Stops around the centre, from this many CSS degrees.
        case conic(CGPoint, CGFloat)
    }

    private let css: String?
    /// The dark scheme's `css` where it interpolates otherwise.
    private let darkCss: String?
    /// The view's tint, light then dark: extended sRGB, unclipped, and alpha 0–1.
    private let tint: [[Float]]?
    private let resolvedPlacement: Placement?
    let shape: Shape
    private let light: [CGFloat]
    private let dark: [CGFloat]?
    /// Stops CSS interpolated outside sRGB (LLP 1100 D2): already dense, in
    /// extended linear sRGB with alpha 0–1.
    private let lightLinear: Bool
    private let darkLinear: Bool
    /// Whether the stops under an appearance are extended linear sRGB.
    func linear(dark: Bool) -> Bool { dark && self.dark != nil ? darkLinear : lightLinear }

    init?(_ value: BatchValue?, tint: PlatformColor? = nil) {
        guard case .object(let o)? = value else { return nil }
        self.tint = value?.namesTint == true ? SystemColor.tintPair(tint ?? SystemColor.appTint, extended: true)?.map { side in
            side.map { Float($0 / 255) }
        } : nil
        css = o["tint"]?.string ?? o["css"]?.string
        darkCss = o["tintDark"]?.string
        if let css {
            self.light = []; dark = nil; lightLinear = false; darkLinear = false
            shape = .angle(180); resolvedPlacement = nil
            guard !css.isEmpty else { return nil }
            return
        }
        guard let light = o["stops"]?.numbers, light.count >= 10, light.count % 5 == 0 else { return nil }
        if let p = o["line"]?.numbers, p.count == 4 {
            resolvedPlacement = .axial(CGPoint(x: p[0], y: p[1]), CGPoint(x: p[2], y: p[3]))
        } else if let p = o["ellipse"]?.numbers, p.count == 4 {
            resolvedPlacement = .radial(CGPoint(x: p[0], y: p[1]), CGSize(width: p[2], height: p[3]))
        } else if let p = o["arc"]?.numbers, p.count == 3 {
            resolvedPlacement = .conic(CGPoint(x: p[0], y: p[1]), CGFloat(p[2]))
        } else { resolvedPlacement = nil }
        if let deg = o["linear"]?.number {
            shape = .angle(CGFloat(deg))
        } else if let c = o["corner"]?.numbers, c.count == 2 {
            shape = .corner(right: c[0] != 0, bottom: c[1] != 0)
        } else if let r = o["radial"]?.numbers, r.count == 6 {
            shape = .radial(circle: r[0] != 0, extent: Int(r[1]), at: r[2...].map { CGFloat($0) })
        } else if let c = o["conic"]?.numbers, c.count == 5 {
            shape = .conic(from: CGFloat(c[0]), at: c[1...].map { CGFloat($0) })
        } else {
            return nil
        }
        self.light = light.map { CGFloat($0) }
        dark = o["dark"]?.numbers.map { $0.map { CGFloat($0) } }
        lightLinear = o["space"]?.string == "srgb-linear"
        darkLinear = o["darkSpace"]?.string == "srgb-linear"
    }

    /// Resolve in the kernel after the presenter knows the gradient box;
    /// `cycle`, one period of a repeating linear gradient (`exact_gradient_cycle`).
    private func resolved(in box: CGRect, dark: Bool, cycle: Bool = false) -> Gradient? {
        guard let css = dark ? darkCss ?? css : css else { return nil }
        let resolve = cycle ? exact_gradient_cycle : exact_gradient
        return Owner.shared.sync {
            let input = Array(css.utf8), w = Float(box.width), h = Float(box.height)
            let color = tint?[dark ? 1 : 0] ?? []
            return color.withUnsafeBufferPointer { c in
                let tint = color.isEmpty ? nil : c.baseAddress
                let n = resolve(input, input.count, w, h, dark ? 1 : 0, tint, nil, 0)
                guard n > 0 else { return nil }
                var bytes = [UInt8](repeating: 0, count: n)
                _ = resolve(input, input.count, w, h, dark ? 1 : 0, tint, &bytes, n)
                return bytes.withUnsafeBufferPointer {
                    var reader = BatchReader(bytes: $0)
                    return (try? reader.value()).flatMap { Gradient($0) }
                }
            }
        }
    }

    /// A `background-image`'s layers (LLP 1077 D5): one gradient's object,
    /// or an array of them, the first on top.
    static func layers(_ value: BatchValue?, tint: PlatformColor? = nil) -> [Gradient] {
        if let list = value?.array { return list.compactMap { Gradient($0, tint: tint) } }
        return Gradient(value, tint: tint).map { [$0] } ?? []
    }

    /// The gradient's alpha as pixels `size` points at `scale`, placed in
    /// the whole picture: a conic or repeating mask (LLP 1077 D2, D5), which Core
    /// Animation's gradient layer cannot say.
    func image(size: CGSize, scale: CGFloat, dark: Bool) -> CGImage? {
        let w = Int((size.width * scale).rounded(.up)), h = Int((size.height * scale).rounded(.up))
        guard w > 0, h > 0, let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                                 space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                                 bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        // y down, as the layer the mask sits on.
        ctx.translateBy(x: 0, y: CGFloat(h)); ctx.scaleBy(x: scale, y: -scale)
        let rect = CGRect(origin: .zero, size: size)
        paint(ctx, clip: CGPath(rect: rect, transform: nil), box: rect, dark: dark)
        return ctx.makeImage()
    }

    /// One period of a repeating linear gradient placed in `box`: its stops
    /// over the period, and the line in `box`'s space from the period's first
    /// stop to its last (#661). Nil for any other gradient, or a box with no
    /// extent along the line.
    func cycle(in box: CGRect, dark: Bool) -> (gradient: Gradient, start: CGPoint, end: CGPoint)? {
        guard isRepeatingLinear, let g = resolved(in: box, dark: dark, cycle: true),
              case .axial(let a, let b) = g.placement(in: box) else { return nil }
        return (g, a, b)
    }

    /// `repeating-linear-gradient()`, whose period a pattern can tile (#661).
    var isRepeatingLinear: Bool { css?.hasPrefix("repeating-linear-gradient(") == true }

    /// Conic geometry and repeated hard stops need the drawn painter;
    /// Core Animation's single ramp quantizes a hatch's stop boundaries.
    var needsDrawing: Bool {
        if case .conic = shape { return true }
        return isRepeatingLinear || css?.hasPrefix("conic-gradient(") == true
    }

    /// Locations 0–1 and their sRGB colours under an appearance. `dense`
    /// samples each stretch between two hues sixteen times: Core Animation
    /// mixes stops in a space of its own, not sRGB (measured against Chrome:
    /// red into blue a mean 5.5/255 off, three hues 12), and short sRGB
    /// steps leave it nothing to disagree about.
    func stops(dark isDark: Bool, dense: Bool = false) -> ([CGFloat], [CGColor]) {
        if css != nil { return resolved(in: CGRect(x: 0, y: 0, width: 100, height: 100), dark: isDark)?.stops(dark: isDark, dense: dense) ?? ([], []) }
        var s = isDark ? dark ?? light : light
        if linear(dark: isDark), let space = CGColorSpace(name: CGColorSpace.extendedLinearSRGB) {
            var locations: [CGFloat] = [], colors: [CGColor] = []
            for i in stride(from: 0, to: s.count, by: 5) {
                locations.append(s[i])
                colors.append(ColorRange.tagged(CGColor(colorSpace: space, components: Array(s[i + 1..<i + 5])) ?? CGColor(gray: 0, alpha: 0)))
            }
            return (locations, colors)
        }
        if dense {
            var out: [CGFloat] = []
            for i in stride(from: 0, to: s.count, by: 5) {
                out += s[i..<i + 5]
                guard i + 9 < s.count, s[i] < s[i + 5], s[i + 1..<i + 4] != s[i + 6..<i + 9] else { continue }
                for k in 1..<16 {
                    let t = CGFloat(k) / 16
                    out += (0..<5).map { s[i + $0] + (s[i + 5 + $0] - s[i + $0]) * t }
                }
            }
            s = out
        }
        var locations: [CGFloat] = [], colors: [CGColor] = []
        for i in stride(from: 0, to: s.count, by: 5) {
            locations.append(s[i])
            colors.append(CGColor(srgbRed: s[i + 1] / 255, green: s[i + 2] / 255, blue: s[i + 3] / 255, alpha: s[i + 4] / 255))
        }
        return (locations, colors)
    }

    /// Where the gradient falls for a padding box `box` (CSS's gradient box).
    func placement(in box: CGRect) -> Placement {
        if let resolvedPlacement {
            switch resolvedPlacement {
            case .axial(let a, let b): return .axial(CGPoint(x: a.x + box.minX, y: a.y + box.minY), CGPoint(x: b.x + box.minX, y: b.y + box.minY))
            case .radial(let c, let r): return .radial(CGPoint(x: c.x + box.minX, y: c.y + box.minY), r)
            case .conic(let c, let from): return .conic(CGPoint(x: c.x + box.minX, y: c.y + box.minY), from)
            }
        }
        let (w, h) = (max(box.width, 0), max(box.height, 0))
        switch shape {
        case .angle, .corner:
            var (sin, cos): (CGFloat, CGFloat)
            if case .angle(let deg) = shape {
                (sin, cos) = (Foundation.sin(deg * .pi / 180), Foundation.cos(deg * .pi / 180))
            } else if case .corner(let right, let bottom) = shape {
                // The 50% line joins the other two corners.
                let (x, y) = (right ? h : -h, bottom ? w : -w), n = hypot(x, y)
                (sin, cos) = n == 0 ? (0, 1) : (x / n, -y / n)
            } else {
                (sin, cos) = (0, 1)
            }
            let half = (w * abs(sin) + h * abs(cos)) / 2
            let (cx, cy) = (box.midX, box.midY)
            return .axial(CGPoint(x: cx - sin * half, y: cy + cos * half), CGPoint(x: cx + sin * half, y: cy - cos * half))
        case .conic(let from, let at):
            return .conic(CGPoint(x: box.minX + w * at[0] / 100 + at[1], y: box.minY + h * at[2] / 100 + at[3]), from)
        case .radial(let circle, let extent, let at):
            let c = CGPoint(x: box.minX + w * at[0] / 100 + at[1], y: box.minY + h * at[2] / 100 + at[3])
            let dx = [abs(c.x - box.minX), abs(box.minX + w - c.x)], dy = [abs(c.y - box.minY), abs(box.minY + h - c.y)]
            let near = CGSize(width: dx.min()!, height: dy.min()!), far = CGSize(width: dx.max()!, height: dy.max()!)
            let corners = dx.flatMap { x in dy.map { hypot(x, $0) } }
            let r: CGSize
            switch (circle, extent) {
            case (true, 0): let n = min(near.width, near.height); r = CGSize(width: n, height: n)
            case (true, 1): let n = corners.min()!; r = CGSize(width: n, height: n)
            case (true, 2): let n = max(far.width, far.height); r = CGSize(width: n, height: n)
            case (true, _): let n = corners.max()!; r = CGSize(width: n, height: n)
            case (false, 0): r = near
            case (false, 1): r = CGSize(width: near.width * 2.squareRoot(), height: near.height * 2.squareRoot())
            case (false, 2): r = far
            default: r = CGSize(width: far.width * 2.squareRoot(), height: far.height * 2.squareRoot())
            }
            return .radial(c, r)
        }
    }

    /// The colour a radial gradient with no area is everywhere (CSS).
    private func degenerate(_ p: Placement, dark: Bool) -> CGColor? {
        guard case .radial(_, let r) = p, r.width <= 0 || r.height <= 0 else { return nil }
        return stops(dark: dark).1.last
    }

    /// Paint inside `clip` (the border box's rounded outline), placed in
    /// `box`: over whatever was drawn before, under what is drawn after.
    func paint(_ ctx: CGContext, clip: CGPath, box: CGRect, dark: Bool, limit: String? = nil) {
        if let g = resolved(in: box, dark: dark) { g.paint(ctx, clip: clip, box: box, dark: dark, limit: limit); return }
        let place = placement(in: box)
        ctx.saveGState(); defer { ctx.restoreGState() }
        ctx.addPath(clip); ctx.clip()
        if let solid = degenerate(place, dark: dark) {
            ctx.setFillColor(solid); ctx.fill(clip.boundingBox); return
        }
        if case .conic(let c, let from) = place {
            paintConic(ctx, center: c, from: from, reach: clip.boundingBox, dark: dark)
            return
        }
        if case .axial(let a, let b) = place {
            paintAxial(ctx, start: a, end: b, dark: dark)
            return
        }
        guard case .radial(let c, let r) = place else { return }
        let (locations, colors) = stops(dark: dark)
        guard let g = CGGradient(colorsSpace: CGColorSpace(name: linear(dark: dark) ? CGColorSpace.extendedLinearSRGB : CGColorSpace.sRGB), colors: colors as CFArray, locations: locations) else { return }
        ctx.translateBy(x: c.x, y: c.y); ctx.scaleBy(x: r.width, y: r.height)
        ctx.drawRadialGradient(g, startCenter: .zero, startRadius: 0, endCenter: .zero, endRadius: 1, options: [.drawsAfterEndLocation])
    }

    /// The stops from `a` to `b`, extended past both, over the clip.
    func paintAxial(_ ctx: CGContext, start a: CGPoint, end b: CGPoint, dark: Bool) {
        let (locations, colors) = stops(dark: dark)
        let cuts = locations.indices.dropFirst().filter {
            locations[$0] == locations[$0 - 1] && locations[$0] > locations[0] && locations[$0] < locations.last!
        }
        if !cuts.isEmpty {
            paintAxialRuns(ctx, start: a, end: b, locations: locations, colors: colors, cuts: Array(cuts), dark: dark)
            return
        }
        guard let g = CGGradient(colorsSpace: CGColorSpace(name: linear(dark: dark) ? CGColorSpace.extendedLinearSRGB : CGColorSpace.sRGB), colors: colors as CFArray, locations: locations) else { return }
        ctx.drawLinearGradient(g, start: a, end: b, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }

    /// Core Graphics quantizes hard stops inside a ramp: an expanded hatch
    /// alternates narrow and wide stripes. Give each continuous run its own
    /// endpoints, where Core Graphics clips at the actual stop positions.
    ///
    /// Core Graphics shades each run over the whole clip, whatever the run's
    /// extent, so a repeating gradient costs the box's area once a stripe: a
    /// diagonal hatch over a phone's sheet held the main thread for over a
    /// second (#661). With more than eight runs the clip is cut into 32-pixel
    /// tiles on the device's pixel grid, and each tile makes the same calls
    /// for only the runs whose span along the gradient line crosses it. A run
    /// all transparent paints nothing and is left out. After
    /// appandflow/exact@b7c16ebe1.
    private func paintAxialRuns(_ ctx: CGContext, start a: CGPoint, end b: CGPoint, locations: [CGFloat], colors: [CGColor], cuts: [Int], dark: Bool) {
        let edges = [0] + cuts + [locations.count]
        let space = CGColorSpace(name: linear(dark: dark) ? CGColorSpace.extendedLinearSRGB : CGColorSpace.sRGB)
        func point(_ t: CGFloat) -> CGPoint { CGPoint(x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t) }
        var runs: [(low: CGFloat, high: CGFloat, gradient: CGGradient, options: CGGradientDrawingOptions)] = []
        for (first, end) in zip(edges, edges.dropFirst()) {
            let low = locations[first], high = locations[end - 1]
            guard high > low, colors[first..<end].contains(where: { $0.alpha > 0 }) else { continue }
            let positions = locations[first..<end].map { ($0 - low) / (high - low) }
            guard let gradient = CGGradient(colorsSpace: space, colors: Array(colors[first..<end]) as CFArray, locations: positions) else { continue }
            var options: CGGradientDrawingOptions = []
            if first == 0 { options.insert(.drawsBeforeStartLocation) }
            if end == locations.count { options.insert(.drawsAfterEndLocation) }
            runs.append((low, high, gradient, options))
        }
        func draw(_ run: (low: CGFloat, high: CGFloat, gradient: CGGradient, options: CGGradientDrawingOptions)) {
            ctx.drawLinearGradient(run.gradient, start: point(run.low), end: point(run.high), options: run.options)
        }
        let along = CGPoint(x: b.x - a.x, y: b.y - a.y), squared = along.x * along.x + along.y * along.y
        let reach = ctx.boundingBoxOfClipPath, device = ctx.userSpaceToDeviceSpaceTransform
        // A few runs shade faster over the whole clip than tile by tile; under
        // a rotated device grid the tiles would overlap and lay a translucent
        // run twice.
        guard runs.count > 8, squared > 0, !reach.isNull, !reach.isInfinite, device.b == 0, device.c == 0 else {
            runs.forEach(draw)
            return
        }
        let grid = ctx.convertToDeviceSpace(reach).integral, side: CGFloat = 32
        for y in stride(from: grid.minY, to: grid.maxY, by: side) {
            for x in stride(from: grid.minX, to: grid.maxX, by: side) {
                let tile = ctx.convertToUserSpace(CGRect(x: x, y: y, width: min(side, grid.maxX - x), height: min(side, grid.maxY - y)))
                let ts = [CGPoint(x: tile.minX, y: tile.minY), CGPoint(x: tile.maxX, y: tile.minY),
                          CGPoint(x: tile.minX, y: tile.maxY), CGPoint(x: tile.maxX, y: tile.maxY)]
                    .map { (($0.x - a.x) * along.x + ($0.y - a.y) * along.y) / squared }
                let low = ts.min()!, high = ts.max()!
                ctx.saveGState()
                ctx.clip(to: tile)
                for run in runs where (run.high >= low || run.options.contains(.drawsAfterEndLocation))
                    && (run.low <= high || run.options.contains(.drawsBeforeStartLocation)) {
                    draw(run)
                }
                ctx.restoreGState()
            }
        }
    }

    /// One non-empty angular interval `[t0, t1]` (in turns `0...1`) of a conic
    /// gradient, with RGBA components in the gradient's own color space.
    struct ConicSegment: Equatable {
        let t0: CGFloat
        let t1: CGFloat
        let r0: CGFloat, g0: CGFloat, b0: CGFloat, a0: CGFloat
        let r1: CGFloat, g1: CGFloat, b1: CGFloat, a1: CGFloat
        var isConstant: Bool { r0 == r1 && g0 == g1 && b0 == b1 && a0 == a1 }
    }

    /// Non-empty conic stop intervals covering `[0, 1]`, with adjacent equal
    /// constant slices merged (LLP 1077 D5, #3017).
    func conicSegments(dark isDark: Bool) -> [ConicSegment] {
        if css != nil {
            return resolved(in: CGRect(x: 0, y: 0, width: 100, height: 100), dark: isDark)?
                .conicSegments(dark: isDark) ?? []
        }
        let raw = isDark ? dark ?? light : light
        let count = raw.count / 5
        guard count > 0 else { return [] }
        let inv: CGFloat = linear(dark: isDark) ? 1 : (1 / 255)
        func stop(_ i: Int) -> (t: CGFloat, r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat) {
            let k = i * 5
            return (raw[k], raw[k + 1] * inv, raw[k + 2] * inv, raw[k + 3] * inv, raw[k + 4] * inv)
        }
        var segments: [ConicSegment] = []
        let first = stop(0)
        if first.t > 0 {
            let end = min(first.t, 1)
            if end > 0 {
                segments.append(ConicSegment(
                    t0: 0, t1: end,
                    r0: first.r, g0: first.g, b0: first.b, a0: first.a,
                    r1: first.r, g1: first.g, b1: first.b, a1: first.a
                ))
            }
        }
        for i in 0..<(count - 1) {
            let p0 = stop(i), p1 = stop(i + 1)
            let t0 = max(0, min(1, p0.t)), t1 = max(0, min(1, p1.t))
            guard t1 > t0 else { continue }
            let span = p1.t - p0.t
            let u0 = span > 0 ? (t0 - p0.t) / span : 0
            let u1 = span > 0 ? (t1 - p0.t) / span : 1
            segments.append(ConicSegment(
                t0: t0, t1: t1,
                r0: p0.r + (p1.r - p0.r) * u0, g0: p0.g + (p1.g - p0.g) * u0,
                b0: p0.b + (p1.b - p0.b) * u0, a0: p0.a + (p1.a - p0.a) * u0,
                r1: p0.r + (p1.r - p0.r) * u1, g1: p0.g + (p1.g - p0.g) * u1,
                b1: p0.b + (p1.b - p0.b) * u1, a1: p0.a + (p1.a - p0.a) * u1
            ))
        }
        let last = stop(count - 1)
        if last.t < 1 {
            let start = max(last.t, 0)
            if start < 1 {
                segments.append(ConicSegment(
                    t0: start, t1: 1,
                    r0: last.r, g0: last.g, b0: last.b, a0: last.a,
                    r1: last.r, g1: last.g, b1: last.b, a1: last.a
                ))
            }
        }
        if segments.isEmpty {
            segments.append(ConicSegment(
                t0: 0, t1: 1,
                r0: last.r, g0: last.g, b0: last.b, a0: last.a,
                r1: last.r, g1: last.g, b1: last.b, a1: last.a
            ))
        }
        var merged: [ConicSegment] = []
        merged.reserveCapacity(segments.count)
        for seg in segments {
            if let prev = merged.last, prev.isConstant, seg.isConstant,
               prev.r0 == seg.r0, prev.g0 == seg.g0, prev.b0 == seg.b0, prev.a0 == seg.a0 {
                merged[merged.count - 1] = ConicSegment(
                    t0: prev.t0, t1: seg.t1,
                    r0: prev.r0, g0: prev.g0, b0: prev.b0, a0: prev.a0,
                    r1: prev.r1, g1: prev.g1, b1: prev.b1, a1: prev.a1
                )
            } else {
                merged.append(seg)
            }
        }
        return merged
    }

    /// Paint a conic gradient by stop intervals: solid conics fill directly,
    /// constant hard-stop slices draw one circular sector each, and smooth
    /// intervals subdivide adaptively to sub-pixel width at the farthest
    /// corner (`#3017`). Non-antialiased `.copy` inside a transparency layer
    /// avoids internal seams and translucent double-blending while keeping the
    /// outer clip smooth.
    private func paintConic(_ ctx: CGContext, center c: CGPoint, from: CGFloat, reach: CGRect, dark: Bool) {
        guard !reach.isNull, !reach.isEmpty, reach.width > 0, reach.height > 0 else { return }
        let segments = conicSegments(dark: dark)
        guard let lastSeg = segments.last else { return }
        let isLinear = linear(dark: dark)
        guard let space = CGColorSpace(name: isLinear ? CGColorSpace.extendedLinearSRGB : CGColorSpace.sRGB) else { return }
        let tagHDR = isLinear && segments.contains {
            max($0.r0, $0.g0, $0.b0, $0.r1, $0.g1, $0.b1) > 1
                || min($0.r0, $0.g0, $0.b0, $0.r1, $0.g1, $0.b1) < 0
        }
        func setFill(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat) {
            if tagHDR {
                let color = ColorRange.tagged(
                    CGColor(colorSpace: space, components: [r, g, b, a]) ?? CGColor(gray: 0, alpha: 0)
                )
                ctx.setFillColor(color)
            } else {
                var comps = (r, g, b, a)
                withUnsafePointer(to: &comps) {
                    $0.withMemoryRebound(to: CGFloat.self, capacity: 4) { ctx.setFillColor($0) }
                }
            }
        }
        if segments.count == 1, lastSeg.isConstant {
            if !tagHDR { ctx.setFillColorSpace(space) }
            setFill(lastSeg.r0, lastSeg.g0, lastSeg.b0, lastSeg.a0)
            ctx.fill(reach)
            return
        }
        let rReach = max(
            max(hypot(reach.minX - c.x, reach.minY - c.y), hypot(reach.maxX - c.x, reach.minY - c.y)),
            max(hypot(reach.minX - c.x, reach.maxY - c.y), hypot(reach.maxX - c.x, reach.maxY - c.y))
        )
        let ctm = ctx.userSpaceToDeviceSpaceTransform
        let scale = max(hypot(ctm.a, ctm.b), hypot(ctm.c, ctm.d), 1)
        let fullWedges = min(1800, max(64, Int(ceil(2 * .pi * rReach * scale))))
        // Margin covers both rounding and chord sagitta (`1 / cos(pi / 64) ≈ 1.0012`).
        let r = rReach * 1.01 + 2
        ctx.beginTransparencyLayer(auxiliaryInfo: nil)
        ctx.setShouldAntialias(false)
        ctx.setBlendMode(.copy)
        if !tagHDR { ctx.setFillColorSpace(space) }
        defer { ctx.setBlendMode(.normal); ctx.setShouldAntialias(true); ctx.endTransparencyLayer() }
        // Base-fill with the last non-empty segment's end color so no rounding crack
        // shows at the center or 0°/360° seam.
        setFill(lastSeg.r1, lastSeg.g1, lastSeg.b1, lastSeg.a1)
        ctx.fill(reach)
        let maxEnd = (from + 360) * .pi / 180 - .pi / 2
        let slicePad = min(0.5 / max(rReach * scale, 1), 0.001)
        func point(_ t: CGFloat) -> CGPoint {
            let a = (from + 360 * t) * .pi / 180
            return CGPoint(x: c.x + r * Foundation.sin(a), y: c.y - r * Foundation.cos(a))
        }
        for (index, seg) in segments.enumerated() {
            let isLast = index == segments.count - 1
            if seg.isConstant {
                let a0 = (from + 360 * seg.t0) * .pi / 180 - .pi / 2
                let a1 = (from + 360 * seg.t1) * .pi / 180 - .pi / 2
                let endAngle = isLast ? a1 : min(a1 + slicePad, maxEnd)
                setFill(seg.r0, seg.g0, seg.b0, seg.a0)
                ctx.move(to: c)
                ctx.addArc(center: c, radius: r, startAngle: a0, endAngle: endAngle, clockwise: false)
                ctx.closePath()
                ctx.fillPath()
            } else {
                let span = seg.t1 - seg.t0
                let steps = max(1, Int(ceil(span * CGFloat(fullWedges))))
                let half = 0.5 * span / CGFloat(steps)
                for i in 0..<steps {
                    let u0 = CGFloat(i) / CGFloat(steps)
                    let u1 = CGFloat(i + 1) / CGFloat(steps)
                    let mid = (u0 + u1) * 0.5
                    setFill(
                        seg.r0 + (seg.r1 - seg.r0) * mid,
                        seg.g0 + (seg.g1 - seg.g0) * mid,
                        seg.b0 + (seg.b1 - seg.b0) * mid,
                        seg.a0 + (seg.a1 - seg.a0) * mid
                    )
                    let wt0 = seg.t0 + span * u0
                    let wt1 = seg.t0 + span * u1
                    let s0 = i == 0 ? seg.t0 : max(seg.t0, wt0 - half)
                    let s1 = (isLast && i == steps - 1) ? seg.t1 : min(1, wt1 + half)
                    ctx.move(to: c)
                    ctx.addLine(to: point(s0))
                    ctx.addLine(to: point(s1))
                    ctx.closePath()
                    ctx.fillPath()
                }
            }
        }
    }

    /// A gradient layer covering `bounds`, placed in `box` (same space).
    func apply(_ layer: CAGradientLayer, bounds: CGRect, box: CGRect, dark: Bool, limit: String? = nil, stops made: ([CGFloat], [CGColor])? = nil) {
        if let g = resolved(in: box, dark: dark) { g.apply(layer, bounds: bounds, box: box, dark: dark, limit: limit); return }
        let place = placement(in: box)
        var (locations, colors) = made ?? stops(dark: dark, dense: true)
        let unit = { (p: CGPoint) in
            CGPoint(x: bounds.width > 0 ? (p.x - bounds.minX) / bounds.width : 0, y: bounds.height > 0 ? (p.y - bounds.minY) / bounds.height : 0)
        }
        var type = CAGradientLayerType.axial, start = CGPoint(x: 0.5, y: 0), end = CGPoint(x: 0.5, y: 1)
        if let solid = degenerate(place, dark: dark) {
            (locations, colors) = ([0, 1], [solid, solid])
        } else if case .axial(let a, let b) = place {
            // Core Animation draws its bands perpendicular to the line in the
            // unit square, which a box that is not square skews. Aim the unit
            // line along S·d instead (S the box's scale, d the CSS direction)
            // and size it so the end band still passes through `b`.
            let (dx, dy) = (b.x - a.x, b.y - a.y), length = hypot(dx, dy)
            let sd = CGPoint(x: bounds.width * dx / max(length, .ulpOfOne), y: bounds.height * dy / max(length, .ulpOfOne))
            let k = length / max(sd.x * sd.x + sd.y * sd.y, .ulpOfOne)
            start = unit(a)
            end = CGPoint(x: start.x + k * sd.x, y: start.y + k * sd.y)
        } else if case .radial(let c, let r) = place {
            type = .radial
            (start, end) = (unit(c), unit(CGPoint(x: c.x + r.width, y: c.y + r.height)))
        }
        if layer.type != type { layer.type = type }
        if layer.startPoint != start { layer.startPoint = start }
        if layer.endPoint != end { layer.endPoint = end }
        let numbers = locations.map { NSNumber(value: Double($0)) }
        if layer.locations != numbers { layer.locations = numbers }
        if (layer.colors as? [CGColor]) != colors { layer.colors = colors }
        layer.applyColorRange(limit: limit)
    }
}
