#if os(macOS) || os(iOS)
import CryptoKit
import Darwin
import Foundation
import XCTest
@testable import ExactKit

// The dev client across its server's restarts (LLP 1023 D3, LLP 1122 D4),
// against a loopback stand-in for host/web/dev.mjs: a dropped stream, or a
// server restarted on the same port, is subscribed and registered again
// under the build's id, and the pin the channel holds for it comes back on
// the new stream; a native rebuild or a generation for another native program
// takes no generation, but the host keeps its stream and registration and
// takes the next generation for its own program.
final class PlanURLReconnectTests: XCTestCase {
    private static let program = String(repeating: "a", count: 64), other = String(repeating: "b", count: 64)

    #if os(macOS)
    func testAHostSubscribesAndRegistersAgainAcrossADroppedStreamAndARestart() throws {
        try XCTSkipUnless(BuildChannel.enabled, "a production bake has no build channel")
        let server = try DevServerStub()
        defer { server.stop() }
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        let host = Host.open(server.page)
        defer { host.close() }
        settle { host.applied.count == 1 && server.registers(in: server.epoch).count == 1 }
        let first = try XCTUnwrap(server.registers(in: server.epoch).first)
        XCTAssertEqual(first.body["id"] as? String, host.id)
        // Its `plan` may be null: the stream opens before the payloads are
        // fetched, so the first register can go before the first apply.
        XCTAssertEqual(host.applied, [server.identity(seq: 1)])
        // A pin from the design tool reaches the build, which reports it.
        let revision = server.pin(host.id, ["scheme": "dark"])
        settle { replayed(host, server, on: first.nonce, revision: revision) }
        XCTAssertEqual(host.pins(on: first.nonce).last?["pin"] as? [String: String], ["scheme": "dark"])

        // The stream dropped with the server up: a new stream, a register on
        // its nonce under the same id, and the pin the server holds for that
        // id replayed there (it is the server that re-asserts the pin; the
        // host only registers as itself again).
        server.dropStreams()
        settle { server.registers(in: server.epoch).count == 2 && replayed(host, server, on: server.registers(in: server.epoch)[1].nonce, revision: revision) }
        let second = try XCTUnwrap(server.registers(in: server.epoch).dropFirst().first)
        XCTAssertNotEqual(second.nonce, first.nonce)
        XCTAssertEqual(second.body["id"] as? String, host.id)
        XCTAssertEqual(server.opened(in: server.epoch), 2)
        XCTAssertEqual(host.pins(on: second.nonce).last?["pin"] as? [String: String], ["scheme": "dark"])

        // The server stopped, down until the host's retry has been refused
        // (the port reset each connection meanwhile), and started again on
        // the same port (a new process: a new epoch, its sequence from 1)
        // with the same plan: subscribed and registered again, the pin
        // replayed, and the generation it already runs not fetched again.
        let before = server.epoch
        server.stop()
        try server.startRefusing()
        settle { server.refused > 0 }
        server.stop()
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        XCTAssertNotEqual(server.epoch, before)
        settle { server.registers(in: server.epoch).count == 1 && replayed(host, server, on: server.registers(in: server.epoch)[0].nonce, revision: revision) }
        let third = try XCTUnwrap(server.registers(in: server.epoch).first)
        XCTAssertEqual(third.body["id"] as? String, host.id)
        XCTAssertEqual(third.body["plan"] as? String, server.identity(seq: 1))
        XCTAssertEqual(server.opened(in: server.epoch), 1)
        XCTAssertEqual(host.pins(on: third.nonce).last?["pin"] as? [String: String], ["scheme": "dark"])
        // The status that acknowledges the replayed pin follows the register.
        let kinds = server.reports.filter { $0.nonce == third.nonce }.map(\.kind)
        XCTAssertEqual(kinds.first, "register")
        XCTAssertEqual(host.applied.count, 1)
        XCTAssertFalse(server.requests(in: server.epoch).contains { $0.hasSuffix("/app.plan") })
        XCTAssertNil(host.connection?.terminal)
    }

    func testAWebRebuildKeepsTheNativeProgramAcrossGenerationsAndReconnects() throws {
        let server = try DevServerStub()
        defer { server.stop() }
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        let host = Host.open(server.page)
        defer { host.close() }
        settle { host.applied.count == 1 && server.opened(in: server.epoch) == 1 }

        server.push(["rebuilt": 1, "nativePrograms": [DevServerStub.cohort: Self.program]])
        let next = server.publish(program: Self.program, plan: Data("plan two".utf8), webProgram: Self.other)
        settle { host.applied.count == 2 || host.connection?.terminal != nil }
        XCTAssertEqual(host.applied, [server.identity(seq: 1), server.identity(seq: next)])
        XCTAssertNil(host.connection?.terminal)

        server.stop()
        try server.start(program: Self.program, plan: Data("plan two".utf8), webProgram: Self.other)
        settle { server.opened(in: server.epoch) == 1 }
        XCTAssertEqual(host.applied.count, 2, "reconnecting to the running generation keeps its state")
        XCTAssertNil(host.connection?.terminal)
        _ = server.publish(program: Self.program, plan: Data("plan three".utf8), webProgram: Self.other)
        settle { host.applied.count == 3 || host.connection?.terminal != nil }
        XCTAssertEqual(host.applied.count, 3)
        XCTAssertNil(host.connection?.terminal)
        host.connect(server.page)
        settle { server.opened(in: server.epoch) == 2 }
        XCTAssertEqual(host.applied.count, 3)
        XCTAssertNil(host.connection?.terminal)
    }

