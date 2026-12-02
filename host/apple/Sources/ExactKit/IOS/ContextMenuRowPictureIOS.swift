#if os(iOS)
import UIKit

extension ContextMenuHost {
    /// `row` as the screen shows it now, in its own box, without its disclosure chevron (LLP 1084.000), which says where
    /// the row leads and is no part of what it shows; nil where it draws nothing yet
    static func picture(of row: NodeView, in presenter: Presenter?) -> UIImage? {
        guard row.bounds.width > 0, row.bounds.height > 0 else { return nil }
        let chevrons = presenter?.views.values.filter { $0.props["rowDisclosure"] != nil && $0.isDescendant(of: row) } ?? []
        var drawn = false
        let picture = UIGraphicsImageRenderer(bounds: row.bounds).image { context in
            drawn = row.drawHierarchy(in: row.bounds, afterScreenUpdates: false)
            for chevron in chevrons { context.cgContext.clear(chevron.convert(chevron.bounds, to: row)) }
        }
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
