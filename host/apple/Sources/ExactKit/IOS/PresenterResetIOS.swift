// Document teardown for UIKit `Presenter` restarts (`ExactSession.boot` / `destroy`).
// Clears every per-document view, per-node map, timer, and child host so a new runner
// numbering nodes from 1 never inherits state from the retired document.
#if os(iOS) || os(tvOS)
import UIKit

extension Presenter {
    /// A restart: every view and per-document table goes; only session/window-owned state survives.
    func reset() {
        whileResetting {
            if let v = viewport as? Viewport {
                v.authoredBars = [:]
                v.edgeBars.values.forEach { $0.value.map(ControlBars.detach) }
                v.edgeBars = [:]
                v.controlBars = [:]
                v.edgesOwed = false
                v.documentNode = nil
                v.scrollportBars = []
                v.childLists = [:]
            }
            listRowDependencies = nil
            resetFragments()
            MainActor.assumeIsolated { HeldState.retire(self) } // before its views leave the map (HeldState.swift)
            WakeLockLink.hold?(self, false) // the new host's first batch says it again
            rootTabs = [:] // the new host's first batch says them again
            releaseOrientationLock()
            focusEvents.reset(); TipLink.installed?.withdraw(owner: self)
            // Every hatched node ends first, its view and platform object there.
            elements.reset(); deferredPresses.reset()
            flightHost.reset(); canvasKey = nil
            session?.transformInputHold?.cancel()
            reorders.abandon()
            session?.rasters?.reset()
            collections.reset(); elementScrolls.cancelAll()
            autofocusProcessed.removeAll()
            segments.reset()
            accent.release()
            groupedLists?.reset()
            controls.reset()
            fieldSelections.reset()
            edited = nil
            menus.reset()
            #if os(iOS)
            dragOut?.reset()
            dragIn?.reset()
            textSelection.reset()
            carriedFocus = nil
            statusBarNoted.removeAll()
            #endif
            #if os(tvOS)
            focusKey = nil
            #endif
            swipeActions.reset(); rowCells.reset()
            pool.reset()
            leaves?.reset()
            flats.reset()
            keyboardToolbars.reset()
            pinnedRoom.release()
            #if os(iOS)
            if #available(iOS 27.1, *) { (arrangementHost as? ArrangementHost)?.reset() }
            #endif
            owners.reset {
                modals.reset()
                navigation.reset(); navigation.rebooting()
            }
            session?.canvases.reset()

            for id in Array(leaving.keys) { _ = endExit(id) }
            views.values.forEach { $0.forget() }
            root.subviews.forEach { $0.removeFromSuperview() }
            chrome = ChromeIndex(); documentRoot = nil; revealOwed = false
            AriaCarriers.forget(presenter: self)
            views.removeAll(); inlineOwners.removeAll(); listViews.removeAll()
            stickies.reset(); fixedOverlay.reset(); tableGrid.reset(); svg?.reset(); boxAnimations.reset(); boxFilters?.reset(); canvas2d.reset(); glassGroups.reset()
            popoverEvents.reset(); anchorChanges.reset()

            scrollers.removeAll(); pendingScrolls.removeAll(); snapOwed.removeAll(); materialNodes.removeAll(); contextNodes.removeAll(); contextAnchors.removeAll()
            routeBandsRead.removeAll(); sidesHeld = false
            geometryApplied.removeAll(); placedAnew.removeAll(); gridMoved.removeAll(); awaitingFrame.removeAll()
            announcedModal = nil; modalViews.removeAllObjects()
            fieldsWaiting.removeAll(); regionsUntold.removeAll(); regionMeasures = PositionArea.MeasureCache()
            hoveredInline = nil; hovered = nil; editing = nil; inputStarted = nil
            cancelPendingFocus(); focusAsked = nil; autofocusedThisTurn = nil; pressHandoff = nil
            defaultPrevented = false; propagationStopped = false; pressHeld = ""; pressPoint = nil
            scrollPump.reset(); textIndex.reset(); textClips = nil
            textViews.removeAll(); owedText.removeAll(); movingText.removeAll(); presentedText.removeAll(); changedText.removeAll()
            drags.reset(); nativeGeometry.reset()
            videoVisibility?.reset()
            fixedGradients.removeAllObjects()
            pageGeometryOwed = false; projectionSyncOwed = false
            for (_, _, dropped) in waiting { dropped() }
            waiting.removeAll()
            intrinsicSizes.removeAll()
        }
    }
}
#endif
