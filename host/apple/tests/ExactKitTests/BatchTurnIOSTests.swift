#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// UIKit applies every batch in the turn it arrives, as UIKit applies a change
/// to its own views: a batch large enough for the Mac to stage shows whole
/// when `apply` returns (LLP 1072 T13, §3.5).
final class BatchTurnIOSTests: XCTestCase {
    private var session: ExactSession?
    private var window: UIWindow?
    override func tearDown() { session?.destroy(); session = nil; window?.isHidden = true; window = nil; super.tearDown() }

    func testABatchTheMacWouldStageShowsWholeWhenApplyReturns() throws {
        let session = ExactApp.shared.makeSession(label: "batch-turn")
        self.session = session
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        self.window = window
        session.presenter.viewport.frame = window.bounds
        window.addSubview(session.presenter.viewport)
        window.makeKeyAndVisible()
        session.activatedGeneration = session.generation
        session.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
        ]))
        // `testId` keeps each row a view of its own, not a flat leaf
        let rows = (2...UInt32(StagePlan.minimumOps + 1)).map { $0 }
        session.apply(wireBatch(rows.map { ["op": "create", "id": $0, "kind": "view", "props": ["testId": "row-\($0)"]] } + [["op": "children", "id": 1, "ids": rows]]))
        XCTAssertNil(session.stage)
        for id in rows { XCTAssertNotNil(session.presenter.views[id]?.window, "#\(id)") }
    }
}
#endif
