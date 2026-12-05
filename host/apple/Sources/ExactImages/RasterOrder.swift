import CoreGraphics
import ExactKit
import Foundation
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// Viewport-order rank and priority for image inspection, download, and decode (LLP 1145 D1).
struct RasterOrder: Equatable, Comparable, Sendable {
    /// Band 0: on-screen (`0` = fills screen, `1...onScreenMax` = distance to viewport center).
    static let fillsScreenRank: UInt32 = 0
    static let onScreenMax: UInt32 = 0x3FFF_FFFF
    /// Band 1: off-screen ahead of scroll travel (or nearest off-screen at rest).
    static let aheadBase: UInt32 = 0x4000_0000
    /// Band 2: off-screen behind scroll travel.
    static let behindBase: UInt32 = 0x8000_0000
    /// Band 3: unplaced, hidden, or unknown geometry.
    static let unplacedRank: UInt32 = .max

    static let unplaced = RasterOrder(priority: 1, rank: unplacedRank, urgent: false)

    /// `0` visible (on-screen), `1` overscan (off-screen or unplaced). Matches `ExactRasterDemand.priority`.
    let priority: UInt32
    /// Ordering within `priority`; smaller values are closer / more urgent.
    let rank: UInt32
    /// True when on screen and filling the window (`RasterRetry.fills`).
    let urgent: Bool

    var onScreen: Bool { priority == 0 }

    static func < (lhs: RasterOrder, rhs: RasterOrder) -> Bool {
        if lhs.urgent != rhs.urgent { return lhs.urgent }
        if lhs.priority != rhs.priority { return lhs.priority < rhs.priority }
        return lhs.rank < rhs.rank
    }

    /// Public `URLSessionTask.priority` (`0.0...1.0`) for this viewport band.
    var taskPriority: Float {
        if urgent { return URLSessionTask.highPriority }
        if priority == 0 { return 0.75 }
        if rank < Self.behindBase { return URLSessionTask.defaultPriority }
        if rank < Self.unplacedRank { return 0.25 }
        return URLSessionTask.lowPriority
    }

    static func band(_ rank: UInt32) -> UInt8 {
        if rank == fillsScreenRank { return 0 }
        if rank <= onScreenMax { return 1 }
        if rank < behindBase { return 2 }
        if rank < unplacedRank { return 3 }
        return 4
    }

    /// Whether a queued decode demand's rank shifted enough to warrant updating `exact-raster`.
    static func rankChanged(_ old: UInt32, _ new: UInt32) -> Bool {
        if band(old) != band(new) { return true }
        return old > new ? old - new >= 16 : new - old >= 16
    }

    /// Compute viewport order from an image's rect in root coordinates (`box`),
    /// the clipped visible port (`port`, `windowBounds` intersected with clipping ancestors),
    /// `windowBounds`, scroll `travel` in root coordinates (pointing toward incoming content),
    /// and whether the box fills the window (`fillsScreen`).
    static func score(
        box: CGRect,
        port: CGRect,
        windowBounds: CGRect,
        travel: CGVector,
        fillsScreen: Bool = false
    ) -> RasterOrder {
        let probe = CGRect(
            origin: box.origin,
            size: CGSize(width: max(1, box.width), height: max(1, box.height))
        )
        let clipped = port.isEmpty ? .null : probe.intersection(port)
        if !clipped.isEmpty {
            if fillsScreen {
                return RasterOrder(priority: 0, rank: fillsScreenRank, urgent: true)
            }
            let dist = hypot(clipped.midX - windowBounds.midX, clipped.midY - windowBounds.midY).rounded()
            let clamped = UInt32(min(Double(onScreenMax - 1), max(0, Double(dist))))
            return RasterOrder(priority: 0, rank: 1 + clamped, urgent: false)
        }
        let ref = port.isEmpty ? windowBounds : port
        let dx = max(0, probe.minX - ref.maxX, ref.minX - probe.maxX)
        let dy = max(0, probe.minY - ref.maxY, ref.minY - probe.maxY)
        let dist = hypot(dx, dy).rounded()
        let dirX: CGFloat = probe.minX >= ref.maxX
            ? max(1, probe.minX - ref.maxX)
            : (probe.maxX <= ref.minX ? min(-1, probe.maxX - ref.minX) : 0)
        let dirY: CGFloat = probe.minY >= ref.maxY
            ? max(1, probe.minY - ref.maxY)
            : (probe.maxY <= ref.minY ? min(-1, probe.maxY - ref.minY) : 0)
        let dot = dirX * travel.dx + dirY * travel.dy
        if dot < 0 {
            let clamped = UInt32(min(Double(unplacedRank - 1 - behindBase), max(0, Double(dist))))
            return RasterOrder(priority: 1, rank: behindBase + clamped, urgent: false)
        }
        let clamped = UInt32(min(Double(behindBase - 1 - aheadBase), max(0, Double(dist))))
        return RasterOrder(priority: 1, rank: aheadBase + clamped, urgent: false)
    }
}

