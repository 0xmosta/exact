// @ref LLP 1094.002 D5, D6 — AppKit spring loading where views overlap and sessions end, and the agent's drop over
// an editor that is not editable.
#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

final class SpringLoadMacTests: XCTestCase {
    private var fixtures: [TableFixture] = []

    override func tearDown() {
        fixtures.forEach { $0.close() }
        fixtures = []
        SpringLoadMac.reset()
        super.tearDown()
    }

    private func fixture(_ source: String) throws -> TableFixture {
        let made = try TableFixture(count: 1, size: CGSize(width: 480, height: 320), table: true, source: source)
        fixtures.append(made)
        return made
    }

    private func slot(_ session: ExactSession, _ name: String) throws -> Any? {
        let state = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(session.agent(#"{"op":"state"}"#).utf8)) as? [String: Any])
        return (state["slots"] as? [String: Any])?[name]
    }

    private func node(_ presenter: Presenter, _ testId: String) throws -> NodeView {
        try XCTUnwrap(presenter.views.values.first { $0.props["testId"] == testId }, "missing \(testId)")
    }

    private func words(at point: NSPoint, in window: NSWindow, sequence: Int) -> MockDraggingInfo {
        let board = NSPasteboard(name: .init("exact-spring-\(UUID().uuidString)"))
        board.clearContents()
        let item = NSPasteboardItem()
        item.setString("words", forType: .string)
        board.writeObjects([item])
        return MockDraggingInfo(board: board, location: point, window: window, sequence: sequence)
    }

    private static let springRow = """
    component App
      state opened = 0
      action open
        opened = opened + 1
      view
        column width="100%" height="100%"
          list virtualized=true estimated-item-height=56 flex=1 width="100%" testId="rows"
            for r in [0] key=`k${r}`
              button press=open springload=true testId="row-0" height=56 width="100%"
                text "Row"
          box testId="cover" position="absolute" top=0 left=0 width=240 height=56 background-color="-exact-fill"

    """

    func testARowAViewCoversDoesNotSpringWhereItIsCovered() throws {
        let rows = try fixture(Self.springRow)
        let clip = try XCTUnwrap(rows.clip as? DropClipView)
        let cover = try node(rows.presenter, "cover")
        let row = rows.table.convert(rows.table.rect(ofRow: 0), to: nil)
        let covered = cover.convert(NSPoint(x: cover.bounds.midX, y: cover.bounds.midY), to: nil)
        XCTAssertTrue(row.contains(covered), "the cover lies over the row")
        XCTAssertEqual(clip.springLoadingEntered(words(at: covered, in: rows.window, sequence: 70)), [], "the covered half finds no row")
        let exposed = words(at: NSPoint(x: row.maxX - 40, y: row.midY), in: rows.window, sequence: 71)
        XCTAssertEqual(clip.springLoadingEntered(exposed), .enabled)
        clip.springLoadingActivated(true, draggingInfo: exposed)
        rows.settle()
        XCTAssertEqual(try slot(rows.session, "opened") as? Int, 1, "the exposed half presses the row once")
    }

    func testASessionThatEndsLeavesAnotherWindowsSpringArmed() throws {
        let a = try fixture(Self.springRow), b = try fixture(Self.springRow)
        let clip = try XCTUnwrap(a.clip as? DropClipView)
        let row = a.table.convert(a.table.rect(ofRow: 0), to: nil)
        let held = words(at: NSPoint(x: row.maxX - 40, y: row.midY), in: a.window, sequence: 72)
        XCTAssertEqual(clip.springLoadingEntered(held), .enabled)
        b.close()
        fixtures.removeAll { $0 === b }
        clip.springLoadingActivated(true, draggingInfo: held)
        a.settle()
        XCTAssertEqual(try slot(a.session, "opened") as? Int, 1, "the other window's end left this spring armed")
        let again = words(at: NSPoint(x: row.maxX - 40, y: row.midY), in: a.window, sequence: 73)
        XCTAssertEqual(clip.springLoadingEntered(again), .enabled)
        SpringLoadMac.reset(of: a.presenter)
        clip.springLoadingActivated(true, draggingInfo: again)
        a.settle()
        XCTAssertEqual(try slot(a.session, "opened") as? Int, 1, "its own session's reset ends it")
    }

    func testTheAgentDropsTextOverAnEditorThatIsNotEditableOnItsContainer() throws {
        let page = try fixture("""
        component App
          state drops = 0
          state locked = true
          action took(e: DragEvent)
            drops = drops + 1
          view
            column width="100%" height="100%"
              list virtualized=true estimated-item-height=56 height=56 width="100%" testId="rows"
                for r in [0] key=`k${r}`
                  text "Row" height=56
              box testId="zone" drop=took dropAccept="text/plain" width=300 height=120
                textarea testId="ta" value="keep" readonly=locked width=200 height=60

        """)
        let agent = Agent(session: page.session)
        let editor = try node(page.presenter, "ta")
        let readOnly = agent.tap(["id": Int(editor.id), "drop": [] as [String], "text": "words"])
        XCTAssertNil(readOnly["error"], "\(readOnly)")
        XCTAssertEqual(try slot(page.session, "drops") as? Int, 1, "the container takes text over an editor that is not editable")
        try XCTUnwrap(editor.textArea).isEditable = true
        let editable = agent.tap(["id": Int(editor.id), "drop": [] as [String], "text": "words"])
        XCTAssertNotNil(editable["error"], "an editable editor inserts the text itself: \(editable)")
        XCTAssertEqual(try slot(page.session, "drops") as? Int, 1)
    }
}
#endif
