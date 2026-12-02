// @ref LLP 1127.000 D2 and LLP 1123 D7 — residual keyboard and search-bar clearance.
#if os(iOS)
import ExactKit
import UIKit

final class SearchClearance {
    struct Occupancy {
        var keyboard: CGRect = .null
        var docked = false
        var bar: CGRect = .null
        /// The bottom band UIKit reports as the safe area of a view that runs under it: the search field it moves to the
        /// bottom, the keys under it and the home indicator.
        var band: CGRect = .null

        func contentBlock(_ allocation: CGRect, policy: String, ignoringKeyboard: Bool) -> CGRect {
            guard policy == "resizes-content", !ignoringKeyboard, docked, keyboard.intersects(allocation) else { return allocation }
            var block = allocation
            block.size.height = max(0, keyboard.minY - block.minY)
            return block
        }

        func bottomDepth(in port: CGRect) -> CGFloat {
            guard !port.isEmpty else { return 0 }
            let keys = docked ? keyboard.intersection(port) : .null
            let search = bar.intersection(port)
            let reachesBottom = !search.isNull && search.maxY >= port.maxY - 1
            let aboveKeys = !search.isNull && !keys.isNull && bar.maxY <= keyboard.maxY && bar.maxY >= keyboard.minY - bar.height
            let obstruction = (reachesBottom || aboveKeys ? keys.union(search) : keys).union(band.intersection(port))
            return obstruction.isNull ? 0 : max(0, port.maxY - obstruction.minY)
        }

        func floatingKeyboard(in port: CGRect) -> CGRect? {
            let overlap = keyboard.intersection(port)
            return docked || overlap.isEmpty ? nil : overlap
        }
    }

    private final class Inset {
        weak var scroll: UIScrollView?
        let keyboard = KeyboardInset()

        init(_ scroll: UIScrollView) { self.scroll = scroll }
    }
    private var insets: [ObjectIdentifier: Inset] = [:]
    private var fitting = false
    private var bottom: CGFloat = 0

    func clear() {
        let previous = insets.values
        insets.removeAll()
        bottom = 0
        for inset in previous {
            if let scroll = inset.scroll { inset.keyboard.apply(0, to: scroll) }
        }
    }

    static func ignoresKeyboard(_ node: NodeView) -> Bool {
        Int(node.style["safe_area_ignore"]?.number ?? 0) & 2 != 0
    }

    /// Each scrolling branch clears its outermost observing port at the
    /// root's foot. The allocation has already taken UIKit's safe area and
    /// content resizing.
    func fit(_ root: NodeView, in view: UIView, allocation: CGRect, occupancy: Occupancy, policy: String,
             enabled: Bool, fallback: UIScrollView? = nil) -> CGFloat {
        guard !fitting else { return bottom } // Re-entry from the inset setters sees the same allocation and keyboard.
        fitting = true
        defer { fitting = false }
        guard enabled, root.style["display"]?.string != "none", view.window != nil, policy != "overlays-content" else {
            clear(); return 0
        }
        var residual = occupancy
        if root.props["keyboardAvoidance"] == "none" { residual.bar = .null; residual.band = .null }
        if Self.ignoresKeyboard(root), policy == "resizes-content" {
            clear(); return 0
        }
        let depth = residual.bottomDepth(in: allocation)
        guard depth > 0 else { clear(); return 0 }
        var ports: [UIScrollView] = []
        Self.scrollPorts(in: root, atFoot: true, into: &ports)
        if ports.isEmpty, !Self.ignoresKeyboard(root), let fallback,
           Self.reaches(fallback, allocation: allocation, in: view) { ports.append(fallback) }
        if ports.isEmpty {
            clear()
            // Visual resizing can only reserve keyboard space in a scrollport.
            let keys = Occupancy(keyboard: residual.keyboard, docked: residual.docked).bottomDepth(in: allocation)
            bottom = policy == "resizes-visual" && depth == keys ? 0 : depth
            return bottom
        }
        let previous = insets
        insets = [:]
        bottom = 0
        for scroll in ports {
            let key = ObjectIdentifier(scroll)
            let inset = previous[key].flatMap { $0.scroll === scroll ? $0 : nil } ?? Inset(scroll)
            insets[key] = inset
            var system = scroll.adjustedContentInset
            system.bottom -= inset.keyboard.amount
            let port = scroll.convert(scroll.bounds.inset(by: system), to: view).intersection(allocation)
            let depth = PixelGrid.round(residual.bottomDepth(in: port), scale: view.traitCollection.displayScale)
            inset.keyboard.apply(depth, to: scroll)
        }
        for (key, inset) in previous where insets[key] == nil {
            if let scroll = inset.scroll { inset.keyboard.apply(0, to: scroll) }
        }
        return bottom
    }

