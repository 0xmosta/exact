import XCTest
@testable import ExactKit
@testable import ExactNativeViews
#if os(macOS)
import AppKit
#endif

/// LLP 1097 D10: a quit is held while the module's storage lands, and let
/// go when it has or when the bound passes.
final class QuitHoldTests: XCTestCase {
    final class Probe {
        var pending = true, ended = 0
        func hold(bound: TimeInterval? = nil) -> QuitHold {
            QuitHold(every: 0.01, bound: bound, pending: { self.pending }, end: { self.ended += 1 })
        }
    }

    func testNothingLandingTakesNoHold() {
        let probe = Probe(), hold = probe.hold()
        probe.pending = false
        XCTAssertFalse(hold.hold())
        XCTAssertFalse(hold.holding)
        XCTAssertEqual(probe.ended, 0)
    }

    func testTheHoldEndsWhenTheStorageLands() {
        let probe = Probe(), hold = probe.hold()
        XCTAssertTrue(hold.hold())
        XCTAssertFalse(hold.hold(), "one hold at a time")
        hold.check()
        XCTAssertEqual(probe.ended, 0, "still landing")
        probe.pending = false
        let ended = expectation(description: "ended by the timer")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { if probe.ended == 1 { ended.fulfill() } }
        wait(for: [ended], timeout: 2)
        XCTAssertFalse(hold.holding)
    }

    func testTheBoundEndsAHoldThatNeverLands() {
        let probe = Probe(), hold = probe.hold(bound: 0.05)
        XCTAssertTrue(hold.hold())
        let ended = expectation(description: "ended at the bound")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { if probe.ended == 1 { ended.fulfill() } }
        wait(for: [ended], timeout: 2)
        XCTAssertFalse(hold.holding)
    }

    func testTheHoldEndsOnce() {
        let probe = Probe(), hold = probe.hold()
        XCTAssertTrue(hold.hold())
        hold.release()
        hold.release()
        probe.pending = false
        hold.check()
        XCTAssertEqual(probe.ended, 1)
        XCTAssertFalse(hold.holding)
    }

    func testCancelStopsHoldingWithoutEndingAndInjectedClockEnforcesExactBounds() {
        var now = Date(timeIntervalSinceReferenceDate: 100)
        var ended = 0
        let macQuit = QuitHold(every: 10, bound: 5, now: { now }, pending: { true }, end: { ended += 1 })
        XCTAssertTrue(macQuit.hold())
        now = Date(timeIntervalSinceReferenceDate: 104.99)
        macQuit.check()
        XCTAssertTrue(macQuit.holding)
        XCTAssertEqual(ended, 0)
        now = Date(timeIntervalSinceReferenceDate: 105.0)
        macQuit.check()
        XCTAssertFalse(macQuit.holding)
        XCTAssertEqual(ended, 1)

        var agentEnded = 0
        let agentExit = QuitHold(every: 10, bound: 1.5, now: { now }, pending: { true }, end: { agentEnded += 1 })
        XCTAssertTrue(agentExit.hold())
        now = Date(timeIntervalSinceReferenceDate: 106.49)
        agentExit.check()
        XCTAssertTrue(agentExit.holding)
        XCTAssertEqual(agentEnded, 0)
        now = Date(timeIntervalSinceReferenceDate: 106.5)
        agentExit.check()
        XCTAssertFalse(agentExit.holding)
        XCTAssertEqual(agentEnded, 1)

        var cancelledEnded = 0
        let closeHold = QuitHold(every: 10, bound: 5, now: { now }, pending: { true }, end: { cancelledEnded += 1 })
        XCTAssertTrue(closeHold.hold())
        closeHold.cancel()
        XCTAssertFalse(closeHold.holding)
        XCTAssertEqual(cancelledEnded, 0, "cancelling transfers ownership without invoking end")
    }
}

/// LLP 1069.010 Q4: a native module's quit work joins the quit's one hold.
/// The module is a table in memory whose `will_quit` keeps `done` for the
/// test to call.
final class ModuleQuitHoldTests: XCTestCase {
    typealias Done = @convention(c) (UnsafeMutableRawPointer?) -> Void
    nonisolated(unsafe) static var asked = 0
    nonisolated(unsafe) static var done: (() -> Void)?

