#if os(iOS)
import ExactCore
import UIKit
import XCTest
@testable import ExactAnimations
@testable import ExactKit
@testable import ExactNavigation

/// Large-batch staging and incremental retirement on UIKit (LLP 1072 T13, #3648).
@MainActor
final class StagedApplyIOSTests: XCTestCase {
    private var windows: [UIWindow] = []
    private var sessions: [ExactSession] = []
    private var minimum = 0

    override class func setUp() {
        super.setUp()
        ExactAnimations.install()
        ExactNavigation.install()
    }

    override func setUp() {
        super.setUp()
        minimum = StagePlan.minimumOps
        StagePlan.minimumOps = 10
    }

    override func tearDown() {
        StagePlan.minimumOps = minimum
        for s in sessions {
            s.presenter.modals.reset()
            s.presenter.navigation.reset()
            s.destroy()
        }
        sessions.removeAll()
        for w in windows {
            w.endEditing(true)
            w.isHidden = true
        }
        windows.removeAll()
        super.tearDown()
    }

    private func makeWindow() -> UIWindow {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let win = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        win.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        win.rootViewController = UIViewController()
        win.makeKeyAndVisible()
        windows.append(win)
        return win
    }

    private func show(_ viewport: UIView) -> UIWindow {
        let win = makeWindow()
        viewport.frame = win.bounds
        win.rootViewController?.view.addSubview(viewport)
        win.layoutIfNeeded()
        return win
    }

    private func makeSession(_ label: String) -> ExactSession {
        let s = ExactSession(app: ExactApp.shared, label: "\(label)-\(UUID().uuidString)", launchPlace: LaunchPlace(environment: [:]))
        sessions.append(s)
        let win = makeWindow()
        let view = ExactView(session: s)
        view.frame = win.bounds
        win.rootViewController?.view.addSubview(view)
        win.layoutIfNeeded()
        return s
    }

    private func spin(_ seconds: Double = 0.05) {
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
    }

    /// Root 9001 holds an old block 9002 (text 9003) and surviving boxes 9004 and 9005.
    /// `testId` keeps 9004/9005 as `NodeView`s rather than `FlatLeaves` `CALayer`s.
    private let tree: [[String: Any]] = [9001, 9002, 9004, 9005].map {
        ["op": "create", "id": $0, "kind": "view", "props": $0 >= 9004 ? ["testId": "b\($0)"] : [:], "style": [String: Any]()]
    } + [
        ["op": "create", "id": 9003, "kind": "text", "style": [String: Any](), "props": ["text": "old"]],
        ["op": "children", "id": 9001, "ids": [9002, 9004, 9005]], ["op": "children", "id": 9002, "ids": [9003]], ["op": "roots", "ids": [9001]],
        ["op": "frame", "id": 9001, "x": 0.0, "y": 0.0, "w": 390.0, "h": 600.0], ["op": "frame", "id": 9002, "x": 0.0, "y": 0.0, "w": 390.0, "h": 100.0],
        ["op": "frame", "id": 9003, "x": 0.0, "y": 0.0, "w": 390.0, "h": 20.0], ["op": "frame", "id": 9004, "x": 0.0, "y": 500.0, "w": 10.0, "h": 10.0],
        ["op": "frame", "id": 9005, "x": 20.0, "y": 500.0, "w": 10.0, "h": 10.0],
    ]

    private func replacement(rows: Int = 40, offset: Double = 0, row: [String: String] = [:], title: String = "new", translate: Double = 1) -> Batch {
        var ops: [[String: Any]] = [
            ["op": "destroy", "id": 9003],
            ["op": "destroy", "id": 9002],
            ["op": "create", "id": 9100, "kind": "view", "style": [String: Any]()],
        ]
        var kids: [UInt32] = []
        for i in 0..<rows {
            let r = UInt32(9200 + 2 * i)
            kids.append(r)
            let props = i == 0 ? ["hatch": "map"] : i == 1 ? row : [:]
            ops += [
                ["op": "create", "id": r, "kind": "view", "style": [String: Any](), "props": props],
                ["op": "create", "id": r + 1, "kind": "text", "style": [String: Any](), "props": ["text": "row \(i)"]],
                ["op": "children", "id": r, "ids": [r + 1]],
                ["op": "frame", "id": r, "x": offset, "y": Double(i) * 10 + offset, "w": 390.0 - offset, "h": 10.0],
                ["op": "frame", "id": r + 1, "x": offset, "y": offset, "w": 25.0 + offset, "h": 10.0 - offset],
            ]
        }
        ops += [
            ["op": "children", "id": 9100, "ids": kids],
            ["op": "children", "id": 9001, "ids": [9100, 9004, 9005]],
            ["op": "frame", "id": 9100, "x": offset, "y": offset, "w": 390.0, "h": Double(rows) * 10],
            ["op": "props", "id": 9004, "set": ["title": title]],
            ["op": "present", "id": 9004, "property": "translate", "x": translate, "y": 0.0, "w": 0.0, "h": 0.0],
        ]
        return wireBatch(ops)
    }

