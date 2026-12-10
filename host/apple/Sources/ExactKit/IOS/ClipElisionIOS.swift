// A rounded overflow clip that clips nothing is held off (LLP 1171 D26).
// Core Animation renders a layer whose `masksToBounds` and `cornerRadius` clip
// sublayers offscreen, with all it holds, in every frame it composites it (the
// render inventory's `corner`). A card that pads its content clips nothing its
// own background does not already round. While all the clip holds paints
// inside the clip's rounded rectangle, less a device pixel where the corners
// curve, the clip is off. The box keeps its radius, so its background and
// border are rounded as before, its border is still over the children, and
// what they paint is unchanged; only the box's own curved edge differs, now
// anti-aliased once rather than again by the clip.
//
// Where a child reaches a corner the clip moves down to it, one level, when
// nothing else paints under that corner: the box paints nothing of its own and
// no other child enters the corner. The child takes the corner's radius on its
// own layer, which rounds a background or an image's picture with no offscreen
// pass, or as a clip of its own over the content it holds. Over the box's own
// paint the child's curved edge would be a second anti-aliased edge over the
// box's, and the box's colour would show around it, so there the box keeps
// its clip.
//
// Two things hold the decision: the clip layer's `masksToBounds`, and the
// box's record of which children hold which corners (`heldCorners`), which the
// children read, with the radius and curve of the box's corner record
// (`cornerLayer`), each time they paint. Whatever sets the clip from the style (`clipsItself`) puts it
// back on, which is always safe.
//
// The rule reads the layers as they stand just before Core Animation commits
// (`ClipSettles`), and keeps the clip wherever it cannot know where paint will
// land: a native view, a scroller, a shadow, an outline, a filter, a material,
// a box drawn past its frame, a layout transition, a flight, and an animation
// whose extent it cannot bound. Any change under the box (a frame, a
// transform, a style, a sublayer, a text raster, an animation the host plays)
// puts the clip back at once (`roundedClipChanged`), so no commit shows paint
// the clip would have cut, and the box is settled again before the next
// commit.
#if os(iOS) || os(tvOS)
import UIKit

/// The corners of a parent's rounded clip a child holds on its own layer,
/// with the parent's radius and curve, and whether the child clips what it
/// holds.
struct LentCorners: Equatable {
    let radius: CGFloat
    let corners: CACornerMask
    let curve: CALayerCornerCurve
    let clips: Bool
}

/// What a box's record keeps of a child that holds its corners.
struct CornerHold: Equatable {
    let corners: CACornerMask
    let clips: Bool
}

extension NodeView {
    /// The layer a rounded clip takes and the corners it cuts, where the box
    /// clips both axes with the radius its corner record says
    /// (`radiusRoundsCorners`): its own layer, or its clip box under a shadow
    /// or focus outline. Nil where the clip is a mask, or something else draws
    /// or moves the box.
    private var roundedClip: (layer: CALayer, interior: RoundedInterior)? {
        guard overflowClips, !clipsOneAxis, (overflowFlags & 12) == 0, scroll == nil, scrollView == nil, !groupedOwner,
              overlay == nil, surface == nil, flightLook == nil, !hasBoxFilter, clipPath == nil, style["mask_image"] == nil,
              materialView == nil, vibrancyView == nil, glassGroupView == nil, kind != "canvas", !drawsPaint,
              style["backdrop_filter"] == nil, reach == .zero, cover == .zero, boxExtension == nil,
              // A box's own picture (a paragraph drawn without a raster) is rounded only by a clip
              layer.contents == nil else { return nil }
        let clip = cornerLayer
        guard clip.boxMask == nil, radiusRoundsCorners() else { return nil }
        let scale = max(1, window?.screen.scale ?? traitCollection.displayScale)
        return RoundedInterior(clip: clip, margin: 1 / scale).map { (clip, $0) }
    }

    /// The clip on, as the style sets it and with no child holding its
    /// corners, or off.
    private func setClip(off: Bool) {
        if !off { giveCornersBack() }
        // A layout transition's surface clips the box at the surface's size meanwhile (`clipSurface`)
        guard surface?.clippedSelf != true else { return }
        if let box = clipBox {
            if box.clipsToBounds == off { box.clipsToBounds = !off }
        } else {
            let on = !off && clipsItself
            if clipsToBounds != on { clipsToBounds = on }
        }
    }

