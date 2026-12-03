#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// A menu the Mac paints (LLP 1021 D4) lays its rows out as an `NSMenu`
/// lays out its items, where their author wrote no size: the fixture's
/// menu is compared with an `NSMenu` of the same titles popped up in this
/// process, which needs a screen. The numbers are the metric table's
/// (`menu-row-height`, `menu-row-padding-inline`, `menu-separator-height`).
final class PaintedMenuMetricsMacTests: XCTestCase {
    func testPaintedMenuMatchesAppKitItemGeometryAndTitleInk() throws {
        guard NSApplication.shared.userInterfaceLayoutDirection == .leftToRight else {
            throw XCTSkip("The fixture is left-to-right, but NSMenu follows the system direction. The title inset comparison needs both menus to be left-to-right.")
        }
        let native = try appKitMenu()
        let (p, node) = try fixture()
        let menu = try node("plain")
        p.press(try node("open-plain").id)
        waitFor("the painted menu laid out") { p.menus.isOpen(menu) && menu.bounds.height > 0 }
        XCTAssertEqual(menu.bounds.width, native.size.width, accuracy: 0.01)
        XCTAssertEqual(menu.bounds.height, native.size.height, accuracy: 0.01)
        func frame(_ id: String) throws -> NSRect {
            let row = try node(id)
            return row.convert(row.bounds, to: menu)
        }
        for (id, index) in [("cut", 0), ("copy", 1), ("paste", 3)] {
            let row = try frame(id), item = native.items[index]
            XCTAssertEqual(row.minX, item.minX + 5, accuracy: 0.01, id)
            XCTAssertEqual(row.minY, item.minY, accuracy: 0.01, id)
            XCTAssertEqual(row.width, item.width - 10, accuracy: 0.01, id)
            XCTAssertEqual(row.height, item.height, accuracy: 0.01, id)
        }
        let line = try frame("rule"), separator = native.items[2]
        XCTAssertEqual(try frame("copy").maxY, separator.minY, accuracy: 0.01)
        XCTAssertEqual(try frame("paste").minY, separator.maxY, accuracy: 0.01)
        XCTAssertEqual(line.minX, separator.minX + 16, accuracy: 0.01)
        XCTAssertEqual(line.maxX, separator.maxX - 16, accuracy: 0.01)
        XCTAssertEqual(line.minY, separator.minY + 5, accuracy: 0.01)

        let cut = try XCTUnwrap(p.controls.controls[node("cut").id] as? NSButton)
        XCTAssertFalse(cut.isBordered)
        XCTAssertEqual(cut.contentTintColor, NSColor.labelColor, "The menu title uses label ink")
        let cutInk = cut.convert(cut.bounds, to: menu).minX + (try XCTUnwrap(firstInkX(cut), "No ink in the default Cut row"))

        let sized = try node("sized"), tall = try node("tall")
        p.press(try node("open-sized").id)
        waitFor("the authored menu laid out") { p.menus.isOpen(sized) && sized.bounds.height > 0 }
        XCTAssertEqual(tall.bounds.height, 40, accuracy: 0.01)
        let tallButton = try XCTUnwrap(p.controls.controls[tall.id] as? NSButton)
        let tallInk = tallButton.convert(tallButton.bounds, to: tall).minX + (try XCTUnwrap(firstInkX(tallButton), "No ink in the authored Cut row"))
        let nativeInk = try XCTUnwrap(native.cutInk, "The AppKit menu did not expose its Cut title ink")
        XCTAssertEqual(cutInk, nativeInk, accuracy: 0.5, "Default menu title inset")
        XCTAssertEqual(tallInk, 20 + nativeInk - 16, accuracy: 0.5, "Authored menu title inset")
    }

    func testMountedMenuRowsUseCSSDirectionAndPhysicalPadding() throws {
        let (p, node) = try fixture()
        for direction in ["ltr", "rtl"] {
            let menu = try node("symbols-\(direction)")
            p.press(try node("open-symbols-\(direction)").id)
            waitFor("the \(direction) symbol menu laid out") { p.menus.isOpen(menu) && menu.bounds.height > 0 }
            for placement in ["leading", "trailing"] {
                let id = "\(direction)-\(placement)"
                let row = try node(id)
                let button = try XCTUnwrap(p.controls.controls[row.id] as? NativeButtonMac, id)
                let cell = try XCTUnwrap(button.cell as? NativeButtonCellMac, id)
                XCTAssertTrue(button.owner === row, id)
                XCTAssertNotNil(button.window, id)
                let bounds = button.bounds
                let symbol = cell.imageRect(forBounds: bounds), title = cell.titleRect(forBounds: bounds)
                XCTAssertFalse(symbol.isEmpty, id)
                XCTAssertFalse(title.isEmpty, id)
                XCTAssertEqual(button.alignment, direction == "rtl" ? .right : .left, id)
                let symbolOnLeft = (placement == "leading") == (direction == "ltr")
                let (left, right) = symbolOnLeft ? (symbol, title) : (title, symbol)
                XCTAssertLessThanOrEqual(left.maxX, right.minX, id)
                XCTAssertGreaterThanOrEqual(left.minX, bounds.minX + 19, id)
                XCTAssertLessThanOrEqual(right.maxX, bounds.maxX - 31, id)
            }
        }
    }

