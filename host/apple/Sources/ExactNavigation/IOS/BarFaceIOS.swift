// Badges and tvOS dots are drawn as images so UIKit owns the bar item's focus.
#if os(iOS) || os(tvOS)
import UIKit
import ExactKit

#if os(tvOS)
struct BarDotFace: Equatable {
    /// A dot is a bar icon. Bound each bitmap dimension even for oversized authored boxes.
    private static let pixelLimit: CGFloat = 256

    let rect: CGRect
    let size: CGSize
    let color: [Double]
    let corners: [CGSize]
    let opacity: CGFloat
    let tintShare: Double?

    init?(_ button: NodeView) {
        guard button.kind == "button", let presenter = button.presenter else { return nil }
        func children(of id: UInt32) -> [UInt32] {
            presenter.flats.children(of: id) ?? presenter.views[id]?.childNodes.map(\.id) ?? []
        }
        var dot: (style: NodeStyle, host: NodeView, left: CGFloat, right: CGFloat, opacity: CGFloat)?
        func walk(_ id: UInt32, host: NodeView, left: CGFloat, right: CGFloat, opacity: CGFloat) -> Bool {
            let leaf = presenter.flats.leaves[id], node = presenter.views[id]
            guard let style = leaf?.style ?? node?.style, style["display"]?.string != "none" else { return true }
            let kids = children(of: id), shown = !cssVisibilityHides(style)
            let owner = node ?? host
            let alpha = opacity * (leaf.map { CGFloat($0.opacity) } ?? node?.alpha ?? 1)
            guard alpha > 0 else { return true } // nothing in it paints
            if kids.isEmpty {
                guard shown else { return true }
                guard dot == nil, leaf != nil || node?.kind == "view" else { return false }
                dot = (style, owner, left, right, alpha)
                return true
            }
            // The dot may be inside boxes that hold only it (a `row` around it). One that paints a fill is no
            // such box: an image of the dot alone would drop the fill. A hidden box paints none, and a
            // descendant of it that computes `visible` still paints (CSS 2.2 §11.2).
            guard !shown || leaf != nil || node?.kind == "view" else { return false }
            let fills = style["background_image"] != nil || style["background_color"].map { fill in
                (fill.channels(dark: owner.drawsDark, contrast: owner.drawsHighContrast, elevated: owner.drawsElevated, tint: fill.namesTint ? owner.carriedTint : nil)?[3] ?? 1) > 0
            } == true
            if shown && fills { return false }
            let innerLeft = left + max(0, CGFloat(style["padding_left"]?.number ?? 0))
            let innerRight = right + max(0, CGFloat(style["padding_right"]?.number ?? 0))
            return kids.allSatisfy { walk($0, host: owner, left: innerLeft, right: innerRight, opacity: alpha) }
        }
        let buttonLeft = max(0, button.number("padding_left")), buttonRight = max(0, button.number("padding_right"))
        guard children(of: button.id).allSatisfy({ walk($0, host: button, left: buttonLeft, right: buttonRight, opacity: 1) }),
              let (style, host, left, right, opacity) = dot,
              let width = style["width"]?.number, let height = style["height"]?.number, width > 0, height > 0,
              let fill = style["background_color"] else { return nil }
        let totalWidth = left + width + right
        guard totalWidth.isFinite, height.isFinite else { return nil }
        rect = CGRect(x: left, y: 0, width: width, height: height)
        size = CGSize(width: totalWidth, height: height)
        let tint = fill.namesTint ? host.carriedTint : nil
        guard let color = fill.channels(dark: host.drawsDark, contrast: host.drawsHighContrast, elevated: host.drawsElevated, tint: tint) else { return nil }
        self.color = color
        corners = BorderPaint.reduced(BorderPaint.radii(style, in: rect), in: rect)
        self.opacity = opacity
        tintShare = fill.tintAlpha
    }

    var source: String { "\(rect):\(size):\(color):\(corners):\(opacity):\(tintShare ?? -1)" }

    func image(dimmed: Bool) -> UIImage {
        let ink = TextEngine.color(color)
        let format = UIGraphicsImageRendererFormat.default()
        let side = Self.pixelLimit / format.scale
        let scale = min(1, side / max(size.width, size.height))
        let pixel = 1 / format.scale
        let output = CGSize(width: max(pixel, min(side, size.width * scale)),
                            height: max(pixel, min(side, size.height * scale)))
        return UIGraphicsImageRenderer(size: output, format: format).image { context in
            context.cgContext.scaleBy(x: scale, y: scale)
            context.cgContext.setAlpha(opacity)
            let fill = dimmed ? tintShare.map { ink.dimmedTint(share: $0) } ?? ink : ink
            fill.setFill()
            UIBezierPath(cgPath: BorderPaint.roundedRect(rect, corners, shape: nil)).fill()
        }.withRenderingMode(.alwaysOriginal)
    }
}
#endif

