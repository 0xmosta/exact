// @ref LLP 1094.000 D3, D4, D5 — a node as a drag source to other apps is a
// linked capability, `drag_out`: the `ExactDragOut` module, which an app's
// composition links when its plan has a `draggable`, and installs here.
// Without it no node lifts, and a plan with a `draggable` is refused at boot
// (`Unlinked("drag_out")`).
#if os(iOS)
import UIKit
#elseif os(macOS)
import AppKit
#else
import Foundation
#endif

/// What the core asks of the capability.
package protocol DragOutCapability: AnyObject {
    #if os(iOS)
    /// A presenter's drag sources.
    func sources(_ presenter: Presenter) -> DragOutSources
    #elseif os(macOS)
    /// A presenter's mouse drag out of the app, last in the mouse chain's
    /// rank on one node (D8).
    func mouseDrag(_ presenter: Presenter) -> MouseRecognizer
    /// Whether a press on `node` would arm a drag (D8), which a first click
    /// in a window that is not key may do alone (D5, "From an inactive window").
    func arms(_ node: NodeView, in presenter: Presenter) -> Bool
    #endif
}

#if os(iOS)
/// A presenter's drag sources: one drag interaction on each draggable node,
/// which the node pool parks and lends with the node's view, as it does a
/// context menu's (`ContextMenuHost`).
package protocol DragOutSources: AnyObject {
    /// After a batch.
    func sync()
    func reset()
    /// Whether `interaction`, or `recognizer` on `view`, is one of the
    /// sources', which the node pool parks with the view. A drag in flight
    /// needs neither: it outlives its interaction and its view.
    func owns(_ interaction: UIInteraction, on view: UIView) -> Bool
    func owns(_ recognizer: UIGestureRecognizer, on view: UIView) -> Bool
    /// `view` parks in the node pool, its interaction still on it.
    func parked(_ view: NodeView)
    /// A parked `view` leaves the pool for good.
    func dropped(_ view: NodeView)
    /// The drags an assistive technology offers on an element (D9): `view`
    /// itself when `isElement`, else the view that holds an element UIKit
    /// makes no view for (a paragraph's words, a link, a reader's atom). Nil
    /// where UIKit's own offer the same.
    func descriptors(of view: UIView, isElement: Bool) -> [UIAccessibilityLocationDescriptor]?
}

extension NodeView {
    /// Whether a touch `hitTest` brings to this paragraph goes to the
    /// selection surface its selectable container's paragraphs share
    /// (`hitTest`'s `.touches` branch), whose selection then has the contact.
    package var touchSelectsText: Bool { isParagraph && presenter?.textSelection.routesToSurface(self) == true }
}

/// UIKit offers an element only the drag interactions on it or in its
/// subtree (Document: `UIAccessibility.h:445-450`), and a node's is on the
/// node's view: an element inside the node, its text or a button in it, asks
/// the node's sources (D9).
extension NodeView {
    package override var accessibilityDragSourceDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { super.accessibilityDragSourceDescriptors ?? presenter?.dragOut?.descriptors(of: self, isElement: true) }
        set { super.accessibilityDragSourceDescriptors = newValue }
    }
}

extension NativeButtonIOS {
    package override var accessibilityDragSourceDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { super.accessibilityDragSourceDescriptors ?? owner?.presenter?.dragOut?.descriptors(of: self, isElement: true) }
        set { super.accessibilityDragSourceDescriptors = newValue }
    }
}

/// The button laid over a custom invoker is the element VoiceOver visits there.
extension InvokerButton {
    override var accessibilityDragSourceDescriptors: [UIAccessibilityLocationDescriptor]? {
        get { super.accessibilityDragSourceDescriptors ?? invoker?.presenter?.dragOut?.descriptors(of: self, isElement: true) }
        set { super.accessibilityDragSourceDescriptors = newValue }
    }
}
#endif

/// The drag-out module, installed by the composition.
package enum DragOutLink {
    package static var installed: DragOutCapability?
}

#if os(macOS)
/// AppKit's source of a drag a node of the app began: the drop side finds
/// the drag's `OwnDrag` through the `draggingSource` it reports.
package protocol OwnDragSource: AnyObject {
    var own: OwnDrag? { get }
}
#endif

