#if os(macOS)
import AppKit
import os
import XCTest
@testable import ExactKit

final class SheetSurfaceMacTests: XCTestCase {
    private struct WindowSample: CustomStringConvertible {
        let alpha: Double
        let size: CGSize

        var description: String { "\(alpha) @ \(size)" }
    }

    private static func windows() -> [Int: WindowSample] {
        let rows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
        let pid = ProcessInfo.processInfo.processIdentifier
        var windows: [Int: WindowSample] = [:]
        for row in rows where row[kCGWindowOwnerPID as String] as? Int32 == pid {
            guard let id = row[kCGWindowNumber as String] as? Int,
                  let alpha = row[kCGWindowAlpha as String] as? Double,
                  let bounds = row[kCGWindowBounds as String] as? NSDictionary,
                  let rect = CGRect(dictionaryRepresentation: bounds) else { continue }
            windows[id] = WindowSample(alpha: alpha, size: rect.size)
        }
        return windows
    }

    private func sample(_ work: () throws -> Void) rethrows -> [[Int: WindowSample]] {
        let samples = OSAllocatedUnfairLock(initialState: [[Int: WindowSample]]())
        let queue = DispatchQueue(label: "sheet-window-samples", qos: .userInteractive)
        let read: @Sendable () -> Void = {
            let windows = Self.windows()
            samples.withLock { $0.append(windows) }
        }
        queue.sync(execute: read)
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(15))
        timer.setEventHandler(handler: read)
        timer.activate()
        defer { timer.cancel() }
        try work()
        timer.cancel()
        queue.sync(execute: read)
        return samples.withLock { $0 }
    }

    private func qualify(_ f: SheetFixture, arriving: Bool) throws {
        f.window.orderFront(nil)
        f.settle()
        try XCTSkipUnless(Self.windows()[f.window.windowNumber] != nil, "the window server does not list the fixture window")
        let reference = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        reference.isReleasedWhenClosed = false
        defer { reference.close() }
        let samples: [[Int: WindowSample]]
        if arriving {
            samples = sample { f.window.beginSheet(reference) }
            f.window.endSheet(reference)
        } else {
            f.window.beginSheet(reference)
            samples = sample { f.window.endSheet(reference) }
        }
        try XCTSkipUnless(samples.contains { row in
            row[reference.windowNumber].map { 0 < $0.alpha && $0.alpha < 1 } ?? false
        }, "the reference sheet has no intermediate alpha")
    }

    private func assertFade(_ samples: [WindowSample?], arriving: Bool, file: StaticString = #filePath, line: UInt = #line) {
        let alphas = samples.map { $0?.alpha ?? 0 }
        XCTAssertTrue(alphas.contains { 0 < $0 && $0 < 1 }, "missing intermediate alpha: \(samples)", file: file, line: line)
        XCTAssertTrue(zip(alphas, alphas.dropFirst()).allSatisfy { arriving ? $0 <= $1 : $0 >= $1 },
                      "alpha reversed direction: \(samples)", file: file, line: line)
    }

    static let routePage = """
    component Proof
      state showing = false
      action open
        showing = true
      action cancel
        showing = false
      view
        column navigationKey=(showing ? "modal" : "home") navigationBack="back" width="100%" height="100%" position="relative"
          column navigationKey="home"
            input testId="page-field" width=240
            button testId="open" press=open
              text "Open"
          if showing
            column testId="modal" navigationKey="modal" navigationPresentation="modal" position="absolute" inset=0 width=480 height=300
              header
                button id="back" press=cancel testId="route-cancel"
                  text "Cancel"
                text "New Book" role="heading"
              box flex=1
    """

    func testModalRouteFadesInAtItsFittedSize() throws {
        let f = try SheetFixture(page: Self.routePage)
        defer { f.close() }
        try qualify(f, arriving: true)
        let samples = try sample { try f.press("open") }
        let sheet = try XCTUnwrap(f.window.attachedSheet)
        let series = samples.map { $0[sheet.windowNumber] }
        assertFade(series, arriving: true)
        XCTAssertEqual(sheet.frame.width, 480)
        XCTAssertGreaterThan(sheet.frame.height, 300)
        XCTAssertTrue(series.compactMap { $0 }.allSatisfy { $0.size == sheet.frame.size },
                      "sheet shown before fitting to \(sheet.frame.size): \(series)")
    }

    func testModalRouteFadesOutWhenAnActionClosesIt() throws {
        let f = try SheetFixture(page: Self.routePage)
        defer { f.close() }
        try qualify(f, arriving: false)
        try f.press("open")
        let number = try XCTUnwrap(f.window.attachedSheet).windowNumber
        let cancel = try f.node("route-cancel").id
        let samples = sample {
            f.presenter.press(cancel, fromNativeMenu: true)
            f.settle()
        }
        XCTAssertNil(f.window.attachedSheet)
        assertFade(samples.map { $0[number] }, arriving: false)
    }

    func testDialogFadesOutWhenABatchRemovesIt() throws {
        let f = try SheetFixture(page: """
        component Proof
          state hasBook = true
          action drop
            hasBook = false
          view
            column
              button testId="open" commandfor="book" command="show-modal"
                text "Open"
              if hasBook
                dialog id="book" width=420 padding=20
                  box height=100
                  button testId="drop" press=drop
                    text "Drop"
        """)
        defer { f.close() }
        try qualify(f, arriving: false)
        try f.press("open")
        let sheet = try XCTUnwrap(f.window.attachedSheet)
        let number = sheet.windowNumber
        let content = try XCTUnwrap(sheet.contentView)
        let picture = OSAllocatedUnfairLock(initialState: false)
        let observer = NotificationCenter.default.addObserver(forName: NSWindow.didEndSheetNotification, object: f.window, queue: nil) { _ in
            let hasPicture = content.subviews.contains { ($0 as? NSImageView)?.image?.isValid == true }
            picture.withLock { $0 = hasPicture }
        }
        defer { NotificationCenter.default.removeObserver(observer) }
        let samples = try sample { try f.press("drop") }
        XCTAssertNil(f.window.attachedSheet)
        assertFade(samples.map { $0[number] }, arriving: false)
        XCTAssertTrue(picture.withLock { $0 }, "the removed dialog's picture stays in the sheet until it ends")
    }

    func testAlertFadesOutWhenABatchWithdrawsIt() throws {
        let f = try SheetFixture(page: """
        component Proof
          state message = "Discard"
          action invalidate
            message = "Delete"
          view
            column
              button testId="open" commandfor="confirm" command="show-modal"
                text "Open"
              button testId="invalidate" press=invalidate
                text "Invalidate"
              dialog id="confirm" role="alertdialog" aria-label="Discard this?"
                text "This cannot be undone."
                button commandfor="confirm" command="close"
                  text message
        """)
        defer { f.close() }
        try qualify(f, arriving: false)
        let existing = Set(Self.windows().keys)
        try f.press("open")
        XCTAssertNotNil(f.presenter.alerts.presented)
        XCTAssertNotNil(f.window.attachedSheet)
        let invalidate = try f.node("invalidate").id
        let samples = sample {
            f.session.apply(f.session.runtime.press(invalidate, now: f.session.now()))
            f.settle()
        }
        XCTAssertNil(f.window.attachedSheet)
        // The window server lists AppKit's alert under a different number from NSAlert.window.
        let appeared = Set(try XCTUnwrap(samples.first).keys).subtracting(existing)
        XCTAssertEqual(appeared.count, 1)
        let number = try XCTUnwrap(appeared.first)
        assertFade(samples.map { $0[number] }, arriving: false)
    }

    private func capture(_ window: NSWindow) throws -> NSBitmapImageRep {
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        CATransaction.flush()
        typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        let symbol = try XCTUnwrap(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage"))
        let image = try XCTUnwrap(unsafeBitCast(symbol, to: Create.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 << 0)?.takeRetainedValue())
        let rep = NSBitmapImageRep(cgImage: image)
        return rep
    }

    /// The colour of the pixel at row `y` of a capture's middle column
    private func colour(_ rep: NSBitmapImageRep, y: Int) throws -> [Int] {
        let c = try XCTUnwrap(rep.paintedColorAt(x: rep.pixelsWide / 2, y: y)?.usingColorSpace(.sRGB))
        return [c.redComponent, c.greenComponent, c.blueComponent].map { Int(($0 * 255).rounded()) }
    }

    func testAuthoredGroundMatchesAnAppKitSheetInDarkMode() throws {
        let f = try SheetFixture(page: """
        component Proof
          state showing = false
          action open
            showing = true
          view
            column navigationKey=(showing ? "modal" : "home") navigationBack="back" width="100%" height="100%"
              column navigationKey="home"
                button testId="open" press=open
                  text "Open"
              if showing
                column navigationKey="modal" navigationPresentation="modal" width=400 height=300 background-color="-exact-background" testId="modal"
                  box background-color="#ff0000"
                    box height=60 background-color="-exact-background" testId="ground"
        """)
        defer { f.close() }
        f.window.appearance = NSAppearance(named: .darkAqua)
        f.window.orderFront(nil)
        // Open AppKit's own sheet on the same window, at Exact's size and in
        // the window's appearance, since a sheet's ground is a material that
        // blends what lies behind it
        let reference = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        reference.isReleasedWhenClosed = false
        reference.appearanceSource = f.window
        f.window.beginSheet(reference)
        XCTAssertTrue(f.window.attachedSheet === reference)
        let picture = try capture(reference)
        // The same material over red in the reference: the window server
        // blends a behind-window material with what lies behind the window,
        // so the red is hidden. On a locked screen it lays the material over
        // the window's own content instead, and Exact's ground, over red,
        // cannot match a sheet with nothing under it.
        let red = NSView(frame: try XCTUnwrap(reference.contentView).bounds)
        red.wantsLayer = true
        red.layer?.backgroundColor = NSColor.red.cgColor
        let probe = NSVisualEffectView(frame: red.bounds)
        probe.material = .sheet
        probe.blendingMode = .behindWindow
        red.addSubview(probe)
        reference.contentView?.addSubview(red)
        let overRed = try capture(reference)
        f.window.endSheet(reference)
        let expected = try colour(picture, y: 30)
        try XCTSkipUnless(expected.contains { $0 > 8 } && expected.contains { $0 < 247 }, "window-server capture is blank; sheet surfaces cannot be measured")
        let blended = try colour(overRed, y: 30)
        try XCTSkipUnless(zip(blended, expected).allSatisfy { abs($0 - $1) <= 1 },
                          "the window server lays a behind-window material over the window's content (\(blended) against \(expected)); sheet surfaces cannot be measured")

        try f.press("open")
        let ground = try f.node("ground")
        let actualSheet = try XCTUnwrap(ground.window)
        let material = try XCTUnwrap(ground.materialView as? NSVisualEffectView)
        XCTAssertEqual(actualSheet.frame, reference.frame)
        XCTAssertEqual(material.material, .sheet)
        XCTAssertEqual(material.blendingMode, .behindWindow)
        XCTAssertNil(try f.node("modal").materialView)
        // Exact on a 2x display, against the same material over red in AppKit's sheet: that sheet's bare ground can
        // read a unit from its own material there ([47, 47, 48] against [48, 47, 48]). A 1x or unnamed (virtual)
        // display's window server blends the two sheets' materials a unit apart on a channel (a headless Mac's:
        // [58, 53, 50] against [57, 53, 50]).
        let actual = try colour(try capture(actualSheet), y: 30)
        if actualSheet.backingScaleFactor >= 2, NSScreen.main?.localizedName.isEmpty == false, NSScreen.main?.localizedName != "Display" {
            XCTAssertEqual(actual, blended, "the authored ground, over red, is the colour of AppKit's sheet material over red")
        } else {
            XCTAssertEqual(actual.count, expected.count)
            for (a, e) in zip(actual, expected) { XCTAssertLessThanOrEqual(abs(a - e), 1, "the authored ground, over red, is the colour of AppKit's sheet: \(actual) against \(expected)") }
        }
    }

    func testGroupedCardFillUsesItsWindowSurface() throws {
        let f = try SheetFixture(page: """
        component Proof
          view
            column width="100%" height="100%"
              list appearance="auto" listStyle="inset-grouped" width=300 height=120
                section
                  text "Window row" testId="window-row"
              button testId="open" commandfor="sheet" command="show-modal"
                text "Open"
              dialog id="sheet" width=400 height=300
                list appearance="auto" listStyle="inset-grouped" width=300 height=120
                  section
                    text "Sheet row" testId="sheet-row"
        """)
        defer { f.close() }
        f.window.appearance = NSAppearance(named: .darkAqua)
        func card(above id: String) throws -> NodeView {
            var view = try f.node(id).superview
            while let at = view {
                if let node = at as? NodeView, node.style["background_color"] != nil { return node }
                view = at.superview
            }
            throw NSError(domain: "missing grouped card", code: 1)
        }
        let windowCard = try card(above: "window-row")
        let windowFill: [Double] = [255, 255, 255, 10]
        XCTAssertEqual(windowCard.channels("background_color", dark: true), windowFill)
        XCTAssertEqual(try XCTUnwrap(windowCard.cgColor("background_color", dark: true)).alpha, CGFloat(10) / 255)
        try f.press("open")
        let sheetCard = try card(above: "sheet-row")
        XCTAssertTrue(sheetCard.window is SheetWindow)
        let sheet = try XCTUnwrap(sheetCard.channels("background_color", dark: true))
        XCTAssertEqual(Array(sheet.prefix(3)), [255, 255, 255])
        XCTAssertEqual(sheet[3] / 255, 0.03, accuracy: 0.002)
        XCTAssertEqual(windowCard.channels("background_color", dark: true), windowFill, "opening a sheet must not recolour the window's card")
        XCTAssertEqual(windowCard.channels("background_color", dark: false), [0, 0, 0, 6])
    }

    func testAnAuthoredLiteralReplacesTheSheetMaterial() throws {
        let f = try SheetFixture(page: """
        component Proof
          state showing = false
          state literal = false
          action open
            showing = true
          action recolour
            literal = true
          view
            column navigationKey=(showing ? "modal" : "home") navigationBack="back" width="100%" height="100%"
              column navigationKey="home"
                button testId="open" press=open
                  text "Open"
              if showing
                column navigationKey="modal" navigationPresentation="modal" width=400 height=300
                  box background-color=(literal ? "#123456" : "-exact-background") testId="ground"
                    button testId="recolour" press=recolour
                      text "Use a literal colour"
        """)
        defer { f.close() }
        try f.press("open")
        let ground = try f.node("ground")
        XCTAssertEqual((ground.materialView as? NSVisualEffectView)?.material, .sheet)
        try f.press("recolour")
        XCTAssertNil(ground.materialView)
        XCTAssertEqual(ground.channels("background_color", dark: true), [18, 52, 86, 255])
    }
}
#endif
