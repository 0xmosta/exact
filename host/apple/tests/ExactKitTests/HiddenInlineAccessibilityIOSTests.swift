import XCTest
@testable import ExactKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// A `visibility: visible` inline span inside a hidden paragraph stays in the
/// accessibility tree, and only that span is spoken. The paragraph's source
/// text is unchanged. A fully hidden paragraph stays out of the tree. A link
/// `visibility` or `aria-hidden` takes out is no element of its own.
final class HiddenInlineAccessibilityIOSTests: XCTestCase {
    #if os(macOS)
    private var window: NSWindow?
    override func tearDown() { window?.close(); window = nil; super.tearDown() }
    #else
    private var window: UIWindow?
    override func tearDown() { window?.isHidden = true; window = nil; super.tearDown() }
    #endif

    /// `op` first, as the host writes a paragraph, so each run's `visibility` is the streaming decoder's.
    private func wire(_ json: String) -> Batch {
        let batch = Batch.decode(Data(json.utf8))
        precondition(batch.error == nil, batch.error ?? json)
        return batch
    }

    private func presenter() -> Presenter {
        let p = Presenter()
        #if os(macOS)
        _ = NSApplication.shared
        p.viewport.frame = NSRect(x: 0, y: 0, width: 400, height: 200)
        let window = NSWindow(contentRect: p.viewport.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        self.window = window
        #else
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 200))
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        self.window = window
        #endif
        return p
    }

    private func label(_ node: NodeView) -> String? {
        #if os(macOS)
        node.accessibilityLabel()
        #else
        node.accessibilityLabel
        #endif
    }

    private func exposed(_ node: NodeView) -> Bool {
        #if os(macOS)
        node.isAccessibilityElement()
        #else
        node.isAccessibilityElement
        #endif
    }

    func testAParagraphSpeaksItsLabelAndValueWithoutTheHiddenRun() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text"],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "create", "id": 3, "kind": "text", "props": ["text": "Glyph", "accessibilityElementsHidden": "true"]],
            ["op": "create", "id": 4, "kind": "text", "props": ["text": "Gone"], "style": ["display": "none"]],
            ["op": "create", "id": 5, "kind": "text", "props": ["text": "Invisible"], "style": ["visibility": "hidden"]],
            ["op": "children", "id": 2, "ids": [1, 3, 4, 5]],
            ["op": "roots", "ids": [2]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 40],
            paragraphWithHiddenRun(1, before: "Total ", hidden: "(approx.)", after: "12"),
        ]))
        let node = try XCTUnwrap(p.views[1])
        let parent = try XCTUnwrap(p.views[2])
        XCTAssertEqual(parent.drawnContent, "Total (approx.)12 Invisible")
        XCTAssertEqual(parent.spokenContent, "Total 12 Invisible")
        XCTAssertEqual(parent.exposedContent(naming: false), "Total 12")
        XCTAssertEqual(label(node), "Total 12")
        XCTAssertEqual(node.paragraphText, "Total (approx.)12")
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityLabel": "Balance"]]]))
        XCTAssertEqual(label(node), "Balance")
        #if os(macOS)
        XCTAssertEqual(node.accessibilityValue() as? String, "Total 12")
        #else
        XCTAssertEqual(node.accessibilityValue, "Total 12")
        #endif
    }

    func testALinkAndItsParagraphOmitAnAriaHiddenRunsDescendants() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "style": ["font_size": 18]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 40],
        ]))
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":[{"id":2,"parent":1,"paint":false,"props":{"href":"/total"},"style":{"font_size":18}},{"id":3,"parent":2,"paint":true,"props":{"text":"Total "},"style":{"font_size":18}},{"id":4,"parent":2,"paint":false,"props":{"accessibilityElementsHidden":"true"}},{"id":5,"parent":4,"paint":true,"props":{"text":"(approx.)"},"style":{"font_size":18}},{"id":6,"parent":2,"paint":true,"props":{"text":"12"},"style":{"font_size":18}},{"id":7,"parent":2,"paint":true,"props":{"text":"￼","inlineBox":"12 12 0 0","accessibilityLabel":" in cash"}}]}]}"#))
        let elements = try XCTUnwrap(p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]])
        XCTAssertEqual(elements.first { $0["id"] as? UInt32 == 2 }?["name"] as? String, "Total 12")
        XCTAssertEqual(elements.first { $0["id"] as? UInt32 == 1 }?["name"] as? String, "Total 12 in cash")
    }

    func testLabelledByReadsVisibleTargetsAndIncludesAllWordsOfHiddenTargets() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "props": ["id": "sum"]],
            ["op": "create", "id": 2, "kind": "button", "props": ["accessibilityLabelledBy": "sum"]],
            ["op": "create", "id": 3, "kind": "button", "props": ["accessibilityLabelledBy": "amount", "accessibilityDescribedBy": "sum"]],
            ["op": "roots", "ids": [1, 2, 3]],
        ]))
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":[{"id":11,"parent":1,"paint":true,"props":{"text":"Total "}},{"id":12,"parent":1,"paint":false,"props":{"id":"amount"}},{"id":13,"parent":12,"paint":true,"props":{"text":"(approx.)","accessibilityElementsHidden":"true"}},{"id":14,"parent":12,"paint":true,"props":{"text":"12"}},{"id":15,"parent":12,"paint":true,"props":{"text":"￼","inlineBox":"12 12 0 0","inlineBoxHidden":"true","accessibilityLabel":" in cash"}},{"id":16,"parent":1,"paint":true,"props":{"text":" today"},"style":{"visibility":"hidden"}}]}]}"#))
        let whole = try XCTUnwrap(p.views[2])
        let run = try XCTUnwrap(p.views[3])
        XCTAssertEqual(whole.authoredLabel, "Total 12")
        XCTAssertEqual(run.authoredLabel, "12")
        XCTAssertEqual(run.accessibleDescription, "Total 12")
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityElementsHidden": "true"]]]))
        XCTAssertEqual(whole.authoredLabel, "Total (approx.)12 in cash today")
        XCTAssertEqual(run.authoredLabel, "(approx.)12 in cash")

        p.apply(wire(#"{"ops":[{"op":"props","id":1,"clear":["accessibilityElementsHidden"]},{"op":"style","id":1,"style":{"visibility":"hidden"}},{"op":"paragraph","id":1,"runs":[{"id":11,"parent":1,"paint":true,"props":{"text":"Tax included"},"style":{"visibility":"hidden"}}]}]}"#))
        XCTAssertEqual(whole.authoredLabel, "Tax included")
    }

    func testLiveRegionTracksTheSpokenWords() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "props": ["accessibilityRole": "status"]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 40],
            paragraphWithHiddenRun(1, before: "Total ", hidden: "(approx.)", after: "12"),
        ]))
        let status = try XCTUnwrap(p.views[1])
        XCTAssertEqual(status.liveText, "Total 12")
        #if !os(macOS)
        var announcements: [String] = []
        let post = Presenter.postAnnouncement
        Presenter.postAnnouncement = { announcements.append($0.string) }
        defer { Presenter.postAnnouncement = post }
        #endif
        p.apply(wireBatch([paragraphWithHiddenRun(1, before: "Total ", hidden: "(approx.)", after: "13")]))
        XCTAssertEqual(status.liveText, "Total 13")
        #if os(macOS)
        let children = try XCTUnwrap(status.textAccessibilityChildren() as? [NSAccessibilityElement])
        XCTAssertEqual(children.map { $0.accessibilityLabel() }, ["Total 13"])
        #else
        XCTAssertEqual(announcements, ["Total 13"])
        #endif
    }

    func testATabFaceKeepsTheHiddenRunInItsTitle() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "button", "props": ["accessibilityRole": "tab"]],
            ["op": "create", "id": 2, "kind": "text"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            paragraphWithHiddenRun(2, before: "Inbox", hidden: " (new)", after: ""),
        ]))
        XCTAssertEqual(TabFace(try XCTUnwrap(p.views[1])).title, "Inbox (new)")
    }

    func testAVisibleInlineSpanOfAHiddenParagraphStaysExposed() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "style": ["font_size": 18]],
            ["op": "create", "id": 4, "kind": "text", "props": ["text": "Gone"], "style": ["font_size": 18, "visibility": "hidden"]],
            ["op": "roots", "ids": [1, 4]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 40.0],
            ["op": "frame", "id": 4, "x": 0.0, "y": 50.0, "w": 300.0, "h": 40.0],
        ]))
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":[{"id":2,"parent":1,"paint":true,"props":{"text":"Secret"},"style":{"font_size":18,"visibility":"hidden"}},{"id":3,"parent":1,"paint":true,"props":{"text":"Shown"},"style":{"font_size":18,"visibility":"visible"}}]}]}"#))
        let node = try XCTUnwrap(p.views[1])
        p.apply(wireBatch([["op": "style", "id": 1, "style": ["font_size": 18, "visibility": "hidden"]]]))
        XCTAssertTrue(node.accessibilityVisible, "the visible run stays in the tree")
        XCTAssertTrue(exposed(node))
        XCTAssertEqual(label(node), "Shown")
        XCTAssertFalse(node.spokenContent.contains("Secret"))
        XCTAssertTrue(node.paragraphText.contains("Secret"), "selection still reads the source")
        let gone = try XCTUnwrap(p.views[4])
        XCTAssertFalse(gone.accessibilityVisible, "a fully hidden paragraph stays out")
        XCTAssertFalse(exposed(gone))
    }

    func testHiddenInteractiveRunsAreNotAccessibilityChildren() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "style": ["font_size": 18, "visibility": "hidden"]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 40.0],
        ]))
        let quiet = #"{"id":4,"parent":1,"paint":true,"props":{"text":"Quiet","href":"/quiet","accessibilityElementsHidden":"true"},"style":{"font_size":18,"visibility":"visible"}}"#
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":[{"id":2,"parent":1,"paint":true,"props":{"text":"Secret","href":"/secret"},"style":{"font_size":18,"visibility":"hidden"}},{"id":3,"parent":1,"paint":true,"props":{"text":"Shown","href":"/shown"},"style":{"font_size":18,"visibility":"visible"}},"# + quiet
            + #",{"id":5,"parent":1,"paint":false,"props":{"accessibilityElementsHidden":"true"},"style":{"font_size":18,"visibility":"visible"}},{"id":6,"parent":5,"paint":true,"props":{"text":"Inside","href":"/inside"},"style":{"font_size":18,"visibility":"visible"}}]}]}"#))
        let node = try XCTUnwrap(p.views[1])
        let links = (node.textAccessibilityChildren() ?? []).compactMap { ($0 as? InspectionOwned)?.inspectionViewId }.filter { $0 != node.id }
        XCTAssertEqual(links, [3], "not the link `visibility` hides, nor the two `aria-hidden` takes out")
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":["# + quiet + "]}]}"))
        XCTAssertNil(node.textAccessibilityChildren())
        XCTAssertTrue(exposed(node), "its one link out, the paragraph is the element")
    }

    func testAVisibleLinkOmitsHiddenTextInsideItsRange() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "text", "style": ["font_size": 18]],
            ["op": "roots", "ids": [1]], ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 40]
        ]))
        p.apply(wire(#"{"ops":[{"op":"paragraph","id":1,"runs":[{"id":2,"parent":1,"paint":false,"props":{"href":"/link"},"style":{"font_size":18}},{"id":3,"parent":2,"paint":true,"props":{"text":"Shown"},"style":{"font_size":18}},{"id":4,"parent":2,"paint":true,"props":{"text":"Secret"},"style":{"font_size":18,"visibility":"hidden"}}]}]}"#))
        let labels = (p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]] ?? []).compactMap { $0["name"] as? String }
        XCTAssertTrue(labels.contains("Shown"))
        XCTAssertFalse(labels.contains { $0.contains("Secret") })
    }

    func testInlineLinkARIAUnavailabilityAndAncestorState() throws {
        let p = presenter()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["accessibilityRole": "group", "accessibilityDisabled": "true"]],
            ["op": "create", "id": 2, "kind": "text", "style": ["font_size": 18]],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 300.0, "h": 40.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 300.0, "h": 40.0],
        ]))
        func paragraph(_ disabled: String?) {
            let state = disabled.map { ",\"accessibilityDisabled\":\"\($0)\"" } ?? ""
            p.apply(wire(#"{"ops":[{"op":"paragraph","id":2,"runs":[{"id":3,"parent":2,"paint":true,"props":{"text":"Updates","href":"/updates""# + state + #"},"style":{"font_size":18}}]}]}"#))
        }
        func unavailable() throws -> Bool {
            let node = try XCTUnwrap(p.views[2])
            let link = try XCTUnwrap((node.textAccessibilityChildren() ?? []).first { ($0 as? InspectionOwned)?.inspectionViewId == 3 })
            #if os(macOS)
            return (link as? NSAccessibilityElement)?.accessibilityAttributeValue(.enabled) as? Bool == false
            #else
            return (link as? UIAccessibilityElement)?.accessibilityTraits.contains(.notEnabled) == true
            #endif
        }
        paragraph(nil)
        XCTAssertTrue(try unavailable(), "a disabled ancestor reaches the inline link")
        paragraph("false")
        XCTAssertFalse(try unavailable(), "the run's explicit false overrides its ancestor")
        paragraph("true")
        XCTAssertTrue(try unavailable(), "the run's own state reaches its exposed element")
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityDisabled": "false"]]]))
        XCTAssertTrue(try unavailable(), "the run's own true survives clearing the ancestor")
        paragraph(nil)
        XCTAssertFalse(try unavailable(), "clearing the run and ancestor restores the link")
    }
}