    /// A host whose first revision names no program for its cohort cannot
    /// tell its own program returning from a rebuilt host's, so it pins none
    /// that follows, from the same server or a restarted one, until Reload.
    func testAHostThatFirstSeesNoNativeProgramPinsNoneUntilReload() throws {
        for reconnect in [false, true] {
            let server = try DevServerStub()
            defer { server.stop() }
            try server.start(program: "", plan: Data("plan one".utf8), webProgram: Self.program)
            let host = Host.open(server.page)
            defer { host.close() }
            settle { host.connection?.terminal != nil && server.opened(in: server.epoch) == 1 }
            XCTAssertTrue(host.applied.isEmpty)
            if reconnect {
                server.stop()
                try server.start(program: Self.program, plan: Data("plan two".utf8))
                // The envelope is judged before the stream opens.
                settle { server.opened(in: server.epoch) == 1 }
            } else {
                _ = server.publish(program: Self.program, plan: Data("plan two".utf8))
                // Frames are handled in order: the announcement before the error.
                server.push(["error": "app.contract:1:1 expected a view"])
                settle { host.connection?.refused != nil }
            }
            XCTAssertNil(host.program, "a program first named while waiting is not pinned")
            XCTAssertNotNil(host.connection?.terminal)
            XCTAssertFalse(server.requests(in: server.epoch).contains { $0.hasSuffix("/app.plan") })

            host.connection?.reload()
            settle { host.applied.count == 1 }
            XCTAssertEqual(host.program, Self.program)
            XCTAssertNil(host.connection?.terminal)
            _ = server.publish(program: Self.other, plan: Data("foreign plan".utf8))
            settle { host.connection?.terminal != nil }
            XCTAssertEqual(host.applied.count, 1, "Reload pins the program it takes")
        }
    }

    func testAnotherProgramTakesNoGenerationAndTheHostStaysSubscribedAndRegistered() throws {
        try XCTSkipUnless(BuildChannel.enabled, "a production bake has no build channel")
        let server = try DevServerStub()
        defer { server.stop() }
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        let host = Host.open(server.page)
        defer { host.close() }
        settle { host.applied.count == 1 && server.registers(in: server.epoch).count == 1 }
        let first = try XCTUnwrap(server.registers(in: server.epoch).first)

        // The server rebuilt the native code, then announces a generation for
        // the new program: neither is taken. The pin sent after them, in the
        // stream's order, still reaches the build and its status is taken on
        // the same nonce: the stream stayed open and the host registered.
        server.push(["rebuilt": 1])
        settle { host.connection?.terminal != nil }
        let foreign = server.publish(program: Self.other, plan: Data("plan two".utf8), webProgram: Self.program)
        let revision = server.pin(host.id, ["contrast": "more"])
        settle { host.pins(on: first.nonce).contains { $0["revision"] as? Int == revision } && server.statuses(on: first.nonce).last == revision }
        XCTAssertFalse(server.requests(in: server.epoch).contains { $0.contains("/\(server.epoch)/\(foreign)/") }, "a generation for another program is not fetched")
        XCTAssertEqual(host.applied.count, 1)
        XCTAssertNotNil(host.connection?.terminal)
        XCTAssertEqual(server.opened(in: server.epoch), 1)

        // Restarted on the other program (the gate's case): its envelope is
        // read and refused, nothing fetched, but the host subscribes and
        // registers again, and its pin is replayed.
        server.stop()
        try server.start(program: Self.other, plan: Data("plan two".utf8), webProgram: Self.program)
        settle { server.registers(in: server.epoch).count == 1 && replayed(host, server, on: server.registers(in: server.epoch)[0].nonce, revision: revision) }
        let again = try XCTUnwrap(server.registers(in: server.epoch).first)
        XCTAssertEqual(again.body["id"] as? String, host.id)
        XCTAssertEqual(host.pins(on: again.nonce).last?["pin"] as? [String: String], ["contrast": "more"])
        XCTAssertTrue(server.requests(in: server.epoch).contains { $0.hasSuffix("/1/exact.json") })
        XCTAssertFalse(server.requests(in: server.epoch).contains { $0.hasSuffix("/app.plan") })
        XCTAssertEqual(host.applied.count, 1)
        XCTAssertNotNil(host.connection?.terminal)

        host.connect(server.page)
        settle { server.registers(in: server.epoch).count == 2 }
        XCTAssertEqual(host.applied.count, 1)
        XCTAssertNotNil(host.connection?.terminal)

        // Back on the host's program: its next generation is taken, on the
        // stream it kept, and the rebuild status clears.
        let own = server.publish(program: Self.program, plan: Data("plan three".utf8))
        settle { host.applied.count == 2 }
        XCTAssertEqual(host.applied.last, server.identity(seq: own))
        XCTAssertNil(host.connection?.terminal)
        XCTAssertEqual(server.opened(in: server.epoch), 2)
    }

    #endif

