// @ref LLP 1094.001 D4 — a drag into the app on UIKit is a linked capability,
// `drag_in`: the `ExactDragIn` module, which an app's composition links when
// its plan hears `drop`, `dragenter`, `dragover` or `dragleave`, and installs here.
// Without it no node takes a drag from another app, and such a plan is
// refused at boot (`Unlinked("drag_in")`). The Mac takes drops in its core
// (FileDragMac.swift).
#if os(iOS)
import UIKit

/// What the core asks of the capability.
package protocol DragInCapability: AnyObject {
    /// A presenter's drop target.
    func target(_ presenter: Presenter) -> DragInTarget
}

/// A presenter's drop target.
package protocol DragInTarget: AnyObject {
    /// After a batch: the window's drop interaction follows whether a node
    /// hears a drag's events or declares `springload`, and each field's own
    /// text drop whether its node declares `drop` (D2).
    func sync()
    func reset()
    /// A scroller moved: a drag held still over the window is found again at
    /// the next display frame (LLP 1094.000 D18).
    func scrolled()
    /// UIKit's `willAdd` added items to an active local drag: their entries
    /// join the cached offer, if any, so that nothing reads
    /// `UIDropSession.items` outside a UIKit callback (LLP 1094.002 D1, D2).
    func localItemsAdded(_ providers: [NSItemProvider], for own: OwnDrag)
    /// Whether the active drag's live verdict on `node` is copy, or `node`
    /// declares no `drop`: `ExactGroupedLists` and `ExactNavigation` ask it
    /// before a node spring-loads (LLP 1094.002 D5, D7).
    func acceptsActiveDrag(on node: NodeView) -> Bool
    /// Whether `node` may spring-load at `windowPoint`: no nearer enabled node
    /// there declares `drop` or `springload`, no native field there keeps the
    /// drag, and a node that also declares `drop` is the drop owner there with
    /// a copy verdict (LLP 1094.002 D5).
    func canSpringLoad(_ node: NodeView, at windowPoint: CGPoint) -> Bool
    /// Whether this target owns `interaction`, or `recognizer` on `view`:
    /// `SpringLoadIOS`'s `UISpringLoadedInteraction` or what UIKit added with
    /// it. A view carrying only these stays recyclable, and `parked(_:)`
    /// takes them off.
    func owns(_ interaction: UIInteraction, on view: UIView) -> Bool
    func owns(_ recognizer: UIGestureRecognizer, on view: UIView) -> Bool
    /// `view` parks in the node pool: its spring-loading interaction comes
    /// off, and any `.ancestor` text-drop proposal on its field is invalidated.
    func parked(_ view: NodeView)
    /// A parked `view` leaves the pool for good.
    func dropped(_ view: NodeView)
    /// The node owning `field` was forgotten, renewed or replaced: any
    /// `.ancestor` proposal on `field` becomes `.invalidatedDelegate` rather
    /// than going away (LLP 1094.002 D2).
    func fieldInvalidated(_ field: UIView)
    /// The drop point VoiceOver offers on `view` (D4, LLP 1094.002 D3): its
    /// own node's, or its nearest authored ancestor's that declares `drop`;
    /// an empty list when that target refuses; `nil`, leaving UIKit's own,
    /// where no node takes the drop or a field keeps its native text drop.
    func dropPoints(of view: NodeView) -> [UIAccessibilityLocationDescriptor]?
    /// The agent's `tap <target> drop|dragenter|dragleave` over `view` (D6).
    func agentDrag(_ req: [String: Any], over view: NodeView) -> [String: Any]
}

/// UIKit offers an element only the drop interactions on it or in its
/// subtree, and the one drop interaction is the window's: each element asks
/// the tracker for its node's drop point ahead of UIKit's own, so that a
/// refused target's empty list hides UIKit's (LLP 1094.002 D3). A control's
/// view, a paragraph's words and a reader's atom ask beside their drag
/// sources (DragOutLink.swift).
extension NodeView {
    package override var accessibilityDropPointDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { presenter?.dragIn?.dropPoints(of: self) ?? super.accessibilityDropPointDescriptors }
        set { super.accessibilityDropPointDescriptors = newValue }
    }
}

extension NativeButtonIOS {
    package override var accessibilityDropPointDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { owner.flatMap { $0.presenter?.dragIn?.dropPoints(of: $0) } ?? super.accessibilityDropPointDescriptors }
        set { super.accessibilityDropPointDescriptors = newValue }
    }
}

/// The button laid over a custom invoker is the element VoiceOver visits there.
extension InvokerButton {
    override var accessibilityDropPointDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { invoker.flatMap { $0.presenter?.dragIn?.dropPoints(of: $0) } ?? super.accessibilityDropPointDescriptors }
        set { super.accessibilityDropPointDescriptors = newValue }
    }
}

/// The drag-in module, installed by the composition.
package enum DragInLink {
    package static var installed: DragInCapability?
}
#endif
