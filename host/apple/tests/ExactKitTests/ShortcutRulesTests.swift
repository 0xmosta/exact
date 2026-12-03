// Shortcut layer ranking, auto-popover Escape light-dismiss, modal scoping
// and control arrow protection on macOS (#2773, #2772).
#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

final class ShortcutRulesTests: XCTestCase {
    private var windows: [NSWindow] = []

    override func tearDown() {
        for window in windows { window.close() }
        windows.removeAll()
        super.tearDown()
    }

    private func fixture(ops: [[String: Any]]) -> (Presenter, NSWindow) {
        _ = NSApplication.shared
        let presenter = Presenter()
        presenter.menus.painted = true
        presenter.dialogs.painted = true
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 420, height: 320),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = presenter.viewport
        presenter.viewport.frame = NSRect(x: 0, y: 0, width: 420, height: 320)
        windows.append(window)
        presenter.apply(batchFixture(ops: ops, timers: false, motion: false, clock: nil, error: nil))
        return (presenter, window)
    }

    private func keyEvent(_ chars: String, window: NSWindow, modifiers: NSEvent.ModifierFlags = [],
                          code: UInt16, ignoring: String? = nil, isARepeat: Bool = false) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                         windowNumber: window.windowNumber, context: nil, characters: chars,
                         charactersIgnoringModifiers: ignoring ?? chars, isARepeat: isARepeat, keyCode: code)!
    }

    func testTopmostPopoverOutranksPageAndAutoPopoverProtectsEscapeLightDismiss() {
        let (p, w) = fixture(ops: [
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+K", "accessibilityLabel": "PageK"], "handlers": ["press"]],
            ["op": "create", "id": 3, "kind": "button", "props": ["accessibilityKeyShortcuts": "Escape", "accessibilityLabel": "PageEsc"], "handlers": ["press"]],
            ["op": "create", "id": 4, "kind": "view", "props": ["popover": "auto", "id": "auto"]],
            ["op": "create", "id": 5, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+K", "accessibilityLabel": "AutoK"], "handlers": ["press"]],
            ["op": "create", "id": 6, "kind": "view", "props": ["popover": "manual", "id": "manual"]],
            ["op": "create", "id": 7, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+K", "accessibilityLabel": "ManualK"], "handlers": ["press"]],
            ["op": "children", "id": 4, "ids": [5]],
            ["op": "children", "id": 6, "ids": [7]],
            ["op": "children", "id": 1, "ids": [2, 3, 4, 6]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 420, "h": 320],
            ["op": "frame", "id": 2, "x": 10, "y": 10, "w": 80, "h": 24],
            ["op": "frame", "id": 3, "x": 10, "y": 40, "w": 80, "h": 24],
            ["op": "frame", "id": 4, "x": 100, "y": 10, "w": 120, "h": 60],
            ["op": "frame", "id": 5, "x": 10, "y": 10, "w": 80, "h": 24],
            ["op": "frame", "id": 6, "x": 100, "y": 80, "w": 120, "h": 60],
            ["op": "frame", "id": 7, "x": 10, "y": 10, "w": 80, "h": 24],
        ])
        defer { p.menus.reset() }
        var presses: [UInt32] = []
        p.onPress = { presses.append($0) }

        let ctrlK = keyEvent("k", window: w, modifiers: .control, code: 40)
        let esc = keyEvent("\u{1b}", window: w, modifiers: [], code: 53)

        // Base page: Control+K hits page button 2, Escape hits page button 3.
        XCTAssertTrue(p.shortcuts.perform(ctrlK))
        XCTAssertTrue(p.shortcuts.perform(esc))
        XCTAssertEqual(presses, [2, 3])
        presses.removeAll()

        // Open auto popover: its Control+K (5) beats page (2); plain Escape falls through
        // past behind-popover page Escape (3) so light-dismiss can close the popover.
        p.menus.action("showPopover", ["auto"])
        XCTAssertTrue(p.shortcuts.perform(ctrlK))
        XCTAssertFalse(p.shortcuts.perform(esc), "open auto popover protects Escape light-dismiss")
        XCTAssertEqual(presses, [5])
        presses.removeAll()

        // Open manual popover above auto popover: manual's Control+K (7) beats auto (5).
        p.menus.action("showPopover", ["manual"])
        XCTAssertTrue(p.shortcuts.perform(ctrlK))
        XCTAssertEqual(presses, [7])
        // Repeated keydown is swallowed without pressing again.
        XCTAssertTrue(p.shortcuts.perform(keyEvent("k", window: w, modifiers: .control, code: 40, isARepeat: true)))
        XCTAssertEqual(presses, [7])
        presses.removeAll()

        // Close auto popover: manual popover alone does not block page Escape (3).
        p.menus.action("hidePopover", ["auto"])
        XCTAssertTrue(p.shortcuts.perform(esc))
        XCTAssertEqual(presses, [3])
    }

    func testModalDialogBlocksSiblingPopoverAndAdmitsDescendantPopover() {
        let (p, w) = fixture(ops: [
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "view", "props": ["semanticTag": "dialog", "id": "dlg"]],
            ["op": "create", "id": 3, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+S", "accessibilityLabel": "DlgS"], "handlers": ["press"]],
            ["op": "create", "id": 4, "kind": "view", "props": ["popover": "manual", "id": "inner"]],
            ["op": "create", "id": 5, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+S Control+P", "accessibilityLabel": "InnerP"], "handlers": ["press"]],
            ["op": "create", "id": 6, "kind": "view", "props": ["popover": "manual", "id": "outer"]],
            ["op": "create", "id": 7, "kind": "button", "props": ["accessibilityKeyShortcuts": "Control+O", "accessibilityLabel": "OuterO"], "handlers": ["press"]],
            ["op": "children", "id": 4, "ids": [5]],
            ["op": "children", "id": 2, "ids": [3, 4]],
            ["op": "children", "id": 6, "ids": [7]],
            ["op": "children", "id": 1, "ids": [2, 6]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 420, "h": 320],
            ["op": "frame", "id": 2, "x": 40, "y": 40, "w": 240, "h": 180],
            ["op": "frame", "id": 3, "x": 10, "y": 10, "w": 80, "h": 24],
            ["op": "frame", "id": 4, "x": 10, "y": 50, "w": 120, "h": 60],
            ["op": "frame", "id": 5, "x": 10, "y": 10, "w": 80, "h": 24],
            ["op": "frame", "id": 6, "x": 10, "y": 240, "w": 120, "h": 60],
            ["op": "frame", "id": 7, "x": 10, "y": 10, "w": 80, "h": 24],
        ])
        defer { p.menus.reset(); p.dialogs.reset() }
        var presses: [UInt32] = []
        p.onPress = { presses.append($0) }

        p.dialogs.show(p.views[2]!)
        p.menus.action("showPopover", ["outer"])
        XCTAssertFalse(p.shortcuts.perform(keyEvent("o", window: w, modifiers: .control, code: 31)),
                       "sibling popover outside modal dialog cannot fire shortcuts (#2772)")
        XCTAssertTrue(p.shortcuts.perform(keyEvent("s", window: w, modifiers: .control, code: 1)))
        XCTAssertEqual(presses, [3])
        presses.removeAll()

        p.menus.action("showPopover", ["inner"])
        XCTAssertTrue(p.shortcuts.perform(keyEvent("p", window: w, modifiers: .control, code: 35)))
        XCTAssertTrue(p.shortcuts.perform(keyEvent("s", window: w, modifiers: .control, code: 1)))
        XCTAssertEqual(presses, [5, 5], "descendant popover inside modal dialog fires and outranks dialog")
    }

    func testArrowControlsProtectPlainAndShiftArrowsWhileAllowingCommandArrows() {
        let (p, w) = fixture(ops: [
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "control", "props": ["type": "range"]],
            ["op": "create", "id": 3, "kind": "button", "props": ["accessibilityKeyShortcuts": "ArrowRight Shift+ArrowRight Meta+ArrowRight", "accessibilityLabel": "Step"], "handlers": ["press"]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 420, "h": 320],
            ["op": "frame", "id": 2, "x": 10, "y": 10, "w": 120, "h": 24],
            ["op": "frame", "id": 3, "x": 10, "y": 50, "w": 80, "h": 24],
        ])
        var presses: [UInt32] = []
        p.onPress = { presses.append($0) }

        let range = p.views[2]!
        XCTAssertTrue(w.makeFirstResponder(range))
        XCTAssertFalse(p.shortcuts.perform(keyEvent("\u{f703}", window: w, modifiers: [], code: 124)))
        XCTAssertFalse(p.shortcuts.perform(keyEvent("\u{f703}", window: w, modifiers: .shift, code: 124)))
        XCTAssertTrue(p.shortcuts.perform(keyEvent("\u{f703}", window: w, modifiers: .command, code: 124)))
        XCTAssertEqual(presses, [3])
    }
}
#endif
