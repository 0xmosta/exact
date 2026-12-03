#if os(macOS)
import AppKit
import XCTest
import ObjectiveC
@testable import ExactKit

final class InnerScrollMacTests: XCTestCase {
    private static var preferredStyle: NSScroller.Style = .overlay
    @objc private class func forcedScrollerStyle() -> NSScroller.Style { preferredStyle }

    private func forceScrollerStyle() throws -> () -> Void {
        _ = NSApplication.shared
        let original = try XCTUnwrap(class_getClassMethod(NSScroller.self, #selector(getter: NSScroller.preferredScrollerStyle)))
        let replacement = try XCTUnwrap(class_getClassMethod(Self.self, #selector(Self.forcedScrollerStyle)))
        method_exchangeImplementations(original, replacement)
        Self.preferredStyle = .overlay
        return { method_exchangeImplementations(original, replacement) }
    }

    private func compile(_ source: String) throws -> Data {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let contract = dir.appendingPathComponent("app.contract"), plan = dir.appendingPathComponent("app.plan")
        try source.write(to: contract, atomically: true, encoding: .utf8)
        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", contract.path, "-o", plan.path]
        try compiler.run(); compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)
        return try Data(contentsOf: plan)
    }

    /// Legacy scrollers whose gutter makes the content fit settle: the gutter
    /// is on the axis that overflows only, and is kept once its scroller hides.
    func testALegacyGutterThatMakesItsContentFitSettles() throws {
        let restore = try forceScrollerStyle()
        defer { restore() }
        let plan = try compile("""
        component App
          view
            column
              view width=300 height=200 overflow="auto" testId="fill"
                view width="100%" height="100%" padding-bottom=1 testId="fill-child"
              view width=300 height=200 overflow="auto" testId="ratio"
                view width="100%" aspect-ratio="300 / 201" testId="ratio-child"

        """)
        let session = ExactApp.shared.makeSession(label: "gutter-settles")
        defer { session.destroy() }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let view = ExactView(session: session)
        window.contentView = view
        XCTAssertNil(session.boot(plan: plan, size: NSSize(width: 400, height: 500)).error)
        window.orderFrontRegardless()
        view.layoutSubtreeIfNeeded()
        let p = session.presenter
        var deliveries = 0, depth = 0, deepest = 0
        let deliver = p.onCovers
        p.onCovers = { changes in
            deliveries += 1
            guard deliveries < 64 else { return }
            depth += 1
            deepest = max(deepest, depth)
            deliver?(changes)
            depth -= 1
        }
        defer { p.onCovers = deliver }
        Self.preferredStyle = .legacy
        NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        for _ in 0..<10 {
            view.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        }
        XCTAssertLessThan(deliveries, 8, "the gutters settle")
        XCTAssertEqual(deepest, 1, "a delivery returns before the next one starts")
        for name in ["fill", "ratio"] {
            let scroll = try XCTUnwrap(p.views.values.first { $0.props["testId"] == name }?.scroll)
            XCTAssertTrue(scroll.horizontalScroller!.isHidden, "\(name): nothing overflows horizontally")
            if !ExactEnv.agentMode { XCTAssertEqual(p.covers.delivered[scroll.pointerOwner!.id], .gutter(right: scroll.verticalScroller!.frame.width, bottom: 0), name) }
        }
    }

    func testInnerContentMatchesTheClipAcrossSystemScrollerStyles() throws {
        let restore = try forceScrollerStyle()
        defer { restore() }
        let plan = try compile("""
        component App
          view
            column
              view width=300 height=200 overflow="auto" testId="vertical"
                view width="100%" height=600 testId="vertical-child"
              view width=300 height=200 overflow="auto" testId="horizontal"
                view width=600 height="100%" testId="horizontal-child"
              view width=300 height=200 overflow="auto" direction="rtl" scroll-padding-left="10%" testId="rtl"
                view width="100%" height=600 testId="rtl-child"
              view width=300 height=200 overflow="auto" scrollbar-width="none" testId="hidden"
                view width="100%" height=600 testId="hidden-child"

        """)
        let session = ExactApp.shared.makeSession(label: "inner-scroll")
        defer { session.destroy() }
        XCTAssertNil(session.boot(plan: plan, size: NSSize(width: 800, height: 800)).error)
        let p = session.presenter
        func node(_ name: String) throws -> NodeView { try XCTUnwrap(p.views.values.first { $0.props["testId"] == name }) }
        for style in [NSScroller.Style.overlay, .legacy, .overlay, .legacy] {
            Self.preferredStyle = style
            NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
            for name in ["vertical", "horizontal", "hidden", "rtl"] {
                let parent = try node(name), child = try node(name + "-child")
                let scroll = try XCTUnwrap(parent.scroll)
                XCTAssertEqual(scroll.scrollerStyle, ExactEnv.agentMode ? .overlay : style)
                XCTAssertEqual(scroll.userInterfaceLayoutDirection, name == "rtl" ? .rightToLeft : .leftToRight)
                if name == "rtl" {
                    let drawn = child.convert(child.bounds, to: parent)
                    let port = parent.snapport(in: scroll.contentView.bounds)
                    XCTAssertEqual(port.minX - scroll.contentView.bounds.minX, drawn.width / 10, accuracy: 0.001)
                    XCTAssertEqual(drawn.minX, scroll.contentView.frame.minX, accuracy: 0.001)
                    XCTAssertEqual(drawn.maxX, scroll.contentView.frame.maxX, accuracy: 0.001)
                }
                if name == "horizontal" {
                    XCTAssertEqual(child.frame.height, scroll.contentView.bounds.height, accuracy: 0.001)
                    XCTAssertTrue(scroll.verticalScroller!.isHidden, "a horizontal gutter must not create vertical overflow")
                } else {
                    XCTAssertEqual(child.frame.width, scroll.contentView.bounds.width, accuracy: 0.001)
                    XCTAssertTrue(scroll.horizontalScroller!.isHidden, "\(name): a vertical gutter must not create horizontal overflow; content \(parent.content), document \(scroll.documentView!.frame), clip \(scroll.contentView.frame), bounds \(scroll.contentView.bounds)")
                    XCTAssertEqual(child.frame.width < 300, style == .legacy && name != "hidden" && !ExactEnv.agentMode)
                }
            }
        }
    }

    /// A right-to-left multi-column scroller's rule sits in the gap between
    /// its columns' boxes as AppKit draws them, under either scroller style.
    /// Each 300-point row is unbreakable, so it overflows its 200-point
    /// column and a legacy vertical scroller shows.
    func testRightToLeftColumnRulesSitInTheirGap() throws {
        let restore = try forceScrollerStyle()
        defer { restore() }
        let plan = try compile("""
        component App
          view
            view width=300 height=200 overflow="auto" direction="rtl" column-count=2 column-rule="4px solid" testId="columns"
              view height=300 testId="first"
              view height=300 testId="second"

        """)
        let session = ExactApp.shared.makeSession(label: "rtl-column-rules")
        defer { session.destroy() }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let view = ExactView(session: session)
        window.contentView = view
        XCTAssertNil(session.boot(plan: plan, size: NSSize(width: 400, height: 400)).error)
        window.orderFrontRegardless()
        let p = session.presenter
        func node(_ name: String) throws -> NodeView { try XCTUnwrap(p.views.values.first { $0.props["testId"] == name }) }
        for style in [NSScroller.Style.overlay, .legacy] {
            Self.preferredStyle = style
            NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
            for _ in 0..<10 {
                view.layoutSubtreeIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            }
            let parent = try node("columns"), scroll = try XCTUnwrap(parent.scroll)
            let gutter = style == .legacy && !ExactEnv.agentMode
            XCTAssertEqual(scroll.kernelDocumentOrigin.x > 0, gutter, "\(style): the gutter")
            let first = try node("first"), second = try node("second")
            let a = first.convert(first.bounds, to: parent), b = second.convert(second.bounds, to: parent)
            XCTAssertLessThan(b.maxX, a.minX, "\(style): the second column is left of the first")
            let rules = try XCTUnwrap(parent.layer?.sublayers?.first { $0.name == "exact-column-rules" })
            let rule = try XCTUnwrap(rules.sublayers?.first)
            // Exact on a 2x display. On a 1x one (a headless Mac's virtual display) the columns snap to whole points while
            // the rule, from the unsnapped column records (`layoutColumnRules`), stays: half a device pixel apart.
            let snap = window.backingScaleFactor >= 2 ? 0.001 : 0.5 / window.backingScaleFactor
            XCTAssertEqual(rule.frame.midX, (b.maxX + a.minX) / 2, accuracy: snap, "\(style): the rule is in the gap")
        }
    }

    /// A column rule is drawn from its columns' top to their bottom in either
    /// direction: beside three 20-point rows a column in an 80-point scroller,
    /// and beside two where a 40-point scroller makes a third column. Overlay
    /// scrollers, so that third column's overflow takes no gutter from the 40
    /// points.
    func testColumnRulesAreDrawnBesideTheirColumns() throws {
        let restore = try forceScrollerStyle()
        defer { restore() }
        let cases = [("ltr", 80), ("rtl", 80), ("ltr", 40), ("rtl", 40)]
        let plan = try compile("component App\n  view\n    column gap=20\n" + cases.map { direction, height in
            "      view width=390 height=\(height) overflow=\"auto\" direction=\"\(direction)\" column-count=2 column-rule=\"4px solid\" testId=\"\(direction)-\(height)\"\n"
                + (0..<6).map { "        view height=20 testId=\"\(direction)-\(height)-\($0)\"\n" }.joined()
        }.joined() + "\n")
        let session = ExactApp.shared.makeSession(label: "column-rules-beside-columns")
        defer { session.destroy() }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let view = ExactView(session: session)
        window.contentView = view
        XCTAssertNil(session.boot(plan: plan, size: NSSize(width: 400, height: 400)).error)
        window.orderFrontRegardless()
        view.layoutSubtreeIfNeeded()
        let capture = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: capture)
        let scale = CGFloat(capture.pixelsWide) / view.bounds.width
        let p = session.presenter
        func node(_ name: String) throws -> NodeView { try XCTUnwrap(p.views.values.first { $0.props["testId"] == name }) }
        for (direction, height) in cases {
            let name = "\(direction)-\(height)", parent = try node(name)
            let rows = try (0..<6).map { try node("\(name)-\($0)") }.map { $0.convert($0.bounds, to: parent) }
            let top = try XCTUnwrap(rows.map(\.minY).min()), bottom = try XCTUnwrap(rows.map(\.maxY).max())
            XCTAssertEqual(bottom - top, CGFloat(min(height, 60)), "\(name): the columns' height")
            // The capture's rows run down from the view's top. The first gap is 187 to 203 across: a row
            // of it holds the rule where its middle is not the colour of the column beside it. The 20
            // rows under the scroller, the way to the next, hold none.
            let box = parent.convert(parent.bounds, to: view)
            let ruled = try (0..<height + 20).filter { row in
                let y = Int((view.bounds.height - box.maxY + CGFloat(row) + 0.5) * scale)
                func color(_ x: CGFloat) throws -> NSColor { try XCTUnwrap(capture.colorAt(x: Int((box.minX + x) * scale), y: y)) }
                return try color(195) != color(100)
            }
            XCTAssertEqual(ruled, Array(Int(top)..<Int(bottom)), "\(name): the rows of the capture that hold the rule")
        }
    }
}
#endif
