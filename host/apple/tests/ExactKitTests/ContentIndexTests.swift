#if !os(tvOS)
import XCTest
import ExactCore
#if canImport(CoreSpotlight)
import CoreSpotlight
#endif
@testable import ExactKit
@testable import ExactToolDoor
@testable import ExactIndexMirror

/// The content index's mirror and the door's answers with no session (LLP 1133.023 D4, D9, D7).
final class ContentIndexTests: XCTestCase {
    private var directory: URL!
    private let indexItems = ExactContentIndex.indexItems

    override func setUp() {
        super.setUp()
        ExactContentIndex.indexItems = { _, done in done(nil) }
        directory = FileManager.default.temporaryDirectory.appendingPathComponent("content-index-\(UUID().uuidString)")
        ExactContentIndex.file = directory.appendingPathComponent("exact-content-index.json")
        ExactContentIndex.install()
        ExactTools.install()
    }
    override func tearDown() {
        // Spotlight's answers the test left queued settle against its own mirror, not the next test's.
        waitForMainQueue()
        try? FileManager.default.removeItem(at: directory)
        ExactContentIndex.indexItems = indexItems
        super.tearDown()
    }

    private func book(_ id: String, _ title: String, _ author: String) -> [String: JSONValue] {
        JSONValue.fields(["id": id, "title": title, "description": author, "url": "/book/\(id)"])
    }

    /// What the generated entity query posts, answered by the host with no session booted.
    private func query(_ kind: String, ids: [String]? = nil, matching: String? = nil) -> [String] {
        let body = NSMutableDictionary(dictionary: ["kind": kind])
        if let ids { body["ids"] = ids }
        if let matching { body["matching"] = matching }
        NotificationCenter.default.post(name: Notification.Name("exact.contentIndex.query"), object: body)
        return (body["entries"] as? [[String: Any]] ?? []).compactMap { $0["id"] as? String }
    }

    func testTheEntityQueryAnswersFromTheMirrorWithNoSession() {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke"), book("2", "Dune", "Frank Herbert")]))
        // Suggested: the app's order. By id: the ids asked, in their order.
        XCTAssertEqual(query("book"), ["1", "2"])
        XCTAssertEqual(query("book", ids: ["2", "9", "1"]), ["2", "1"])
        // Matching: title or description, case- and diacritic-insensitive.
        XCTAssertEqual(query("book", matching: "HÉR"), ["2"])
        XCTAssertEqual(query("book", matching: "piran"), ["1"])
        XCTAssertEqual(query("author"), [])
        // A fresh read of the file, as the next launch makes, answers the same.
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(query("book", matching: "dune"), ["2"])
    }

