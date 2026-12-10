// What masks a node's layer on UIKit: CSS `clip-path`, an overflow clip
// with shaped corners (LLP 1077 D1: the corners Core Animation's radius
// cannot say), and CSS `mask-image` (LLP 1077 D2: a gradient's alpha over
// the border box). They compose: the gradient is masked by the clip, which
// is masked by the shaped corners. A filtered box's picture takes the
// same, the shaped corners clipping the filter's input rather than its
// output (`filterMasks`); its source layer hides behind an empty mask.
//
// The shaped clip goes where the children are clipped: on their clip box
// when the node has one (an outer shadow lives outside it), else on the
// node's layer.
//
// A canvas child its surface draws hides behind an empty mask of its own
// (`NodeLayer.drawnElsewhere`): what is compared here is the box's mask.
//
// A material's effect view takes the gradient on its own `mask` rather than
// under its node's layer, which UIKit requires of a `UIVisualEffectView`
// (masking an ancestor draws the effect wrong): the blur fades and the
// node's children, unlike CSS's, do not (declared in LLP 1001).
#if os(iOS) || os(tvOS)
import UIKit

extension NodeView {
    /// The mask the box asks for (`NodeLayer.ownMask`).
    var ownMask: CALayer? { layer.boxMask }
    /// The layer's mask, rebuilt where the box's size is known (`display`).
    func applyBoxMask() {
        // A layout transition's surface clips with a mask of its own
        // (`Surface.swift`) until it ends.
        guard surface == nil else { return }
        let clipLayer = separateClipLayer
        // A pass before the box displays a new style reads the old corner
        // record; display's pass (`applyBoxLayer`) builds from the new one.
        let outline = shapedOutline()
        let effect = materialView, image = style["mask_image"]
        // Most boxes are masked by nothing and never were: they keep no state
        // (an associated object, about 0.5 KB a view) to learn so.
        if outline == nil, effect == nil, image == nil, clipPath == nil, clipLayer == nil, !hasBoxFilter,
           ownMask == nil, BoxMaskState.existing(self) == nil { return }
        // A material's mask view replaces the elliptical outline its radius
        // put on (`BorderPaint.clip`), so it carries that outline too.
        let effectOutline = effect == nil || image == nil ? nil : BorderPaint.uncircular(in: bounds, radii: cornerSizes(in: bounds))
        let key = BoxMaskState.Key(image: image, clip: style["clip_path"], outline: outline, size: bounds.size, dark: drawsDark,
                                   scale: traitCollection.displayScale, tint: gradientTintKey(for: image),
                                   clipBox: clipLayer != nil, filter: hasBoxFilter, material: effect != nil, materialOutline: effectOutline)
        let state = BoxMaskState.of(self)
        if state.key == key, clipLayer?.mask === state.boxMask, hasBoxFilter || ownMask === state.layerMask,
           image == nil || effect?.layer.mask === (state.effectMask as? UIView)?.layer { return }
        state.key = key
        clipPath = ClipPath.path(style["clip_path"], size: bounds.size)
        let shaped = ClipPath.mask(outline)
        if let box = clipLayer { box.mask = shaped }
        state.boxMask = clipLayer?.mask
        guard !hasBoxFilter else { return noteClipLayer(nil) }
        CATransaction.begin(); CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        if let effect {
            if let gradient = GradientLink.gradient(image, tint: gradientTint) {
                let view: UIView
                if gradient.needsDrawing {
                    let pixels = UIImageView(frame: effect.bounds)
                    pixels.image = gradient.image(size: effect.bounds.size, scale: traitCollection.displayScale, dark: drawsDark).map { UIImage(cgImage: $0) }
                    view = pixels
                } else {
                    let g = (effect.mask as? GradientMaskView) ?? GradientMaskView()
                    if g.frame != effect.bounds { g.frame = effect.bounds }
                    gradient.apply(g.gradient, bounds: g.bounds, box: g.bounds, dark: drawsDark)
                    view = g
                }
                view.layer.mask = ClipPath.mask(effectOutline)
                // `BorderPaint.clip` sets the layer's mask, not the view's.
                if effect.layer.mask !== view.layer { effect.mask = nil; effect.mask = view }
            } else if state.effectMask != nil {
                if effect.mask != nil { effect.mask = nil }
                applyMaterialRadius()
            }
            state.effectMask = effect.mask
            layer.mask = clipMask(shaped: clipLayer == nil ? shaped : nil)
            state.layerMask = ownMask
            return noteClipLayer(clipLayer == nil && shaped != nil ? nil : layer.mask)
        }
        state.effectMask = nil
        layer.mask = composedMask(shaped: clipLayer == nil ? shaped : nil)
        state.layerMask = ownMask
        noteClipLayer(image != nil || clipLayer == nil && shaped != nil ? nil : layer.mask)
    }