    /// Something under the box, or the box itself, changed: the clip is back
    /// on at once and the box settles before Core Animation's next commit.
    func roundedClipChanged() {
        setClip(off: false)
        presenter?.clipSettles.owe(self)
    }

    /// A style was applied: the box is watched for a rounded clip while it
    /// clips both axes and rounds a corner, and it and each watched box above
    /// it settle again, since a style can change what paints where.
    func roundedClipStyled() {
        guard let p = presenter else { return }
        let key = ObjectIdentifier(self)
        if overflowClips && !clipsOneAxis && BorderPaint.cornersChanged(from: [:], to: style) {
            p.roundedClips.insert(key)
        } else if p.roundedClips.remove(key) != nil {
            setClip(off: false)
        }
        if !p.roundedClips.isEmpty { overflowClipGeometryChanged(oneAxis: false) }
    }

    /// The box is no longer watched: its clip is back on.
    func forgetRoundedClip() {
        guard let p = presenter, p.roundedClips.remove(ObjectIdentifier(self)) != nil else { return }
        setClip(off: false)
    }

    /// The corner record's corners (`cornerLayer`), where the box clips, to tell when `applyBoxLayer` changes them.
    var clipCorners: [CGFloat]? {
        guard overflowClips else { return nil }
        let clip = cornerLayer
        return [clip.cornerRadius, CGFloat(clip.maskedCorners.rawValue), clip.cornerCurve == .continuous ? 1 : 0]
    }

    /// The clip layer's corners changed: a watched box settles again.
    func roundedClipCornersChanged() {
        if presenter?.roundedClips.contains(ObjectIdentifier(self)) == true { roundedClipChanged() }
    }

    /// Paint this box holds came or moved (a paragraph's pixels, a flat box,
    /// its own picture): a rounded clip held off above may now cut it.
    func paintMoved() {
        if presenter?.roundedClips.isEmpty == false { overflowClipGeometryChanged(oneAxis: false) }
    }

    /// Off where all the clip holds paints inside its corners, or where the
    /// children that reach them can hold them; else on, then settled again
    /// when an animation that kept it on ends.
    func settleRoundedClip() {
        guard let p = presenter, p.roundedClips.contains(ObjectIdentifier(self)), let (clip, interior) = roundedClip else {
            setClip(off: false)
            return
        }
        var walk = PaintWalk(clip: clip, interior: interior)
        // The box's own fill, gradients, inset shadow and border are drawn inside its rounded border box
        let own: [CALayer?] = clipBox == nil ? [boxFill, boxGradient, boxPattern, insetCaster, boxBorder, extras?.lentFill] : []
        let known = walk.known(layer) && walk.known(clip)
        if known, (clip.sublayers ?? []).allSatisfy({ sub in own.contains { $0 === sub } || walk.inside(sub) }) {
            giveCornersBack()
            setClip(off: true)
            return
        }
        if known, let takers = cornerTakers(clip, interior) {
            holdCorners(takers)
            // A child that drew a part as it took its corners put the clip back: it settles again
            if extras?.heldCorners == takers { setClip(off: true) }
            return
        }
        setClip(off: false)
        // One retry at a time, for the animation that ends last
        if let after = walk.retryAfter, extras?.clipRetryOwed != true {
            more.clipRetryOwed = true
            DispatchQueue.main.asyncAfter(deadline: .now() + after) { [weak self] in
                guard let self else { return }
                extras?.clipRetryOwed = false
                if presenter === p, p.roundedClips.contains(ObjectIdentifier(self)) { p.clipSettles.owe(self) }
            }
        }
    }

