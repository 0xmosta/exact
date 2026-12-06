// @exact/maps on Apple (LLP 1133.021 D1-D5, §12; amended 2026-12-02): `exact-map` is an
// `MKMapView`, its pins MapKit's `MKMarkerAnnotationView`s and its badged markers reusable
// native pill `MKAnnotationView` subviews reacting live to Dark Mode and Dynamic Type.
//
// - The camera is a centre and a Web Mercator zoom (D1): MapKit's world is
//   `MKMapSize.world.width` (2^28) map points wide, which is 256 × 2^20, so
//   at zoom z one point spans 2^(20 - z) map points.
// - A camera prop moves the map only when its value changes, and only that
//   prop: a new `zoom` zooms about the centre the map shows now (D1).
// - `moveend` is `mapView(_:regionDidChangeAnimated:)`, whoever moved the
//   map; `change` is a selection the person made, never one a prop asked for.
// - Under the agent (unless bound with `--bind maps`) the map's content is
//   replaced by plain tiles, an `MKTileOverlay` that `canReplaceMapContent`
//   (§12), so a screenshot is stable and offline; the markers stay native.
// - Each marker is a part named by its id (§9 item 3): the map answers
//   `exactPartIds` with those ids and `exactPart:` with the marker's
//   annotation view, where a drive's real input lands.
// - Authored `apple.mapType` and `apple.emphasisStyle` set `preferredConfiguration`
//   before the first hatch call and restore the prior configuration when cleared.
// - The hatch (D5) is given the `MKMapView` after it is made and after each
//   props change; the module owns its delegate, the annotations it added, and
//   `preferredConfiguration` while either style word is authored.
import ExactPackage
import Foundation
import ImageIO
import MapKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

public final class MapsModule: NSObject, ExactPackage {
    /// The app's access hatch (D5): the map, after it is made and after each
    /// props change.
    public static var hatch: ((MKMapView) -> Void)?

    let context: ExactPackageContext
    private var maps: [String: MapView] = [:]

    public init(context: ExactPackageContext) {
        self.context = context
        super.init()
    }

    public func later(_ name: String, _ args: [String: Any], preferred: Any?, reply: @escaping ([String: Any]) -> Void) {
        reply(["error": "NotSupportedError"])
    }

    public func view(_ tag: String, id: String, props: [String: String], events: ExactPackageEvents) throws -> ExactPackageView {
        guard tag == "exact-map" else { throw ExactPackageRefusal("no view \(tag)") }
        let style = try MapStyle.parse(props)
        let map = MapView(id: id, plain: context.agent, style: style, events: events, log: context.log)
        maps[id] = map
        try map.setProps(props)
        events.load()
        return map
    }

    public func destroy(_ done: @escaping () -> Void) {
        maps = [:]
        done()
    }
}

// MARK: CSS color and badge data model

struct RGBA: Equatable {
    let r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat

    var luminance: CGFloat {
        func lin(_ c: CGFloat) -> CGFloat { c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    var cgColor: CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }
    #if os(macOS)
    var platformColor: NSColor { NSColor(srgbRed: r, green: g, blue: b, alpha: a) }
    #else
    var platformColor: UIColor { UIColor(red: r, green: g, blue: b, alpha: a) }
    #endif
}

struct SchemeColor: Equatable {
    let light: RGBA
    let dark: RGBA

    func resolved(dark isDark: Bool) -> RGBA { isDark ? dark : light }

    static func parse(_ raw: String?) -> SchemeColor? {
        guard let raw else { return nil }
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        if s.lowercased().hasPrefix("light-dark("), s.hasSuffix(")") {
            let inner = String(s.dropFirst("light-dark(".count).dropLast())
            var depth = 0
            var split: String.Index?
            for idx in inner.indices {
                let c = inner[idx]
                if c == "(" { depth += 1 }
                else if c == ")" { depth -= 1 }
                else if c == ",", depth == 0 {
                    if split != nil { return nil }
                    split = idx
                }
            }
            guard let split, depth == 0 else { return nil }
            let lhs = String(inner[..<split])
            let rhs = String(inner[inner.index(after: split)...])
            guard let l = parseAtomic(lhs), let d = parseAtomic(rhs) else { return nil }
            return SchemeColor(light: l, dark: d)
        }
        guard let single = parseAtomic(s) else { return nil }
        return SchemeColor(light: single, dark: single)
    }

