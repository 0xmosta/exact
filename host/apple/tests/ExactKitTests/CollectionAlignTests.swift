#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit
@testable import ExactCollections

final class CollectionAlignTests: XCTestCase {
    func testAlignContentEndUnderflowsAtBottomResizesAndOverflowsCleanly() throws {
        _ = NSApplication.shared
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let source = """
        component App
          state count = 2
          state tall = true
          action grow
            count = 10
          action shrinkPort
            tall = false
          view
            column width=300 height=400
              button "Grow" press=grow testId="grow" height=30
              button "Shrink" press=shrinkPort testId="shrink" height=30
              list id="feed" testId="feed" appearance="none" virtualized=true align-content="end" scroll-start="end" scrollFollowEnd=true box-sizing="border-box" padding-top=10 padding-bottom=10 height=(tall ? 300 : 200) width=300
                box height=20 testId="lead"
                for n in (count == 2 ? [0, 1] : [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]) key=n
                  text `${n}` height=40 testId=`row-${n}`
                box height=10 testId="trail"
        """
        try source.write(to: dir.appendingPathComponent("app.contract"), atomically: true, encoding: .utf8)
        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", dir.appendingPathComponent("app.contract").path, "-o", dir.appendingPathComponent("app.plan").path]
        try compiler.run()
        compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)

        let session = ExactApp.shared.makeSession(label: "align-content-end")
        defer { session.destroy() }
        XCTAssertNil(session.boot(plan: try Data(contentsOf: dir.appendingPathComponent("app.plan")), size: CGSize(width: 300, height: 400)).error)
        let p = session.presenter
        func node(_ name: String) throws -> NodeView {
            try XCTUnwrap(p.views.values.first { $0.props["testId"] == name })
        }
        func settle() {
            for _ in 0..<3 {
                p.settlePump()
                let delivered = expectation(description: "settle")
                DispatchQueue.main.async { DispatchQueue.main.async { delivered.fulfill() } }
                wait(for: [delivered], timeout: 5)
                p.settlePump()
            }
        }
        settle()

        let feed = try node("feed")
        let scroll = try XCTUnwrap(feed.scroll)
        let lead = try node("lead")
        let row0 = try node("row-0")
        let trail = try node("trail")
        // 2 rows (80) + lead (20) + trail (10) = 110 in 280 inner -> slack = 170.
        XCTAssertEqual(lead.frame.minY, 180, accuracy: 0.5)
        XCTAssertEqual(try XCTUnwrap(row0.superview).frame.minY, 200, accuracy: 0.5)
        XCTAssertEqual(trail.frame.maxY, 290, accuracy: 0.5)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, accuracy: 0.5)

        // Port shrinks from 300 to 200 (inner 180): slack shrinks from 170 to 70.
        p.press(try node("shrink").id)
        settle()
        XCTAssertEqual(try node("lead").frame.minY, 80, accuracy: 0.5)
        XCTAssertEqual(try node("trail").frame.maxY, 190, accuracy: 0.5)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, accuracy: 0.5)

        // Grow past overflow: 10 rows (400) + fixed (30) = 430 in 180 inner -> slack gone, scroll follows end (250).
        p.press(try node("grow").id)
        settle()
        XCTAssertEqual(try node("lead").frame.minY, 10, accuracy: 0.5)
        XCTAssertEqual(scroll.contentView.bounds.minY, 250, accuracy: 1.0)
    }
}
#endif
