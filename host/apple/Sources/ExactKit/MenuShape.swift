// @ref LLP 1021 D3 — which popovers an Apple host may present as the
// platform's own menu.

extension NodeView {
    /// Whether this popover is menu-shaped (LLP 1021 D3): `button` rows
    /// (a native one, one whose face fits a menu item, or text with at most
    /// one image), `hr` separators and `role="group"` sections of button
    /// rows, nothing else, so it may present as the platform's menu
    /// (`NSMenu`, `UIMenu`). A popover inside it (a submenu authored in its
    /// parent) is no row of it: closed, it is `display: none` on the web.
    var menuShaped: Bool {
        let rows = menuRows
        func textOnly(_ node: NodeView) -> Bool {
            node.kind == "text" && node.renderedChildren.allSatisfy(textOnly)
        }
        func item(_ row: NodeView) -> Bool {
            guard row.isButton else { return false }
            if row.isNativeButton { return true }
            if let face = row.face, face.fits, !face.raster { return true }
            // Text, and at most one image: the item's title and its image.
            let content = row.renderedChildren
            let images = content.filter { $0.kind == "image" && $0.childNodes.isEmpty }
            return images.count <= 1 && content.allSatisfy { textOnly($0) || images.contains($0) }
        }
        return rows.contains { !$0.isMenuSection || !$0.menuRows.isEmpty } && rows.allSatisfy { row in
            if row.props["semanticTag"] == "hr" { return true }
            if row.isMenuSection { return row.menuRows.allSatisfy(item) }
            return item(row)
        }
    }

    /// A menu's rows: its children less a context menu's preview and a
    /// popover written inside it; a section's less what titles it (a child
    /// its `aria-labelledby` names, which the web draws as written).
    var menuRows: [NodeView] {
        let titles = isMenuSection ? Set(Self.idRefs(props["accessibilityLabelledBy"] ?? "")) : []
        return childNodes
            .filter { $0.props["contextPreview"] != "true" && $0.props["popover"] == nil && !titles.contains($0.props["id"] ?? "") }
    }

    /// Its rows with each section's in its place.
    var menuRowsThroughSections: [NodeView] { menuRows.flatMap { $0.isMenuSection ? $0.menuRows : [$0] } }

    /// Whether this row of a menu is a section of rows (`role="group"`, as
    /// WAI-ARIA's menu pattern groups items), titled by its accessible name
    /// (LLP 1021 D3, amended 2026-11-12).
    var isMenuSection: Bool { !isButton && props["accessibilityRole"] == "group" }

    /// A section's title: the text its `aria-labelledby` names, else its
    /// `aria-label`; nil where it has neither.
    var menuSectionTitle: String? { authoredLabel }

    /// The children an item's title and subtitle are read from: those the
    /// page renders and exposes. An `aria-hidden` one (a submenu row's `›`,
    /// which the platform menu draws itself) is no part of the row's
    /// accessible name (LLP 1021 §5.2).
    var itemContent: [NodeView] { renderedChildren.filter { !$0.leftOut } }

    /// Whether the page renders this node as a row's content, as the
    /// kernel's face reads a custom button's children
    /// (`NodeRef::shows_in_face`): it is not `display: none`, and it is not
    /// a text or an image `visibility` hides inside its nearest enclosing
    /// button, or anywhere when it has none. A hidden box counts, since a
    /// descendant of it may be `visible` again. Under a button that is
    /// itself hidden the row is read whole, a child hidden by its own value
    /// included, which the kernel's face leaves out.
    var isRenderedMenuContent: Bool {
        guard style["display"]?.string != "none" else { return false }
        guard cssVisibilityHidden, kind == "text" || kind == "image" else { return true }
        let button = sequence(first: self as NodeView, next: \.nodeSuperview)
            .dropFirst().first(where: \.isButton)
        return button?.cssVisibilityHidden == true
    }

    /// The children the page renders (`isRenderedMenuContent`).
    var renderedChildren: [NodeView] { childNodes.filter(\.isRenderedMenuContent) }
}

extension MenuHost {
    /// The title `row` takes from `face`, its own: the title the face shows,
    /// else a label, the text its `aria-labelledby` names before the face's
    /// (its `aria-label`), as its accessible name orders them (accname 1.2
    /// step 2B before 2D: https://www.w3.org/TR/accname-1.2/#computation-steps).
    func faceTitle(_ face: ButtonFace?, of row: NodeView) -> String? {
        face?.title ?? row.labelledBy ?? face?.label
    }

    /// The first image the page renders in or under `node`, in tree order.
    static func firstImage(in node: NodeView) -> NodeView? {
        for child in node.renderedChildren {
            if child.kind == "image" { return child }
            if let found = firstImage(in: child) { return found }
        }
        return nil
    }

    /// Whether a menu row's raster image carries `-exact-tint-color`
    /// (LLP 1011 §3), so the platform menu tints its alpha mask with the row's ink.
    static func isTemplateRaster(_ img: NodeView) -> Bool {
        img.style["tint_color"].map { $0 != .null } == true
    }

    /// A menu item shows a native button's face. In a custom row, two stacked
    /// texts supply its title and subtitle, even when the button is bare in
    /// place; a first text with no words leaves the row its one title.
    func label(of row: NodeView) -> (title: String, subtitle: String?) {
        if row.isNativeButton {
            let face = row.face
            return (faceTitle(face, of: row) ?? "", face?.subtitle)
        }
        let kids = row.itemContent
        let texts = kids.filter { $0.kind == "text" }, images = kids.filter { $0.kind == "image" }
        guard row.isButton, texts.count == 2, images.count <= 1, texts.count + images.count == kids.count,
              Self.stacks(row, texts) else { return (title(of: row), nil) }
        let first = title(of: texts[0]), second = title(of: texts[1])
        return first.isEmpty ? (title(of: row), nil) : (first, second.isEmpty ? nil : second)
    }

    /// The title of a custom button or a box: its content's, joined. A
    /// button whose content has none is titled by its authored label.
    func contentTitle(of v: NodeView) -> String {
        let content = v.itemContent
        // A custom button whose face fits is titled as a native one is: a
        // symbol-only row by its label (LLP 1069.011.000 D5). The face shows
        // an `aria-hidden` text, which an item's title leaves out (LLP 1021
        // §5.2), so a face with one does not stand.
        let hasAriaHiddenText = v.renderedChildren.contains { $0.kind == "text" && $0.props["accessibilityElementsHidden"] == "true" }
        if v.isButton, !hasAriaHiddenText, let face = v.face, face.fits, let title = faceTitle(face, of: v) { return title }
        let words = content.map(title(of:)).filter { !$0.isEmpty }.joined(separator: " ")
        return words.isEmpty && v.isButton ? v.authoredLabel ?? "" : words
    }

    /// Whether `row` lays `texts` one under the other, as its style says (a
    /// closed menu's rows are not laid out): block texts in a block box, or
    /// the texts of a flex column, whose face places its image at the `top`
    /// or `bottom` (the kernel's `press_face`). A text positioned out of the
    /// flow (a count at the row's corner) is in neither.
    private static func stacks(_ row: NodeView, _ texts: [NodeView]) -> Bool {
        guard texts.allSatisfy({ !["absolute", "fixed"].contains($0.layoutPosition) }) else { return false }
        switch row.style["display"]?.string ?? "block" {
        case "block": return texts.allSatisfy { ($0.style["display"]?.string ?? "block") == "block" }
        case "flex": return ["top", "bottom"].contains(row.face?.placement ?? "")
        default: return false
        }
    }
}