    private static func parseAtomic(_ raw: String) -> RGBA? {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.hasPrefix("#") {
            let hex = String(s.dropFirst())
            let chars = Array(hex)
            func byte(_ hi: Character, _ lo: Character) -> CGFloat? {
                guard let v = UInt8(String([hi, lo]), radix: 16) else { return nil }
                return CGFloat(v) / 255.0
            }
            switch chars.count {
            case 3:
                guard let r = byte(chars[0], chars[0]), let g = byte(chars[1], chars[1]), let b = byte(chars[2], chars[2]) else { return nil }
                return RGBA(r: r, g: g, b: b, a: 1)
            case 4:
                guard let r = byte(chars[0], chars[0]), let g = byte(chars[1], chars[1]), let b = byte(chars[2], chars[2]), let a = byte(chars[3], chars[3]) else { return nil }
                return RGBA(r: r, g: g, b: b, a: a)
            case 6:
                guard let r = byte(chars[0], chars[1]), let g = byte(chars[2], chars[3]), let b = byte(chars[4], chars[5]) else { return nil }
                return RGBA(r: r, g: g, b: b, a: 1)
            case 8:
                guard let r = byte(chars[0], chars[1]), let g = byte(chars[2], chars[3]), let b = byte(chars[4], chars[5]), let a = byte(chars[6], chars[7]) else { return nil }
                return RGBA(r: r, g: g, b: b, a: a)
            default:
                return nil
            }
        }
        let lower = s.lowercased()
        let prefix: String
        if lower.hasPrefix("rgba(") { prefix = "rgba(" }
        else if lower.hasPrefix("rgb(") { prefix = "rgb(" }
        else { return nil }
        guard s.hasSuffix(")") else { return nil }
        let body = String(s.dropFirst(prefix.count).dropLast())
            .replacingOccurrences(of: "/", with: " ")
            .replacingOccurrences(of: ",", with: " ")
        let parts = body.split { $0.isWhitespace }.map(String.init)
        guard parts.count == 3 || parts.count == 4,
              let r = Double(parts[0]), let g = Double(parts[1]), let b = Double(parts[2]),
              (0...255).contains(r), (0...255).contains(g), (0...255).contains(b) else { return nil }
        let a: Double
        if parts.count == 4 {
            let p = parts[3]
            if p.hasSuffix("%"), let v = Double(p.dropLast()) { a = v / 100.0 }
            else if let v = Double(p) { a = v }
            else { return nil }
            guard (0...1).contains(a) else { return nil }
        } else {
            a = 1
        }
        return RGBA(r: CGFloat(r / 255), g: CGFloat(g / 255), b: CGFloat(b / 255), a: CGFloat(a))
    }
}

struct BadgeColorsSpec: Equatable {
    let backgroundColor: SchemeColor?
    let color: SchemeColor?
    let borderColor: SchemeColor?
    var any: Bool { backgroundColor != nil || color != nil || borderColor != nil }
}

struct BadgeSpec: Equatable {
    let label: String
    let base: BadgeColorsSpec
    let selected: BadgeColorsSpec?
}

struct MarkerSpec: Equatable {
    let id: String
    let latitude: Double
    let longitude: Double
    let title: String?
    let badge: BadgeSpec?
    let zIndex: Int

    var accessibleName: String {
        let t = title?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let b = badge?.label ?? ""
        if !t.isEmpty && !b.isEmpty {
            return t.caseInsensitiveCompare(b) == .orderedSame ? t : "\(t), \(b)"
        }
        if !t.isEmpty { return t }
        if !b.isEmpty { return b }
        return id
    }
}

func mapZPriority(_ zIndex: Int) -> MKAnnotationViewZPriority {
    let clamped = max(-499, min(499, zIndex))
    return MKAnnotationViewZPriority(Float(500 + clamped))
}

/// A marker the app gave: its id, the part's name.
final class Marker: MKPointAnnotation {
    let id: String
    var badge: BadgeSpec?
    var zIndex: Int

