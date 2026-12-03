#if os(iOS)
import UIKit
#else
import AppKit
#endif
import XCTest
@testable import ExactKit

/// A menu's titled sections (LLP 1021 D3, amended 2026-11-12; #118): a
/// `role="group"` row is a section of its own rows, titled by its accessible
/// name, on iOS an inline `UIMenu(title:)` and on macOS a section header
/// between separators. Its rows choose as any other row, and an item reads
/// what its row shows and is named by the row's label (§5.2). iOS on a simulator,
/// `bun host/apple/build.mjs --test --ios --only MenuSectionTests`; macOS,
/// `bun host/apple/build.mjs --test --only MenuSectionTests`.
final class MenuSectionTests: XCTestCase {
    #if os(iOS)
    private var window: UIWindow!
    #else
    private var window: NSWindow!
    #endif

    /// Presets (2): Pair (3), then "Your presets" (4: Fireball 5, Comet 6),
    /// then a group titled by its text Mine (7: the text 8, Saved 9), then
    /// an untitled group (10: Reset 11), then an empty titled one (12).
    private func presenter() -> Presenter {
        let p = Presenter()
        #if os(iOS)
        // Where the tests are hosted, a scene's window; UIKit presents a menu from a view controller's view in one.
        let frame = CGRect(x: 0, y: 0, width: 400, height: 600), root = UIViewController()
        window = hostedWindowScene().map { UIWindow(windowScene: $0) } ?? UIWindow(frame: frame)
        window.frame = frame
        window.rootViewController = root
        p.viewport.frame = window.bounds
        root.view.addSubview(p.viewport)
        window.makeKeyAndVisible()
        #else
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 600), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        p.viewport.frame = NSRect(x: 0, y: 0, width: 400, height: 600)
        window.contentView = p.viewport
        #endif
        func row(_ id: Int, _ label: String) -> [[String: Any]] {
            [["op": "create", "id": 100 + id, "kind": "text", "props": ["text": label]],
             ["op": "frame", "id": 100 + id, "x": 0.0, "y": 0.0, "w": 180.0, "h": 20.0],
             ["op": "create", "id": id, "kind": "button", "handlers": ["press"], "props": ["popovertarget": "presets", "popovertargetaction": "hide"]],
             ["op": "frame", "id": id, "x": 0.0, "y": 0.0, "w": 200.0, "h": 30.0], ["op": "children", "id": id, "ids": [100 + id]]]
        }
        var ops: [[String: Any]] = [
            ["op": "create", "id": 1, "kind": "button", "props": ["popovertarget": "presets"]],
            ["op": "create", "id": 2, "kind": "view", "props": ["popover": "auto", "id": "presets", "accessibilityRole": "menu", "accessibilityLabel": "Presets"]],
            ["op": "create", "id": 4, "kind": "view", "props": ["accessibilityRole": "group", "accessibilityLabel": "Your presets"]],
            ["op": "create", "id": 7, "kind": "view", "props": ["accessibilityRole": "group", "accessibilityLabelledBy": "mine"]],
            ["op": "create", "id": 8, "kind": "text", "props": ["text": "Mine", "id": "mine"]],
            ["op": "create", "id": 10, "kind": "view", "props": ["accessibilityRole": "group"]],
            ["op": "create", "id": 12, "kind": "view", "props": ["accessibilityRole": "group", "accessibilityLabel": "Empty"]],
            ["op": "create", "id": 20, "kind": "view"],
        ]
        ops += row(3, "Pair") + row(5, "Fireball") + row(6, "Comet") + row(9, "Saved") + row(11, "Reset")
        ops += [["op": "children", "id": 4, "ids": [5, 6]], ["op": "children", "id": 7, "ids": [8, 9]], ["op": "children", "id": 10, "ids": [11]],
                ["op": "children", "id": 2, "ids": [3, 4, 7, 10, 12]],
                ["op": "children", "id": 20, "ids": [1, 2]], ["op": "roots", "ids": [20]],
                ["op": "frame", "id": 20, "x": 0.0, "y": 0.0, "w": 400.0, "h": 600.0],
                ["op": "frame", "id": 1, "x": 20.0, "y": 20.0, "w": 120.0, "h": 40.0],
                ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 220.0, "h": 300.0],
                ["op": "frame", "id": 8, "x": 0.0, "y": 0.0, "w": 180.0, "h": 20.0]]
        for id in [4, 7, 10, 12] { ops.append(["op": "frame", "id": id, "x": 0.0, "y": 0.0, "w": 200.0, "h": 60.0]) }
        p.apply(wireBatch(ops))
        return p
    }

    func testAGroupIsMenuShaped() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        XCTAssertTrue(pop.menuShaped)
        p.apply(wireBatch([["op": "create", "id": 30, "kind": "view", "props": ["semanticTag": "hr"]],
                           ["op": "children", "id": 4, "ids": [5, 30, 6]]]))
        XCTAssertFalse(pop.menuShaped, "a section holds rows only")
    }

    func testSymbolAndTwoTextsMakeAMenuItemInsideOrOutsideASection() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        var column = ButtonFace(); column.placement = "top"; column.fits = false
        p.buttonFace = { $0 == 5 ? column : ButtonFace() }
        p.apply(wireBatch([
            ["op": "create", "id": 30, "kind": "image", "props": ["imageSource": "symbol:sf/flame.fill", "symbolName": "flame.fill"]],
            ["op": "create", "id": 31, "kind": "text", "props": ["text": "Deals fire damage"]],
            ["op": "style", "id": 5, "style": ["display": "flex", "flex_direction": "column"]],
            ["op": "children", "id": 5, "ids": [30, 105, 31]],
            ["op": "children", "id": 2, "ids": [4]],
        ]))
        for grouped in [true, false] {
            if !grouped {
                p.apply(wireBatch([["op": "children", "id": 4, "ids": [6]],
                                   ["op": "children", "id": 2, "ids": [5]]]))
            }
            XCTAssertTrue(pop.menuShaped)
            #if os(iOS)
            var items = p.menus.items(of: pop)
            if grouped {
                let section = try XCTUnwrap(items.first as? UIMenu)
                XCTAssertTrue(section.options.contains(.displayInline))
                XCTAssertEqual(section.title, "Your presets")
                items = section.children
            }
            let item = try XCTUnwrap(items.first as? UIAction)
            #else
            let items = p.menus.menu(of: pop).items
            if grouped { XCTAssertEqual(items.first?.title, "Your presets") }
            let item = try XCTUnwrap(items.first { !$0.isSectionHeader })
            #endif
            if #available(macOS 14.4, *) {
                XCTAssertEqual(item.title, "Fireball")
                XCTAssertEqual(item.subtitle, "Deals fire damage")
            }
            XCTAssertNotNil(item.image)
        }
    }

    /// An item is read from what its row shows and exposes (expo/exact#1568's
    /// rows): a `display: none` text is in neither its title nor its
    /// subtitle, and a row left with no words is titled by its authored label.
    /// On iOS that label names the item for accessibility, whatever its title.
    func testAnItemReadsItsRowsShownContentAndKeepsItsLabel() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        // As the kernel reads them: an `aria-hidden` text is in the face, a `display: none` one is not.
        var board = ButtonFace(); board.title = "Pair"; board.subtitle = "Any dice, any rule"; board.label = "Choose board"; board.fits = false
        var comet = ButtonFace(); comet.label = "Shooting star"
        p.buttonFace = { [3: board, 6: comet][$0] ?? ButtonFace() }
        p.apply(wireBatch([
            // A checked row named by its label, its two texts `aria-hidden`.
            ["op": "create", "id": 30, "kind": "text", "props": ["text": "Any dice, any rule", "accessibilityElementsHidden": "true"]],
            ["op": "props", "id": 103, "set": ["accessibilityElementsHidden": "true"]],
            ["op": "props", "id": 3, "set": ["accessibilityLabel": "Choose board", "accessibilityChecked": "true"]],
            ["op": "children", "id": 3, "ids": [103, 30]],
            // Two stacked texts and a third the page hides.
            ["op": "create", "id": 31, "kind": "text", "props": ["text": "Deals fire damage"]],
            ["op": "create", "id": 32, "kind": "text", "props": ["text": "Debug"], "style": ["display": "none"]],
            ["op": "children", "id": 5, "ids": [105, 31, 32]],
            // A labelled row whose one text the page hides.
            ["op": "style", "id": 106, "style": ["display": "none"]],
            ["op": "props", "id": 6, "set": ["accessibilityLabel": "Shooting star"]],
            // A labelled row whose text shows.
            ["op": "props", "id": 11, "set": ["accessibilityLabel": "Start over"]],
            // A labelled row whose two stacked texts have no words.
            ["op": "props", "id": 109, "set": ["text": ""]],
            ["op": "create", "id": 33, "kind": "text", "props": ["text": ""]],
            ["op": "props", "id": 9, "set": ["accessibilityLabel": "Saved boards"]],
            ["op": "children", "id": 9, "ids": [109, 33]],
            ["op": "children", "id": 2, "ids": [3, 5, 6, 11, 9]],
        ]))
        #if os(iOS)
        let items = p.menus.items(of: pop).compactMap { $0 as? UIAction }
        // UIKit reads the row with no label from its title and subtitle.
        XCTAssertEqual(items.map(\.accessibilityLabel), ["Choose board", nil, "Shooting star", "Start over", "Saved boards"])
        // A menu that stays open is given again when a row's label changes (`updateKeptMenu`).
        let shape = p.menus.kept.shape
        p.apply(wireBatch([["op": "props", "id": 11, "set": ["accessibilityLabel": "Begin again"]]]))
        _ = p.menus.items(of: pop)
        XCTAssertNotEqual(p.menus.kept.shape, shape)
        #else
        let items = p.menus.menu(of: pop).items.filter { !$0.isSectionHeader }
        #endif
        // Before macOS 14.4 an item has no subtitle, and its title holds both lines.
        if #available(macOS 14.4, *) {
            XCTAssertEqual(items.map(\.title), ["Choose board", "Fireball", "Shooting star", "Reset", "Saved boards"])
            XCTAssertEqual(items.map(\.subtitle), [nil, "Deals fire damage", nil, nil, nil])
        }
        XCTAssertEqual(items.map { $0.state == .on }, [true, false, false, false, false])
    }

    /// A row's `display: none` box does not keep its popover from being
    /// menu-shaped, and an image that is `display: none` or under a box that
    /// is is no item's image. A symbol-only row, custom or native, is titled
    /// by the text its `aria-labelledby` names before its `aria-label`, and a
    /// row whose one text is `aria-hidden` by its label, not its face's title.
    func testAnItemLeavesOutWhatItsRowHidesAndPrefersTheTextThatLabelsIt() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        let pair = try XCTUnwrap(p.views[3])
        let comet = try XCTUnwrap(p.views[6])
        var symbol = ButtonFace(); symbol.symbol = "sf/star"; symbol.label = "Fallback"
        var stacked = ButtonFace(); stacked.title = "Fireball"; stacked.subtitle = "Details"; stacked.fits = false
        var glyph = ButtonFace(); glyph.title = "Saved"; glyph.label = "Kept"
        p.buttonFace = { [3: symbol, 5: stacked, 9: glyph, 40: symbol][$0] ?? ButtonFace() }
        p.apply(wireBatch([
            ["op": "create", "id": 40, "kind": "control", "handlers": ["press"], "style": ["appearance": "auto"],
             "props": ["type": "button", "accessibilityLabelledBy": "mine", "accessibilityLabel": "Fallback"]],
            ["op": "children", "id": 10, "ids": [11, 40]],
            ["op": "props", "id": 109, "set": ["accessibilityElementsHidden": "true"]],
            ["op": "props", "id": 9, "set": ["accessibilityLabel": "Kept"]],
            ["op": "create", "id": 30, "kind": "image", "props": ["imageSource": "symbol:sf/star", "symbolName": "star"]],
            ["op": "props", "id": 3, "set": ["accessibilityLabelledBy": "mine", "accessibilityLabel": "Fallback"]],
            ["op": "children", "id": 3, "ids": [30]],
            ["op": "create", "id": 31, "kind": "text", "props": ["text": "Details"]],
            ["op": "create", "id": 32, "kind": "view", "style": ["display": "none"]],
            ["op": "children", "id": 5, "ids": [105, 31, 32]],
            ["op": "create", "id": 33, "kind": "image", "props": ["imageSource": "symbol:sf/star", "symbolName": "star"], "style": ["display": "none"]],
            ["op": "children", "id": 6, "ids": [106, 33]],
        ]))
        XCTAssertTrue(pop.menuShaped)
        XCTAssertEqual(try [pair, XCTUnwrap(p.views[40]), XCTUnwrap(p.views[9])].map { p.menus.label(of: $0).title }, ["Mine", "Mine", "Kept"])
        XCTAssertNil(p.menus.image(of: comet))

        p.apply(wireBatch([
            ["op": "style", "id": 33, "style": ["display": "block"]],
            ["op": "children", "id": 6, "ids": [106]],
            ["op": "children", "id": 32, "ids": [33]],
        ]))
        let fireball = try XCTUnwrap(p.views[5])
        XCTAssertNil(p.menus.image(of: fireball))
        p.apply(wireBatch([["op": "style", "id": 32, "style": ["display": "block"]]]))
        XCTAssertNotNil(p.menus.image(of: fireball))
    }

    func testAnItemOmitsHiddenTextAndImagesAndReadsVisibleDescendants() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        let pair = try XCTUnwrap(p.views[3])
        #if os(iOS)
        func item() throws -> UIAction { try XCTUnwrap(p.menus.items(of: pop).first as? UIAction) }
        #else
        func item() throws -> NSMenuItem { try XCTUnwrap(p.menus.menu(of: pop).items.first { !$0.isSectionHeader }) }
        #endif
        p.apply(wireBatch([
            ["op": "create", "id": 30, "kind": "text", "style": ["visibility": "hidden"], "props": ["text": "Debug"]],
            ["op": "create", "id": 31, "kind": "image", "style": ["visibility": "collapse"],
             "props": ["imageSource": "symbol:sf/star", "symbolName": "star"]],
            ["op": "children", "id": 3, "ids": [30, 31, 103]],
            ["op": "children", "id": 2, "ids": [3]],
        ]))
        XCTAssertTrue(pop.menuShaped)
        let hiddenImage = try item()
        XCTAssertEqual(hiddenImage.title, "Pair")
        XCTAssertNil(hiddenImage.image)
        if #available(macOS 14.4, *) { XCTAssertNil(hiddenImage.subtitle) }
        XCTAssertEqual(p.menus.title(of: try XCTUnwrap(p.views[30])), "")
        p.apply(wireBatch([["op": "style", "id": 31, "style": ["visibility": "visible"]]]))
        XCTAssertNotNil(try item().image)

        p.apply(wireBatch([
            ["op": "create", "id": 32, "kind": "view", "style": ["visibility": "hidden"]],
            ["op": "style", "id": 103, "style": ["visibility": "visible"]],
            ["op": "children", "id": 3, "ids": [31, 32]],
            ["op": "children", "id": 32, "ids": [30, 103]],
        ]))
        XCTAssertFalse(pop.menuShaped)
        XCTAssertEqual(p.menus.label(of: pair).title, "Pair")

        p.apply(wireBatch([
            ["op": "style", "id": 3, "style": ["visibility": "hidden"]],
            ["op": "style", "id": 103, "style": ["visibility": "hidden"]],
            ["op": "children", "id": 3, "ids": [103]],
        ]))
        XCTAssertEqual(p.menus.label(of: pair).title, "Pair")
    }

    #if os(iOS)
    /// UIKit's row reads the label its action was given in place of its
    /// title and subtitle, and the agent's finger finds each row by what
    /// UIKit reads (`GivenRow`).
    func testUIKitsRowReadsItsActionsLabel() throws {
        guard hostedWindowScene() != nil, Presenter.axRuntimeLoaded else {
            throw missing("accessibility", "UIKit names a menu's rows only in a scene, with its accessibility runtime")
        }
        guard #available(iOS 17.4, *) else { throw XCTSkip("`performPrimaryAction` is iOS 17.4's") }
        let p = presenter()
        defer { p.menus.reset() }
        p.menus.recordsGiven = true
        // Under no heading: Pair with a second line and a label, Fireball with a second line, Reset.
        p.apply(wireBatch([
            ["op": "create", "id": 30, "kind": "text", "props": ["text": "Any dice, any rule"]],
            ["op": "children", "id": 3, "ids": [103, 30]],
            ["op": "props", "id": 3, "set": ["accessibilityLabel": "Choose board"]],
            ["op": "create", "id": 31, "kind": "text", "props": ["text": "Deals fire damage"]],
            ["op": "children", "id": 5, "ids": [105, 31]],
            ["op": "props", "id": 2, "set": ["accessibilityLabel": ""]],
            ["op": "children", "id": 2, "ids": [3, 5, 11]],
        ]))
        let button = try XCTUnwrap(try XCTUnwrap(p.views[1]).subviews.compactMap { $0 as? MenuButton }.first)
        func shown() -> [String] { Agent.menuGroups(in: window).map { $0.rows.map(\.label) }.first { $0.contains("Reset") } ?? [] }
        button.performPrimaryAction()
        waitFor("UIKit shows the menu's rows") { !shown().isEmpty }
        XCTAssertEqual(shown(), ["Choose board", "Fireball, Deals fire damage", "Reset"])
        XCTAssertEqual(p.menus.given[2]?.map(\.label), shown())
        button.dismissMenu()
        waitFor("the menu closes") { !button.isMenuOpen && shown().isEmpty }
    }

    /// Each section an inline menu, its title the group's name, `|` between them.
    func testASectionIsATitledInlineMenu() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        let sections = p.menus.items(of: pop).map { element -> String in
            guard let menu = element as? UIMenu, menu.options.contains(.displayInline) else { return "?" }
            return "\(menu.title): " + menu.children.map(\.title).joined(separator: ", ")
        }
        XCTAssertEqual(sections, [": Pair", "Your presets: Fireball, Comet", "Mine: Saved", ": Reset"])
        // The pull-down keeps the popover's own label over the whole menu.
        let invoker = try XCTUnwrap(p.views[1])
        let button = try XCTUnwrap(invoker.subviews.compactMap { $0 as? MenuButton }.first)
        let outer = try XCTUnwrap(button.menu?.children.first as? UIMenu)
        XCTAssertEqual(outer.title, "Presets")
    }

    func testARowInASectionPressesItsRow() throws {
        let p = presenter()
        defer { p.menus.reset() }
        var pressed: [UInt32] = []
        p.onPress = { pressed.append($0) }
        let pop = try XCTUnwrap(p.views[2])
        let section = try XCTUnwrap(p.menus.items(of: pop)[1] as? UIMenu)
        let comet = try XCTUnwrap(section.children.last as? UIAction)
        XCTAssertEqual(comet.title, "Comet")
        comet.performWithSender(nil, target: nil)
        XCTAssertEqual(pressed, [6])
    }
    #else
    /// A separator around each section, its header the group's name.
    func testASectionHasAHeaderBetweenSeparators() throws {
        let p = presenter()
        defer { p.menus.reset() }
        let pop = try XCTUnwrap(p.views[2])
        let lines = p.menus.menu(of: pop).items.map { item -> String in
            if item.isSeparatorItem { return "—" }
            if item.isSectionHeader { return "# " + item.title }
            return item.title
        }
        XCTAssertEqual(lines, ["# Presets", "Pair", "—", "# Your presets", "Fireball", "Comet", "—", "# Mine", "Saved", "—", "Reset"])
        // A section that opens the menu heads it alone, as UIKit draws no header over another.
        p.apply(wireBatch([["op": "children", "id": 2, "ids": [4, 3]]]))
        let first = p.menus.menu(of: pop).items.map { $0.isSeparatorItem ? "—" : ($0.isSectionHeader ? "# " : "") + $0.title }
        XCTAssertEqual(first, ["# Your presets", "Fireball", "Comet", "—", "Pair"])
    }
    #endif
}
