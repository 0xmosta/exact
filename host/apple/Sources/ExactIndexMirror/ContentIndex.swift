// The content index's mirror and Spotlight (LLP 1133.023 D4, D9, D15 item 2;
// LLP 1047.001 D10, the roster's `content_index`). Only `@exact/search-index`
// writes the mirror, so an app's composition links it when its plan names
// one of that package's sends or its source, or declares an entity kind.
//
// The mirror is what the app set, kept in its container: Spotlight's index
// cannot be read back, and the system asks the app to index everything again
// when it has lost its index. Each change is written to the mirror, marked
// pending, before Spotlight is told, and unmarked when Spotlight answers, so
// a crash between the two leaves work the next launch finishes. The mirror
// answers the app's `contentIndexEntries`, the reindex delegate, a search
// result's continuation and the generated entity queries, with no session.
// A widget extension cannot read the app's container, so each save also
// publishes the kinds its parameters name to the App Group (LLP 1126 D2).
//
// The module side (packages/search-index/apple) and the generated intents
// reach it through `NotificationCenter`, each body an `NSMutableDictionary`
// this answers in place:
//
// - `exact.contentIndex.set` `{kind, entries}`, `.add` `{entry}`,
//   `.delete` `{id}`: `error` set to the web's name on a refusal.
// - `exact.contentIndex.entries`: `entries`, all of them.
// - `exact.contentIndex.query` `{kind, ids?, matching?}`: `entries`.
//
// Each observer marks the body `taken`. An entity's `exact.contentIndex.open`
// is the core's (`ExactApp.installReach`).
import ExactCore
import ExactKit
import Foundation
import os
#if canImport(CoreSpotlight) && !os(tvOS)
import CoreSpotlight
import UniformTypeIdentifiers
#endif

public enum ExactContentIndex {
    /// D4's limits: past them a change refuses `QuotaExceededError`.
    static let most = 5_000, textBytes = 1_024
    /// A line to the system log (category `search`).
    static func log(_ line: String) { Logger(subsystem: "dev.exact", category: "search").log("\(line, privacy: .public)") }
    private struct Mirror: Codable {
        var entries: [[String: JSONValue]] = []
        /// Keys whose change Spotlight has not acknowledged.
        var pending: [String] = []
        var hidden: [String]?
        var identifierFormat: Int? = keyFormat
        var resetIndex: Bool?
    }
    /// How `key` writes an identity: a mirror kept in another form has Spotlight cleared and told again.
    private static let keyFormat = 3
    private static var mirror: Mirror?
    private static var recovering = false
    private static var installed = false
    /// The keys whose change is pending, as the mirror marks them.
    static var pendingKeys: [String] { load()?.pending ?? [] }
    static var appliedHiddenKinds: [String] { load()?.hidden ?? [] }

    /// The mirror's file, in the app's container; a test names its own and forgets what was read.
    static var file: URL = {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return support.appendingPathComponent(Bundle.main.bundleIdentifier ?? "app").appendingPathComponent("exact-content-index.json")
    }() { didSet { mirror = nil; recovering = false } }

    /// The kinds the widgets' entity parameters name, from the build, and the App
    /// Group their extension reads; a test names its own.
    static var widgetKinds = Bundle.main.object(forInfoDictionaryKey: "ExactWidgetEntities") as? [String] ?? []
    static var widgetRoot = WidgetContainer.root { didSet { published = nil } }
    private static var published: [String: [ContentIndexEntries.Entry]]?
    static var hiddenKinds = Set(Bundle.main.object(forInfoDictionaryKey: "ExactSearchHiddenKinds") as? [String] ?? [])
    static func searchable(_ e: [String: JSONValue]) -> Bool { !hiddenKinds.contains(e["kind"]?.string ?? "") }

