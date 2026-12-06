// @ref LLP 1094.002 D5 — UIKit's spring loading on grouped-list rows. The
// collection view's `isSpringLoaded` stays false, so that `didSelectItemAt`
// means only a tap and a tap still selects a row while a drag is over the
// window. Instead each displayed `GroupedCell` whose row declares
// `springload="true"` carries one `UISpringLoadedInteraction`, which comes off
// in `prepareForReuse()` and when the row's `springload` turns false. It cues
// the spring with the cell's own highlight, as the collection view's spring
// loading would.
#if os(iOS)
import ExactKit
import UIKit

private final class GroupedSpringLoadBehavior: NSObject, UISpringLoadedInteractionBehavior {
    weak var cell: GroupedCell?
    init(cell: GroupedCell) { self.cell = cell }

    func shouldAllow(_ interaction: UISpringLoadedInteraction, with context: UISpringLoadedInteractionContext) -> Bool {
        cell?.shouldAllowSpringLoad(context, interaction: interaction) == true
    }
}

/// The cue a list's own spring loading gives its row in each of its appearances: nothing while the drag may spring it,
/// then the cell's highlight blinking while UIKit activates it, measured on iOS 27.1. UIKit's default effect would
/// darken the cell's whole rectangle, around a sidebar row whose highlight only fades its content. A carried custom row
/// keeps the default effect, which darkens its views too: they could cover the cell's highlight.
final class GroupedSpringLoadEffect: NSObject, UISpringLoadedInteractionEffect {
    weak var cell: GroupedCell?
    init(cell: GroupedCell) { self.cell = cell }

    func interaction(_ interaction: UISpringLoadedInteraction, didChangeWith context: UISpringLoadedInteractionContext) {
        guard let cell, interaction === cell.springLoadInteraction else { return }
        cell.blinkSpringHighlight(context.state == .activating)
    }
}

extension GroupedCell {
    /// Retires the interaction before UIKit removes it, so that a callback during the removal finds it retired
    func detachSpringLoad() {
        let retired = springLoadInteraction
        springLoadInteraction = nil
        springLoadOwner = nil
        springLoadList = nil
        blinkSpringHighlight(false)
        if let retired { removeInteraction(retired) }
    }

    /// Starts or stops the spring cue: up to two blinks of the highlight, toggled every 0.1 s from 0.1 s into UIKit's
    /// activation, as a list's own spring loading blinks its cell's. The spent timer stays until the
    /// activation ends, so that a repeated `.activating` does not blink again.
    func blinkSpringHighlight(_ on: Bool) {
        guard on != (springBlink != nil) else { return }
        springBlink?.invalidate()
        springBlink = nil
        springHighlighted = false
        guard on else { return }
        springBlinkEdges = 0
        let blink = Timer(timeInterval: 0.1, repeats: true) { [weak self] timer in
            guard let self else { return timer.invalidate() }
            springBlinkEdges += 1
            springHighlighted = springBlinkEdges % 2 == 1
            if springBlinkEdges == 4 { timer.invalidate() }
        }
        RunLoop.main.add(blink, forMode: .common)
        springBlink = blink
    }

    func syncSpringLoad(rowId: UInt32, node: NodeView?, in list: GroupedListView) {
        guard let node, node.props["springload"] == "true" else {
            detachSpringLoad()
            return
        }
        let nextOwner = (rowId, node.incarnation)
        let cues = list.rows[rowId]?.custom != true
        if let current = springLoadOwner, current.id != nextOwner.0 || current.incarnation != nextOwner.1
            || (springLoadInteraction?.interactionEffect is GroupedSpringLoadEffect) != cues {
            // Recreate the interaction for another row, another incarnation of it or the other effect (LLP 1094.002 D5)
            detachSpringLoad()
        }
        springLoadOwner = nextOwner
        springLoadList = list
        if springLoadInteraction == nil {
            let behavior = GroupedSpringLoadBehavior(cell: self)
            let interaction = UISpringLoadedInteraction(interactionBehavior: behavior, interactionEffect: cues ? GroupedSpringLoadEffect(cell: self) : nil) { [weak self] interaction, context in
                self?.activateSpringLoad(context, interaction: interaction)
            }
            springLoadInteraction = interaction
            addInteraction(interaction)
        }
    }