    /// A loop whose producers are starting answers its dev status, not a
    /// plan (dtool2's pass 3 #8, theme2's condition c): the host says it once
    /// however often it asks, keeps asking, and takes the generation once
    /// there is one, the status gone; a start that failed is said once too,
    /// as the failure it is.
    func testAStartingLoopIsSaidOnceAndThePlanThatFollowsIsTaken() throws {
        let server = try DevServerStub()
        defer { server.stop() }
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        server.status = ("503 Service Unavailable", #"{"exact":1,"status":"preparing","message":"building the module producer"}"#)
        var said: [String] = [], shown: [DevNotice?] = []
        let host = Host.open(server.page) { connection in
            connection.log = { said.append($0) }
            connection.onDevNotice = { shown.append($0) }
        }
        defer { host.close() }
        settle { server.requests(in: server.epoch).filter { $0 == "GET /" }.count >= 3 }
        XCTAssertEqual(said.filter { $0.contains("building the module producer") }, ["dev loop: building the module producer"])
        XCTAssertFalse(said.contains { $0.contains("cannot reach") }, "\(said)")
        XCTAssertEqual(host.connection?.devStatus, .preparing("building the module producer"))
        XCTAssertEqual(host.applied, [])
        server.status = nil
        settle { host.applied.count == 1 }
        XCTAssertNil(host.connection?.devStatus)
        XCTAssertEqual(shown, [.loop(.preparing("building the module producer")), nil])

        // A start that failed: its error, said once, and asked again later.
        server.status = ("500 Internal Server Error", #"{"exact":1,"status":"failed","message":"the resident loop exited 1: error: could not compile"}"#)
        host.connection?.reload()
        settle { host.connection?.devStatus == .failed("the resident loop exited 1: error: could not compile") }
        settle { server.requests(in: server.epoch).filter { $0 == "GET /" }.count >= 6 }
        XCTAssertEqual(said.filter { $0.contains("failed to start") }.count, 1, "\(said)")
    }

    /// A save that did not build, and a host whose native code the server no
    /// longer runs, are told to the window (LLP 1159.001): the error's first
    /// line until a generation is taken, and the stale host over a later error.
    func testARefusedSaveAndAStaleHostAreToldUntilAGenerationIsTaken() throws {
        let server = try DevServerStub()
        defer { server.stop() }
        try server.start(program: Self.program, plan: Data("plan one".utf8))
        var shown: [DevNotice?] = []
        let host = Host.open(server.page) { $0.onDevNotice = { shown.append($0) } }
        defer { host.close() }
        // Its stream is open before a frame is pushed down it.
        settle { host.applied.count == 1 && server.opened(in: server.epoch) == 1 }
        XCTAssertEqual(shown, [])

        // The compiler names the file by its whole path; the pill has two lines.
        server.push(["error": "/Users/someone/apps/todo/app.contract:41:7 unknown attribute `colour`\n 41 |   box colour=1"])
        settle { host.connection?.refused != nil }
        XCTAssertEqual(shown, [.refused("app.contract:41:7 unknown attribute `colour`")])
        XCTAssertEqual(host.applied.count, 1, "the last good plan stays")

        _ = server.publish(program: Self.program, plan: Data("plan two".utf8))
        settle { host.applied.count == 2 }
        XCTAssertNil(host.connection?.refused)
        XCTAssertEqual(shown, [.refused("app.contract:41:7 unknown attribute `colour`"), nil])

        // Repaired back to the plan that runs: the same generation again clears it.
        server.push(["error": "app.contract:2:1 expected a view"])
        settle { host.connection?.refused != nil }
        _ = server.publish(program: Self.program, plan: Data("plan two".utf8))
        settle { host.connection?.refused == nil }
        XCTAssertEqual(host.applied.count, 2, "nothing is applied twice")

        server.push(["rebuilt": 1])
        settle { host.connection?.terminal != nil }
        server.push(["error": "app.contract:1:1 expected a component"])
        settle { host.connection?.refused != nil }
        XCTAssertEqual(host.connection?.notice, .stale)
        XCTAssertEqual(shown, [.refused("app.contract:41:7 unknown attribute `colour`"), nil, .refused("app.contract:2:1 expected a view"), nil, .stale])
        XCTAssertEqual(PlanURL.brief("error: could not compile `caltrain-data`"), "error: could not compile `caltrain-data`")
        XCTAssertEqual(PlanURL.brief(""), "the save did not build")
    }

    /// An app with hundreds of assets loads without downloading every file up
    /// front: the envelope stays a small pointer card, eager assets fetch once
    /// over the shared background URLSession with off-main SHA-256 checks,
    /// `assets/` (except `assets/exact-tables.json`) and `deck/` defer until
    /// read, and unchanged assets reuse across reloads (issues #91, #2328).
    func testAGenerationWhoseIndexNamesSixHundredAssetsIsTakenWhole() throws {
        let server = try DevServerStub()
        defer { server.stop() }
        let textures = (0..<600).map { ("assets/textures/die-\($0).png", Data("texture \($0)".utf8)) }
        let eager: [(String, Data)] = [
            ("assets/exact-tables.json", Data(#"{"speed":1}"#.utf8)),
            ("shaders/board.wgsl", Data("@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }".utf8)),
        ]
        let deck: [(String, Data)] = [("deck/rules.html", Data("<h1>Rules</h1>".utf8))]
        let assets = textures + eager + deck
        try server.start(program: Self.program, plan: Data("plan one".utf8), assets: assets)
        let host = Host.open(server.page)
        defer { host.close() }
        settle { host.applied.count == 1 }
        XCTAssertEqual(host.applied, [server.identity(seq: 1)])
        let asked1 = server.requests(in: server.epoch)
        XCTAssertTrue(asked1.contains { $0.hasSuffix("/1/assets.json") }, "\(asked1.prefix(8))")
        XCTAssertEqual(asked1.filter { $0.hasSuffix("/1/assets/exact-tables.json") }.count, 1)
        XCTAssertEqual(asked1.filter { $0.hasSuffix("/1/shaders/board.wgsl") }.count, 1)
        XCTAssertEqual(asked1.filter { $0.contains("/1/assets/textures/") }.count, 0)
        XCTAssertEqual(asked1.filter { $0.contains("/1/deck/") }.count, 0)
        XCTAssertLessThan(server.envelope(seq: 1).count, 1024)

        let pool = try XCTUnwrap(host.connection?.fetchPool)
        let firstSession = pool.session
        XCTAssertFalse(pool.delegateQueue === OperationQueue.main, "fetch delegates must run off main")
        #if DEBUG
        XCTAssertGreaterThan(pool.verifiedOffMain, 0)
        XCTAssertEqual(pool.verifiedOnMain, 0)
        #endif

        // Synchronous on-demand reads on main succeed without deadlocking and fetch only what is asked.
        XCTAssertTrue(Thread.isMainThread)
        let resolver1 = try XCTUnwrap(host.resolver)
        XCTAssertEqual(resolver1.bytes("assets/textures/die-7.png"), Data("texture 7".utf8))
        XCTAssertEqual(resolver1.bytes("assets/textures/die-7.png"), Data("texture 7".utf8))
        XCTAssertEqual(resolver1.bytes("deck/rules.html"), Data("<h1>Rules</h1>".utf8))
        let afterRead1 = server.requests(in: server.epoch)
        XCTAssertEqual(afterRead1.filter { $0.hasSuffix("/1/assets/textures/die-7.png") }.count, 1)
        XCTAssertEqual(afterRead1.filter { $0.hasSuffix("/1/deck/rules.html") }.count, 1)
        XCTAssertEqual(afterRead1.filter { $0.contains("/1/assets/textures/") }.count, 1)

        // Reload with only a new plan: shared URLSession stays, unchanged eager and loaded
        // deferred assets reuse without re-fetching, and unread deferred assets stay deferred.
        let seq2 = server.publish(program: Self.program, plan: Data("plan two".utf8), assets: assets)
        settle { host.applied.count == 2 }
        XCTAssertEqual(host.applied.last, server.identity(seq: seq2))
        XCTAssertTrue(host.connection?.fetchPool === pool)
        XCTAssertTrue(host.connection?.fetchPool?.session === firstSession)
        let asked2 = server.requests(in: server.epoch)
        XCTAssertEqual(asked2.filter { $0.contains("/\(seq2)/assets/textures/") }.count, 0)
        XCTAssertEqual(asked2.filter { $0.contains("/\(seq2)/deck/") }.count, 0)
        XCTAssertEqual(asked2.filter { $0.contains("/\(seq2)/assets/exact-tables.json") }.count, 0)
        XCTAssertEqual(asked2.filter { $0.contains("/\(seq2)/shaders/board.wgsl") }.count, 0)

        let resolver2 = try XCTUnwrap(host.resolver)
        XCTAssertEqual(resolver2.bytes("assets/exact-tables.json"), Data(#"{"speed":1}"#.utf8))
        XCTAssertEqual(resolver2.bytes("shaders/board.wgsl"), Data("@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }".utf8))
        XCTAssertEqual(resolver2.bytes("assets/textures/die-7.png"), Data("texture 7".utf8))
        XCTAssertEqual(resolver2.bytes("deck/rules.html"), Data("<h1>Rules</h1>".utf8))
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.contains("/\(seq2)/assets/") || $0.contains("/\(seq2)/deck/") || $0.contains("/\(seq2)/shaders/") }.count, 0)

        // An unread deferred asset fetches on demand from generation 2's URL.
        XCTAssertEqual(resolver2.bytes("assets/textures/die-42.png"), Data("texture 42".utf8))
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/\(seq2)/assets/textures/die-42.png") }.count, 1)
        #if DEBUG
        XCTAssertEqual(pool.verifiedOnMain, 0)
        #endif
    }

    /// Deferred assets enforce closed-roster isolation (changed/removed names
    /// never fall back), coalesce concurrent reads without blocking other
    /// assets, verify integrity/limits/origin on demand, and decouple temp-file
    /// lifetime from previous resolvers.
    func testDeferredAssetsEnforceClosedRosterIntegrityCoalescingAndTempLifetime() throws {
        let server = try DevServerStub()
        defer { server.stop() }
        let gen1Assets: [(String, Data)] = [
            ("assets/keep.png", Data("keep-v1".utf8)),
            ("assets/change.png", Data("change-v1".utf8)),
            ("assets/remove.png", Data("remove-v1".utf8)),
            ("assets/model.tex", Data(repeating: 0x5A, count: 4096)),
            ("assets/corrupt.png", Data("good-bytes".utf8)),
            ("assets/oversize.png", Data("small".utf8)),
            ("assets/redirect.png", Data("redir".utf8)),
            ("assets/slow.png", Data("slow-payload".utf8)),
            ("assets/fast.png", Data("fast-payload".utf8)),
        ]
        try server.start(program: Self.program, plan: Data("plan one".utf8), assets: gen1Assets)
        let host = Host.open(server.page)
        defer { host.close() }
        settle { host.applied.count == 1 }
        // Exercise generation 1 in a nested scope so it deallocates once generation 2 replaces it.
        weak var weakResolver1: AssetResolver?
        let url1: URL = try {
            let resolver1 = try XCTUnwrap(host.resolver)
            weakResolver1 = resolver1

            // Concurrent reads of one deferred asset coalesce to one HTTP request without stalling other assets.
            let entered = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0)
            server.slowAsset = ("assets/slow.png", entered, release)
            let group = DispatchGroup()
            let lock = NSLock()
            var slowResults: [Data?] = []
            for _ in 0..<3 {
                group.enter()
                DispatchQueue.global().async {
                    let data = resolver1.bytes("assets/slow.png")
                    lock.lock(); slowResults.append(data); lock.unlock()
                    group.leave()
                }
            }
            XCTAssertEqual(entered.wait(timeout: .now() + 5), .success, "slow request never reached server")
            let fastBox = DispatchSemaphore(value: 0)
            var fastData: Data?
            DispatchQueue.global().async {
                fastData = resolver1.bytes("assets/fast.png")
                fastBox.signal()
            }
            let fastWait = fastBox.wait(timeout: .now() + 2)
            release.signal()
            XCTAssertEqual(group.wait(timeout: .now() + 5), .success)
            server.slowAsset = nil
            XCTAssertEqual(fastWait, .success, "a blocked deferred fetch must not stall other assets")
            XCTAssertEqual(fastData, Data("fast-payload".utf8))
            XCTAssertEqual(slowResults, Array(repeating: Data("slow-payload".utf8), count: 3))
            XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/1/assets/slow.png") }.count, 1)

            // Materialize keep.png and spool model.tex on generation 1.
            let file = try XCTUnwrap(resolver1.url("assets/keep.png"))
            XCTAssertEqual(try Data(contentsOf: file), Data("keep-v1".utf8))
            let cacheBeforeTex = resolver1.encodedCacheBytes
            XCTAssertEqual(try resolver1.delivery("assets/model.tex"), Data(repeating: 0x5A, count: 4096))
            XCTAssertEqual(resolver1.encodedCacheBytes, cacheBeforeTex, "spooled .tex must not stay in encodedCacheBytes")

            // Corrupt bytes, oversized bodies, and cross-origin redirects are refused on demand.
            server.corruptAssets = ["assets/corrupt.png"]
            server.oversizeAssets = ["assets/oversize.png"]
            server.redirectAssets = ["assets/redirect.png": "http://example.invalid/outside"]
            for bad in ["assets/corrupt.png", "assets/oversize.png", "assets/redirect.png"] {
                XCTAssertNil(resolver1.bytes(bad), bad)
            }
            XCTAssertNotNil(resolver1.refusal)
            return file
        }()

        // Generation 2 keeps keep.png & model.tex, changes change.png, and removes remove.png.
        let gen2Assets: [(String, Data)] = [
            ("assets/keep.png", Data("keep-v1".utf8)),
            ("assets/change.png", Data("change-v2".utf8)),
            ("assets/model.tex", Data(repeating: 0x5A, count: 4096)),
        ]
        let seq2 = server.publish(program: Self.program, plan: Data("plan two".utf8), assets: gen2Assets)
        settle { host.applied.count == 2 }
        // Generation 1's resolver deallocated and removed its temp file; generation 2's reused assets survive.
        XCTAssertNil(weakResolver1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url1.path))
        let resolver2 = try XCTUnwrap(host.resolver)
        let url2 = try XCTUnwrap(resolver2.url("assets/keep.png"))
        XCTAssertNotEqual(url1, url2)
        XCTAssertEqual(try Data(contentsOf: url2), Data("keep-v1".utf8))
        XCTAssertEqual(try resolver2.delivery("assets/model.tex"), Data(repeating: 0x5A, count: 4096))
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/\(seq2)/assets/keep.png") }.count, 0)
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/\(seq2)/assets/model.tex") }.count, 0)

        // Changed asset fetches fresh bytes; removed asset returns nil without fallback or refusal.
        XCTAssertEqual(resolver2.bytes("assets/change.png"), Data("change-v2".utf8))
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/\(seq2)/assets/change.png") }.count, 1)
        XCTAssertNil(resolver2.bytes("assets/remove.png"))
        XCTAssertNil(resolver2.refusal)
        XCTAssertEqual(server.requests(in: server.epoch).filter { $0.hasSuffix("/\(seq2)/assets/remove.png") }.count, 0)
    }

    /// The pin `revision` replayed on stream `nonce`: a pin frame the host
    /// took on that stream itself, and the status it sent for it, after the
    /// one its hello sent (which names the revision it held already), taken
    /// there.
    private func replayed(_ host: Host, _ server: DevServerStub, on nonce: String, revision: Int) -> Bool {
        host.pins(on: nonce).contains { $0["revision"] as? Int == revision }
            && server.statuses(on: nonce).count >= 2 && server.statuses(on: nonce).last == revision
    }

    /// Runs the main run loop, where the connection's callbacks land, until
    /// `predicate` holds; the deadline only stops a test whose event can
    /// never come.
    private func settle(file: StaticString = #file, line: UInt = #line, _ predicate: () -> Bool) {
        let hang = Date(timeIntervalSinceNow: 20)
        while !predicate() && Date() < hang { RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.01)) }
        XCTAssertTrue(predicate(), file: file, line: line)
    }
}

