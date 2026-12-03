#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// A header search's keyboard and editor through focus changes, route covers, and app writes to its value.
final class SearchKeyboardIOSTests: XCTestCase {
    private var session: ExactSession?
    private var window: UIWindow?

    override func tearDown() {
        session?.destroy(); session = nil
        window?.isHidden = true; window = nil
        super.tearDown()
    }

    /// UIKit makes a bar's search field the first responder again as the pop shows its route only when the field was
    /// editing as the push covered it (measured on the Duo's toolbar search). The host ends the editing before the
    /// push, so Back leaves the field as the person left it: the search open with its text, the keyboard down.
    func testBackToAnOpenSearchKeepsTheKeyboardDown() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents a search in a transition only in a window a scene holds") }
        let (session, nav, search) = try openSearch()
        let home = try XCTUnwrap(nav.topViewController), field = search.searchBar.searchTextField
        field.insertText("a")
        // As a result opened from the search does
        session.presenter.press(try node(session, "detail").id)
        let agent = Agent(session: session)
        waitFor("the detail shows") { nav.topViewController !== home }
        waitFor("the push settles") { !agent.nativeInFlight() }
        XCTAssertFalse(field.isFirstResponder)
        nav.popViewController(animated: true)
        waitFor("the search's route shows again") { nav.topViewController === home }
        waitFor("the pop settles") { !agent.nativeInFlight() }
        XCTAssertFalse(field.isFirstResponder, "the keyboard stays down")
        XCTAssertTrue(search.isActive, "the search stays open")
        XCTAssertEqual(search.searchBar.text, "a")
        session.presenter.focusElement(["keyboard-search"])
        XCTAssertTrue(field.isFirstResponder, "the field focuses again")
    }

    /// An empty field that resigns leaves the search open, as UIKit leaves a hand-built one.
    func testAnEmptySearchStaysOpenAsEditingEnds() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents a search in a transition only in a window a scene holds") }
        let (_, _, search) = try openSearch()
        let field = search.searchBar.searchTextField
        XCTAssertEqual(search.searchBar.text, "")
        XCTAssertTrue(field.resignFirstResponder())
        // The turn on which the host reads the end of editing (`HeaderSearch.searchBarTextDidEndEditing`)
        waitForMainQueue("the host handles the end of editing")
        XCTAssertTrue(search.isActive, "the empty search stays open")
    }

    func testPreventedDismissalAndHostCloseKeepTheQuery() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents a search in a transition only in a window a scene holds") }
        let (session, nav, search) = try openSearch()
        let input = try node(session, "header-search")
        let projection = try XCTUnwrap((nav.topViewController as? RouteController)?.search)
        projection.bindEditor().insertText("keep it")
        waitFor("the app hears the first query") { input.props["value"] == "keep it" }
        search.isActive = false
        waitFor("UIKit settles the prevented dismissal") { !projection.dismissing }
        XCTAssertEqual(input.props["value"], "keep it")
        XCTAssertEqual(search.searchBar.text, "keep it")
        session.presenter.focusElement(["keyboard-search"])
        waitFor("the field reopens") { projection.bindEditor().isFirstResponder }
        waitFor("the reopened search settles") { !projection.presenting }
        XCTAssertEqual(search.searchBar.text, "keep it")

        projection.bindEditor().selectAll(nil)
        projection.bindEditor().insertText("abc")
        waitFor("the app hears the new query") { input.props["value"] == "abc" }
        projection.close()
        waitFor("UIKit settles the host's close") { !projection.dismissing }
        XCTAssertEqual(input.props["value"], "abc")
        XCTAssertEqual(search.searchBar.text, "abc")
    }

    func testSearchClearanceUsesOnlyTheResidualOverlapInEachPort() {
        let sidebar = CGRect(x: 0, y: 50, width: 300, height: 550)
        let detail = CGRect(x: 300, y: 50, width: 500, height: 550)
        let fitted = CGRect(x: 0, y: 50, width: 300, height: 310)
        let keys = CGRect(x: 0, y: 400, width: 800, height: 250)
        let bar = CGRect(x: 100, y: 360, width: 450, height: 80)
        let docked = SearchClearance.Occupancy(keyboard: keys, docked: true, bar: bar)
        let resized = CGRect(x: 0, y: 50, width: 300, height: 350)
        XCTAssertEqual(docked.contentBlock(sidebar, policy: "resizes-content", ignoringKeyboard: false), resized)
        XCTAssertEqual(docked.bottomDepth(in: resized), 40, "only the bar remains after the viewport resizes")
        XCTAssertEqual(docked.contentBlock(sidebar, policy: "resizes-content", ignoringKeyboard: true), sidebar)
        for policy in ["resizes-visual", "overlays-content"] {
            XCTAssertEqual(docked.contentBlock(sidebar, policy: policy, ignoringKeyboard: false), sidebar)
        }
        XCTAssertEqual(docked.bottomDepth(in: sidebar), 240)
        XCTAssertEqual(docked.bottomDepth(in: detail), 240)
        XCTAssertEqual(docked.bottomDepth(in: fitted), 0, "UIKit already fitted this viewport")
        XCTAssertEqual(docked.bottomDepth(in: CGRect(x: 600, y: 50, width: 200, height: 550)), 200, "the bar does not reach this column")
        let floating = SearchClearance.Occupancy(keyboard: CGRect(x: 410, y: 270, width: 180, height: 150))
        XCTAssertEqual(floating.contentBlock(detail, policy: "resizes-content", ignoringKeyboard: false), detail)
        XCTAssertEqual(floating.bottomDepth(in: detail), 0, "an interior keyboard rectangle adds no bottom inset")
        XCTAssertNil(floating.floatingKeyboard(in: sidebar))
        XCTAssertEqual(floating.floatingKeyboard(in: detail), floating.keyboard)
        let straddling = SearchClearance.Occupancy(keyboard: CGRect(x: 240, y: 270, width: 180, height: 150))
        XCTAssertEqual(straddling.floatingKeyboard(in: sidebar), CGRect(x: 240, y: 270, width: 60, height: 150))
        XCTAssertEqual(straddling.floatingKeyboard(in: detail), CGRect(x: 300, y: 270, width: 120, height: 150))
        XCTAssertEqual(SearchClearance.Occupancy().bottomDepth(in: sidebar), 0, "the dismissed guide adds no clearance")

        let presenter = Presenter()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 800, height: 650))
        let view = UIView(frame: window.bounds)
        window.addSubview(view)
        let root = NodeView(id: 1, kind: "scroll", presenter: presenter)
        root.frame = sidebar
        root.style["overflow_y"] = .string("scroll")
        view.addSubview(root)
        let scroll = ScrollView(frame: root.bounds)
        scroll.contentInsetAdjustmentBehavior = .never
        root.scroll = scroll
        root.addSubview(scroll)

        let nested = NodeView(id: 2, kind: "scroll", presenter: presenter)
        nested.frame = root.bounds
        nested.style["overflow_y"] = .string("scroll")
        root.container.addSubview(nested)
        let inner = ScrollView(frame: nested.bounds)
        inner.contentInsetAdjustmentBehavior = .never
        inner.contentInset.bottom = 12
        nested.scroll = inner
        nested.addSubview(inner)
        XCTAssertEqual(inner.convert(inner.bounds, to: view).maxY, sidebar.maxY)

        let clearance = SearchClearance()
        _ = clearance.fit(root, in: view, allocation: sidebar, occupancy: docked, policy: "resizes-visual", enabled: true)
        XCTAssertEqual(scroll.contentInset.bottom, 240, "the outer port clears the keyboard and the bar above it")
        XCTAssertEqual(inner.contentInset.bottom, 12, "the nested port keeps its own inset")
        root.props["keyboardAvoidance"] = "none"
        _ = clearance.fit(root, in: view, allocation: sidebar, occupancy: docked, policy: "resizes-visual", enabled: true)
        XCTAssertEqual(scroll.contentInset.bottom, 200, "the opt-out removes only the bar's clearance")
        _ = clearance.fit(root, in: view, allocation: sidebar, occupancy: docked, policy: "overlays-content", enabled: true)
        XCTAssertEqual(scroll.contentInset.bottom, 0, "overlays-content releases the inset with the keyboard still present")
    }

    /// A bar's search field shows its bound `value` once its own `input` action assigns what the value reads, the
    /// text it had included, and otherwise keeps what the person typed, also after another field takes the focus
    /// (docs/contract-grammar.md, "leave the draft visible"). A value written over marked text waits for the
    /// composition's end.
    func testSearchKeepsItsDraftUntilTheAppWritesTheValue() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()

        XCTAssertEqual(draft.bar.text, "A")
        typeSearch("xyz", in: draft)
        XCTAssertEqual(draft.bar.text, "xyz")
        typeNote("q", in: draft)
        XCTAssertEqual(draft.input.props["value"], "A")
        XCTAssertEqual(draft.bar.text, "xyz", "changing focus keeps the unassigned draft")

        for _ in 0..<2 {
            typeSearch("same", in: draft)
            XCTAssertEqual(draft.bar.text, "A", "assigning the old value replaces the draft at once")
        }
        typeSearch("upper", in: draft)
        XCTAssertEqual(draft.bar.text, "UPPER")

        typeSearch("", in: draft)
        XCTAssertEqual(draft.bar.text, "")
        typeNote("r", in: draft)
        XCTAssertEqual(draft.input.props["value"], "UPPER")
        XCTAssertEqual(draft.bar.text, "", "changing focus keeps a field the reader cleared empty")

        typeSearch("none", in: draft)
        XCTAssertEqual(draft.input.props["value"], "")
        XCTAssertEqual(draft.bar.text, "", "the app can assign an empty value")

        let editor = draft.editor
        editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0))
        XCTAssertNotNil(editor.markedTextRange)
        draft.session.presenter.apply(wireBatch([["op": "props", "id": draft.input.id, "set": ["value": ""]]]))
        XCTAssertNotNil(editor.markedTextRange)
        XCTAssertEqual(draft.bar.text, "に", "a same-value patch leaves marked text in place")
        editor.unmarkText()
        waitFor("the held value clears the bar once the composition ends") { draft.bar.text == "" }
        XCTAssertTrue(editor.isFirstResponder)
    }

    /// An action that echoes marked text leaves the bar nothing to show. Once the text is committed as it stands,
    /// which UIKit reports with no editing change, the next draft the action does not assign stays.
    func testEchoedCompositionKeepsTheNextUnassignedDraft() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        present(draft)
        let editor = draft.editor
        XCTAssertTrue(editor.becomeFirstResponder())
        waitForPresentation(draft)
        let end = editor.endOfDocument
        editor.selectedTextRange = editor.textRange(from: end, to: end)
        editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0))
        waitFor("the app echoes marked text") { draft.input.props["value"] == "Aに" }
        XCTAssertNotNil(editor.markedTextRange)
        let edits = draft.slot("edits") as? Int
        editor.unmarkText()
        XCTAssertNil(editor.markedTextRange)
        XCTAssertEqual(draft.slot("edits") as? Int, edits)
        editor.insertText("x")
        waitFor("the app hears the next draft") { draft.slot("heard") as? String == "Aにx" }
        typeNote("q", in: draft)
        XCTAssertEqual(draft.input.props["value"], "Aに")
        XCTAssertEqual(draft.bar.text, "Aにx")
    }

    /// A change to the binding from elsewhere shows over a draft, in a bar that is not editing too.
    func testLaterBindingChangeReplacesTheUnfocusedDraft() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        typeNote("q", in: draft)
        XCTAssertEqual(draft.bar.text, "xyz")
        draft.session.presenter.press(try node(draft.session, "assign").id)
        waitFor("the app changes the binding") { draft.input.props["value"] == "B" }
        XCTAssertEqual(draft.bar.text, "B")
        XCTAssertFalse(draft.editor.isFirstResponder)
    }

    /// The host's own close keeps the text the bar showed, a draft included, and typing goes on reaching the app.
    func testHostCloseKeepsTheDraft() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        XCTAssertTrue(draft.search.controller.isActive)
        draft.search.close()
        waitForDismissal(draft)
        XCTAssertEqual(draft.input.props["value"], "A")
        XCTAssertEqual(draft.bar.text, "xyz")
        typeSearch("xy", in: draft)
        typeSearch("xyz", in: draft)
    }

    /// A draft over an empty `value` keeps the field from hiding as the content scrolls.
    func testHostCloseKeepsADraftOverAnEmptyBindingVisibleWhenScrolling() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        let item = try XCTUnwrap(draft.search.item)
        typeSearch("none", in: draft)
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        draft.search.close()
        waitForDismissal(draft)
        XCTAssertEqual(draft.input.props["value"], "")
        XCTAssertEqual(draft.bar.text, "xyz")
        XCTAssertFalse(item.hidesSearchBarWhenScrolling)
        draft.session.presenter.apply(wireBatch([["op": "props", "id": draft.input.id, "set": ["value": ""]]]))
        XCTAssertEqual(draft.bar.text, "")
        XCTAssertTrue(item.hidesSearchBarWhenScrolling, "the app's write of the empty value lets the field hide again")
    }

    /// A reopening that supersedes the host's close puts back the draft UIKit emptied for that close.
    func testReopenPutsBackTheDraftOfTheCloseItSupersedes() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        draft.search.close()
        XCTAssertTrue(draft.search.dismissing)
        XCTAssertEqual(draft.bar.text, "", "UIKit empties the bar as the close begins")
        draft.search.willPresentSearchController(draft.search.controller)
        XCTAssertEqual(draft.bar.text, "xyz")
    }

    /// The host's close shows a value the app wrote while the close was in flight, not the draft the bar held.
    func testHostCloseShowsTheValueWrittenDuringIt() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        XCTAssertTrue(draft.search.controller.isActive)
        draft.search.close()
        XCTAssertTrue(draft.search.dismissing, "the write lands while the close is in flight")
        draft.session.presenter.press(try node(draft.session, "assign").id)
        XCTAssertEqual(draft.input.props["value"], "B")
        waitForDismissal(draft)
        XCTAssertEqual(draft.bar.text, "B")
    }

    /// The host's close shows the value the app wrote over marked text instead of restoring the composed draft.
    func testHostCloseShowsTheValueHeldOverMarkedText() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        try holdValueOverMarkedText(in: draft)
        XCTAssertTrue(draft.search.controller.isActive)
        draft.search.close()
        waitForDismissal(draft)
        XCTAssertEqual(draft.bar.text, "B")
    }

    /// A person's close empties the bar and tells the app. An `input` action that then assigns the value it had
    /// shows it once the close ends.
    func testDismissalShowsTheValueWrittenDuringTheClose() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        XCTAssertTrue(draft.search.controller.isActive)
        draft.session.presenter.press(try node(draft.session, "keep").id)
        draft.search.controller.isActive = false
        waitForDismissal(draft)
        XCTAssertEqual(draft.slot("heard") as? String, "")
        XCTAssertEqual(draft.input.props["value"], "A")
        XCTAssertEqual(draft.bar.text, "A")
    }

    /// A person's close empties the bar over a value the app wrote before it, which the bar owed over marked text.
    func testDismissalEmptiesTheBarOverAValueHeldOverMarkedText() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        try holdValueOverMarkedText(in: draft)
        draft.search.controller.isActive = false
        waitForDismissal(draft)
        XCTAssertEqual(draft.slot("heard") as? String, "")
        XCTAssertEqual(draft.input.props["value"], "B")
        XCTAssertEqual(draft.bar.text, "")
    }

    /// A person's close leaves the bar empty if the app hears the clear without assigning the value.
    func testDismissalWithoutAWriteLeavesTheBarEmpty() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        XCTAssertTrue(draft.search.controller.isActive)
        draft.search.controller.isActive = false
        waitForDismissal(draft)
        XCTAssertEqual(draft.slot("heard") as? String, "")
        XCTAssertEqual(draft.input.props["value"], "A")
        XCTAssertEqual(draft.bar.text, "")
    }

    /// When a reopen supersedes a close, the value written during the close shows before the person edits again.
    func testReopenShowsTheValueWrittenDuringTheClose() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        let controller = draft.search.controller
        draft.search.willDismissSearchController(controller)
        XCTAssertTrue(draft.search.dismissing)
        draft.session.presenter.press(try node(draft.session, "assign").id)
        waitFor("the app writes during the close") { draft.input.props["value"] == "B" }
        XCTAssertNotEqual(draft.bar.text, "B")
        draft.search.willPresentSearchController(controller)
        XCTAssertEqual(draft.bar.text, "B")
    }

    /// The app's write of the text the bar shows over its marked text ends a hold: the value owed before it does not
    /// come back when the composition ends, and the next draft the action does not assign stays.
    func testAWriteOfTheMarkedTextEndsTheHold() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        try holdValueOverMarkedText(in: draft)
        draft.session.presenter.apply(wireBatch([["op": "props", "id": draft.input.id, "set": ["value": "xyzに"]]]))
        XCTAssertNotNil(draft.editor.markedTextRange)
        draft.editor.unmarkText()
        draft.editor.insertText("x")
        waitFor("the app hears the next draft") { draft.slot("heard") as? String == "xyzにx" }
        waitForMainQueue()
        XCTAssertEqual(draft.bar.text, "xyzにx")
    }

    /// A projection that matches the bar's marked text does not drop a value owed through the composition.
    func testMatchingProjectionKeepsTheHeldValue() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("", in: draft)
        waitForPresentation(draft)
        let editor = draft.editor
        let caret = NSRange(location: 1, length: 0)
        editor.setMarkedText("に", selectedRange: caret)
        draft.session.presenter.press(try node(draft.session, "assign").id)
        waitFor("the app writes over marked text") { draft.input.props["value"] == "B" }
        XCTAssertEqual(draft.bar.text, "に")
        editor.setMarkedText("B", selectedRange: caret)
        XCTAssertEqual(draft.bar.text, "B")
        XCTAssertNotNil(editor.markedTextRange)
        draft.search.setValue("B")
        editor.setMarkedText("Bx", selectedRange: NSRange(location: 2, length: 0))
        XCTAssertEqual(draft.bar.text, "Bx")
        editor.unmarkText()
        waitFor("the held value shows once the composition ends") { draft.bar.text == "B" }
    }

    /// A script's replacement drops a value held over marked text, with or without a native undo step.
    func testScriptReplacementSupersedesAValueHeldOverMarkedText() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        try holdValueOverMarkedText(in: draft)
        draft.input.replaceFieldValue("script")
        draft.editor.unmarkText()
        waitForMainQueue()
        XCTAssertNil(draft.editor.markedTextRange)
        XCTAssertEqual(draft.bar.text, "script")

        typeSearch("same", in: draft)
        try holdValueOverMarkedText(in: draft)
        draft.editor.unmarkText()
        draft.input.replaceFieldRange("script", selecting: FieldSelection(start: 6, end: 6),
                                      fields: draft.session.presenter.fieldSelections)
        XCTAssertTrue(draft.editor.undoManager?.canUndo == true)
        waitForMainQueue()
        XCTAssertEqual(draft.bar.text, "script")
    }

    /// An edit that ends a composition tells the app its text, then the bar shows the value it owed over the marked
    /// text, in the same turn.
    func testCompositionEditReportsTheTextThenShowsTheHeldValue() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        try holdValueOverMarkedText(in: draft)
        draft.editor.insertText("日")
        XCTAssertNil(draft.editor.markedTextRange)
        XCTAssertEqual(draft.slot("heard") as? String, "xyz日")
        XCTAssertEqual(draft.bar.text, "B", "the held value shows in the edit's turn")
    }

    /// The bar takes a value that differs from its text only in UTF-16 units (é, and e with U+0301), as a page
    /// field does.
    func testValueWriteDistinguishesCanonicallyEquivalentText() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a scene's window") }
        let draft = try draftSearch()
        typeSearch("\u{e9}", in: draft)
        let query = "e\u{301}"
        draft.session.presenter.apply(wireBatch([["op": "props", "id": draft.input.id, "set": ["value": query]]]))
        XCTAssertEqual(Array((draft.bar.text ?? "").utf16), Array(query.utf16))
    }

    private struct DraftSearch {
        let session: ExactSession
        let search: HeaderSearch
        let input: NodeView
        let note: NodeView
        var bar: UISearchBar { search.controller.searchBar }
        var editor: UISearchTextField { search.bindEditor() }

        func slot(_ name: String) -> Any? {
            let json = try? JSONSerialization.jsonObject(with: Data(session.agent(#"{"op":"state"}"#).utf8)) as? [String: Any]
            return (json?["slots"] as? [String: Any])?[name] ?? json?[name]
        }
    }

    private func draftSearch() throws -> DraftSearch {
        let session = try fixture(plan: try fixturePlan("HEADER_SEARCH_DRAFT"))
        let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
        let search = try XCTUnwrap((nav.topViewController as? RouteController)?.search)
        return try DraftSearch(session: session, search: search, input: node(session, "search"), note: node(session, "note"))
    }

    private func type(_ text: String, in node: NodeView, of draft: DraftSearch) {
        waitFor("typing is not held") { !draft.session.presenter.navigation.holdsAgentTargets }
        let reply = Agent(session: draft.session).type(["id": Int(node.id), "text": text])
        XCTAssertNil(reply["error"], "\(reply)")
    }

    /// Opens the search. Where UIKit shows it as a button (the closed iPhone Duo's toolbar), the field takes typing
    /// only once the search is open, and UIKit may make a new one for it.
    private func present(_ draft: DraftSearch) {
        guard !draft.search.controller.isActive else { return }
        draft.search.controller.isActive = true
        waitForPresentation(draft)
    }

    private func typeSearch(_ text: String, in draft: DraftSearch) {
        present(draft)
        let before = draft.slot("edits") as? Int
        type(text, in: draft.input, of: draft)
        waitFor("the search input action runs for \(text.debugDescription)") {
            draft.slot("edits") as? Int != before && draft.slot("heard") as? String == text
        }
        XCTAssertTrue(draft.editor.isFirstResponder)
    }

    private func waitForPresentation(_ draft: DraftSearch) {
        waitFor("the search presentation settles") { !draft.search.presenting && draft.search.controller.transitionCoordinator == nil }
    }

    private func waitForDismissal(_ draft: DraftSearch) {
        let controller = draft.search.controller
        waitFor("the search dismissal settles") { !controller.isActive && !draft.search.dismissing && controller.transitionCoordinator == nil }
    }

    private func typeNote(_ text: String, in draft: DraftSearch) {
        // Before search presents, UIKit can still give first responder back to the bar.
        waitForPresentation(draft)
        type(text, in: draft.note, of: draft)
        waitFor("the note receives its edit") { draft.note.props["value"] == text }
        waitForMainQueue("the search handles its end of editing")
        XCTAssertTrue(draft.note.field?.isFirstResponder == true)
        XCTAssertFalse(draft.editor.isFirstResponder)
    }

    private func holdValueOverMarkedText(in draft: DraftSearch) throws {
        typeSearch("xyz", in: draft)
        waitForPresentation(draft)
        draft.editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0))
        draft.session.presenter.press(try node(draft.session, "assign").id)
        waitFor("the app writes over marked text") { draft.input.props["value"] == "B" }
        XCTAssertEqual(draft.bar.text, "xyzに")
        XCTAssertNotNil(draft.editor.markedTextRange)
    }

    /// The fixture's home route with its header's search open and its field editing.
    private func openSearch() throws -> (ExactSession, UINavigationController, UISearchController) {
        let session = try fixture()
        let nav = try XCTUnwrap(session.presenter.navigationHost.primaryNavigation)
        let search = try XCTUnwrap(nav.topViewController?.navigationItem.searchController)
        try node(session, "header-search").props["id"] = "keyboard-search"
        session.presenter.focusElement(["keyboard-search"])
        waitFor("the field begins editing") { search.searchBar.searchTextField.isFirstResponder }
        waitFor("the search presentation settles") { search.transitionCoordinator == nil }
        return (session, nav, search)
    }

    private func fixture(plan: Data? = nil) throws -> ExactSession {
        let plan = try plan ?? Data(contentsOf: URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_FIXTURE_PLAN"])))
        let session = ExactApp.shared.makeSession(label: "search-keyboard")
        self.session = session
        let view = ExactView(session: session), host = UIViewController()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: plan, size: window.bounds.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        waitFor("the fixture's route") { session.presenter.navigationHost.primaryNavigation?.topViewController is RouteController }
        return session
    }

    private func node(_ session: ExactSession, _ testId: String) throws -> NodeView {
        try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == testId }, testId)
    }

}
#endif