/// The app-defined type Exact registers last on each file's drag item, after
/// the file and the node's link and text (LLP 1094.000 D4, D5), as Apple's
/// samples add their own types: an Exact drop of an item that carries it, in
/// this app or another, reads the item's every form (LLP 1094.001 D3, D4).
package enum NodeItem {
    package static let type = "dev.exact.node-item"
}

/// A drag a node of the app began, as the app's own drop side meets it
/// (LLP 1094.000 D16, LLP 1094.002 D2): the source's `dragstart` goes before
/// the drop side's first event of the drag, and its `dragend` after the drop
/// side's last, each of its drops delivered or failed and every leave it owes
/// sent. It holds a snapshot of each item the drag lifted, which outlives the
/// source's route when spring loading navigates away. UIKit carries it as the
/// drag session's `localContext`, AppKit as its source and in
/// `activeBySequence`.
package final class OwnDrag {
    /// One item the drag lifted, as its source node stood: which node, and its custom data (LLP 1094.002 D2)
    package struct LiftedItem: Equatable {
        package let presenterId: ObjectIdentifier
        package let nodeId: UInt32
        package let incarnation: UInt64
        package let customType: String?
        package let customData: String?

        package init(presenterId: ObjectIdentifier, nodeId: UInt32, incarnation: UInt64, customType: String? = nil, customData: String? = nil) {
            self.presenterId = presenterId
            self.nodeId = nodeId
            self.incarnation = incarnation
            self.customType = customType
            self.customData = customData
        }

        package static func == (lhs: LiftedItem, rhs: LiftedItem) -> Bool {
            lhs.presenterId == rhs.presenterId
                && lhs.nodeId == rhs.nodeId
                && lhs.incarnation == rhs.incarnation
                && lhs.customType == rhs.customType
                && ((lhs.customData == nil && rhs.customData == nil)
                    || (lhs.customData != nil && rhs.customData != nil
                        && DragAccept.utf8Equal(lhs.customData!, rhs.customData!)))
        }

        #if os(iOS) || os(macOS)
        /// `node`'s identity and its custom type and data where both are valid; nil for a node with no presenter
        package static func capture(_ node: NodeView) -> LiftedItem? {
            guard let presenter = node.presenter else { return nil }
            let rawType = node.props["dataTransferType"]
            let rawData = node.props["dataTransferData"]
            let custom: (String, String)? = rawType.flatMap { ty in
                guard DragAccept.isValidCustomType(ty), let data = rawData, DragAccept.isValidCustomData(data) else { return nil }
                return (ty, data)
            }
            return LiftedItem(
                presenterId: ObjectIdentifier(presenter),
                nodeId: node.id,
                incarnation: node.incarnation,
                customType: custom?.0,
                customData: custom?.1
            )
        }
        #endif
    }

    private var start: (() -> Void)?
    private var end: ((Bool) -> Void)?
    /// The drops of the drag still loading, which hold its `dragend`.
    private var loading = 0
    /// What each drop side that follows the drag sends when it ends, as a
    /// leave it would send after a delay.
    private var owed: [ObjectIdentifier: () -> Void] = [:]
    /// Whether the app's own drop of the drag was delivered: the outcome then,
    /// over what the platform reports, as the platform's comes before the
    /// drop's items arrive.
    private var delivered: Bool?
    /// The lifted items' snapshots in the drag's item order; on iOS, `willAdd`
    /// appends those of the items a tap adds
    package private(set) var items: [LiftedItem] = []
    /// The snapshots by item provider, so that each finds its own item when a
    /// drag on iOS also gathers items that are not Exact's (LLP 1094.002 D2)
    private var itemsByProvider: [ObjectIdentifier: LiftedItem] = [:]
    /// The added items one presenter has already claimed, and the `dragend`s owed to nodes other presenters added (iOS `willAdd`)
    private var claimedAddedItems: Set<ObjectIdentifier> = []
    private var contributorEnds: [(Bool) -> Void] = []

    /// `start` runs on the main queue, after the platform's callback that
    /// began the drag returns, unless the drop side runs it first.
    package init(items: [LiftedItem] = [], providers: [(AnyObject, LiftedItem)] = [], start: @escaping () -> Void) {
        self.items = items
        for (provider, item) in providers { itemsByProvider[ObjectIdentifier(provider)] = item }
        self.start = start
        DispatchQueue.main.async { [weak self] in self?.starting() }
    }

    /// Appends the snapshots of items added to the drag (iOS `willAdd`, LLP 1094.002 D2)
    package func add(_ added: [LiftedItem], providers: [(AnyObject, LiftedItem)] = []) {
        items.append(contentsOf: added)
        for (provider, item) in providers { itemsByProvider[ObjectIdentifier(provider)] = item }
    }

    /// The snapshot of `provider`'s item; the one at `index` only when no
    /// snapshot was registered by provider
    package func snapshot(for provider: AnyObject, at index: Int) -> LiftedItem? {
        if let mapped = itemsByProvider[ObjectIdentifier(provider)] { return mapped }
        guard itemsByProvider.isEmpty, items.indices.contains(index) else { return nil }
        return items[index]
    }

    /// Whether this call is the first to claim `item`: UIKit tells each
    /// presenter's `UIDragInteractionDelegate` of an item added to the drag,
    /// and only the first handles it.
    package func claimAddedItem(_ item: AnyObject) -> Bool {
        claimedAddedItems.insert(ObjectIdentifier(item)).inserted
    }

    /// Runs `body` with the drag's outcome after the drag's own `dragend`: the
    /// `dragend` of a node another presenter added to the drag
    package func onEnd(_ body: @escaping (Bool) -> Void) {
        contributorEnds.append(body)
    }

    /// Whether the drag lifted node `nodeId` of presenter `presenterId` at `incarnation`
    package func containsSource(presenterId: ObjectIdentifier, nodeId: UInt32, incarnation: UInt64) -> Bool {
        items.contains { $0.presenterId == presenterId && $0.nodeId == nodeId && $0.incarnation == incarnation }
    }

    #if os(macOS)
    /// The process's drags in flight by `NSDraggingInfo.draggingSequenceNumber` (LLP 1094.002 D2)
    nonisolated(unsafe) private static var activeBySequence: [Int: OwnDrag] = [:]

    package static func register(sequence: Int, drag: OwnDrag) {
        activeBySequence[sequence] = drag
    }

    package static func active(sequence: Int) -> OwnDrag? {
        activeBySequence[sequence]
    }

    package static func retire(sequence: Int) {
        activeBySequence.removeValue(forKey: sequence)
    }

    package static func clearActiveTableForTesting() {
        activeBySequence.removeAll()
    }
    #endif

    /// The source's `dragstart`, once: the drop side runs it before its own
    /// first event of the drag, after answering the platform's question.
    package func starting() {
        guard let start else { return }
        self.start = nil
        start()
    }

    /// `side`, which follows the drag, sends `finish` when it ends, or
    /// nothing once it calls `owes(nil, by:)`.
    package func owes(_ finish: (() -> Void)?, by side: AnyObject) { owed[ObjectIdentifier(side)] = finish }

    /// A drop of the drag loads its items until `landed`.
    package func loads() { loading += 1 }

    package func landed(delivered: Bool) {
        self.delivered = delivered
        loading -= 1
        if loading == 0, let end {
            self.end = nil
            let extras = contributorEnds
            contributorEnds = []
            end(delivered)
            extras.forEach { $0(delivered) }
        }
    }

    /// The app's own drop of the drag resolved at once.
    package func dropped(delivered: Bool) { self.delivered = delivered }

    /// The platform ended the drag, a destination taking it or not
    /// (`taken`): `end` hears the outcome once each drop side has sent what
    /// it owes and no drop of the drag still loads. Its `dragstart` goes
    /// first if it has not.
    package func ended(taken: Bool, _ end: @escaping (Bool) -> Void) {
        starting()
        let owed = self.owed.values
        self.owed = [:]
        owed.forEach { $0() }
        if loading == 0 {
            let outcome = delivered ?? taken
            let extras = contributorEnds
            contributorEnds = []
            end(outcome)
            extras.forEach { $0(outcome) }
        } else {
            self.end = end
        }
    }
}