    /// The children that can hold the clip's corners in its place, by node
    /// id, each with the corners it meets, or nil where some paint past the
    /// clip's interior cannot be held so: the box paints nothing of its own;
    /// each child that reaches past the interior starts at the corners it
    /// reaches, paints only inside its own box, does not move, is the only
    /// paint in those corners, and can take a radius (`canTakeCorners`).
    private func cornerTakers(_ clip: CALayer, _ interior: RoundedInterior) -> [UInt32: CornerHold]? {
        // A filter draws its box's subtree with `render(in:)`, which rounds every corner of a radius whatever
        // `maskedCorners` says
        guard clip === layer, paintsNothingOfItsOwn, presenter?.boxFilters?.filtered(above: self) != true else { return nil }
        var takers: [UInt32: CornerHold] = [:], taken: CACornerMask = []
        for sub in clip.sublayers ?? [] {
            var walk = PaintWalk(clip: clip, interior: interior)
            if walk.inside(sub) { continue }
            let child = (sub as? NodeLayer)?.node
            let leaf = child == nil ? presenter?.flats.leaf(drawnAs: sub) : nil
            guard let taker = child?.id ?? leaf?.id, child?.canTakeCorners ?? leaf!.canTakeCorners,
                  PaintWalk.still(sub), CATransform3DIsIdentity(sub.transform) else { return nil }
            let frame = sub.frame, corners = interior.corners(startingAt: frame)
            guard !corners.isEmpty, corners.isDisjoint(with: taken), interior.reach <= min(frame.width, frame.height) / 2 + 0.01,
                  interior.except(corners).holds(frame) else { return nil }
            var inOwnBox = PaintWalk(clip: clip, interior: RoundedInterior(box: frame, reach: 0, corners: [], margin: 0))
            guard inOwnBox.inside(sub) else { return nil }
            // An image's picture takes the radius itself; anything else the child holds that reaches a corner needs
            // the child to clip it
            var held = PaintWalk(clip: clip, interior: interior)
            let picture = child?.kind == "image" ? child?.imageLayer : nil
            let clips = sub.contents != nil || !(sub.sublayers ?? []).allSatisfy { $0 === picture || held.inside($0) }
            taken.formUnion(corners)
            takers[taker] = CornerHold(corners: corners, clips: clips)
        }
        return takers
    }

    /// The record names `takers`, and each child whose corners change paints again.
    private func holdCorners(_ takers: [UInt32: CornerHold]) {
        let before = extras?.heldCorners ?? [:]
        guard before != takers else { return }
        more.heldCorners = takers
        for id in Set(before.keys).union(takers.keys) where before[id] != takers[id] { cornersChanged(of: id) }
    }

    /// No child holds the clip's corners.
    private func giveCornersBack() {
        if extras?.heldCorners.isEmpty == false { holdCorners([:]) }
    }

    /// Child `id`, a view or a flat box, paints with the corners it holds now.
    private func cornersChanged(of id: UInt32) {
        if let child = presenter?.views[id], child.parentNode === self { child.paintHeldCorners() } else { presenter?.flats.paintCorners(of: id) }
    }

    /// The corners of this box's rounded clip that child `id` holds, with the
    /// radius and curve of the box's corner record (`cornerLayer`).
    func cornersHeld(by id: UInt32) -> LentCorners? {
        guard let hold = extras?.heldCorners[id] else { return nil }
        return LentCorners(radius: cornerLayer.cornerRadius, corners: hold.corners, curve: cornerLayer.cornerCurve, clips: hold.clips)
    }

    /// The corners this box holds for its parent, or nil.
    var heldCorners: LentCorners? { parentNode?.cornersHeld(by: id) }

    /// The box's corners as its parent's record names them now. Only its
    /// corners change: a box that can take corners paints nothing else that a
    /// radius rounds (`canTakeCorners`), and `applyBoxLayer` reads the same
    /// record. Painting the whole box again would report its geometry to the
    /// parent, which would put its clip back on.
    private func paintHeldCorners() {
        let held = heldCorners
        CATransaction.begin(); CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        // A flight interpolates the radius until it lands, and landing displays the box again (LLP 1013.000 D4)
        if flightLook == nil {
            if layer.cornerRadius != held?.radius ?? 0 { layer.cornerRadius = held?.radius ?? 0 }
            if let held, layer.maskedCorners != held.corners { layer.maskedCorners = held.corners }
            if layer.cornerCurve != held?.curve ?? .circular { layer.cornerCurve = held?.curve ?? .circular }
        }
        if kind == "image" { applyImageLayer() }
        if clipsToBounds != clipsItself { clipsToBounds = clipsItself }
    }

    /// After a move: a box showing a radius its style does not give it, which
    /// its new parent does not lend, paints its box again with its own.
    func dropCornersHeldElsewhere() {
        guard layer.cornerRadius > 0, parentNode?.extras?.heldCorners[id] == nil, !BorderPaint.cornersChanged(from: [:], to: style)
        else { return }
        applyBoxLayer()
        if kind == "image" { applyImageLayer() }
        if clipsToBounds != clipsItself { clipsToBounds = clipsItself }
    }

