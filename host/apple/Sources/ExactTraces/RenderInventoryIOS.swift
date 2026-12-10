#if canImport(UIKit)
import ExactCore
import ExactKit
import QuartzCore
import UIKit

extension FrameSampler {
    /// What in `window` costs the render server work of its own each frame
    /// it composites it, read once, when a recording stops, so a frame shown
    /// late can be matched to what was on screen at its `offset`. Its counts
    /// and names are the scroll-feel recorder's render inventory's
    /// (`host/apple/feel/render.m`, LLP 1144 D6), which `bench/scroll-render`
    /// holds the two to:
    ///
    /// - `mounted`, the layers neither hidden nor transparent with their
    ///   ancestors, nor masked by an empty mask, which the render server
    ///   skips; `layers`, those whose bounds, clipped by their
    ///   `masksToBounds` ancestors and the window, are not empty; `bounds`,
    ///   those clipped bounds summed in device pixels.
    /// - `features`, the count and clipped pixels of the layers with each
    ///   feature that can need an offscreen pass: a mask, group opacity over
    ///   sublayers, a shadow without a `shadowPath`, a rounded corner that
    ///   clips sublayers, a filter or a compositing filter that blends,
    ///   rasterization, and a material, counted once as its
    ///   `UIVisualEffectView` and never by its own layers.
    /// - `private`, the backdrop layers (`CABackdropLayer`, which renders what
    ///   lies behind it first) and portal layers (another part of the tree
    ///   rendered again): private classes, told by name in a development
    ///   build only (LLP 1035.003), and `unavailable` elsewhere.
    ///
    /// The rows place each of those kinds, and a Metal layer (MapKit's map),
    /// which the GPU draws itself: one per kind, place and node, its layers'
    /// extent merged, and how many of them the window shows and their clipped
    /// area in device pixels, to a hundredth. `features` sums each kind's
    /// rows, its pixels rounded, so a budget summed over every row and rounded
    /// agrees with it. `content` rows are under the
    /// followed scroller's `content` layers (`Presenter.scrollContent`, else
    /// the scroller's own), in its content coordinates, wherever they lie in
    /// it; `fixed` rows (bars, overlays, the scroller's own edge effects) in
    /// the window's, those inside it. A list that builds its rows as they
    /// scroll in has only those near the viewport.
    ///
    /// A trace reads a layer under an animation at its presentation values and
    /// merges and caps its rows (`collapse`); the agent's `perf render` reads
    /// model values only, so two reads of a settled screen agree, and keeps
    /// every row (LLP 1144 D10).
    static func renderInventory(in window: UIWindow, scroller: UIScrollView?, content: [CALayer]? = nil, collapse: Bool = true, presentation: Bool = true) -> [String: Any] {
        var rows: [String: RenderRow] = [:], order: [String] = []
        var mounted = 0, layers = 0, bounds = 0
        let contentSpace = scroller?.layer, holders = content ?? scroller.map { [$0.layer] } ?? [], root = window.layer
        let scale = Double(window.traitCollection.displayScale)
        func walk(_ layer: CALayer, node: String, inContent: Bool, clip: CGRect, opacity: Float, inMaterial: Bool) {
            // An animating layer's own presentation values, as the recorder reads them
            let read = presentation && layer.animationKeys()?.isEmpty == false ? layer.presentation() ?? layer : layer
            let shown = opacity * read.opacity
            guard !read.isHidden, shown > 0, layer.mask.map({ !$0.bounds.isEmpty }) ?? true else { return }
            mounted += 1
            let node = (layer.delegate as? NodeView).map { $0.props["testId"] ?? $0.props["id"].map { "#\($0)" } ?? "node \($0.id)" } ?? node
            let inContent = inContent || holders.contains { $0 === layer }
            let rect = read === layer ? layer.convert(layer.bounds, to: root) : read.convert(read.bounds, to: root.presentation() ?? root)
            let visible = rect.intersection(clip)
            let drawn = !visible.isNull && visible.width > 0 && visible.height > 0
            let effect = layer.delegate as? UIVisualEffectView, material = effect != nil && !inMaterial
            var kinds = privateKinds(layer)
            if material { kinds.append("material") } else if !inMaterial { kinds += renderCosts(read) }
            let pixels = drawn ? hundredths(Double(visible.width * visible.height) * scale * scale) : 0
            if drawn {
                layers += 1
                bounds += pixels
            }
            if !kinds.isEmpty {
                let space = inContent ? contentSpace! : root
                let frame = read === layer ? layer.convert(layer.bounds, to: space) : read.convert(read.bounds, to: space.presentation() ?? space)
                if inContent || frame.intersects(window.bounds) {
                    for kind in kinds {
                        let place = inContent ? "content" : "fixed", key = "\(kind) \(place) \(node)"
                        var row = rows[key] ?? RenderRow(kind: kind, place: place, node: node, top: frame.minY, bottom: frame.maxY, count: 0)
                        if row.count == 0 { order.append(key) }
                        row.top = min(row.top, frame.minY); row.bottom = max(row.bottom, frame.maxY); row.count += 1
                        if drawn { row.shown += 1; row.pixels += pixels }
                        rows[key] = row
                    }
                }
            }
            let inner = read.masksToBounds ? clip.intersection(rect) : clip
            // A material's own layers (its backdrop, tint and overlays) are the material; its content view is the app's
            let contentView = material ? effect?.contentView.layer : nil
            for sublayer in layer.sublayers ?? [] {
                walk(sublayer, node: node, inContent: inContent, clip: inner, opacity: shown,
                     inMaterial: inMaterial || (material && sublayer !== contentView))
            }
        }
        walk(root, node: "", inContent: false, clip: window.bounds, opacity: 1, inMaterial: false)
        let all = order.compactMap { rows[$0] }
        let kept = collapse ? Array(collapsed(all).prefix(renderRowsKept)) : ordered(all)
        // A kind's features are its rows' sums, so a budget summed over every row agrees with them
        func count(_ kind: String) -> [Double] {
            let mine = all.filter { $0.kind == kind }
            return [Double(mine.reduce(0) { $0 + $1.shown }), Double(wholePixels(mine.reduce(0) { $0 + $1.pixels }))]
        }
        var hidden: [String: Any] = [:]
        let classes: [(String, AnyClass?)] = [("backdrop", backdropClass), ("portal", portalClass)]
        for (kind, cls) in classes { hidden[kind] = cls == nil ? "unavailable" : count(kind) }
        return ["mounted": mounted, "layers": layers, "bounds": Double(wholePixels(bounds)),
                "features": Dictionary(uniqueKeysWithValues: renderFeatures.map { ($0, count($0)) }), "private": hidden,
                "columns": renderColumns,
                "rows": kept.map { [$0.kind, $0.place, $0.node, ($0.top * 10).rounded() / 10, (($0.bottom - $0.top) * 10).rounded() / 10,
                                    $0.count, $0.shown, Double($0.pixels) / 100] as [Any] }]
    }