    static func install() {
        guard !installed else { return }
        installed = true
        let center = NotificationCenter.default
        func on(_ name: String, _ handle: @escaping (NSMutableDictionary) -> Void) {
            center.addObserver(forName: Notification.Name("exact.contentIndex." + name), object: nil, queue: nil) { note in
                guard let body = note.object as? NSMutableDictionary else { return }
                body["taken"] = true
                if Thread.isMainThread { handle(body) } else { DispatchQueue.main.sync { handle(body) } }
            }
        }
        on("set") { body in
            let entries = (body["entries"] as? [[String: Any]] ?? []).map(JSONValue.fields)
            if let error = set(kind: body["kind"] as? String, entries, within: JSONValue.from(body["within"])) { body["error"] = error }
        }
        on("add") { body in
            if let error = add(JSONValue.fields(body["entry"] as? [String: Any] ?? [:]), within: JSONValue.from(body["within"])) { body["error"] = error }
        }
        on("delete") { body in
            if let error = delete(id: body["id"] as? String ?? "") { body["error"] = error }
        }
        on("entries") { body in
            guard let m = load() else { body["error"] = "InvalidStateError"; return }
            body["entries"] = m.entries.map { JSONValue.plainFields($0.filter { $0.key != "within" }) }
        }
        on("query") { body in
            body["entries"] = query(kind: body["kind"] as? String ?? "", ids: body["ids"] as? [String], matching: body["matching"] as? String)
        }
        #if canImport(CoreSpotlight) && !os(tvOS)
        index.indexDelegate = Reindexer.shared
        for name in ["UIApplicationDidBecomeActiveNotification", "NSApplicationDidBecomeActiveNotification", "UIApplicationProtectedDataDidBecomeAvailable"] {
            center.addObserver(forName: Notification.Name(name), object: nil, queue: .main) { _ in finishPending(); applyHiddenKinds() }
        }
        DispatchQueue.main.async { finishPending(); applyHiddenKinds() }
        #endif
    }

    private static func load() -> Mirror? {
        if let mirror { return mirror }
        var read: Mirror
        do {
            read = try JSONDecoder().decode(Mirror.self, from: Data(contentsOf: file))
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            read = Mirror()
        } catch {
            recovering = true
            log("contentIndex: the mirror could not be read: \(error.localizedDescription)")
            return nil
        }
        if read.identifierFormat != keyFormat {
            read.identifierFormat = keyFormat
            read.resetIndex = true
            read.pending = unique(read.entries.map(key))
            guard save(read) else { return nil }
        } else {
            mirror = read
            publishToWidgets(read)
        }
        if recovering {
            recovering = false
            #if canImport(CoreSpotlight) && !os(tvOS)
            finishPending()
            applyHiddenKinds()
            #endif
        }
        return mirror
    }
    /// The mirror, kept and written; false, with a journal line, when the file was not written.
    @discardableResult private static func save(_ m: Mirror) -> Bool {
        do {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try JSONEncoder().encode(m).write(to: file, options: .atomic)
            mirror = m
            publishToWidgets(m)
            return true
        } catch {
            ExactContentIndex.log("contentIndex: the mirror was not written: \(error.localizedDescription)")
            return false
        }
    }

    /// What Edit Widget offers follows the mirror: an index the app clears clears the list.
    private static func publishToWidgets(_ m: Mirror) {
        guard !widgetKinds.isEmpty, let root = widgetRoot else { return }
        let offered = widgetKinds.reduce(into: [String: [ContentIndexEntries.Entry]]()) { lists, kind in
            lists[kind] = m.entries.filter { $0["kind"]?.string == kind }.compactMap { entry in
                guard let id = entry["id"]?.string, let title = entry["title"]?.string else { return nil }
                var within: [String]?
                if case .array(let parents)? = entry["within"] { within = parents.compactMap(\.string) }
                return ContentIndexEntries.Entry(id: id, title: title, description: entry["description"]?.string, within: within)
            }
        }
        guard offered != published else { return }
        do {
            try ContentIndexEntries.publish(offered, root: root)
            published = offered
            NotificationCenter.default.post(name: Notification.Name("exact.widgets.placementsChanged"), object: nil)
        } catch {
            ExactContentIndex.log("contentIndex: the widgets' list was not written: \(error.localizedDescription)")
        }
    }