/// The app's side of a connection, as Session's `connect` and
/// `ExactApp.channel` answer it: the first program asked about is pinned, a
/// generation applied is the one it runs, a hello registers under the
/// process's id with a status after, and a pin is taken and its revision
/// reported.
private final class Host {
    let id = "macos-reconnect-test"
    var connection: PlanURL?
    private(set) var program: String?
    private var running: String?
    private(set) var resolver: AssetResolver?
    private(set) var applied: [String] = []
    /// Each pin frame taken, with the nonce of the stream it came on.
    private var pins: [(nonce: String?, frame: [String: Any])] = []
    func pins(on nonce: String) -> [[String: Any]] { pins.filter { $0.nonce == nonce }.map(\.frame) }
    private var revision: Int?

    static func open(_ page: String, _ configure: (PlanURL) -> Void = { _ in }) -> Host {
        let host = Host()
        host.connect(page)
        host.connection.map(configure)
        return host
    }

    func connect(_ page: String) {
        close()
        let host = self
        connection = PlanURL.open(page, program: program, acceptProgram: { [weak host] program in
            guard let host else { return false }
            if let old = host.program { return old == program }
            host.program = program
            return true
        }, current: { [weak host] in host?.running }, plan: { [weak host] in host?.running }, assets: { [weak host] in host?.resolver }, channel: { [weak host] in host?.channel($0) }, apply: { [weak host] candidate, _, _, _ in
            host?.running = candidate.identity
            host?.resolver = candidate.assets
            host?.applied.append(candidate.identity)
            return .applied
        })
    }

