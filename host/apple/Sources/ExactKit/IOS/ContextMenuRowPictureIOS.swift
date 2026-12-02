#if os(iOS)
import UIKit

extension ContextMenuHost {
    /// `row` as the screen shows it now, in its own box; nil where it draws nothing yet
    static func picture(of row: NodeView) -> UIImage? {
        guard row.bounds.width > 0, row.bounds.height > 0 else { return nil }
        var drawn = false
        let picture = UIGraphicsImageRenderer(bounds: row.bounds).image { _ in drawn = row.drawHierarchy(in: row.bounds, afterScreenUpdates: false) }
        return drawn ? picture : nil
    }

    /// A painted list's row's menu preview: its picture on the cell's ground, fitted to the platter UIKit gives it
    static func preview(showing picture: UIImage) -> UIViewController {
        let controller = PreviewController()
        let image = UIImageView(image: picture)
        image.frame = controller.view.bounds
        image.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        image.contentMode = .scaleAspectFit
        controller.view.backgroundColor = .systemBackground
        controller.view.addSubview(image)
        controller.preferredContentSize = picture.size
        return controller
    }
}
#endif
