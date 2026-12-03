#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// LLP 1059 D2a on AppKit: a tablist projected to `NSSegmentedControl`
/// reports the control's height as its automatic minimum, as on iOS, so an
/// unsized row of text tabs does not squash the control.
final class SegmentsMacTests: XCTestCase {
    private func tablist() throws -> (Presenter, NSWindow, NSSegmentedControl) {
        _ = NSApplication.shared
        let p = Presenter()
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = p.viewport
        addTeardownBlock { p.reset(); w.close() }
        p.apply(wireBatch([
            ["op": "create", "id": 10, "kind": "view", "props": ["accessibilityRole": "tablist"]],
            ["op": "create", "id": 11, "kind": "button", "props": ["accessibilityRole": "tab", "testId": "one", "accessibilityDisabled": "true"], "handlers": ["press"]],
            ["op": "create", "id": 12, "kind": "button", "props": ["accessibilityRole": "tab", "testId": "two"], "handlers": ["press"]],
            ["op": "create", "id": 13, "kind": "text", "props": ["text": "One"]],
            ["op": "create", "id": 14, "kind": "text", "props": ["text": "Two"]],
            ["op": "children", "id": 11, "ids": [13]],
            ["op": "children", "id": 12, "ids": [14]],
            ["op": "children", "id": 10, "ids": [11, 12]],
            ["op": "roots", "ids": [10]],
            ["op": "frame", "id": 10, "x": 0.0, "y": 0.0, "w": 400.0, "h": 40.0],
        ], segments: [segmented(10, [11, 12])]))
        return (p, w, try XCTUnwrap(p.segments.control(of: 10)))
    }

    func testASegmentDrawsTheRunAndOmitsItFromItsName() throws {
        let (p, _, control) = try tablist()
        p.apply(wireBatch([
            ["op": "props", "id": 13, "clear": ["text"]],
            paragraphWithHiddenRun(13, before: "One", hidden: " (new)", after: ""),
        ]))
        XCTAssertEqual(control.label(forSegment: 0), "One (new)")
        let segment = try XCTUnwrap(control.accessibilityChildren()?.first as? NSAccessibilityElement)
        XCTAssertEqual(segment.accessibilityLabel(), "One")
    }

    func testSegmentFallbackTitlesUseChildLabelsAndKeepAriaHiddenRuns() throws {
        let (p, _, control) = try tablist()
        p.apply(wireBatch([
            ["op": "create", "id": 15, "kind": "view", "props": ["accessibilityLabel": "Inbox"]],
            ["op": "create", "id": 16, "kind": "view"],
            ["op": "children", "id": 11, "ids": [15]], ["op": "children", "id": 15, "ids": [13]],
            ["op": "children", "id": 12, "ids": [16]], ["op": "children", "id": 16, "ids": [14]],
            ["op": "props", "id": 14, "clear": ["text"]],
            paragraphWithHiddenRun(14, before: "Sent", hidden: " (local)", after: ""),
        ]))
        XCTAssertEqual(control.label(forSegment: 0), "Inbox")
        XCTAssertEqual(control.label(forSegment: 1), "Sent (local)")
    }

