// @ref LLP 1127.000 D2 and LLP 1123 D7 — what a paired search's floating field and keys occupy.
#if os(iOS)
import ExactKit
import UIKit

enum SearchClearance {
    struct Occupancy {
        var keyboard: CGRect = .null
        var docked = false
        var bar: CGRect = .null

        func bottomDepth(in port: CGRect) -> CGFloat {
            guard !port.isEmpty else { return 0 }
            let keys = docked ? keyboard.intersection(port) : .null
            let search = bar.intersection(port)
            let reachesBottom = !search.isNull && search.maxY >= port.maxY - 1
            let aboveKeys = !search.isNull && !keys.isNull && bar.maxY <= keyboard.maxY && bar.maxY >= keyboard.minY - bar.height
            let obstruction = reachesBottom || aboveKeys ? keys.union(search) : keys
            return obstruction.isNull ? 0 : max(0, port.maxY - obstruction.minY)
        }

        func floatingKeyboard(in port: CGRect) -> CGRect? {
            let overlap = keyboard.intersection(port)
            return docked || overlap.isEmpty ? nil : overlap
        }
    }

    /// Whether `node` ignores the keyboard's safe area (`-exact-safe-area-ignore`).
    static func ignoresKeyboard(_ node: NodeView) -> Bool {
        Int(node.style["safe_area_ignore"]?.number ?? 0) & 2 != 0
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

    /// The paired search's list stack, search and occupancy when `route` is its owner on top of the sidebar's stack
    /// while the search is active and the sidebar shows. Detail, inspector, pushed sidebar routes and presented sheets
    /// return `nil`, so they keep their own D7 policy (LLP 1123 D3, D7, "Paired search"; LLP 1127.000 D2).
    func pairedSearchOccupancy(for route: RouteController, in view: UIView) -> (stack: UIView, search: HeaderSearch, occupancy: SearchClearance.Occupancy)? {
        guard let split, let search = split.pairedSearch,
              route === split.searchOwner, route.surface === view,
              let nav = route.navigationController, nav === split.list, nav.topViewController === route,
              let occupancy = searchOccupancy(in: view),
              let stack = nav.viewIfLoaded, stack.window === view.window else { return nil }
        return (stack, search, occupancy)
    }

    /// The search owner as the visible fallback list, which takes the paired search's rule while the results hide.
    func pairedFallbackOccupancy(for route: RouteController, in view: UIView) -> (stack: UIView, occupancy: SearchClearance.Occupancy)? {
        guard let (stack, search, occupancy) = pairedSearchOccupancy(for: route, in: view), search.results?.visible != true else { return nil }
        return (stack, occupancy)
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
