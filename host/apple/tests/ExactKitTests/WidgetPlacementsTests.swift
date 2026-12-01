import XCTest
import ExactCore
@testable import ExactIndexMirror
@testable import ExactWidgetPublication

/// The record of a kind's placed widgets, from the extension's read to the app's answer (LLP 1126.005 D4).
final class WidgetPlacementsTests: XCTestCase {
    private var root: URL!
    private var reloads: [String] = []
    private let rows = ["shelf", "book"]
    private let piranesi = ["shelf": "reading", "book": "b1"], finished = ["shelf": "done"]
    private let mark = WidgetPlacementRecords.Mark(names: ["shelf", "book"], digest: "rows", within: ["book": (kind: "book", row: "shelf")])
    private let now = Date(timeIntervalSince1970: 1_764_374_400)

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("placements-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        WidgetPlacements.marks = ["progress": mark, "cover": mark]
        WidgetPlacements.active = false
        WidgetPlacements.activation = 0
        WidgetPlacements.reloadedIn = [:]
    }
    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
        WidgetPlacements.marks = [:]
    }

    private var started: UInt64 = 0
    /// A read that started `ago` seconds before `now`, as the `order`th read of `process`;
    /// by default after every read before it.
    @discardableResult
    private func extensionReads(_ listed: [[String: String]], ago: TimeInterval = 0, order: UInt64? = nil, process: String = "extension",
                                kind: String = "progress", digest: String? = nil) -> WidgetPlacementRecords.Write {
        started = order ?? started + 1
        let record = WidgetPlacementRecords.Record(parameters: rows, digest: digest ?? mark.digest, listed: listed,
                                                   readAt: WidgetPlacementRecords.milliseconds(now - ago),
                                                   order: .init(process: process, sequence: started))
        return WidgetPlacementRecords.record(kind: kind, record, root: root, appID: nil)
    }
    private func ask(kind: String = "progress") -> (readAt: Double?, books: [String?]) {
        var answer: [String: Any] = [:]
        WidgetPlacements.answer(kind: kind, root: root, reload: { [unowned self] in reloads.append($0) }) { answer = $0 }
        let placements = answer["placements"] as? [[String: Any]] ?? []
        return (answer["readAt"] as? Double, placements.map { $0["book"] as? String })
    }

    func testTheAnswerIsTheLastReadOfThisBuildsRowsWithItsTime() {
        XCTAssertNil(ask().readAt, "no read yet")
        XCTAssertEqual(ask().books, [])

        extensionReads([piranesi, finished, piranesi], ago: 5)
        let read = ask()
        XCTAssertEqual(read.readAt, WidgetPlacementRecords.milliseconds(now - 5), "the time the read started")
        XCTAssertEqual(read.books, [nil, "b1"], "an unchosen row is null, and equal placements are one")

        WidgetPlacements.marks["progress"]?.digest = "other values under the same names"
        XCTAssertNil(ask().readAt, "a record written for other rows, values or defaults is another build's")
        XCTAssertEqual(ask().books, [])
        WidgetPlacements.marks["progress"] = mark

        extensionReads([])
        XCTAssertEqual(ask().books, [], "a read that lists none of the kind")
        XCTAssertEqual(ask().readAt, WidgetPlacementRecords.milliseconds(now))
        XCTAssertNil(ask(kind: "cover").readAt, "another kind has its own record")
    }

    func testAnEarlierReadNeverReplacesALaterOne() throws {
        XCTAssertEqual(extensionReads([piranesi], order: 1), .placements)
        XCTAssertEqual(extensionReads([finished], order: 3), .placements, "a later read replaces it")
        XCTAssertEqual(extensionReads([piranesi], order: 2), .kept, "a slow read that started before it does not")
        XCTAssertEqual(ask().books, [nil])
        XCTAssertEqual(extensionReads([finished], order: 3), .kept, "the same read again writes nothing")

        extensionReads([finished, piranesi], kind: "cover")
        XCTAssertEqual(ask().books, [nil], "a write of another kind keeps this one")
        XCTAssertEqual(ask(kind: "cover").books, [nil, "b1"])

        try FileManager.default.removeItem(at: root)
        XCTAssertEqual(extensionReads([piranesi]), .failed, "a write that fails is not taken for a kept read")
    }

    func testEachKindOwnsItsFileIncludingLongKinds() throws {
        let longKind = String(repeating: "A", count: 240)
        XCTAssertEqual(extensionReads([piranesi]), .placements)
        XCTAssertEqual(extensionReads([finished], kind: longKind), .placements)
        let files = try FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)
        XCTAssertEqual(files.count, 2)
        let records = try files.map { try JSONDecoder().decode(WidgetPlacementRecords.Record.self, from: Data(contentsOf: $0)) }
        XCTAssertEqual(records.count, 2)
        XCTAssertEqual(ask().books, ["b1"])
        XCTAssertEqual(extensionReads([finished], kind: longKind), .readAt)
        XCTAssertEqual(ask().books, ["b1"])
    }

    #if os(macOS)
    func testTwoExtensionProcessesKeepBothKinds() throws {
        let environment = ProcessInfo.processInfo.environment
        if let directory = environment["EXACT_PLACEMENT_TEST_ROOT"], let kind = environment["EXACT_PLACEMENT_TEST_KIND"] {
            for sequence in 1...30 {
                let record = WidgetPlacementRecords.Record(parameters: ["book"], digest: "rows", listed: [["book": kind]], readAt: Double(sequence), order: .init(process: kind, sequence: UInt64(sequence)))
                XCTAssertEqual(WidgetPlacementRecords.record(kind: kind, record, root: URL(fileURLWithPath: directory), appID: nil), sequence == 1 ? .placements : .readAt)
            }
            return
        }
        var processes: [Process] = []
        let completed = expectation(description: "both extension processes exit")
        completed.expectedFulfillmentCount = 2
        for kind in ["progress", "cover"] {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/xcrun")
            process.arguments = ["xctest", "-XCTest", "ExactKitTests.WidgetPlacementsTests/testTwoExtensionProcessesKeepBothKinds", Bundle(for: Self.self).bundlePath]
            process.environment = environment.merging(["EXACT_PLACEMENT_TEST_ROOT": root.path, "EXACT_PLACEMENT_TEST_KIND": kind]) { _, new in new }
            process.terminationHandler = { _ in completed.fulfill() }
            processes.append(process)
            try process.run()
        }
        wait(for: [completed], timeout: 30)
        for process in processes { XCTAssertEqual(process.terminationStatus, 0) }
        XCTAssertEqual(ask().books, ["progress"])
        XCTAssertEqual(ask(kind: "cover").books, ["cover"])
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path).count, 2)
    }
    #endif

    func testTheClockDoesNotOrderReads() {
        XCTAssertEqual(extensionReads([finished], order: 2), .placements)
        XCTAssertEqual(extensionReads([piranesi], order: 1), .kept, "a read that started first in the same millisecond")
        XCTAssertEqual(ask().books, [nil])

        XCTAssertEqual(extensionReads([piranesi], ago: 60, order: 4), .placements, "the clock was set back a minute before this read")
        XCTAssertEqual(extensionReads([finished], ago: 0, order: 3), .kept, "a read that started before the change has the later time")
        XCTAssertEqual(ask().books, ["b1"])
        XCTAssertEqual(ask().readAt, WidgetPlacementRecords.milliseconds(now - 60), "readAt is the clock's, as it was then")

        XCTAssertEqual(extensionReads([finished], order: 1, process: "relaunched"), .placements, "a new process of the extension reads after the last one")
        XCTAssertEqual(ask().books, [nil])
    }

    func testALaterReadOfTheSamePlacementsUpdatesTheTimeWithoutAskingTheReadersAgain() {
        XCTAssertEqual(extensionReads([piranesi, finished], ago: 10), .placements)
        XCTAssertEqual(extensionReads([finished, piranesi], ago: 5), .readAt, "the same placements in another order, read later")
        XCTAssertEqual(ask().readAt, WidgetPlacementRecords.milliseconds(now - 5), "the next answer has the later time")
        XCTAssertEqual(extensionReads([finished], ago: 1), .placements)
        XCTAssertEqual(extensionReads([finished], ago: 1, digest: "another build"), .placements, "another build's rows are a change")
    }

    func testIdsThatDifferOnlyInTheirUnicodeFormAreDifferentPlacements() {
        let composed = ["shelf": "reading", "book": "\u{e9}"], decomposed = ["shelf": "reading", "book": "e\u{301}"]
        extensionReads([composed], ago: 1)
        XCTAssertEqual(extensionReads([decomposed], ago: 1), .placements, "a read of the other form in the same millisecond is another record")
        XCTAssertEqual(ask().books.map { $0.map { Array($0.unicodeScalars) } }, [Array("e\u{301}".unicodeScalars)])
        extensionReads([composed, decomposed], ago: -1)
        XCTAssertEqual(ask().books.count, 2, "and the two are kept apart")
    }

    func testAPlacementFollowsWhereItsEntryIsPublishedNow() throws {
        let file = ExactContentIndex.file
        ExactContentIndex.file = root.appendingPathComponent("exact-content-index.json")
        ExactContentIndex.widgetKinds = ["book", "shelf"]
        ExactContentIndex.widgetRoot = root
        defer { ExactContentIndex.widgetKinds = []; ExactContentIndex.widgetRoot = nil; ExactContentIndex.file = file }
        func publish(_ shelves: KeyValuePairs<String, String>) {
            let books = shelves.map { JSONValue.fields(["id": $0.key, "title": $0.key, "url": "/book/\($0.key)"]) }
            XCTAssertNil(ExactContentIndex.set(kind: "book", books, within: JSONValue.from(shelves.map { ["id": $0.key, "within": [$0.value]] })))
        }
        let dune = ["shelf": "reading", "book": "b2"]
        publish(["b1": "reading", "b2": "reading"])
        extensionReads([piranesi, dune])
        XCTAssertEqual(ask().books, ["b1", "b2"])

        let asksAgain = expectation(forNotification: Notification.Name("exact.widgets.placementsChanged"), object: nil)
        publish(["b1": "done", "b2": "reading"])
        wait(for: [asksAgain], timeout: 5)
        XCTAssertEqual(ask().books, ["b2", nil], "an entry published under another parent is none, with no read between")
        publish(["b1": "done", "b2": "done"])
        XCTAssertEqual(ask().books, [nil], "two placements that now give the same values are one configuration")
        publish(["b1": "reading", "b2": "done"])
        XCTAssertEqual(ask().books, ["b1", nil], "the saved choice is answered again when its entry is back")
    }

    func testTheProductionQueryStartsBeforeItsCallbackAndKeepsItsOwnConfiguration() {
        var callbacks: [([[String: String]?]?) -> Void] = []
        var writes: [WidgetPlacementRecords.Write?] = []
        func start(_ asked: [String: String]) {
            WidgetPlacementRecords.recordRead(kind: "progress", parameters: rows, digest: mark.digest, asked: asked, root: root, appID: nil,
                query: { callbacks.append($0) }, completion: { write, _ in writes.append(write) })
        }
        start(piranesi)
        start(finished)
        XCTAssertNil(ask().readAt, "neither query has answered; starting it does not wait")
        callbacks[1]([])
        callbacks[0]([piranesi])
        XCTAssertEqual(writes, [.placements, .kept])
        XCTAssertEqual(ask().books, [nil], "the later timeline's own configuration was absent from WidgetKit's list")
        start(piranesi)
        callbacks[2]([finished, nil])
        XCTAssertEqual(ask().books, [nil, "b1"], "the listed and requested configurations are both kept")
        start(finished)
        callbacks[3](nil)
        XCTAssertNil(writes.last!)
        XCTAssertEqual(ask().books, [nil, "b1"], "a failed query keeps the previous read")
    }

    func testAnInactiveReadDoesNotSpendTheNextActivationReload() {
        WidgetPlacements.install(root: root, appID: nil)
        #if os(macOS)
        let prefix = "NSApplication"
        #else
        let prefix = "UIApplication"
        #endif
        NotificationCenter.default.post(name: Notification.Name(prefix + "DidBecomeActiveNotification"), object: nil)
        NotificationCenter.default.post(name: Notification.Name(prefix + "WillResignActiveNotification"), object: nil)
        _ = ask(kind: "cover")
        XCTAssertTrue(reloads.isEmpty)
        NotificationCenter.default.post(name: Notification.Name(prefix + "DidBecomeActiveNotification"), object: nil)
        _ = ask(kind: "cover")
        _ = ask(kind: "cover")
        XCTAssertEqual(reloads, ["cover"])
    }

    func testEachActivationReloadsAKindOnceAndAsksTheReadersAgain() {
        WidgetPlacements.install(root: root, appID: nil)
        WidgetPlacements.install(root: root, appID: nil)
        _ = ask()
        XCTAssertEqual(reloads, [], "a launch that has not become active reloads nothing")
        var changes = 0
        let observer = NotificationCenter.default.addObserver(forName: Notification.Name("exact.widgets.placementsChanged"), object: nil, queue: nil) { _ in changes += 1 }
        defer { NotificationCenter.default.removeObserver(observer) }
        func activate() {
            #if os(macOS)
            NotificationCenter.default.post(name: Notification.Name("NSApplicationDidBecomeActiveNotification"), object: nil)
            #else
            NotificationCenter.default.post(name: Notification.Name("UIApplicationDidBecomeActiveNotification"), object: nil)
            #endif
        }
        activate()
        XCTAssertEqual(changes, 1, "one activation asks the readers once, however often installed")
        _ = ask()
        _ = ask()
        _ = ask(kind: "cover")
        XCTAssertEqual(reloads, ["progress", "cover"], "each kind once in an activation")
        activate()
        _ = ask()
        XCTAssertEqual(reloads, ["progress", "cover", "progress"])
    }
}