    init(spec: MarkerSpec) {
        self.id = spec.id
        self.badge = spec.badge
        self.zIndex = spec.zIndex
        super.init()
        self.title = spec.title
        self.coordinate = CLLocationCoordinate2D(latitude: spec.latitude, longitude: spec.longitude)
    }

    var accessibleName: String {
        MarkerSpec(id: id, latitude: coordinate.latitude, longitude: coordinate.longitude, title: title, badge: badge, zIndex: zIndex).accessibleName
    }
}

// MARK: Live native pill annotation view (iOS, tvOS, macOS — public API only)

final class BadgeAnnotationView: MKAnnotationView {
    static let reuseId = "badge"
    private static let maxPillWidth: CGFloat = 180
    private static let minTouchSide: CGFloat = 44

    private var spec: BadgeSpec?
    private var markerZIndex: Int = 0

    #if os(macOS)
    private let pillView = NSView(frame: .zero)
    private let labelField = NSTextField(labelWithString: "")
    #else
    private let pillView = UIView(frame: .zero)
    private let labelView = UILabel(frame: .zero)
    #endif

    override init(annotation: MKAnnotation?, reuseIdentifier: String?) {
        super.init(annotation: annotation, reuseIdentifier: reuseIdentifier)
        setup()
    }

    @available(*, unavailable)
    required init?(coder aDecoder: NSCoder) { fatalError("init(coder:) unavailable") }

