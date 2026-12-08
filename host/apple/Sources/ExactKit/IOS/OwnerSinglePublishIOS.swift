#if os(iOS) || os(tvOS)
import ExactCore
import UIKit

extension OwnerBlocks {
    private var canTakeSingleOwner: Bool {
        // Child route/search layouts do not change session-level bounds, safe areas, or policy
        // (`ExactView.fitSession` refreshes `toldSession` whenever those change); fall back to
        // full `publish()` whenever initial `toldSession`, dirty `ownerWrites`, or native targets
        // need full publication or registration. The unchanged fast paths share `tell()`'s
        // post-take tail via `syncAfterTake()`.
        guard viewChanges == 0, !resetting, !presenter.resetting, !presenter.applying,
              !Owner.shared.isServingMain, let session = presenter.session,
              session.state != .destroyed, session.isIdle, !session.fillInFlight,
              awaiting.isEmpty, !revealOwed, !ownerWritesDirty, !hasBeforeTake else { return false }
        if !pending.isEmpty || (samplesOwners && toldSession == nil) { return false }
        #if os(iOS)
        if session.nativeTargets.count > 0 { return false }
        #endif
        return true
    }

    /// Re-sample a single primary route using the same sampler as `take(shown:)`.
    /// When the route's block, placement, side bars, owner update, and visibility claims
    /// match what was last told, return without sampling other owners or calling the runtime.
    package func publish(route: any RouteSurface) {
        guard canTakeSingleOwner,
              route.transitionCoordinator == nil,
              presenter.views[route.node.id] === route.node,
              let view = route.bootSurface ?? route.viewIfLoaded,
              view.window != nil,
              !NativeGeometry.animates(view.layer),
              let prevBlock = told[route.node.id],
              presenter.navigation.primaryStacks.contains(where: { $0.stackRoutes.contains { $0 === route } }) else {
            publish()
            return
        }
        let id = route.node.id
        let block = self.block(in: view)
        guard !block.isEmpty else { publish(); return }
        if ExactEnv.authoredChrome { route.fitContentViewport(in: block) }
        let entry: (block: HostBlock, placement: BlockPlacement?) = (.size(block.size), placement(of: route, block: block, in: view))
        guard prevBlock.block == entry.block, prevBlock.placement == entry.placement else {
            publish()
            return
        }
        #if os(iOS)
        guard toldSideBars[id] == sideBars(for: route, in: view) else { publish(); return }
        #endif
        if samplesOwners, !presenter.navigation.holdsOwnerSample(for: route) {
            guard let prevUpdate = toldUpdates[id] else { publish(); return }
            var unchanged = false
            SafeAreaSteps.stepping {
                unchanged = (sampleOwner(controller: route, view: view) == prevUpdate)
            }
            guard unchanged else { publish(); return }
        }
        guard toldShown == visibilityClaims(), stacksInPlace().changes.isEmpty else {
            publish()
            return
        }
        syncAfterTake()
    }

    /// Re-sample paired search results using the same sampler as `take(shown:)`.
    /// Returns early without sampling other owners when block, placement, update, and visibility
    /// claims all match what was last told.
    package func publishSearchResults() {
        guard canTakeSingleOwner,
              let session = presenter.session,
              let measured = presenter.navigation.measureSearchResults(),
              let owner = presenter.navigation.container, !measured.block.isEmpty,
              let prevBlock = told[measured.root.id],
              !NativeGeometry.animates(measured.view.layer) else {
            publish()
            return
        }
        let id = measured.root.id
        let entry = searchResultsEntry(for: measured, owner: owner)
        guard prevBlock.block == entry.block, prevBlock.placement == entry.placement else {
            publish()
            return
        }
        if samplesOwners {
            var unchanged = false
            SafeAreaSteps.stepping {
                if let sampled = sampleSearchResultsUpdate(session: session) {
                    guard sampled.id == id, let prevUpdate = toldUpdates[id] else { return }
                    unchanged = (sampled.update == prevUpdate)
                } else {
                    unchanged = (toldUpdates[id] == nil)
                }
            }
            guard unchanged else { publish(); return }
        }
        guard toldShown == visibilityClaims(), stacksInPlace().changes.isEmpty else {
            publish()
            return
        }
        syncAfterTake()
    }
}
#endif