    func close() { connection?.close() }

    private func channel(_ frame: [String: Any]) {
        if frame["hello"] as? Bool == true {
            connection?.report(["kind": "register", "id": id, "host": BuildChannel.host, "capabilities": ["pin"], "design": NSNull()])
        } else if frame["kind"] as? String == "pin" {
            pins.append((connection?.nonce, frame))
            revision = (frame["revision"] as? NSNumber)?.intValue
        } else {
            return
        }
        connection?.report(["kind": "status", "revision": revision ?? NSNull()])
    }
}

/// A loopback stand-in for the dev server (host/web/dev.mjs) as PlanURL
/// reads it: the page and its envelope link, each generation's envelope and
/// plan, the `/__dev` stream (a hello with a nonce, then announcements and
/// commands), and `/__dev/report`, which answers a register with the pin it
/// holds for the build's id, as scripts/forma-builds.mjs does. `stop` drops
/// every connection and the listener; `start` listens again on the same
/// port as a new process: a new epoch, its sequence from 1. Its pins outlive
/// a restart, as a channel kept by a process the restart does not take down.
final class DevServerStub: @unchecked Sendable {
    struct Report { let epoch: String; let status: Int; let body: [String: Any]
        var kind: String? { body["kind"] as? String }
        var nonce: String { body["nonce"] as? String ?? "" }
    }
    static var cohort: String {
        let compat = BakedCompatibility.json
        return "\(compat["target"] as! String)/\(compat["id"] as! String)"
    }
    private static func programs(_ program: String) -> [String: Any] {
        [cohort: program.isEmpty ? NSNull() : program,
         "other-target/\(BakedCompatibility.json["id"] as! String)": String(repeating: "f", count: 64),
         "unbuilt-target/\(BakedCompatibility.json["id"] as! String)": NSNull()]
    }
    private struct Generation { let webProgram: String; let program: String; let plan: Data; let sha: String; let identity: String; let assets: [String: Data]; let index: Data? }