    /// Whether the box paints nothing itself, so that nothing of its own lies
    /// under a child at its corners, nor will while an animation plays.
    private var paintsNothingOfItsOwn: Bool {
        layer.backgroundColor.map { $0.alpha > 0 } != true && layer.borderWidth == 0 && layer.contents == nil && layer.shadowOpacity == 0
            && layer.animationKeys()?.isEmpty != false
            && boxFill == nil && boxGradient == nil && boxPattern == nil && insetCaster == nil && boxBorder == nil && shadowCaster == nil
            && imageLayer == nil && textRasterLayer == nil && textBoxLayer == nil && symbolLayer == nil && columnRulesLayer == nil
            && extras?.lentFill == nil
    }

    /// Whether a parent's corners on this box's layer round all it paints of
    /// its own: a background, or an image whose picture fills the box. It
    /// rounds no corner, draws no border, clips nothing and casts nothing of
    /// its own.
    fileprivate var canTakeCorners: Bool {
        guard kind == "view" || kind == "image", !paintsPastItsBox, !overflowClips, clipBox == nil,
              !BorderPaint.cornersChanged(from: [:], to: style), layer.borderWidth == 0, boxBorder == nil, boxFill == nil,
              boxGradient == nil, boxPattern == nil, insetCaster == nil, extras?.lentFill == nil, style["mask_image"] == nil,
              clipPath == nil, textRasterLayer == nil, textBoxLayer == nil, symbolLayer == nil else { return false }
        guard kind == "image" else { return true }
        // The picture takes a radius on its own layer only where that layer shows it (no symbol, tint or
        // pixelated tiles) and its content box is the whole box (`applyImageLayer`); a background under it would
        // be a second curved edge
        guard !hasSymbol, style["tint_color"] == nil, style["image_rendering"]?.string != "pixelated",
              ImageLink.pixelated?.owns(imageLayer) != true, style["background_color"] == nil,
              layer.backgroundColor.map({ $0.alpha > 0 }) != true else { return false }
        let content = drawnContentBox(), box = laidOutBox
        return abs(content.minX - box.minX) < 0.01 && abs(content.minY - box.minY) < 0.01
            && abs(content.maxX - box.maxX) < 0.01 && abs(content.maxY - box.maxY) < 0.01
    }

    /// Whether the node can paint outside its box in a way the walk cannot
    /// bound, now or without a change it hears of.
    fileprivate var paintsPastItsBox: Bool {
        surface != nil || flightLook != nil || hasBoxFilter || style["filter"] != nil || style["backdrop_filter"] != nil
            || style["box_shadow"] != nil || hasOwnBoxShadow || shadowCaster != nil || defaultSurfaceShadow != nil
            || hasFocusOutline || style["outline_style"] != nil || style["outline_width"] != nil
            || materialView != nil || vibrancyView != nil || glassGroupView != nil || props["backgroundMaterial"] != nil
            || scroll != nil || scrollView != nil || scrollDormant || kind == "canvas"
            || reach != .zero || cover != .zero || boxExtension != nil
            // Native code a hatch runs may change the node's layers at any time (LLP 1075.003)
            || props["hatch"] != nil
    }

    /// Whether the node's own box paints, or may come to without a change the
    /// walk hears of: a container or a paragraph with no background, border or
    /// state look paints only what it holds.
    fileprivate var mayPaintBox: Bool {
        guard kind == "view" || isParagraph else { return true }
        // An animation can paint a background or border the model does not have
        if layer.backgroundColor.map({ $0.alpha > 0 }) == true || layer.borderWidth > 0 || layer.contents != nil || layer.shadowOpacity > 0
            || layer.animationKeys()?.isEmpty == false {
            return true
        }
        let uniform = number("border_width")
        return style["background_color"] != nil || style["background_image"] != nil || style["looks"] != nil
            || ["border_width_top", "border_width_right", "border_width_bottom", "border_width_left"].contains { number($0, uniform) > 0 }
    }
}

/// The inside of a clip whose corners one radius rounds: its layer's bounds
/// with those corners cut, a `margin` further in along each curve so that no
/// anti-aliased edge of the clip touches what lies inside.
struct RoundedInterior {
    let box: CGRect
    /// How far from each rounded corner the curve begins.
    let reach: CGFloat
    let corners: CACornerMask
    let margin: CGFloat

