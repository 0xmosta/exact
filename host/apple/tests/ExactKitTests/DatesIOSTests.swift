#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactControls

/// HTML's empty date field on iOS (bench t7-wizard, 2026-10-08; LLP
/// 1115.000 D13.1): a `UIDatePicker` always holds a date, so while the bound
/// value is "" its content is masked under the platform's pill, which holds
/// the author's `placeholder` and, with none, no words: never today's date,
/// and never a browser's `mm/dd/yyyy`. It still takes the tap that opens it.
/// UIKit, so a simulator runs it: bun host/apple/build.mjs --test --ios
final class DatesIOSTests: XCTestCase {
    /// `sendActions(for:)` reaches the picker's target through the
    /// application, which the bare XCTest agent does not have: there it
    /// sends nothing, so these run hosted.
    static let actions = "UIKit sends a control's actions through the app, which only a hosted run has"

    func testAFocusHandlerDisablingOrMakingThePickerInertLeavesItEmpty() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", Self.actions) }
        for prop in ["disabled", "inert"] {
            let p = Presenter()
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
            defer { window.isHidden = true; p.onFocus = nil; p.onControlValue = nil }
            p.viewport.frame = window.bounds
            window.addSubview(p.viewport)
            window.makeKeyAndVisible()
            p.apply(wireBatch([
                ["op": "create", "id": 1, "kind": "view"],
                ["op": "create", "id": 2, "kind": "control",
                 "props": ["type": "time", "value": "", "min": "09:30", "max": "09:30"],
                 "handlers": ["focus", "input", "change"], "style": [:]],
                ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
                ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 400, "h": 400],
                ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 300, "h": 34],
            ]))
            let owner = try XCTUnwrap(p.views[2])
            let picker = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker)
            let changed = prop == "inert" ? 1 : 2
            var focused: [UInt32] = [], values: [String] = []
            p.onFocus = { id in
                focused.append(id)
                p.apply(wireBatch([["op": "props", "id": changed, "set": [prop: "true"]]]))
            }
            p.onControlValue = { id, value, input, change in
                XCTAssertTrue(input && change)
                values.append(value)
                p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
            }
            picker.sendActions(for: .editingDidBegin)
            XCTAssertEqual(focused, [2])
            XCTAssertTrue(p.views[2] === owner && p.controls.controls[2] === picker)
            XCTAssertEqual(picker.isEnabled, prop != "disabled")
            XCTAssertEqual(owner.inert, prop == "inert")
            XCTAssertEqual(values, [], "a focus handler setting \(prop) prevents acceptance")
            XCTAssertTrue(picker.empty)
            XCTAssertEqual(owner.props["value"], "")
            p.onFocus = nil
            p.apply(wireBatch([["op": "props", "id": changed, "clear": [prop]]]))
            picker.sendActions(for: .editingDidBegin)
            XCTAssertEqual(values, ["09:30"], "the enabled picker accepts its value when reopened")
            XCTAssertFalse(picker.empty)
            XCTAssertEqual(owner.props["value"], "09:30")
        }
    }

    func testAFocusHandlerGivingThePickerTheAuthorsLookLeavesItEmpty() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", Self.actions) }
        let p = Presenter()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true; p.onFocus = nil; p.onControlValue = nil }
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "control",
             "props": ["type": "time", "value": "", "min": "09:30", "max": "09:30"],
             "handlers": ["focus", "input", "change"], "style": [:]],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 400, "h": 400],
            ["op": "frame", "id": 2, "x": 20, "y": 20, "w": 300, "h": 34],
        ]))
        let picker = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker)
        XCTAssertNotNil(picker.window)
        var values: [String] = []
        // `appearance: none` takes the picker out of the window and keeps it as the node's control.
        p.onFocus = { _ in p.apply(wireBatch([["op": "style", "id": 2, "style": ["appearance": "none"]]])) }
        p.onControlValue = { _, value, _, _ in values.append(value) }
        picker.sendActions(for: .editingDidBegin)
        XCTAssertTrue(p.controls.controls[2] === picker)
        XCTAssertNil(picker.window)
        XCTAssertEqual(values, [], "a picker the focus handler took off screen accepts nothing")
        XCTAssertTrue(picker.empty)
    }

    func testAFocusHandlerReplacingThePickerDoesNotAcceptTheDetachedPickersValue() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", Self.actions) }
        let p = Presenter()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true; p.onFocus = nil; p.onControlValue = nil }
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "control",
             "props": ["type": "datetime-local", "value": "", "min": "2026-11-12T09:30", "max": "2026-11-12T09:30"],
             "handlers": ["focus", "input", "change"], "style": [:]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 20, "y": 20, "w": 300, "h": 34],
        ]))
        let owner = try XCTUnwrap(p.views[1])
        let picker = try XCTUnwrap(p.controls.controls[1] as? BoundDatePicker)
        var focused: [UInt32] = [], values: [String] = []
        p.onFocus = { id in
            focused.append(id)
            p.apply(wireBatch([["op": "props", "id": id,
                               "set": ["type": "time", "min": "09:30", "max": "09:30"]]]))
        }
        p.onControlValue = { id, value, input, change in
            XCTAssertTrue(input && change)
            values.append(value)
            p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
        }
        picker.sendActions(for: .editingDidBegin)
        XCTAssertEqual(focused, [1])
        XCTAssertTrue(p.views[1] === owner)
        let replacement = try XCTUnwrap(p.controls.controls[1] as? BoundDatePicker)
        XCTAssertFalse(replacement === picker)
        XCTAssertNil(picker.superview)
        XCTAssertEqual(values, [], "opening the detached picker cannot report a value for its replacement")
        XCTAssertTrue(replacement.empty)
        XCTAssertEqual(owner.props["value"], "")
        p.onFocus = nil
        replacement.sendActions(for: .editingDidBegin)
        XCTAssertEqual(values, ["09:30"], "the replacement accepts its own bounds when it opens")
        XCTAssertFalse(replacement.empty)
        XCTAssertEqual(owner.props["value"], "09:30")
    }

    func testOpeningAnEmptyTimeAcceptsItsInitialValueAndAnEmptyDateNone() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", Self.actions) }
        let p = Presenter()
        // A picker accepts a value only on screen, as a tap requires.
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true; p.onControlValue = nil }
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([
            ["op": "create", "id": 9, "kind": "view"], ["op": "roots", "ids": [9]],
            ["op": "frame", "id": 9, "x": 0, "y": 0, "w": 400, "h": 400],
        ]))
        for (i, kind) in ["date", "time", "datetime-local"].enumerated() {
            let id = i + 1
            let value = kind == "date" ? "2026-11-12" : kind == "time" ? "14:30" : "2026-11-12T14:30"
            p.apply(wireBatch([
                ["op": "create", "id": id, "kind": "control",
                 "props": ["type": kind, "value": "", "min": value, "max": value], "handlers": ["input", "change"], "style": [:]],
                ["op": "children", "id": 9, "ids": Array(1...id)],
                ["op": "frame", "id": id, "x": 20, "y": 20 + 40 * i, "w": 300, "h": 34],
            ]))
            let picker = try XCTUnwrap(p.controls.controls[UInt32(id)] as? BoundDatePicker)
            XCTAssertNotNil(picker.window)
            var values: [String] = []
            p.onControlValue = { _, value, input, change in
                XCTAssertTrue(input && change)
                values.append(value)
            }
            if kind == "date" {
                picker.sendActions(for: .editingDidBegin)
                XCTAssertEqual(values, [], "an empty date writes nothing until a day is chosen in Exact's calendar")
                XCTAssertTrue(picker.empty)
                p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
                picker.sendActions(for: .editingDidBegin)
                XCTAssertEqual(values, [], "opening a filled date sends no change")
                XCTAssertEqual(DateValue.shown(kind, picker), value)
                XCTAssertEqual(p.views[UInt32(id)]?.props["value"], value)
                continue
            }
            for _ in 0..<2 {
                XCTAssertTrue(picker.empty)
                picker.sendActions(for: .editingDidBegin)
                XCTAssertEqual(values, [value])
                XCTAssertEqual(DateValue.shown(kind, picker), value)
                XCTAssertFalse(picker.empty)
                picker.sendActions(for: .editingDidBegin)
                XCTAssertEqual(values, [value], "opening a filled picker sends no change")
                p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
                p.apply(wireBatch([["op": "props", "id": id, "set": ["value": ""]]]))
                values.removeAll()
            }
            p.apply(wireBatch([["op": "props", "id": id, "clear": ["min", "max"]]]))
            let before = DateValue.format(kind, DateValue.initial(kind))
            picker.sendActions(for: .editingDidBegin)
            let after = DateValue.format(kind, DateValue.initial(kind))
            XCTAssertEqual(values.count, 1)
            XCTAssertTrue([before, after].contains(try XCTUnwrap(values.first)), "a cleared picker starts at now, not its previous value")
            XCTAssertEqual(DateValue.shown(kind, picker), values.first)
        }
    }

    func testEmptyDateValuesReachTheElementsVoiceOverActuallyReads() throws {
        guard Presenter.axRuntimeLoaded else { throw missing("accessibility", "UIKit's accessibility runtime is not loaded") }
        let p = Presenter()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true }
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        var ops: [[String: Any]] = [["op": "create", "id": 1, "kind": "view"]]
        for (i, kind) in ["date", "time", "datetime-local"].enumerated() {
            let id = i + 2
            ops += [["op": "create", "id": id, "kind": "control", "props": ["type": kind, "value": "", "placeholder": "Add a date", "testId": kind]],
                ["op": "frame", "id": id, "x": 20, "y": 20 + 60 * i, "w": 300, "h": 34]]
        }
        ops += [["op": "children", "id": 1, "ids": [2, 3, 4]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 400, "h": 400]]
        p.apply(wireBatch(ops))
        window.layoutIfNeeded()
        func elements(_ id: Int) -> [[String: Any]] {
            (p.axElements(roots: [p.viewport])["elements"] as? [[String: Any]] ?? []).filter { ($0["id"] as? UInt32) == UInt32(id) }
        }
        for id in 2...4 {
            let rows = elements(id)
            XCTAssertFalse(rows.isEmpty, "the native picker is exposed")
            XCTAssertTrue(rows.allSatisfy { $0["value"] as? String == "Add a date" }, "\(rows)")
            // Exact's own elements say it, standing for UIKit's, whose classes
            // are their own: public API, no runtime subclass.
            let picker = try XCTUnwrap(p.controls.controls[UInt32(id)] as? BoundDatePicker)
            let standIns = try XCTUnwrap(picker.accessibilityElements as? [EmptyDateElement])
            XCTAssertEqual(standIns.count, rows.count)
            for element in standIns {
                let native = try XCTUnwrap(element.native)
                XCTAssertFalse(NSStringFromClass(type(of: native)).hasPrefix("ExactEmptyDate_"))
                XCTAssertNotEqual(native.accessibilityValue, "Add a date", "UIKit's element is left as it is")
                XCTAssertEqual(element.accessibilityLabel, native.accessibilityLabel)
                XCTAssertEqual(element.accessibilityTraits, native.accessibilityTraits)
                XCTAssertEqual(element.accessibilityFrame, native.accessibilityFrame)
                XCTAssertEqual(element.accessibilityActivationPoint, native.accessibilityActivationPoint, "VoiceOver's tap lands on UIKit's content")
            }
        }
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["placeholder": "Choose a day"]]]))
        window.layoutIfNeeded()
        XCTAssertEqual(elements(2).compactMap { $0["value"] as? String }, ["Choose a day"])
        p.apply(wireBatch([["op": "props", "id": 2, "clear": ["placeholder"]]]))
        window.layoutIfNeeded()
        XCTAssertEqual(elements(2).count, 1)
        XCTAssertTrue(elements(2).allSatisfy { $0["value"] == nil }, "no placeholder means no date value")
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": "2026-01-02"]]]))
        window.layoutIfNeeded()
        let dateRows = elements(2)
        XCTAssertFalse(dateRows.isEmpty)
        XCTAssertTrue(dateRows.allSatisfy { ($0["value"] as? String)?.contains("2026") == true }, "a bound date restores UIKit's value: \(dateRows)")
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": "", "placeholder": "Add again"]]]))
        window.layoutIfNeeded()
        XCTAssertEqual(elements(2).compactMap { $0["value"] as? String }, ["Add again"])
        let picker = try XCTUnwrap(p.controls.controls[2] as? UIDatePicker)
        picker.setDate(try XCTUnwrap(DateValue.parse("date", "2026-01-02")), animated: false)
        picker.sendActions(for: .valueChanged)
        window.layoutIfNeeded()
        XCTAssertTrue(elements(2).allSatisfy { ($0["value"] as? String)?.contains("2026") == true }, "a user choice restores UIKit's value")
    }

    func testDateTimeAndDatetimeAlignTheirCompactControlWithinTheAuthoredWidth() throws {
        let p = Presenter(), window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true }
        p.viewport.frame = window.bounds; window.addSubview(p.viewport); window.makeKeyAndVisible()
        for (i, kind) in ["date", "time", "datetime-local"].enumerated() {
            let id = i + 1
            p.apply(wireBatch([
                ["op": "create", "id": id, "kind": "control", "props": ["type": kind], "style": [:]],
                ["op": "roots", "ids": Array(1...id)],
                ["op": "frame", "id": id, "x": 20.0, "y": Double(i * 80), "w": 340.0, "h": 60.0],
            ]))
            let control = try XCTUnwrap(p.controls.controls[UInt32(id)] as? UIDatePicker)
            for (alignment, direction, edge) in [("left", "ltr", "left"), ("right", "ltr", "right"),
                                                 ("start", "rtl", "right"), ("end", "rtl", "left"), ("center", "ltr", "center")] {
                p.apply(wireBatch([["op": "style", "id": id, "style": ["text_align": alignment, "direction": direction, "written": ["text_align"]]]]))
                let owner = try XCTUnwrap(p.views[UInt32(id)]), box = owner.contentBox()
                let x = edge == "left" ? box.minX : edge == "right" ? box.maxX - control.frame.width : box.midX - control.frame.width / 2
                XCTAssertEqual(control.frame.minX, x, accuracy: 0.5, "\(kind) \(alignment) \(direction)")
                XCTAssertEqual(control.frame.midY, box.midY, accuracy: 0.5)
            }
        }
    }

    func testAnEmptyDateShowsItsAuthorsPlaceholderOrNoWordsNeverToday() throws {
        let p = Presenter()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        defer { window.isHidden = true }
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        // Two empty dates as a batch gives them: one with a placeholder.
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "props": ["id": "page"]],
            ["op": "create", "id": 2, "kind": "control", "props": ["type": "date", "value": ""], "handlers": ["change"], "style": [:]],
            ["op": "create", "id": 3, "kind": "control", "props": ["type": "date", "value": "", "placeholder": "Add a date"], "handlers": ["change"], "style": [:]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 400.0, "h": 400.0],
            ["op": "frame", "id": 2, "x": 20.0, "y": 20.0, "w": 160.0, "h": 34.0],
            ["op": "frame", "id": 3, "x": 20.0, "y": 80.0, "w": 160.0, "h": 34.0],
        ]))
        let bare = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker), said = try XCTUnwrap(p.controls.controls[3] as? BoundDatePicker)
        bare.layoutIfNeeded(); said.layoutIfNeeded()
        XCTAssertEqual(try XCTUnwrap(bare.placeholderShown, "an empty picker shows its pill").text, "", "with no placeholder, no words: not a date format")
        // No words at all: across the pill's middle every pixel is the
        // pill's fill, with nothing of today's date under it.
        let pill = try XCTUnwrap(bare.placeholderShown).frame
        let format = UIGraphicsImageRendererFormat(); format.scale = 1; format.opaque = true
        let drawn = UIGraphicsImageRenderer(bounds: bare.bounds, format: format).image { context in
            UIColor.white.setFill(); context.fill(bare.bounds)
            bare.layer.render(in: context.cgContext)
        }
        let cg = try XCTUnwrap(drawn.cgImage), w = cg.width, h = cg.height
        var data = [UInt8](repeating: 0, count: w * h * 4)
        let bitmap = try XCTUnwrap(CGContext(data: &data, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                                             bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        bitmap.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        var seen = Set<[UInt8]>()
        for y in [Int(pill.midY) - 3, Int(pill.midY), Int(pill.midY) + 3] where y >= 0 && y < h {
            for x in Int(pill.minX + 10)..<Int(pill.maxX - 10) where x >= 0 && x < w { seen.insert(Array(data[(y * w + x) * 4..<(y * w + x) * 4 + 4])) }
        }
        XCTAssertEqual(seen.count, 1, "one colour across the pill: \(seen)")
        XCTAssertTrue(seen.allSatisfy { CapturePixels.opaque($0, at: 0) }, "the pill's fill is opaque")
        XCTAssertNotEqual(seen.first, [255, 255, 255, 255], "the pill's fill, not the page")
        XCTAssertEqual(try XCTUnwrap(said.placeholderShown).text, "Add a date", "the author's placeholder, in the platform's pill")
        // The words follow the prop, and go with it.
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["placeholder": "No date"], "clear": []]]))
        said.layoutIfNeeded()
        XCTAssertEqual(said.placeholderShown?.text, "No date")
        p.apply(wireBatch([["op": "props", "id": 3, "set": [:], "clear": ["placeholder"]]]))
        said.layoutIfNeeded()
        XCTAssertEqual(said.placeholderShown?.text, "")

        let picker = try XCTUnwrap(p.controls.makeDate("date") as? BoundDatePicker)
        picker.locale = Locale(identifier: "en_US")
        picker.frame = CGRect(x: 20, y: 140, width: 160, height: 34)
        window.addSubview(picker)
        picker.layoutIfNeeded()
        let fitted = picker.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        picker.empty = true
        picker.layoutIfNeeded()
        let shown = try XCTUnwrap(picker.placeholderShown, "an empty picker shows its pill")
        XCTAssertEqual(shown.text, "", "no words of Exact's own")
        XCTAssertGreaterThan(shown.frame.width, 0, "the pill has a size")
        XCTAssertGreaterThan(shown.frame.height, 0)
        XCTAssertEqual(picker.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize), fitted,
                       "the placeholder takes no part in the picker's measured size")
        XCTAssertEqual(picker.accessibilityValue, picker.placeholder, "VoiceOver hears the placeholder")
        XCTAssertFalse(picker.subviews.isEmpty)
        for view in picker.subviews {
            XCTAssertNotNil(view.layer.mask, "today's date is masked out whole")
            XCTAssertTrue(view.alpha == 1 && !view.isHidden, "and its content stays in place under the mask")
        }
        let middle = CGPoint(x: picker.bounds.midX, y: picker.bounds.midY)
        XCTAssertTrue(picker.hitTest(middle, with: nil) === picker, "a tap on the pill opens Exact's calendar, not UIKit's")
        XCTAssertEqual(DateValue.shown("date", picker), "", "the value it reports is HTML's empty one")
        picker.empty = false
        picker.layoutIfNeeded()
        XCTAssertNil(picker.placeholderShown, "a value takes the pill away")
        XCTAssertTrue(picker.subviews.allSatisfy { $0.layer.mask == nil }, "and shows the picker's own content")
        let hit = try XCTUnwrap(picker.hitTest(middle, with: nil), "a tap on a filled date lands in the picker")
        XCTAssertTrue(hit !== picker && hit.isDescendant(of: picker), "on UIKit's own content, which opens its calendar")
    }
}