/// A bar button's badge (dot or string, #2489): maps to `UIBarButtonItem.Badge`
/// on iOS 26+ and composites onto the bar icon on earlier OS versions and tvOS.
struct BarItemBadge: Equatable {
    let text: String?
    let bgLight: [Double], bgDark: [Double]
    let bgFollowsTint: Bool
    let bgTintShare: Double?
    let fgLight: [Double]?, fgDark: [Double]?
    let fgFollowsTint: Bool

    init?(native badge: ButtonFace.ItemBadge, on button: NodeView) {
        guard let light = Self.channels(badge.background, on: button, dark: false),
              let dark = Self.channels(badge.background, on: button, dark: true),
              light[3] > 0 || dark[3] > 0 else { return nil }
        text = badge.text
        bgLight = light; bgDark = dark
        bgFollowsTint = badge.background.tintAlpha == 1
        bgTintShare = badge.background.tintAlpha
        if let fg = badge.foreground,
           let fl = Self.channels(fg, on: button, dark: false),
           let fd = Self.channels(fg, on: button, dark: true) {
            fgLight = fl; fgDark = fd
            fgFollowsTint = fg.tintAlpha == 1
        } else {
            fgLight = nil; fgDark = nil; fgFollowsTint = false
        }
    }

    init?(custom box: NodeView, on button: NodeView) {
        guard !box.isParagraph, box.kind != "image",
              !box.isHidden, box.style["display"]?.string != "none", box.alpha > 0,
              let bgValue = box.style["background_color"],
              let light = Self.channels(bgValue, on: box, dark: false),
              let dark = Self.channels(bgValue, on: box, dark: true),
              light[3] > 0 || dark[3] > 0,
              !(button.presenter?.flats.children(of: box.id) ?? []).contains(where: { button.presenter?.flats.leaves[$0] != nil }) else { return nil }
        let kids = box.childNodes
        let label: String?
        let fgValue: BatchValue?
        if kids.isEmpty {
            label = nil; fgValue = nil
        } else if kids.count == 1, let child = kids.first, child.isParagraph,
                  !child.isHidden, child.style["display"]?.string != "none", child.alpha > 0 {
            let trimmed = child.accessibleText.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return nil }
            label = trimmed
            if child.wrote("text_color") { fgValue = child.style["text_color"] }
            else if box.wrote("text_color") { fgValue = box.style["text_color"] }
            else { fgValue = nil }
        } else {
            return nil
        }
        text = label
        bgLight = light; bgDark = dark
        bgFollowsTint = bgValue.tintAlpha == 1
        bgTintShare = bgValue.tintAlpha
        if let fgValue,
           let fl = Self.channels(fgValue, on: box, dark: false),
           let fd = Self.channels(fgValue, on: box, dark: true) {
            fgLight = fl; fgDark = fd
            fgFollowsTint = fgValue.tintAlpha == 1
        } else {
            fgLight = nil; fgDark = nil; fgFollowsTint = false
        }
    }

    private static func channels(_ value: BatchValue, on node: NodeView, dark: Bool) -> [Double]? {
        value.channels(dark: dark, contrast: node.drawsHighContrast, elevated: node.drawsElevated,
                       tint: value.namesTint ? node.carriedTint : nil)
    }

    var source: String {
        let fmt: ([Double]?) -> String = { c in c?.map { String($0) }.joined(separator: ",") ?? "" }
        return "\(text ?? "<dot>")|\(fmt(bgLight))|\(fmt(bgDark))|\(bgFollowsTint)|\(fmt(fgLight))|\(fmt(fgDark))|\(fgFollowsTint)"
    }

    #if os(iOS)
    @MainActor
    @available(iOS 26.0, *)
    func nativeBadge(accent: UIColor?) -> UIBarButtonItem.Badge {
        var badge: UIBarButtonItem.Badge = text.map { .string($0) } ?? .indicator()
        badge.backgroundColor = bgFollowsTint
            ? (accent ?? SystemColor.tint(1))
            : UIColor { TextEngine.color($0.userInterfaceStyle == .dark ? bgDark : bgLight) }
        if fgFollowsTint {
            badge.foregroundColor = accent ?? SystemColor.tint(1)
        } else if let fl = fgLight, let fd = fgDark {
            badge.foregroundColor = UIColor { TextEngine.color($0.userInterfaceStyle == .dark ? fd : fl) }
        }
        return badge
    }
    #endif

    /// Fallback for iOS < 26 and tvOS: draw the dot or pill onto the upper-right of the icon image.
    func composite(onto base: UIImage, tint: UIColor, dimmed: Bool, dark: Bool) -> UIImage {
        let fillRaw = TextEngine.color(dark ? bgDark : bgLight)
        let fill = bgFollowsTint ? tint : (dimmed ? bgTintShare.map { fillRaw.dimmedTint(share: $0) } ?? fillRaw : fillRaw)
        let size = CGSize(width: max(base.size.width, 22), height: max(base.size.height, 22))
        let format = UIGraphicsImageRendererFormat.default()
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            let glyph = base.withTintColor(tint, renderingMode: .alwaysOriginal)
            let origin = CGPoint(x: (size.width - base.size.width) / 2, y: (size.height - base.size.height) / 2)
            glyph.draw(in: CGRect(origin: origin, size: base.size))
            if let text {
                let fg = fgFollowsTint ? tint : fgLight.flatMap { l in fgDark.map { TextEngine.color(dark ? $0 : l) } } ?? .white
                let attrs: [NSAttributedString.Key: Any] = [.font: UIFont.systemFont(ofSize: 10, weight: .semibold), .foregroundColor: fg]
                let measured = (text as NSString).size(withAttributes: attrs)
                let h: CGFloat = 14
                let w = max(h, ceil(measured.width) + 6)
                let rect = CGRect(x: size.width - w + 2, y: -2, width: w, height: h)
                fill.setFill()
                UIBezierPath(roundedRect: rect, cornerRadius: h / 2).fill()
                (text as NSString).draw(at: CGPoint(x: rect.midX - measured.width / 2, y: rect.midY - measured.height / 2), withAttributes: attrs)
            } else {
                let d: CGFloat = 8
                let rect = CGRect(x: size.width - d, y: 0, width: d, height: d)
                fill.setFill()
                UIBezierPath(ovalIn: rect).fill()
            }
        }.withRenderingMode(.alwaysOriginal)
    }
}