    private func setup() {
        canShowCallout = false
        centerOffset = .zero
        displayPriority = .required
        collisionMode = .rectangle
        selectedZPriority = .max

        #if os(macOS)
        wantsLayer = true
        pillView.wantsLayer = true
        pillView.layer?.masksToBounds = false
        labelField.lineBreakMode = .byTruncatingTail
        labelField.maximumNumberOfLines = 1
        labelField.alignment = .center
        labelField.font = NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold)
        pillView.addSubview(labelField)
        addSubview(pillView)
        #else
        isAccessibilityElement = true
        accessibilityTraits = .button
        pillView.isUserInteractionEnabled = false
        labelView.numberOfLines = 1
        labelView.lineBreakMode = .byTruncatingTail
        labelView.textAlignment = .center
        pillView.addSubview(labelView)
        addSubview(pillView)
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self]) { (self: Self, _) in
            self.applyAppearance()
        }
        #endif
    }

    func configure(marker: Marker) {
        self.annotation = marker
        self.spec = marker.badge
        self.markerZIndex = marker.zIndex
        self.zPriority = mapZPriority(marker.zIndex)
        self.selectedZPriority = .max
        #if os(macOS)
        setAccessibilityLabel(marker.accessibleName)
        #else
        accessibilityLabel = marker.accessibleName
        #endif
        applyAppearance()
    }

    override func setSelected(_ selected: Bool, animated: Bool) {
        super.setSelected(selected, animated: animated)
        applyAppearance()
    }

    #if os(macOS)
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyAppearance()
    }
    #else
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        let dx = min(0, (bounds.width - Self.minTouchSide) / 2)
        let dy = min(0, (bounds.height - Self.minTouchSide) / 2)
        return bounds.insetBy(dx: dx, dy: dy).contains(point)
    }
    #endif

    private func applyAppearance() {
        guard let spec else { return }
        #if os(macOS)
        let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        #else
        let isDark = traitCollection.userInterfaceStyle == .dark
        #endif

        let defaultRestBg = isDark ? RGBA(r: 0.122, g: 0.141, b: 0.173, a: 1) : RGBA(r: 1, g: 1, b: 1, a: 1)
        let defaultRestFg = isDark ? RGBA(r: 0.961, g: 0.969, b: 0.980, a: 1) : RGBA(r: 0.082, g: 0.090, b: 0.110, a: 1)
        let defaultRestBorder = isDark ? RGBA(r: 1, g: 1, b: 1, a: 0.22) : RGBA(r: 0, g: 0, b: 0, a: 0.14)
        let defaultSelBg = isDark ? RGBA(r: 1, g: 1, b: 1, a: 1) : RGBA(r: 0.082, g: 0.090, b: 0.110, a: 1)
        let defaultSelFg = isDark ? RGBA(r: 0.082, g: 0.090, b: 0.110, a: 1) : RGBA(r: 1, g: 1, b: 1, a: 1)
        let ringColor = isDark ? RGBA(r: 0.376, g: 0.647, b: 0.980, a: 1) : RGBA(r: 0.039, g: 0.400, b: 1.0, a: 1)

        func contrast(_ bg: RGBA) -> RGBA {
            bg.luminance > 0.36 ? RGBA(r: 0.082, g: 0.090, b: 0.110, a: 1) : RGBA(r: 1, g: 1, b: 1, a: 1)
        }

        let authored = spec.base.any
        let restBg = spec.base.backgroundColor?.resolved(dark: isDark) ?? defaultRestBg
        let restFg = spec.base.color?.resolved(dark: isDark) ?? (spec.base.backgroundColor != nil ? contrast(restBg) : defaultRestFg)
        let restBorder = spec.base.borderColor?.resolved(dark: isDark) ?? defaultRestBorder

        let bg: RGBA
        let fg: RGBA
        let border: RGBA
        let borderWidth: CGFloat
        if isSelected {
            let sel = spec.selected
            let hasExplicitSel = sel?.any ?? false
            if hasExplicitSel {
                bg = sel?.backgroundColor?.resolved(dark: isDark) ?? restBg
                fg = sel?.color?.resolved(dark: isDark) ?? (sel?.backgroundColor != nil ? contrast(bg) : restFg)
                border = sel?.borderColor?.resolved(dark: isDark) ?? restBorder
                borderWidth = 1
            } else if authored {
                bg = restBg
                fg = restFg
                border = ringColor
                borderWidth = 2
            } else {
                bg = defaultSelBg
                fg = defaultSelFg
                border = defaultSelBg
                borderWidth = 1
            }
        } else {
            bg = restBg
            fg = restFg
            border = restBorder
            borderWidth = 1
        }

        let padH: CGFloat = 10
        let padV: CGFloat = 4
        #if os(macOS)
        labelField.stringValue = spec.label
        labelField.textColor = fg.platformColor
        labelField.sizeToFit()
        let textW = min(ceil(labelField.frame.width), Self.maxPillWidth - padH * 2)
        let textH = ceil(labelField.frame.height)
        let pillW = max(28, textW + padH * 2)
        let pillH = max(28, textH + padV * 2)
        frame = CGRect(x: frame.origin.x, y: frame.origin.y, width: pillW, height: pillH)
        pillView.frame = bounds
        labelField.frame = CGRect(x: padH, y: floor((pillH - textH) / 2), width: pillW - padH * 2, height: textH)
        pillView.layer?.cornerRadius = pillH / 2
        pillView.layer?.backgroundColor = bg.cgColor
        pillView.layer?.borderColor = border.cgColor
        pillView.layer?.borderWidth = borderWidth
        pillView.layer?.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1)
        pillView.layer?.shadowOpacity = isSelected ? 0.34 : 0.22
        pillView.layer?.shadowRadius = isSelected ? 5 : 3
        pillView.layer?.shadowOffset = CGSize(width: 0, height: -1)
        #else
        let baseFont = UIFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold)
        let scaled = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: baseFont, maximumPointSize: 20, compatibleWith: traitCollection)
        labelView.font = scaled
        labelView.text = spec.label
        labelView.textColor = fg.platformColor
        let measured = labelView.sizeThatFits(CGSize(width: Self.maxPillWidth - padH * 2, height: .greatestFiniteMagnitude))
        let textW = min(ceil(measured.width), Self.maxPillWidth - padH * 2)
        let textH = ceil(measured.height)
        let pillW = max(28, textW + padH * 2)
        let pillH = max(28, textH + padV * 2)
        bounds = CGRect(x: 0, y: 0, width: pillW, height: pillH)
        pillView.frame = bounds
        labelView.frame = CGRect(x: padH, y: floor((pillH - textH) / 2), width: pillW - padH * 2, height: textH)
        pillView.backgroundColor = bg.platformColor
        pillView.layer.cornerRadius = pillH / 2
        pillView.layer.borderColor = border.cgColor
        pillView.layer.borderWidth = borderWidth
        pillView.layer.shadowColor = UIColor.black.cgColor
        pillView.layer.shadowOpacity = isSelected ? 0.34 : 0.22
        pillView.layer.shadowRadius = isSelected ? 5 : 3
        pillView.layer.shadowOffset = CGSize(width: 0, height: 2)
        pillView.transform = isSelected ? CGAffineTransform(scaleX: 1.06, y: 1.06) : .identity
        accessibilityTraits = isSelected ? [.button, .selected] : .button
        #endif
    }
}

