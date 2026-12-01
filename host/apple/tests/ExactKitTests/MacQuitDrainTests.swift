#if os(macOS)
import AppKit
import Foundation
import XCTest
@testable import ExactKit
@testable import ExactHostEventMailbox
@testable import ExactNativeViews
@testable import ExactToolDoor

/// Mac close and quit drain for queued writes (LLP 1092 D2–D3, LLP 1097 D10, LLP 1146 D2):
/// window close, app/sample-host quit, and agent exit drain due queue turns and
/// required `then` actions even on a frozen clock, keep closed sessions available
/// to quit and out of command routing, suppress unrelated actions and canvas
/// frames, and bound stalled work at 5 s (Mac) / 1.5 s (agent).
final class MacQuitDrainTests: XCTestCase {
    private var sessions: [ExactSession] = []
    private var savedRoutes: [(String, ExactSession)] = []
    private var savedExiting: QuitHold?

    override func setUp() {
        super.setUp()
        savedRoutes = Agent.routes
        savedExiting = Agent.exiting
        Agent.routes = []
        Agent.exiting = nil
    }

    override func tearDown() {
        Agent.exiting?.cancel()
        Agent.exiting = savedExiting
        Agent.routes = savedRoutes
        NativeViews.uninstallTable()
        for session in sessions { session.destroy() }
        sessions = []
        super.tearDown()
    }

