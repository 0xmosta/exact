// CSS Scroll Snap 1 on Apple's hosts (LLP 1008 §9, "Scroll snap"): along
// one axis, the offsets a scroller's snap areas rest at, and which of them a
// scroll that ends rests at. UIKit asks when a drag ends
// (`IOS/ScrollSnapIOS.swift`), AppKit when a trackpad lifts or a wheel stops
// (`Mac/ScrollSnapMac.swift`). The Linux family's is
// `host/painted/src/presenter/snap.rs`, Android's `Scrolling.kt`'s `snapRest`.
import CoreGraphics
import ExactCore

enum ScrollSnap {
    /// `scroll-snap-type`, as the row spells it: which axes snap, and whether
    /// every rest is a snap position (`mandatory`) or only one near it.
    struct Kind: Equatable {
        var x: Bool, y: Bool, mandatory: Bool
        init?(_ value: String?) {
            let words = (value ?? "none").split(separator: " ")
            switch words.first {
            case "x": (x, y) = (true, false)
            case "y": (x, y) = (false, true)
            case "both": (x, y) = (true, true)
            default: return nil
            }
            mandatory = words.last == "mandatory"
        }
    }

    /// An area's `scroll-snap-align` along one axis: one keyword is both
    /// axes'; of two, the first is the block axis's (y), the second the
    /// inline axis's (x). `nil` for `none`.
    static func align(_ value: String?, vertical: Bool) -> String? {
        let words = (value ?? "none").split(separator: " ").map(String.init)
        let word = words.count == 2 ? words[vertical ? 0 : 1] : words.first ?? "none"
        return word == "none" ? nil : word
    }

    /// Whether a box with these `overflow-x` and `overflow-y` is a scroll
    /// container, which captures the snap areas inside it: `hidden` is one,
    /// `clip` is not (CSS Overflow 3 §3.1).
    static func ownsAreas(_ x: String?, _ y: String?) -> Bool {
        [x, y].contains { ["auto", "scroll", "hidden"].contains($0 ?? "visible") }
    }

    /// The offsets one area rests at, `from` through `to`, whether a snap may
    /// not pass over them (`scroll-snap-stop: always`), and its node (0 for a
    /// list's row that is not mounted).
    struct Area: Equatable {
        var from: CGFloat, to: CGFloat, stop: Bool, id: UInt32 = 0
    }

    /// An area spanning `lo..<hi` along the axis, in the coordinates of the
    /// snapport's start, in a snapport `port` long whose start may rest in
    /// `range`. One no longer than the snapport rests at one offset, its start,
    /// centre or end at the snapport's; a longer one at any offset while it
    /// covers the snapport (§5.2.2's "snap area larger than the snapport").
    static func area(lo: CGFloat, hi: CGFloat, align: String, stop: Bool, port: CGFloat, range: ClosedRange<CGFloat>, id: UInt32 = 0) -> Area {
        let wide = hi - lo > port
        let at = wide ? lo : align == "end" ? hi - port : align == "center" ? (lo + hi - port) / 2 : lo
        let from = min(range.upperBound, max(range.lowerBound, at))
        let to = wide ? min(range.upperBound, max(from, hi - port)) : from
        return Area(from: from, to: to, stop: stop, id: id)
    }

    /// Where a scroller last came to rest along one axis: the node of the
    /// area it rested on (0 for none, or a list's row that is not mounted)
    /// and the position.
    struct Rested: Equatable {
        var id: UInt32 = 0, at: CGFloat = 0
        init(id: UInt32 = 0, at: CGFloat = 0) { self.id = id; self.at = at }
        /// Resting at `position` among `areas`: on the area `kept` names where it rests there too, else on the first that does.
        init(_ position: CGFloat, in areas: [Area], kept: UInt32 = 0) {
            func on(_ area: Area) -> Bool { position >= area.from - 0.5 && position <= area.to + 0.5 }
            self.init(id: (areas.first { kept != 0 && $0.id == kept && on($0) } ?? areas.first(where: on))?.id ?? 0, at: position)
        }
    }

    /// One scroll view's snapping: where it rests, and a re-snap it owes.
    /// A scroll view that replaces it, or goes to another node, starts anew.
    final class State {
        /// Where it last came to rest along x and y.
        var rested = [Rested(), Rested()]
        /// A commit turned `scroll-snap-type` mandatory, and the scroller
        /// has not been re-snapped since: a mandatory scroller is snapped
        /// whenever no scroll is under way (CSS Scroll Snap 1 §4.1.2). It
        /// is owed past the commit while a scroll holds the scroller or it
        /// has no layout box.
        private(set) var typeChangeOwed = false

        /// A commit changed the type to `kind`. An axis that no longer
        /// snaps rests on no area.
        func kindChanged(to kind: Kind?) {
            if kind?.x != true { rested[0] = Rested() }
            if kind?.y != true { rested[1] = Rested() }
            typeChangeOwed = kind?.mandatory == true
        }

        /// The re-snap was judged.
        func finishTypeChange() { typeChangeOwed = false }
    }