    static func installTable(size: UInt32, roster: String = "{}") {
        var t = [UInt8](repeating: 0, count: 216)
        func put<T>(_ value: T, _ offset: Int) { withUnsafeBytes(of: value) { for (i, b) in $0.enumerated() { t[offset + i] = b } } }
        let none: @convention(c) (UnsafeMutableRawPointer?) -> Void = { _ in }
        let willQuit: @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?, Done?) -> Void = { _, ctx, fn in
            ModuleQuitHoldTests.asked += 1
            ModuleQuitHoldTests.done = { fn?(ctx) }
        }
        put(NativeViews.tableMajor, 0); put(size, 4)
        for offset in [16, 24, 32, 48, 72, 80, 88, 96] { put(unsafeBitCast(none, to: UnsafeRawPointer.self), offset) }
        put(unsafeBitCast(willQuit, to: UnsafeRawPointer.self), 208)
        roster.withCString { roster in
            put(UnsafeRawPointer(roster), 8)
            t.withUnsafeBytes { NativeViews.install(table: $0.baseAddress!) }
        }
    }

    func natives(size: UInt32 = 216) -> NativeViews {
        Self.asked = 0
        Self.done = nil
        Self.installTable(size: size)
        let natives = NativeViews()
        natives.install(module: UnsafeMutableRawPointer(bitPattern: 1)!)
        return natives
    }

    override func tearDown() { NativeViews.uninstallTable() }

    /// Asked once however often the quit is; held, with the main thread
    /// running, until `done` arrives from another thread.
    func testTheHoldWaitsForTheModuleOnceAndKeepsTheMainThreadRunning() {
        let natives = natives()
        natives.willQuit()
        natives.willQuit()
        XCTAssertEqual(Self.asked, 1, "a repeated quit asks the module once")
        XCTAssertTrue(natives.quitWorkPending)
        var ended = 0
        let hold = QuitHold(every: 0.01, bound: 5, pending: { natives.quitWorkPending }, end: { ended += 1 })
        XCTAssertTrue(hold.hold())
        let finished = expectation(description: "the hold ends after done")
        var turns = 0
        let ticker = Timer(timeInterval: 0.01, repeats: true) { _ in
            turns += 1
            if turns == 5 { DispatchQueue.global().async { Self.done?() } }
            if ended == 1 { finished.fulfill() }
        }
        RunLoop.main.add(ticker, forMode: .common)
        wait(for: [finished], timeout: 2)
        ticker.invalidate()
        XCTAssertGreaterThanOrEqual(turns, 5, "the main thread ran while the quit was held")
        XCTAssertFalse(natives.quitWorkPending)
        natives.willQuit()
        XCTAssertEqual(Self.asked, 1)
        XCTAssertEqual(ended, 1)
    }

    /// Work that never finishes is cut at the bound; the session ending
    /// stops the wait too.
    func testUnfinishedWorkIsCutAtTheBoundAndEndsWithTheSession() {
        let natives = natives()
        natives.willQuit()
        var ended = 0
        let hold = QuitHold(every: 0.01, bound: 0.05, pending: { natives.quitWorkPending }, end: { ended += 1 })
        XCTAssertTrue(hold.hold())
        let cut = expectation(description: "cut at the bound")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { if ended == 1 { cut.fulfill() } }
        wait(for: [cut], timeout: 2)
        XCTAssertTrue(natives.quitWorkPending, "the work is still running; the hold let go anyway")
        natives.destroyModule()
        XCTAssertFalse(natives.quitWorkPending)
        Self.done?() // A late done after the module has gone is harmless.
    }

    /// A module made after the quit was decided (its first pixel came during
    /// the hold) is asked when it is made, and once.
    func testAModuleMadeDuringTheHoldIsAskedWhenMade() {
        Self.asked = 0
        Self.done = nil
        Self.installTable(size: 216)
        let natives = NativeViews()
        natives.willQuit()
        XCTAssertEqual(Self.asked, 0, "no module yet")
        XCTAssertFalse(natives.quitWorkPending)
        natives.install(module: UnsafeMutableRawPointer(bitPattern: 1)!)
        XCTAssertEqual(Self.asked, 1)
        XCTAssertTrue(natives.quitWorkPending)
        natives.willQuit()
        XCTAssertEqual(Self.asked, 1)
        Self.done?()
        XCTAssertFalse(natives.quitWorkPending)
    }

    /// A module built before the entry existed is not asked and holds nothing.
    func testAModuleWithoutTheEntryHoldsNothing() {
        let natives = natives(size: 208)
        natives.willQuit()
        XCTAssertEqual(Self.asked, 0)
        XCTAssertFalse(natives.quitWorkPending)
        XCTAssertFalse(QuitHold(pending: { natives.quitWorkPending }, end: {}).hold())
    }
}

/// `prepareAppModule` binds the module's extensions when the session's
/// instance was made before it, as a first-frame view or an early call makes
/// it: until they are bound, every package name is answered by its substitute.
final class NativeModuleBindingTests: XCTestCase {
    func testPreparationBindsExtensionsOfAnExistingModuleInstance() throws {
        #if os(macOS)
        _ = NSApplication.shared
        #endif
        let plan = try fixturePlan("FIXED_PAGE")
        let session = ExactApp.shared.makeSession(label: "module-binding")
        defer { session.destroy(); NativeViews.uninstallTable() }
        XCTAssertNil(session.boot(plan: plan, size: CGSize(width: 300, height: 400)).error)
        let natives = try XCTUnwrap(session.natives as? NativeViews)
        ModuleQuitHoldTests.installTable(size: 216, roster: #"{"extensions":{"names":["probe"]}}"#)
        natives.hasAppModule = true
        natives.install(module: UnsafeMutableRawPointer(bitPattern: 1)!)

        let line = "modules bound here: probe"
        XCTAssertFalse(session.agent(#"{"op":"logs"}"#).contains(line))
        natives.prepareAppModule()
        let journal = session.agent(#"{"op":"logs"}"#)
        XCTAssertTrue(journal.contains(line), journal)
    }
}