    /// An area in device pixels as whole hundredths of one, which add up the same in any order: the unit every area
    /// here is kept in, as the scroll-feel recorder's inventory keeps it (`render.m`), and a row's `pixels` reads
    static func hundredths(_ pixels: Double) -> Int { Int((pixels * 100).rounded()) }

    /// Hundredths of a device pixel in whole pixels, half up
    static func wholePixels(_ hundredths: Int) -> Int { (hundredths + 50) / 100 }

    struct RenderRow {
        let kind: String, place: String, node: String
        /// `pixels` in hundredths of a device pixel (`hundredths`)
        var top: Double, bottom: Double, count: Int, shown = 0, pixels = 0
    }

    /// `rows`, fixed then by top, a kind more than `renderNodesKept` nodes have
    /// in one place (a mask on each paragraph of a screen's text) as one
    /// row of their span and count.
    static func collapsed(_ rows: [RenderRow]) -> [RenderRow] {
        var grouped: [String: [RenderRow]] = [:]
        for row in rows { grouped["\(row.kind) \(row.place)", default: []].append(row) }
        return ordered(grouped.values.flatMap { group -> [RenderRow] in
            guard group.count > renderNodesKept, let first = group.first else { return group }
            return [RenderRow(kind: first.kind, place: first.place, node: "\(group.count) nodes", top: group.map(\.top).min() ?? 0,
                              bottom: group.map(\.bottom).max() ?? 0, count: group.reduce(0) { $0 + $1.count },
                              shown: group.reduce(0) { $0 + $1.shown }, pixels: group.reduce(0) { $0 + $1.pixels })]
        })
    }

    /// The fixed rows first, which every frame shows, then the content's down the scroller
    static func ordered(_ rows: [RenderRow]) -> [RenderRow] {
        let order = { (row: RenderRow) in (row.place == "fixed" ? 0 : 1, row.top, row.kind) }
        return rows.sorted { order($0) < order($1) }
    }

    static let renderRowsKept = 40
    /// The nodes a kind keeps rows of in one place before it is one row
    static let renderNodesKept = 4
    /// The features the inventory counts, in the recorder's order (render.m)
    static let renderFeatures = ["mask", "group", "shadow", "corner", "filter", "rasterize", "material"]

    /// The offscreen passes `layer` itself can need, and whether it is a Metal layer, outside any material.
    static func renderCosts(_ layer: CALayer) -> [String] {
        var kinds: [String] = []
        let sublayers = layer.sublayers?.isEmpty == false
        if layer is CAMetalLayer { kinds.append("metal") }
        if layer.mask != nil { kinds.append("mask") }
        if layer.opacity < 1, layer.allowsGroupOpacity, sublayers { kinds.append("group") }
        if layer.shadowOpacity > 0, layer.shadowPath == nil { kinds.append("shadow") }
        if layer.cornerRadius > 0, layer.masksToBounds, sublayers { kinds.append("corner") }
        // A compositing filter other than the normal blend mode (render.m's `blends`)
        let blends = layer.compositingFilter.map { ($0 as? String).map { $0 != "normalBlendMode" } ?? true } ?? false
        if layer.filters?.isEmpty == false || blends { kinds.append("filter") }
        if layer.shouldRasterize { kinds.append("rasterize") }
        return kinds
    }

    // Core Animation's backdrop and portal layers are private classes, told by
    // name in a development build only (LLP 1035.003)
    #if EXACT_INSPECT
    static let backdropClass: AnyClass? = NSClassFromString("CABackdropLayer")
    static let portalClass: AnyClass? = NSClassFromString("CAPortalLayer")
    #else
    static let backdropClass: AnyClass? = nil
    static let portalClass: AnyClass? = nil
    #endif

    /// Whether `layer` is a backdrop or a portal layer, where this build can tell
    static func privateKinds(_ layer: CALayer) -> [String] {
        var kinds: [String] = []
        if let backdropClass, layer.isKind(of: backdropClass) { kinds.append("backdrop") }
        if let portalClass, layer.isKind(of: portalClass) { kinds.append("portal") }
        return kinds
    }
}
#endif
