#if os(iOS) || os(tvOS)
import UIKit

/// UIKit animates a paragraph's box as it does a label's frame. During a
/// resize the lines show their new layout, clipped to the travelling box
/// (LLP 1008 §3, "A paragraph UIKit resizes").
final class TextBoxLayer: BoxPartLayer {
    /// The layer that clips the paragraph's ink and cast together.
    var lines: CALayer?
    /// The stop delegate of each mirrored resize, keyed by UIKit's animation key.
    private var resizes: [String: ResizeEnd] = [:]
    private var placedBox = CGRect.zero, shownInk = CGRect.null, paintedSize = CGSize.zero
    private var resizeStart: (box: CGRect, ink: CGRect)?

    func placeLines(around ink: CGRect, paintedFor size: CGSize) {
        (placedBox, shownInk, paintedSize) = (bounds, ink, size)
        layoutClip()
    }

    /// The top and left stay fixed and enclose the shown ink. The right and
    /// bottom travel with the box, keeping the larger of the ink's overflow
    /// past its painted box and the overflow shared with the ink visible
    /// just before the latest size change, measured against the smallest
    /// box the resizes then on it could still show.
    private func layoutClip() {
        guard let lines else { return }
        let box = bounds
        let ink = shownInk.isNull ? box : shownInk
        var right = shownInk.isNull ? 0 : max(0, ink.maxX - paintedSize.width)
        var bottom = shownInk.isNull ? 0 : max(0, ink.maxY - paintedSize.height)
        if let start = resizeStart {
            let shared = start.ink.intersection(shownInk)
            if !shared.isEmpty {
                right = max(right, shared.maxX - start.box.maxX)
                bottom = max(bottom, shared.maxY - start.box.maxY)
            }
        }
        let x = min(box.minX, ink.minX), y = min(box.minY, ink.minY)
        let clip = CGRect(x: x, y: y, width: box.maxX + right - x, height: box.maxY + bottom - y)
        if lines.position != clip.origin { lines.position = clip.origin }
        if lines.bounds != clip { lines.bounds = clip }
    }

    override func add(_ anim: CAAnimation, forKey key: String?) {
        guard let key, let lines, let size = anim as? CAPropertyAnimation,
              size.keyPath == "bounds.size", size.isAdditive else {
            super.add(anim, forKey: key)
            if let key { removeResize(forKey: key) }
            return
        }
        if placedBox.size != bounds.size {
            if resizes.isEmpty {
                resizeStart = (placedBox, shownInk)
            } else if let shown = presentation()?.bounds, let clip = lines.presentation() {
                // A resize still narrowing the box can take it as far as the size it was last laid out at.
                let size = CGSize(width: min(shown.width, placedBox.width), height: min(shown.height, placedBox.height))
                resizeStart = (CGRect(origin: shown.origin, size: size), clip.masksToBounds ? shownInk.intersection(clip.frame) : shownInk)
            }
            // With no presentation copy, no frame has shown the earlier change: its start stands.
        }
        super.add(anim, forKey: key)
        mirrorResize(size, forKey: key, on: lines)
        layoutClip()
        lines.masksToBounds = true
    }

    private func mirrorResize(_ size: CAPropertyAnimation, forKey key: String, on lines: CALayer) {
        // The same size delta applies to the clip, even if a worker changes
        // its outsets later. UIKit supplies new copies when it retimes the box.
        let copy = size.copy() as! CAPropertyAnimation
        let ending = ResizeEnd(box: self, key: key)
        resizes[key] = ending
        copy.delegate = ending
        lines.add(copy, forKey: key)
    }

    override func removeAnimation(forKey key: String) {
        super.removeAnimation(forKey: key)
        removeResize(forKey: key)
    }

    override func removeAllAnimations() {
        super.removeAllAnimations()
        resizes.removeAll()
        resizeStart = nil
        lines?.removeAllAnimations()
        lines?.masksToBounds = false
    }

    func reset() {
        removeAllAnimations()
        placeLines(around: .null, paintedFor: .zero)
    }

    private func removeResize(forKey key: String) {
        guard resizes.removeValue(forKey: key) != nil else { return }
        lines?.removeAnimation(forKey: key)
        if resizes.isEmpty {
            resizeStart = nil
            lines?.masksToBounds = false
        }
    }

    /// UIKit keeps ownership of its original animation's delegate.
    private final class ResizeEnd: NSObject, CAAnimationDelegate {
        weak var box: TextBoxLayer?
        let key: String

        init(box: TextBoxLayer, key: String) {
            self.box = box
            self.key = key
        }

        func animationDidStop(_ anim: CAAnimation, finished: Bool) {
            // UIKit can replace a copy under the same key before it reports its stop.
            guard let box, box.resizes[key] === self else { return }
            guard let lines = box.lines, let size = box.animation(forKey: key) as? CAPropertyAnimation,
                  size.keyPath == "bounds.size", size.isAdditive else {
                box.removeResize(forKey: key)
                return
            }
            if finished, !anim.isRemovedOnCompletion, lines.animation(forKey: key)?.delegate === self { return }
            box.mirrorResize(size, forKey: key, on: lines)
        }
    }
}
#endif