    private let lock = NSLock()
    private var listener: Int32 = -1
    private var stopping = false
    private var accepting: DispatchSemaphore?
    /// Accepted sockets a worker still owns, and the workers: `stop` shuts
    /// the sockets and drains the workers before a restart can follow.
    private var clients = Set<Int32>()
    private let workers = DispatchGroup()
    private var refusing = false
    private var refusedCount = 0
    /// Connections reset while the server was down (`startRefusing`).
    var refused: Int { lock.lock(); defer { lock.unlock() }; return refusedCount }
    private(set) var port: UInt16 = 0
    private var currentEpoch = ""
    private var generations: [Generation] = []
    private var streams: [String: Int32] = [:]
    private var builds: [String: String] = [:]
    private var pins: [String: (revision: Int, pin: Any)] = [:]
    private var revisions = 0
    private var seen: [(epoch: String, line: String)] = []
    private var reported: [Report] = []
    private var subscribed: [String] = []

    var page: String { "http://127.0.0.1:\(port)/" }
    /// A dev status the page answers instead of itself (a loop whose producers start).
    var status: (line: String, body: String)? {
        get { lock.lock(); defer { lock.unlock() }; return statusAnswer }
        set { lock.lock(); statusAnswer = newValue; lock.unlock() }
    }
    private var statusAnswer: (line: String, body: String)?
    var corruptAssets: Set<String> {
        get { lock.lock(); defer { lock.unlock() }; return corruptAssetSet }
        set { lock.lock(); corruptAssetSet = newValue; lock.unlock() }
    }
    private var corruptAssetSet: Set<String> = []
    var oversizeAssets: Set<String> {
        get { lock.lock(); defer { lock.unlock() }; return oversizeAssetSet }
        set { lock.lock(); oversizeAssetSet = newValue; lock.unlock() }
    }
    private var oversizeAssetSet: Set<String> = []
    var redirectAssets: [String: String] {
        get { lock.lock(); defer { lock.unlock() }; return redirectAssetMap }
        set { lock.lock(); redirectAssetMap = newValue; lock.unlock() }
    }
    private var redirectAssetMap: [String: String] = [:]
    var slowAsset: (name: String, entered: DispatchSemaphore, release: DispatchSemaphore)? {
        get { lock.lock(); defer { lock.unlock() }; return slowAssetGate }
        set { lock.lock(); slowAssetGate = newValue; lock.unlock() }
    }
    private var slowAssetGate: (name: String, entered: DispatchSemaphore, release: DispatchSemaphore)?
    var epoch: String { lock.lock(); defer { lock.unlock() }; return currentEpoch }
    var reports: [Report] { lock.lock(); defer { lock.unlock() }; return reported }
    func registers(in epoch: String) -> [Report] { reports.filter { $0.epoch == epoch && $0.kind == "register" && $0.status == 200 } }
    /// The revisions the statuses taken on `nonce` name, in order (nil for
    /// none).
    func statuses(on nonce: String) -> [Int?] { reports.filter { $0.nonce == nonce && $0.kind == "status" && $0.status == 200 }.map { $0.body["revision"] as? Int } }
    func requests(in epoch: String) -> [String] { lock.lock(); defer { lock.unlock() }; return seen.filter { $0.epoch == epoch }.map(\.line) }
    func opened(in epoch: String) -> Int { lock.lock(); defer { lock.unlock() }; return subscribed.filter { $0 == epoch }.count }
    func identity(seq: Int) -> String { lock.lock(); defer { lock.unlock() }; return generations[seq - 1].identity }

    init() throws {}

    func start(program: String, plan: Data, assets: [(String, Data)] = [], webProgram: String? = nil) throws {
        try listen(refusing: false) {
            currentEpoch = UUID().uuidString.lowercased()
            generations = []
        }
        _ = add(program: program, plan: plan, assets: assets, webProgram: webProgram)
    }

    /// The port down, but watched: each connection is reset unanswered, as
    /// a refused one fails, and counted.
    func startRefusing() throws { try listen(refusing: true) {} }