/// Tracks scroll travel direction in root coordinates using only public AppKit/UIKit scroll views.
final class RasterScrollTracker {
    #if os(macOS)
    typealias Scroller = NSClipView
    typealias PlatformView = NSView
    #else
    typealias Scroller = UIScrollView
    typealias PlatformView = UIView
    #endif

    private struct Sample {
        weak var scroller: Scroller?
        var relative: CGPoint
        var travel: CGVector
        var movedAt: CFTimeInterval
    }

    /// How long a scroll's direction stays active after its last offset change.
    private static let travelTTL: CFTimeInterval = 0.25
    private var samples: [ObjectIdentifier: Sample] = [:]

    /// Content origin relative to the scroller's visible viewport origin in `root` coordinates.
    /// Changes only when the scroll offset changes, with signs matching `root` regardless of flip.
    private static func relativeOrigin(of scroller: Scroller, in root: PlatformView) -> CGPoint {
        let contentInRoot = scroller.convert(CGPoint.zero, to: root)
        let portInRoot = scroller.convert(scroller.bounds.origin, to: root)
        return CGPoint(x: contentInRoot.x - portInRoot.x, y: contentInRoot.y - portInRoot.y)
    }

    /// Sample `scroller` against `root` and return its active travel direction in `root` coordinates.
    /// First sight records the baseline offset with zero travel; subsequent offset changes record
    /// `travel = -contentDelta` (pointing toward content moving into the viewport).
    func travel(for scroller: Scroller, in root: PlatformView, now: CFTimeInterval = CFAbsoluteTimeGetCurrent(), untransformed: Bool = false) -> CGVector {
        let id = ObjectIdentifier(scroller)
        let current = untransformed ? CGPoint(x: -scroller.bounds.origin.x, y: -scroller.bounds.origin.y) : Self.relativeOrigin(of: scroller, in: root)
        if var existing = samples[id], existing.scroller === scroller {
            let dx = current.x - existing.relative.x
            let dy = current.y - existing.relative.y
            if dx != 0 || dy != 0 {
                existing.relative = current
                existing.travel = CGVector(dx: -dx, dy: -dy)
                existing.movedAt = now
                samples[id] = existing
                return existing.travel
            }
            if now - existing.movedAt <= Self.travelTTL {
                return existing.travel
            }
            if existing.travel != .zero {
                existing.travel = .zero
                samples[id] = existing
            }
            return .zero
        }
        samples[id] = Sample(scroller: scroller, relative: current, travel: .zero, movedAt: 0)
        return .zero
    }

    func prune() {
        samples = samples.filter { $0.value.scroller != nil }
    }

    func reset() {
        samples.removeAll()
    }

    struct AncestorOrder {
        let root: PlatformView
        let hidden: Bool
        let port: CGRect
        let travel: CGVector
        #if !os(macOS)
        /// Local-to-root translation when no ancestor has a non-identity transform; nil falls back to `convert`.
        let shift: CGPoint?
        #endif
    }

    #if !os(macOS)
    @inline(__always)
    private static func childShift(_ view: PlatformView, above: CGPoint?) -> CGPoint? {
        guard let s = above, CATransform3DIsIdentity(view.layer.transform) else { return nil }
        let f = view.frame, b = view.bounds
        return CGPoint(x: s.x + f.minX - b.minX, y: s.y + f.minY - b.minY)
    }
    #endif

