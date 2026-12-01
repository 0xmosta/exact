// @ref LLP 1126.005 D4 — the record of a kind's placed widgets, which the
// widget extension writes to the App Group and the app answers from.
import Foundation
import CryptoKit

public enum WidgetPlacementRecords {
    /// One read of WidgetKit's placed configurations of a kind.
    public struct Record: Codable, Equatable {
        public var parameters: [String]
        public var digest: String
        /// When the read started, in milliseconds since the Unix epoch.
        public var readAt: Double
        public var order: Order
        public var placements: [[String: String?]]

        public init(parameters: [String], digest: String, listed: [[String: String]], readAt: Double, order: Order) {
            self.parameters = parameters
            self.digest = digest
            self.readAt = readAt
            self.order = order
            var rows: [Data: [String?]] = [:]
            for values in listed {
                let row = parameters.map { values[$0] }
                rows[Record.key(row)] = row
            }
            placements = Record.ordered(rows).map { Dictionary(uniqueKeysWithValues: zip(parameters, $0)) }
        }

        public static func == (a: Record, b: Record) -> Bool { a.bytes == b.bytes }

        /// The same rows and placements, whenever they were read.
        func holdsTheSame(as other: Record) -> Bool {
            var other = other
            other.readAt = readAt
            other.order = order
            return self == other
        }

        fileprivate var bytes: Data? {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys]
            return try? encoder.encode(self)
        }

        fileprivate static func ordered<Value>(_ rows: [Data: Value]) -> [Value] {
            rows.keys.sorted { $0.lexicographicallyPrecedes($1) }.compactMap { rows[$0] }
        }

        fileprivate static func key(_ row: [String?]) -> Data {
            (try? JSONSerialization.data(withJSONObject: row.map { $0.map { $0 as Any } ?? NSNull() })) ?? Data()
        }
    }

    /// When a read started relative to the others. The wall clock cannot order reads:
    /// two can start in the same millisecond, and the clock can be set back while one runs.
    public struct Order: Codable, Equatable {
        /// The extension process that read; a new process has a new one.
        public var process: String
        /// The read's place among that process's reads, counted as each starts.
        public var sequence: UInt64

        public init(process: String, sequence: UInt64) {
            self.process = process; self.sequence = sequence
        }

        private static let process = UUID().uuidString
        private static var started: UInt64 = 0
        /// Its own lock, not the file's queue: a timeline takes an order as it starts and
        /// must not wait for an earlier read's write.
        private static let counting = NSLock()
        public static func next() -> Order {
            counting.lock()
            defer { counting.unlock() }
            started += 1
            return Order(process: process, sequence: started)
        }

        /// Whether a read in this order started after `stored`'s read. A stored read of
        /// another process is taken as earlier, as it is when that process has ended. If
        /// two processes of the extension read at once, the next read corrects the record.
        func follows(_ stored: Order) -> Bool {
            process != stored.process || sequence > stored.sequence
        }
    }

    public static func recordRead(kind: String, parameters: [String], digest: String, asked: [String: String], root: URL?, appID: String?,
                                  query: (@escaping ([[String: String]?]?) -> Void) -> Void,
                                  completion: @escaping (Write?, Double) -> Void) {
        let started = DispatchTime.now()
        let readAt = milliseconds(Date())
        let order = Order.next()
        query { saved in
            let elapsed = Double(DispatchTime.now().uptimeNanoseconds - started.uptimeNanoseconds) / 1_000_000
            guard let saved else { completion(nil, elapsed); return }
            let record = Record(parameters: parameters, digest: digest, listed: saved.compactMap { $0 } + [asked], readAt: readAt, order: order)
            completion(Self.record(kind: kind, record, root: root, appID: appID), elapsed)
        }
    }

    public struct Answer: Equatable {
        public var placements: [[String: String?]]
        public var readAt: Double?
    }

    public struct Mark {
        public var names: [String]
        public var digest: String
        public var within: [String: (kind: String, row: String)]
        public init(names: [String], digest: String, within: [String: (kind: String, row: String)] = [:]) {
            self.names = names; self.digest = digest; self.within = within
        }
    }

    public static func milliseconds(_ date: Date) -> Double { (date.timeIntervalSince1970 * 1000).rounded(.down) }

    /// The record of this build's rows, after D2's rule on the saved choices. With
    /// no such record, no placements and no `readAt`.
    public static func answer(_ record: Record?, mark: Mark?, root: URL?) -> Answer {
        guard let mark, let record, record.digest == mark.digest else { return Answer(placements: [], readAt: nil) }
        var rows: [Data: [String?]] = [:]
        for saved in record.placements {
            var values = saved
            for (row, parent) in mark.within {
                values[row] = ContentIndexEntries.child(kind: parent.kind, id: saved[row] ?? nil, parent: saved[parent.row] ?? nil, root: root)
            }
            let row = mark.names.map { values[$0] ?? nil }
            rows[Record.key(row)] = row
        }
        return Answer(placements: Record.ordered(rows).map { Dictionary(uniqueKeysWithValues: zip(mark.names, $0)) }, readAt: record.readAt)
    }

    private static let queue = DispatchQueue(label: "exact.widget-placements")
    private static func file(_ root: URL, kind: String) -> URL {
        let digest = SHA256.hash(data: Data(kind.utf8)).map { String(format: "%02x", $0) }.joined()
        return root.appendingPathComponent("widget-placements-" + digest + ".json")
    }

    public static func read(kind: String, root: URL?) -> Record? {
        guard let root, let data = try? Data(contentsOf: file(root, kind: kind)) else { return nil }
        return try? JSONDecoder().decode(Record.self, from: data)
    }

    public enum Write: Equatable {
        /// The stored read started later, or is this one.
        case kept
        /// There is no App Group, or the file could not be written.
        case failed
        /// Only the time of the read changed.
        case readAt
        /// The placements changed; the app is pinged.
        case placements
    }

    /// Keeps `record` as the kind's unless the stored read started at the same time or
    /// later. The app is pinged only when the placements change: a ping asks every
    /// reader again, and a reader can cause a reload, which would make another read.
    @discardableResult
    public static func record(kind: String, _ record: Record, root: URL?, appID: String?) -> Write {
        guard let root else { return .failed }
        return queue.sync {
            let stored = read(kind: kind, root: root)
            if let stored, !record.order.follows(stored.order) { return .kept }
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys]
            guard let data = try? encoder.encode(record), (try? data.write(to: file(root, kind: kind), options: .atomic)) != nil else { return .failed }
            if stored?.holdsTheSame(as: record) == true { return .readAt }
            if let appID {
                CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName((appID + ".widget-placements") as CFString), nil, nil, true)
            }
            return .placements
        }
    }
}