    private func listen(refusing: Bool, _ reset: () -> Void) throws {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw NSError(domain: "socket", code: 1) }
        var reuse: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size); address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1"); address.sin_port = port.bigEndian
        let bound = withUnsafePointer(to: &address) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard bound == 0, Darwin.listen(fd, 16) == 0 else { close(fd); throw NSError(domain: "listen", code: Int(errno)) }
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &address) { p in p.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &length) } }
        // Polled, so `stop` ends the loop before the descriptor is closed and
        // its number can be another listener's.
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        lock.lock()
        port = UInt16(bigEndian: address.sin_port)
        listener = fd
        stopping = false
        self.refusing = refusing
        reset()
        lock.unlock()
        let done = DispatchSemaphore(value: 0)
        accepting = done
        DispatchQueue.global().async { [self] in
            while true {
                lock.lock(); let stop = stopping; lock.unlock()
                if stop { break }
                var ready = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                guard poll(&ready, 1, 20) > 0 else { continue }
                let client = accept(fd, nil, nil)
                guard client >= 0 else { continue }
                lock.lock()
                if self.refusing {
                    refusedCount += 1
                    lock.unlock()
                    var reset = linger(l_onoff: 1, l_linger: 0)
                    setsockopt(client, SOL_SOCKET, SO_LINGER, &reset, socklen_t(MemoryLayout<linger>.size))
                    close(client)
                    continue
                }
                clients.insert(client)
                lock.unlock()
                // Blocking, as the listener's O_NONBLOCK is inherited.
                _ = fcntl(client, F_SETFL, fcntl(client, F_GETFL) & ~O_NONBLOCK)
                workers.enter()
                DispatchQueue.global().async { self.serve(client); self.workers.leave() }
            }
            done.signal()
        }
    }

    func stop() {
        lock.lock(); stopping = true; lock.unlock()
        accepting?.wait()
        accepting = nil
        // A worker blocked reading wakes; one about to open a stream sees
        // `stopping` and closes instead.
        lock.lock()
        for fd in clients { shutdown(fd, SHUT_RDWR) }
        lock.unlock()
        workers.wait()
        lock.lock()
        if listener >= 0 { close(listener); listener = -1 }
        lock.unlock()
        dropStreams()
    }

    /// A worker is done with its socket: it leaves the set and is closed
    /// under the lock, so `stop` never shuts a reused descriptor.
    private func finish(_ client: Int32) {
        lock.lock(); defer { lock.unlock() }
        clients.remove(client)
        close(client)
    }

    /// Every open stream ends, as when the server's process goes.
    func dropStreams() {
        lock.lock(); defer { lock.unlock() }
        for fd in streams.values { shutdown(fd, SHUT_RDWR); close(fd) }
        streams.removeAll()
        builds.removeAll()
    }

    /// A frame on every open stream.
    func push(_ frame: [String: Any]) {
        lock.lock(); defer { lock.unlock() }
        for fd in streams.values { write(frame, to: fd) }
    }

    /// The design tool's `pin` for build `id`: held for it and sent to the
    /// stream it registered on. Its revision.
    @discardableResult
    func pin(_ id: String, _ pin: [String: Any]) -> Int {
        lock.lock(); defer { lock.unlock() }
        revisions += 1
        pins[id] = (revisions, pin)
        for (nonce, build) in builds where build == id { if let fd = streams[nonce] { write(["kind": "pin", "revision": revisions, "pin": pin], to: fd) } }
        return revisions
    }

    /// A new generation, announced on every stream. Its sequence.
    func publish(program: String, plan: Data, assets: [(String, Data)] = [], webProgram: String? = nil) -> Int {
        let seq = add(program: program, plan: plan, assets: assets, webProgram: webProgram)
        lock.lock()
        let frame = announcement(seq)
        lock.unlock()
        push(frame)
        return seq
    }

    private func add(program: String, plan: Data, assets: [(String, Data)] = [], webProgram: String? = nil) -> Int {
        func hex(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }
        let sha = hex(plan)
        // The envelope's identity, as PlanURL and the server compute it: the
        // canonical manifest of the plan and the assets, sorted by name.
        let sorted = assets.sorted { $0.0.utf8.lexicographicallyPrecedes($1.0.utf8) }
        let cards = sorted.map { "{\"bytes\":\($0.1.count),\"name\":\"\($0.0)\",\"sha256\":\"\(hex($0.1))\"}" }
        let canonical = "{\"assets\":[" + cards.joined(separator: ",") + "],\"plan\":{\"bytes\":\(plan.count),\"sha256\":\"\(sha)\"}}"
        let identity = hex(Data(canonical.utf8))
        // The index's cards resolve against its own URL, beside the envelope.
        let rows = sorted.map { "{\"bytes\":\($0.1.count),\"name\":\"\($0.0)\",\"sha256\":\"\(hex($0.1))\",\"url\":\"./\($0.0)\"}" }
        let index = assets.isEmpty ? nil : Data(("{\"assets\":[" + rows.joined(separator: ",") + "]}").utf8)
        lock.lock(); defer { lock.unlock() }
        generations.append(Generation(webProgram: webProgram ?? program, program: program, plan: plan, sha: sha, identity: identity, assets: Dictionary(uniqueKeysWithValues: assets), index: index))
        return generations.count
    }

    /// Generation `seq`'s envelope, as served.
    func envelope(seq: Int) -> Data {
        lock.lock(); defer { lock.unlock() }
        let g = generations[seq - 1], dev = announcement(seq)
        var envelope: [String: Any] = ["exact": 1,
                                       "plan": ["url": "app.plan", "sha256": g.sha, "bytes": g.plan.count],
                                       "dev": ["epoch": dev["epoch"]!, "program": g.webProgram, "nativePrograms": Self.programs(g.program), "seq": dev["seq"]!, "generation": g.identity, "events": "/__dev"]]
        if let index = g.index {
            let sha = SHA256.hash(data: index).map { String(format: "%02x", $0) }.joined()
            envelope["assets"] = ["url": "assets.json", "sha256": sha, "bytes": index.count, "count": g.assets.count]
        }
        return try! JSONSerialization.data(withJSONObject: envelope)
    }

    /// The latest or `seq`'s announcement, as hello and the stream carry it.
    private func announcement(_ seq: Int) -> [String: Any] {
        let g = generations[seq - 1]
        return ["epoch": currentEpoch, "program": g.webProgram, "nativePrograms": Self.programs(g.program), "seq": seq, "generation": g.identity, "digest": g.sha,
                "envelope": "/__dev/generation/\(currentEpoch)/\(seq)/exact.json"]
    }

    private func serve(_ client: Int32) {
        var timeout = timeval(tv_sec: 5, tv_usec: 0), noPipe: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noPipe, socklen_t(MemoryLayout<Int32>.size))
        guard let request = read(client) else { finish(client); return }
        let (method, path, body) = request
        lock.lock()
        seen.append((currentEpoch, "\(method) \(path)"))
        let latest = generations.count
        lock.unlock()
        let parts = path.split(separator: "/").map(String.init)
        switch (method, path) {
        case ("GET", "/") where status != nil:
            let answer = status!
            respond(client, answer.line, PlanURL.devStatusType, Data(answer.body.utf8))
        case ("GET", "/"):
            lock.lock(); let envelope = announcement(latest)["envelope"] as! String; lock.unlock()
            let html = "<!doctype html><html><head><link rel=\"alternate\" type=\"\(PlanURL.envelopeType)\" href=\"\(envelope)\"></head></html>"
            respond(client, "200 OK", "text/html", Data(html.utf8))
        case ("GET", "/__dev"):
            let nonce = (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nTransfer-Encoding: chunked\r\n\r\n"
            lock.lock(); defer { lock.unlock() }
            clients.remove(client)
            guard !stopping, send(Data(head.utf8), to: client) else { close(client); return }
            var hello = announcement(latest)
            hello["hello"] = true
            hello["nonce"] = nonce
            streams[nonce] = client
            subscribed.append(currentEpoch)
            write(hello, to: client)
            return
        case ("POST", "/__dev/report"):
            report(client, body)
        case ("GET", _) where parts.count >= 5 && parts[0] == "__dev" && parts[1] == "generation":
            lock.lock()
            let g = parts[2] == currentEpoch ? Int(parts[3]).flatMap { (1...generations.count).contains($0) ? generations[$0 - 1] : nil } : nil
            lock.unlock()
            guard let g else { respond(client, "404 Not Found", "text/plain", Data()); break }
            let name = parts[4...].joined(separator: "/")
            if name == "exact.json" {
                respond(client, "200 OK", PlanURL.envelopeType, envelope(seq: Int(parts[3])!))
            } else if name == "app.plan" {
                respond(client, "200 OK", "application/octet-stream", g.plan)
            } else if name == "assets.json", let index = g.index {
                respond(client, "200 OK", "application/json", index)
            } else if let asset = g.assets[name] {
                if let gate = slowAsset, gate.name == name {
                    gate.entered.signal()
                    gate.release.wait()
                }
                if let location = redirectAssets[name] {
                    let head = "HTTP/1.1 302 Found\r\nLocation: \(location)\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    _ = send(Data(head.utf8), to: client)
                } else if oversizeAssets.contains(name) {
                    // Omit Content-Length to exercise streaming byte-ceiling enforcement.
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
                    _ = send(Data(head.utf8) + asset + Data(repeating: 0xFF, count: 64), to: client)
                } else if corruptAssets.contains(name) {
                    var tampered = asset
                    if !tampered.isEmpty { tampered[0] ^= 0xFF }
                    respond(client, "200 OK", "application/octet-stream", tampered)
                } else {
                    respond(client, "200 OK", "application/octet-stream", asset)
                }
            } else {
                respond(client, "404 Not Found", "text/plain", Data())
            }
        default:
            // `/__dev/design` among them: no live table here.
            respond(client, "404 Not Found", "text/plain", Data())
        }
        finish(client)
    }

    /// As forma-builds.mjs: a nonce no open stream holds is 403, a report
    /// before a register 409; a register is answered on its stream with the
    /// pin held for its id (revision 0 and null when there is none).
    private func report(_ client: Int32, _ data: Data) {
        let body = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        lock.lock()
        let nonce = body["nonce"] as? String ?? ""
        let status: Int
        if streams[nonce] == nil {
            status = 403
        } else if body["kind"] as? String == "register", let id = body["id"] as? String {
            builds[nonce] = id
            let held = pins[id]
            write(["kind": "pin", "revision": held?.revision ?? 0, "pin": held?.pin ?? NSNull()], to: streams[nonce]!)
            status = 200
        } else {
            status = builds[nonce] == nil ? 409 : 200
        }
        reported.append(Report(epoch: currentEpoch, status: status, body: body))
        lock.unlock()
        respond(client, status == 200 ? "200 OK" : "\(status) Refused", "application/json", Data("{}".utf8))
    }

    /// One request: its method, path and body (to its Content-Length).
    private func read(_ client: Int32) -> (String, String, Data)? {
        var buffer = [UInt8](repeating: 0, count: 4096), request = Data()
        var end: Range<Data.Index>?
        while end == nil, request.count < 65536 {
            let count = recv(client, &buffer, buffer.count, 0)
            if count <= 0 { return nil }
            request.append(contentsOf: buffer.prefix(count))
            end = request.range(of: Data("\r\n\r\n".utf8))
        }
        guard let end else { return nil }
        let head = String(decoding: request[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
        let line = head[0].split(separator: " ").map(String.init)
        guard line.count >= 2 else { return nil }
        let length = head.dropFirst().compactMap { field -> Int? in
            let pair = field.split(separator: ":", maxSplits: 1)
            return pair.count == 2 && pair[0].lowercased() == "content-length" ? Int(pair[1].trimmingCharacters(in: .whitespaces)) : nil
        }.first ?? 0
        var body = Data(request[end.upperBound...])
        while body.count < length {
            let count = recv(client, &buffer, buffer.count, 0)
            if count <= 0 { return nil }
            body.append(contentsOf: buffer.prefix(count))
        }
        return (line[0], line[1].components(separatedBy: "?")[0], body)
    }

    private func respond(_ client: Int32, _ status: String, _ type: String, _ body: Data) {
        let head = "HTTP/1.1 \(status)\r\nContent-Type: \(type)\r\nContent-Length: \(body.count)\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
        _ = send(Data(head.utf8) + body, to: client)
    }

    /// One SSE frame as one chunk. The caller holds the lock.
    private func write(_ frame: [String: Any], to fd: Int32) {
        let event = Data("data: ".utf8) + (try! JSONSerialization.data(withJSONObject: frame)) + Data("\n\n".utf8)
        _ = send(Data(String(event.count, radix: 16).utf8) + Data("\r\n".utf8) + event + Data("\r\n".utf8), to: fd)
    }

    private func send(_ data: Data, to fd: Int32) -> Bool {
        data.withUnsafeBytes { bytes in
            var offset = 0
            while offset < bytes.count {
                let sent = Darwin.send(fd, bytes.baseAddress!.advanced(by: offset), bytes.count - offset, 0)
                if sent <= 0 { return false }
                offset += sent
            }
            return true
        }
    }
}
#endif