    /// An entry's identity, its kind and its id (D2), in ASCII; a kind ends at
    /// the first `:`. Core Spotlight keeps an identifier decomposed (`é` as `e`
    /// and U+0301), and no identifier then finds an item indexed under a
    /// composed one: indexing it again adds a second item, and deleting it by
    /// identifier removes none (the iOS 27.0 simulator).
    static func key(_ e: [String: JSONValue]) -> String {
        "\(e["kind"]?.string.map { ascii($0, colon: true) } ?? "%"):\(ascii(e["id"]?.string ?? ""))"
    }
    /// `text` with `%`, each byte outside ASCII and, when asked, `:` written `%XX`.
    private static func ascii(_ text: String, colon: Bool = false) -> String {
        var out = ""
        for byte in text.utf8 {
            if byte < 0x80, byte != UInt8(ascii: "%"), !(colon && byte == UInt8(ascii: ":")) {
                out.unicodeScalars.append(Unicode.Scalar(byte))
            } else {
                out += String(format: "%%%02X", byte)
            }
        }
        return out
    }
    /// An id or key as its bytes, which identities compare: Swift's `String`
    /// equality joins canonically equivalent ids, which D2 keeps apart, and
    /// an identifier Spotlight hands back need not be one `key` wrote.
    private static func bytes(_ identity: String) -> Data { Data(identity.utf8) }
    /// `keys` without repeats, in their order.
    private static func unique(_ keys: [String]) -> [String] {
        var seen = Set<Data>()
        return keys.filter { seen.insert(bytes($0)).inserted }
    }

    private static func refusal(_ entries: [[String: JSONValue]]) -> String? {
        if entries.count > most { return "QuotaExceededError" }
        for e in entries {
            guard e["id"]?.string?.isEmpty == false, e["title"]?.string?.isEmpty == false, e["url"]?.string?.hasPrefix("/") == true else { return "TypeError" }
            switch e["within"] {
            case nil, .null?: break
            case .array(let parents)? where parents.allSatisfy({ $0.string?.isEmpty == false }): break
            default: return "TypeError"
            }
            let text = ["title", "description", "url"].compactMap { e[$0]?.string }.joined()
            if text.utf8.count > textBytes { return "QuotaExceededError" }
        }
        return nil
    }

    private static func placed(_ entries: [[String: JSONValue]], within: JSONValue) -> [[String: JSONValue]]? {
        if within == .null { return entries }
        guard case .array(let rows) = within else { return nil }
        var parents: [Data: JSONValue] = [:]
        for row in rows {
            guard case .object(let fields) = row, let id = fields["id"]?.string, case .array(let list)? = fields["within"],
                  list.allSatisfy({ $0.string?.isEmpty == false }), entries.contains(where: { $0["id"]?.string?.utf8.elementsEqual(id.utf8) == true }) else { return nil }
            parents[Data(id.utf8)] = fields["within"]
        }
        return entries.map { entry in
            var entry = entry
            if let list = entry["id"]?.string.flatMap({ parents[Data($0.utf8)] }) { entry["within"] = list }
            return entry
        }
    }

    /// The entries of `kind` replaced by `entries`, in their order: Spotlight
    /// told the difference.
    static func set(kind: String?, _ entries: [[String: JSONValue]], within: JSONValue = .null) -> String? {
        guard let entries = placed(entries, within: within) else { return "TypeError" }
        guard var m = load() else { return "InvalidStateError" }
        let tagged = entries.map { e -> [String: JSONValue] in var e = e; if let kind { e["kind"] = .string(kind) }; return e }
        let others = m.entries.filter { $0["kind"]?.string != kind }
        if let refused = refusal(others + tagged) { return refused }
        let was = Dictionary(m.entries.map { (bytes(key($0)), $0) }, uniquingKeysWith: { a, _ in a })
        let now = Dictionary(tagged.map { (bytes(key($0)), $0) }, uniquingKeysWith: { _, b in b })
        let changed = tagged.filter { was[bytes(key($0))] != $0 }
        let gone = m.entries.filter { $0["kind"]?.string == kind && now[bytes(key($0))] == nil }.map(key)
        m.entries = others + tagged
        return publish(&m, changed: changed, gone: gone) ? nil : "InvalidStateError"
    }

