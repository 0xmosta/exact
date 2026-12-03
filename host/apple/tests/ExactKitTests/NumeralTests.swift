#if os(iOS) || os(tvOS)
import Combine
import CoreText
import UIKit
import XCTest
@testable import ExactNumerals

final class NumeralTests: XCTestCase {
    func testUnchangedDigitsTakeNewAttributesWithoutRolling() throws {
        let roll = NumeralRoll()
        let text = NSMutableAttributedString(string: "41", attributes: [
            .foregroundColor: UIColor.black,
            .font: UIFont.systemFont(ofSize: 17),
        ])
        let range = NSRange(location: 0, length: text.length)
        roll.show(text, align: 0, mode: "numeric")
        let version = roll.model.version
        XCTAssertEqual(version, 1)

        for (attribute, value): (NSAttributedString.Key, Any) in [
            (.foregroundColor, UIColor.white),
            (.font, UIFont.systemFont(ofSize: 28)),
            (.font, UIFont.boldSystemFont(ofSize: 28)),
            (.kern, 2.0),
            (.underlineStyle, NSUnderlineStyle.single.rawValue),
        ] {
            text.addAttribute(attribute, value: value, range: range)
            roll.show(text, align: 1, mode: "numeric")
            XCTAssertEqual(roll.model.text, try AttributedString(text, including: \.uiKit), "\(attribute)")
            XCTAssertEqual(roll.model.version, version, "restyling does not start a roll")
            XCTAssertFalse(roll.model.down)
            XCTAssertEqual(roll.model.alignment, .center)
        }

        var paints = 0
        let observation = roll.model.$text.dropFirst().sink { _ in paints += 1 }
        defer { observation.cancel() }
        roll.show(NSAttributedString(attributedString: text), align: 2, mode: "numeric")
        XCTAssertEqual(paints, 0, "an equal attributed string needs no new paint")
        XCTAssertEqual(roll.model.alignment, .trailing)
        XCTAssertEqual(roll.model.version, version)
    }

    /// A lead comes before the text as a left-to-right mark and a space as
    /// wide as the lead, at a lead of zero too, and nothing comes where there
    /// is no lead. It is no part of the text a roll compares: a lead that
    /// changes, comes or goes repaints and starts no roll.
    func testALeadComesBeforeTheTextAndStartsNoRoll() throws {
        let roll = NumeralRoll()
        let text = NSAttributedString(string: "41", attributes: [.font: UIFont.systemFont(ofSize: 17)])
        let width = { (line: NSAttributedString) in CGFloat(CTLineGetTypographicBounds(CTLineCreateWithAttributedString(line), nil, nil, nil)) }
        roll.show(text, lead: 0.25, align: 2, mode: "numeric")
        let version = roll.model.version
        for lead in [0.25, 0, nil, 1.0 / 3] as [CGFloat?] {
            roll.show(text, lead: lead, align: 2, mode: "numeric")
            let shown = try NSAttributedString(roll.model.text, including: \.uiKit)
            XCTAssertEqual(shown.string, lead == nil ? "41" : "\u{200E} 41", "\(String(describing: lead))")
            XCTAssertEqual(width(shown) - width(text), lead ?? 0, accuracy: 1e-6, "\(String(describing: lead))")
            XCTAssertEqual(roll.model.plain, "41")
            XCTAssertEqual(roll.model.version, version, "\(String(describing: lead)): a lead starts no roll")
        }
    }

    func testChangedDigitsKeepTheirDirectionAndCurrentStyle() throws {
        let roll = NumeralRoll()
        let initial = NSAttributedString(string: "41", attributes: [.foregroundColor: UIColor.black])
        roll.show(initial, align: 0, mode: "numeric")
        for (index, item) in [("42", "numeric", false), ("40", "numeric", true),
                              ("43", "numeric-countdown", true)].enumerated() {
            let (digits, mode, down) = item
            let text = NSAttributedString(string: digits, attributes: [.foregroundColor: UIColor.white])
            roll.show(text, align: 0, mode: mode)
            XCTAssertEqual(roll.model.text, try AttributedString(text, including: \.uiKit))
            XCTAssertEqual(roll.model.plain, digits)
            XCTAssertEqual(roll.model.version, index + 2)
            XCTAssertEqual(roll.model.down, down)
        }
    }
}
#endif