    /// The vertical scrollers at `node`'s foot, each through boxes at their parent's foot (the root's content box, a deeper
    /// box's bounds), as layout put them, which keep to that edge whatever size they were laid out for. Measured against
    /// the allocation instead, a scroller laid out for a smaller one would end above it, and the fit would keep its root
    /// short of the foot at every later pass.
    private static func scrollPorts(in node: NodeView, atFoot: Bool, root: Bool = true, into ports: inout [UIScrollView]) {
        guard !node.isHidden else { return }
        if atFoot, node.scrollsVertically, !ignoresKeyboard(node), let scroll = node.scrollView {
            ports.append(scroll)
            return
        }
        let foot = root ? node.contentBox().maxY : node.bounds.maxY
        for case let child as NodeView in node.container.subviews {
            let end = node.convert(ControlBars.laid(child), from: child.superview).maxY
            scrollPorts(in: child, atFoot: atFoot && end >= foot - 0.5, root: false, into: &ports)
        }
    }

    private static func reaches(_ scroll: UIScrollView, allocation: CGRect, in view: UIView) -> Bool {
        scroll.window === view.window && scroll.convert(scroll.bounds, to: view).maxY >= allocation.maxY - 1
    }
}

extension NavigationHost {
    func searchOccupancy(in view: UIView) -> SearchClearance.Occupancy? {
        guard let split, let search = split.pairedSearch, search.controller.isActive, splitPrimaryExposed,
              let window = view.window, split.controller.viewIfLoaded?.window === window else { return nil }
        var occupancy = SearchClearance.Occupancy()
        // The window's sampler follows the keyboard as it moves, where a view's own guide moves only when that view lays out
        if let keys = KeyboardSampleIOS.install(in: window).sample, keys.frame.intersects(window.bounds) {
            occupancy.keyboard = view.convert(keys.frame, from: window)
            occupancy.docked = keys.docked
        }
        let bar = search.controller.searchBar
        // A search bar integrated in a navigation or toolbar already participates
        // in platform fitting. The floating UISearchBar publishes its own bounds.
        if bar.window === window, !bar.bounds.isEmpty, !sequence(first: bar as UIView, next: \.superview).contains(where: {
            $0 is UINavigationBar || $0 is UIToolbar || $0.isHidden || $0.alpha < 0.01
        }) {
            occupancy.bar = view.convert(bar.bounds, from: bar)
        } else if occupancy.docked, let field = Self.fieldOverKeys(bar.searchTextField, keys: occupancy.keyboard, in: view) {
            occupancy.bar = field
        }
        return occupancy
    }

    /// The field UIKit carries above the docked keys as a bar's search opens there (iOS 26): a capsule of its own over
    /// the whole window, which the safe area of no view takes, so what lies under it clears it as it clears the keys. The
    /// capsule is the nearest view around the field taller than it that still lies above the keys, else the field.
    private static func fieldOverKeys(_ field: UISearchTextField, keys: CGRect, in view: UIView) -> CGRect? {
        guard field.window === view.window, !field.isHidden, !keys.isNull else { return nil }
        let shown = view.convert(field.bounds, from: field)
        guard shown.height > 0, shown.maxY <= keys.minY + 1, shown.maxY >= keys.minY - 2 * shown.height else { return nil }
        var at = field.superview
        while let holder = at {
            let around = view.convert(holder.bounds, from: holder)
            if around.height > shown.height + 0.5 {
                return around.contains(shown) && around.maxY <= keys.minY + 1 && around.height < 3 * shown.height ? around : shown
            }
            at = holder.superview
        }
        return shown
    }
}

/// A clear child of a search field, resized with it, that calls `resized` as the field's size changes. UIKit moves the
/// field it floats above the keys on animations of its own that lay none of the session's views out: back from the
/// background on an open iPhone Duo it first shows the field as wide as the sidebar and reaching past the keys' top, as
/// it laid it out for the system's snapshots, then lifts and widens it above the keys. What clears the field
/// (`NavigationHost.searchOccupancy`) reads it again at each size it passes through. It does not see a move that keeps
/// the field's size, which UIKit makes with the keys, whose own refit follows them.
final class SearchFieldFollower: UIView {
    private let resized: () -> Void
    private var size: CGSize = .zero

    /// Gives `field` a follower that calls `resized`, unless it has one.
    static func follow(_ field: UISearchTextField, resized: @escaping () -> Void) {
        guard !field.subviews.contains(where: { $0 is SearchFieldFollower }) else { return }
        let follower = SearchFieldFollower(resized: resized)
        follower.frame = field.bounds
        follower.size = field.bounds.size
        follower.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        field.insertSubview(follower, at: 0)
    }

    private init(resized: @escaping () -> Void) {
        self.resized = resized
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        accessibilityElementsHidden = true
    }

    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.size != size else { return }
        size = bounds.size
        resized()
    }
}
#endif