    static func add(_ entry: [String: JSONValue], within: JSONValue = .null) -> String? {
        var entry = entry
        if within != .null { entry["within"] = within }
        guard var m = load() else { return "InvalidStateError" }
        let k = bytes(key(entry))
        var entries = m.entries.filter { bytes(key($0)) != k }
        entries.append(entry)
        if let refused = refusal(entries) { return refused }
        m.entries = entries
        return publish(&m, changed: [entry], gone: []) ? nil : "InvalidStateError"
    }

    @discardableResult static func delete(id: String) -> String? {
        guard var m = load() else { return "InvalidStateError" }
        let named = { (e: [String: JSONValue]) in e["id"]?.string.map(bytes) == bytes(id) }
        let gone = m.entries.filter(named).map(key)
        guard !gone.isEmpty else { return nil }
        m.entries.removeAll(where: named)
        return publish(&m, changed: [], gone: gone) ? nil : "InvalidStateError"
    }

    /// The mirror's entries of `kind` by id, or matching `text` in the title
    /// or description (case- and diacritic-insensitive, in the person's
    /// locale), or all of them in the app's order (D9).
    static func query(kind: String, ids: [String]?, matching text: String?) -> [[String: Any]] {
        let ofKind = (load()?.entries ?? []).filter { $0["kind"]?.string == kind }
        return ContentIndexEntries.answer(ofKind, ids: ids, matching: text, id: { $0["id"]?.string ?? "" },
                                          texts: { [$0["title"]?.string, $0["description"]?.string] }).map(JSONValue.plainFields)
    }

    /// The location of Spotlight's item `identifier`, from the mirror; nil
    /// when the mirror no longer has it (the app then opens at its start).
    public static func location(ofItem identifier: String) -> String? {
        load()?.entries.first { bytes(key($0)) == bytes(identifier) }?["url"]?.string
    }

    // MARK: Spotlight

    #if canImport(CoreSpotlight) && !os(tvOS)
    /// One index named for the app, readable after the first unlock as the app's files are (D4).
    static let index = CSSearchableIndex(name: Bundle.main.bundleIdentifier ?? "app", protectionClass: .completeUntilFirstUserAuthentication)

    private static func item(_ e: [String: JSONValue]) -> CSSearchableItem {
        let attributes = CSSearchableItemAttributeSet(contentType: .content)
        attributes.title = e["title"]?.string
        attributes.contentDescription = e["description"]?.string
        if case .object(let apple)? = e["apple"] {
            if case .array(let words)? = apple["keywords"] { attributes.keywords = words.compactMap(\.string) }
            if case .number(let rating)? = apple["rating"] { attributes.rating = NSNumber(value: rating) }
        }
        let item = CSSearchableItem(uniqueIdentifier: key(e), domainIdentifier: e["kind"]?.string, attributeSet: attributes)
        // An entry ends when the app removes it, not when the system expires it (D4).
        item.expirationDate = .distantFuture
        return item
    }

    @discardableResult private static func publish(_ m: inout Mirror, changed: [[String: JSONValue]], gone: [String]) -> Bool {
        let keys = changed.map(key) + gone
        guard !keys.isEmpty else { return save(m) }
        m.pending = unique(m.pending + keys)
        // Spotlight is told only what the mirror holds as pending, so a crash leaves it to the next launch.
        guard save(m) else { return false }
        tell(changed: changed, gone: gone)
        parametersChanged()
        return true
    }

    /// Each told key's latest change in this process, by the number of the telling that made it.
    private static var stamps: [Data: Int] = [:]
    private static var told = 0
    static func stamp(_ key: String) -> Int? { stamps[bytes(key)] }

    /// Spotlight told, and each key unmarked once it answers.
    private static func tell(changed all: [[String: JSONValue]], gone: [String]) {
        guard mirror?.resetIndex != true else { resetIndex(); return }
        told += 1
        let stamp = told
        for k in all.map(key) + gone { stamps[bytes(k)] = stamp }
        let done = { (keys: [String]) in DispatchQueue.main.async { acknowledge(keys, stamp: stamp) } }
        let changed = all.filter(searchable)
        // An entry kept out of search may still be in Spotlight, from before or from a failed deletion.
        let gone = gone + all.filter { !searchable($0) }.map(key)
        if !changed.isEmpty {
            indexItems(changed.map(item)) { error in
                if let error { ExactContentIndex.log("contentIndex: Spotlight refused \(changed.count) entries: \(error.localizedDescription)") } else { done(changed.map(key)) }
            }
        }
        if !gone.isEmpty {
            deleteItems(gone) { error in
                if let error { ExactContentIndex.log("contentIndex: Spotlight kept \(gone.count) removed entries: \(error.localizedDescription)") } else { done(gone) }
            }
        }
    }