    /// The list a widget extension reads (LLP 1126 D2) follows the mirror for the
    /// kinds the widgets name, and answers a query as the mirror does.
    func testTheWidgetsListFollowsTheMirrorAndAnswersAsItDoes() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        ExactContentIndex.widgetKinds = []
        ExactContentIndex.widgetRoot = directory
        defer { ExactContentIndex.widgetKinds = []; ExactContentIndex.widgetRoot = nil }
        func published(_ kind: String, ids: [String]? = nil, matching: String? = nil) -> [String] {
            ContentIndexEntries.published(kind: kind, ids: ids, matching: matching, root: directory).map(\.id)
        }
        XCTAssertEqual(published("book"), [], "nothing before the app publishes")
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke"), book("2", "Dune", "Frank Herbert")]))
        XCTAssertEqual(published("book"), [], "an app without widget entity parameters leaves its index private")
        // An update adds the picker to an app that already indexed these books.
        ExactContentIndex.widgetKinds = ["book"]
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(query("book"), ["1", "2"])
        XCTAssertEqual(published("book"), ["1", "2"])
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("s", "Reading", "")]))
        for (ids, matching) in [(nil, nil), (["2", "9", "1"], nil), (nil, "HÉR"), (nil, "piran")] as [([String]?, String?)] {
            XCTAssertEqual(published("book", ids: ids, matching: matching), query("book", ids: ids, matching: matching))
        }
        XCTAssertEqual(published("shelf"), [], "a kind no widget names stays in the app's container")
        // A saved choice keeps its id when the list no longer has it.
        XCTAssertEqual(ContentIndexEntries.chosen(kind: "book", ids: ["9", "2"], title: "Book", root: directory), [
            ContentIndexEntries.Entry(id: "9", title: "Book", description: nil),
            ContentIndexEntries.Entry(id: "2", title: "Dune", description: "Frank Herbert"),
        ])
        ExactContentIndex.delete(id: "1")
        XCTAssertEqual(published("book"), ["2"])
        XCTAssertNil(ExactContentIndex.set(kind: "book", []))
        XCTAssertEqual(published("book"), [], "an index the app clears clears the list")
    }

    func testAWidgetRowWithinAParentListsTheEntriesWithinItsChoice() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        ExactContentIndex.widgetKinds = ["book", "shelf"]
        ExactContentIndex.widgetRoot = directory
        defer { ExactContentIndex.widgetKinds = []; ExactContentIndex.widgetRoot = nil }
        func within(_ entry: [String: JSONValue], _ parents: Any?) -> [String: JSONValue] {
            var entry = entry
            entry["within"] = JSONValue.from(parents)
            return entry
        }
        for refused in [["reading", ""], ["reading", 7], "reading"] as [Any] {
            XCTAssertEqual(ExactContentIndex.set(kind: "book", [within(book("1", "Piranesi", "Susanna Clarke"), refused)]), "TypeError", "\(refused)")
        }
        XCTAssertNil(ExactContentIndex.set(kind: "book", [
            within(book("1", "Piranesi", "Susanna Clarke"), ["reading"]),
            within(book("2", "Dune", "Frank Herbert"), ["done", "want"]),
            within(book("3", "Atlas", "Anyone"), nil),
            within(book("4", "Nowhere", "Nobody"), []),
        ]))
        let unplaced = (1...4).map { book("\($0)", "Book \($0)", "") }
        for refused in [[["id": "9", "within": ["reading"]]], [["id": "1", "within": [""]]], [["id": "1"]], ["1"], "1",
                        [["id": "1", "within": [""]], ["id": "1", "within": ["reading"]]]] as [Any] {
            XCTAssertEqual(ExactContentIndex.set(kind: "book", unplaced, within: JSONValue.from(refused)), "TypeError", "\(refused)")
        }
        XCTAssertEqual(ExactContentIndex.add(book("5", "Alone", ""), within: JSONValue.from([""])), "TypeError")
        XCTAssertEqual(ContentIndexEntries.published(kind: "book", within: "done", root: directory).map(\.id), ["2", "3"], "a refused call keeps the entries")
        XCTAssertNil(ExactContentIndex.set(kind: "book", [
            book("1", "Piranesi", "Susanna Clarke"), book("2", "Dune", "Frank Herbert"), book("3", "Atlas", "Anyone"), book("4", "Nowhere", "Nobody"),
        ], within: JSONValue.from([["id": "1", "within": ["reading"]], ["id": "2", "within": ["done", "want"]], ["id": "4", "within": [String]()]])), "the call names each entry's parents")
        func published(within parent: String?, matching: String? = nil) -> [String] {
            ContentIndexEntries.published(kind: "book", matching: matching, within: parent, root: directory).map(\.id)
        }
        XCTAssertEqual(published(within: nil), ["1", "2", "3", "4"], "no parent chosen: every entry")
        XCTAssertEqual(published(within: "reading"), ["1", "3"], "an entry with no parents belongs to every one")
        XCTAssertEqual(published(within: "want"), ["2", "3"])
        XCTAssertEqual(published(within: "done", matching: "pir"), [], "search follows the parent too")
        XCTAssertEqual(query("book"), ["1", "2", "3", "4"], "a tool's parameter lists every entry")
        let answered = NSMutableDictionary()
        NotificationCenter.default.post(name: Notification.Name("exact.contentIndex.entries"), object: answered)
        XCTAssertEqual((answered["entries"] as? [[String: Any]])?.contains { $0["within"] != nil }, false, "the app reads the entries as it published them")
        XCTAssertEqual(ContentIndexEntries.published(kind: "book", ids: ["1"], within: "done", root: directory).map(\.id), ["1"], "a saved id is answered whatever the parent")
        XCTAssertNil(ContentIndexEntries.child(kind: "book", id: "1", parent: "done", root: directory), "a saved child the list places elsewhere reaches the refresh as none")
        XCTAssertEqual(ContentIndexEntries.child(kind: "book", id: "1", parent: "reading", root: directory), "1")
        XCTAssertEqual(ContentIndexEntries.child(kind: "book", id: "1", parent: nil, root: directory), "1")
        XCTAssertEqual(ContentIndexEntries.child(kind: "book", id: "9", parent: "done", root: directory), "9", "an id the list lacks passes")
    }

    func testParentsAndIdsInAnotherUnicodeFormAreOthers() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        ExactContentIndex.widgetKinds = ["book"]
        ExactContentIndex.widgetRoot = directory
        defer { ExactContentIndex.widgetKinds = []; ExactContentIndex.widgetRoot = nil }
        let composed = "\u{e9}", decomposed = "e\u{301}"
        func place(under parent: String) {
            XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", ""), book(composed, "Composed", ""), book(decomposed, "Decomposed", "")],
                                               within: JSONValue.from([["id": "1", "within": [parent]]])))
        }
        func published(within parent: String) -> [String] {
            ContentIndexEntries.published(kind: "book", within: parent, root: directory).filter { $0.id == "1" }.map(\.id)
        }
        place(under: composed)
        XCTAssertEqual(published(within: composed), ["1"])
        XCTAssertEqual(published(within: decomposed), [], "a parent in another form is another parent")
        XCTAssertNil(ContentIndexEntries.child(kind: "book", id: "1", parent: decomposed, root: directory))
        place(under: decomposed)
        XCTAssertEqual(published(within: decomposed), ["1"], "a move between the two forms reaches the widgets' list")
        XCTAssertEqual(published(within: composed), [])
        XCTAssertEqual(ContentIndexEntries.published(kind: "book", ids: [decomposed], root: directory).map(\.title), ["Decomposed"],
                       "a saved id finds its own entry, not one equal to it in another form")
    }

    func testCanonicallyEquivalentChildIdsKeepTheirOwnParents() {
        let composed = "\u{e9}", decomposed = "e\u{301}"
        let parents = JSONValue.from([
            ["id": composed, "within": ["first"]],
            ["id": decomposed, "within": ["second"]]
        ])
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "First", ""), book(decomposed, "Second", "")], within: parents))
        for (id, parent) in [(composed, "first"), (decomposed, "second")] {
            let entries = ExactContentIndex.query(kind: "book", ids: [id], matching: nil)
            XCTAssertEqual(entries.count, 1)
            XCTAssertEqual(entries.first?["within"] as? [String], [parent])
        }
        XCTAssertEqual(ExactContentIndex.set(kind: "book", [book(composed, "First", "")], within: JSONValue.from([["id": decomposed, "within": ["other"]]])), "TypeError")
    }

    func testSetReplacesOneKindAndKeepsTheOthers() {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke")]))
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("s", "Reading", "")]))
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("2", "Dune", "Frank Herbert")]))
        XCTAssertEqual(query("book"), ["2"])
        XCTAssertEqual(query("shelf"), ["s"])
        XCTAssertEqual(ExactContentIndex.location(ofItem: "book:2"), "/book/2")
        XCTAssertNil(ExactContentIndex.location(ofItem: "book:1"), "a removed entry opens the app at its start")
        ExactContentIndex.delete(id: "2")
        XCTAssertEqual(query("book"), [])
    }

    #if canImport(CoreSpotlight)
    /// Spotlight's answer to a key's first change leaves it pending while a
    /// later change is unanswered: a crash then leaves the later one to the
    /// next launch.
    func testAnAnswerUnmarksOnlyTheChangeItAnswers() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke")]))
        let first = try XCTUnwrap(ExactContentIndex.stamp("book:1"))
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke, 2020")]))
        let second = try XCTUnwrap(ExactContentIndex.stamp("book:1"))
        XCTAssertNotEqual(first, second)
        ExactContentIndex.acknowledge(["book:1"], stamp: first)
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["book:1"], "the newer change is still unanswered")
        ExactContentIndex.acknowledge(["book:1"], stamp: second)
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
    }

    func testAnUnreadableMirrorSurvivesEveryCallerAndRecoversWithoutRelaunch() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        let original = try Data(contentsOf: ExactContentIndex.file)
        let realDelete = ExactContentIndex.deleteItems
        var deleted: [[String]] = []
        ExactContentIndex.deleteItems = { keys, _ in deleted.append(keys) }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: ExactContentIndex.file.path)
            ExactContentIndex.deleteItems = realDelete
            ExactContentIndex.hiddenKinds = []
        }
        ExactContentIndex.file = ExactContentIndex.file
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: ExactContentIndex.file.path)
        XCTAssertThrowsError(try Data(contentsOf: ExactContentIndex.file))
        ExactContentIndex.applyHiddenKinds()
        ExactContentIndex.finishPending()
        XCTAssertEqual(ExactContentIndex.set(kind: "book", []), "InvalidStateError")
        XCTAssertEqual(ExactContentIndex.add(book("new", "New", "")), "InvalidStateError")
        XCTAssertEqual(ExactContentIndex.delete(id: "reading"), "InvalidStateError")
        let entries = NSMutableDictionary()
        NotificationCenter.default.post(name: Notification.Name("exact.contentIndex.entries"), object: entries)
        XCTAssertEqual(entries["error"] as? String, "InvalidStateError")
        var indexed = false
        ExactContentIndex.indexItems = { _, done in indexed = true; done(nil) }
        let reindexed = expectation(description: "deferred reindex")
        ExactContentIndex.reindex(identifiers: nil) { reindexed.fulfill() }
        XCTAssertFalse(indexed)
        _ = query("shelf")
        XCTAssertTrue(deleted.isEmpty)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: ExactContentIndex.file.path)
        XCTAssertEqual(try Data(contentsOf: ExactContentIndex.file), original)
        XCTAssertEqual(query("shelf"), ["reading"])
        XCTAssertTrue(deleted.contains(["shelf:reading"]))
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, ["shelf"])
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["shelf:reading"])
        wait(for: [reindexed], timeout: 5)
    }

    func testAReindexFailureStaysPendingAcrossReloadAndAcknowledgesOnce() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "First", ""), book("2", "Second", "")]))
        waitForMainQueue()
        for identifiers: [String]? in [nil, ["book:1"]] {
            var sent: [[String]] = [], replies: [(Error?) -> Void] = [], acknowledgements = 0
            ExactContentIndex.indexItems = { items, done in sent.append(items.map(\.uniqueIdentifier)); replies.append(done) }
            let wanted: Set<String> = Set(identifiers ?? ["book:1", "book:2"])
            ExactContentIndex.reindex(identifiers: identifiers) { acknowledgements += 1 }
            XCTAssertEqual(acknowledgements, 1, "the persisted retry owns the work before Spotlight answers")
            XCTAssertEqual(Set(ExactContentIndex.pendingKeys), wanted)
            try XCTUnwrap(replies.first)(NSError(domain: "spotlight", code: 1))
            ExactContentIndex.file = ExactContentIndex.file
            XCTAssertEqual(Set(ExactContentIndex.pendingKeys), wanted, "the retry survives forgetting the cached mirror")
            ExactContentIndex.finishPending()
            XCTAssertEqual(sent.count, 2)
            XCTAssertEqual(Set(sent.last ?? []), wanted)
            try XCTUnwrap(replies.last)(nil)
            waitForMainQueue()
            XCTAssertEqual(ExactContentIndex.pendingKeys, [])
            ExactContentIndex.finishPending()
            XCTAssertEqual(sent.count, 2)
            XCTAssertEqual(acknowledgements, 1)
        }
    }

    func testAReindexWaitsForItsPendingKeysToBeWritten() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "First", "")]))
        waitForMainQueue()
        var indexed = 0, acknowledgements = 0
        ExactContentIndex.indexItems = { _, done in indexed += 1; done(nil) }
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: directory.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: directory.path) }
        ExactContentIndex.reindex(identifiers: nil) { acknowledgements += 1 }
        ExactContentIndex.finishPending()
        XCTAssertEqual(indexed, 0)
        XCTAssertEqual(acknowledgements, 0)
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: directory.path)
        NotificationCenter.default.post(name: Notification.Name("UIApplicationDidBecomeActiveNotification"), object: nil)
        waitForMainQueue()
        waitForMainQueue()
        XCTAssertEqual(indexed, 1)
        XCTAssertEqual(acknowledgements, 1)
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
        ExactContentIndex.finishPending()
        XCTAssertEqual(indexed, 1)
        XCTAssertEqual(acknowledgements, 1)
    }

    /// Spotlight asks again for identifiers it was told about, as after a
    /// deletion it journalled and failed to apply: one the mirror keeps out
    /// of search, or no longer holds, is deleted again.
    func testAReindexDeletesAHiddenOrRemovedIdentifierAgain() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "First", "")]))
        waitForMainQueue()
        var indexed: [String] = [], deleted: [String] = [], replies: [(Error?) -> Void] = [], acknowledgements = 0
        let realDelete = ExactContentIndex.deleteItems
        ExactContentIndex.indexItems = { items, done in indexed += items.map(\.uniqueIdentifier); done(nil) }
        ExactContentIndex.deleteItems = { keys, done in deleted += keys; replies.append(done) }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer { ExactContentIndex.deleteItems = realDelete; ExactContentIndex.hiddenKinds = [] }
        ExactContentIndex.reindex(identifiers: ["shelf:reading", "book:gone", "book:1"]) { acknowledgements += 1 }
        XCTAssertEqual(indexed, ["book:1"])
        XCTAssertEqual(Set(deleted), ["shelf:reading", "book:gone"])
        XCTAssertEqual(acknowledgements, 1)
        waitForMainQueue()
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(Set(ExactContentIndex.pendingKeys), ["shelf:reading", "book:gone"], "owed until Spotlight answers")
        try XCTUnwrap(replies.first)(nil)
        waitForMainQueue()
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
    }

    /// A retry tells each pending key's own entry, not one equal to it in
    /// another Unicode form, and settles only that key.
    func testARetryTellsTheEntryOfItsOwnUnicodeForm() throws {
        let composed = "\u{e9}", decomposed = "e\u{301}", key = "book:e%CC%81"
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "Composed", ""), book(decomposed, "Decomposed", "")]))
        waitForMainQueue()
        var sent: [CSSearchableItem] = []
        ExactContentIndex.indexItems = { items, done in sent += items; done(NSError(domain: "spotlight", code: 1)) }
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "Composed", ""), book(decomposed, "Decomposed again", "")]))
        XCTAssertEqual(ExactContentIndex.pendingKeys, [key])
        let retries: [() -> Void] = [{ ExactContentIndex.finishPending() }, { ExactContentIndex.reindex(identifiers: [key]) {} }]
        for retry in retries {
            sent = []
            retry()
            XCTAssertEqual(sent.map(\.uniqueIdentifier), [key])
            XCTAssertEqual(sent.map(\.attributeSet.title), ["Decomposed again"])
        }
        ExactContentIndex.indexItems = { items, done in sent = items; done(nil) }
        ExactContentIndex.finishPending()
        waitForMainQueue()
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
    }

    func testAddAndDeleteKeepAnIdInAnotherUnicodeForm() {
        let composed = "\u{e9}", decomposed = "e\u{301}"
        func titles() -> [String] { ExactContentIndex.query(kind: "book", ids: nil, matching: nil).compactMap { $0["title"] as? String } }
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "Composed", "")]))
        var entry = book(decomposed, "Decomposed", "")
        entry["kind"] = .string("book")
        XCTAssertNil(ExactContentIndex.add(entry))
        XCTAssertEqual(titles(), ["Composed", "Decomposed"])
        XCTAssertEqual(ExactContentIndex.location(ofItem: "book:e%CC%81").map { Array($0.utf8) }, Array("/book/\(decomposed)".utf8))
        XCTAssertEqual(ExactContentIndex.location(ofItem: "book:%C3%A9").map { Array($0.utf8) }, Array("/book/\(composed)".utf8))
        ExactContentIndex.delete(id: composed)
        XCTAssertEqual(titles(), ["Decomposed"])
    }

    /// An entry left out while its id's other Unicode form stays is deleted.
    /// One replaced by an entry that differs from it only in Unicode form is
    /// deleted, and the new one indexed.
    func testSetDeletesTheUnicodeFormLeftOutAndIndexesTheOneThatReplacesIt() {
        let composed = "\u{e9}", decomposed = "e\u{301}"
        var indexed: [String] = [], deleted: [String] = []
        let realDelete = ExactContentIndex.deleteItems
        ExactContentIndex.indexItems = { items, done in indexed += items.map(\.uniqueIdentifier); done(nil) }
        ExactContentIndex.deleteItems = { keys, done in deleted += keys; done(nil) }
        defer { ExactContentIndex.deleteItems = realDelete }
        func told() -> [[String]] { defer { indexed = []; deleted = [] }; return [indexed, deleted] }
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "Same", ""), book(decomposed, "Same", "")]))
        XCTAssertEqual(told(), [["book:%C3%A9", "book:e%CC%81"], []])
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(composed, "Same", "")]))
        XCTAssertEqual(told(), [[], ["book:e%CC%81"]])
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book(decomposed, "Same", "")]))
        XCTAssertEqual(told(), [["book:e%CC%81"], ["book:%C3%A9"]])
    }

    func testKindsAndIdsHaveDistinctSpotlightIdentities() {
        let pairs: [(String?, String)] = [("env:prod", "7"), ("env", "prod:7"), ("env%3Aprod", "7"), ("", "7"), (nil, "7"),
                                          ("book", "\u{e9}"), ("book", "e\u{301}"), ("book", "%C3%A9"), ("book", "\u{d55c}")]
        let entries = pairs.map { kind, id -> [String: JSONValue] in
            var entry = book(id, "Entry", "")
            if let kind { entry["kind"] = .string(kind) }
            return entry
        }
        XCTAssertEqual(Set(entries.map(ExactContentIndex.key)).count, entries.count)
        for entry in entries { XCTAssertNil(ExactContentIndex.add(entry)) }
        for entry in entries { XCTAssertNotNil(ExactContentIndex.location(ofItem: ExactContentIndex.key(entry))) }
        XCTAssertEqual(entries.map(ExactContentIndex.key), ["env%3Aprod:7", "env:prod:7", "env%253Aprod:7", ":7", "%:7",
                                                            "book:%C3%A9", "book:e%CC%81", "book:%25C3%25A9", "book:%ED%95%9C"])
    }

    func testAKeyFormatResetRebuildsTheLatestMirrorAndSurvivesAFailedReset() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let old: [String: Any] = ["entries": [
            ["kind": "env:prod", "id": "7", "title": "Hidden", "url": "/hidden"],
            ["kind": "env", "id": "prod:7", "title": "Visible", "url": "/visible"],
            ["kind": "author", "id": "\u{e9}", "title": "Composed", "url": "/composed"]
        ], "pending": ["env:prod:7", "author:\u{e9}", "author:gone"], "hidden": ["env:prod"], "identifierFormat": 2]
        try JSONSerialization.data(withJSONObject: old).write(to: ExactContentIndex.file)
        let realDeleteAll = ExactContentIndex.deleteAllItems, realDelete = ExactContentIndex.deleteItems
        var resets: [(Error?) -> Void] = [], indexed: [String] = [], deleted: [String] = []
        ExactContentIndex.hiddenKinds = ["env:prod"]
        ExactContentIndex.deleteAllItems = { resets.append($0) }
        ExactContentIndex.deleteItems = { keys, done in deleted += keys; done(nil) }
        ExactContentIndex.indexItems = { items, done in indexed += items.map(\.uniqueIdentifier); done(nil) }
        defer {
            ExactContentIndex.deleteAllItems = realDeleteAll
            ExactContentIndex.deleteItems = realDelete
            ExactContentIndex.hiddenKinds = []
        }
        ExactContentIndex.finishPending()
        XCTAssertEqual(resets.count, 1)
        XCTAssertTrue(indexed.isEmpty)
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("late", "During reset", "")]))
        XCTAssertTrue(indexed.isEmpty, "writes wait for the old index to be cleared")
        resets[0](NSError(domain: "spotlight", code: 1))
        waitForMainQueue()
        ExactContentIndex.file = ExactContentIndex.file
        ExactContentIndex.finishPending()
        XCTAssertEqual(resets.count, 2, "the reset remains owed on disk")
        ExactContentIndex.file = ExactContentIndex.file
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: ExactContentIndex.file.path)
        _ = query("book")
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: ExactContentIndex.file.path)
        resets[1](nil)
        waitForMainQueue()
        XCTAssertEqual(resets.count, 2, "recovery inside reset completion must not start another reset")
        waitForMainQueue()
        XCTAssertEqual(Set(indexed), ["env:prod:7", "book:late", "author:%C3%A9"], "each entry is told by its new key")
        XCTAssertEqual(Set(deleted), ["env%3Aprod:7"], "clearing the index answers what the old keys owed")
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
        XCTAssertEqual(ExactContentIndex.location(ofItem: "author:%C3%A9"), "/composed")
        XCTAssertEqual(ExactContentIndex.location(ofItem: "env:prod:7"), "/visible")
        XCTAssertEqual(ExactContentIndex.location(ofItem: "env%3Aprod:7"), "/hidden")
    }

    func testAnOldAcknowledgementCannotSettleCleanupStartedDuringReadRecovery() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        let old = try XCTUnwrap(ExactContentIndex.stamp("shelf:reading"))
        let realDelete = ExactContentIndex.deleteItems
        ExactContentIndex.deleteItems = { _, _ in }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer {
            ExactContentIndex.deleteItems = realDelete
            ExactContentIndex.hiddenKinds = []
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: ExactContentIndex.file.path)
        }
        ExactContentIndex.file = ExactContentIndex.file
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: ExactContentIndex.file.path)
        _ = query("shelf")
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: ExactContentIndex.file.path)
        ExactContentIndex.acknowledge(["shelf:reading"], stamp: old)
        XCTAssertNotEqual(ExactContentIndex.stamp("shelf:reading"), old)
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["shelf:reading"])
    }

    func testAnUndecodableMirrorIsNotReplacedByAnAppWrite() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let broken = Data("not a mirror".utf8)
        try broken.write(to: ExactContentIndex.file)
        XCTAssertEqual(ExactContentIndex.set(kind: "book", []), "InvalidStateError")
        XCTAssertEqual(try Data(contentsOf: ExactContentIndex.file), broken)
    }

    func testAKindKeptOutOfSearchIsAnsweredAndEachChangeIsDeletedFromSpotlight() {
        var deleted: [[String]] = []
        let real = ExactContentIndex.deleteItems
        ExactContentIndex.deleteItems = { keys, done in deleted.append(keys); done(nil) }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer { ExactContentIndex.deleteItems = real; ExactContentIndex.hiddenKinds = [] }
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        XCTAssertEqual(query("shelf"), ["reading"], "widget rows and tool parameters still read it")
        XCTAssertEqual(deleted, [["shelf:reading"]], "Spotlight is told to drop it, whatever it held before")
        let drained = expectation(description: "main queue")
        DispatchQueue.main.async { drained.fulfill() }
        wait(for: [drained], timeout: 5)
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.pendingKeys, [], "settled once Spotlight answers")
    }

    func testAChangeAfterAFailedDeletionIsDeletedAgainAndStaysPendingUntilSpotlightAnswers() {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        var deleted: [[String]] = []
        let real = ExactContentIndex.deleteItems
        var fails = true
        ExactContentIndex.deleteItems = { keys, done in deleted.append(keys); done(fails ? NSError(domain: "spotlight", code: 1) : nil) }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer { ExactContentIndex.deleteItems = real; ExactContentIndex.hiddenKinds = [] }
        func drain() {
            let drained = expectation(description: "main queue")
            DispatchQueue.main.async { drained.fulfill() }
            wait(for: [drained], timeout: 5)
            ExactContentIndex.file = ExactContentIndex.file
        }
        ExactContentIndex.applyHiddenKinds()
        drain()
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["shelf:reading"], "the failed removal is still owed")
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading now", "")]))
        drain()
        XCTAssertEqual(deleted, [["shelf:reading"], ["shelf:reading"]], "the change asks Spotlight to delete it again")
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["shelf:reading"], "and is not settled while Spotlight refuses")
        fails = false
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        drain()
        XCTAssertEqual(ExactContentIndex.pendingKeys, [], "a deletion Spotlight confirms settles it")
    }

    func testANewlyKeptKindLosesItsOwnEntriesAndNoKindWhoseNameItStarts() {
        XCTAssertNil(ExactContentIndex.set(kind: "place", [book("1", "Lisbon", "")]))
        XCTAssertNil(ExactContentIndex.set(kind: "place.city", [book("2", "Porto", "")]))
        var deleted: [[String]] = []
        let real = ExactContentIndex.deleteItems
        ExactContentIndex.deleteItems = { keys, done in deleted.append(keys); done(nil) }
        ExactContentIndex.hiddenKinds = ["place"]
        defer { ExactContentIndex.deleteItems = real; ExactContentIndex.hiddenKinds = [] }
        ExactContentIndex.applyHiddenKinds()
        XCTAssertEqual(deleted, [["place:1"]], "Spotlight deletes a domain with every domain under it, so the entries are named")
        let drained = expectation(description: "main queue")
        DispatchQueue.main.async { drained.fulfill() }
        wait(for: [drained], timeout: 5)
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, ["place"])
        ExactContentIndex.hiddenKinds = ["place", "empty"]
        ExactContentIndex.applyHiddenKinds()
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(deleted.count, 1, "a kind with no entry asks Spotlight nothing")
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, ["empty", "place"])
    }

    func testAKindBackInSearchIsToldAgainAndANewlyKeptKindIsDeletedOnce() throws {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer { ExactContentIndex.hiddenKinds = [] }
        ExactContentIndex.applyHiddenKinds()
        let applied = expectation(description: "Spotlight deleted the shelf entries")
        func poll() {
            ExactContentIndex.file = ExactContentIndex.file
            if ExactContentIndex.appliedHiddenKinds == ["shelf"] { return applied.fulfill() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05, execute: poll)
        }
        poll()
        wait(for: [applied], timeout: 20)
        let stamp = ExactContentIndex.stamp("shelf:reading")
        ExactContentIndex.applyHiddenKinds()
        XCTAssertEqual(ExactContentIndex.stamp("shelf:reading"), stamp, "an applied set is not applied again")
        ExactContentIndex.hiddenKinds = []
        ExactContentIndex.applyHiddenKinds()
        XCTAssertNotEqual(ExactContentIndex.stamp("shelf:reading"), stamp, "a kind back in search is told again")
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, [])
    }

    func testAKindSearchedAgainIsToldAgainThoughTheAppExitedBeforeSpotlightAnsweredItsRemoval() {
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading", "")]))
        var deleted: [[String]] = []
        let real = ExactContentIndex.deleteItems
        var unanswered: [(Error?) -> Void] = []
        ExactContentIndex.deleteItems = { keys, done in deleted.append(keys); unanswered.append(done) }
        ExactContentIndex.hiddenKinds = ["shelf"]
        defer { ExactContentIndex.deleteItems = real; ExactContentIndex.hiddenKinds = [] }
        ExactContentIndex.applyHiddenKinds()
        XCTAssertEqual(deleted, [["shelf:reading"]])
        XCTAssertNil(ExactContentIndex.set(kind: "shelf", [book("reading", "Reading now", "")]))
        let drained = expectation(description: "main queue")
        DispatchQueue.main.async { drained.fulfill() }
        wait(for: [drained], timeout: 5)
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, ["shelf"], "the mirror names the kind before Spotlight answers")
        XCTAssertEqual(ExactContentIndex.pendingKeys, ["shelf:reading"], "a change to the entry does not settle a removal Spotlight has not answered")
        XCTAssertEqual(deleted, [["shelf:reading"], ["shelf:reading"]], "the change asks for the removal too")
        ExactContentIndex.finishPending()
        XCTAssertEqual(deleted, [["shelf:reading"], ["shelf:reading"], ["shelf:reading"]], "the next launch of the same build asks for the removal again")
        ExactContentIndex.hiddenKinds = []
        let stamp = ExactContentIndex.stamp("shelf:reading")
        ExactContentIndex.applyHiddenKinds()
        XCTAssertNotEqual(ExactContentIndex.stamp("shelf:reading"), stamp, "a build that searches the kind again gives its entries back")
        ExactContentIndex.file = ExactContentIndex.file
        XCTAssertEqual(ExactContentIndex.appliedHiddenKinds, [])
        unanswered.forEach { $0(nil) }
        let answered = expectation(description: "main queue")
        DispatchQueue.main.async { answered.fulfill() }
        wait(for: [answered], timeout: 5)
    }

    /// A change the mirror could not write is not told to Spotlight.
    func testAChangeTheMirrorCouldNotWriteIsNotTold() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let blocked = directory.appendingPathComponent("file")
        try Data().write(to: blocked)
        ExactContentIndex.file = blocked.appendingPathComponent("exact-content-index.json")
        XCTAssertEqual(ExactContentIndex.set(kind: "book", [book("2", "Dune", "Frank Herbert")]), "InvalidStateError")
        XCTAssertEqual(ExactContentIndex.pendingKeys, [])
        XCTAssertNil(ExactContentIndex.stamp("book:2"))
    }
    #endif

    func testRefusalsChangeNothing() {
        XCTAssertNil(ExactContentIndex.set(kind: "book", [book("1", "Piranesi", "Susanna Clarke")]))
        XCTAssertEqual(ExactContentIndex.set(kind: "book", [JSONValue.fields(["id": "x", "title": "Away", "url": "https://example.com"])]), "TypeError")
        let many = (0...ExactContentIndex.most).map { book("\($0)", "Book \($0)", "") }
        XCTAssertEqual(ExactContentIndex.set(kind: "book", many), "QuotaExceededError")
        let long = book("l", String(repeating: "a", count: ExactContentIndex.textBytes), "")
        XCTAssertEqual(ExactContentIndex.add(long), "QuotaExceededError")
        XCTAssertEqual(query("book"), ["1"])
    }

    #if os(macOS)
    /// The Dock menu: the app's list after the manifest's (none in a test bundle), each opening its location (D3, D17).
    func testTheDockMenuHasTheAppsList() {
        let kept = UserDefaults.standard.data(forKey: "exact.shortcuts")
        defer { UserDefaults.standard.set(kept, forKey: "exact.shortcuts") }
        ExactShortcuts.set([["name": "Continue Piranesi", "url": "/book/seed-2"], ["name": "Away", "url": "https://example.com"]])
        let menu = ExactShortcuts.dockMenu()
        XCTAssertEqual(menu?.items.map(\.title), ["Continue Piranesi"], "an entry that is not an app path is left out")
        XCTAssertEqual(menu?.items.first?.representedObject as? String, "/book/seed-2")
        ExactShortcuts.set([])
        XCTAssertNil(ExactShortcuts.dockMenu())
    }
    #endif

    func testACallWithNoSessionIsRefusedAtTheDoor() {
        let refused = expectation(description: "the door answers")
        let body = NSMutableDictionary(dictionary: ["tool": "logPages", "args": ["page": 1], "door": "apple", "digest": ""])
        body["reply"] = { (answer: [String: Any]) in
            XCTAssertEqual(answer["outcome"] as? String, "refused")
            XCTAssertEqual(answer["certainty"] as? String, "none")
            refused.fulfill()
        }
        NotificationCenter.default.post(name: Notification.Name("exact.tools.call"), object: body)
        XCTAssertEqual(body["taken"] as? Bool, true)
        wait(for: [refused], timeout: 5)
    }

    /// A task the system cancelled before its intent posted the call posts
    /// the cancellation first (`withTaskCancellationHandler`), from any
    /// thread: the call never reaches a session and is refused `cancelled`.
    func testACallItsCallerCancelledFirstIsRefusedCancelled() {
        let refused = expectation(description: "the door answers")
        let body = NSMutableDictionary(dictionary: ["tool": "logPages", "args": ["page": 1], "door": "apple", "digest": ""])
        body["reply"] = { (answer: [String: Any]) in
            XCTAssertEqual(answer["outcome"] as? String, "refused")
            XCTAssertEqual(answer["certainty"] as? String, "none")
            XCTAssertEqual(answer["reason"] as? String, "cancelled")
            refused.fulfill()
        }
        let posted = expectation(description: "the cancellation is posted")
        DispatchQueue.global().async {
            NotificationCenter.default.post(name: Notification.Name("exact.tools.cancel"), object: body)
            posted.fulfill()
        }
        wait(for: [posted], timeout: 5)
        NotificationCenter.default.post(name: Notification.Name("exact.tools.call"), object: body)
        wait(for: [refused], timeout: 5)
    }

    /// Call B waits in the runner behind call A when its task is cancelled,
    /// and A ends before B's next poll. The cancellation reaches the runner
    /// as the notification is handled, so B is dropped, not dispatched as A
    /// ends. The runner here is a stand-in that keeps B waiting until A ends
    /// and then dispatches it unless it was told to cancel it first.
    func testACallCancelledWhileItWaitsInTheRunnerIsDroppedBeforeTheCallAheadEnds() {
        var aRunning = true, bCancelled = false, bDispatched = false, ops: [String] = []
        let agent = { (text: String) -> String in
            let request = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
            let op = request["op"] as? String ?? ""
            ops.append(op)
            if op == "cancel" {
                if aRunning { bCancelled = true }
                return #"{"call":2,"state":"ended"}"#
            }
            if aRunning { return #"{"call":2,"state":"waiting"}"# }
            if bCancelled { return #"{"outcome":"refused","certainty":"none","reason":"cancelled","message":"Its caller cancelled it before it ran."}"# }
            bDispatched = true
            return #"{"outcome":"ok","certainty":"applied","reason":""}"#
        }
        let cancellation = ExactTools.Cancellation()
        let body = NSMutableDictionary(dictionary: ["cancellation": cancellation])
        let answered = expectation(description: "B is answered")
        ExactTools.follow(2, agent: agent, cancellation: cancellation) { answer in
            XCTAssertEqual(answer["reason"] as? String, "cancelled")
            answered.fulfill()
        }
        XCTAssertEqual(ops, ["called"])
        let handled = expectation(description: "the cancellation is handled on the main thread")
        DispatchQueue.global().async {
            NotificationCenter.default.post(name: Notification.Name("exact.tools.cancel"), object: body)
            DispatchQueue.main.async { handled.fulfill() }
        }
        wait(for: [handled], timeout: 5)
        XCTAssertEqual(ops.last, "cancel", "told as the notification is handled, not at the next poll")
        aRunning = false
        wait(for: [answered], timeout: 5)
        XCTAssertFalse(bDispatched)
    }
}
#endif
