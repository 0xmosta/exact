import XCTest
@testable import ExactKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// A multi-column container's rule layer: when it has one, and where its rules are.
final class ColumnRulesTests: XCTestCase {
    #if os(macOS)
    private var window: NSWindow?
    override func tearDown() { window?.close(); window = nil; super.tearDown() }
    #else
    private var window: UIWindow?
    override func tearDown() { window?.isHidden = true; window = nil; super.tearDown() }
    #endif

    private let shown: [String: Any] = ["column_rule_style": "solid", "column_rule_width": 4]

    private func host(_ node: NodeView) throws -> CALayer {
        #if os(macOS)
        try XCTUnwrap(node.layer)
        #else
        node.layer
        #endif
    }

    private func rules(_ node: NodeView) throws -> CALayer? {
        try host(node).sublayers?.first { $0.name == "exact-column-rules" }
    }

    /// A 120 by 80 container, node 1, with a solid 4-point rule and these columns, in a window.
    private func container(columns: [[Double]]) throws -> (Presenter, NodeView) {
        let p = Presenter()
        #if os(macOS)
        _ = NSApplication.shared
        p.viewport.frame = NSRect(x: 0, y: 0, width: 200, height: 120)
        let window = NSWindow(contentRect: p.viewport.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = p.viewport
        self.window = window
        #else
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 200, height: 120))
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        self.window = window
        #endif
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "style": shown],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 120.0, "h": 80.0],
            ["op": "fragments", "id": 1, "columns": columns],
        ]))
        return (p, try XCTUnwrap(p.views[1]))
    }

    /// A hidden container paints no column rules, as Linux skips them when the
    /// container itself does not paint. Showing it again puts them back.
    func testAHiddenMulticolumnContainerDropsItsColumnRules() throws {
        let (p, node) = try container(columns: [[0, 0, 40, 80, 1], [52, 0, 40, 80, 1]])
        XCTAssertNotNil(try rules(node), "two holding columns install a rule layer")
        var hidden = shown
        hidden["visibility"] = "hidden"
        p.apply(wireBatch([["op": "style", "id": 1, "style": hidden]]))
        XCTAssertTrue(node.cssVisibilityHidden)
        XCTAssertEqual(node.style["column_rule_style"]?.string, "solid")
        XCTAssertNil(try rules(node), "a hidden container still shows its column rules")
        var back = shown
        back["visibility"] = "visible"
        p.apply(wireBatch([["op": "style", "id": 1, "style": back]]))
        XCTAssertNotNil(try rules(node), "showing the container installs the rules again")
    }

    /// A rule covers columns that are shorter than their container and start
    /// below its top, also when the container is drawn past its box (reach,
    /// LLP 1123 D13), which moves its bounds' origin.
    func testAColumnRuleCoversColumnsShorterThanTheirContainer() throws {
        let (p, node) = try container(columns: [[0, 10, 40, 50, 1], [52, 10, 40, 50, 1]])
        /// The rule in the container's own coordinates, y down from its box's top.
        func rule() throws -> CGRect {
            let layer = try XCTUnwrap(try rules(node)), inHost = layer.convert(try XCTUnwrap(layer.sublayers?.first).frame, to: try host(node))
            #if os(macOS)
            return node.convertFromLayer(inHost)
            #else
            return inHost
            #endif
        }
        XCTAssertEqual(try rule(), CGRect(x: 44, y: 10, width: 4, height: 50))
        p.setReach(1, .init(top: 20, left: 0, bottom: 0, right: 0))
        XCTAssertEqual(node.bounds.minY, -20, "the reach is above the box")
        p.apply(wireBatch([["op": "fragments", "id": 1, "columns": [[0, 10, 40, 60, 1], [52, 10, 40, 60, 1]]]]))
        XCTAssertEqual(try rule(), CGRect(x: 44, y: 10, width: 4, height: 60), "new columns under a reach")
    }
}
