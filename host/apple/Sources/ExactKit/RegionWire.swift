// Exact u64 identities are decimal strings; JSON owns every copied byte.
#if os(macOS)
import Foundation
import CoreGraphics

package struct RegionFrame: Sendable {
    package let key: UInt64
    package let id: UInt32
    package let kind: String
    package let box: CGRect
    package let extent: CGSize
    package let artifact: UInt64
    // Ordinary TextSelection uses vertical distance first, then horizontal.
    // A giant paragraph contains its early lines even when its midpoint is far.
    package func hitDistance(_ point: CGPoint) -> CGFloat {
        let dy = max(0, max(box.minY - point.y, point.y - box.maxY))
        let dx = max(0, max(box.minX - point.x, point.x - box.maxX))
        return dy * 10000 + dx
    }
}
package struct RegionSnapshot {
    package let incarnation: UInt64
    package let owner: UInt32
    package let content: UInt32
    package let placeholder: UInt32
    package let request: UInt64
    package let source: UInt64
    package let publication: UInt64
    package let current: Bool
    package let frames: [RegionFrame]
    package static func uint(_ value: Any?) -> UInt64? { (value as? String).flatMap(UInt64.init) }
    package init?(_ op: [String: Any]) {
        guard op["op"] as? String == "region", let incarnation = Self.uint(op["incarnation"]),
              let owner = op["owner"] as? UInt32, let content = op["content"] as? UInt32,
              let pending = op["pending"] as? UInt32, let request = Self.uint(op["request"]),
              let source = Self.uint(op["source"]), let publication = Self.uint(op["publication"]),
              let rows = op["frames"] as? [[String: Any]], rows.count <= 4096 else { return nil }
        var frames: [RegionFrame] = []
        for row in rows {
            guard let key = Self.uint(row["key"]), let id = row["id"] as? UInt32,
                  let kind = row["kind"] as? String, let box = row["box"] as? [Double], box.count == 4,
                  let extent = row["extent"] as? [Double], extent.count == 2,
                  (box + extent).allSatisfy(\.isFinite), box[2] >= 0, box[3] >= 0,
                  let artifact = Self.uint(row["artifact"]) else { return nil }
            frames.append(RegionFrame(key: key, id: id, kind: kind,
                box: CGRect(x: box[0], y: box[1], width: box[2], height: box[3]),
                extent: CGSize(width: extent[0], height: extent[1]), artifact: artifact))
        }
        self.incarnation = incarnation; self.owner = owner; self.content = content; placeholder = pending
        self.request = request; self.source = source; self.publication = publication
        current = op["current"] as? Bool ?? false; self.frames = frames
    }
}
package struct RegionShapeRequest: Sendable {
    package let id: UInt64
    package let sourceID: UInt64
    package let source: RegionTextSource
    package let width: CGFloat
    package let height: CGFloat
    package let generation: Int
    package var compact = false
    package var exclusions: [TextFlowShape] = []
    package init(id: UInt64, sourceID: UInt64, source: RegionTextSource, width: CGFloat, height: CGFloat,
                 generation: Int, compact: Bool = false, exclusions: [TextFlowShape] = []) {
        self.id = id; self.sourceID = sourceID; self.source = source; self.width = width; self.height = height
        self.generation = generation; self.compact = compact; self.exclusions = exclusions
    }
}
extension RegionTextSource {
    package static func capture(wire: [String: Any], engine: TextEngine, dark: Bool) -> RegionTextSource? {
        guard let rows = wire["runs"] as? [[String: Any]], rows.count <= 4096,
              let strutRow = wire["strut"] as? [String: Any] else { return nil }
        func run(_ row: [String: Any]) -> Run? {
            guard let size = row["size"] as? Double, size.isFinite, size >= 0,
                  let weight = row["weight"] as? Int, let family = row["family"] as? Int,
                  let spacing = row["spacing"] as? Double, spacing.isFinite else { return nil }
            func settings(_ name: String) -> BatchValue {
                .array((row[name] as? [[Any]] ?? []).compactMap { pair in
                    guard pair.count == 2, let tag = pair[0] as? String, let value = pair[1] as? NSNumber else { return nil }
                    return .array([.string(tag), .number(value.doubleValue)])
                })
            }
            var run = Run(text: row["text"] as? String ?? "", size: size, weight: weight, family: family,
                italic: row["italic"] as? Bool ?? false,
                lineHeight: (row["lineHeight"] as? Double).map { CGFloat($0) }, letterSpacing: spacing,
                numeric: row["numeric"] as? Int ?? 0, ligatures: row["ligatures"] as? Int ?? 0,
                stretch: CGFloat(row["stretch"] as? Double ?? 100),
                variations: FontAxis.opticalSizing(row["opticalSizing"] as? String, FontAxis.of(settings("variations"))),
                features: FontFeature.of(settings("features")),
                color: row[dark ? "darkColor" : "color"] as? [Double],
                decoration: row["decoration"] as? String ?? "", href: row["href"] as? String ?? "")
            // The colour is one its author fixed, not a role (LLP 1115.000 D7.9).
            run.fixedInk = row["fixed"] as? Bool == true
            // Its inline boxes' room beside its text (`Run.inlineStart`, `inlineEnd`).
            if let edges = row["edges"] as? [Double], edges.count == 2, edges.allSatisfy(\.isFinite) {
                run.inlineStart = CGFloat(Float(edges[0])); run.inlineEnd = CGFloat(Float(edges[1]))
            }
            if let c = row["cloneEdges"] as? [Double], c.count == 4, c.allSatisfy(\.isFinite) {
                run.cloneEdges = InlineCloneEdges(start: CGFloat(Float(c[0])), end: CGFloat(Float(c[1])),
                                                  joinStart: CGFloat(Float(c[2])), joinEnd: CGFloat(Float(c[3])))
            }
            // Own decoration style, colour, thickness and inherited underline offset.
            run.decorationSpec.own = DecorationStroke(
                style: TextDecorationStyle(row["decorationStyle"] as? String),
                color: row[dark ? "decorationDarkColor" : "decorationColor"] as? [Double],
                thickness: TextDecorationThickness(json: row["decorationThickness"]),
                fontSize: CGFloat(size)
            )
            run.decorationSpec.underlineOffset = TextUnderlineOffset(json: row["underlineOffset"])
            // Its decorating ancestors' lines, in their strokes (`Run.propagate`).
            if let c = row[dark ? "underlineDarkColor" : "underlineColor"] as? [Double] {
                run.decorationSpec.underline = DecorationStroke(
                    style: TextDecorationStyle(row["underlineStyle"] as? String),
                    color: c,
                    thickness: TextDecorationThickness(json: row["underlineThickness"]),
                    fontSize: CGFloat(row["underlineFontSize"] as? Double ?? 0),
                    boxId: UInt32((row["underlineBox"] as? NSNumber)?.uint32Value ?? 0)
                )
            }
            if let c = row[dark ? "strikeDarkColor" : "strikeColor"] as? [Double] {
                run.decorationSpec.strike = DecorationStroke(
                    style: TextDecorationStyle(row["strikeStyle"] as? String),
                    color: c,
                    thickness: TextDecorationThickness(json: row["strikeThickness"]),
                    fontSize: CGFloat(row["strikeFontSize"] as? Double ?? 0),
                    boxId: UInt32((row["strikeBox"] as? NSNumber)?.uint32Value ?? 0)
                )
            }
            return run
        }
        let runs = rows.compactMap(run)
        guard runs.count == rows.count, let strut = run(strutRow),
              runs.reduce(0, { $0 + $1.text.utf8.count }) <= 8 * 1024 * 1024 else { return nil }
        var spec = Spec(runs: runs, align: wire["align"] as? Int ?? 0,
            lineClamp: wire["lineClamp"] as? Int ?? 0, color: [0,0,0,255],
            overflowWrap: wire["overflowWrap"] as? Int ?? 0,
            direction: wire["direction"] as? Int ?? 0, whiteSpace: wire["whiteSpace"] as? Int ?? 0,
            strut: strut, textIndent: CGFloat(wire["textIndent"] as? Double ?? 0),
            hyphens: wire["hyphens"] as? Int ?? 0, language: wire["language"] as? String ?? "")
        // CSS `text-box`: a region's paragraph is trimmed as any other
        spec.textBoxTrim = wire["textBoxTrim"] as? Int ?? 0
        spec.textBoxOver = wire["textBoxOver"] as? Int ?? 0
        spec.textBoxUnder = wire["textBoxUnder"] as? Int ?? 0
        spec.balance = wire["textWrapStyle"] as? Int == 1
        return capture(spec, engine: engine)
    }
}
#endif