enum MapStyle: Equatable {
    case none
    case standard(muted: Bool)
    case satellite
    case hybrid

    var isAuthored: Bool { self != .none }

    static func parse(_ props: [String: String]) throws -> MapStyle {
        enum MapType: String { case standard, satellite, hybrid, mutedStandard }
        enum Emphasis: String { case `default`, muted }
        let mapType: MapType? = try props["apple.mapType"].map { raw in
            guard let parsed = MapType(rawValue: raw) else {
                throw ExactPackageRefusal("invalid apple.mapType `\(raw)`: expected standard, satellite, hybrid, or mutedStandard")
            }
            return parsed
        }
        let emphasis: Emphasis? = try props["apple.emphasisStyle"].map { raw in
            guard let parsed = Emphasis(rawValue: raw) else {
                throw ExactPackageRefusal("invalid apple.emphasisStyle `\(raw)`: expected default or muted")
            }
            return parsed
        }
        switch mapType {
        case .satellite: return .satellite
        case .hybrid: return .hybrid
        case .standard: return .standard(muted: emphasis == .muted)
        case .mutedStandard: return .standard(muted: emphasis != .default)
        case nil: return emphasis.map { .standard(muted: $0 == .muted) } ?? .none
        }
    }

    func configuration() -> MKMapConfiguration? {
        switch self {
        case .none: return nil
        case .satellite: return MKImageryMapConfiguration()
        case .hybrid: return MKHybridMapConfiguration()
        case .standard(let muted):
            let config = MKStandardMapConfiguration()
            config.emphasisStyle = muted ? .muted : .default
            return config
        }
    }
}

/// The map view, answering a drive's parts.
final class PartedMap: MKMapView {
    var markers: () -> [Marker] = { [] }
    /// Told after each layout: a camera asked before the map had a size is placed then.
    var laidOut: () -> Void = {}
    #if os(macOS)
    override func layout() { super.layout(); laidOut() }
    #else
    override func layoutSubviews() { super.layoutSubviews(); laidOut() }
    #endif
    @objc func exactPartIds() -> [String] { markers().map(\.id) }
    /// The annotation view of marker `name` (§9 item 3), the view a
    /// drive's tap aims at; nil when it is not on screen.
    @objc func exactPart(_ name: String) -> AnyObject? {
        guard let marker = markers().first(where: { $0.id == name }) else { return nil }
        return view(for: marker)
    }
    /// The marker whose view holds `at`, a point in the window: sorted topmost-first
    /// (selected first, then descending `zIndex`) so overlapping taps hit the front marker.
    @objc func exactPartAt(_ at: NSValue) -> AnyObject? {
        #if os(macOS)
        let point = at.pointValue
        #else
        let point = at.cgPointValue
        #endif
        let selectedIds = Set(selectedAnnotations.compactMap { ($0 as? Marker)?.id })
        let ordered = markers().sorted { a, b in
            let sa = selectedIds.contains(a.id), sb = selectedIds.contains(b.id)
            if sa != sb { return sa }
            return a.zIndex > b.zIndex
        }
        let hit = ordered.first { marker in
            guard let v = view(for: marker), !v.isHidden else { return false }
            return v.bounds.contains(v.convert(point, from: nil))
        }
        return hit.map { $0.id as NSString }
    }
}

final class MapView: NSObject, ExactPackageView, MKMapViewDelegate {
    private let map = PartedMap(frame: .zero)
    private let id: String
    private let events: ExactPackageEvents
    private let log: (String) -> Void
    private var props: [String: String] = [:]
    private var warnedColors: Set<String> = []
    /// The camera props asked for and not yet laid out: a map with no size
    /// yet cannot place a zoom.
    private var pending: (CLLocationCoordinate2D?, Double?)?
    private var appliedStyle = MapStyle.none
    private var savedConfiguration: MKMapConfiguration?
    private var applying = false
    private var first = true