    private func compile(_ source: String) throws -> Data {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try source.write(to: dir.appendingPathComponent("app.contract"), atomically: true, encoding: .utf8)
        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", dir.appendingPathComponent("app.contract").path, "-o", dir.appendingPathComponent("app.plan").path]
        compiler.standardError = FileHandle.nullDevice
        try compiler.run(); compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)
        return try Data(contentsOf: dir.appendingPathComponent("app.plan"))
    }

    private func bootSession(_ source: String, label: String, frozenClock: Double? = nil, delegate: ExactSessionDelegate? = nil) throws -> ExactSession {
        _ = NSApplication.shared
        let session = ExactApp.shared.makeSession(delegate: delegate, label: label)
        sessions.append(session)
        if let frozenClock { session.clock = frozenClock }
        let boot = session.boot(plan: try compile(source), size: CGSize(width: 400, height: 300))
        XCTAssertNil(boot.error, "\(boot.error ?? "")")
        return session
    }

    private func slots(_ session: ExactSession) throws -> [String: Any] {
        let raw = session.agent(#"{"op":"state"}"#)
        let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any])
        return try XCTUnwrap(json["slots"] as? [String: Any])
    }

    private func press(_ session: ExactSession, testId: String) throws {
        let node = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == testId })
        session.apply(session.runtime.press(node.id, now: session.now()))
    }

    private final class CommandRecorder: ExactSessionDelegate {
        var commands: [(String, String)] = []
        func exactSession(_ session: ExactSession, command name: String, args: [Any]) {
            commands.append((session.label, name))
        }
    }

    private static let queueContract = """
    component App
      state flag = 0
      state qThen = 0
      state otherThen = 0
      state timerRan = 0
      state changeRan = 0
      mutation q as shape number queue then onQ
      mutation other as shape number then onOther
      task tick mount
        after(1, onTimer)
      task watch when flag > 0 key=flag
        change(onChange)
      action queueTwo
        flag = flag + 1
        send other = fast()
        send q = save(1)
        send q = save(2)
      action onQ
        qThen = qThen + 1
        setScheme("dark")
      action onOther
        otherThen = otherThen + 1
      action onTimer
        timerRan = timerRan + 1
      action onChange
        changeRan = changeRan + 1
      view
        column
          button press=queueTwo testId="go"
            text `${qThen}:${otherThen}:${timerRan}:${changeRan}`
    """

    func testQuitDrainLandsDueQueueTurnsAndRequiredThenOnFrozenClockWithoutUnrelatedActionsOrCommands() throws {
        let recorder = CommandRecorder()
        let session = try bootSession(Self.queueContract, label: "frozen-queue", frozenClock: 0, delegate: recorder)
        _ = session.agent(#"{"op":"prefer","faults":{"answerSource":"save","value":2}}"#)
        _ = session.agent(#"{"op":"prefer","faults":{"answerSource":"fast","value":1}}"#)

        // Press queues two writes to `q` (send 1 answers Now and arms required
        // `onQ`; send 2 waits in `queues.waiting`), plus arms `other`'s `then`,
        // `change(onChange)`, and `after(1, onTimer)`. Clock stays frozen at 0.
        try press(session, testId: "go")
        XCTAssertTrue(session.mustFinish, "waiting queued write must keep mustFinish true on a frozen clock")
        XCTAssertEqual(try slots(session)["qThen"] as? Double, 0)

        // Advance frozen clock to 5 without firing timers so `after(1, onTimer)`
        // would be overdue if unrelated timers ran; ignore any boot-time scheme
        // restoration and verify close/quit drain routes zero commands.
        session.clock = 5
        recorder.commands.removeAll()
        var canvasFramesAfterDrain = 0
        session.onApplyForTests = { batch in
            if batch.ops.contains(where: { $0.op == .canvas2d || $0.op == .surface || $0.op == .command }) {
                canvasFramesAfterDrain += 1
            }
        }
        session.beginQuitDrain()

        // Required `onQ` ran once and dispatched queued send 2; terminal `onQ`
        // (nothing waiting behind send 2), `other`'s `then`, `change`, and
        // `after` timer did NOT run; `onQ`'s `setScheme` command was suppressed.
        XCTAssertFalse(session.mustFinish, "queued write drained on frozen clock")
        XCTAssertFalse(session.pumpQuitDrain())
        let after = try slots(session)
        XCTAssertEqual(after["qThen"] as? Double, 1, "only required `then` ran")
        XCTAssertEqual(after["otherThen"] as? Double, 0, "unrelated `then` must not run")
        XCTAssertEqual(after["timerRan"] as? Double, 0, "unrelated timer must not run")
        XCTAssertEqual(after["changeRan"] as? Double, 0, "unrelated change task must not run")
        XCTAssertEqual(canvasFramesAfterDrain, 0, "no canvas, surface or command ops emitted during drain")

        // Flush main queue to prove no deferred delegate command escaped.
        let flushed = expectation(description: "main queue flushed")
        DispatchQueue.main.async { flushed.fulfill() }
        wait(for: [flushed], timeout: 2)
        XCTAssertTrue(recorder.commands.isEmpty, "closing session must not route commands: \(recorder.commands)")
    }

    func testClosedDrainingSessionIsOutOfRoutingButStillAvailableToAgentExitAndQuit() throws {
        let recorder = CommandRecorder()
        let closed = try bootSession(Self.queueContract, label: "closed-win", frozenClock: 0, delegate: recorder)
        let open = try bootSession(Self.queueContract, label: "open-win", frozenClock: 0, delegate: recorder)

        // Attach a module with pending quit work on `closed` to simulate a
        // session still finishing work after its window closed and left routes.
        ModuleQuitHoldTests.asked = 0
        ModuleQuitHoldTests.done = nil
        ModuleQuitHoldTests.table(size: 216).withUnsafeBytes { NativeViews.install(table: $0.baseAddress!) }
        try XCTUnwrap(closed.natives as? NativeViews).install(module: UnsafeMutableRawPointer(bitPattern: 1)!)
        closed.willQuit()
        XCTAssertTrue(closed.quitWorkPending)

        // Simulate window close: removed from `Agent.routes`, put in quit drain.
        Agent.route("closed-win", nil)
        Agent.route("open-win", open)
        recorder.commands.removeAll()
        closed.beginQuitDrain()

        XCTAssertFalse(closed.acceptsRouting)
        XCTAssertTrue(open.acceptsRouting)
        XCTAssertTrue(ExactSession.allLiveSessions.contains { $0 === closed }, "closed session remains available to quit/agent exit")

        // A command delivered to the closed session is dropped, not routed.
        closed.apply(wireBatch([["op": "command", "name": "setScheme", "args": ["dark"]]]))
        let flushed = expectation(description: "command delivery flushed")
        DispatchQueue.main.async { flushed.fulfill() }
        wait(for: [flushed], timeout: 2)
        XCTAssertTrue(recorder.commands.isEmpty, "closed session routed command: \(recorder.commands)")

        // Agent exit includes `closed` even though `Agent.routes` no longer lists it,
        // ignores duplicate quit/EOF calls without resetting the 1.5 s deadline,
        // ignores further agent commands while exiting, and terminates at 1.5 s if stalled.
        var clock = Date(timeIntervalSinceReferenceDate: 1000)
        var terminated = 0
        Agent.exitAfterLanding(bound: 1.5, now: { clock }, terminate: { terminated += 1 })
        XCTAssertEqual(Agent.exiting?.holding, true, "agent exit holds for closed session outside Agent.routes")
        XCTAssertEqual(terminated, 0)

        // Duplicate call (e.g. stdin EOF after `op == "quit"`) joins the existing hold.
        clock = Date(timeIntervalSinceReferenceDate: 1001.0)
        Agent.exitAfterLanding(bound: 1.5, now: { clock }, terminate: { terminated += 100 })
        XCTAssertEqual(Agent.exiting?.holding, true)
        XCTAssertEqual(terminated, 0)

        // Incoming commands during exit are ignored (not routed to any session).
        var handled = false
        Agent.handle(#"{"op":"state"}"#, completed: { handled = true })
        XCTAssertTrue(handled)

        // Original 1.5 s deadline (at 1001.5, NOT reset to 1002.5) ends the hold.
        clock = Date(timeIntervalSinceReferenceDate: 1001.5)
        Agent.exiting?.check()
        XCTAssertEqual(terminated, 1, "original hold terminated once at 1.5 s without deadline reset")
        XCTAssertNil(Agent.exiting)

        // Early release: when work finishes before 1.5 s, exit fires immediately.
        var earlyTerminated = 0
        Agent.exitAfterLanding(bound: 1.5, now: { clock }, terminate: { earlyTerminated += 1 })
        XCTAssertEqual(Agent.exiting?.holding, true)
        ModuleQuitHoldTests.done?()
        Agent.exiting?.check()
        XCTAssertEqual(earlyTerminated, 1, "agent exit releases early once pending work lands")
        XCTAssertNil(Agent.exiting)
    }

    func testShortcutsDetachAndRefuseValidationOnBeginQuitDrain() throws {
        let saved = (NSApp.mainMenu, NSApp.windowsMenu, NSApp.helpMenu, NSApp.servicesMenu, DevMenu.session)
        defer {
            NSApp.mainMenu = saved.0; NSApp.windowsMenu = saved.1; NSApp.helpMenu = saved.2
            NSApp.servicesMenu = saved.3; DevMenu.session = saved.4
        }
        let menuContract = """
        component App
          state count = 0
          action bump
            count = count + 1
          view
            column
              button "About Action" -exact-menu="app" press=bump testId="appcmd"
        """
        let session = try bootSession(menuContract, label: "shortcut-close", frozenClock: 0)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = session.presenter.viewport
        defer { window.close() }
        DevMenu.session = session
        let presenter = session.presenter
        let bar = DevMenu.makeMenu(shortcuts: presenter.shortcuts, documents: false, develop: false)
        let appMenu = try XCTUnwrap(bar.items.first?.submenu)
        let item = try XCTUnwrap(appMenu.items.first { $0.title == "About Action" })
        XCTAssertTrue(presenter.shortcuts.validateMenuItem(item), "app-wide command enabled while open")

        session.beginQuitDrain()
        XCTAssertFalse(presenter.shortcuts.validateMenuItem(item), "closed/draining session refuses menu validation")
        XCTAssertNil(item.menu, "closing session detaches its menu items")
    }

    func testPumpQuitDrainDoesNotShortCircuitMultipleSessions() throws {
        // Sample-host pattern: session A is stalled on module quit work, while
        // session B has a due queued write on a frozen clock.
        let a = try bootSession(Self.queueContract, label: "a", frozenClock: 0)
        let b = try bootSession(Self.queueContract, label: "b", frozenClock: 0)
        ModuleQuitHoldTests.asked = 0
        ModuleQuitHoldTests.done = nil
        ModuleQuitHoldTests.table(size: 216).withUnsafeBytes { NativeViews.install(table: $0.baseAddress!) }
        try XCTUnwrap(a.natives as? NativeViews).install(module: UnsafeMutableRawPointer(bitPattern: 1)!)
        a.willQuit()

        _ = b.agent(#"{"op":"prefer","faults":{"answerSource":"save","value":2}}"#)
        _ = b.agent(#"{"op":"prefer","faults":{"answerSource":"fast","value":1}}"#)
        try press(b, testId: "go")
        XCTAssertTrue(b.mustFinish)

        // Even though `a` returns pending, `b` MUST still be pumped in the same call.
        XCTAssertTrue(ExactSession.pumpQuitDrain([a, b], includeModuleQuit: true))
        XCTAssertFalse(b.mustFinish, "session B drained despite session A remaining pending")
        XCTAssertEqual(try slots(b)["qThen"] as? Double, 1)

        // Releasing A's module work clears the whole multi-session drain.
        ModuleQuitHoldTests.done?()
        XCTAssertFalse(ExactSession.pumpQuitDrain([a, b], includeModuleQuit: true))
    }

    func testToolDoorSkipsClosedDrainingSession() throws {
        let closed = try bootSession(Self.queueContract, label: "closed-tool", frozenClock: 0)
        closed.beginQuitDrain()
        XCTAssertFalse(closed.acceptsRouting)

        let refused = expectation(description: "tool call refused when only draining session exists")
        var reply: [String: Any] = [:]
        ExactTools.call(tool: "any", args: [:]) { response in
            reply = response
            refused.fulfill()
        }
        wait(for: [refused], timeout: 2)
        XCTAssertEqual(reply["outcome"] as? String, "refused", "\(reply)")
        XCTAssertEqual(reply["reason"] as? String, "unavailable", "\(reply)")
    }
}
#endif
