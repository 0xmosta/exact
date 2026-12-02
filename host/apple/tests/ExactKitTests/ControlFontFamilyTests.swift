#if os(macOS) || os(iOS)
import CoreText
import XCTest
@testable import ExactKit

// @ref LLP 1104 D4
/// Installing a runtime font stack leaves measurement and painting bound to the control font.
final class ControlFontFamilyTests: XCTestCase {
    func testAFieldKeepsItsControlFontWhenTheCatalogGainsARuntimeStack() throws {
        let session = ExactApp.shared.makeSession(label: "control-font-family")
        defer { session.destroy() }
        let size = CGSize(width: 400, height: 800)
        session.presenter.viewport.frame = CGRect(origin: .zero, size: size)
        XCTAssertNil(session.boot(plan: try fixturePlan("CONTROL_FONT_FAMILY"), size: size).error)
        func family(_ testId: String) throws -> Int {
            let view = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == testId }, testId)
            return Int(try XCTUnwrap(view.style["font_family"]?.number, "\(testId): \(view.style)"))
        }
        func drawn(_ family: Int) -> [String] {
            let engine = session.text
            return [engine.font(size: 20, weight: 400, family: family, italic: false),
                    Owner.shared.sync { engine.measuring.font(size: 20, weight: 400, family: family, italic: false) }]
                .map { CTFontCopyFamilyName($0 as CTFont) as String }
        }
        func checkRegistration(_ field: Int) {
            XCTAssertEqual(session.text.platformControlID.map(Int.init), field)
            XCTAssertEqual(Owner.shared.sync { session.text.measuring.platformControlID }.map(Int.init), field)
        }
        let field = try family("field"), control = drawn(field)
        checkRegistration(field)
        session.presenter.press(try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "pick" }).id)
        let sample = try family("sample")
        XCTAssertEqual(drawn(sample), ["Courier New", "Courier New"], "the action's family is installed")
        XCTAssertEqual(try family("field"), field)
        checkRegistration(field)
        XCTAssertNotEqual(sample, field, "the runtime stack has an id of its own")
        XCTAssertNotNil(session.text.controlFont(size: 20, weight: 400, family: field, italic: false))
        XCTAssertNotNil(Owner.shared.sync { session.text.measuring.controlFont(size: 20, weight: 400, family: field, italic: false) })
        XCTAssertEqual(drawn(field), control, "the field's id still draws the control font")
    }
}
#endif
