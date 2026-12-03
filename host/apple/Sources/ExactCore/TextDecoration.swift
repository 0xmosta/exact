// CSS Text Decoration 3/4 run decoration data (LLP 1001): style, colour,
// thickness and inherited underline offset for own and propagated lines.
import CoreGraphics
import Foundation

package enum TextDecorationStyle: UInt8, Hashable, Sendable {
    case solid, double, dotted, dashed, wavy

    package init(_ name: String?) {
        switch name?.lowercased() {
        case "double": self = .double
        case "dotted": self = .dotted
        case "dashed": self = .dashed
        case "wavy": self = .wavy
        default: self = .solid
        }
    }

    package init(_ value: BatchValue) {
        self.init(value.string)
    }
}

package enum TextDecorationThickness: Hashable, Sendable {
    case auto
    case fromFont
    case points(CGFloat)
    case percent(CGFloat)

    package init(_ value: BatchValue) {
        switch value {
        case .string(let s):
            self = s.lowercased() == "from-font" ? .fromFont : .auto
        case .number(let n) where n.isFinite && n >= 0:
            self = .points(CGFloat(n))
        case .object(let o):
            if let p = o["pct"]?.number, p.isFinite, p >= 0 { self = .percent(CGFloat(p)) }
            else { self = .auto }
        default:
            self = .auto
        }
    }

    package init(json: Any?) {
        switch json {
        case let s as String:
            self = s.lowercased() == "from-font" ? .fromFont : .auto
        case let n as NSNumber where n.doubleValue.isFinite && n.doubleValue >= 0:
            self = .points(CGFloat(n.doubleValue))
        case let o as [String: Any]:
            if let p = (o["pct"] as? NSNumber)?.doubleValue, p.isFinite, p >= 0 { self = .percent(CGFloat(p)) }
            else { self = .auto }
        default:
            self = .auto
        }
    }

    /// Resolves to a non-negative stroke width in points; nil when zero.
    package func resolve(fontSize: CGFloat, fontThickness: CGFloat) -> CGFloat? {
        let fallback = max(0.5, fontSize / 16)
        let width: CGFloat
        switch self {
        case .auto:
            width = fontThickness > 0 ? fontThickness : max(1, fallback)
        case .fromFont:
            width = fontThickness > 0 ? fontThickness : fallback
        case .points(let px):
            width = px
        case .percent(let pct):
            width = fontSize * pct / 100
        }
        return width > 0 ? width : nil
    }
}

package enum TextUnderlineOffset: Hashable, Sendable {
    case auto
    case fixed(px: Double, pct: Double)
    case calc(CalculatedLength)

    package init(_ value: BatchValue) {
        switch value {
        case .number(let n) where n.isFinite:
            self = .fixed(px: n, pct: 0)
        case .calculation(let c):
            self = .calc(c)
        case .object(let o):
            if let c = CalculatedLength(o) { self = .calc(c) }
            else if o["pct"] != nil || o["px"] != nil {
                self = .fixed(px: o["px"]?.number ?? 0, pct: o["pct"]?.number ?? 0)
            } else { self = .auto }
        default:
            self = .auto
        }
    }

    package init(json: Any?) {
        switch json {
        case let n as NSNumber where n.doubleValue.isFinite:
            self = .fixed(px: n.doubleValue, pct: 0)
        case let o as [String: Any]:
            let mapped = o.mapValues(Self.batch)
            if let c = CalculatedLength(mapped) { self = .calc(c) }
            else if o["pct"] != nil || o["px"] != nil {
                self = .fixed(px: (o["px"] as? NSNumber)?.doubleValue ?? 0,
                              pct: (o["pct"] as? NSNumber)?.doubleValue ?? 0)
            } else { self = .auto }
        default:
            self = .auto
        }
    }

    private static func batch(_ value: Any) -> BatchValue {
        switch value {
        case let s as String: return .string(s)
        case let n as NSNumber: return .number(n.doubleValue)
        case let a as [Any]: return .array(a.map(batch))
        case let o as [String: Any]: return .object(o.mapValues(batch))
        default: return .null
        }
    }

    /// Distance in points from the alphabetic baseline (positive is downward); nil is `auto`.
    package func resolve(fontSize: CGFloat) -> CGFloat? {
        switch self {
        case .auto: return nil
        case .fixed(let px, let pct): return CGFloat(px) + CGFloat(pct) * fontSize / 100
        case .calc(let c): return c.length(basis: fontSize)
        }
    }

    package static func == (lhs: TextUnderlineOffset, rhs: TextUnderlineOffset) -> Bool {
        switch (lhs, rhs) {
        case (.auto, .auto): return true
        case (.fixed(let a, let b), .fixed(let c, let d)): return a == c && b == d
        case (.calc(let a), .calc(let b)): return a == b
        default: return false
        }
    }

    package func hash(into hasher: inout Hasher) {
        switch self {
        case .auto: hasher.combine(0 as UInt8)
        case .fixed(let px, let pct):
            hasher.combine(1 as UInt8); hasher.combine(px); hasher.combine(pct)
        case .calc(let c):
            hasher.combine(2 as UInt8); hasher.combine(c.expression); hasher.combine(c.environment)
        }
    }
}

