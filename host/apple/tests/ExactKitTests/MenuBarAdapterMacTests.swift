// The standalone Mac adapter's menu bar over its own windows, launch and focus: `build.mjs --test` links
// ExactMac's `main.swift` with `tests/DocumentWindowMenuChecks.swift` in place of its `app.run()`
// (xctest.mjs `buildMenuAdapter`), and each test here launches that app and reads what the checks printed.
#if os(macOS)
import AppKit
import XCTest

final class MenuBarAdapterMacTests: XCTestCase {
    func testHelpSearchStaysFirstAfterMenuSyncs() throws {
        guard let output = try runAdapter(helpOnly: true) else { return }
        XCTAssertTrue(output.split(whereSeparator: \.isNewline).contains("DocumentWindow menu focus: 0 failures"), output)
    }

    func testDocumentWindowsSwitchMenuActionsWithKeyFocus() throws {
        guard let output = try runAdapter(helpOnly: false) else { return }
        let lines = output.split(whereSeparator: \.isNewline)
        if lines.contains("DocumentWindow menu focus: not active") {
            throw XCTSkip("macOS did not make Menu Focus the active app, and a window becomes key only in an active app (cooperative activation, macOS 14 and later).\n\(output)")
        }
        XCTAssertTrue(lines.contains("DocumentWindow menu focus: 0 failures"), output)
    }

    private func runAdapter(helpOnly: Bool) throws -> String? {
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_MENU_ADAPTER"], "build.mjs --test builds the menu adapter and names its directory")
        let dir = URL(fileURLWithPath: path, isDirectory: true)
        let bundle = dir.appendingPathComponent("MenuFocus.app", isDirectory: true)
        let bundleID = "com.exact.menu-focus-test"
        let files = FileManager.default
        guard files.isExecutableFile(atPath: bundle.appendingPathComponent("Contents/MacOS/ExactMac").path) else {
            XCTFail("The menu adapter did not build: bun host/apple/build.mjs --test printed why before this class ran")
            return nil
        }
        let logs = files.temporaryDirectory.appendingPathComponent("menu-adapter-\(UUID())", isDirectory: true)
        try files.createDirectory(at: logs, withIntermediateDirectories: false)
        defer { try? files.removeItem(at: logs) }
        let stdout = logs.appendingPathComponent("stdout.log")
        let stderr = logs.appendingPathComponent("stderr.log")

        let open = Process()
        open.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        // LaunchServices gives the adapter the same chance to activate as an app opened by a person.
        open.arguments = ["-W", "-n", "-a", bundle.path, "--stdout", stdout.path, "--stderr", stderr.path,
                          "--env", "__CFBundleIdentifier=\(bundleID)", "--env", "EXACT_MENU_HELP_ONLY=\(helpOnly ? "1" : "")",
                          "--env", "EXACT_PLAN=\(dir.appendingPathComponent("removed.plan").path)",
                          "--env", "EXACT_MENU_OTHER_PLAN=\(dir.appendingPathComponent("plain.plan").path)"]
        let refusal = Pipe()
        open.standardError = refusal
        let finished = XCTestExpectation(description: "open waits for Menu Focus to exit")
        open.terminationHandler = { _ in finished.fulfill() }
        let result: XCTWaiter.Result
        do {
            defer {
                if open.isRunning { open.terminate() }
                let bundlePath = bundle.resolvingSymlinksInPath().path
                let left = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
                    .filter { $0.bundleURL?.resolvingSymlinksInPath().path == bundlePath }
                for app in left { app.forceTerminate() }
                // The next launch waits until these are gone.
                let limit = Date().addingTimeInterval(5)
                while left.contains(where: { !$0.isTerminated }) && Date() < limit { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
            }
            try open.run()
            result = XCTWaiter().wait(for: [finished], timeout: 90)
        }

        let output = [stdout, stderr].map { String(decoding: (try? Data(contentsOf: $0)) ?? Data(), as: UTF8.self) }.joined(separator: "\n")
        guard result == .completed else {
            XCTFail("Menu Focus did not finish within 90 seconds.\n\(output)")
            return nil
        }
        guard open.terminationStatus == 0 else {
            let said = String(decoding: refusal.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            XCTFail("open exited with status \(open.terminationStatus): \(said)\n\(output)")
            return nil
        }
        return output
    }
}
#endif