    func testARIAUnavailableTabStaysOperableInNativeSegments() throws {
        let (p, _, control) = try tablist()
        XCTAssertTrue(control.isEnabled(forSegment: 0), "ARIA does not suppress the native action")
        let top = try XCTUnwrap(control.accessibilityChildren() as? [NSObject])
        let children = top.count == 1
            ? (top[0].accessibilityAttributeValue(.children) as? [NSObject] ?? []) : top
        XCTAssertEqual(children.count, 2)
        XCTAssertEqual(children[0].accessibilityAttributeValue(.role) as? String, "AXRadioButton")
        XCTAssertEqual(children[0].accessibilityAttributeValue(.description) as? String, "One")
        XCTAssertTrue(children[0].accessibilityActionNames().contains(.press))
        XCTAssertEqual(children[0].accessibilityAttributeValue(.enabled) as? Bool, false, "VoiceOver's projected segment carries aria-disabled")
        XCTAssertEqual(children[1].accessibilityAttributeValue(.enabled) as? Bool, true)
        XCTAssertEqual(children[0].accessibilityAttributeValue(.identifier) as? String, "one")
        XCTAssertEqual(children[1].accessibilityAttributeValue(.identifier) as? String, "two")
        let ax = p.axElements(roots: [p.viewport])
        let projected = ax["elements"] as? [[String: Any]] ?? []
        XCTAssertEqual(projected.first { $0["name"] as? String == "One" }?["id"] as? UInt32, 11)
        XCTAssertEqual(projected.first { $0["name"] as? String == "Two" }?["id"] as? UInt32, 12)
        XCTAssertFalse(((ax["coverage"] as? [String: Any])?["limits"] as? [String] ?? []).contains("segments"))
        for prop in ["accessibilityElementsHidden", "inert"] {
            p.apply(wireBatch([["op": "props", "id": 10, "set": [prop: "true"]]]))
            let suppressed = p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]] ?? []
            XCTAssertFalse(suppressed.contains { [UInt32(11), 12].contains($0["id"] as? UInt32 ?? 0) })
            p.apply(wireBatch([["op": "props", "id": 10, "clear": [prop]]]))
            let restored = p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]] ?? []
            XCTAssertEqual(Set(restored.compactMap { $0["testId"] as? String }), ["one", "two"])
        }
        var pressed: [UInt32] = []
        p.onPress = { pressed.append($0) }
        XCTAssertTrue(p.segments.activate(try XCTUnwrap(p.views[11])) == true)
        XCTAssertEqual(pressed, [11])
        p.apply(wireBatch([["op": "props", "id": 11, "set": ["accessibilityDisabled": "false"]]]))
        XCTAssertEqual(children[0].accessibilityAttributeValue(.enabled) as? Bool, true, "clearing ARIA restores AXEnabled")
    }

    func testSegmentBezelFollowsTheGroupsAccent() throws {
        let (p, w, control) = try tablist()
        let group = try XCTUnwrap(p.views[10])
        let light = [48.0, 176, 199, 255], dark = [64.0, 200, 224, 255]
        w.appearance = NSAppearance(named: .aqua)
        p.apply(wireBatch([["op": "props", "id": 12, "set": ["accessibilitySelected": "true"]],
                           ["op": "style", "id": 10, "style": ["accent_color": [light, dark]]]]))
        XCTAssertEqual(control.selectedSegmentBezelColor, TextEngine.color(light))
        w.appearance = NSAppearance(named: .darkAqua)
        group.viewDidChangeEffectiveAppearance()
        XCTAssertEqual(control.selectedSegmentBezelColor, TextEngine.color(dark))
        p.apply(wireBatch([["op": "props", "id": 12, "set": ["accessibilitySelected": "false"]],
                           ["op": "props", "id": 11, "set": ["accessibilitySelected": "true"]]]))
        XCTAssertEqual(control.selectedSegment, 0)
        XCTAssertEqual(control.selectedSegmentBezelColor, TextEngine.color(dark))
        p.apply(wireBatch([["op": "style", "id": 10, "style": [:]]]))
        XCTAssertNil(control.selectedSegmentBezelColor)
        p.apply(wireBatch([["op": "style", "id": 10, "style": ["accent_color": light]]]))
        control.selectedSegmentBezelColor = .systemOrange
        p.apply(wireBatch([["op": "style", "id": 10, "style": [:]]]))
        XCTAssertEqual(control.selectedSegmentBezelColor, .systemOrange)
    }

    func testProjectedGroupsInheritTheParentsAccent() throws {
        let (p, window, node, act) = try paintedGroups()
        window.appearance = NSAppearance(named: .aqua)
        let group = try XCTUnwrap(p.segments.control(of: try node("period").id))
        let tabs = try XCTUnwrap(p.segments.control(of: try node("tabs").id))
        let automatic = try XCTUnwrap(p.segments.control(of: try node("pair").id))
        for control in [group, tabs] {
            XCTAssertEqual(control.selectedSegmentBezelColor, TextEngine.color([48, 176, 199, 255]))
        }
        XCTAssertNil(automatic.selectedSegmentBezelColor)
        window.appearance = NSAppearance(named: .darkAqua)
        XCTAssertEqual(group.selectedSegmentBezelColor, TextEngine.color([64, 200, 224, 255]))
        try act("flip")
        XCTAssertNil(group.selectedSegmentBezelColor)
    }

    func testAppearanceNoneRestoresAuthoredTabsAndTheirActions() throws {
        for (role, group, member) in [("tablist", "tabs", "tab-"), ("radiogroup", "pair", "pair-")] { try appearanceNone(role, group, member) }
    }

    /// The presses the presenter heard, in order, before they reached the runner.
    private var pressed: [UInt32] = []

    /// tests/fixtures/painted-groups.contract in a window: a radio group's or
    /// a tablist's keys and Tab stop are the kernel's (LLP 1166.000), so the
    /// groups are booted, not written as a batch. `node` finds a node by its
    /// `testId`; `act` presses one of the fixture's own buttons in the runner,
    /// changing what its groups show.
    private func paintedGroups() throws -> (p: Presenter, w: NSWindow, node: (String) throws -> NodeView, act: (String) throws -> Void) {
        _ = NSApplication.shared
        let plan = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_PAINTED_GROUPS_PLAN"], "build.mjs --test compiles tests/fixtures/painted-groups.contract")
        let session = ExactApp.shared.makeSession(label: "painted-groups-" + UUID().uuidString)
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        let mount = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 400)), view = ExactView(session: session)
        w.contentView = mount
        view.frame = mount.bounds; mount.addSubview(view)
        addTeardownBlock { w.close(); session.destroy() }
        XCTAssertNil(session.boot(plan: try Data(contentsOf: URL(fileURLWithPath: plan)), size: CGSize(width: 400, height: 400)).error)
        let p = session.presenter, press = p.onPress
        p.onPress = { [unowned self] id in pressed.append(id); press?(id) }
        let node = { (testId: String) in try XCTUnwrap(p.views.values.first { $0.props["testId"] == testId }, testId) }
        return (p, w, node, { session.apply(session.runtime.press(try node($0).id, now: session.now())) })
    }

    /// An authored radio group of native buttons: an arrow at one's own
    /// `NSButton` presses the next and gives that one's `NSButton` the focus;
    /// a right-to-left group swaps Left and Right; a hidden radio is neither
    /// the Tab stop nor an arrow's target.
    func testAnAuthoredGroupOfNativeRadiosMovesTheirOwnFocus() throws {
        let (p, w, node, act) = try paintedGroups()
        try act("paint")
        XCTAssertNil(p.segments.control(of: try node("period").id))
        let (day, week, month) = (try node("period-Day").id, try node("period-Week").id, try node("period-Month").id)
        let button = { (id: UInt32) in try XCTUnwrap(p.controls.controls[id] as? NativeButtonMac) }
        func arrow(_ code: UInt16, at id: UInt32) throws {
            let character = String(UnicodeScalar([123: 0xF702, 124: 0xF703, 125: 0xF701, 126: 0xF700][Int(code)]!)!)
            let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [.numericPad, .function], timestamp: 0, windowNumber: w.windowNumber,
                                         context: nil, characters: character, charactersIgnoringModifiers: character, isARepeat: false, keyCode: code)!
            try button(id).keyDown(with: event)
        }
        XCTAssertTrue(w.makeFirstResponder(try button(day)))
        try arrow(124, at: day)
        XCTAssertEqual(pressed, [week])
        XCTAssertTrue(w.firstResponder === (try button(week)), "the pressed radio's own NSButton takes the focus")
        try act("flip")
        pressed = []
        try arrow(124, at: week)
        try arrow(123, at: week)
        XCTAssertEqual(pressed, [day, month], "right-to-left: Right is the previous radio, Left the next")
        try act("flip")
        try act("hide")
        try act("choose-Month")
        pressed = []
        try arrow(125, at: week)
        XCTAssertEqual(pressed, [day], "the hidden radio is passed over")
        // While a member has the focus it is the stop whatever is checked
        // (LLP 1166.000 D1): the focus leaves the group first.
        XCTAssertTrue(w.makeFirstResponder(nil))
        XCTAssertEqual([day, week, month].map { p.views[$0]!.ariaRadioTabStop }, [true, false, false], "a hidden checked radio is not the stop")
    }

    private func appearanceNone(_ role: String, _ group: String, _ member: String) throws {
        let (p, _, node, act) = try paintedGroups()
        let owner = try node(group).id
        XCTAssertNotNil(p.segments.control(of: owner))
        try act("paint")
        XCTAssertNil(p.segments.control(of: owner))
        let (one, two) = (try node(member + "One"), try node(member + "Two"))
        XCTAssertFalse(one.isHidden)
        pressed = []
        p.press(one.id)
        XCTAssertEqual(pressed, [one.id])
        // An authored radio group keeps WAI-ARIA's keys: one Tab stop, and the
        // arrows press the next or previous radio, wrapping.
        if role == "radiogroup" {
            XCTAssertEqual([one, two].map(\.ariaRadioTabStop), [true, false], "none checked: the first is the stop")
            XCTAssertFalse(two.tabbable)
            pressed = []
            XCTAssertTrue(p.controls.roleKey(one, "ArrowDown", held: ""))
            XCTAssertTrue(p.controls.roleKey(one, "ArrowUp", held: ""))
            XCTAssertEqual(pressed, [two.id, two.id])
        } else {
            XCTAssertNil(one.ariaRadioGroup)
        }
        try act("paint")
        XCTAssertNotNil(p.segments.control(of: owner))
    }

    private func drain() {
        let delivered = expectation(description: "intrinsic size delivered after the batch")
        DispatchQueue.main.async { delivered.fulfill() }
        wait(for: [delivered], timeout: 2)
    }

    /// The kernel asks AppKit's control for its size before the layout that places it (`SegmentedMeasureCache`): a
    /// booted tablist of tabs smaller than the control has the control's size in its first layout, one of native
    /// buttons' symbols (`add`, AppKit's `plus`) keeps its first size, and the controls' reports lay nothing out.
    func testATablistHasItsControlsSizeInTheFirstLayout() throws {
        _ = NSApplication.shared
        let bytes = try plan("""
        component App
          state choice = "a"
          action choose(value: string)
            choice = value
          view
            column align-items="flex-start" testId="page"
              row role="tablist" aria-label="Choice" testId="choices"
                button role="tab" appearance="none" aria-selected=(choice == "a") press=choose("a")
                  text "A" font-size=8
                button role="tab" appearance="none" aria-selected=(choice == "b") press=choose("b")
                  text "B" font-size=8
              row role="tablist" aria-label="Symbols" testId="symbols"
                button role="tab" aria-label="Add" aria-selected=(choice == "a") press=choose("a")
                  image "symbol:add"
                button role="tab" aria-label="Like" aria-selected=(choice == "b") press=choose("b")
                  image "symbol:heart"

        """)
        let session = ExactApp.shared.makeSession(label: "segmented-first-layout")
        defer { session.destroy() }
        let view = ExactView(session: session)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        defer { window.close() }
        XCTAssertNil(session.boot(plan: bytes, size: CGSize(width: 400, height: 300)).error)
        let list = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "choices" })
        let own = try XCTUnwrap(session.presenter.segments.control(of: list.id)).intrinsicContentSize
        XCTAssertEqual(list.bounds.width, own.width, accuracy: 0.5, "AppKit's width in the first layout")
        XCTAssertEqual(list.bounds.height, own.height, accuracy: 0.5, "and its height")
        let symbols = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "symbols" })
        XCTAssertNotNil(session.presenter.segments.control(of: symbols.id), "symbols are segments too")
        let first = symbols.bounds.size
        let booted = try kernelLayouts(session)
        // The reports go a turn after the batch, and are applied in the next
        drain(); drain()
        XCTAssertEqual(try kernelLayouts(session), booted, "the reports lay nothing out")
        XCTAssertEqual(symbols.bounds.size, first, "the symbols keep their first size")
    }

    private func plan(_ source: String) throws -> Data {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try source.write(to: dir.appendingPathComponent("app.contract"), atomically: true, encoding: .utf8)
        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"]))
        compiler.arguments = ["build", dir.appendingPathComponent("app.contract").path, "-o", dir.appendingPathComponent("app.plan").path]
        try compiler.run(); compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)
        return try Data(contentsOf: dir.appendingPathComponent("app.plan"))
    }

    /// The kernel layouts the session has run, which a development build counts from boot (`perf`).
    private func kernelLayouts(_ session: ExactSession) throws -> Int {
        let reply = session.agent("{\"op\":\"perf\"}")
        let object = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(reply.utf8)) as? [String: Any], reply)
        let counts = (object["work"] as? [String: Any])?["counts"] as? [String: Any]
        return try XCTUnwrap(counts?["kernelLayouts"] as? Int, reply)
    }

    /// A request that misses the cache is measured on main; when the session's traits change while it waits, the
    /// measurement taken at the new traits is kept for them, and answers the request the change asks again.
    func testAMeasurementTakenAtNewTraitsWhileItsRequestWaitedIsKeptForThem() throws {
        _ = NSApplication.shared
        let cache = SegmentedMeasureCache()
        let surface = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 100))
        cache.configure(try XCTUnwrap(NSAppearance(named: .aqua)), scale: 2, in: surface)
        let original = try XCTUnwrap(ControlLink.measureSegments)
        defer { ControlLink.measureSegments = original }
        var measured = 0
        ControlLink.measureSegments = { request, view in
            measured += 1
            // The traits change as the request waits for main
            if measured == 1 { cache.configure(NSAppearance(named: .darkAqua)!, scale: 2, in: surface) }
            return original(request, view)
        }
        let request = SegmentedMeasureRequest(faces: [.title("One"), .title("Two")], controlSize: "medium")
        XCTAssertNil(cache.answer(request), "asked at the old traits")
        let size = try XCTUnwrap(cache.answer(request), "asked again at the new traits")
        XCTAssertEqual(measured, 1, "the measurement at the new traits answers it")
        XCTAssertEqual(size, original(request, surface))
    }

    /// The control of segments the kernel reads is the size its measurer gave for them and reports nothing; it fills
    /// the content box, padding around it, and a group the kernel keeps as authored gives its tabs back. A control a
    /// hatch sizes, or of segments only the drawn control has (`reports`), reports its own size.
    func testSegmentsTheKernelReadsReportNothingAndOthersTheirOwnSize() throws {
        _ = NSApplication.shared
        let p = Presenter()
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = p.viewport
        defer { p.reset(); w.close() }
        var reports: [CGSize?] = []
        p.onIntrinsic = { sizes in
            for (id, size) in sizes where id == 10 { reports.append(size) }
        }
        p.apply(wireBatch([
            ["op": "create", "id": 10, "kind": "view", "props": ["accessibilityRole": "tablist"]],
            ["op": "create", "id": 11, "kind": "button", "props": ["accessibilityRole": "tab", "accessibilitySelected": "true"], "handlers": ["press"]],
            ["op": "create", "id": 12, "kind": "button", "props": ["accessibilityRole": "tab"], "handlers": ["press"]],
            ["op": "create", "id": 14, "kind": "text", "props": ["text": "One"]],
            ["op": "create", "id": 16, "kind": "text", "props": ["text": "Two"]],
            ["op": "children", "id": 11, "ids": [14]],
            ["op": "children", "id": 12, "ids": [16]],
            ["op": "children", "id": 10, "ids": [11, 12]],
            ["op": "roots", "ids": [10]],
            ["op": "frame", "id": 10, "x": 0.0, "y": 0.0, "w": 400.0, "h": 16.0],
        ], segments: [segmented(10, [11, 12])]))
        let owner = try XCTUnwrap(p.views[10])
        let control = try XCTUnwrap(p.segments.control(of: 10))
        drain()
        XCTAssertTrue(reports.isEmpty, "the measurer gave its size")
        XCTAssertEqual(control.frame, owner.contentBox(), "the kernel owns the box")
        let height = control.intrinsicContentSize.height
        p.apply(wireBatch([["op": "style", "id": 10, "style": ["box_sizing": "border-box", "padding_top": 6.0, "padding_bottom": 4.0]],
                           ["op": "frame", "id": 10, "x": 0.0, "y": 0.0, "w": 300.0, "h": Double(height + 10)],
                           contentOp(10, 300, Double(height + 10), padding: [6, 0, 4, 0])]))
        XCTAssertEqual(control.frame, owner.contentBox())
        XCTAssertEqual(control.frame.height, height, "the padding does not squash the control")
        // A hatch's segment width sizes the control: it reports its size, and withdraws it when the width goes
        control.setWidth(120, forSegment: 0)
        p.segments.sync()
        drain()
        XCTAssertEqual(reports.last ?? nil, control.intrinsicContentSize)
        control.setWidth(0, forSegment: 0)
        p.segments.sync()
        drain()
        XCTAssertEqual(reports.count, 2)
        XCTAssertNil(reports.last ?? nil)
        // Segments only the drawn control has report its size
        p.apply(wireBatch([], segments: [segmented(10, [11, 12], reports: true)]))
        drain()
        XCTAssertEqual(reports.last ?? nil, control.intrinsicContentSize)
        let replaced = try XCTUnwrap(p.segments.control(of: 10))
        p.apply(wireBatch([["op": "props", "id": 10,
                            "set": ["accessibilityRole": "tablist", "accessibilityOrientation": "vertical"]]], segments: [authored(10)]))
        drain()
        XCTAssertEqual(reports.count, 3, "a group the kernel no longer draws a control for is told nothing")
        XCTAssertNil(control.superview)
        XCTAssertNil(replaced.superview)
        XCTAssertFalse(try XCTUnwrap(p.views[11]).isHidden)
    }

    /// A segment shows the words of the children that stay, a leaving one's none, and is named by its tab's name,
    /// which an `aria-label` that says more gives it (LLP 1116 D6). A group whose control goes as it leaves the role
    /// reports nothing: the runtime forgets what it said of it.
    func testSegmentsShowTheirTabsWordsAndNamesAndRetireWithoutAReport() throws {
        let (p, _, control) = try tablist()
        var reports: [CGSize?] = []
        p.onIntrinsic = { sizes in
            for (id, size) in sizes where id == 10 { reports.append(size) }
        }
        p.apply(wireBatch([
            ["op": "create", "id": 15, "kind": "text", "props": ["text": "More"]],
            ["op": "children", "id": 11, "ids": [13, 15]],
        ]))
        XCTAssertEqual(control.label(forSegment: 0), "One More")
        p.apply(wireBatch([["op": "exit", "id": 15]]))
        XCTAssertEqual(control.label(forSegment: 0), "One", "a leaving child shows in no segment")
        p.apply(wireBatch([["op": "props", "id": 12, "set": ["accessibilityRole": "tab", "testId": "two", "accessibilityLabel": "Second"]]]))
        let second = try XCTUnwrap(control.accessibilityChildren()?.last as? NSAccessibilityElement)
        XCTAssertEqual(control.label(forSegment: 1), "Two", "its words")
        XCTAssertEqual(second.accessibilityLabel(), "Second", "its name")
        drain()
        let shown = reports.count
        p.apply(wireBatch([["op": "props", "id": 10, "set": ["accessibilityRole": "group"]]], segments: [authored(10)]))
        drain()
        XCTAssertNil(p.segments.control(of: 10))
        XCTAssertEqual(reports.count, shown, "a group that left the role reports nothing")
    }
}
#endif