    /// CSS Scroll Snap 1 §4.1.3, a re-snap after layout changes: a scroller
    /// that `rested` on an area and is now at `current` goes where that area
    /// now rests, when layout moved it; when the area went and the scroller is
    /// still where it rested, to the position nearest. `typeChanged`, a
    /// commit turned the type mandatory, which is always snapped (§4.1.2):
    /// unless the area it rested on moved, it goes to the position nearest.
    /// `nil`: it stays.
    static func resnap(_ areas: [Area], rested: Rested, current: CGFloat, mandatory: Bool, port: CGFloat,
                       typeChanged: Bool = false) -> CGFloat? {
        func nearest() -> CGFloat? { rest(areas, projected: current, release: current, mandatory: mandatory, port: port) }
        let kept = rested.id == 0 ? [] : areas.filter { $0.id == rested.id }
        guard !kept.isEmpty else { return typeChanged || (rested.id != 0 && abs(current - rested.at) < 0.5) ? nearest() : nil }
        guard let at = rest(kept, projected: current, release: current, mandatory: true, port: port), abs(at - rested.at) > 0.5 else {
            return typeChanged ? nearest() : nil
        }
        return at
    }

    /// How near a `proximity` snap's position must be to where the scroll
    /// would rest: a third of the snapport.
    static let proximity: CGFloat = 1 / 3

    /// The speed from which a release is a flick, in points per millisecond:
    /// Android's minimum fling velocity, 50 dp a second
    /// (`ViewConfiguration.getScaledMinimumFlingVelocity`).
    static let flick: CGFloat = 0.05

    /// The way a release at `velocity` (points per millisecond, positive as
    /// the offset grows) flicks: 1, −1, or 0 for none.
    static func way(_ velocity: CGFloat) -> CGFloat {
        abs(velocity) < flick || !velocity.isFinite ? 0 : velocity > 0 ? 1 : -1
    }

    /// Where a scroll released at `release` and projected to rest at
    /// `projected` comes to rest among `areas`, or `nil` to rest where it
    /// would. The position nearest the projection (the smaller of two as
    /// near); for a flick `way` (1 as the offset grows, −1 back), at least the
    /// first position past `start`, where the drag began, that way; then
    /// short of the first `always` position past the release in the way it
    /// goes (§6.2); and for `proximity`, only within a third of the snapport
    /// of the projection.
    static func rest(_ areas: [Area], projected: CGFloat, release: CGFloat, start: CGFloat? = nil, way: CGFloat = 0,
                     mandatory: Bool, port: CGFloat) -> CGFloat? {
        func at(_ a: Area) -> CGFloat { min(a.to, max(a.from, projected)) }
        guard var rest = areas.map(at).min(by: { a, b in
            let da = abs(a - projected), db = abs(b - projected)
            return da < db || (da == db && a < b)
        }) else { return nil }
        // A move under half a point is none: positions from layout are fractional.
        let e: CGFloat = 0.5
        // A flick that would rest back where its drag began, or behind, goes
        // on to the next position its way, as a UIKit pager's does.
        let from = start ?? release
        if way != 0, way * (rest - from) <= e, let next = areas.compactMap({ a -> CGFloat? in
            let p = min(a.to, max(a.from, from + way * 2 * e))
            return way * (p - from) > e ? p : nil
        }).min(by: { way * $0 < way * $1 }) {
            rest = next
        }
        if rest > release + e, let stop = areas.filter(\.stop).compactMap({ $0.from > release + e ? $0.from : $0.to > release + e ? $0.to : nil }).min() {
            rest = min(rest, stop)
        }
        if rest < release - e, let stop = areas.filter(\.stop).compactMap({ $0.to < release - e ? $0.to : $0.from < release - e ? $0.from : nil }).max() {
            rest = max(rest, stop)
        }
        if !mandatory, abs(rest - projected) > port * proximity { return nil }
        return rest
    }
}

#if os(macOS) || os(iOS) || os(tvOS)
extension Presenter {
    typealias SnapKinds = [UInt32: (state: ScrollSnap.State, kind: ScrollSnap.Kind?)]

    /// The `scroll-snap-type` of each scroller whose style `batch` changes
    /// it in, read before the batch applies. Its state identifies the scroll
    /// view: one made or renewed in the batch has no earlier type to change.
    func snapKindsBefore(_ batch: Batch) -> SnapKinds {
        guard !scrollers.isEmpty else { return [:] }
        var before: SnapKinds = [:]
        for op in batch.ops where op.op == .style && scrollers.contains(op.id) {
            guard let node = views[op.id], let state = node.scrollSnap,
                  node.style["scroll_snap_type"]?.string != op.style["scroll_snap_type"]?.string else { continue }
            before[op.id] = (state, ScrollSnap.Kind(node.style["scroll_snap_type"]?.string))
        }
        return before
    }

    /// Once the batch has applied: each scroller whose type differs from `before` (`ScrollSnap.State.kindChanged`).
    func noteSnapTypeChanges(_ before: SnapKinds) {
        for (id, previous) in before {
            guard let node = views[id], node.scrollSnap === previous.state else { continue }
            let kind = ScrollSnap.Kind(node.style["scroll_snap_type"]?.string)
            if kind != previous.kind { previous.state.kindChanged(to: kind) }
            if previous.state.typeChangeOwed { snapOwed.insert(id) }
        }
    }

    /// As the `outermost` batch ends, once its offsets are written: the
    /// re-snaps owed (`ScrollSnap.State.typeChangeOwed`), each where its
    /// scroller can be judged. One a scroll or a missing layout box holds
    /// stays for a later batch, or the scroll's end (`NodeView.finishPendingSnap`).
    func settleOwedSnaps(_ outermost: Bool = true) {
        guard outermost, !snapOwed.isEmpty else { return }
        for id in snapOwed { views[id]?.resnap(layout: false) }
        snapOwed = snapOwed.filter { views[$0]?.scrollSnap?.typeChangeOwed == true }
    }
}
#endif