    /// Apple's continuous curve over a radius `r` begins `1.528 r` from the
    /// corner and lies outside the circle of that radius through the same
    /// points, so that circle stands for it (`UIBezierPath(roundedRect:cornerRadius:)`'s
    /// published control points).
    static let continuousReach: CGFloat = 1.52866483

    init(box: CGRect, reach: CGFloat, corners: CACornerMask, margin: CGFloat) {
        (self.box, self.reach, self.corners, self.margin) = (box, reach, corners, margin)
    }

    init?(clip: CALayer, margin: CGFloat) {
        let r = clip.cornerRadius
        let reach = clip.cornerCurve == .continuous ? r * Self.continuousReach : r
        guard r > 0, reach <= min(clip.bounds.width, clip.bounds.height) / 2 + 0.01 else { return nil }
        self.init(box: clip.bounds, reach: reach, corners: clip.maskedCorners, margin: margin)
    }

    /// The rounded corners `frame` starts at.
    func corners(startingAt frame: CGRect) -> CACornerMask {
        let e: CGFloat = 0.01
        let left = abs(frame.minX - box.minX) < e, right = abs(frame.maxX - box.maxX) < e
        let top = abs(frame.minY - box.minY) < e, bottom = abs(frame.maxY - box.maxY) < e
        let met: [(CACornerMask, Bool)] = [(.layerMinXMinYCorner, left && top), (.layerMaxXMinYCorner, right && top),
                                           (.layerMaxXMaxYCorner, right && bottom), (.layerMinXMaxYCorner, left && bottom)]
        return CACornerMask(met.filter { $0.1 && corners.contains($0.0) }.map(\.0))
    }

    /// The same interior with `held` corners left square: a child holds them.
    func except(_ held: CACornerMask) -> RoundedInterior {
        RoundedInterior(box: box, reach: reach, corners: corners.subtracting(held), margin: margin)
    }

    func holds(_ r: CGRect) -> Bool {
        guard !r.isNull, r.width > 0, r.height > 0 else { return true }
        guard OverflowPaint.finite(r) else { return false }
        let e: CGFloat = 0.01
        guard r.minX >= box.minX - e, r.minY >= box.minY - e, r.maxX <= box.maxX + e, r.maxY <= box.maxY + e else { return false }
        // Clear of a corner: outside the square its curve spans, or inside the circle through its curve
        func clear(_ corner: CACornerMask, _ dx: CGFloat, _ dy: CGFloat) -> Bool {
            !corners.contains(corner) || dx >= reach || dy >= reach || hypot(reach - dx, reach - dy) <= reach - margin
        }
        return clear(.layerMinXMinYCorner, r.minX - box.minX, r.minY - box.minY)
            && clear(.layerMaxXMinYCorner, box.maxX - r.maxX, r.minY - box.minY)
            && clear(.layerMaxXMaxYCorner, box.maxX - r.maxX, box.maxY - r.maxY)
            && clear(.layerMinXMaxYCorner, r.minX - box.minX, box.maxY - r.maxY)
    }
}

/// Where the layers a clip holds paint, read down the tree in the clip's
/// coordinates, stopping at the first that lies outside its interior or
/// whose paint cannot be bounded.
struct PaintWalk {
    let clip: CALayer
    let interior: RoundedInterior
    /// Seconds until the animation that stopped the walk ends, where it does.
    private(set) var retryAfter: CFTimeInterval?

    init(clip: CALayer, interior: RoundedInterior) { (self.clip, self.interior) = (clip, interior) }

    /// Whether each of `track`'s timing curves stays between its keyframes'
    /// values: no control point's progress below 0 or above 1.
    private static func staysBetweenKeyframes(_ track: CAKeyframeAnimation) -> Bool {
        (track.timingFunctions ?? []).allSatisfy { curve in
            [1, 2].allSatisfy { index in
                var point: [Float] = [0, 0]
                curve.getControlPoint(at: index, values: &point)
                return (0...1).contains(point[1])
            }
        }
    }

    /// Whether every animation on `layer` leaves its geometry alone.
    static func still(_ layer: CALayer) -> Bool {
        (layer.animationKeys() ?? []).allSatisfy { key in
            (layer.animation(forKey: key) as? CAPropertyAnimation)?.keyPath.map(neutral.contains) ?? false
        }
    }

