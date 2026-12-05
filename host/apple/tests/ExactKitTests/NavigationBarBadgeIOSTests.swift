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

    func renderedColorBounds(in image: UIImage, matching pred: (UInt8, UInt8, UInt8, UInt8) -> Bool) -> CGRect? {
        guard let cg = image.cgImage else { return nil }
        let w = cg.width, h = cg.height, bpr = w * 4
        var buf = [UInt8](repeating: 0, count: h * bpr)
        guard let ctx = CGContext(data: &buf, width: w, height: h, bitsPerComponent: 8, bytesPerRow: bpr,
                                  space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        var minX = w, minY = h, maxX = -1, maxY = -1
        for y in 0..<h {
            for x in 0..<w {
                let o = y * bpr + x * 4
                if pred(buf[o], buf[o + 1], buf[o + 2], buf[o + 3]) {
                    if x < minX { minX = x }; if y < minY { minY = y }
                    if x > maxX { maxX = x }; if y > maxY { maxY = y }
                }
            }
        }
        guard maxX >= minX else { return nil }
        let s = image.scale
        return CGRect(x: CGFloat(minX) / s, y: CGFloat(minY) / s,
                      width: CGFloat(maxX - minX + 1) / s, height: CGFloat(maxY - minY + 1) / s)
    }

    func renderBar(_ bar: UIView, around frame: CGRect) -> (image: UIImage, origin: CGPoint) {
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = bar.traitCollection.displayScale
        fmt.opaque = true
        let full = UIGraphicsImageRenderer(bounds: bar.bounds, format: fmt).image { _ in
            UIColor.white.setFill()
            UIRectFill(bar.bounds)
            bar.drawHierarchy(in: bar.bounds, afterScreenUpdates: true)
        }
        let crop = frame.insetBy(dx: -16, dy: -16).intersection(bar.bounds)
        let cropFmt = UIGraphicsImageRendererFormat(); cropFmt.scale = full.scale
        let cropped = UIGraphicsImageRenderer(size: crop.size, format: cropFmt).image { _ in
            full.draw(at: CGPoint(x: -crop.minX, y: -crop.minY))
        }
        return (cropped, crop.origin)
    }

    func makeBarFace(symbol: String, style: String? = "glass", itemBadge: [String: Any]? = nil) throws -> ButtonFace {
        var dict: [String: Any] = [
            "button": true, "symbol": symbol, "leading": true, "fits": true, "raster": false, "known": true,
        ]
        if let style { dict["style"] = style }
        if let itemBadge { dict["itemBadge"] = itemBadge }
        return ButtonFace(json: try JSONSerialization.data(withJSONObject: dict))
    }

    /// #3417: the issue's 6x6 dot fixture on a glass bar button renders at 6x6 pt,
    /// keeps its glass capsule and native SF Symbol, and toggles on/off on the same reused UIBarButtonItem.
    func testAuthoredSixPointDotBadgeRendersAtSixBySixKeepsGlassAndTogglesInPlace() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("Liquid Glass bar items are iOS 26+") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering a navigation bar requires a window scene") }
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        faces[1] = try makeBarFace(symbol: "line.3.horizontal.decrease.circle")
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"],
             "props": ["type": "button", "testId": "filter", "accessibilityLabel": "Filters", "accessibilityPressed": "false"]],
            ["op": "children", "id": 100, "ids": [1]],
            ["op": "roots", "ids": [100]],
        ]))
        let header = try XCTUnwrap(p.views[100])
        let button = try XCTUnwrap(p.views[1])
        let route = RouteController(header)
        let nav = UINavigationController(rootViewController: route)
        route.navigationItem.title = "Home"
        let win = UIWindow(windowScene: scene)
        win.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        win.traitOverrides.userInterfaceStyle = .light
        win.rootViewController = nav
        win.makeKeyAndVisible()
        defer { win.isHidden = true }

        let initialItems = p.navigationHost.barItems([HeaderShape.Item(button)], route)
        let item = try XCTUnwrap(initialItems.first)
        route.navigationItem.rightBarButtonItems = [item]
        win.updateTraitsIfNeeded()
        nav.view.layoutIfNeeded()
        waitFor("bar item laid out") { item.frame(in: nav.navigationBar) != nil }
        waitForMainQueue()
        let baseFrame = try XCTUnwrap(item.frame(in: nav.navigationBar))
        XCTAssertNil(item.badge)
        XCTAssertFalse(item.sharesBackground, "buttonStyle=\"glass\" keeps its own glass capsule")
        XCTAssertFalse(item.hidesSharedBackground, "glass bar button does not hide its glass")

        // Toggle on: authored 6x6 dot with border-radius=3.
        faces[1] = try makeBarFace(
            symbol: "line.3.horizontal.decrease.circle",
            itemBadge: [
                "text": NSNull(),
                "background": [255, 0, 255, 255],
                "style": [
                    "width": 6, "height": 6,
                    "border_radius_top_left": 3, "border_radius_top_right": 3,
                    "border_radius_bottom_right": 3, "border_radius_bottom_left": 3,
                    "background_color": [255, 0, 255, 255],
                    "written": ["width", "height", "border_radius_top_left", "border_radius_top_right",
                                "border_radius_bottom_right", "border_radius_bottom_left", "background_color"],
                ],
            ]
        )
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityPressed": "true"]]]))
        p.controls.facesChanged()
        let onItems = p.navigationHost.barItems([HeaderShape.Item(button)], route)
        XCTAssertTrue(onItems.first === item, "authored badge updates the reused UIBarButtonItem in place")
        XCTAssertNil(item.badge, "authored size uses overlay instead of UIBarButtonItem.badge")
        XCTAssertEqual(item.image?.isSymbolImage, true, "UIKit still draws the untouched SF Symbol")
        XCTAssertFalse(item.sharesBackground, "glass bar button keeps its own glass capsule")
        XCTAssertFalse(item.hidesSharedBackground, "authored badge must not flatten the glass item")
        XCTAssertTrue(item.accessibilityTraits.contains(.toggleButton))
        XCTAssertEqual(item.accessibilityValue, "1")
        nav.view.layoutIfNeeded()
        waitForMainQueue()

        let badgedFrame = try XCTUnwrap(item.frame(in: nav.navigationBar))
        XCTAssertEqual(badgedFrame.width, baseFrame.width, accuracy: 0.5, "6 pt dot keeps the glass capsule width")
        XCTAssertEqual(badgedFrame.height, baseFrame.height, accuracy: 0.5, "6 pt dot keeps the glass capsule height")
        let (shot, origin) = renderBar(nav.navigationBar, around: badgedFrame)
        let dotLocal = try XCTUnwrap(renderedColorBounds(in: shot) { r, g, b, _ in r > 200 && b > 200 && g < 80 },
                                     "6 pt magenta dot must render in the bar item")
        let dot = dotLocal.offsetBy(dx: origin.x, dy: origin.y)
        XCTAssertEqual(dot.width, 6.0, accuracy: 0.7, "authored badge width is 6 pt, got \(dot)")
        XCTAssertEqual(dot.height, 6.0, accuracy: 0.7, "authored badge height is 6 pt, got \(dot)")

        // Toggle off: same item kept by id, badge disappears cleanly.
        faces[1] = try makeBarFace(symbol: "line.3.horizontal.decrease.circle")
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["accessibilityPressed": "false"]]]))
        p.controls.facesChanged()
        let offItems = p.navigationHost.barItems([HeaderShape.Item(button)], route)
        XCTAssertTrue(offItems.first === item, "clearing authored badge keeps the same UIBarButtonItem")
        XCTAssertNil(item.badge)
        XCTAssertEqual(item.accessibilityValue, "0")
        nav.view.layoutIfNeeded()
        waitForMainQueue()
        let (clearedShot, _) = renderBar(nav.navigationBar, around: badgedFrame)
        XCTAssertNil(renderedColorBounds(in: clearedShot) { r, g, b, _ in r > 200 && b > 200 && g < 80 },
                     "badge pixels disappear when on toggles off")
    }

    /// #3417 differential: a badge box with only `background-color` (or full-round border-radius and no size)
    /// stays on UIKit's system indicator with the exact same item image and badge value as main, and switching
    /// between system and authored size keeps the same reused UIBarButtonItem.
    func testUnsaidBadgeBoxMatchesSystemIndicatorDifferentially() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("UIBarButtonItem.badge is iOS 26+") }
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        faces[1] = try makeBarFace(symbol: "bell")
        faces[2] = try makeBarFace(
            symbol: "bell",
            itemBadge: [
                "text": NSNull(),
                "background": [255, 59, 48, 255],
                "style": ["background_color": [255, 59, 48, 255], "written": ["background_color"]],
            ]
        )
        faces[3] = try makeBarFace(
            symbol: "bell",
            itemBadge: [
                "text": NSNull(),
                "background": [255, 59, 48, 255],
                "style": [
                    "background_color": [255, 59, 48, 255],
                    "border_radius_top_left": ["pct": 50], "border_radius_top_right": ["pct": 50],
                    "border_radius_bottom_right": ["pct": 50], "border_radius_bottom_left": ["pct": 50],
                    "written": ["background_color", "border_radius_top_left", "border_radius_top_right",
                                "border_radius_bottom_right", "border_radius_bottom_left"],
                ],
            ]
        )
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Plain"]],
            ["op": "create", "id": 2, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "ColorOnly"]],
            ["op": "create", "id": 3, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "FullRound"]],
            ["op": "children", "id": 100, "ids": [1, 2, 3]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let items = try [1, 2, 3].map { id in
            p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[UInt32(id)])), route)
        }
        let plainImage = try XCTUnwrap(items[0].image)
        XCTAssertTrue(plainImage.isSymbolImage)
        for idx in [1, 2] {
            let item = items[idx]
            XCTAssertEqual(item.image?.isSymbolImage, true, "unsaid badge keeps the raw system symbol image")
            XCTAssertEqual(item.image?.pngData(), plainImage.pngData(), "item image matches unbadged main item")
            let badge = try XCTUnwrap(item.badge, "unsaid badge uses UIBarButtonItem.Badge.indicator()")
            XCTAssertNil(badge.stringValue)
            XCTAssertNil(badge.font)
            XCTAssertNil(badge.foregroundColor)
            let light = UITraitCollection(userInterfaceStyle: .light)
            XCTAssertEqual(badge.backgroundColor?.resolvedColor(with: light), TextEngine.color([255, 59, 48, 255]))
        }

        // Switching the same item from unsaid (system badge) to authored 6x6 keeps the same UIBarButtonItem.
        faces[2] = try makeBarFace(
            symbol: "bell",
            itemBadge: ["text": NSNull(), "background": [255, 59, 48, 255], "style": ["width": 6, "height": 6]]
        )
        p.controls.facesChanged()
        let resized = p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[2])), route)
        XCTAssertTrue(resized === items[1])
        XCTAssertNil(resized.badge)
        XCTAssertEqual(resized.image?.pngData(), plainImage.pngData())
    }

    /// #3417: across Dynamic Type sizes, pushed routes prepared before attachment, and right-to-left bars,
    /// the authored 6 pt badge sits at the same upper-trailing corner as UIKit's system indicator.
    func testDynamicTypeAndRightToLeftPlaceAuthoredBadgeAtSystemsPosition() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("Liquid Glass bar items are iOS 26+") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering a navigation bar requires a window scene") }

        func measure(category: UIContentSizeCategory, rtl: Bool, authored: Bool) throws -> (item: CGRect, badge: CGRect) {
            let p = Presenter()
            defer { p.reset() }
            var faces: [UInt32: ButtonFace] = [:]
            p.buttonFace = { faces[$0] ?? ButtonFace() }
            let itemBadge: [String: Any] = authored ? [
                "text": NSNull(),
                "background": [255, 0, 255, 255],
                "style": [
                    "width": 6, "height": 6,
                    "border_radius_top_left": 3, "border_radius_top_right": 3,
                    "border_radius_bottom_right": 3, "border_radius_bottom_left": 3,
                    "background_color": [255, 0, 255, 255],
                ],
            ] : [
                "text": NSNull(),
                "background": [255, 0, 255, 255],
                "style": ["background_color": [255, 0, 255, 255]],
            ]
            faces[1] = try makeBarFace(symbol: "line.3.horizontal.decrease.circle", itemBadge: itemBadge)
            p.apply(wireBatch([
                ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
                ["op": "create", "id": 1, "kind": "control", "handlers": ["press"],
                 "props": ["type": "button", "accessibilityLabel": "Filters"]],
                ["op": "children", "id": 100, "ids": [1]],
                ["op": "roots", "ids": [100]],
            ]))
            let route = RouteController(try XCTUnwrap(p.views[100]))
            let nav = UINavigationController(navigationBarClass: RouteNavigationBar.self, toolbarClass: nil)
            nav.setViewControllers([UIViewController()], animated: false)
            route.arriving = nav
            XCTAssertNil(route.navigationController)
            let item = p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[1])), route)
            XCTAssertTrue(item.image?.isSymbolImage == true, "an arriving route keeps UIKit's symbol")
            route.navigationItem.rightBarButtonItems = [item]
            route.navigationItem.title = "Home"
            let win = UIWindow(windowScene: scene)
            win.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
            win.traitOverrides.preferredContentSizeCategory = category
            win.traitOverrides.layoutDirection = rtl ? .rightToLeft : .leftToRight
            win.traitOverrides.userInterfaceStyle = .light
            nav.view.semanticContentAttribute = rtl ? .forceRightToLeft : .forceLeftToRight
            nav.navigationBar.semanticContentAttribute = rtl ? .forceRightToLeft : .forceLeftToRight
            win.rootViewController = nav
            win.makeKeyAndVisible()
            defer { win.isHidden = true }
            win.updateTraitsIfNeeded()
            nav.pushViewController(route, animated: false)
            nav.view.layoutIfNeeded()
            waitFor("bar item laid out") { item.frame(in: nav.navigationBar) != nil }
            waitForMainQueue()
            let itemFrame = try XCTUnwrap(item.frame(in: nav.navigationBar))
            let winFrame = nav.navigationBar.convert(itemFrame, to: win)
            let (shot, origin) = renderBar(win, around: winFrame)
            let local = try XCTUnwrap(renderedColorBounds(in: shot) { r, g, b, _ in r > 200 && b > 200 && g < 80 })
            return (winFrame, local.offsetBy(dx: origin.x, dy: origin.y))
        }

        var ltrOffsetX: CGFloat?
        for category: UIContentSizeCategory in [.extraSmall, .large, .accessibilityExtraExtraExtraLarge] {
            let sys = try measure(category: category, rtl: false, authored: false)
            let own = try measure(category: category, rtl: false, authored: true)
            XCTAssertEqual(own.badge.width, 6.0, accuracy: 0.7, category.rawValue)
            XCTAssertEqual(own.badge.height, 6.0, accuracy: 0.7, category.rawValue)
            let sysDX = sys.badge.midX - sys.item.midX, sysDY = sys.badge.midY - sys.item.midY
            let ownDX = own.badge.midX - own.item.midX, ownDY = own.badge.midY - own.item.midY
            XCTAssertEqual(ownDX, sysDX, accuracy: 3.0, "LTR \(category.rawValue) x placement tracks system indicator")
            XCTAssertEqual(ownDY, sysDY, accuracy: 3.0, "LTR \(category.rawValue) y placement tracks system indicator")
            if category == .large { ltrOffsetX = ownDX }
        }
        let sysRTL = try measure(category: .large, rtl: true, authored: false)
        let ownRTL = try measure(category: .large, rtl: true, authored: true)
        XCTAssertEqual(ownRTL.badge.width, 6.0, accuracy: 0.7, "RTL width")
        XCTAssertEqual(ownRTL.badge.height, 6.0, accuracy: 0.7, "RTL height")
        let sysRTLDX = sysRTL.badge.midX - sysRTL.item.midX, sysRTLDY = sysRTL.badge.midY - sysRTL.item.midY
        let ownRTLDX = ownRTL.badge.midX - ownRTL.item.midX, ownRTLDY = ownRTL.badge.midY - ownRTL.item.midY
        XCTAssertLessThan(ownRTLDX, -8, "RTL badge moves to the upper-left (trailing) side")
        XCTAssertEqual(ownRTLDX, sysRTLDX, accuracy: 3.0, "RTL x placement tracks system indicator")
        XCTAssertEqual(ownRTLDY, sysRTLDY, accuracy: 3.0, "RTL y placement tracks system indicator")
        if let ltrOffsetX {
            XCTAssertEqual(ownRTLDX, -ltrOffsetX, accuracy: 1.0, "RTL placement mirrors LTR")
        }
    }

    func testAnOverflowedItemDoesNotPaintItsBadgeOnMore() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("requires the Liquid Glass navigation bar") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering the overflow button requires a window scene") }
        let p = Presenter()
        defer { p.reset() }
        let face = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(), "background": [255, 0, 255, 255], "style": ["width": 6, "height": 6],
        ])
        p.buttonFace = { _ in face }
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button"]],
            ["op": "roots", "ids": [1]],
        ]))
        let button = try XCTUnwrap(p.views[1]), route = RouteController(button)
        let nav = UINavigationController(navigationBarClass: RouteNavigationBar.self, toolbarClass: nil)
        nav.setViewControllers([UIViewController(), route], animated: false)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = nav
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let item = p.navigationHost.barItem(HeaderShape.Item(button), route)
        route.navigationItem.rightBarButtonItems = (0..<20).map {
            UIBarButtonItem(title: "Item \($0)", style: .plain, target: nil, action: nil)
        } + [item]
        let bar = nav.navigationBar
        waitFor("UIKit places More") { route.navigationItem.overflowPresentationSource?.frame(in: bar) != nil }
        let more = try XCTUnwrap(route.navigationItem.overflowPresentationSource?.frame(in: bar))
        let isBadge: (UInt8, UInt8, UInt8, UInt8) -> Bool = { r, g, b, _ in r > 200 && b > 200 && g < 80 }
        XCTAssertNil(renderedColorBounds(in: renderBar(bar, around: more).image, matching: isBadge))
        route.navigationItem.rightBarButtonItems = [item]
        waitFor("UIKit places the item") { route.navigationItem.overflowPresentationSource == nil && item.frame(in: bar) != nil }
        let shown = try XCTUnwrap(item.frame(in: bar))
        XCTAssertNotNil(renderedColorBounds(in: renderBar(bar, around: shown).image, matching: isBadge))
    }

    func testTabToolbarBadgeUsesTheDisplayedItemHeight() throws {
        guard #available(iOS 26.0, *), UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("requires the iPhone tab toolbar") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering a tab toolbar requires a window scene") }
        let plan = try fixturePlan("BOTTOM_TOOLBAR")
        let session = ExactApp.shared.makeSession(label: "toolbar-badge")
        let window = UIWindow(windowScene: scene), host = UIViewController(), view = ExactView(session: session)
        defer { session.destroy(); window.isHidden = true }
        window.rootViewController = host
        window.makeKeyAndVisible()
        view.frame = host.view.bounds
        host.view.addSubview(view)
        XCTAssertNil(session.boot(plan: plan, size: view.bounds.size).error)
        let navigation = session.presenter.navigationHost
        waitFor("UIKit lays out the tab toolbar") {
            !Agent(session: session).nativeInFlight() && navigation.activeRoute?.toolbarItems?.first?.frame(in: window) != nil
        }
        let route = try XCTUnwrap(navigation.activeRoute)
        let item = try XCTUnwrap(route.toolbarItems?.first)
        let frame = try XCTUnwrap(item.frame(in: window))
        XCTAssertNotEqual(frame.height, 44, accuracy: 1, "the fixture needs a non-44 pt item")
        let isMagenta: (UInt8, UInt8, UInt8, UInt8) -> Bool = { r, g, b, _ in r > 200 && b > 200 && g < 80 }
        let (shot, _) = renderBar(window, around: frame)
        let badge = try XCTUnwrap(renderedColorBounds(in: shot, matching: isMagenta))
        XCTAssertEqual(badge.width, 6, accuracy: 0.7)
        XCTAssertEqual(badge.height, frame.height / 2, accuracy: 0.7)

        // Finding A3: a transparent touch-intercepting view over the toolbar button must not hide its visible badge.
        let blocker = UIView(frame: window.bounds)
        blocker.backgroundColor = .clear
        blocker.isUserInteractionEnabled = true
        window.addSubview(blocker)
        let nav = try XCTUnwrap(route.navigationController)
        let tabs = try XCTUnwrap(nav.tabBarController)
        let overlay = try XCTUnwrap(tabs.view.subviews.first { $0 is BarBadgeOverlay })
        overlay.setNeedsLayout()
        overlay.layoutIfNeeded()
        waitForMainQueue()
        let (blockedShot, _) = renderBar(window, around: frame)
        let blockedBadge = try XCTUnwrap(renderedColorBounds(in: blockedShot, matching: isMagenta),
                                         "transparent touch blocker must not remove visible bottom-toolbar badge")
        XCTAssertEqual(blockedBadge.width, 6, accuracy: 0.7)
        XCTAssertEqual(blockedBadge.height, frame.height / 2, accuracy: 0.7)
        blocker.removeFromSuperview()

        // Finding A4: a tall bottom-toolbar badge (height=200) clips to the displayed toolbar band beside the tab bar
        // and never paints into the route above it.
        let favorite = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "favorite" })
        if favorite.isNativeButton {
            let origFace = session.presenter.buttonFace
            let tallFace = try makeBarFace(symbol: "star", style: nil, itemBadge: [
                "text": NSNull(), "background": [255, 0, 255, 255],
                "style": ["width": 6, "height": 200, "background_color": [255, 0, 255, 255]],
            ])
            session.presenter.buttonFace = { $0 == favorite.id ? tallFace : (origFace?($0) ?? ButtonFace()) }
            session.presenter.controls.facesChanged()
        } else {
            let badgeId = try XCTUnwrap(favorite.childNodes.first(where: { $0.kind == "view" })?.id
                ?? session.presenter.flats.children(of: favorite.id)?.first(where: { session.presenter.flats.leaves[$0] != nil }))
            session.presenter.apply(wireBatch([[
                "op": "style", "id": Int(badgeId),
                "style": ["width": 6, "height": 200, "background_color": [255, 0, 255, 255],
                          "written": ["width", "height", "background_color"]],
            ]]))
        }
        navigation.projectBottomToolbar(route, in: nav)
        overlay.setNeedsLayout()
        overlay.layoutIfNeeded()
        waitForMainQueue()
        let tabBarRect = tabs.tabBar.convert(tabs.tabBar.bounds, to: window)
        let aboveRect = CGRect(x: 0, y: max(0, tabBarRect.minY - 120), width: window.bounds.width, height: 118)
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = window.traitCollection.displayScale
        fmt.opaque = true
        let full = UIGraphicsImageRenderer(bounds: window.bounds, format: fmt).image { _ in
            UIColor.white.setFill()
            UIRectFill(window.bounds)
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let cropFmt = UIGraphicsImageRendererFormat(); cropFmt.scale = full.scale
        let aboveShot = UIGraphicsImageRenderer(size: aboveRect.size, format: cropFmt).image { _ in
            full.draw(at: CGPoint(x: -aboveRect.minX, y: -aboveRect.minY))
        }
        XCTAssertNil(renderedColorBounds(in: aboveShot, matching: isMagenta),
                     "height=200 bottom-toolbar badge must not paint into the route above \(tabBarRect.minY)")
        let bandShot = UIGraphicsImageRenderer(size: tabBarRect.size, format: cropFmt).image { _ in
            full.draw(at: CGPoint(x: -tabBarRect.minX, y: -tabBarRect.minY))
        }
        let clippedBadge = try XCTUnwrap(renderedColorBounds(in: bandShot, matching: isMagenta),
                                         "clipped tall badge must still paint inside the toolbar band")
        XCTAssertEqual(clippedBadge.width, 6, accuracy: 0.7)
        XCTAssertLessThanOrEqual(clippedBadge.height, tabBarRect.height + 0.7)

        // Switching to a tab with no bottom toolbar clears the badge from the shared tab container.
        let otherTab = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "tab-other" })
        session.presenter.press(otherTab.id)
        waitFor("switched to other tab") {
            !Agent(session: session).nativeInFlight() && tabs.selectedIndex == 1
        }
        overlay.setNeedsLayout()
        overlay.layoutIfNeeded()
        waitForMainQueue()
        let (otherShot, _) = renderBar(window, around: frame)
        XCTAssertNil(renderedColorBounds(in: otherShot, matching: isMagenta),
                     "unselected tab's bottom-toolbar badge must disappear")
    }

    /// Finding A1: a title-only bar button (no symbol, as allowed in bottom toolbars) honours
    /// authored badge geometry through `BarBadgeOverlay` at the trailing corner of the title item.
    func testTitleOnlyBarButtonHonoursAuthoredSixPointBadge() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("Liquid Glass bar items are iOS 26+") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering a bar requires a window scene") }
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        func titleFace(itemBadge: [String: Any]?) throws -> ButtonFace {
            var dict: [String: Any] = ["button": true, "title": "Favorites", "leading": true, "fits": true, "raster": false, "known": true]
            if let itemBadge { dict["itemBadge"] = itemBadge }
            return ButtonFace(json: try JSONSerialization.data(withJSONObject: dict))
        }
        faces[1] = try titleFace(itemBadge: [
            "text": NSNull(),
            "background": [255, 0, 255, 255],
            "style": ["width": 6, "height": 6, "border_radius_top_left": 3, "border_radius_top_right": 3,
                      "border_radius_bottom_right": 3, "border_radius_bottom_left": 3,
                      "background_color": [255, 0, 255, 255]],
        ])
        faces[2] = try titleFace(itemBadge: [
            "text": NSNull(),
            "background": [255, 0, 255, 255],
            "style": ["background_color": [255, 0, 255, 255]],
        ])
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button"]],
            ["op": "create", "id": 2, "kind": "control", "handlers": ["press"], "props": ["type": "button"]],
            ["op": "children", "id": 100, "ids": [1, 2]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let authoredShape = HeaderShape.Item(try XCTUnwrap(p.views[1]))
        XCTAssertNil(authoredShape.symbol)
        XCTAssertTrue(authoredShape.paintsAuthoredBadge)
        XCTAssertFalse(authoredShape.usesSystemBadge)
        let unsaidShape = HeaderShape.Item(try XCTUnwrap(p.views[2]))
        XCTAssertTrue(unsaidShape.usesSystemBadge)
        XCTAssertFalse(unsaidShape.paintsAuthoredBadge)

        let nav = UINavigationController(navigationBarClass: RouteNavigationBar.self, toolbarClass: nil)
        nav.setViewControllers([route], animated: false)
        let win = UIWindow(windowScene: scene)
        win.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        win.traitOverrides.userInterfaceStyle = .light
        win.rootViewController = nav
        win.makeKeyAndVisible()
        defer { win.isHidden = true }

        let authoredItem = p.navigationHost.barItem(authoredShape, route)
        let unsaidItem = p.navigationHost.barItem(unsaidShape, route)
        XCTAssertTrue(authoredItem is BadgeBarItem, "title items must support BarBadgeOverlay")
        XCTAssertNil(authoredItem.badge)
        XCTAssertNotNil(unsaidItem.badge)

        route.navigationItem.rightBarButtonItems = [authoredItem]
        nav.view.layoutIfNeeded()
        waitFor("title bar badge painted") {
            authoredItem.frame(in: nav.navigationBar) != nil
                && (authoredItem as? BadgeBarItem)?.badgeView.superview != nil
        }
        waitForMainQueue()
        let frame = try XCTUnwrap(authoredItem.frame(in: nav.navigationBar))
        XCTAssertGreaterThan(frame.width, 60, "title item should be wider than a symbol button")
        let (shot, origin) = renderBar(nav.navigationBar, around: frame)
        let dot = try XCTUnwrap(renderedColorBounds(in: shot) { r, g, b, _ in r > 200 && b > 200 && g < 80 })
            .offsetBy(dx: origin.x, dy: origin.y)
        XCTAssertEqual(dot.width, 6.0, accuracy: 0.7, "title item authored badge width is 6 pt, got \(dot)")
        XCTAssertEqual(dot.height, 6.0, accuracy: 0.7, "title item authored badge height is 6 pt, got \(dot)")
        XCTAssertGreaterThan(dot.midX, frame.maxX - 10, "badge sits at the trailing corner of the title item, not over the middle: dot=\(dot) item=\(frame)")
    }

    /// Exercises `BarItemBadge.paint` and `usesAuthoredGeometry` directly for both iOS 26+ and pre-26
    /// defaults: border-radius classification against the displayed indicator size, authored 6 pt dot,
    /// non-round corners, zero dimensions, percentages against displayed item width/height, CSS sizing
    /// constraints, box-sizing, wide badges uncropped by any 128 pt cap, and viewport clipping.
    func testPaintHonoursAuthoredGeometryDefaultsPercentagesAndVisibleBounds() throws {
        let p = Presenter()
        defer { p.reset() }
        var face = ButtonFace()
        p.buttonFace = { _ in face }
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button"]],
            ["op": "roots", "ids": [1]],
        ]))
        let node = try XCTUnwrap(p.views[1])
        let magenta = [255, 0, 255, 255]
        let viewport = CGRect(x: 0, y: 0, width: 402, height: 874)

        func paint(_ style: [String: Any], text: String? = nil,
                   itemFrame: CGRect = CGRect(x: 180, y: 8, width: 44, height: 44),
                   usesSystemBadge: Bool = false,
                   expectAuthored: Bool = true) throws -> (image: UIImage, frame: CGRect)? {
            face = try makeBarFace(symbol: "bell", itemBadge: [
                "text": text ?? NSNull(), "background": magenta, "style": style,
            ])
            p.controls.facesChanged()
            let item = HeaderShape.Item(node, usesNativeBadge: usesSystemBadge)
            XCTAssertEqual(item.paintsAuthoredBadge, expectAuthored)
            XCTAssertEqual(item.usesSystemBadge, usesSystemBadge && !expectAuthored)
            XCTAssertEqual(item.usesCompositedBadge, !usesSystemBadge && !expectAuthored)
            let badge = try XCTUnwrap(item.itemBadge)
            return badge.paint(for: itemFrame, visibleBounds: viewport, tint: .systemBlue,
                               dimmed: false, dark: false, rtl: false, scale: 3,
                               usesSystemBadge: usesSystemBadge)
        }

        // Unsaid size: stays on platform badge (system on iOS 26+, 8x8 composite before 26).
        let unsaidPre26 = try XCTUnwrap(paint(["background_color": magenta], usesSystemBadge: false, expectAuthored: false))
        XCTAssertEqual(unsaidPre26.frame.width, 8, accuracy: 0.1)
        XCTAssertEqual(unsaidPre26.frame.height, 8, accuracy: 0.1)
        let unsaid26 = try XCTUnwrap(paint(["background_color": magenta], usesSystemBadge: true, expectAuthored: false))
        XCTAssertEqual(unsaid26.frame.width, 18, accuracy: 0.1)
        XCTAssertEqual(unsaid26.frame.height, 18, accuracy: 0.1)

        // Finding A5: border-radius=5 is NOT full-round on iOS 26+'s ~18 pt indicator (so it paints as an
        // 18x18 rounded square with 5 pt corners), while 50% and 999 stay on UIKit's system badge; on
        // pre-26's 8 pt dot, 5 >= 4 is full-round so it stays on composite, while 5 < 7 on a string pill paints.
        let r5 = ["border_radius_top_left": 5, "border_radius_top_right": 5,
                  "border_radius_bottom_right": 5, "border_radius_bottom_left": 5]
        let rounded26 = try XCTUnwrap(paint(r5, usesSystemBadge: true, expectAuthored: true))
        XCTAssertEqual(rounded26.frame.width, 18, accuracy: 0.1)
        XCTAssertEqual(rounded26.frame.height, 18, accuracy: 0.1)
        let r5CG = try XCTUnwrap(rounded26.image.cgImage)
        // At (2, 2) pt (6, 6 px @3x): inside a 5 pt rounded square (dist from (5,5) = 4.24 < 5), outside a 9 pt circle (dist from (9,9) = 9.90 > 9).
        let cornerInside5 = try XCTUnwrap(SharePictureCase.rgba(r5CG, x: 6, y: 6))
        XCTAssertGreaterThan(cornerInside5.0, 200, "border-radius=5 on 18 pt badge must keep 5 pt corners, not collapse to a circle: \(cornerInside5)")
        let cornerOuter = try XCTUnwrap(SharePictureCase.rgba(r5CG, x: 0, y: 0))
        XCTAssertEqual(cornerOuter.3, 0, "border-radius=5 corner tip stays transparent")
        _ = try paint(r5, usesSystemBadge: false, expectAuthored: false)
        _ = try paint(r5, text: "7", usesSystemBadge: false, expectAuthored: true)
        _ = try paint(r5, text: "7", usesSystemBadge: true, expectAuthored: true)
        _ = try paint(["border_radius_top_left": ["pct": 50], "border_radius_top_right": ["pct": 50],
                       "border_radius_bottom_right": ["pct": 50], "border_radius_bottom_left": ["pct": 50]],
                      usesSystemBadge: true, expectAuthored: false)
        _ = try paint(["border_radius_top_left": 999, "border_radius_top_right": 999,
                       "border_radius_bottom_right": 999, "border_radius_bottom_left": 999],
                      text: "100", usesSystemBadge: true, expectAuthored: false)

        // Authored 6x6 pt dot.
        let six = try XCTUnwrap(paint([
            "width": 6, "height": 6,
            "border_radius_top_left": 3, "border_radius_top_right": 3,
            "border_radius_bottom_right": 3, "border_radius_bottom_left": 3,
        ], usesSystemBadge: true))
        XCTAssertEqual(six.frame.width, 6, accuracy: 0.1)
        XCTAssertEqual(six.frame.height, 6, accuracy: 0.1)

        // Non-round border-radius=0 triggers authored paint and fills the sharp corner pixel.
        let square = try XCTUnwrap(paint([
            "border_radius_top_left": 0, "border_radius_top_right": 0,
            "border_radius_bottom_right": 0, "border_radius_bottom_left": 0,
        ], usesSystemBadge: false))
        XCTAssertEqual(square.frame.width, 8, accuracy: 0.1)
        let sqCG = try XCTUnwrap(square.image.cgImage)
        let cornerPx = try XCTUnwrap(SharePictureCase.rgba(sqCG, x: 0, y: 0))
        XCTAssertGreaterThan(cornerPx.0, 200, "border-radius=0 keeps opaque square corner, got \(cornerPx)")

        // Zero width draws nothing.
        XCTAssertNil(try paint(["width": 0, "height": 6]))

        // Percentage resolves against the displayed item's size (44 pt -> 22 pt; 36 pt -> 18 pt).
        let pct44 = try XCTUnwrap(paint(["width": ["pct": 50]], itemFrame: CGRect(x: 180, y: 8, width: 44, height: 44)))
        XCTAssertEqual(pct44.frame.width, 22, accuracy: 0.1)
        XCTAssertEqual(pct44.frame.height, 8, accuracy: 0.1)
        let pct36 = try XCTUnwrap(paint(["width": ["pct": 50]], itemFrame: CGRect(x: 180, y: 8, width: 36, height: 36)))
        XCTAssertEqual(pct36.frame.width, 18, accuracy: 0.1)

        // Sizing constraints & aspect-ratio.
        let constrained = try XCTUnwrap(paint(["width": 6, "max_width": 4, "aspect_ratio": [1, 0]]))
        XCTAssertEqual(constrained.frame.width, 4, accuracy: 0.1)
        XCTAssertEqual(constrained.frame.height, 4, accuracy: 0.1)

        // Content-box padding adds to width.
        let padded = try XCTUnwrap(paint([
            "width": 12, "height": 12, "box_sizing": "content-box",
            "padding_left": 2, "padding_right": 2,
        ]))
        XCTAssertEqual(padded.frame.width, 16, accuracy: 0.1)
        XCTAssertEqual(padded.frame.height, 12, accuracy: 0.1)

        // Wide badge (160 pt) is uncropped when it fits inside the bar; pathological width is bounded by visibleBounds.
        let wide = try XCTUnwrap(paint(["width": 160, "height": 6]))
        XCTAssertEqual(wide.frame.width, 160, accuracy: 0.1)
        XCTAssertEqual(wide.frame.height, 6, accuracy: 0.1)
        let huge = try XCTUnwrap(paint(["width": 10000, "height": 6]))
        XCTAssertLessThanOrEqual(huge.frame.width, viewport.width + 0.1)
        XCTAssertGreaterThanOrEqual(huge.frame.minX, viewport.minX - 0.1)
        XCTAssertLessThanOrEqual(huge.frame.maxX, viewport.maxX + 0.1)

        // Finding 1: empty or disjoint visibleBounds (offscreen bar) returns nil rather than allocating an unbounded raster.
        face = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(), "background": magenta, "style": ["width": 50000, "height": 50000],
        ])
        p.controls.facesChanged()
        let hugeBadge = try XCTUnwrap(HeaderShape.Item(node, usesNativeBadge: true).itemBadge)
        let itemRect = CGRect(x: 180, y: 8, width: 36, height: 36)
        XCTAssertNil(hugeBadge.paint(for: itemRect, visibleBounds: .zero, tint: .systemBlue, dimmed: false, dark: false, rtl: false, scale: 3))
        XCTAssertNil(hugeBadge.paint(for: itemRect, visibleBounds: .null, tint: .systemBlue, dimmed: false, dark: false, rtl: false, scale: 3))
        XCTAssertNil(hugeBadge.paint(for: itemRect, visibleBounds: CGRect(x: 100000, y: 0, width: 400, height: 800), tint: .systemBlue, dimmed: false, dark: false, rtl: false, scale: 3))

        // Finding 5: intrinsic sizing keywords (`max-content`, `min-content`, `fit-content`) resolve against badge content,
        // give the border box regardless of `box-sizing`, and `"auto"` stays on the platform default.
        _ = try paint(["width": "auto", "background_color": magenta], usesSystemBadge: true, expectAuthored: false)
        let maxContentOne = try XCTUnwrap(paint(["width": 100, "max_width": "max-content"], text: "1", usesSystemBadge: true))
        XCTAssertLessThan(maxContentOne.frame.width, 12, "max-width=max-content clamps width=100 to '1' content width, got \(maxContentOne.frame)")
        let maxContentPadded = try XCTUnwrap(paint([
            "width": 100, "max_width": "max-content", "box_sizing": "content-box",
            "padding_left": 4, "padding_right": 4,
        ], text: "1", usesSystemBadge: true))
        XCTAssertEqual(maxContentPadded.frame.width, maxContentOne.frame.width + 8, accuracy: 0.1,
                       "max-content gives border-box size without double-counting content-box padding")
        let fitContentOne = try XCTUnwrap(paint(["width": 100, "max_width": "fit-content"], text: "1", usesSystemBadge: true))
        XCTAssertEqual(fitContentOne.frame.width, maxContentOne.frame.width, accuracy: 0.1)
        let minContentTwo = try XCTUnwrap(paint(["width": 100, "max_width": "min-content"], text: "12 new", usesSystemBadge: true))
        let maxContentTwo = try XCTUnwrap(paint(["width": 100, "max_width": "max-content"], text: "12 new", usesSystemBadge: true))
        XCTAssertLessThan(minContentTwo.frame.width, maxContentTwo.frame.width, "min-content breaks between words")
        let minWidth88 = try XCTUnwrap(paint(["width": 2, "min_width": "max-content"], text: "88", usesSystemBadge: true))
        XCTAssertGreaterThan(minWidth88.frame.width, 14, "min-width=max-content expands width=2 to hold '88'")
        XCTAssertNil(try paint(["width": 100, "max_width": "max-content"], text: nil, usesSystemBadge: true),
                     "empty dot with max-width=max-content and zero padding has zero width")

        // Finding 4: iOS 26+ overlay badge draws larger 12 pt typography than pre-26's 10 pt legacy font.
        let count26 = try XCTUnwrap(paint(r5, text: "88", usesSystemBadge: true, expectAuthored: true))
        let countPre26 = try XCTUnwrap(paint(r5, text: "88", usesSystemBadge: false, expectAuthored: true))
        XCTAssertGreaterThan(count26.frame.height, countPre26.frame.height + 3, "iOS 26+ count pill uses ~18.3 pt height vs pre-26 14 pt")
        let ink26 = try XCTUnwrap(renderedColorBounds(in: count26.image) { r, g, b, _ in g > 200 })
        let inkPre26 = try XCTUnwrap(renderedColorBounds(in: countPre26.image) { r, g, b, _ in g > 200 })
        XCTAssertGreaterThan(ink26.height, inkPre26.height + 1.0, "iOS 26+ count glyphs are taller than pre-26 10 pt font")
    }

    /// Findings B1 & B2: on iOS < 26, an unsaid badge preserves origin/main's `composite(onto:)` bitmap,
    /// `retintBarFaces` dimmed rebake, and accessibility (no synthetic value/label), while an authored-size
    /// badge transitions cleanly to the bare symbol + `BarBadgeOverlay`.
    func testPreIOS26UnsaidBadgeMatchesCompositeAndAccessibilityWhileAuthoredUsesOverlay() throws {
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        faces[1] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": [255, 0, 0, 255],
            "style": ["background_color": [255, 0, 0, 255]],
        ])
        faces[2] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": ["sys": "@tint", "c": [0, 122, 255, 255]],
            "style": ["background_color": ["sys": "@tint", "c": [0, 122, 255, 255]]],
        ])
        faces[3] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": "7",
            "background": [255, 59, 48, 255],
            "style": ["background_color": [255, 59, 48, 255]],
        ])
        faces[5] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": ["sys": "@tint/0.2", "c": [0, 122, 255, 51]],
            "style": ["background_color": ["sys": "@tint/0.2", "c": [0, 122, 255, 51]]],
        ])
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Alerts"]],
            ["op": "create", "id": 2, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "TintDot"]],
            ["op": "create", "id": 3, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Inbox"]],
            ["op": "create", "id": 5, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "PartialTintDot"]],
            ["op": "children", "id": 100, "ids": [1, 2, 3, 5]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))
        let nav = UINavigationController(rootViewController: route)

        // B1: unsaid red dot composites an alwaysOriginal 8x8 oval at the top-trailing corner with no overlay.
        let redNode = try XCTUnwrap(p.views[1])
        let redShape = HeaderShape.Item(redNode, usesNativeBadge: false)
        XCTAssertTrue(redShape.usesCompositedBadge)
        XCTAssertFalse(redShape.paintsAuthoredBadge)
        let redItem = try XCTUnwrap(p.navigationHost.barItem(redShape, route) as? BadgeBarItem)
        XCTAssertNil(redItem.paintBadge)
        let redImg = try XCTUnwrap(redItem.image)
        XCTAssertEqual(redImg.renderingMode, .alwaysOriginal)
        XCTAssertFalse(redImg.isSymbolImage)
        let redBounds = try XCTUnwrap(renderedColorBounds(in: redImg) { r, g, b, a in r > 200 && g < 50 && b < 50 && a > 200 })
        XCTAssertEqual(redBounds.width, 8, accuracy: 1.0)
        XCTAssertEqual(redBounds.height, 8, accuracy: 1.0)

        // An unsized tint-following (`@tint`) dot composites the full tint on a dimmed bar, matching origin/main,
        // while a partial tint share (`@tint/0.2`) still dims and restores via retintBarFaces.
        let tintNode = try XCTUnwrap(p.views[2])
        let tintShape = HeaderShape.Item(tintNode, usesNativeBadge: false)
        let tintItem = p.navigationHost.barItem(tintShape, route)
        let normalData = try XCTUnwrap(tintItem.image?.pngData())
        let partialNode = try XCTUnwrap(p.views[5])
        let partialShape = HeaderShape.Item(partialNode, usesNativeBadge: false)
        let partialItem = p.navigationHost.barItem(partialShape, route)
        let partialNormalData = try XCTUnwrap(partialItem.image?.pngData())
        let blueTint = UIColor(red: 0, green: 122.0 / 255.0, blue: 1, alpha: 1)
        let bell = try XCTUnwrap(FaceSymbol.image("bell", points: FaceSymbol.barItemPoints))
        let tintBadge = try XCTUnwrap(tintShape.itemBadge)
        let directNormal = tintBadge.composite(onto: bell, tint: blueTint, dimmed: false, dark: false)
        let directDimmed = tintBadge.composite(onto: bell, tint: blueTint, dimmed: true, dark: false)
        XCTAssertEqual(directDimmed.pngData(), directNormal.pngData(),
                       "bgFollowsTint dot must composite the full tint when dimmed, matching origin/main")
        let dimmedBlueBounds = try XCTUnwrap(renderedColorBounds(in: directDimmed) { r, g, b, a in
            r < 60 && b > 200 && a > 200
        }, "dimmed bgFollowsTint dot and glyph must stay blue, not gray")
        XCTAssertGreaterThanOrEqual(dimmedBlueBounds.maxX, directDimmed.size.width - 1.5)
        XCTAssertLessThanOrEqual(dimmedBlueBounds.minY, 1.5)
        nav.navigationBar.tintAdjustmentMode = .dimmed
        p.navigationHost.retintBarFaces(in: nav)
        let dimmedData = try XCTUnwrap(tintItem.image?.pngData())
        XCTAssertEqual(dimmedData, normalData,
                       "pre-26 bgFollowsTint composited badge must match origin/main when dimmed")
        let partialDimmedData = try XCTUnwrap(partialItem.image?.pngData())
        XCTAssertNotEqual(partialDimmedData, partialNormalData,
                          "pre-26 partial-tint composited badge must rebake dimmed via retintBarFaces")

        // Finding 3: creating a blue symbol with an unsized fixed-red badge while the bar is dimmed must keep the
        // original glyph tint (not bake gray), because retintBarFaces skips badges without a tint share on undim.
        faces[4] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": [255, 0, 0, 255],
            "style": ["background_color": [255, 0, 0, 255]],
        ])
        p.apply(wireBatch([
            ["op": "create", "id": 4, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "DimmedFixed"]],
            ["op": "children", "id": 100, "ids": [1, 2, 3, 5, 4]],
        ]))
        let dimmedFixedNode = try XCTUnwrap(p.views[4])
        let dimmedFixedItem = p.navigationHost.barItem(HeaderShape.Item(dimmedFixedNode, usesNativeBadge: false), route)
        let dimmedFixedImg = try XCTUnwrap(dimmedFixedItem.image)
        XCTAssertEqual(dimmedFixedImg.pngData(), redImg.pngData(),
                       "pre-26 fixed-red badge created while dimmed must keep the original blue glyph tint")
        nav.navigationBar.tintAdjustmentMode = .normal
        p.navigationHost.retintBarFaces(in: nav)
        XCTAssertEqual(tintItem.image?.pngData(), normalData, "bgFollowsTint composited badge stays full tint on normal")
        XCTAssertEqual(partialItem.image?.pngData(), partialNormalData, "partial-tint composited badge restores when bar returns to normal")
        XCTAssertEqual(dimmedFixedItem.image?.pngData(), redImg.pngData(), "fixed-red badge keeps blue symbol after returning to normal")

        // B1: switching from unsaid composited dot to authored 6x6 dot switches back to bare SF Symbol + overlay.
        faces[1] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": [255, 0, 0, 255],
            "style": ["width": 6, "height": 6, "background_color": [255, 0, 0, 255]],
        ])
        p.controls.facesChanged()
        let authoredShape = HeaderShape.Item(redNode, usesNativeBadge: false)
        XCTAssertTrue(authoredShape.paintsAuthoredBadge)
        XCTAssertFalse(authoredShape.usesCompositedBadge)
        XCTAssertFalse(redShape.hasSameImage(as: authoredShape))
        let updatedItem = try XCTUnwrap(p.navigationHost.barItem(authoredShape, route) as? BadgeBarItem)
        XCTAssertTrue(updatedItem === redItem)
        XCTAssertEqual(updatedItem.image?.isSymbolImage, true)
        XCTAssertNotNil(updatedItem.paintBadge)

        // B2: unsaid string badge "7" on pre-26 preserves origin/main accessibility (with and without aria-pressed).
        let inboxNode = try XCTUnwrap(p.views[3])
        let inboxItem = p.navigationHost.barItem(HeaderShape.Item(inboxNode, usesNativeBadge: false), route)
        XCTAssertEqual(inboxItem.accessibilityLabel, "Inbox")
        XCTAssertNil(inboxItem.accessibilityValue)
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["accessibilityPressed": "true"]]]))
        let pressedInbox = p.navigationHost.barItem(HeaderShape.Item(inboxNode, usesNativeBadge: false), route)
        XCTAssertTrue(pressedInbox === inboxItem)
        XCTAssertEqual(pressedInbox.accessibilityLabel, "Inbox")
        XCTAssertEqual(pressedInbox.accessibilityValue, "1")

        // Pre-26 authored-size badges resolve dimmed tint fills identically to `composite(onto:)`:
        // full `@tint` stays undimmed with the app's root accent (never flashing system blue),
        // while `@tint/0.2` dims.
        let pinkTint = UIColor(red: 1, green: 0, blue: 128.0 / 255.0, alpha: 1)
        p.apply(wireBatch([["op": "style", "id": 100, "style": ["accent_color": [255, 0, 128, 255]]]]))
        let traits = UITraitCollection(traitsFrom: [
            UITraitCollection(userInterfaceStyle: .light),
            UITraitCollection(displayScale: 3),
        ])
        let barRect = CGRect(x: 180, y: 8, width: 36, height: 36)
        let viewport = CGRect(x: 0, y: 0, width: 402, height: 874)
        let dimmedPinkBarTint = pinkTint.dimmedTint(share: 1)
        faces[2] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": ["sys": "@tint", "c": [0, 122, 255, 255]],
            "style": ["width": 6, "height": 6, "background_color": ["sys": "@tint", "c": [0, 122, 255, 255]]],
        ])
        faces[3] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": "8",
            "background": [0, 0, 0, 255],
            "foreground": ["sys": "@tint", "c": [0, 122, 255, 255]],
            "style": ["width": 24, "height": 24, "background_color": [0, 0, 0, 255]],
        ])
        faces[5] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": NSNull(),
            "background": ["sys": "@tint/0.2", "c": [0, 122, 255, 51]],
            "style": ["width": 6, "height": 6, "background_color": ["sys": "@tint/0.2", "c": [0, 122, 255, 51]]],
        ])
        p.controls.facesChanged()
        let authoredTintPre26 = HeaderShape.Item(tintNode, usesNativeBadge: false)
        XCTAssertNil(authoredTintPre26.accent)
        XCTAssertNil(tintNode.ownAccent, "root accent-color lives on AppAccent/window, not button ownAccent")
        let authoredTintAccDim = try XCTUnwrap(authoredTintPre26.paintBadge(
            for: barRect, visibleBounds: viewport, traits: traits,
            dimmed: true, rtl: false, barTint: dimmedPinkBarTint, buttonAccent: pinkTint
        ))
        let accDimCG = try XCTUnwrap(authoredTintAccDim.image.cgImage)
        let accDimPx = try XCTUnwrap(SharePictureCase.rgba(accDimCG, x: accDimCG.width / 2, y: accDimCG.height / 2))
        XCTAssertEqual(accDimPx.0, 255); XCTAssertEqual(accDimPx.1, 0); XCTAssertEqual(accDimPx.2, 128); XCTAssertEqual(accDimPx.3, 255)
        let authoredTintNoAccDim = try XCTUnwrap(authoredTintPre26.paintBadge(
            for: barRect, visibleBounds: viewport, traits: traits,
            dimmed: true, rtl: false, barTint: dimmedPinkBarTint, buttonAccent: nil
        ))
        let noAccDimCG = try XCTUnwrap(authoredTintNoAccDim.image.cgImage)
        let noAccDimPx = try XCTUnwrap(SharePictureCase.rgba(noAccDimCG, x: noAccDimCG.width / 2, y: noAccDimCG.height / 2))
        XCTAssertEqual(Int(noAccDimPx.0), 255, accuracy: 2, "pre-26 dimmed @tint dot must keep pink root accent, not flash blue: \(noAccDimPx)")
        XCTAssertEqual(Int(noAccDimPx.1), 0, accuracy: 2)
        XCTAssertEqual(Int(noAccDimPx.2), 128, accuracy: 2)
        let authoredFgPre26 = HeaderShape.Item(inboxNode, usesNativeBadge: false)
        let fgNoAccDim = try XCTUnwrap(authoredFgPre26.paintBadge(
            for: barRect, visibleBounds: viewport, traits: traits,
            dimmed: true, rtl: false, barTint: dimmedPinkBarTint, buttonAccent: nil
        ))
        XCTAssertNotNil(renderedColorBounds(in: fgNoAccDim.image) { r, g, b, a in r > 200 && g < 40 && b > 80 && b < 170 && a > 200 },
                        "pre-26 dimmed @tint foreground text must keep pink root accent")
        let authoredPartialPre26 = HeaderShape.Item(partialNode, usesNativeBadge: false)
        let partialPre26Norm = try XCTUnwrap(authoredPartialPre26.paintBadge(
            for: barRect, visibleBounds: viewport, traits: traits,
            dimmed: false, rtl: false, barTint: pinkTint, buttonAccent: nil
        ))
        let partialPre26Dim = try XCTUnwrap(authoredPartialPre26.paintBadge(
            for: barRect, visibleBounds: viewport, traits: traits,
            dimmed: true, rtl: false, barTint: dimmedPinkBarTint, buttonAccent: nil
        ))
        XCTAssertNotEqual(partialPre26Dim.image.pngData(), partialPre26Norm.image.pngData(),
                          "pre-26 authored @tint/0.2 badge still dims when dimmed, matching composite(onto:)")
    }

    func testBadgeAccessibilityPreservesAuthoredDescriptionsAndHiddenSubtrees() throws {
        let p = Presenter()
        defer { p.reset() }
        var faces: [UInt32: ButtonFace] = [:]
        p.buttonFace = { faces[$0] ?? ButtonFace() }
        faces[20] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": "3", "accessibilityText": "three active filters",
            "background": [255, 0, 0, 255], "style": ["width": 20],
        ])
        faces[21] = try makeBarFace(symbol: "bell", itemBadge: [
            "text": "7", "accessibilityText": NSNull(),
            "background": [255, 0, 0, 255], "style": ["width": 20],
        ])
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            // Finding A2: custom link named from content keeps "Filters three active filters" whether width is stated or not.
            ["op": "create", "id": 10, "kind": "button", "props": ["href": "/filters"]],
            ["op": "create", "id": 11, "kind": "image", "props": ["symbolName": "bell", "accessibilityLabel": "Filters"]],
            ["op": "create", "id": 12, "kind": "view", "style": ["width": 20, "background_color": [255, 0, 0, 255]]],
            ["op": "create", "id": 13, "kind": "text", "props": ["text": "3", "accessibilityLabel": "three active filters"]],
            ["op": "children", "id": 12, "ids": [13]],
            ["op": "children", "id": 10, "ids": [11, 12]],
            // Custom button with aria-pressed and count digits that appear in its label ("Inbox 10", count "1").
            ["op": "create", "id": 1, "kind": "button", "props": ["accessibilityLabel": "Inbox 10", "accessibilityPressed": "true"]],
            ["op": "create", "id": 2, "kind": "image", "props": ["symbolName": "bell"]],
            ["op": "create", "id": 3, "kind": "view", "style": ["width": 20, "background_color": [255, 0, 0, 255]]],
            ["op": "create", "id": 4, "kind": "text", "props": ["text": "1"]],
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            // Native controls with described and aria-hidden counts.
            ["op": "create", "id": 20, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Filters"]],
            ["op": "create", "id": 21, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Inbox"]],
            ["op": "children", "id": 100, "ids": [10, 1, 20, 21]],
            ["op": "roots", "ids": [100]],
        ]))
        let route = RouteController(try XCTUnwrap(p.views[100]))

        let linkNode = try XCTUnwrap(p.views[10])
        let linkItem = p.navigationHost.barItem(HeaderShape.Item(linkNode), route)
        XCTAssertEqual(linkItem.accessibilityLabel, "Filters three active filters")
        XCTAssertNil(linkItem.accessibilityValue)
        // Removing width keeps the exact same accessible name and value.
        p.apply(wireBatch([["op": "style", "id": 12, "style": ["background_color": [255, 0, 0, 255]]]]))
        let unsizedLinkItem = p.navigationHost.barItem(HeaderShape.Item(linkNode), route)
        XCTAssertEqual(unsizedLinkItem.accessibilityLabel, "Filters three active filters")
        XCTAssertNil(unsizedLinkItem.accessibilityValue)
        // Re-adding width and hiding badge removes badge from content name without synthesizing a value.
        p.apply(wireBatch([
            ["op": "style", "id": 12, "style": ["width": 20, "background_color": [255, 0, 0, 255]]],
            ["op": "props", "id": 12, "set": ["accessibilityElementsHidden": "true"]],
        ]))
        let hiddenLinkItem = p.navigationHost.barItem(HeaderShape.Item(linkNode), route)
        XCTAssertEqual(hiddenLinkItem.accessibilityLabel, "Filters")
        XCTAssertNil(hiddenLinkItem.accessibilityValue)

        let toggleNode = try XCTUnwrap(p.views[1])
        let toggleItem = p.navigationHost.barItem(HeaderShape.Item(toggleNode), route)
        XCTAssertEqual(toggleItem.accessibilityLabel, "Inbox 10, 1")
        XCTAssertEqual(toggleItem.accessibilityValue, "1")
        p.apply(wireBatch([["op": "props", "id": 3, "set": ["accessibilityElementsHidden": "true"]]]))
        let hiddenItem = p.navigationHost.barItem(HeaderShape.Item(toggleNode), route)
        XCTAssertTrue(hiddenItem === toggleItem)
        XCTAssertEqual(hiddenItem.accessibilityLabel, "Inbox 10")
        XCTAssertEqual(hiddenItem.accessibilityValue, "1")

        let nativeDescribed = p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[20])), route)
        XCTAssertEqual(nativeDescribed.accessibilityLabel, "Filters")
        XCTAssertEqual(nativeDescribed.accessibilityValue, "three active filters")

        let nativeHidden = p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[21])), route)
        XCTAssertEqual(nativeHidden.accessibilityLabel, "Inbox")
        XCTAssertNil(nativeHidden.accessibilityValue)
    }

    func testCustomBarButtonFlatLeafDotBadgeHonoursSixPointSize() throws {
        let p = Presenter()
        defer { p.reset() }
        p.apply(wireBatch([
            ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
            ["op": "create", "id": 1, "kind": "button", "handlers": ["press"], "props": ["accessibilityLabel": "Filters"]],
            ["op": "create", "id": 2, "kind": "image", "props": ["symbolName": "bell"]],
            ["op": "create", "id": 3, "kind": "view",
             "style": ["width": 6, "height": 6, "border_radius_top_left": 3, "border_radius_top_right": 3,
                       "border_radius_bottom_right": 3, "border_radius_bottom_left": 3,
                       "background_color": [255, 0, 255, 255]]],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "children", "id": 100, "ids": [1]],
            ["op": "roots", "ids": [100]],
        ]))
        let shape = HeaderShape.Item(try XCTUnwrap(p.views[1]))
        let badge = try XCTUnwrap(shape.itemBadge, "flat-leaf dot box on a custom bar button is read as its badge")
        XCTAssertTrue(badge.usesAuthoredGeometry(usesSystemBadge: HeaderShape.Item.usesNativeBarBadge))
        XCTAssertTrue(shape.paintsAuthoredBadge)
        XCTAssertFalse(shape.usesSystemBadge)
        let painted = try XCTUnwrap(badge.paint(for: CGRect(x: 180, y: 8, width: 36, height: 36),
                                                visibleBounds: CGRect(x: 0, y: 0, width: 402, height: 874),
                                                tint: .systemBlue, dimmed: false, dark: false, rtl: false, scale: 3))
        XCTAssertEqual(painted.frame.width, 6, accuracy: 0.1)
        XCTAssertEqual(painted.frame.height, 6, accuracy: 0.1)
    }

    /// Findings 2 & 4: changing only `border-radius=5` keeps an indicator dot at UIKit's indicator center
    /// (both LTR and RTL) and keeps a count badge's `"88"` glyph typography and placement matching UIKit.
    func testChangingOnlyCornerRadiusKeepsUIKitsIndicatorPositionAndCountTypography() throws {
        guard #available(iOS 26.0, *) else { throw XCTSkip("Liquid Glass bar items are iOS 26+") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "rendering a navigation bar requires a window scene") }

        func measure(text: String?, radius: Double?, rtl: Bool) throws -> (item: CGRect, badge: CGRect, glyphs: CGRect?) {
            let p = Presenter()
            defer { p.reset() }
            var style: [String: Any] = ["background_color": [255, 0, 255, 255]]
            if let radius {
                style["border_radius_top_left"] = radius
                style["border_radius_top_right"] = radius
                style["border_radius_bottom_right"] = radius
                style["border_radius_bottom_left"] = radius
            }
            var itemBadge: [String: Any] = ["text": text ?? NSNull(), "background": [255, 0, 255, 255], "style": style]
            if text != nil { itemBadge["foreground"] = [0, 255, 0, 255] }
            let face = try makeBarFace(symbol: "bell", itemBadge: itemBadge)
            p.buttonFace = { _ in face }
            p.apply(wireBatch([
                ["op": "create", "id": 100, "kind": "view", "props": ["semanticTag": "header"]],
                ["op": "create", "id": 1, "kind": "control", "handlers": ["press"], "props": ["type": "button", "accessibilityLabel": "Inbox"]],
                ["op": "children", "id": 100, "ids": [1]],
                ["op": "roots", "ids": [100]],
            ]))
            let route = RouteController(try XCTUnwrap(p.views[100]))
            let nav = UINavigationController(navigationBarClass: RouteNavigationBar.self, toolbarClass: nil)
            nav.setViewControllers([route], animated: false)
            let win = UIWindow(windowScene: scene)
            win.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
            win.traitOverrides.userInterfaceStyle = .light
            win.traitOverrides.layoutDirection = rtl ? .rightToLeft : .leftToRight
            nav.view.semanticContentAttribute = rtl ? .forceRightToLeft : .forceLeftToRight
            nav.navigationBar.semanticContentAttribute = rtl ? .forceRightToLeft : .forceLeftToRight
            win.rootViewController = nav
            win.makeKeyAndVisible()
            defer { win.isHidden = true }
            let item = p.navigationHost.barItem(HeaderShape.Item(try XCTUnwrap(p.views[1])), route)
            route.navigationItem.rightBarButtonItems = [item]
            win.updateTraitsIfNeeded()
            nav.view.layoutIfNeeded()
            waitFor("bar item laid out") { item.frame(in: nav.navigationBar) != nil }
            waitForMainQueue()
            let f = try XCTUnwrap(item.frame(in: nav.navigationBar))
            let fWin = nav.navigationBar.convert(f, to: win)
            let (shot, origin) = renderBar(win, around: fWin)
            let bg = try XCTUnwrap(renderedColorBounds(in: shot) { r, g, b, _ in
                (r > 200 && b > 200 && g < 80) || (g > 180 && r < 100 && b < 100)
            }).offsetBy(dx: origin.x, dy: origin.y)
            let fg = renderedColorBounds(in: shot) { r, g, b, _ in g > 160 && r < 120 && b < 120 }?.offsetBy(dx: origin.x, dy: origin.y)
            return (fWin, bg, fg)
        }

        // Finding 2: changing only border-radius=5 keeps the indicator at UIKit's exact center in LTR and RTL.
        for rtl in [false, true] {
            let sys = try measure(text: nil, radius: nil, rtl: rtl)
            let r5 = try measure(text: nil, radius: 5, rtl: rtl)
            let sysDX = sys.badge.midX - sys.item.midX, sysDY = sys.badge.midY - sys.item.midY
            let r5DX = r5.badge.midX - r5.item.midX, r5DY = r5.badge.midY - r5.item.midY
            XCTAssertEqual(r5DX, sysDX, accuracy: 0.8, "border-radius=5 x center must match UIKit (rtl=\(rtl)): r5=\(r5DX) sys=\(sysDX)")
            XCTAssertEqual(r5DY, sysDY, accuracy: 0.8, "border-radius=5 y center must match UIKit (rtl=\(rtl)): r5=\(r5DY) sys=\(sysDY)")
            XCTAssertEqual(r5.badge.width, sys.badge.width, accuracy: 0.8, "border-radius=5 keeps UIKit's dot width")
            XCTAssertEqual(r5.badge.height, sys.badge.height, accuracy: 0.8, "border-radius=5 keeps UIKit's dot height")
        }

        // Finding 4: changing only border-radius=5 on count "88" preserves UIKit's glyph size and pill position.
        let sysCount = try measure(text: "88", radius: nil, rtl: false)
        let r5Count = try measure(text: "88", radius: 5, rtl: false)
        let sysGlyphs = try XCTUnwrap(sysCount.glyphs)
        let r5Glyphs = try XCTUnwrap(r5Count.glyphs)
        XCTAssertEqual(r5Glyphs.width, sysGlyphs.width, accuracy: 0.8,
                       "count '88' glyph width must match UIKit (got \(r5Glyphs.width) vs \(sysGlyphs.width))")
        XCTAssertEqual(r5Glyphs.height, sysGlyphs.height, accuracy: 0.8,
                       "count '88' glyph height must match UIKit (got \(r5Glyphs.height) vs \(sysGlyphs.height))")
        XCTAssertEqual(r5Count.badge.midX - r5Count.item.midX, sysCount.badge.midX - sysCount.item.midX, accuracy: 1.0,
                       "count '88' horizontal placement matches UIKit")
        XCTAssertEqual(r5Count.badge.midY - r5Count.item.midY, sysCount.badge.midY - sysCount.item.midY, accuracy: 1.0,
                       "count '88' vertical placement matches UIKit")
    }
}
#endif