/// An empty date's calendar (expo/exact#3327; LLP 1115.000 D13.1): a
/// `UICalendarView` with no day selected, which writes nothing until a day is
/// chosen, today included, and shows what UIKit's own picker would.
extension DatesIOSTests {
    /// A window whose root controller presents the calendar, showing empty
    /// dates 2 and 3, the second hearing `blur`, in `en_US`.
    private func emptyDates(_ scene: UIWindowScene, _ handlers: [String], session: ExactSession? = nil) throws -> (Presenter, UIWindow) {
        let host = UIViewController(), window = UIWindow(windowScene: scene), p = session?.presenter ?? Presenter()
        window.rootViewController = host
        window.makeKeyAndVisible()
        p.viewport.frame = host.view.bounds
        host.view.addSubview(p.viewport)
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view"],
            ["op": "create", "id": 2, "kind": "control", "props": ["type": "date", "value": ""], "handlers": handlers, "style": [:]],
            ["op": "create", "id": 3, "kind": "control", "props": ["type": "date", "value": ""], "handlers": handlers + ["blur"], "style": [:]],
            ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": Double(window.bounds.width), "h": Double(window.bounds.height)],
            ["op": "frame", "id": 2, "x": 24, "y": 120, "w": 200, "h": 44],
            ["op": "frame", "id": 3, "x": 24, "y": 180, "w": 200, "h": 44],
        ]))
        for id: UInt32 in [2, 3] { try XCTUnwrap(p.controls.controls[id] as? BoundDatePicker).locale = Locale(identifier: "en_US") }
        return (p, window)
    }

    private func waitForCalendar(_ picker: BoundDatePicker, open: Bool) {
        waitFor(open ? "the calendar to present" : "the calendar to close", cap: 15) {
            guard let pop = picker.emptyPopover else { return !open && picker.window?.rootViewController?.presentedViewController == nil }
            return open && pop.presentingViewController != nil && !pop.isBeingPresented && pop.transitionCoordinator == nil
        }
        waitForMainQueue()
    }

    /// Today on the wall clock, as HTML writes it and as a picker at UTC holds it, read apart from Exact.
    private func wallToday() throws -> (value: String, date: Date) {
        var calendar = Calendar(identifier: .gregorian)
        let day = calendar.dateComponents([.year, .month, .day], from: Date())
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let value = String(format: "%04d-%02d-%02d", try XCTUnwrap(day.year), try XCTUnwrap(day.month), try XCTUnwrap(day.day))
        return (value, try XCTUnwrap(calendar.date(from: day)))
    }

    /// A colour's channels (0–255) as `view` draws it.
    private func rgb(_ color: UIColor?, in view: UIView) -> [CGFloat] {
        var (r, g, b, a) = (CGFloat(0), CGFloat(0), CGFloat(0), CGFloat(0))
        _ = color?.resolvedColor(with: view.traitCollection).getRed(&r, green: &g, blue: &b, alpha: &a)
        return [r, g, b, a].map { ($0 * 255).rounded() }
    }

    /// UIKit drops a presentation from a controller being dismissed, untold, and from one whose
    /// container is, though that controller is not itself being dismissed: an empty date there
    /// opens no calendar, and its targets hear the end.
    func testAnEmptyDateInASheetBeingDismissedOpensNoCalendar() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", Self.actions) }
        let (p, window) = try emptyDates(scene, [])
        defer { window.rootViewController?.dismiss(animated: false); window.isHidden = true }
        let picker = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker), home = try XCTUnwrap(p.viewport.superview)
        var log: [String] = []
        for (event, name) in [(UIControl.Event.editingDidBegin, "began"), (.editingDidEnd, "ended")] {
            picker.addAction(UIAction { _ in log.append(name) }, for: event)
        }
        for contained in [false, true] {
            let content = UIViewController(), sheet = contained ? UINavigationController(rootViewController: content) : content
            window.rootViewController?.present(sheet, animated: false)
            waitFor("the sheet to present") { sheet.presentingViewController != nil && !sheet.isBeingPresented }
            content.view.addSubview(p.viewport)
            log.removeAll()
            sheet.dismiss(animated: true)
            XCTAssertTrue(sheet.isBeingDismissed && picker.window != nil)
            XCTAssertEqual(content.isBeingDismissed, !contained, "a controller in a navigation controller is not itself being dismissed")
            XCTAssertFalse(picker.openEmpty(), "\(sheet)")
            XCTAssertNil(picker.emptyPopover)
            XCTAssertEqual(log, ["began", "ended"])
            waitFor("the sheet to close") { window.rootViewController?.presentedViewController == nil }
            home.addSubview(p.viewport)
        }
    }

    /// The calendar draws in the field's tint as UIKit gave it before dimming it: in a sheet, whose
    /// presenter's views UIKit dims (the session's viewport among them), and under a theme's `AccentColor`.
    func testAnEmptyDatesCalendarDrawsInTheFieldsTint() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", Self.actions) }
        let (p, window) = try emptyDates(scene, [])
        func theme(_ roles: [String: Any]) {
            _ = ThemeRoles.apply(wireBatch([["op": "roles", "roles": roles]]).ops[0], root: p.root)
            p.applyThemeTint()
        }
        defer { theme([:]); window.rootViewController?.dismiss(animated: false); window.isHidden = true }
        let picker = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker), node = try XCTUnwrap(p.views[1]), sheet = UIViewController()
        let home = try XCTUnwrap(node.superview)
        func opens(_ row: String, closed: () -> Bool) {
            let tint = rgb(picker.tintColor, in: picker)
            XCTAssertTrue(picker.openEmpty(), row)
            waitForCalendar(picker, open: true)
            XCTAssertEqual(rgb(picker.emptyCalendar?.tintColor, in: picker), tint, row)
            picker.dismissEmptyCalendar()
            waitFor("the calendar to close") { picker.emptyPopover == nil && closed() }
        }
        window.rootViewController?.present(sheet, animated: false)
        waitFor("the sheet to present") { sheet.presentingViewController != nil && !sheet.isBeingPresented }
        sheet.view.addSubview(node)
        XCTAssertEqual(p.viewport.tintAdjustmentMode, .dimmed, "UIKit dims the views behind the sheet")
        opens("in a sheet") { sheet.presentedViewController == nil }
        sheet.dismiss(animated: false)
        waitFor("the sheet to close") { window.rootViewController?.presentedViewController == nil && p.viewport.tintAdjustmentMode != .dimmed }
        home.addSubview(node)
        theme(["AccentColor": [0, 200, 0, 255]])
        XCTAssertEqual(rgb(picker.tintColor, in: picker), [0, 200, 0, 255], "the field takes the theme's AccentColor")
        opens("under a theme") { window.rootViewController?.presentedViewController == nil }
    }

    /// The issue's app, by touch: opening an empty date and closing it
    /// untouched writes nothing, and a date hearing `blur` hears one. Today
    /// can be chosen, another day after it, and a second tap on the chosen
    /// day sends nothing and leaves it selected; a month turned is no choice.
    func testAnEmptyDateStaysEmptyUntilADayIsChosenByTouch() throws {
        guard ProcessInfo.processInfo.environment["EXACT_TOUCH_PORT"] != nil else { throw missing("touch", "the calendar's days take a system touch") }
        guard let scene = hostedWindowScene() else { throw missing("scene", Self.actions) }
        let touch = try TouchRunner(self), (p, window) = try emptyDates(scene, ["input", "change"])
        defer {
            touch.connection.cancel(); (p.onFocus, p.onBlur, p.onControlValue) = (nil, nil, nil)
            window.rootViewController?.dismiss(animated: false); window.isHidden = true
        }
        var log: [String] = []
        p.onFocus = { log.append("focus \($0)") }
        p.onBlur = { log.append("blur \($0)") }
        p.onControlValue = { id, value, input, change in
            XCTAssertTrue(input && change, "one input and one change")
            log.append("\(id) \(value)")
            p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
        }
        touch.waitForWindow(window)
        func tap(_ point: CGPoint) throws {
            var request = try TouchRunner.aim(point, in: window)
            request["op"] = "tap"
            XCTAssertEqual(try touch.ask(request)["done"] as? Bool, true)
            waitForMainQueue()
        }
        func button(_ named: ([String: Any]) -> Bool) throws -> CGPoint {
            let tree = try touch.ask(["op": "tree", "max": 400])["elements"] as? [[String: Any]] ?? []
            let found = try XCTUnwrap(tree.first { $0["type"] as? String == "Button" && named($0) }, "\(tree)")
            let frame = try XCTUnwrap(found["frame"] as? [Double])
            return CGPoint(x: frame[0] + frame[2] / 2, y: frame[1] + frame[3] / 2)
        }
        func day(_ date: Date) throws -> CGPoint {
            let format = DateFormatter()
            (format.locale, format.timeZone, format.dateFormat) = (Locale(identifier: "en_US"), DateValue.utc, "MMMM d")
            return try button { ($0["label"] as? String ?? "").hasSuffix(", \(format.string(from: date))") }
        }
        func open(_ picker: BoundDatePicker) throws {
            try tap(picker.convert(CGPoint(x: picker.bounds.midX, y: picker.bounds.midY), to: window))
            waitForCalendar(picker, open: true)
        }
        func close(_ picker: BoundDatePicker) throws {
            let shown = try XCTUnwrap(picker.emptyPopover?.view).convert(picker.emptyPopover?.view.bounds ?? .zero, to: window)
            let safe = window.bounds.inset(by: window.safeAreaInsets).insetBy(dx: 20, dy: 20)
            try tap(try XCTUnwrap([CGPoint(x: safe.midX, y: safe.maxY), CGPoint(x: safe.midX, y: safe.minY)].first { !shown.insetBy(dx: -20, dy: -20).contains($0) }))
            waitForCalendar(picker, open: false)
        }
        let date = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker), heard = try XCTUnwrap(p.controls.controls[3] as? BoundDatePicker)
        for picker in [date, heard] {
            try open(picker)
            XCTAssertEqual(log, [], "opening writes nothing")
            XCTAssertNil(picker.emptySelection?.selectedDate, "and selects no day")
            try close(picker)
            XCTAssertEqual(log, picker === heard ? ["blur 3"] : [], "closing untouched writes nothing")
            XCTAssertEqual(p.views[picker === heard ? 3 : 2]?.props["value"], "")
            XCTAssertTrue(picker.empty)
        }
        // A field cleared from another month opens on today's.
        log.removeAll()
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": "2020-01-15"]]]))
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": ""]]]))
        var wall = try wallToday()
        try open(date)
        // If midnight passed as it opened, it may show a month other than today's: once more, which cannot straddle another.
        if try wallToday().value != wall.value { try close(date); wall = try wallToday(); try open(date) }
        let (todayValue, today) = wall
        try tap(try day(today))
        waitFor("today to be chosen", cap: 5) { log == ["2 \(todayValue)"] }
        try tap(try day(today))
        XCTAssertEqual(log, ["2 \(todayValue)"], "a second tap on the chosen day sends nothing")
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = DateValue.utc
        XCTAssertEqual(date.emptySelection?.selectedDate.flatMap(utc.date(from:)).map { DateValue.format("date", $0) }, todayValue, "and leaves it selected")
        let other = try XCTUnwrap(utc.date(byAdding: .day, value: todayValue.hasSuffix("-01") ? 1 : -1, to: today))
        try tap(try day(other))
        waitFor("another day to be chosen", cap: 5) { log.count == 2 }
        XCTAssertEqual(log, ["2 \(todayValue)", "2 \(DateValue.format("date", other))"])
        try close(date)
        log.removeAll()
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": ""]]]))
        try open(date)
        try tap(try button { $0["identifier"] as? String == "DatePicker.NextMonth" })
        try close(date)
        XCTAssertEqual(log, [], "a month turned is no choice")
        XCTAssertTrue(date.empty)
        // With `max` before `min` HTML's date has no value: the one day shown takes no choice.
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["min": "2027-03-10", "max": "2027-02-15"]]]))
        try open(date)
        try tap(try day(XCTUnwrap(date.minimumDate)))
        try close(date)
        XCTAssertEqual(log, [], "a day after `max` is no choice")
        XCTAssertTrue(date.empty)
        // With no `max`, a day after a `min` past `.distantFuture`, where UIKit's range ends, can be chosen.
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["min": "5000-01-01"], "clear": ["max"]]]))
        try open(date)
        try tap(try day(XCTUnwrap(DateValue.parse("date", "5000-01-02"))))
        waitFor("a day after `min` to be chosen", cap: 5) { log == ["2 5000-01-02"] }
        try close(date)
    }

    /// Opened from code and VoiceOver, the calendar sends what UIKit's popover
    /// does: a hatch's targets hear `.editingDidBegin`, one `.valueChanged` as
    /// the person's act, and `.editingDidEnd`, and the field loses the focus it
    /// took. A focus handler that disables the field keeps it closed.
    func testAnEmptyDatesCalendarSendsWhatUIKitsDoes() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", Self.actions) }
        let session = ExactApp.shared.makeSession(label: "empty-date")
        let (p, window) = try emptyDates(scene, ["focus", "input", "change"], session: session)
        defer {
            (p.onFocus, p.onBlur, p.onControlValue) = (nil, nil, nil)
            session.destroy(); window.rootViewController?.dismiss(animated: false); window.isHidden = true
        }
        let picker = try XCTUnwrap(p.controls.controls[3] as? BoundDatePicker), tint = rgb(picker.tintColor, in: picker)
        // `Highlight`, a share of the tint above the field, which UIKit dims under the calendar.
        p.apply(wireBatch([["op": "style", "id": 3, "style": ["accent_color": ["sys": "@tint/0.2", "c": [[0, 122, 255, 51], [10, 132, 255, 51]]]]]]))
        let highlight = rgb(picker.tintColor, in: picker)
        var log: [String] = []
        for (event, name) in [(UIControl.Event.editingDidBegin, "began"), (.valueChanged, "changed"), (.editingDidEnd, "ended")] {
            picker.addAction(UIAction { _ in log.append(name) }, for: event)
        }
        p.onFocus = { log.append("focus \($0)") }
        p.onBlur = { log.append("blur \($0)") }
        p.onControlValue = { id, value, _, _ in
            log.append("\(id) \(value) \(session.marksAct ? "act" : "")")
            p.apply(wireBatch([["op": "props", "id": id, "set": ["value": value]]]))
        }
        XCTAssertTrue(picker.openEmpty())
        waitForCalendar(picker, open: true)
        XCTAssertEqual(log, ["focus 3", "began"])
        let selection = try XCTUnwrap(picker.emptySelection), today = DateValue.format("date", picker.date)
        selection.setSelected(Calendar(identifier: .gregorian).dateComponents(in: DateValue.utc, from: picker.date), animated: false)
        picker.dateSelection(selection, didSelectDate: selection.selectedDate)
        XCTAssertEqual(picker.tintAdjustmentMode, .dimmed, "UIKit dims the picker under its calendar")
        XCTAssertEqual(rgb(picker.emptyCalendar?.tintColor, in: picker), highlight, "and the calendar keeps the field's accent undimmed after a choice")
        p.apply(wireBatch([["op": "style", "id": 3, "style": ["accent_color": [0, 128, 0, 255]]]]))
        XCTAssertEqual(rgb(picker.emptyCalendar?.tintColor, in: picker), [0, 128, 0, 255], "an accent written while it is open is the calendar's")
        p.apply(wireBatch([["op": "style", "id": 3, "style": [:]]]))
        XCTAssertEqual(rgb(picker.emptyCalendar?.tintColor, in: picker), tint, "and one taken away gives back the tint")
        picker.dismissEmptyCalendar()
        waitForCalendar(picker, open: false)
        XCTAssertEqual(log, ["focus 3", "began", "3 \(today) act", "changed", "ended", "blur 3"])

        log.removeAll()
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["value": ""]]]))
        XCTAssertTrue(EmptyDateElement(standingFor: NSObject(), in: picker).accessibilityActivate(), "VoiceOver opens the same calendar")
        waitForCalendar(picker, open: true)
        XCTAssertNil(picker.emptySelection?.selectedDate)
        picker.dismissEmptyCalendar()
        waitForCalendar(picker, open: false)
        XCTAssertEqual(log, ["focus 3", "began", "ended", "blur 3"])

        // Disabled as it opens, the calendar closes once it has opened.
        log.removeAll()
        XCTAssertTrue(picker.openEmpty())
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["disabled": "true"]]]))
        waitForCalendar(picker, open: false)
        XCTAssertEqual(log, ["focus 3", "began", "ended", "blur 3"])
        p.apply(wireBatch([["op": "props", "id": 3, "clear": ["disabled"]]]))

        log.removeAll()
        p.onFocus = { _ in p.apply(wireBatch([["op": "props", "id": 3, "set": ["disabled": "true"]]])) }
        XCTAssertFalse(picker.openEmpty(), "a focus handler that disables the field keeps its calendar closed")
        XCTAssertNil(picker.emptyPopover)
        XCTAssertEqual(log, ["began", "ended"])
    }

    /// The calendar shows what an inline `UIDatePicker` with the same
    /// calendar, locale, bounds and date shows: both sides are read.
    func testAnEmptyDatesCalendarShowsWhatUIKitsInlinePickerShows() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", Self.actions) }
        let (p, window) = try emptyDates(scene, ["change"])
        defer { window.rootViewController?.dismiss(animated: false); window.isHidden = true }
        let picker = try XCTUnwrap(p.controls.controls[2] as? BoundDatePicker)
        // A field cleared from another month opens where a fresh UIKit picker given today does.
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": "2020-01-15"]]]))
        p.apply(wireBatch([["op": "props", "id": 2, "set": ["value": ""]]]))
        func calendarView(in view: UIView) -> UICalendarView? {
            view as? UICalendarView ?? view.subviews.lazy.compactMap(calendarView).first
        }
        /// The words a calendar shows: its labels, not those of the months it keeps to each side. (UIKit's inline
        /// picker is shorter than a six-week month, which it clips.)
        func words(_ view: UIView, in calendar: UICalendarView) -> [String] {
            let frame = view.convert(view.bounds, to: calendar)
            guard !view.isHidden, view.alpha > 0, frame.maxX > 0, frame.minX < calendar.bounds.width else { return [] }
            return ((view as? UILabel)?.text.map { [$0] } ?? []) + view.subviews.flatMap { words($0, in: calendar) }
        }
        func month(_ view: UICalendarView) -> [Int?] {
            [view.visibleDateComponents.era, view.visibleDateComponents.year, view.visibleDateComponents.month]
        }
        // The device's locale, which Exact leaves on the picker, and four a device may have; where the locale names a
        // calendar, the device's calendar is that one. A hatch's other calendar is not followed (QUEUE.md).
        for identifier in [nil, "en_US", "th_TH@calendar=buddhist", "en_GB", "en_GB@calendar=gregorian"] {
            for bounds in [[:], ["min": "2027-02-15", "max": "2027-03-10"], ["min": "2027-02-15"], ["max": "2025-06-30"]] {
                let row = "\(identifier ?? "device") \(bounds)"
                picker.locale = identifier.map { Locale(identifier: $0) }
                picker.calendar = identifier.flatMap { $0.contains("@calendar=") ? Locale(identifier: $0).calendar : nil }
                p.apply(wireBatch([["op": "props", "id": 2, "set": bounds, "clear": ["min", "max"].filter { bounds[$0] == nil }]]))
                for attempt in 1...2 {
                    let today = try wallToday()
                    XCTAssertTrue(picker.openEmpty(), row)
                    waitForCalendar(picker, open: true)
                    let plain = UIDatePicker()
                    defer { plain.removeFromSuperview(); picker.dismissEmptyCalendar(); waitForCalendar(picker, open: false) }
                    (plain.preferredDatePickerStyle, plain.datePickerMode, plain.timeZone) = (.inline, .date, picker.timeZone)
                    (plain.calendar, plain.locale) = (picker.calendar, picker.locale)
                    (plain.minimumDate, plain.maximumDate) = (picker.minimumDate, picker.maximumDate)
                    plain.date = today.date
                    window.addSubview(plain)
                    plain.layoutIfNeeded()
                    // If midnight passed as it opened, the two may show different months: the row once more, which cannot straddle another.
                    if attempt == 1, try wallToday().value != today.value { continue }
                    let theirs = try XCTUnwrap(calendarView(in: plain), row), ours = try XCTUnwrap(picker.emptyCalendar, row)
                    XCTAssertEqual(ours.calendar.identifier, theirs.calendar.identifier, row)
                    XCTAssertEqual(ours.calendar.firstWeekday, theirs.calendar.firstWeekday, row)
                    XCTAssertEqual(ours.locale.identifier, theirs.locale.identifier, row)
                    XCTAssertEqual(ours.availableDateRange, theirs.availableDateRange, row)
                    XCTAssertEqual(month(ours), month(theirs), row)
                    XCTAssertEqual(words(ours, in: ours).sorted(), words(theirs, in: theirs).sorted(), row)
                    break
                }
            }
        }
        // UIKit's own picker throws for a `max` before `min`, and for a `min` after `.distantFuture`, where its unbounded
        // range ends. Exact's calendar offers `min` alone for the first, and for the second the days to the web's last.
        for (bounds, last) in [(["min": "2027-03-10", "max": "2027-02-15"], "2027-03-10"), (["min": "5000-01-01"], "275760-09-13")] {
            p.apply(wireBatch([["op": "props", "id": 2, "set": bounds, "clear": ["min", "max"].filter { bounds[$0] == nil }]]))
            XCTAssertTrue(picker.openEmpty())
            waitForCalendar(picker, open: true)
            let days = DateInterval(start: try XCTUnwrap(picker.minimumDate), end: try XCTUnwrap(DateValue.parse("date", last)))
            XCTAssertEqual(picker.emptyCalendar?.availableDateRange, days, "\(bounds)")
            picker.dismissEmptyCalendar()
            waitForCalendar(picker, open: false)
        }
    }
}
#endif