    private func eligibleSpringLoadTarget(at windowPoint: CGPoint?) -> (list: GroupedListView, id: UInt32, node: NodeView)? {
        guard let list = springLoadList,
              let bound = springLoadOwner,
              let node = list.host.presenter.views[bound.id],
              node.incarnation == bound.incarnation,
              list.pressable(bound.id),
              list.rows[bound.id]?.pressable == true,
              node.props["springload"] == "true",
              !node.disabled, !node.formDisabled, !node.inert else { return nil }
        if let windowPoint {
            if let dragIn = list.host.presenter.dragIn {
                guard dragIn.canSpringLoad(node, at: windowPoint) else { return nil }
            } else if node.handlers.contains("drop") {
                return nil
            }
        } else if node.handlers.contains("drop"), list.host.presenter.dragIn?.acceptsActiveDrag(on: node) != true {
            return nil
        }
        return (list, bound.id, node)
    }

    func shouldAllowSpringLoad(_ context: UISpringLoadedInteractionContext, interaction: UISpringLoadedInteraction? = nil) -> Bool {
        if let interaction, interaction !== springLoadInteraction { return false }
        let point = window.map { context.location(in: $0) }
        guard let (list, id, node) = eligibleSpringLoadTarget(at: point) else { return false }
        // Yield to an enabled node nested in a carried custom row that declares `springload` or
        // `drop` at the drag's point (LLP 1094.002 D5)
        if list.rows[id]?.custom == true, let window, let point, let hit = window.hitTest(point, with: nil) {
            for candidate in list.host.presenter.authoredNodes(from: hit) where candidate.presenter === list.host.presenter {
                if candidate === node { break }
                if !candidate.disabled, !candidate.formDisabled, !candidate.inert,
                   candidate.props["springload"] == "true" || candidate.handlers.contains("drop") {
                    return false
                }
            }
        }
        return true
    }

    func activateSpringLoad(_ context: UISpringLoadedInteractionContext? = nil, interaction: UISpringLoadedInteraction? = nil) {
        if let interaction, interaction !== springLoadInteraction { return }
        let point = context.flatMap { ctx in window.map { ctx.location(in: $0) } }
        if let context {
            guard shouldAllowSpringLoad(context, interaction: interaction) else { return }
        }
        guard let (list, id, node) = eligibleSpringLoadTarget(at: point),
              let path = list.source.indexPath(for: id) else { return }
        if list.collection.indexPathsForSelectedItems?.contains(path) != true {
            list.collection.selectItem(at: path, animated: false, scrollPosition: [])
        }
        let retains = list.host.presenter.retainsFocus(node, through: { list.host.logicalParent(of: $0) ?? list.host.presenter.eventParent(of: $0) })
        if !retains { list.host.presenter.endEditing(pressed: list.collection) }
        let screen = list.screen
        if let row = list.rows[id], let target = list.radio(row) {
            list.host.presenter.checkRadio(target)
        }
        ExactSession.personAct(at: self) {
            list.pressSelected(id, on: screen) { list.host.presenter.press(id) }
        }
    }
}

extension GroupedListView {
    func syncSpringLoad(_ cell: GroupedCell, _ id: UInt32) {
        cell.syncSpringLoad(rowId: id, node: host.presenter.views[id], in: self)
    }
}

extension GroupedListHost {
    /// The authored row of the standard (not carried) `GroupedCell` holding
    /// `view`, so that `WindowDrops`'s proposal, hover, release and spring
    /// loading find the same target there (LLP 1094.002 D5).
    func rowNode(at view: UIView) -> NodeView? {
        if view is NodeView { return nil }
        for list in lists.values where view.isDescendant(of: list.collection) {
            for case let cell as GroupedCell in list.collection.visibleCells where view.isDescendant(of: cell) {
                guard let rowId = cell.row, list.rows[rowId]?.custom != true,
                      let node = presenter.views[rowId] else { return nil }
                return node
            }
            return nil
        }
        return nil
    }
}
#endif