    private func translateOp(_ id: UInt32, _ x: Double) -> [String: Any] {
        ["op": "present", "id": id, "property": "translate", "x": x, "y": 0.0, "w": 0.0, "h": 0.0]
    }

    /// Builds the `#3648` navigation root + initial route batch.
    private func navigationBaseBatch() -> Batch {
        wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["navigationBack": "back", "navigationKey": "root"], "style": [String: Any]()],
            ["op": "create", "id": 2, "kind": "view", "props": ["navigationKey": "root", "testId": "route-root"], "style": ["background_color": "#ffffff"]],
            ["op": "create", "id": 3, "kind": "text", "props": ["text": "Home"], "style": ["font_size": 17.0]],
            ["op": "children", "id": 2, "ids": [3]],
            ["op": "children", "id": 1, "ids": [2]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": 3, "x": 16.0, "y": 16.0, "w": 200.0, "h": 24.0],
        ])
    }

    /// Builds a `#3648`-shaped route push or modal sheet batch with header + button + `<scroll>` + padded column + `rows` (4 nodes/row).
    private func routePushBatch(baseID: UInt32, key: String, modal: Bool, rows: Int, existingRoutes: [UInt32] = [2]) -> (batch: Batch, routeID: UInt32, scrollID: UInt32) {
        let routeID = baseID
        let headerID = baseID + 1
        let headingID = baseID + 2
        let buttonID = baseID + 3
        let scrollID = baseID + 4
        let listColID = baseID + 5
        var routeProps: [String: String] = [
            "navigationKey": key,
            "navigationScroll": "rows-\(key)",
            "testId": "route-\(key)",
        ]
        if modal { routeProps["navigationPresentation"] = "modal" }
        var ops: [[String: Any]] = [
            ["op": "create", "id": routeID, "kind": "view", "props": routeProps, "style": ["background_color": "#ffffff"]],
            ["op": "create", "id": headerID, "kind": "view", "props": [:], "style": ["padding_top": 12.0, "padding_bottom": 12.0]],
            ["op": "create", "id": headingID, "kind": "text", "props": ["text": "Route \(key)", "accessibilityRole": "header"], "style": ["font_size": 17.0]],
            ["op": "create", "id": buttonID, "kind": "button", "props": ["text": modal ? "Done" : "Back", "testId": "btn-\(key)"], "handlers": ["press"], "style": [String: Any]()],
            ["op": "create", "id": scrollID, "kind": "scroll", "props": ["id": "rows-\(key)"], "style": ["overflow_y": "auto"]],
            ["op": "create", "id": listColID, "kind": "view", "props": [:], "style": ["padding_left": 16.0, "padding_right": 16.0]],
            ["op": "fieldContent", "id": listColID, "rect": [16.0, 0.0, 358.0, Double(rows * 52)], "padding": [0.0, 16.0, 0.0, 16.0]],
        ]
        var rowIDs: [UInt32] = []
        rowIDs.reserveCapacity(rows)
        var next = baseID + 10
        for i in 0..<rows {
            let row = next; let dot = next + 1; let title = next + 2; let sub = next + 3
            next += 4
            rowIDs.append(row)
            ops += [
                ["op": "create", "id": row, "kind": "view", "props": [:], "style": ["background_color": "#ffffff", "border_width_bottom": 1.0, "border_color_bottom": "#e5e5e5"]],
                ["op": "create", "id": dot, "kind": "view", "props": [:], "style": ["background_color": "#007aff", "border_radius": 5.0]],
                ["op": "create", "id": title, "kind": "text", "props": ["text": "Row \(i) headline"], "style": ["font_size": 15.0]],
                ["op": "create", "id": sub, "kind": "text", "props": ["text": "Detail subtitle for row \(i)"], "style": ["font_size": 13.0]],
                ["op": "children", "id": row, "ids": [dot, title, sub]],
                ["op": "frame", "id": row, "x": 0.0, "y": Double(i * 52), "w": 358.0, "h": 52.0],
                ["op": "fieldContent", "id": row, "rect": [0.0, 0.0, 358.0, 51.0], "padding": [0.0, 0.0, 0.0, 0.0]],
                ["op": "frame", "id": dot, "x": 0.0, "y": 21.0, "w": 10.0, "h": 10.0],
                ["op": "frame", "id": title, "x": 20.0, "y": 6.0, "w": 320.0, "h": 20.0],
                ["op": "frame", "id": sub, "x": 20.0, "y": 28.0, "w": 320.0, "h": 18.0],
            ]
        }
        ops += [
            ["op": "children", "id": listColID, "ids": rowIDs],
            ["op": "children", "id": scrollID, "ids": [listColID]],
            ["op": "children", "id": headerID, "ids": [headingID, buttonID]],
            ["op": "children", "id": routeID, "ids": [headerID, scrollID]],
            ["op": "children", "id": 1, "ids": existingRoutes + [routeID]],
            ["op": "props", "id": 1, "set": ["navigationKey": key]],
            ["op": "frame", "id": routeID, "x": 0.0, "y": 0.0, "w": 390.0, "h": 844.0],
            ["op": "frame", "id": headerID, "x": 0.0, "y": 0.0, "w": 390.0, "h": 56.0],
            ["op": "frame", "id": headingID, "x": 16.0, "y": 16.0, "w": 200.0, "h": 24.0],
            ["op": "frame", "id": buttonID, "x": 310.0, "y": 12.0, "w": 64.0, "h": 32.0],
            ["op": "frame", "id": scrollID, "x": 0.0, "y": 56.0, "w": 390.0, "h": 788.0],
            ["op": "content", "id": scrollID, "w": 390.0, "h": Double(rows * 52)],
            ["op": "frame", "id": listColID, "x": 0.0, "y": 0.0, "w": 390.0, "h": Double(rows * 52)],
            // Owner geometry ops the kernel emits for real routes and scrollers.
            ["op": "block", "id": routeID, "rect": [0.0, 0.0, 390.0, 844.0]],
            ["op": "reach", "id": scrollID, "insets": [0.0, 0.0, 0.0, 0.0]],
            ["op": "scrollTerms", "id": scrollID, "terms": [0.0, 0.0, 0.0, 0.0]],
        ]
        return (wireBatch(ops), routeID, scrollID)
    }

    func testStagedParagraphsHyphenateInTheLanguageTheyWillShow() throws {
        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree + [
            ["op": "create", "id": 9006, "kind": "text", "props": ["text": "Donaudampfschifffahrtsgesellschaft"], "style": ["hyphens": "auto"]],
            ["op": "children", "id": 9004, "ids": [9005, 9006]],
            ["op": "frame", "id": 9006, "x": 0, "y": 24, "w": 90, "h": 90],
            ["op": "language", "lang": "en", "dir": "ltr"],
        ]))
        let ids = Array(9300..<9304)
        var ops: [[String: Any]] = []
        for id in ids {
            ops += [
                ["op": "create", "id": id, "kind": "text", "props": ["text": "Donaudampfschifffahrtsgesellschaft", "markup": "markdown", "atoms": "mention"], "style": ["hyphens": "auto"]],
                ["op": "paragraph", "id": id, "runs": id == 9300 ? [
                    ["id": 9310, "parent": id, "paint": true, "props": ["text": "Donaudampfschifffahrtsgesellschaft", "href": "/link"], "style": ["hyphens": "auto"]],
                ] : []],
                ["op": "frame", "id": id, "x": 0, "y": 0, "w": 90, "h": 90],
            ]
        }
        ops += [["op": "children", "id": 9004, "ids": [9006] + ids], ["op": "language", "lang": "de", "dir": "ltr"]]
        let plan = try XCTUnwrap(p.stagePlan(wireBatch(ops)))
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }
        let label = try XCTUnwrap(plan.made[9300])
        XCTAssertTrue((label.accessibilityElements ?? []).isEmpty, "held staged nodes expose no accessibility elements before reveal")
        XCTAssertTrue(label.accessibilityElementsHidden)
        XCTAssertEqual(p.documentLanguage, "en")
        XCTAssertEqual(label.accessibilityLanguage, "de")
        let stagedInline = try XCTUnwrap((label.textAccessibilityChildren()?.last as? UIAccessibilityElement))
        XCTAssertEqual(stagedInline.accessibilityLanguage, "de", "staged inline links report the staged batch's language before reveal")
        XCTAssertEqual(label.paragraphSpec().language, "de")
        XCTAssertFalse(plan.disjoint(wireBatch([["op": "style", "id": 9002, "style": ["font_size": 16.0]]])))
        XCTAssertTrue(plan.disjoint(wireBatch([translateOp(9002, 10.0)])))
        let langPrint = BatchFootprint(wireBatch([["op": "language", "lang": "fr", "dir": "ltr"]])) { _, _ in false }
        let stylePrint = BatchFootprint(wireBatch([["op": "style", "id": 9002, "style": ["font_size": 16.0]]])) { _, _ in false }
        XCTAssertFalse(langPrint.admits(stylePrint))
        XCTAssertFalse(stylePrint.admits(langPrint))

        let liveHyphen = try XCTUnwrap(p.views[9006])
        let livePlain = try XCTUnwrap(p.views[9003])
        let beforeSpec = liveHyphen.paragraphSpec()
        _ = livePlain.paragraphSpec()
        XCTAssertEqual(beforeSpec.language, "en")
        XCTAssertNotNil(livePlain.cachedTextSpec)

        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        XCTAssertEqual(p.documentLanguage, "de")
        XCTAssertEqual(label.paragraphSpec().language, "de")
        XCTAssertNotNil(livePlain.cachedTextSpec)
        let afterSpec = liveHyphen.paragraphSpec()
        XCTAssertEqual(afterSpec.language, "de")
        XCTAssertFalse(afterSpec.source.inserted.isEmpty)
        XCTAssertNotEqual(beforeSpec.source.inserted, afterSpec.source.inserted)
        XCTAssertFalse(label.paragraphSpec().source.inserted.isEmpty)
    }

    func testAStagedBatchShowsNothingUntilItsRevealAndAllOfItThen() throws {
        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree))
        let plan = try XCTUnwrap(p.stagePlan(replacement()))
        p.prepare(plan, until: 0)
        XCTAssertGreaterThan(plan.cursor, 0)
        XCTAssertFalse(plan.preparedAll)
        let top = try XCTUnwrap(plan.made[9100])
        XCTAssertTrue(top.superview === p.views[9001]?.container, "built where it will stand")
        XCTAssertNotNil(top.offstageAlpha)
        XCTAssertEqual(top.layer.opacity, 0, "drawn at no opacity")
        XCTAssertEqual(top.alpha, 1, "logical alpha is preserved while offstage")
        XCTAssertNil(p.views[9100], "out of the table between slices")
        XCTAssertNil(p.root.hitTest(CGPoint(x: 5, y: 5), with: nil).flatMap { $0 as? NodeView }.flatMap { plan.made[$0.id] }, "nothing hits staged views")
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }

        let row = try XCTUnwrap(plan.made[9201])
        XCTAssertTrue(row.held)
        XCTAssertFalse(row.canBecomeFirstResponder)
        XCTAssertFalse(row.isAccessibilityElement)
        XCTAssertTrue(row.accessibilityElementsHidden)
        let live = try XCTUnwrap(p.views[9001])
        XCTAssertEqual(live.spokenContent, "old", "parent name reads committed words only")
        XCTAssertEqual(plan.afterReveal.count, 1, "hatch build waits with the stage")
        p.apply(wireBatch([["op": "present", "id": 9005, "property": "opacity", "x": 0.5, "y": 0.0, "w": 0.0, "h": 0.0]]))
        XCTAssertEqual(plan.afterReveal.count, 1, "a passing batch leaves afterReveal waiting")
        XCTAssertNotNil(p.views[9002])
        XCTAssertNotNil(p.views[9003])
        XCTAssertNil(p.views[9004]?.props["title"])

        // Verify paintVisibleText debug invariant stays green before and after reveal.
        p.paintVisibleText()
        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        p.paintVisibleText()

        XCTAssertNotNil(p.views[9100])
        XCTAssertNil(top.offstageAlpha)
        XCTAssertEqual(top.layer.opacity, 1)
        XCTAssertEqual(p.views.keys.filter { (9200..<9280).contains($0) }.count, 80, "every row at once")
        XCTAssertNil(p.views[9002])
        XCTAssertNil(p.views[9003])
        XCTAssertEqual(p.views[9004]?.props["title"], "new")
        XCTAssertFalse(row.held)
        XCTAssertTrue(live.spokenContent.hasPrefix("row 0 row 1"))
    }

    func testAButtonNamedByItsContentIsNamedAtTheReveal() throws {
        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree))
        let plan = try XCTUnwrap(p.stagePlan(replacement(row: ["accessibilityRole": "button"])))
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }
        let button = try XCTUnwrap(plan.made[9202])
        XCTAssertTrue(plan.revealAccessibility.contains(9202), "content-derived button name waits for the reveal")
        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        XCTAssertEqual(button.accessibilityLabel, "row 1")
    }

    func testAPreparedChildListTakesALiveViewOnlyAtTheReveal() throws {
        for rows in [4, 40] {
            let p = Presenter()
            _ = show(p.viewport)
            var original = wireBatch(tree)
            for i in original.ops.indices where original.ops[i].op == .children {
                if original.ops[i].id == 9001 { original.ops[i].ids.removeAll { $0 == 9004 } }
                if original.ops[i].id == 9002 { original.ops[i].ids.append(9004) }
            }
            p.apply(original)
            let live = try XCTUnwrap(p.views[9004]), retiring = try XCTUnwrap(p.views[9002])
            let oldText = try XCTUnwrap(p.views[9003])
            let native = UIView()
            oldText.addSubview(native)
            var batch = replacement(rows: rows)
            let into = try XCTUnwrap(batch.ops.firstIndex { $0.op == .children && $0.id == 9100 })
            let from = try XCTUnwrap(batch.ops.firstIndex { $0.op == .children && $0.id == 9001 })
            batch.ops[into].ids.insert(9004, at: 1)
            batch.ops[from].ids.removeAll { $0 == 9004 }

            let plan = try XCTUnwrap(p.stagePlan(batch))
            while !plan.preparedAll { p.prepare(plan, until: .infinity) }
            let top = try XCTUnwrap(plan.made[9100])
            XCTAssertTrue(live.superview === retiring.container)
            XCTAssertEqual(top.structuralChildren.count, rows)

            p.revealing = plan
            p.apply(plan.reveal())
            p.revealing = nil
            XCTAssertTrue(oldText.superview === retiring.container)
            XCTAssertTrue(live.superview === top.container)
            XCTAssertTrue(retiring.held)
            p.teardown.finish()
            XCTAssertNil(retiring.superview)
            XCTAssertNil(oldText.superview)
            XCTAssertNil(oldText.presenter)
            XCTAssertTrue(native.superview === oldText)
            XCTAssertTrue(live.superview === top.container)
            XCTAssertEqual(top.structuralChildren.map(\.id), batch.ops[into].ids)
        }
    }

    func testAPreparedSubtreeIsRevealedOnThePixelGridAsAPlainApplyDrawsIt() throws {
        let batch = replacement(offset: 0.3)
        let plain = Presenter()
        _ = show(plain.viewport)
        plain.apply(wireBatch(tree))
        plain.apply(batch)

        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree))
        let plan = try XCTUnwrap(p.stagePlan(batch))
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }
        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        for id: UInt32 in [9100, 9200, 9201, 9203, 9279] {
            XCTAssertEqual(p.views[id]?.frame, plain.views[id]?.frame, "#\(id)")
        }
    }

    func testWhileStagedInputReachesRuntimeAndDestroyedTargetIsRefused() throws {
        let session = makeSession("staged-input")
        session.apply(wireBatch(tree))
        session.apply(replacement(rows: 200))
        let plan = try XCTUnwrap(session.stage)
        var heard: [String] = []
        session.admit(9004) { heard.append("live") }
        session.admit(9003) { heard.append("destroyed") }
        session.admit(9005) { heard.append("sibling") }
        XCTAssertEqual(heard, ["live", "sibling"])
        XCTAssertTrue(session.stage === plan)
        session.finishStage()
        XCTAssertNil(session.stage)
    }

    func testDisjointMotionPassesWhileOverlappingBatchesWaitInOrder() throws {
        let session = makeSession("staged-order")
        session.apply(wireBatch(tree))
        session.apply(replacement(rows: 200, title: "staged", translate: 1))
        let plan = try XCTUnwrap(session.stage)

        // Disjoint sample on untouched sibling 9005 applies immediately.
        session.apply(wireBatch([translateOp(9005, 7)]))
        XCTAssertEqual(session.presenter.views[9005]?.translatePx.x, 7)
        XCTAssertTrue(session.stage === plan)

        // Disjoint sample on staged-written 9004 passes and supersedes staged translate=1.
        session.apply(wireBatch([translateOp(9004, 42)]))
        XCTAssertEqual(session.presenter.views[9004]?.translatePx.x, 42)

        // Overlapping props write on 9004 queues behind the stage.
        session.apply(wireBatch([["op": "props", "id": 9004, "set": ["title": "after"]]]))
        XCTAssertEqual(session.pending.count, 1)
        XCTAssertNil(session.presenter.views[9004]?.props["title"])

        session.finishStage()
        XCTAssertNil(session.stage)
        XCTAssertTrue(session.pending.isEmpty)
        XCTAssertEqual(session.presenter.views[9004]?.props["title"], "after")
        XCTAssertEqual(session.presenter.views[9004]?.translatePx.x, 42)
    }

    func testFrozenClockAndDrainFillFinishStageAndTeardownSynchronously() throws {
        let session = makeSession("staged-sync")
        session.apply(wireBatch(tree))
        session.clock = 1000
        session.apply(replacement(rows: 200))
        XCTAssertNil(session.stage, "frozen clock stages at once")
        XCTAssertNotNil(session.presenter.views[9100])
        XCTAssertNil(session.presenter.views[9002])
        XCTAssertNil(session.presenter.views[9002]?.superview)

        session.clock = nil
        var second = replacement(rows: 200)
        second.ops.removeAll { $0.op == .destroy }
        second.ops.insert(contentsOf: wireBatch([["op": "destroy", "id": 9100]] + (9200..<9600).map { ["op": "destroy", "id": $0] }).ops, at: 0)
        // Swap back to a fresh top ID 9800 so it stages asynchronously.
        var thirdOps: [[String: Any]] = [["op": "destroy", "id": 9100]] + (9200..<9600).map { ["op": "destroy", "id": $0] }
        thirdOps.append(["op": "create", "id": 9800, "kind": "view", "style": [String: Any]()])
        var kids: [UInt32] = []
        for i in 0..<200 {
            let r = UInt32(10000 + i)
            kids.append(r)
            thirdOps.append(["op": "create", "id": r, "kind": "view", "style": [String: Any]()])
        }
        thirdOps += [["op": "children", "id": 9800, "ids": kids], ["op": "children", "id": 9001, "ids": [9800, 9004, 9005]]]
        session.apply(wireBatch(thirdOps))
        XCTAssertNotNil(session.stage)
        ExactSession.drainAll()
        XCTAssertNil(session.stage)
        XCTAssertNotNil(session.presenter.views[9800])
        XCTAssertNil(session.presenter.views[9100])
    }

    func testCancelStageAndResetLeaveZeroOrphanedViews() throws {
        let session = makeSession("staged-cancel")
        session.apply(wireBatch(tree))
        session.apply(replacement(rows: 200))
        let plan = try XCTUnwrap(session.stage)
        session.stepStage()
        let top = try XCTUnwrap(plan.made[9100])
        XCTAssertNotNil(top.superview)

        session.cancelStage()
        XCTAssertNil(session.stage)
        XCTAssertNil(top.superview, "abandoned offstage top leaves the window")
        XCTAssertNil(top.presenter, "abandoned views are forgotten")
        XCTAssertNotNil(session.presenter.views[9002], "old tree stays intact after cancel")
    }

    func testAFieldBeingEditedThatARevealDestroysStopsTakingKeys() throws {
        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree + [
            ["op": "create", "id": 9010, "kind": "input", "props": ["value": "hi"], "style": [String: Any]()],
            ["op": "children", "id": 9002, "ids": [9003, 9010]],
            ["op": "frame", "id": 9010, "x": 0.0, "y": 24.0, "w": 200.0, "h": 32.0],
        ]))
        let fieldNode = try XCTUnwrap(p.views[9010])
        let field = try XCTUnwrap(fieldNode.field)
        XCTAssertTrue(field.becomeFirstResponder())
        XCTAssertTrue(field.isFirstResponder)
        p.editing = fieldNode

        var batch = replacement(rows: 40)
        batch.ops.insert(contentsOf: wireBatch([["op": "destroy", "id": 9010]]).ops, at: 0)
        let plan = try XCTUnwrap(p.stagePlan(batch))
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }
        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        XCTAssertFalse(field.isFirstResponder, "retired editor stops taking keys at reveal")
        p.teardown.finish()
    }

    func testStagedReplacementBulkRetiresPlainDescendantsAndMountsTopInRevealSlot() throws {
        func bigBlock(_ k: Int, replacing old: Int?, rows: Int = 400) -> Batch {
            let base: [(box: UInt32, rows: UInt32)] = [(9100, 10000), (20000, 21000)]
            var ops: [[String: Any]] = old.map { o in
                [["op": "destroy", "id": base[o].box]] + (0..<(3 * rows)).map { ["op": "destroy", "id": base[o].rows + UInt32($0)] }
            } ?? [["op": "destroy", "id": 9003], ["op": "destroy", "id": 9002]]
            let (box, first) = base[k]
            ops.append(["op": "create", "id": box, "kind": "view", "style": [String: Any]()])
            var kids: [UInt32] = []
            for i in 0..<rows {
                let row = first + UInt32(3 * i)
                kids.append(row)
                ops += [
                    ["op": "create", "id": row, "kind": "view", "style": ["background_color": "#ffffff", "border_width_bottom": 1.0, "border_color_bottom": "#e5e5e5"]],
                    ["op": "create", "id": row + 1, "kind": "text", "style": ["font_size": 14.0], "props": ["text": "Row \(k)-\(i)"]],
                    ["op": "create", "id": row + 2, "kind": "text", "style": ["font_size": 12.0], "props": ["text": "Sub \(i)"]],
                    ["op": "children", "id": row, "ids": [row + 1, row + 2]],
                    ["op": "frame", "id": row, "x": 0.0, "y": Double(i) * 44, "w": 390.0, "h": 44.0],
                    ["op": "frame", "id": row + 1, "x": 16.0, "y": 4.0, "w": 350.0, "h": 18.0],
                    ["op": "frame", "id": row + 2, "x": 16.0, "y": 22.0, "w": 350.0, "h": 16.0],
                ]
            }
            ops += [
                ["op": "children", "id": box, "ids": kids],
                ["op": "children", "id": 9001, "ids": [box, 9004, 9005]],
                ["op": "frame", "id": box, "x": 0.0, "y": 0.0, "w": 390.0, "h": Double(rows) * 44],
                ["op": "frame", "id": 9001, "x": 0.0, "y": 0.0, "w": 390.0, "h": Double(rows) * 44],
            ]
            return wireBatch(ops)
        }

        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree))
        p.apply(bigBlock(0, replacing: nil))

        for round in 0..<3 {
            let next = (round + 1) % 2, old = round % 2
            let oldBase: UInt32 = old == 0 ? 10000 : 21000
            let nextBox: UInt32 = next == 0 ? 9100 : 20000
            let sampleView = try XCTUnwrap(p.views[oldBase + 15])

            let plan = try XCTUnwrap(p.stagePlan(bigBlock(next, replacing: old)))
            while !plan.preparedAll { p.prepare(plan, until: CACurrentMediaTime() + 0.004) }
            let parent = try XCTUnwrap(p.views[9001])
            let newTop = try XCTUnwrap(plan.made[nextBox])
            let sibling = try XCTUnwrap(p.views[9004])
            let topIdx = try XCTUnwrap(parent.subviews.firstIndex(where: { $0 === newTop }))
            let sibIdx = try XCTUnwrap(parent.subviews.firstIndex(where: { $0 === sibling }))
            XCTAssertLessThan(topIdx, sibIdx, "empty top mounts before surviving sibling 9004 during prepare")

            let reveal = plan.reveal()
            XCTAssertEqual(plan.retiredPlain.count, 1200)
            XCTAssertLessThan(reveal.ops.count, 10, "plain retired descendants skip reveal.ops")

            p.revealing = plan
            p.apply(reveal)
            p.revealing = nil
            p.paintVisibleText()
            XCTAssertNil(p.views[oldBase])
            XCTAssertNil(p.views[oldBase + 15])

            p.teardown.finish()
            XCTAssertNil(sampleView.superview)
            XCTAssertNil(sampleView.presenter)
        }
    }

    func testBulkRetireExcludesSpecialNodesAndIsolatesHeldState() throws {
        let p = Presenter()
        _ = show(p.viewport)
        p.apply(wireBatch(tree))
        p.apply(wireBatch([
            ["op": "destroy", "id": 9003], ["op": "destroy", "id": 9002],
            ["op": "create", "id": 9100, "kind": "view", "style": [String: Any]()],
            ["op": "create", "id": 9101, "kind": "view", "style": ["clip_path": "inset(2px)"]],
            ["op": "create", "id": 9102, "kind": "view", "style": [String: Any](), "props": ["hatch": "map"]],
            ["op": "create", "id": 9103, "kind": "text", "style": [String: Any](), "props": ["text": "under hatch"]],
            ["op": "create", "id": 9104, "kind": "view", "props": ["testId": "plain-9104"], "style": [String: Any]()],
            ["op": "create", "id": 9105, "kind": "view", "style": [String: Any]()],
            ["op": "children", "id": 9102, "ids": [9103]],
            ["op": "children", "id": 9100, "ids": [9101, 9102, 9104, 9105]],
            ["op": "children", "id": 9001, "ids": [9100, 9004, 9005]],
        ]))
        p.boxAnimations.setClip(9101, CAShapeLayer(), clock: nil)
        XCTAssertTrue(p.boxAnimations.tracks(9101))

        let other = Presenter()
        _ = show(other.viewport)
        other.apply(wireBatch([
            ["op": "create", "id": 9104, "kind": "view", "style": [String: Any](), "handlers": ["press"]],
            ["op": "roots", "ids": [9104]],
        ]))
        let otherView = try XCTUnwrap(other.views[9104])
        let r = HeldState.hold("active", on: 9104, in: other, dropped: nil)
        XCTAssertEqual(r.held, "active")
        defer { HeldState.letGo(nil) }

        XCTAssertTrue(p.flats.isFlat(9105), "plain prop-less leaf starts flat")
        var ops: [[String: Any]] = (9100...9105).reversed().map { ["op": "destroy", "id": $0] }
        ops.append(["op": "create", "id": 9200, "kind": "view", "style": [String: Any]()])
        for i in 0..<20 { ops.append(["op": "create", "id": 9300 + i, "kind": "view", "style": [String: Any]()]) }
        ops += [
            ["op": "children", "id": 9200, "ids": (0..<20).map { 9300 + $0 }],
            ["op": "children", "id": 9001, "ids": [9200, 9004, 9005]],
        ]
        let plan = try XCTUnwrap(p.stagePlan(wireBatch(ops)))
        while !plan.preparedAll { p.prepare(plan, until: .infinity) }
        XCTAssertTrue(plan.retiredPlainSet.contains(9104))
        XCTAssertFalse(plan.retiredPlainSet.contains(9105), "flat leaf stays in reveal.ops for FlatLeaves.destroy")
        XCTAssertFalse(plan.retiredPlainSet.contains(9101), "BoxAnimations clip stays in reveal.ops")
        XCTAssertFalse(plan.retiredPlainSet.contains(9102), "hatched node stays in reveal.ops")
        XCTAssertFalse(plan.retiredPlainSet.contains(9103), "descendant of hatched node stays in reveal.ops")

        p.revealing = plan
        p.apply(plan.reveal())
        p.revealing = nil
        p.teardown.finish()
        XCTAssertFalse(p.flats.isFlat(9105), "flat leaf is destroyed at reveal")
        XCTAssertFalse(p.boxAnimations.tracks(9101))
        XCTAssertTrue(HeldState.view === otherView, "bulk retirement in session A keeps session B's hold")
    }

    func testScrollAndPaddedRoutePushAndModalSheetStageAndRevealCleanly() throws {
        StagePlan.minimumOps = 300
        let session = makeSession("n3648-route-sheet")
        let p = session.presenter
        session.apply(navigationBaseBatch())
        spin(0.1)

        // 1. Push a 300-row (~1,200-node) route with header, button, <scroll>, padded column, and owner ops.
        let push = routePushBatch(baseID: 1000, key: "r1", modal: false, rows: 300, existingRoutes: [2])
        session.apply(push.batch)
        let pushPlan = try XCTUnwrap(session.stage, "#3648 route push with <scroll> and padding must stage")
        session.stepStage()
        XCTAssertGreaterThan(pushPlan.made.count, 0)
        XCTAssertFalse(pushPlan.preparedAll, "large route must prepare across multiple slices")

        var slices = 2
        while session.stage != nil {
            session.stepStage()
            slices += 1
            XCTAssertLessThan(slices, 500, "staging must converge")
        }
        XCTAssertGreaterThan(slices, 2, "route push prepared across multiple bounded frames")
        let routeView = try XCTUnwrap(p.views[push.routeID])
        let scrollView = try XCTUnwrap(p.views[push.scrollID])
        XCTAssertFalse(routeView.held)
        XCTAssertNil(routeView.offstageAlpha)
        XCTAssertNotNil(scrollView.scroll)
        XCTAssertTrue(p.scrollers.contains(push.scrollID))
        p.paintVisibleText()
        spin(0.1)

        // 2. Present a 300-row (~1,200-node) modal sheet over the pushed route.
        let modal = routePushBatch(baseID: 5000, key: "m1", modal: true, rows: 300, existingRoutes: [2, push.routeID])
        session.apply(modal.batch)
        let modalPlan = try XCTUnwrap(session.stage, "#3648 modal sheet with <scroll> and padding must stage")
        XCTAssertFalse(modalPlan.preparedAll)

        var modalSlices = 1
        while session.stage != nil {
            session.stepStage()
            modalSlices += 1
            XCTAssertLessThan(modalSlices, 500)
        }
        XCTAssertGreaterThan(modalSlices, 2)
        let modalRoute = try XCTUnwrap(p.views[modal.routeID])
        XCTAssertFalse(modalRoute.held)
        XCTAssertNil(modalRoute.offstageAlpha)
        XCTAssertTrue(p.scrollers.contains(modal.scrollID))
        p.paintVisibleText()
        spin(0.1)
    }

    /// Compares peak single-frame main-thread apply time BEFORE (synchronous) vs AFTER (staged)
    /// across 400-, 1,200-, and 2,400-node route pushes and modal sheets (#3648).
    func testRouteAndSheetPushSingleFrameApplyLatencyBenchmark() throws {
        for (rows, label) in [(100, "400n"), (300, "1200n"), (600, "2400n")] {
            for modal in [false, true] {
                let kind = modal ? "modal" : "push"

                // BEFORE: synchronous apply (staging disabled).
                StagePlan.minimumOps = .max
                let syncSession = makeSession("bench-sync-\(kind)-\(label)")
                syncSession.apply(navigationBaseBatch())
                spin(0.05)
                let syncPayload = routePushBatch(baseID: 1000, key: "r1", modal: modal, rows: rows)
                let tSync0 = CACurrentMediaTime()
                syncSession.apply(syncPayload.batch)
                CATransaction.flush()
                let beforeMs = (CACurrentMediaTime() - tSync0) * 1000
                XCTAssertNotNil(syncSession.presenter.views[syncPayload.routeID])

                // AFTER: staged apply (default 300-op threshold, 4 ms frame budget).
                StagePlan.minimumOps = 300
                let stagedSession = makeSession("bench-staged-\(kind)-\(label)")
                stagedSession.apply(navigationBaseBatch())
                spin(0.05)
                let stagedPayload = routePushBatch(baseID: 1000, key: "r1", modal: modal, rows: rows)
                var maxSliceMs = 0.0
                var revealMs = 0.0
                var slices = 0

                let tFirst0 = CACurrentMediaTime()
                stagedSession.apply(stagedPayload.batch)
                let firstMs = (CACurrentMediaTime() - tFirst0) * 1000
                maxSliceMs = max(maxSliceMs, firstMs)
                slices += 1
                XCTAssertNotNil(stagedSession.stage, "\(kind) \(label) must stage")

                while let plan = stagedSession.stage {
                    let isReveal = plan.preparedAll
                    let t0 = CACurrentMediaTime()
                    stagedSession.stepStage()
                    let ms = (CACurrentMediaTime() - t0) * 1000
                    if isReveal {
                        revealMs = ms
                    } else {
                        maxSliceMs = max(maxSliceMs, ms)
                        slices += 1
                    }
                }
                let peakAfterMs = max(maxSliceMs, revealMs)
                XCTAssertNotNil(stagedSession.presenter.views[stagedPayload.routeID])

                print(String(format: "N3648_BENCH kind=%@ size=%@ before_sync_ms=%.2f after_peak_ms=%.2f max_slice_ms=%.2f reveal_ms=%.2f slices=%d",
                             kind, label, beforeMs, peakAfterMs, maxSliceMs, revealMs, slices))

                if rows >= 300 {
                    XCTAssertLessThan(peakAfterMs, beforeMs, "\(kind) \(label): staged peak frame must beat synchronous apply")
                }
            }
        }
    }
}
#endif