    init(id: String, plain: Bool, style: MapStyle, events: ExactPackageEvents, log: @escaping (String) -> Void) {
        self.id = id; self.events = events; self.log = log
        super.init()
        map.delegate = self
        map.markers = { [weak self] in self?.markers ?? [] }
        map.laidOut = { [weak self] in
            guard let self, let (centre, zoom) = self.pending, self.map.bounds.width > 0 else { return }
            self.pending = nil
            self.move(centre, zoom, animated: false)
        }
        #if os(macOS)
        map.showsZoomControls = true
        #endif
        if plain {
            let tiles = PlainTiles()
            tiles.canReplaceMapContent = true
            map.addOverlay(tiles, level: .aboveLabels)
        }
        applyStyle(style)
        log("map \(id): \(plain ? "plain" : "live") tiles")
        MapsModule.hatch?(map)
    }

    private func applyStyle(_ style: MapStyle) {
        guard style != appliedStyle else { return }
        if let config = style.configuration() {
            if savedConfiguration == nil {
                // Copy so later edits to a hatch-retained configuration do not alter what clear restores.
                let snapshot = map.preferredConfiguration.copy() as? MKMapConfiguration
                assert(snapshot != nil)
                savedConfiguration = snapshot ?? map.preferredConfiguration
            }
            map.preferredConfiguration = config
        } else if let saved = savedConfiguration {
            map.preferredConfiguration = saved
            savedConfiguration = nil
        }
        appliedStyle = style
        assert((savedConfiguration != nil) == appliedStyle.isAuthored)
    }

    var view: ExactPackagePlatformView { map }
    #if os(iOS) || os(tvOS)
    /// The host clears what is still owed in the map through a controller it contains the map in, so
    /// the map's safe area is what it is to keep clear (LLP 1123 D15)
    var safeArea: ExactPackageSafeArea? { ExactPackageSafeArea(adjustsAdditionalSafeAreaInsets: true) }
    #endif
    private var markers: [Marker] { map.annotations.compactMap { $0 as? Marker } }

    func setProps(_ next: [String: String]) throws {
        let style = try MapStyle.parse(next)
        applying = true
        defer { applying = false }
        applyStyle(style)
        let changed = { (k: String) in self.first || next[k] != self.props[k] }
        var centre: CLLocationCoordinate2D?
        if changed("latitude") || changed("longitude"), let lat = Double(next["latitude"] ?? ""), let lon = Double(next["longitude"] ?? "") {
            centre = CLLocationCoordinate2D(latitude: lat, longitude: lon)
        }
        var zoom: Double?
        if changed("zoomLevel") { zoom = Double(next["zoomLevel"] ?? "") ?? (first ? 12 : nil) }
        if centre != nil || zoom != nil { move(centre, zoom, animated: !first) }
        if changed("markers") {
            reconcileMarkers(parseMarkers(next["markers"] ?? ""))
        }
        let selected = next["selected"] ?? ""
        if changed("selected") || changed("markers") {
            if let m = markers.first(where: { $0.id == selected }) {
                if !map.selectedAnnotations.contains(where: { ($0 as? Marker)?.id == selected }) {
                    map.selectAnnotation(m, animated: !first)
                }
            } else {
                for a in map.selectedAnnotations { map.deselectAnnotation(a, animated: false) }
            }
        }
        if let label = next["aria-label"] {
            #if os(macOS)
            map.setAccessibilityLabel(label)
            #else
            map.accessibilityLabel = label
            #endif
        }
        props = next
        first = false
        MapsModule.hatch?(map)
    }