    private func fixture() throws -> (Presenter, (String) throws -> NodeView) {
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_PAINTED_MENU_PLAN"],
                                 "build.mjs --test compiles tests/fixtures/painted-menu.contract")
        let plan = try Data(contentsOf: URL(fileURLWithPath: path))
        let session = ExactApp.shared.makeSession(label: "painted-menu-" + UUID().uuidString)
        let frame = NSRect(x: 0, y: 0, width: 500, height: 400)
        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let mount = NSView(frame: frame), view = ExactView(session: session)
        window.contentView = mount
        view.frame = mount.bounds
        mount.addSubview(view)
        addTeardownBlock { window.close(); session.destroy() }
        let p = session.presenter
        p.menus.painted = true
        XCTAssertNil(session.boot(plan: plan, size: frame.size).error)
        return (p, { id in try XCTUnwrap(p.views.values.first { $0.props["testId"] == id }, id) })
    }

    private func appKitMenu() throws -> (size: NSSize, items: [NSRect], cutInk: CGFloat?) {
        let app = NSApplication.shared
        let policy = app.activationPolicy()
        if policy == .prohibited { app.setActivationPolicy(.accessory) }
        defer { if policy == .prohibited { app.setActivationPolicy(policy) } }
        let screen = try XCTUnwrap(NSScreen.main, "AppKit needs a screen to show the comparison menu")
        let menu = NSMenu()
        menu.autoenablesItems = false
        for title in ["Cut", "Copy", "", "Paste"] {
            menu.addItem(title.isEmpty ? .separator() : NSMenuItem(title: title, action: nil, keyEquivalent: ""))
        }
        let shown = Set(app.windows.filter(\.isVisible).map(ObjectIdentifier.init))
        var tracked = false
        var geometry: (window: NSWindow, size: NSSize, items: [NSRect])?
        var cutInk: CGFloat?
        let observer = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: menu, queue: nil) { _ in
            tracked = true
        }
        defer { NotificationCenter.default.removeObserver(observer) }
        let deadline = ProcessInfo.processInfo.systemUptime + 30
        let timer = Timer(timeInterval: 0.05, repeats: true) { timer in
            if tracked, geometry == nil {
                let frames = menu.items.map { $0.accessibilityFrame() }
                if frames.allSatisfy({ !$0.isEmpty }),
                   let window = app.windows.first(where: { $0.isVisible && !shown.contains(ObjectIdentifier($0))
                       && frames.allSatisfy($0.frame.contains) }) {
                    let frame = window.frame
                    let items = frames.map { NSRect(x: $0.minX - frame.minX, y: frame.maxY - $0.maxY,
                                                    width: $0.width, height: $0.height) }
                    geometry = (window, frame.size, items)
                }
            }
            if let window = geometry?.window, let field = window.contentView.flatMap(self.cutField),
               let first = self.firstInkX(field) {
                let screen = window.convertToScreen(field.convert(field.bounds, to: nil))
                cutInk = screen.minX - window.frame.minX + first
            }
            if cutInk != nil || ProcessInfo.processInfo.systemUptime >= deadline {
                timer.invalidate()
                menu.cancelTracking()
            }
        }
        RunLoop.main.add(timer, forMode: .eventTracking)
        RunLoop.main.add(timer, forMode: .default)
        defer { timer.invalidate() }
        menu.popUp(positioning: nil, at: NSPoint(x: screen.visibleFrame.midX, y: screen.visibleFrame.midY), in: nil)
        let captured = try XCTUnwrap(geometry, "The popped-up NSMenu did not expose a visible window with item frames")
        return (captured.size, captured.items, cutInk)
    }

    private func cutField(_ view: NSView) -> NSTextField? {
        if let field = view as? NSTextField, field.stringValue == "Cut" { return field }
        for child in view.subviews {
            if let field = cutField(child) { return field }
        }
        return nil
    }

    private func firstInkX(_ view: NSView) -> CGFloat? {
        guard !view.bounds.isEmpty, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let scale = CGFloat(bitmap.pixelsWide) / view.bounds.width
        let first = (0..<bitmap.pixelsWide).first { x in
            (0..<bitmap.pixelsHigh).contains { y in (bitmap.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.08 }
        }
        return first.map { CGFloat($0) / scale }
    }
}
#endif
