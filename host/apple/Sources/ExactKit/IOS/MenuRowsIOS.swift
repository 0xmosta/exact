// What a menu row shows in UIKit's menu (LLP 1021 D3): its title, subtitle
// and image, read from the row's nodes, which a closed menu never lays out.

#if os(iOS) || os(tvOS)
import UIKit

extension MenuHost {
    /// A row's item image: its symbol, custom or native (LLP 1069.011.000
    /// D5), else its `img` — a provider's own icon, or a template when
    /// `-exact-tint-color` is set (LLP 1011 §3) — once that has loaded.
    /// The menu reads what the hidden row already holds; opening it never
    /// fetches, and an image still loading is no image until the next open.
    func image(of row: NodeView) -> UIImage? {
        guard row.isButton else { return nil }
        if let symbol = row.face?.symbol { return FaceSymbol.image(symbol) }
        guard !row.isNativeButton, let img = Self.firstImage(in: row) else { return nil }
        if let symbol = img.image, img.imageSource?.hasPrefix("symbol:") == true { return symbol }
        return img.raster.map { Self.rowImage($0.image.image, template: Self.isTemplateRaster(img)) }
    }
    /// What `image(of:)` draws, as a key that changes when its image does (`KeptMenu.shape`).
    func imageKey(of row: NodeView) -> String {
        guard row.isButton else { return "" }
        if let symbol = row.face?.symbol { return symbol }
        guard !row.isNativeButton, let img = Self.firstImage(in: row) else { return "" }
        if img.imageSource?.hasPrefix("symbol:") == true { return "\(img.imageSource ?? "")|\(img.image != nil)" }
        return "\(img.imageSource ?? "")|\(img.raster != nil)|\(img.raster != nil && Self.isTemplateRaster(img))"
    }
    /// A menu row draws an image at its own size: fit it in the row's icon
    /// box, keeping its ratio. Template rasters leave their ink to UIKit.
    static func rowImage(_ bitmap: CGImage, template: Bool) -> UIImage {
        let side: CGFloat = 24, natural = CGSize(width: bitmap.width, height: bitmap.height)
        let scale = min(side / max(natural.width, 1), side / max(natural.height, 1))
        let size = CGSize(width: natural.width * scale, height: natural.height * scale)
        return UIGraphicsImageRenderer(size: size).image { _ in
            UIImage(cgImage: bitmap).draw(in: CGRect(origin: .zero, size: size))
        }.withRenderingMode(template ? .alwaysTemplate : .alwaysOriginal)
    }

    package func title(of v: NodeView) -> String {
        if v.kind == "text" {
            return v.isRenderedMenuContent ? v.paragraphSpec().runs.map(\.text).joined() : ""
        }
        // A native button's children are its face, not views.
        if v.isNativeButton { return faceTitle(v.face, of: v) ?? "" }
        return contentTitle(of: v)
    }
}
#endif