/// One decorating box's stroke specification (style, colour, thickness, box font size).
package struct DecorationStroke: Hashable, Sendable {
    package var style: TextDecorationStyle = .solid
    /// Nil for an own decoration means `currentcolor` (the run's foreground).
    package var color: [Double]? = nil
    package var thickness: TextDecorationThickness = .auto
    /// The decorating box's `font-size` in points for `%` thickness (CSS Text Decoration 4 §2.4).
    /// Zero falls back to the painted run's font size.
    package var fontSize: CGFloat = 0
    /// Identity of the decorating box for merging contiguous runs on one line.
    package var boxId: UInt32 = 0

    package init(style: TextDecorationStyle = .solid, color: [Double]? = nil,
                 thickness: TextDecorationThickness = .auto, fontSize: CGFloat = 0, boxId: UInt32 = 0) {
        self.style = style; self.color = color; self.thickness = thickness
        self.fontSize = fontSize; self.boxId = boxId
    }

    package var isNativeDefault: Bool { style == .solid && thickness == .auto }
}

/// All own and propagated decoration paint data for a single `Run`.
package struct RunDecoration: Hashable, Sendable {
    package var own = DecorationStroke()
    package var underlineOffset: TextUnderlineOffset = .auto
    package var underline: DecorationStroke? = nil
    package var strike: DecorationStroke? = nil

    package init() {}

    package var isDefault: Bool {
        own == DecorationStroke() && underlineOffset == .auto && underline == nil && strike == nil
    }
}

extension Run {
    /// Propagated underline colour from the nearest decorating ancestor (`Run.propagate`).
    package var underlineColor: [Double]? {
        get { decorationSpec.underline?.color }
        set {
            if let newValue {
                if decorationSpec.underline == nil { decorationSpec.underline = DecorationStroke(color: newValue) }
                else { decorationSpec.underline?.color = newValue }
            } else {
                decorationSpec.underline = nil
            }
        }
    }

    /// Propagated line-through colour from the nearest decorating ancestor (`Run.propagate`).
    package var strikeColor: [Double]? {
        get { decorationSpec.strike?.color }
        set {
            if let newValue {
                if decorationSpec.strike == nil { decorationSpec.strike = DecorationStroke(color: newValue) }
                else { decorationSpec.strike?.color = newValue }
            } else {
                decorationSpec.strike = nil
            }
        }
    }

    /// Adds the lines a decorating ancestor box draws through this run
    /// (CSS Text Decoration 3 §2.1: propagated, not inherited), in that
    /// box's `color`, style and thickness. Called from the nearest box outward:
    /// where boxes draw the same line, the nearest box wins, and a run's own
    /// line shows over any box's.
    package mutating func propagate(_ lines: String, stroke: DecorationStroke) {
        if lines.contains("underline"), decorationSpec.underline == nil { decorationSpec.underline = stroke }
        if lines.contains("line-through"), decorationSpec.strike == nil { decorationSpec.strike = stroke }
    }

    /// Convenience for solid `auto`-thickness ancestor lines in `color`.
    package mutating func propagate(_ lines: String, color: [Double]) {
        propagate(lines, stroke: DecorationStroke(color: color))
    }

    /// Conservative vertical reach (above baseline, below baseline) of custom
    /// decorations for dirty-rect line culling.
    package var decorationReach: (above: CGFloat, below: CGFloat) {
        var above: CGFloat = 0, below: CGFloat = 0
        func extend(_ stroke: DecorationStroke, isUnderline: Bool) {
            let basis = stroke.fontSize > 0 ? stroke.fontSize : size
            let t = stroke.thickness.resolve(fontSize: basis, fontThickness: basis / 16) ?? 0
            guard t > 0 else { return }
            let extra: CGFloat = switch stroke.style {
            case .solid, .dotted, .dashed: t / 2
            case .double: t * 2 + max(1, t)
            case .wavy: max(1, t * 1.25) + t
            }
            if isUnderline {
                let off = decorationSpec.underlineOffset.resolve(fontSize: size) ?? max(1, t)
                if off < 0 { above = max(above, -off + extra) }
                else { below = max(below, off + t + extra) }
            } else {
                above = max(above, size * 0.5 + extra)
                below = max(below, extra)
            }
        }
        if decoration.contains("underline") || (!href.isEmpty && decoration.isEmpty) {
            extend(decorationSpec.own, isUnderline: true)
        } else if let u = decorationSpec.underline {
            extend(u, isUnderline: true)
        }
        if decoration.contains("line-through") {
            extend(decorationSpec.own, isUnderline: false)
        } else if let s = decorationSpec.strike {
            extend(s, isUnderline: false)
        }
        return (above, below)
    }
}