    /// Animations that change no geometry.
    private static let neutral: Set<String> = ["opacity", "backgroundColor", "borderColor", "fillColor", "strokeColor", "colors",
                                               "shadowColor", "contents", "contentsRect"]

    mutating func inside(_ layer: CALayer) -> Bool {
        guard known(layer), CATransform3DIsAffine(layer.transform), CATransform3DIsIdentity(layer.sublayerTransform),
              !(layer is CAReplicatorLayer), !(layer is CAEmitterLayer), !(layer is CATransformLayer) else { return false }
        var paintsBox = true
        if let node = (layer as? NodeLayer)?.node {
            guard !node.paintsPastItsBox else { return false }
            paintsBox = node.mayPaintBox
        } else if let view = layer.delegate as? UIView {
            // Exact's own holders paint nothing themselves. Any other view may paint past its frame, or stop
            // clipping or start moving without a word to the host.
            guard view is PlainView || view is TextBoxView else { return false }
            paintsBox = false
        }
        if paintsBox || layer.masksToBounds {
            guard let own = Self.ownPaint(layer), interior.holds(lift(own, from: layer)) else { return false }
        }
        // A layer that clips holds its sublayers inside the bounds just read
        if layer.masksToBounds { return true }
        for sub in layer.sublayers ?? [] where !inside(sub) { return false }
        return true
    }

    /// Whether every animation on `layer` leaves its paint where the walk can
    /// bound it; else when the first that does not ends, if it does.
    mutating func known(_ layer: CALayer) -> Bool {
        for key in layer.animationKeys() ?? [] {
            guard let animation = layer.animation(forKey: key) else { continue }
            let path = (animation as? CAPropertyAnimation)?.keyPath
            if let path, Self.neutral.contains(path) { continue }
            // `OverflowPaint` bounds a track's values as the layer's own, not as offsets from them
            if let track = animation as? CAKeyframeAnimation, let path, !track.isAdditive, !track.isCumulative, track.valueFunction == nil {
                let values = track.values ?? []
                if OverflowPaint.trackedKeys.contains(path), values.allSatisfy({ $0 is NSNumber }) { continue }
                // `OverflowPaint.shape` holds every keyframe's path, not a curve that overshoots between them
                if path == "path", layer is CAShapeLayer, Self.staysBetweenKeyframes(track) { continue }
            }
            if let ease = animation as? CABasicAnimation, ease.isAdditive, path == "transform", ease.fromValue is NSValue, ease.toValue is NSValue {
                continue
            }
            // A paused animation (speed 0) does not end of itself
            if animation.repeatCount.isFinite, animation.repeatDuration.isFinite, animation.isRemovedOnCompletion,
               animation.speed != 0, layer.speed != 0 {
                let begin = animation.beginTime > 0 ? layer.convertTime(animation.beginTime, to: nil) : CACurrentMediaTime()
                let length = max(animation.repeatDuration, animation.duration * CFTimeInterval(max(1, animation.repeatCount)))
                    / CFTimeInterval(abs(animation.speed * layer.speed))
                retryAfter = max(retryAfter ?? 0, begin + length - CACurrentMediaTime(), 0) + 0.05
            }
            return false
        }
        return true
    }

    /// `rect` in `layer`'s space, in the clip's, through each layer's own
    /// transform and the tracks it plays.
    private func lift(_ rect: CGRect, from layer: CALayer) -> CGRect {
        var rect = rect, current = layer
        while current !== clip, let parent = current.superlayer {
            rect = OverflowPaint.inParent(rect, of: current)
            current = parent
        }
        return rect
    }

    /// What `layer` paints itself in its own space, or nil where that cannot
    /// be bounded: its bounds, a shape's path and stroke, its contents as
    /// their gravity places them, and its shadow.
    static func ownPaint(_ layer: CALayer) -> CGRect? {
        var rect = OverflowPaint.shape(layer)
        if let contents = layer.contents, !layer.masksToBounds, layer.contentsGravity != .resize, layer.contentsGravity != .resizeAspect {
            guard CFGetTypeID(contents as CFTypeRef) == CGImage.typeID else { return nil }
            rect = rect.union(placed(contents as! CGImage, in: layer))
        }
        if layer.shadowOpacity > 0 {
            // A shadow with no path is cast by the sublayers too
            if layer.shadowPath == nil, layer.sublayers?.isEmpty == false { return nil }
            let blur = 3 * layer.shadowRadius
            rect = rect.union((layer.shadowPath?.boundingBoxOfPath ?? rect).insetBy(dx: -blur, dy: -blur)
                .offsetBy(dx: layer.shadowOffset.width, dy: layer.shadowOffset.height))
        }
        return rect
    }