    /// `mask-image` over `clip-path` over the shaped corners, as one mask
    /// for the layer or a filtered box's picture.
    func composedMask(shaped: CALayer?) -> CALayer? {
        let clip = clipMask(shaped: shaped)
        guard let gradient = GradientLink.gradient(style["mask_image"], tint: gradientTint) else { return clip }
        if gradient.needsDrawing {
            // Conic and repeating masks use the drawn pixels (LLP 1077 D5, LLP 1066).
            let m = GradientImageMaskLayer()
            m.frame = layer.bounds
            m.contents = gradient.image(size: layer.bounds.size, scale: traitCollection.displayScale, dark: drawsDark)
            m.mask = clip
            return m
        }
        let g = CAGradientLayer()
        g.frame = layer.bounds
        gradient.apply(g, bounds: g.bounds, box: g.bounds, dark: drawsDark)
        g.mask = clip
        return g
    }

    /// The shaped corners masked by `clip-path` when both are there.
    private func clipMask(shaped: CALayer?) -> CALayer? {
        let authored = ClipPath.mask(clipPath, clipRule)
        guard let shaped else { return authored }
        shaped.mask = authored
        return shaped
    }

    /// The border box's outline where the node clips its overflow and the
    /// corner record's radius does not say the corners (`ClipPath.swift`):
    /// the box's live mask and a filtered box's picture take the same one.
    func shapedOutline() -> CGPath? {
        // A one-axis clip is square (CSS Overflow 3 §3.1).
        if clipsOneAxis { return nil }
        guard clipsToBounds || separateClipLayer != nil else { return nil }
        return unsaidCorners()
    }

    /// The outline the box's own layer clips its children to where it clips
    /// them, which is the caller's to say, and where it is not the bounds:
    /// its radius's (`cornerLayer`), or the border box's outline where that
    /// radius does not say it. Nil for a one-axis clip, which is
    /// square, and where a separate layer clips the children with a radius
    /// and mask of its own.
    package func overflowOutline() -> CGPath? {
        guard !clipsOneAxis, separateClipLayer == nil else { return nil }
        return unsaidCorners() ?? (layer.cornerRadius > 0 ? BorderPaint.radiusOutline(of: layer) : nil)
    }

    /// The border box's outline as it shows, where the corner record's
    /// radius does not say it: during a layout transition, the box its
    /// surface shows (`Surface.swift`), at a size the layer's radius does not
    /// clip at. None where the radius says it: Core Animation resizes that
    /// clip with the layer as a resize animates, while a mask's path keeps
    /// the size it was built at. Nor over the radius a flight holds.
    private func unsaidCorners() -> CGPath? {
        if let shown = surface?.frame { return roundedPath(in: shown).cgPath }
        if flightHoldsCorners || radiusRoundsCorners() { return nil }
        if CornerShape(style["corner_shape"]) != nil { return roundedPath(in: bounds).cgPath }
        return ellipticalClipPath(clips: true)
    }

    /// The layer apart from the box's own that clips its children, if any:
    /// its clip box's (under a shadow or focus outline) or its material's
    /// content's.
    var separateClipLayer: CALayer? { clipBox?.layer ?? (materialClipsContent ? materialView?.contentView.layer : nil) }

    /// The box's corner record: the layer whose `cornerRadius`,
    /// `maskedCorners` and `cornerCurve` round its corners and clip its
    /// children where it clips them. `applyBoxLayer` alone writes them, from
    /// the style as the box displays, except while a flight holds them
    /// (`flightHoldsCorners`). Read it once the box has displayed its current
    /// style: in `display`, or after `layer.displayIfNeeded()`.
    package var cornerLayer: CALayer { separateClipLayer ?? layer }

    /// Whether a flight holds the box's corners: one that shows the box at the
    /// size it flies through clips it by its own layer and writes the radius
    /// it interpolates over all four corners until it lands (an image's, LLP
    /// 1013.000 D4 steps 4 and 5).
    /// One that scales the box whole in a clip of its own leaves the box its
    /// own corners, at its own size (`FlightLook.scale`).
    var flightHoldsCorners: Bool { flightLook.map { $0.scale == nil } ?? false }

    /// Whether the corner record says the corners the style rounds, whether
    /// or not its layer clips: each corner it masks has the style's radius,
    /// each other corner is square, the radius is within Core Animation's
    /// limit of half the shorter side, and a corner shape, if any, is Apple's
    /// curve on a layer drawn with it. A flight's radius over all four
    /// corners, or a field's bezel radius, does not say them.
    package func radiusRoundsCorners() -> Bool {
        let clip = cornerLayer, r = clip.cornerRadius
        guard r > 0, r <= min(clip.bounds.width, clip.bounds.height) / 2 else { return false }
        if let shape = CornerShape(style["corner_shape"]), !(shape.isAppleContinuous && clip.cornerCurve == .continuous) { return false }
        return zip(cornerSizes(in: bounds), CACornerMask.each).allSatisfy { size, corner in
            size == (clip.maskedCorners.contains(corner) ? CGSize(width: r, height: r) : .zero)
        }
    }
}

/// A view whose layer is a gradient: a `UIVisualEffectView`'s mask.
final class GradientMaskView: UIView {
    override class var layerClass: AnyClass { CAGradientLayer.self }
    var gradient: CAGradientLayer { layer as! CAGradientLayer }
}
#endif
