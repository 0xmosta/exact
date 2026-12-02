#if os(macOS)
import AppKit
import os
import XCTest
@testable import ExactKit

final class SheetSurfaceMacTests: XCTestCase {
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

    private struct WindowSample {
        let alpha: Double
        let bounds: CGRect
    }

    private static func onscreenWindows() -> [Int: WindowSample] {
        let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
        let pid = ProcessInfo.processInfo.processIdentifier
        var samples: [Int: WindowSample] = [:]
        for window in windows where window[kCGWindowOwnerPID as String] as? Int32 == pid {
            guard let id = window[kCGWindowNumber as String] as? Int,
                  let alpha = window[kCGWindowAlpha as String] as? Double,
                  let raw = window[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: raw) else { continue }
            samples[id] = WindowSample(alpha: alpha, bounds: bounds)
        }
        return samples
    }

    private func windowSamples(during work: () throws -> Void) rethrows -> [[Int: WindowSample]] {
        // AppKit fades inside beginSheet. The background queue samples the
        // window server even while the main thread is inside that call.
        let samples = OSAllocatedUnfairLock(initialState: [[Int: WindowSample]]())
        let queue = DispatchQueue(label: "sheet animation", qos: .userInteractive)
        let sample: @Sendable () -> Void = {
            let windows = Self.onscreenWindows()
            samples.withLock { $0.append(windows) }
        }
        queue.sync(execute: sample)
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(20))
        timer.setEventHandler(handler: sample)
        timer.activate()
        defer { timer.cancel() }
        try work()
        return queue.sync {
            sample()
            return samples.withLock { $0 }
        }
    }

    func testABatchFadesItsSheetInAtItsFittedSize() throws {
        let console = CGSessionCopyCurrentDictionary() as? [String: Any]
        try XCTSkipUnless(console != nil && console?["CGSSessionScreenIsLocked"] as? Bool != true,
                          "sheet animation needs an unlocked window-server session")
        let f = try SheetFixture(page: """
        component Proof
          state showing = false
          action open
            showing = true
          action cancel
            showing = false
          view
            column navigationKey=(showing ? "modal" : "home") navigationBack="back" width="100%" height="100%" position="relative"
              column navigationKey="home"
                button testId="open" press=open
                  text "Open"
              if showing
                column navigationKey="modal" navigationPresentation="modal" position="absolute" inset=0 width=480 height=300
                  header
                    button id="back" press=cancel
                      text "Cancel"
                    text "New Book" role="heading"
                  box flex=1
        """)
        defer { f.close() }
        f.window.orderFront(nil)
        f.settle()
        try XCTSkipUnless(Self.onscreenWindows()[f.window.windowNumber] != nil,
                          "the window server cannot observe the fixture window")

        let reference = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        reference.isReleasedWhenClosed = false
        let plain = windowSamples { f.window.beginSheet(reference) }
        let referenceAlphas = plain.compactMap { $0[reference.windowNumber]?.alpha }
        f.window.endSheet(reference)
        try XCTSkipUnless(referenceAlphas.contains { 0 < $0 && $0 < 1 },
                          "plain AppKit sheet has no intermediate alpha in \(plain.count) samples (\(referenceAlphas))")

        let opening = try windowSamples { try f.press("open") }
        let sheet = try XCTUnwrap(f.window.attachedSheet)
        let samples = opening.compactMap { $0[sheet.windowNumber] }
        let alphas = samples.map(\.alpha)
        XCTAssertTrue(alphas.contains { 0 < $0 && $0 < 1 }, "the sheet fades in, alpha samples \(alphas) over \(opening.count) samples")
        XCTAssertEqual(alphas, alphas.sorted(), "the sheet's alpha samples rise")
        let finalSize = try XCTUnwrap(opening.last?[sheet.windowNumber]?.bounds.size)
        XCTAssertEqual(finalSize, sheet.frame.size)
        XCTAssertGreaterThan(finalSize.height, 300, "the sheet fits its title and button rows")
        let sizes = samples.map { $0.bounds.size }
        XCTAssertTrue(sizes.allSatisfy { $0 == finalSize }, "the sheet shows at its fitted size \(finalSize) in every sample (\(sizes))")
    }

    private final class SheetDelegate: NSObject, NSWindowDelegate {
        var willBegin: (() -> Void)?
        func windowWillBeginSheet(_ notification: Notification) { willBegin?() }
    }

    func testABatchStacksItsSheetsAcrossReentrantApply() throws {
        _ = NSApplication.shared
        let p = Presenter()
        p.dialogs.painted = false
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 320), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        defer { p.reset(); window.close() }

        var ops: [[String: Any]] = [["op": "create", "id": 1, "kind": "view"]]
        for id in 2...5 {
            ops.append(["op": "create", "id": id, "kind": "view", "props": ["semanticTag": "dialog"]])
        }
        ops += [["op": "children", "id": 1, "ids": [2, 3, 4, 5]], ["op": "roots", "ids": [1]]]
        for id in 2...5 { ops.append(["op": "frame", "id": id, "x": 0, "y": 0, "w": 240, "h": 150]) }
        p.apply(wireBatch(ops))
        let first = try XCTUnwrap(p.views[2]), second = try XCTUnwrap(p.views[3])
        let cancelled = try XCTUnwrap(p.views[4]), last = try XCTUnwrap(p.views[5])
        var cancelledWindow: NSWindow?
        p.onCommand = { name, _, _ in
            if name == "open" {
                for dialog in [first, second, cancelled] { p.dialogs.show(dialog) }
                cancelledWindow = cancelled.window
                XCTAssertTrue(cancelledWindow is SheetWindow)
                XCTAssertNil(window.attachedSheet, "the batch is still applying")
                XCTAssertEqual(p.openTopLayer.frames.last?.0, cancelled.id)
                XCTAssertEqual(p.openTopLayer.frames.last?.1, .zero)
                XCTAssertEqual(p.openTopLayer.modal, 2)
            } else {
                p.dialogs.close(cancelled)
                p.dialogs.show(last)
            }
        }
        defer { p.onCommand = nil }
        let delegate = SheetDelegate()
        window.delegate = delegate
        delegate.willBegin = { [weak delegate] in
            delegate?.willBegin = nil
            p.apply(wireBatch([["op": "command", "name": "replace"]]))
        }
        p.apply(wireBatch([["op": "command", "name": "open"]]))
        XCTAssertNil(delegate.willBegin, "AppKit called back during the first sheet's arrival")
        let stack = p.sheets(on: window)
        XCTAssertEqual(stack, [first.window, second.window, last.window].compactMap { $0 })
        XCTAssertEqual(stack.count, 3)
        XCTAssertNil(cancelledWindow?.sheetParent)
        XCTAssertTrue(cancelled.window === window)
    }

    func testABatchCanOpenAPopoverOrAlertOnItsSheet() throws {
        let f = try SheetFixture(), p = f.presenter
        defer { f.close() }
        let dialog = try f.node("book"), source = try f.node("in-sheet-tags")
        let popover = try f.node("sheet-pop"), ask = try f.node("ask")
        let confirmation = try XCTUnwrap(p.invocation(of: ask)?.target)
        f.window.orderFront(nil)
        f.settle()
        let onCommand = p.onCommand
        p.onCommand = { name, args, sourceID in
            guard name == "testTags" || name == "testConfirm" else { onCommand?(name, args, sourceID); return }
            p.dialogs.show(dialog)
            if name == "testTags" { p.menus.show(popover, from: source) }
            else {
                p.press(ask.id)
                XCTAssertTrue(p.alerts.presented?.node === confirmation, "the alert was accepted during the batch")
            }
            XCTAssertNil(f.window.attachedSheet, "the batch is still applying")
        }
        defer { p.onCommand = onCommand }

        p.apply(wireBatch([["op": "command", "name": "testTags"]]))
        f.settle()
        let sheetWithPopover = try XCTUnwrap(f.window.attachedSheet)
        XCTAssertTrue(dialog.window === sheetWithPopover)
        XCTAssertTrue(p.menus.entries.first?.native?.popover.isShown == true)
        p.dialogs.close(dialog)

        f.settle()
        p.apply(wireBatch([["op": "command", "name": "testConfirm"]]))
        f.settle()
        let sheetWithAlert = try XCTUnwrap(f.window.attachedSheet)
        XCTAssertTrue(dialog.window === sheetWithAlert)
        XCTAssertTrue(try XCTUnwrap(sheetWithAlert.attachedSheet) === p.alerts.sheet)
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
        // Exact on a 2x display. A 1x or unnamed (virtual) display's window server blends the two sheets' materials a
        // unit apart on a channel (a headless Mac's: [58, 53, 50] against [57, 53, 50]).
        let actual = try colour(try capture(actualSheet), y: 30)
        if actualSheet.backingScaleFactor >= 2, NSScreen.main?.localizedName.isEmpty == false, NSScreen.main?.localizedName != "Display" {
            XCTAssertEqual(actual, expected, "the authored ground, over red, is the colour of AppKit's sheet")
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