    /// Where a picture's pixels land under its layer's gravity: centred on
    /// an axis the gravity names no edge of, and on an axis it does at either
    /// edge, which a flipped layer swaps.
    private static func placed(_ image: CGImage, in layer: CALayer) -> CGRect {
        let b = layer.bounds, scale = max(layer.contentsScale, 1), unit = layer.contentsRect
        var size = CGSize(width: CGFloat(image.width) * unit.width / scale, height: CGFloat(image.height) * unit.height / scale)
        let gravity = layer.contentsGravity
        if gravity == .resizeAspectFill, size.width > 0, size.height > 0 {
            let fill = max(b.width / size.width, b.height / size.height)
            size = CGSize(width: size.width * fill, height: size.height * fill)
        }
        let name = gravity.rawValue.lowercased()
        let x: [CGFloat] = name.hasSuffix("left") ? [b.minX] : name.hasSuffix("right") ? [b.maxX - size.width] : [b.midX - size.width / 2]
        let y: [CGFloat] = name.hasPrefix("top") || name.hasPrefix("bottom") ? [b.minY, b.maxY - size.height] : [b.midY - size.height / 2]
        return CGRect(x: x[0], y: y.min()!, width: size.width, height: size.height)
            .union(CGRect(x: x[0], y: y.max()!, width: size.width, height: size.height))
    }
}

/// The boxes whose rounded clip a change put back, settled once just before
/// Core Animation's next commit: by then the batch, the touch or the raster
/// that changed them has run, and what the commit lays out and displays is
/// laid out and displayed first (`settle`).
final class ClipSettles {
    private let owed = NSHashTable<NodeView>.weakObjects()
    private var observer: CFRunLoopObserver?
    private var settling = false

    func owe(_ node: NodeView) {
        owed.add(node)
        if !settling { schedule() }
    }

    private func schedule() {
        guard observer == nil else { return }
        // Before Core Animation's commit (order 2000000), once
        let made = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue | CFRunLoopActivity.exit.rawValue,
                                                      false, 1_999_999) { [weak self] _, _ in self?.settle() }
        observer = made
        CFRunLoopAddObserver(CFRunLoopGetMain(), made, .commonModes)
        // A change made while Core Animation commits (a raster placed as a
        // view lays out) comes after this pass's observers: the run loop
        // passes once more rather than sleep with the clip on.
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }

    /// Each owed box laid out and displayed, then settled. A box that laying
    /// out changes is owed again and settled in the same pass.
    func settle() {
        if let observer { CFRunLoopObserverInvalidate(observer) }
        observer = nil
        settling = true
        for node in owed.allObjects {
            node.layoutIfNeeded()
            node.layer.displayIfNeeded()
        }
        let nodes = owed.allObjects
        owed.removeAllObjects()
        for node in nodes { node.settleRoundedClip() }
        settling = false
        if owed.count > 0 { schedule() }
    }

    func reset() {
        if let observer { CFRunLoopObserverInvalidate(observer) }
        observer = nil
        owed.removeAllObjects()
    }
}

extension UIView {
    /// Whether the view clips what it holds as the screen shows it: by its own
    /// bounds, or by a node's rounded clip held off because nothing reaches its
    /// corners, on the node or on the clip box that holds its children.
    package var clipsShown: Bool {
        if clipsToBounds { return true }
        if let node = (layer as? NodeLayer)?.node { return node.clipsItself }
        return parentNode.map { $0.clipBox === self } ?? false
    }
}

extension FlatLeaf {
    /// Whether a parent's corners on the leaf's layer round all it paints:
    /// its fill, with no radius or shadow of its own.
    var canTakeCorners: Bool { paint.radii.allSatisfy { $0 == 0 } && paint.shadow == nil }
}

extension Presenter {
    /// Whether a change of a box's geometry can matter to a clip: one that
    /// clips one axis and fits its children's paint, or a rounded clip.
    package var tracksClipGeometry: Bool { !oneAxisClips.isEmpty || !roundedClips.isEmpty }
}
#endif
