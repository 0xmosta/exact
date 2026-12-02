import XCTest
@testable import ExactKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// The agent's tree reads a field's editor, as the web's reads `input.value`
/// (`Agent.editorValued`): after an edit the app's `input` action did not
/// assign, the bound value is not what the field shows.
final class AgentEditorValueTests: XCTestCase {
    @MainActor func testAFieldsRowHasItsEditorsTextAfterAnEditTheAppDidNotAssign() throws {
        #if os(macOS)
        _ = NSApplication.shared
        #endif
        let session = ExactApp.shared.makeSession(label: "editor-value")
        defer { session.destroy() }
        let p = session.presenter
        let bounds = CGRect(x: 0, y: 0, width: 300, height: 240)
        #if os(macOS)
        let window = NSWindow(contentRect: bounds, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = ExactView(session: session)
        defer { window.makeFirstResponder(nil); window.close() }
        #else
        let window = UIWindow(frame: bounds)
        window.addSubview(p.viewport)
        p.viewport.frame = bounds
        window.makeKeyAndVisible()
        defer { window.endEditing(true); window.isHidden = true }
        #endif
        // A `textarea` has no password type in HTML: the runner shows its text, whatever its `type`.
        let fields: [(id: Int, kind: String, type: String)] = [(2, "input", "text"), (3, "textarea", "password"), (4, "input", "search"), (5, "input", "password")]
        var ops: [[String: Any]] = [["op": "create", "id": 1, "kind": "view"]]
        for (at, field) in fields.enumerated() {
            ops.append(["op": "create", "id": field.id, "kind": field.kind, "props": ["value": "A", "type": field.type], "handlers": ["input"]])
            ops.append(["op": "frame", "id": field.id, "x": 10, "y": 10 + 50 * at, "w": 200, "h": 40])
        }
        ops += [["op": "children", "id": 1, "ids": fields.map(\.id)], ["op": "roots", "ids": [1]], ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 240]]
        p.apply(wireBatch(ops))
        p.onInput = { _, _ in } // the app hears each edit and assigns nothing
        let agent = Agent(session: session)
        // The runner's rows: the bound value, a password input's masked. The last two have no editor: a view's, and a node's with no view.
        let rows: [[String: Any]] = fields.map { ["id": $0.id, "type": "TextInput", "props": ["value": $0.id == 5 ? "•••" : "A"]] }
            + [1, 9].map { ["id": $0, "type": "TextInput", "props": ["value": "A"]] }
        func values() throws -> [String] {
            try XCTUnwrap(agent.decorateTree(["nodes": rows])["nodes"] as? [[String: Any]]).map { try XCTUnwrap(($0["props"] as? [String: Any])?["value"] as? String) }
        }
        XCTAssertEqual(try values(), ["A", "A", "A", "•••", "A", "A"])
        for field in fields { try type("abc", in: try XCTUnwrap(p.views[UInt32(field.id)]), window) }
        XCTAssertEqual(try values(), ["abc", "abc", "abc", "•••", "A", "A"])
        XCTAssertEqual(fields.map { p.views[UInt32($0.id)]?.props["value"] }, ["A", "A", "A", "A"], "the bound values stand")
        // An input method's marked text is in the value, as it is in `input.value`.
        for field in fields.prefix(2) {
            let node = try XCTUnwrap(p.views[UInt32(field.id)])
            try type("abc", in: node, window, marking: "に")
            XCTAssertEqual(try values()[field.id - 2], "abcに", field.kind)
            XCTAssertTrue(node.fieldComposing, field.kind)
        }
        try type("", in: try XCTUnwrap(p.views[5]), window)
        XCTAssertEqual(try values()[3], "", "an emptied password has no mask")
        #if os(iOS)
        // UIKit's field standing in for the input (a navigation bar's search field, a prompt's) is the editor.
        let standIn = UITextField()
        standIn.text = "bar"
        p.views[4]?.headerField = standIn
        XCTAssertEqual(try values()[2], "bar")
        #endif
    }

    /// `text` typed over the whole of `node`'s editor, then `marking` as an
    /// input method's marked text at its end.
    #if os(macOS)
    @MainActor private func type(_ text: String, in node: NodeView, _ window: NSWindow, marking: String? = nil) throws {
        XCTAssertTrue(window.makeFirstResponder(try XCTUnwrap(node.field ?? node.textArea)))
        let editor = try XCTUnwrap(window.firstResponder as? NSTextView)
        editor.selectAll(nil)
        editor.insertText(text, replacementRange: editor.selectedRange())
        if let marking { editor.setMarkedText(marking, selectedRange: NSRange(location: marking.utf16.count, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0)) }
    }
    #else
    @MainActor private func type(_ text: String, in node: NodeView, _ window: UIWindow, marking: String? = nil) throws {
        let input: UITextInput & UIResponder = try XCTUnwrap(node.field ?? node.textArea)
        XCTAssertTrue(input.becomeFirstResponder())
        input.selectedTextRange = input.textRange(from: input.beginningOfDocument, to: input.endOfDocument)
        if text.isEmpty { input.deleteBackward() } else { input.insertText(text) }
        if let marking { input.setMarkedText(marking, selectedRange: NSRange(location: marking.utf16.count, length: 0)) }
        if node.field != nil { node.fieldChanged() } // a field sends its control event only for a keyboard's edit
    }
    #endif
}
