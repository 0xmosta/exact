#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// #2489: navigation bar button badges (dot indicator + string badge via
/// `UIBarButtonItem.badge` on iOS 26+) and `aria-pressed` accessibility state
/// without setting `UIBarButtonItem.isSelected`.
@MainActor
final class NavigationBarBadgeIOSTests: XCTestCase {
    func testNativeBarButtonDotAndStringBadgesUpdateReusedItemInPlace() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("UIBarButtonItem.badge is iOS 26+") }
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }

        func makeFace(symbol: String, itemBadge: [String: Any]? = nil) throws -> ButtonFace {
            var dict: [String: Any] = [
                "button": true,
                "symbol": symbol,
                "leading": true,
                "fits": true,
                "raster": false,
                "known": true,
            ]
            if let itemBadge { dict["itemBadge"] = itemBadge }
            return ButtonFace(json: try JSONSerialization.data(withJSONObject: dict))
        }

        faces[1] = try makeFace(symbol: "line.3.horizontal.decrease.circle")
        faces[2] = try makeFace(symbol: "bell")
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"],
             "props": ["type": "button", "testId": "filter", "accessibilityLabel": "Filter"]],
            ["op": "create", "id": 2, "kind": "control", "handlers": ["press"],
             "props": ["type": "button", "testId": "inbox", "accessibilityLabel": "Inbox"]],
            ["op": "create", "id": 3, "kind": "button", "handlers": ["press"],
             "props": ["testId": "avatar", "accessibilityLabel": "Profile"]],
            ["op": "create", "id": 4, "kind": "view",
             "style": ["background_color": [0, 122, 255, 255], "width": 32, "height": 32]],
            ["op": "create", "id": 5, "kind": "text", "props": ["text": "JD"],
             "style": ["text_color": [255, 255, 255, 255]]],
            ["op": "children", "id": 4, "ids": [5]],
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 100, "ids": [1, 2, 3]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let filterNode = try XCTUnwrap(p.views[1])
        let inboxNode = try XCTUnwrap(p.views[2])
        let avatarNode = try XCTUnwrap(p.views[3])

        // Initial: no badges, avatar keeps drawn BadgeFace image.
        let initial = p.navigationHost.barItems([
            HeaderShape.Item(filterNode),
            HeaderShape.Item(inboxNode),
            HeaderShape.Item(avatarNode),
        ], route)
        let filterItem = initial[0], inboxItem = initial[1], avatarItem = initial[2]
        XCTAssertNil(filterItem.badge)
        XCTAssertNil(inboxItem.badge)
        XCTAssertNil(avatarItem.badge)
        XCTAssertNotNil(avatarItem.image, "avatar button keeps its drawn BadgeFace")
        XCTAssertFalse(filterItem.accessibilityTraits.contains(.toggleButton))
        XCTAssertNil(filterItem.accessibilityValue)
        XCTAssertFalse(filterItem.isSelected)

        // Add indicator dot badge with AccentColor tint on filter -> reused UIBarButtonItem gets .indicator().
        faces[1] = try makeFace(
            symbol: "line.3.horizontal.decrease.circle",
            itemBadge: ["text": NSNull(), "background": ["sys": "tintColor", "c": [0, 122, 255, 255]]]
        )
        // Add string badge "100" (must not be mangled into "99+" via .count) with explicit colors on inbox.
        faces[2] = try makeFace(
            symbol: "bell",
            itemBadge: ["text": "100", "background": [255, 59, 48, 255], "foreground": [255, 255, 255, 255]]
        )
        p.controls.facesChanged()
        let withBadges = p.navigationHost.barItems([
            HeaderShape.Item(filterNode),
            HeaderShape.Item(inboxNode),
        ], route)
        XCTAssertTrue(withBadges[0] === filterItem, "indicator badge updates the reused UIBarButtonItem in place")
        XCTAssertTrue(withBadges[1] === inboxItem, "string badge updates the reused UIBarButtonItem in place")
        let dot = try XCTUnwrap(filterItem.badge)
        let dotString = dot.stringValue
        let dotBg = dot.backgroundColor
        XCTAssertNil(dotString, "dot badge is UIBarButtonItem.Badge.indicator()")
        XCTAssertNotNil(dotBg)
        let count = try XCTUnwrap(inboxItem.badge)
        let countString = count.stringValue
        let countBg = count.backgroundColor
        let countFg = count.foregroundColor
        XCTAssertEqual(countString, "100", "string badge preserves exact authored string via .string()")
        XCTAssertNotNil(countBg)
        XCTAssertNotNil(countFg)

        // Clearing badge removes UIBarButtonItem.badge on the same reused item.
        faces[1] = try makeFace(symbol: "line.3.horizontal.decrease.circle")
        p.controls.facesChanged()
        let cleared = p.navigationHost.barItems([HeaderShape.Item(filterNode)], route)
        let clearedBadge = filterItem.badge
        XCTAssertTrue(cleared[0] === filterItem)
        XCTAssertNil(clearedBadge)
    }

    func testAriaPressedSetsToggleButtonTraitAndAccessibilityValueWithoutSelectingItem() throws {
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        faces[1] = ButtonFace(json: try JSONSerialization.data(withJSONObject: [
            "button": true, "symbol": "line.3.horizontal.decrease.circle", "leading": true, "fits": true, "raster": false, "known": true,
        ]))
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"],
             "props": ["type": "button", "testId": "filter", "accessibilityLabel": "Filter"]],
            ["op": "children", "id": 100, "ids": [1]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let filterNode = try XCTUnwrap(p.views[1])
        let item = p.navigationHost.barItem(HeaderShape.Item(filterNode), route)
        XCTAssertFalse(item.accessibilityTraits.contains(.toggleButton))
        XCTAssertNil(item.accessibilityValue)
        XCTAssertFalse(item.isSelected)

        for (pressed, expected) in [("true", "1"), ("false", "0"), ("mixed", "2")] {
            p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityPressed": pressed]]]))
            let updated = p.navigationHost.barItem(HeaderShape.Item(filterNode), route)
            XCTAssertTrue(updated === item, "aria-pressed updates the reused item in place")
            XCTAssertTrue(item.accessibilityTraits.contains(.toggleButton))
            XCTAssertEqual(item.accessibilityValue, expected)
            XCTAssertFalse(item.isSelected, "aria-pressed never sets UIBarButtonItem.isSelected")
        }

        p.apply(wireBatch([["op": "props", "id": 1, "clear": ["accessibilityPressed"]]]))
        _ = p.navigationHost.barItem(HeaderShape.Item(filterNode), route)
        XCTAssertFalse(item.accessibilityTraits.contains(.toggleButton))
        XCTAssertNil(item.accessibilityValue)
        XCTAssertFalse(item.isSelected)
    }

    func testCustomBarButtonWithSiblingBadgeBoxDoesNotLeakBadgeTextIntoTitle() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("UIBarButtonItem.badge is iOS 26+") }
        let p = Presenter()
        defer { p.reset() }
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "button", "handlers": ["press"],
             "props": ["testId": "custom-filter", "accessibilityLabel": "Filter"]],
            ["op": "create", "id": 2, "kind": "image", "props": ["symbolName": "bell"]],
            ["op": "create", "id": 3, "kind": "view", "style": ["background_color": [255, 59, 48, 255]]],
            ["op": "create", "id": 4, "kind": "text", "props": ["text": "7"]],
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "children", "id": 100, "ids": [1]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let shape = HeaderShape.Item(try XCTUnwrap(p.views[1]))
        XCTAssertEqual(shape.title, "", "badge text must not leak into bar button title")
        XCTAssertEqual(shape.itemBadge?.text, "7")
        XCTAssertNil(shape.badge, "sibling face + badge box is itemBadge, not BadgeFace")
        let item = p.navigationHost.barItem(shape, route)
        let customBadgeString = item.badge?.stringValue
        XCTAssertEqual(customBadgeString, "7")
    }
}
#endif
