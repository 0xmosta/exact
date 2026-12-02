// The segmented control a presenter's segment host draws for a tablist or
// radio group, measured before the layout that places it
// (`TextMeasurer::segmented_size`). The kernel decides which groups a host
// draws (`NodeArena::apple_group`), and the answer is the drawn control's, so
// the host reports nothing for it. On iOS and tvOS the kernel asks at the
// group's control size alone: UIKit's control is one height whatever its
// segments (`SegmentHost.heights`), measured as the session's traits are set.
// On the Mac it asks with the group's segments, as AppKit's control is as
// wide as they are: each request's control is measured, on main.
#if os(iOS) || os(tvOS)
import UIKit
#else
import AppKit
#endif
import CExact

/// The tablists and radio groups a segment host draws as its own control.
package enum SegmentGroups {
    /// Whether the runtime holds `node`'s control's size, as it does for a box
    /// that lays out its children (`segmented::native_group`): a picture or a
    /// control with the role reports only its own size, and a column header
    /// in a `thead` is its native header's (`table::column_header`).
    package static func owns(_ node: NodeView) -> Bool {
        ["view", "list", "scroll"].contains(node.kind)
            && !(node.headsColumn && node.nodeSuperview?.nodeSuperview?.semanticTag == "thead")
    }
}

/// A segmented control's segments and size, as the kernel describes the
/// group's tabs or radios.
package struct SegmentedMeasureRequest: Hashable {
    package enum Face: Hashable {
        case title(String)
        /// A native button's symbol, by its SF Symbol name.
        case symbol(String)
        /// A picture, on iOS and tvOS only.
        case picture
    }
    package let faces: [Face]
    /// Its `-exact-control-size`: `mini`, `small`, `medium` or `large`.
    package let controlSize: String
}

/// The size of the segment host's control for each request, at the session's
/// traits. Without the controls module (`ControlLink`) it says nothing, and a
/// group has the size its host reports.
final class SegmentedMeasureCache: @unchecked Sendable {
    private let lock = NSLock()
    #if os(iOS) || os(tvOS)
    /// UIKit's control's height at each control size, at the session's traits.
    private var heights: [String: CGFloat] = [:]
    /// The traits `heights` were measured at, as the session's other measures key them.
    private var measuredAt: FieldChromeCache.Traits?

    /// Measure the control at the session's traits, which `surface`'s
    /// window carries, and its text size and weight from `traits`, as the
    /// presenter's own control is: once for each set of traits. Whether the
    /// heights changed.
    @discardableResult
    func configure(_ traits: UITraitCollection, in surface: PlatformView) -> Bool {
        precondition(Thread.isMainThread)
        let key = FieldChromeCache.Traits(traits)
        guard let measure = ControlLink.segmentHeights, key != measuredAt else { return false }
        measuredAt = key
        let container = UIView()
        container.isHidden = true
        container.traitOverrides.preferredContentSizeCategory = traits.preferredContentSizeCategory
        container.traitOverrides.legibilityWeight = traits.legibilityWeight
        surface.addSubview(container)
        defer { container.removeFromSuperview() }
        let next = measure(container)
        lock.lock(); defer { lock.unlock() }
        let changed = next != heights
        heights = next
        return changed
    }

    /// The height of the control for `request`'s control size, with no
    /// narrowest width, or nil before the traits are set.
    func answer(_ request: SegmentedMeasureRequest) -> CGSize? {
        lock.lock(); defer { lock.unlock() }
        return heights[request.controlSize].map { CGSize(width: 1, height: $0) }
    }
    #else
    /// The session's appearance and backing scale, which AppKit's control is measured at.
    private var traits: FieldChromeCache.Traits?
    private weak var surface: PlatformView?
    /// Each request's size at the session's appearance, within a budget: a
    /// session's history of segments is not kept.
    private var entries = RecentMeasures<SegmentedMeasureRequest, CGSize?>(entries: 64, bytes: 16 << 10) { request, _ in
        request.faces.reduce(MemoryLayout<SegmentedMeasureRequest>.stride) { bytes, face in
            switch face {
            case .title(let words): bytes + MemoryLayout<SegmentedMeasureRequest.Face>.stride + words.utf8.count
            case .symbol(let role): bytes + MemoryLayout<SegmentedMeasureRequest.Face>.stride + role.utf8.count
            case .picture: bytes + MemoryLayout<SegmentedMeasureRequest.Face>.stride
            }
        }
    }

    /// The session's appearance and backing scale, and the view its
    /// controls are measured in. Whether the traits changed.
    @discardableResult
    func configure(_ appearance: NSAppearance, scale: CGFloat, in surface: PlatformView) -> Bool {
        precondition(Thread.isMainThread)
        lock.lock(); defer { lock.unlock() }
        let next = FieldChromeCache.Traits(appearance: appearance.name.rawValue, scale: max(1, scale))
        let changed = next != traits
        traits = next
        self.surface = surface
        if changed { entries.removeAll() }
        return changed
    }

    /// The size of the control for `request`, measured on main on a miss; nil
    /// when the host cannot say, and when the traits change while the miss
    /// waits: the change asks again under a new measuring revision
    /// (`exact_control_text_changed`), which the measurement made at the new
    /// traits answers.
    func answer(_ request: SegmentedMeasureRequest) -> CGSize? {
        lock.lock()
        guard let traits, let measure = ControlLink.measureSegments else { lock.unlock(); return nil }
        if let known = entries.value(request) { lock.unlock(); return known }
        lock.unlock()
        return Owner.shared.callMain {
            lock.lock()
            // Measured while this request waited, by another or at new traits
            let known = entries.value(request), same = self.traits == traits
            lock.unlock()
            if let known { return same ? known : nil }
            guard let surface else { return nil }
            // At the session's traits now, which `configure` set on main before this ran: kept for them
            let size = measure(request, surface)
            lock.lock(); defer { lock.unlock() }
            entries.insert(request, size)
            return self.traits == traits ? size : nil
        }
    }
    #endif
}

extension TextEngine {
    /// The kernel's segmented control hook, the third of
    /// `exact_set_control_text`: the size of the segmented control the
    /// session's segment host draws for the request.
    static let segmentedMeasure: ExactSegmentedMeasureFn = { ctx, pointer, out in
        guard let ctx, let request = pointer?.pointee, let out else { return 0 }
        let engine = Unmanaged<TextEngine>.fromOpaque(ctx).takeUnretainedValue()
        let sizes = ["mini", "small", "medium", "large"]
        let faces: [SegmentedMeasureRequest.Face] = (0..<request.count).map { index in
            let segment = request.segments[index]
            let text = segment.text.map { String(decoding: UnsafeBufferPointer(start: $0, count: segment.text_len), as: UTF8.self) } ?? ""
            switch segment.kind {
            case 0: return .title(text)
            case 1: return .symbol(text)
            default: return .picture
            }
        }
        let controlSize = sizes.indices.contains(Int(request.control_size)) ? sizes[Int(request.control_size)] : "medium"
        guard let size = engine.segmentedMeasurements?.answer(SegmentedMeasureRequest(faces: faces, controlSize: controlSize)) else { return 0 }
        out[0] = Float(size.width)
        out[1] = Float(size.height)
        return 1
    }
}