    private func ancestorOrder(of view: PlatformView, cache: inout [ObjectIdentifier: AncestorOrder], now: CFTimeInterval) -> AncestorOrder {
        let key = ObjectIdentifier(view)
        if let cached = cache[key] { return cached }
        guard let parent = view.superview else {
            #if os(macOS)
            let entry = AncestorOrder(root: view, hidden: view.isHidden, port: view.bounds, travel: .zero)
            #else
            let entry = AncestorOrder(root: view, hidden: view.isHidden, port: view.bounds, travel: .zero, shift: .zero)
            #endif
            cache[key] = entry
            return entry
        }
        let above = ancestorOrder(of: parent, cache: &cache, now: now)
        if above.hidden || view.isHidden {
            #if os(macOS)
            let entry = AncestorOrder(root: above.root, hidden: true, port: .null, travel: above.travel)
            #else
            let entry = AncestorOrder(root: above.root, hidden: true, port: .null, travel: above.travel, shift: nil)
            #endif
            cache[key] = entry
            return entry
        }
        var port = above.port
        var travel = above.travel
        #if os(macOS)
        let clips = view is NSClipView || view.clipsToBounds || view.layer?.masksToBounds == true
        if let clipView = view as? NSClipView {
            let sample = self.travel(for: clipView, in: above.root, now: now)
            if sample != .zero { travel = sample }
        }
        if clips, !port.isEmpty { port = port.intersection(view.convert(view.bounds, to: above.root)) }
        let entry = AncestorOrder(root: above.root, hidden: false, port: port, travel: travel)
        #else
        let ownShift = Self.childShift(view, above: above.shift)
        let clips = view.clipsToBounds
        if let scroller = view as? UIScrollView {
            let sample = self.travel(for: scroller, in: above.root, now: now, untransformed: ownShift != nil)
            if sample != .zero { travel = sample }
        }
        if clips, !port.isEmpty {
            let box = ownShift.map { view.bounds.offsetBy(dx: $0.x, dy: $0.y) } ?? view.convert(view.bounds, to: above.root)
            port = port.intersection(box)
        }
        let entry = AncestorOrder(root: above.root, hidden: false, port: port, travel: travel, shift: ownShift)
        #endif
        cache[key] = entry
        return entry
    }

    func viewOrder(_ view: NodeView, cache: inout [ObjectIdentifier: AncestorOrder], now: CFTimeInterval) -> RasterOrder {
        guard view.window != nil else { return .unplaced }
        #if !os(macOS)
        if view.drawnByBar { return RasterOrder(priority: 0, rank: 1, urgent: false) }
        #endif
        if view.isHidden { return .unplaced }
        let anc: AncestorOrder
        if let parent = view.superview {
            anc = ancestorOrder(of: parent, cache: &cache, now: now)
            if anc.hidden { return .unplaced }
        } else {
            #if os(macOS)
            anc = AncestorOrder(root: view, hidden: false, port: view.bounds, travel: .zero)
            #else
            anc = AncestorOrder(root: view, hidden: false, port: view.bounds, travel: .zero, shift: .zero)
            #endif
        }
        let root = anc.root
        let b = view.bounds
        let probe = CGRect(origin: b.origin, size: CGSize(width: max(1, b.width), height: max(1, b.height)))
        #if os(macOS)
        let box = view.convert(probe, to: root)
        let fills: Bool
        if let content = view.window?.contentView {
            let rect = (content === root && b.width >= 1 && b.height >= 1) ? box : view.convert(b, to: content)
            fills = RasterRetry.fills(rect, window: content.bounds)
        } else { fills = false }
        #else
        let ownShift = Self.childShift(view, above: anc.shift)
        let box = ownShift.map { probe.offsetBy(dx: $0.x, dy: $0.y) } ?? view.convert(probe, to: root)
        let fills: Bool
        if let win = view.window {
            let rect: CGRect
            if win === root {
                rect = (b.width >= 1 && b.height >= 1) ? box : (ownShift.map { b.offsetBy(dx: $0.x, dy: $0.y) } ?? view.convert(b, to: win))
            } else {
                rect = view.convert(b, to: win)
            }
            fills = RasterRetry.fills(rect, window: win.bounds)
        } else { fills = false }
        #endif
        return RasterOrder.score(box: box, port: anc.port, windowBounds: root.bounds, travel: anc.travel, fillsScreen: fills)
    }
}
