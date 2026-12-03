// App-declared aria-keyshortcuts on iPadOS (gallery F18): a hardware
// keyboard's chord presses the button that declares it, as on the web and
// macOS (ShortcutsMac). The session's view offers one UIKeyCommand per
// chord, and takes the focus when nothing else holds it so the commands are
// heard; a text field or area keeps its typing (only a Command or Control
// chord, or Escape, is a shortcut there, as on the web), and the scope rule
// is every host's (`Shortcuts.swift`). The agent's `type <id> key …` reaches
// the same buttons (AgentIOS).
#if os(iOS)
import UIKit

private struct ChordIOS {
    /// The web's key name, and the modifiers as `KeyCodes.held` writes them.
    let key: String, held: String
    /// UIKit's input for the chord's key command; `nil` for F13–F24, which
    /// UIKit names no input for (it has F1–F12): their buttons take the
    /// driver's keys (AgentIOS), and a hardware keyboard's reach `key`
    /// handlers only (a declared deviation, docs/contract-grammar.md).
    let input: String?, flags: UIKeyModifierFlags

    private static let named: [String: String] = [
        "Enter": "\r", "Tab": "\t", "Escape": UIKeyCommand.inputEscape, "Space": " ", "Backspace": "\u{8}",
        "Delete": UIKeyCommand.inputDelete, "ArrowUp": UIKeyCommand.inputUpArrow, "ArrowDown": UIKeyCommand.inputDownArrow,
        "ArrowLeft": UIKeyCommand.inputLeftArrow, "ArrowRight": UIKeyCommand.inputRightArrow, "Home": UIKeyCommand.inputHome,
        "End": UIKeyCommand.inputEnd, "PageUp": UIKeyCommand.inputPageUp, "PageDown": UIKeyCommand.inputPageDown, "Plus": "+",
        "F1": UIKeyCommand.f1, "F2": UIKeyCommand.f2, "F3": UIKeyCommand.f3, "F4": UIKeyCommand.f4, "F5": UIKeyCommand.f5, "F6": UIKeyCommand.f6,
        "F7": UIKeyCommand.f7, "F8": UIKeyCommand.f8, "F9": UIKeyCommand.f9, "F10": UIKeyCommand.f10, "F11": UIKeyCommand.f11, "F12": UIKeyCommand.f12,
    ]

    /// A chord as ARIA spells one (`Shift+ArrowRight`, `Meta+=`, `Meta++`).
    init?(_ text: Substring) {
        var parts = text.split(separator: "+", omittingEmptySubsequences: false)
        let last: Substring
        if text == "+" { last = "Plus"; parts.removeAll() }
        else if parts.count >= 3, parts.suffix(2).allSatisfy(\.isEmpty) { last = "Plus"; parts.removeLast(2) }
        else if let part = parts.popLast() { last = part } else { return nil }
        let function = Int(last.dropFirst()).map { (13...24).contains($0) && last == "F\($0)" } == true
        guard last.count == 1 || Self.named[String(last)] != nil || function else { return nil }
        if parts.contains("Mod"), parts.contains("Control") || parts.contains("Meta") { return nil }
        var flags: UIKeyModifierFlags = []
        for part in parts {
            switch part {
            case "Mod", "Meta": flags.insert(.command)
            case "Control": flags.insert(.control)
            case "Alt": flags.insert(.alternate)
            case "Shift": flags.insert(.shift)
            default: return nil
            }
        }
        key = last == "Plus" ? "+" : last == "Space" ? " " : last.count == 1 ? last.lowercased() : String(last)
        input = last.count == 1 ? last.lowercased() : Self.named[String(last)]
        self.flags = flags
        held = KeyCodes.held(flags)
    }

    func matches(key name: String, code: String = "", held: String, editing: Bool = false) -> Bool {
        guard held == self.held else { return false }
        if name.count == 1 ? name.lowercased() == key : name == key { return true }
        if held.contains("Shift+"), key.count == 1, let digit = key.first, digit >= "0", digit <= "9",
           code == "Digit\(digit)" {
            return true
        }
        if held.contains("Alt+"), (!editing || held.contains("Meta+")) {
            let deadOrNonAscii = name == "Dead" || (name.count == 1 && name.unicodeScalars.contains { $0.value > 0x7f })
            if deadOrNonAscii {
                if code.hasPrefix("Key"), code.count == 4, code.dropFirst(3).lowercased() == key { return true }
                if code.hasPrefix("Digit"), code.count == 6, String(code.dropFirst(5)) == key { return true }
            }
        }
        return false
    }
}