    /// Diff markers by id so live badge/price updates keep annotation identity and avoid flicker.
    /// A marker flipping between pin and badge is replaced so MapKit picks the other reuse identifier.
    private func reconcileMarkers(_ specs: [MarkerSpec]) {
        var existingById: [String: Marker] = [:]
        for m in markers { existingById[m.id] = m }
        var nextIds: Set<String> = []
        var toRemove: [Marker] = []
        var toAdd: [Marker] = []

        for spec in specs {
            nextIds.insert(spec.id)
            if let current = existingById[spec.id] {
                let kindFlipped = (current.badge != nil) != (spec.badge != nil)
                if kindFlipped {
                    toRemove.append(current)
                    toAdd.append(Marker(spec: spec))
                } else {
                    if current.coordinate.latitude != spec.latitude || current.coordinate.longitude != spec.longitude {
                        current.coordinate = CLLocationCoordinate2D(latitude: spec.latitude, longitude: spec.longitude)
                    }
                    current.title = spec.title
                    current.badge = spec.badge
                    current.zIndex = spec.zIndex
                    if let badgeView = map.view(for: current) as? BadgeAnnotationView {
                        badgeView.configure(marker: current)
                    } else if let pinView = map.view(for: current) as? MKMarkerAnnotationView {
                        configurePin(pinView, marker: current)
                    }
                }
            } else {
                toAdd.append(Marker(spec: spec))
            }
        }
        for (id, current) in existingById where !nextIds.contains(id) {
            toRemove.append(current)
        }
        if !toRemove.isEmpty { map.removeAnnotations(toRemove) }
        if !toAdd.isEmpty { map.addAnnotations(toAdd) }
    }

    private func parseColor(_ raw: Any?) -> SchemeColor? {
        guard let str = raw as? String, !str.isEmpty else { return nil }
        if let parsed = SchemeColor.parse(str) { return parsed }
        if warnedColors.insert(str).inserted {
            log("map \(id): invalid badge color \(str)")
        }
        return nil
    }

    private func parseBadgeColors(_ raw: Any?) -> BadgeColorsSpec? {
        guard let dict = raw as? [String: Any] else { return nil }
        return BadgeColorsSpec(
            backgroundColor: parseColor(dict["backgroundColor"]),
            color: parseColor(dict["color"]),
            borderColor: parseColor(dict["borderColor"])
        )
    }

    private func parseBadge(_ raw: Any?) -> BadgeSpec? {
        guard let dict = raw as? [String: Any], let rawLabel = dict["label"] as? String else { return nil }
        let label = rawLabel.split { $0.isWhitespace }.joined(separator: " ")
        guard !label.isEmpty else { return nil }
        let base = parseBadgeColors(dict) ?? BadgeColorsSpec(backgroundColor: nil, color: nil, borderColor: nil)
        return BadgeSpec(label: label, base: base, selected: parseBadgeColors(dict["selected"]))
    }