    /// Spotlight answered the telling `stamp`: its keys are unmarked, except
    /// those changed again since, whose newer change is still to be answered.
    static func acknowledge(_ keys: [String], stamp: Int) {
        guard var m = load() else { return }
        let answered = Set(keys.map(bytes).filter { stamps[$0] == stamp })
        guard !answered.isEmpty else { return }
        m.pending.removeAll { answered.contains(bytes($0)) }
        if save(m) { for k in answered { stamps[k] = nil } }
    }

    static var indexItems: ([CSSearchableItem], @escaping (Error?) -> Void) -> Void = { index.indexSearchableItems($0, completionHandler: $1) }
    static var deleteItems: ([String], @escaping (Error?) -> Void) -> Void = { index.deleteSearchableItems(withIdentifiers: $0, completionHandler: $1) }

    static func applyHiddenKinds() {
        guard var m = load() else { return }
        let applied = Set(m.hidden ?? [])
        let returned = applied.subtracting(hiddenKinds)
        if !returned.isEmpty {
            m.hidden = applied.intersection(hiddenKinds).sorted()
            ExactContentIndex.log("contentIndex: kinds back in search \(returned.sorted()) told to Spotlight again")
            publish(&m, changed: m.entries.filter { returned.contains($0["kind"]?.string ?? "") }, gone: [])
        }
        let added = hiddenKinds.subtracting(applied).sorted()
        guard !added.isEmpty else { return }
        m.hidden = Set(m.hidden ?? []).union(added).sorted()
        ExactContentIndex.log("contentIndex: kinds kept out of search \(added) removed from Spotlight")
        publish(&m, changed: [], gone: m.entries.filter { added.contains($0["kind"]?.string ?? "") }.map(key))
    }

    /// What a crash left between the mirror and Spotlight, finished.
    static func finishPending() {
        guard let m = load() else { return }
        guard m.resetIndex != true else { resetIndex(); return }
        if !m.pending.isEmpty {
            let told = Dictionary(m.entries.filter(searchable).map { (bytes(key($0)), $0) }, uniquingKeysWith: { a, _ in a })
            tell(changed: m.pending.compactMap { told[bytes($0)] }, gone: m.pending.filter { told[bytes($0)] == nil })
        }
        let waiting = reindexes
        reindexes = []
        for retry in waiting { DispatchQueue.main.async(execute: retry) }
    }

    private static var resettingIndex = false
    static var deleteAllItems: (@escaping (Error?) -> Void) -> Void = { index.deleteAllSearchableItems(completionHandler: $0) }

    private static func resetIndex() {
        guard !resettingIndex else { return }
        resettingIndex = true
        stamps.removeAll()
        deleteAllItems { error in
            DispatchQueue.main.async {
                guard error == nil else {
                    resettingIndex = false
                    log("contentIndex: the old Spotlight index could not be cleared: \(error!.localizedDescription)")
                    return
                }
                guard var m = load() else { resettingIndex = false; return }
                m.resetIndex = false
                guard save(m) else { resettingIndex = false; return }
                resettingIndex = false
                finishPending()
                applyHiddenKinds()
            }
        }
    }

    private static var reindexes: [() -> Void] = []

