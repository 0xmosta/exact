import Foundation
import ExactCore

// @ref LLP 1126.005 D4 — the app answers the extension's last read of its placed widgets.
package enum WidgetPlacements {
    private static var installed = false
    /// The activations so far, and the one in which each kind was last reloaded.
    static var active = false
    static var activation = 0
    static var reloadedIn: [String: Int] = [:]
    static var marks = (Bundle.main.object(forInfoDictionaryKey: "ExactWidgetParameters") as? [String: [String: Any]] ?? [:]).compactMapValues { kind -> WidgetPlacementRecords.Mark? in
        guard let names = kind["names"] as? [String], let digest = kind["digest"] as? String else { return nil }
        let within = (kind["within"] as? [String: [String: String]] ?? [:]).compactMapValues { parent in
            parent["kind"].flatMap { kind in parent["row"].map { (kind: kind, row: $0) } }
        }
        return WidgetPlacementRecords.Mark(names: names, digest: digest, within: within)
    }

    static func install(root: URL? = WidgetContainer.root, appID: String? = WidgetContainer.appID) {
        guard !installed else { return }
        installed = true
        let center = NotificationCenter.default
        center.addObserver(forName: Notification.Name("exact.widgets.placed"), object: nil, queue: nil) { note in
            guard let body = note.object as? NSMutableDictionary, let kind = body["kind"] as? String,
                  let reply = body["reply"] as? ([String: Any]) -> Void else { return }
            body["taken"] = true
            DispatchQueue.main.async { answer(kind: kind, root: root, reply: reply) }
        }
        for name in ["UIApplicationDidBecomeActiveNotification", "NSApplicationDidBecomeActiveNotification"] {
            center.addObserver(forName: Notification.Name(name), object: nil, queue: .main) { _ in active = true; activation += 1; changed() }
        }
        for name in ["UIApplicationWillResignActiveNotification", "NSApplicationWillResignActiveNotification"] {
            center.addObserver(forName: Notification.Name(name), object: nil, queue: .main) { _ in active = false }
        }
        guard let appID else { return }
        CFNotificationCenterAddObserver(CFNotificationCenterGetDarwinNotifyCenter(), nil, { _, _, _, _, _ in
            DispatchQueue.main.async { WidgetPlacements.changed() }
        }, (appID + ".widget-placements") as CFString, nil, .deliverImmediately)
    }

    static func changed() {
        NotificationCenter.default.post(name: Notification.Name("exact.widgets.placementsChanged"), object: nil)
    }

    /// The first read of a kind in an activation reloads its timelines, so the extension
    /// reads again; WidgetKit does not count a reload from the app in the foreground
    /// against the widget's budget. A launch that never became active reloads nothing.
    package static func answer(kind: String, root: URL?, reload: (String) -> Void = reloadKind, reply: @escaping ([String: Any]) -> Void) {
        if active, reloadedIn[kind] != activation {
            reloadedIn[kind] = activation
            reload(kind)
        }
        let answer = WidgetPlacementRecords.answer(WidgetPlacementRecords.read(kind: kind, root: root), mark: marks[kind], root: root)
        reply([
            "readAt": answer.readAt.map { $0 as Any } ?? NSNull(),
            "placements": answer.placements.map { $0.mapValues { $0.map { $0 as Any } ?? NSNull() } },
        ])
    }

    private static func reloadKind(_ kind: String) {
        MainActor.assumeIsolated { WidgetContainer.reloadAfterStoreChange(kinds: [kind]) }
    }
}
