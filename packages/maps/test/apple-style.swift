import ExactPackage
import Foundation
import MapKit

@main
private struct AppleStyleTest {
    private enum Want { case std(MKStandardMapConfiguration.EmphasisStyle), imagery(Bool), hybrid(Bool) }
    private static var failures: [String] = []
    private static func check(_ ok: Bool, _ msg: String) { if !ok { failures.append(msg) } }
    private static func base(_ extra: [String: String] = [:]) -> [String: String] { ["latitude": "37.7946", "longitude": "-122.404", "zoomLevel": "15"].merging(extra) { _, v in v } }
    private static func expectCfg(_ cfg: MKMapConfiguration?, _ want: Want, _ label: String) {
        guard let cfg else { return failures.append("\(label): missing configuration") }
        switch want {
        case .std(let e):
            guard let std = cfg as? MKStandardMapConfiguration else { return failures.append("\(label): \(type(of: cfg))") }
            check(std.emphasisStyle == e, "\(label): emphasis \(std.emphasisStyle.rawValue) != \(e.rawValue)")
        case .imagery(let hi): check((cfg as? MKImageryMapConfiguration).map { !hi || $0.elevationStyle == .realistic } ?? false, "\(label): \(type(of: cfg))")
        case .hybrid(let hi): check((cfg as? MKHybridMapConfiguration).map { !hi || $0.elevationStyle == .realistic } ?? false, "\(label): \(type(of: cfg))")
        }
    }
    private static func expectRefusal(_ key: String, _ label: String, _ body: () throws -> Void) {
        do {
            try body()
            failures.append("\(label): expected refusal")
        } catch let e as ExactPackageRefusal {
            check(e.description.contains(key), "\(label): omitted \(key): \(e)")
        } catch { failures.append("\(label): unexpected \(error)") }
    }
    private static func apply(_ view: ExactPackageView, _ extra: [String: String] = [:], _ want: Want, _ label: String) throws {
        try view.setProps(base(extra))
        expectCfg((view.view as! MKMapView).preferredConfiguration, want, label)
    }
    #if os(macOS)
    private static func a11yLabel(_ map: MKMapView) -> String? { map.accessibilityLabel() }
    #else
    private static func a11yLabel(_ map: MKMapView) -> String? { map.accessibilityLabel }
    #endif

    static func main() throws {
        defer { MapsModule.hatch = nil }
        let module = MapsModule(context: ExactPackageContext(agent: true, session: "style", changed: { _ in }, log: { _ in }, now: { 0 }))
        let noop = ExactPackageEvents(send: { _, _ in }, size: { _ in })
        let cases: [(String, [String: String], Want)] = [
            ("standard", ["apple.mapType": "standard"], .std(.default)),
            ("mutedStandard", ["apple.mapType": "mutedStandard"], .std(.muted)),
            ("satellite", ["apple.mapType": "satellite"], .imagery(false)),
            ("hybrid", ["apple.mapType": "hybrid"], .hybrid(false)),
            ("emphasis muted", ["apple.emphasisStyle": "muted"], .std(.muted)),
            ("emphasis default", ["apple.emphasisStyle": "default"], .std(.default)),
            ("standard+muted", ["apple.mapType": "standard", "apple.emphasisStyle": "muted"], .std(.muted)),
            ("mutedStandard+default", ["apple.mapType": "mutedStandard", "apple.emphasisStyle": "default"], .std(.default)),
            ("satellite+muted", ["apple.mapType": "satellite", "apple.emphasisStyle": "muted"], .imagery(false)),
            ("hybrid+muted", ["apple.mapType": "hybrid", "apple.emphasisStyle": "muted"], .hybrid(false)),
        ]
        var seen: [MKMapConfiguration] = []
        MapsModule.hatch = { seen.append($0.preferredConfiguration) }
        for (label, extra, want) in cases {
            seen.removeAll()
            let view = try module.view("exact-map", id: label, props: base(extra), events: noop)
            expectCfg((view.view as! MKMapView).preferredConfiguration, want, label)
            expectCfg(seen.first, want, "\(label) first hatch")
            try apply(view, [:], .std(.default), "\(label) clear")
            view.destroy()
        }
        let bad = [("apple.mapType", "roadmap"), ("apple.mapType", ""), ("apple.emphasisStyle", "bold"), ("apple.emphasisStyle", "")]
        var hatchCalls = 0
        MapsModule.hatch = { map in
            hatchCalls += 1
            if hatchCalls == 1 { map.preferredConfiguration = MKHybridMapConfiguration(elevationStyle: .realistic) }
        }
        let view = try module.view("exact-map", id: "u", props: base(["aria-label": "Before"]), events: noop)
        let map = view.view as! MKMapView
        expectCfg(map.preferredConfiguration, .hybrid(true), "hatch lost on mount")
        let retained = map.preferredConfiguration
        try apply(view, ["aria-label": "Unstyled", "zoomLevel": "14"], .hybrid(true), "hatch lost on update")
        for (label, extra, want) in cases {
            try apply(view, extra, want, label)
        }
        (retained as? MKHybridMapConfiguration)?.elevationStyle = .flat
        let hatchBeforeBad = hatchCalls
        for (k, v) in bad {
            expectRefusal(k, "setProps \(k)=\(v)") { try view.setProps(base([k: v, "aria-label": "Bad"])) }
            expectCfg(map.preferredConfiguration, .hybrid(false), "after \(k)=\(v)")
            check(hatchCalls == hatchBeforeBad && a11yLabel(map) != "Bad", "mutated on refused \(k)=\(v)")
        }
        for (kind, want) in [("satellite", Want.imagery(false)), ("hybrid", Want.hybrid(false))] {
            try apply(view, ["apple.mapType": kind, "apple.emphasisStyle": "default"], want, "\(kind) default class")
            let active = map.preferredConfiguration
            try view.setProps(base(["apple.mapType": kind, "apple.emphasisStyle": "muted"]))
            check(map.preferredConfiguration === active, "\(kind) emphasis-only change replaced configuration")
            expectRefusal("apple.emphasisStyle", "\(kind) invalid emphasis") { try view.setProps(base(["apple.mapType": kind, "apple.emphasisStyle": "bold"])) }
            check(map.preferredConfiguration === active, "\(kind) refused emphasis replaced configuration")
        }
        try apply(view, [:], .hybrid(true), "clear lost hatch config")
        map.preferredConfiguration = MKImageryMapConfiguration(elevationStyle: .realistic)
        try apply(view, ["apple.emphasisStyle": "muted"], .std(.muted), "re-style")
        try apply(view, [:], .imagery(true), "second clear")
        view.destroy()
        var touched = false
        MapsModule.hatch = { _ in touched = true }
        let loadWatch = ExactPackageEvents(send: { id, _ in if id == 7 { touched = true } }, size: { _ in })
        for (k, v) in bad {
            touched = false
            expectRefusal(k, "view \(k)=\(v)") { _ = try module.view("exact-map", id: "bad", props: base([k: v]), events: loadWatch) }
            check(!touched, "view created before refusing \(k)=\(v)")
        }
        module.destroy {}
        if !failures.isEmpty {
            fputs(failures.map { "FAIL: \($0)\n" }.joined(), stderr)
            exit(1)
        }
        print("apple-style ok")
    }
}