    static func reindex(identifiers: [String]?, acknowledge: @escaping () -> Void) {
        guard var m = load() else {
            reindexes.append { reindex(identifiers: identifiers, acknowledge: acknowledge) }
            return
        }
        if m.resetIndex == true {
            reindexes.append { reindex(identifiers: nil, acknowledge: acknowledge) }
            resetIndex()
            return
        }
        var entries = m.entries.filter(searchable), gone: [String] = []
        if let identifiers {
            // An identifier asked for is told again as the mirror now has it:
            // indexed, or deleted when its kind is kept out of search (`tell`)
            // or the mirror no longer holds it.
            let held = Dictionary(m.entries.map { (bytes(key($0)), $0) }, uniquingKeysWith: { a, _ in a })
            let asked = unique(identifiers)
            entries = asked.compactMap { held[bytes($0)] }
            gone = asked.filter { held[bytes($0)] == nil }
        }
        m.pending = unique(m.pending + entries.map(key) + gone)
        guard save(m) else {
            reindexes.append { reindex(identifiers: identifiers, acknowledge: acknowledge) }
            return
        }
        tell(changed: entries, gone: gone)
        acknowledge()
    }

    final class Reindexer: NSObject, CSSearchableIndexDelegate {
        static let shared = Reindexer()
        func searchableIndex(_ searchableIndex: CSSearchableIndex, reindexAllSearchableItemsWithAcknowledgementHandler acknowledgementHandler: @escaping () -> Void) {
            DispatchQueue.main.async { reindex(identifiers: nil, acknowledge: acknowledgementHandler) }
        }
        func searchableIndex(_ searchableIndex: CSSearchableIndex, reindexSearchableItemsWithIdentifiers identifiers: [String], acknowledgementHandler: @escaping () -> Void) {
            DispatchQueue.main.async { reindex(identifiers: identifiers, acknowledge: acknowledgementHandler) }
        }
    }

    /// A search result opened (`CSSearchableItemActionType`): its location, or nil for another activity.
    public static func location(of activity: NSUserActivity) -> String? {
        guard activity.activityType == CSSearchableItemActionType,
              let id = activity.userInfo?[CSSearchableItemActivityIdentifier] as? String else { return nil }
        return location(ofItem: id) ?? "/"
    }
    #else
    @discardableResult private static func publish(_ m: inout Mirror, changed: [[String: JSONValue]], gone: [String]) -> Bool { save(m) }
    public static func location(of activity: NSUserActivity) -> String? { nil }
    #endif

    /// App Shortcuts whose phrases name a parameter learn the index's values
    /// (D9), through the generated module's hooks when it has any.
    private static func parametersChanged() {
        guard let hooks = NSClassFromString("ExactIntentsHooks") as? NSObject.Type else { return }
        _ = hooks.perform(NSSelectorFromString("parametersChanged"))
    }
}

/// A JSON value the mirror keeps, comparable so a change is told only when it differs.
enum JSONValue: Codable, Equatable {
    case string(String), number(Double), bool(Bool), null
    indirect case array([JSONValue]), object([String: JSONValue])

    static func from(_ any: Any?) -> JSONValue {
        switch any {
        case let s as String: return .string(s)
        case let n as NSNumber where CFGetTypeID(n) == CFBooleanGetTypeID(): return .bool(n.boolValue)
        case let n as NSNumber: return .number(n.doubleValue)
        case let a as [Any]: return .array(a.map(from))
        case let o as [String: Any]: return .object(o.mapValues(from))
        default: return .null
        }
    }
    static func fields(_ o: [String: Any]) -> [String: JSONValue] { o.mapValues(from) }
    static func plainFields(_ o: [String: JSONValue]) -> [String: Any] { o.mapValues(\.plain) }
    var plain: Any {
        switch self {
        case .string(let s): return s
        case .number(let n): return n
        case .bool(let b): return b
        case .null: return NSNull()
        case .array(let a): return a.map(\.plain)
        case .object(let o): return o.mapValues(\.plain)
        }
    }
    var string: String? { if case .string(let s) = self { return s }; return nil }

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let n = try? c.decode(Double.self) { self = .number(n) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let a = try? c.decode([JSONValue].self) { self = .array(a) }
        else { self = .object(try c.decode([String: JSONValue].self)) }
    }
    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .string(let s): try c.encode(s)
        case .number(let n): try c.encode(n)
        case .bool(let b): try c.encode(b)
        case .null: try c.encodeNil()
        case .array(let a): try c.encode(a)
        case .object(let o): try c.encode(o)
        }
    }
}
