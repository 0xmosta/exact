#if os(iOS)
import UIKit

extension ContextMenuHost {
    /// The preview's root view: notifies the presenter once UIKit moves it into
    /// the preview window so deferred text rasters publish before the preview shows.
    final class PreviewView: UIView {
        weak var presenter: Presenter?
        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard window != nil else { return }
            presenter?.paintVisibleText()
            presenter?.requestTextPublication()
        }
    }

    /// The preview's controller: its view holds the lifted row.
    final class PreviewController: UIViewController {
        weak var presenter: Presenter? {
            didSet { (viewIfLoaded as? PreviewView)?.presenter = presenter }
        }
        convenience init(presenter: Presenter?) {
            self.init(nibName: nil, bundle: nil)
            self.presenter = presenter
        }
        override func loadView() {
            let root = PreviewView()
            root.presenter = presenter
            view = root
        }
        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            publishText()
        }
        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            publishText()
        }
        func publishText() {
            guard viewIfLoaded?.window != nil else { return }
            presenter?.paintVisibleText()
            presenter?.requestTextPublication()
        }
    }

    /// The live preview controller's view while UIKit is showing a lifted `contextPreview` row.
    var previewSurface: UIView? {
        guard open?.preview != nil, let view = open?.controller?.viewIfLoaded, view.window != nil else { return nil }
        return view
    }

    /// Marks every live `NodeView` UIKit retains for this preview callback (the returned
    /// preview's view, target container, and any `LiftStage` parent, or `interaction.view`
    /// and its parent node when nil falls back to UIKit's default preview) ineligible for
    /// reuse from this moment, whatever `hidePopover` clears later.
    @discardableResult
    func notePreview(_ preview: UITargetedPreview?, interaction: UIContextMenuInteraction) -> UITargetedPreview? {
        if let preview {
            recordPreviewed(preview.view)
            recordPreviewed(preview.target.container)
            if let stage = preview.target.container as? LiftStage { recordPreviewed(stage.parent) }
        } else if let view = interaction.view, view.window != nil {
            recordPreviewedWithParent(view)
        }
        return preview
    }

    /// Marks the interaction view, source, touched view, and their immediate parent nodes
    /// ineligible for reuse when an active `UIContextMenuConfiguration` is abandoned before
    /// UIKit finishes `willEndFor`, so a late highlight or dismissal callback cannot fall
    /// back to a reused view or target container.
    func protectAbandoned(_ owner: Open) {
        guard owner.interaction != nil else { return }
        recordPreviewedWithParent(owner.interaction?.view)
        recordPreviewedWithParent(owner.source)
        recordPreviewedWithParent(owner.touched)
    }

    private func recordPreviewed(_ view: UIView?) {
        if let view, let node = NodeView.innermost(view), node.incarnation != 0 { previewedViews.add(node) }
    }

    private func recordPreviewedWithParent(_ view: UIView?) {
        guard let view, let node = NodeView.innermost(view), node.incarnation != 0 else { return }
        previewedViews.add(node)
        recordPreviewed(node.superview)
    }

    func isPreviewed(_ node: NodeView) -> Bool {
        previewedViews.anyObject != nil && previewedViews.contains(node)
    }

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

extension MenuHost {
    /// Whether UIKit shows a context menu from `node`'s view now (LLP 1094.000 D4).
    package func showsContextMenu(of node: NodeView) -> Bool { context.shows(node) }
}
#endif