    private func parseMarkers(_ text: String) -> [MarkerSpec] {
        guard let data = text.data(using: .utf8), let list = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] else { return [] }
        return list.compactMap { m in
            guard let id = m["id"] as? String, let lat = m["latitude"] as? Double, let lon = m["longitude"] as? Double else { return nil }
            let z = (m["zIndex"] as? NSNumber)?.intValue ?? 0
            return MarkerSpec(id: id, latitude: lat, longitude: lon, title: m["title"] as? String, badge: parseBadge(m["badge"]), zIndex: z)
        }
    }

    private func configurePin(_ view: MKMarkerAnnotationView, marker: Marker) {
        view.annotation = marker
        view.canShowCallout = false
        view.zPriority = mapZPriority(marker.zIndex)
        view.selectedZPriority = .max
        #if os(macOS)
        view.setAccessibilityLabel(marker.accessibleName)
        #else
        view.accessibilityLabel = marker.accessibleName
        #endif
    }

    // MARK: the camera (D1)

    /// Map points per screen point at zoom `z`.
    private static func scale(_ z: Double) -> Double { pow(2, 20 - z) }

    private var zoom: Double {
        let width = Double(map.bounds.width)
        guard width > 0, map.visibleMapRect.size.width > 0 else { return 12 }
        return 20 - log2(map.visibleMapRect.size.width / width)
    }

    /// Move to `centre` (or the current one) at `zoom` (or the current one).
    private func move(_ centre: CLLocationCoordinate2D?, _ zoom: Double?, animated: Bool) {
        let size = map.bounds.size
        guard size.width > 0, size.height > 0 else {
            pending = (centre ?? pending?.0, zoom ?? pending?.1)
            return
        }
        let at = MKMapPoint(centre ?? map.centerCoordinate)
        let k = Self.scale(zoom ?? self.zoom)
        let w = Double(size.width) * k, h = Double(size.height) * k
        map.setVisibleMapRect(MKMapRect(x: at.x - w / 2, y: at.y - h / 2, width: w, height: h), animated: animated)
    }

    private func camera() -> [String: Any] {
        let c = map.centerCoordinate
        let round = { (n: Double, places: Double) in (n * pow(10, places)).rounded() / pow(10, places) }
        return ["latitude": round(c.latitude, 6), "longitude": round(c.longitude, 6), "zoom": round(zoom, 3),
                "apple": ["heading": round(map.camera.heading, 2), "pitch": round(Double(map.camera.pitch), 2)]]
    }

    // MARK: MKMapViewDelegate

    func mapView(_ mapView: MKMapView, regionDidChangeAnimated animated: Bool) {
        guard case .none = pending, map.bounds.width > 0 else { return }
        let c = camera()
        log("map \(id): moveend \(c["latitude"]!) \(c["longitude"]!) \(c["zoom"]!)")
        events.emit("moveend", [c])
    }

    func mapView(_ mapView: MKMapView, didSelect view: MKAnnotationView) {
        guard !applying, let marker = view.annotation as? Marker, marker.id != props["selected"] else { return }
        log("map \(id): selected \(marker.id)")
        props["selected"] = marker.id
        events.change(marker.id)
    }

    func mapView(_ mapView: MKMapView, didDeselect view: MKAnnotationView) {
        guard !applying, view.annotation is Marker, !(props["selected"] ?? "").isEmpty else { return }
        DispatchQueue.main.async { [self] in
            // A deselection followed by another marker's selection is that selection.
            guard map.selectedAnnotations.isEmpty, !(props["selected"] ?? "").isEmpty else { return }
            log("map \(id): selected none")
            props["selected"] = ""
            events.change("")
        }
    }

    func mapView(_ mapView: MKMapView, viewFor annotation: MKAnnotation) -> MKAnnotationView? {
        guard let marker = annotation as? Marker else { return nil }
        if marker.badge != nil {
            let view = mapView.dequeueReusableAnnotationView(withIdentifier: BadgeAnnotationView.reuseId) as? BadgeAnnotationView
                ?? BadgeAnnotationView(annotation: marker, reuseIdentifier: BadgeAnnotationView.reuseId)
            view.configure(marker: marker)
            return view
        }
        let view = mapView.dequeueReusableAnnotationView(withIdentifier: "marker") as? MKMarkerAnnotationView
            ?? MKMarkerAnnotationView(annotation: marker, reuseIdentifier: "marker")
        configurePin(view, marker: marker)
        return view
    }

    func mapView(_ mapView: MKMapView, rendererFor overlay: MKOverlay) -> MKOverlayRenderer {
        if let tiles = overlay as? MKTileOverlay { return MKTileOverlayRenderer(tileOverlay: tiles) }
        return MKOverlayRenderer(overlay: overlay)
    }

    func destroy() {
        map.delegate = nil
        map.removeAnnotations(map.annotations)
        map.removeOverlays(map.overlays)
    }
}

/// §12's plain tiles: a flat colour with each tile's edges, the same at
/// every zoom, so the map's content is stable and nothing is fetched.
final class PlainTiles: MKTileOverlay {
    private static let png: Data = {
        let side = 256
        let space = CGColorSpaceCreateDeviceRGB()
        guard let cg = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4, space: space,
                                 bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return Data() }
        cg.setFillColor(CGColor(red: 0.91, green: 0.925, blue: 0.937, alpha: 1))
        cg.fill(CGRect(x: 0, y: 0, width: side, height: side))
        cg.setFillColor(CGColor(red: 0.788, green: 0.82, blue: 0.847, alpha: 1))
        cg.fill(CGRect(x: side - 1, y: 0, width: 1, height: side))
        cg.fill(CGRect(x: 0, y: 0, width: side, height: 1))
        guard let image = cg.makeImage() else { return Data() }
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, "public.png" as CFString, 1, nil) else { return Data() }
        CGImageDestinationAddImage(dest, image, nil)
        CGImageDestinationFinalize(dest)
        return out as Data
    }()

    override func loadTile(at path: MKTileOverlayPath, result: @escaping (Data?, Error?) -> Void) {
        result(Self.png, nil)
    }
}
