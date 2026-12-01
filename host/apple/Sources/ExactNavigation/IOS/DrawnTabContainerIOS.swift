// Minimal tab container for drawn tablists (`appearance="none"`) with more than
// five tabs (expo/exact#2494), where `UITabBarController` would otherwise place
// tabs 5+ under `moreNavigationController` and add Back/Edit chrome.
#if os(iOS) || os(tvOS)
import UIKit

final class DrawnTabContainer: UIViewController {
    private(set) var controllers: [UIViewController] = []
    private(set) var selectedIndex: Int = 0
    private var visible = false

    var selectedViewController: UIViewController? {
        controllers.indices.contains(selectedIndex) ? controllers[selectedIndex] : nil
    }

    override var shouldAutomaticallyForwardAppearanceMethods: Bool { false }

    #if os(iOS)
    override var childForStatusBarStyle: UIViewController? { selectedViewController }
    override var childForStatusBarHidden: UIViewController? { selectedViewController }
    override var childForHomeIndicatorAutoHidden: UIViewController? { selectedViewController }
    override var childForScreenEdgesDeferringSystemGestures: UIViewController? { selectedViewController }
    #endif

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        mountSelected()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let child = selectedViewController, child.isViewLoaded, child.view.superview === view {
            child.view.frame = view.bounds
        }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        visible = true
        mountSelected()
        selectedViewController?.beginAppearanceTransition(true, animated: animated)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        selectedViewController?.endAppearanceTransition()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        visible = false
        selectedViewController?.beginAppearanceTransition(false, animated: animated)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        selectedViewController?.endAppearanceTransition()
    }

    func setViewControllers(_ next: [UIViewController], selected: Int) {
        let clamped = next.isEmpty ? 0 : max(0, min(selected, next.count - 1))
        let previous = selectedViewController
        for old in controllers where !next.contains(where: { $0 === old }) {
            let wasShowing = visible && old === previous
            if wasShowing { old.beginAppearanceTransition(false, animated: false) }
            old.willMove(toParent: nil)
            old.viewIfLoaded?.removeFromSuperview()
            old.removeFromParent()
            if wasShowing { old.endAppearanceTransition() }
        }
        for child in next where child.parent !== self {
            addChild(child)
            child.didMove(toParent: self)
        }
        controllers = next
        selectedIndex = clamped
        let current = selectedViewController
        if let previous, previous !== current, next.contains(where: { $0 === previous }) {
            if visible { previous.beginAppearanceTransition(false, animated: false) }
            previous.viewIfLoaded?.removeFromSuperview()
            if visible { previous.endAppearanceTransition() }
        }
        if isViewLoaded {
            if visible && current !== previous { current?.beginAppearanceTransition(true, animated: false) }
            mountSelected()
            if visible && current !== previous { current?.endAppearanceTransition() }
        }
        refreshSystemChrome()
    }

    func select(_ index: Int) {
        guard controllers.indices.contains(index), index != selectedIndex else { return }
        let previous = selectedViewController
        selectedIndex = index
        let current = selectedViewController
        if let previous, previous !== current {
            if visible { previous.beginAppearanceTransition(false, animated: false) }
            previous.viewIfLoaded?.removeFromSuperview()
            if visible { previous.endAppearanceTransition() }
        }
        if isViewLoaded {
            if visible { current?.beginAppearanceTransition(true, animated: false) }
            mountSelected()
            if visible { current?.endAppearanceTransition() }
        }
        refreshSystemChrome()
    }

    private func mountSelected() {
        guard isViewLoaded, let child = selectedViewController else { return }
        if child.view.superview !== view {
            child.view.frame = view.bounds
            child.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(child.view)
        } else if child.view.frame != view.bounds {
            child.view.frame = view.bounds
        }
    }

    private func refreshSystemChrome() {
        #if os(iOS)
        setNeedsStatusBarAppearanceUpdate()
        setNeedsUpdateOfHomeIndicatorAutoHidden()
        setNeedsUpdateOfScreenEdgesDeferringSystemGestures()
        #endif
    }
}
#endif