extension Presenter {
    private func chords(_ view: NodeView) -> [ChordIOS] {
        (view.props["accessibilityKeyShortcuts"] ?? "").split(whereSeparator: \.isWhitespace).compactMap(ChordIOS.init)
    }
    /// The shown buttons that declare a chord: a disabled one takes its key
    /// and presses nothing (`pressShortcut`), as on the web. A header control
    /// a shown navigation bar draws as its item is hidden in the page, and
    /// shown all the same while nothing is presented over its route.
    private var shortcutButtons: [NodeView] {
        chrome.ids("accessibilityKeyShortcuts").sorted().compactMap { views[$0] }
            .filter { $0.isButton && ($0.handlers.contains("press") || $0.isSurfaceControl || $0.isNativeButton && invocation(of: $0) != nil)
                && ($0.accessibilityVisible || $0.accessibilityExposed && !$0.authoredInert && navigation.tipItem($0) != nil) }
    }
    var needsKeyboardFocus: Bool {
        shortcutButtons.contains { !chords($0).isEmpty }
            || keyRoot.map { !$0.handlers.isDisjoint(with: ["key", "keyup", "keycapture", "cut", "copy", "paste"]) } == true
    }
    /// Whether the focus is a text field or area, whose typing a plain key is.
    private var editingText: Bool { focusedNode.map { $0.selectionField != nil || $0.textArea != nil } ?? false }
    /// Whether an active IME composition holds marked text in the focused field.
    private var composingText: Bool {
        (focusedNode?.selectionField?.markedTextRange ?? focusedNode?.textArea?.markedTextRange) != nil
    }

    /// The button a key (the web's name, optional physical `code`, modifiers as
    /// `KeyCodes.held`) presses as its shortcut, ranked by topmost open layer
    /// then tree order; nil when none takes it.
    func shortcut(key: String, code: String = "", held: String, focus: NodeView?) -> NodeView? {
        if composingText { return nil }
        let editing = editingText
        if editing && key != "Escape" && !held.contains("Meta+") && !held.contains("Control+") { return nil }
        let autoFloor = (held.isEmpty && key == "Escape") ? shortcutAutoEscapeFloor() : 0
        var best: NodeView?
        var bestRank = -1
        for node in shortcutButtons {
            guard chords(node).contains(where: { $0.matches(key: key, code: code, held: held, editing: editing) })
                && shortcutAdmits(node, key: key, held: held, focus: focus) else { continue }
            let rank = shortcutLayerRank(of: node)
            if autoFloor > 0 && rank < autoFloor { continue }
            if rank > bestRank { best = node; bestRank = rank }
        }
        return best
    }

    /// One command per chord the buttons declare, those a text field's
    /// typing would take left out while one has the focus. Each carries its
    /// button's name as its title, so holding ⌘ on an iPad lists it, as a
    /// hand-built app's commands are listed (LLP 1115.000 D11.6); a button
    /// with no name has no title and is not listed.
    func shortcutCommands(_ action: Selector) -> [UIKeyCommand] {
        var seen = Set<String>(), commands: [UIKeyCommand] = []
        let modal = shortcutModal
        let autoFloor = shortcutAutoEscapeFloor()
        let ranked = shortcutButtons
            .filter { modal == nil || shortcutWithin($0, modal!) }
            .enumerated()
            .map { (order: $0.offset, rank: shortcutLayerRank(of: $0.element), node: $0.element) }
            .sorted { a, b in a.rank != b.rank ? a.rank > b.rank : a.order < b.order }
        for item in ranked {
            let node = item.node
            let name = node.accessibleName
            for chord in chords(node) {
                if autoFloor > 0 && chord.key == "Escape" && chord.held.isEmpty && item.rank < autoFloor { continue }
                guard let input = chord.input, seen.insert(chord.held + input).inserted else { continue }
                if editingText && chord.key != "Escape" && chord.flags.isDisjoint(with: [.command, .control]) { continue }
                let command = name.isEmpty ? UIKeyCommand(input: input, modifierFlags: chord.flags, action: action)
                    : UIKeyCommand(title: name, action: action, input: input, modifierFlags: chord.flags, discoverabilityTitle: name)
                // A shortcut on an arrow or Escape is the app's, not the system's scrolling or dismissal.
                command.wantsPriorityOverSystemBehavior = true
                commands.append(command)
            }
        }
        return commands
    }

    /// A key command's chord, pressing its button (once; a repeat is not a press).
    func performShortcut(_ command: UIKeyCommand) {
        if composingText { return }
        guard let input = command.input else { return }
        supersedePress() // a key ends a live press's handoff, as `keyDown` does
        heldKey() // and a hold on the focused node (HeldState.swift)
        let held = KeyCodes.held(command.modifierFlags)
        // Every input is named back to ARIA's key first, a one-character one
        // too (`"\r"` is Enter, review B2); UIKit gives Backspace and Delete
        // the same input, so either name a button declares is its key.
        let names = ChordIOS.names(of: input)
        for name in names.isEmpty ? [input] : names {
            guard let chord = ChordIOS(Substring(name)) else { continue }
            if let node = shortcut(key: chord.key, held: held, focus: focusedNode) { pressShortcut(node); return }
        }
    }
}

private extension ChordIOS {
    /// The ARIA names of a key command's input (`UIKeyCommand.inputEscape` → `Escape`), in name order.
    static func names(of input: String) -> [String] { named.filter { $0.value == input }.map(\.key).sorted() }
}
#endif