/// UIKit keeps a bar item's original bitmap unchanged when its tint dims. This view hears the
/// bar's effective tint changes so only faces containing tint ink are baked again.
final class BarFaceTintView: UIView {
    var changed: (() -> Void)?
    override func tintColorDidChange() { super.tintColorDidChange(); changed?() }
}

extension NavigationHost {
    func retintBarFaces(in nav: UINavigationController) {
        let dimmed = nav.navigationBar.tintAdjustmentMode == .dimmed
        for route in nav.viewControllers.compactMap({ $0 as? RouteController }) {
            for made in route.barItemsMade.values {
                if let image = made.item.badge?.redrawn(dimmed: dimmed) { made.bar.image = image }
                #if os(tvOS)
                if let dot = made.item.dot, dot.tintShare != nil { made.bar.image = dot.image(dimmed: dimmed) }
                #endif
                if !HeaderShape.Item.usesNativeBarBadge, let ib = made.item.itemBadge, ib.bgTintShare != nil {
                    made.bar.image = made.item.image(dimmed: dimmed)
                }
            }
        }
    }
    /// Whether two item lists are the same items, in order.
    static func same(_ a: [UIBarButtonItem]?, _ b: [UIBarButtonItem]?) -> Bool {
        (a ?? []).elementsEqual(b ?? []) { $0 === $1 }
    }

    /// The item a header's control is drawn as in a bar that shows, if it is one.
    /// The bar that shows `controller`'s top route's items: nested in a
    /// split's list column, the detail's top shows them in that column's
    /// bar (LLP 1127 §1, item 2).
    func shownBar(of controller: UINavigationController) -> UINavigationBar {
        split.flatMap { $0.nested && controller === $0.detail ? $0.list.navigationBar : nil } ?? controller.navigationBar
    }
    func shownBarItem(_ id: UInt32) -> UIBarButtonItem? {
        #if os(iOS)
        if let (item, _) = bottomItem(id) { return item }
        if let item = shownDialogBars.lazy.compactMap({ $0.barItemsMade[id]?.bar }).first { return item }
        #endif
        return controllers.values.lazy.filter { $0.viewIfLoaded?.window != nil }.compactMap { $0.barItemsMade[id]?.bar }.first
    }
}
#endif
