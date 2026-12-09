// Preparing a staged batch on UIKit (LLP 1072 T13, §3.5; `StagedApply.swift`).
#if os(iOS) || os(tvOS)
import ExactCore
import QuartzCore
import UIKit

extension Presenter {
    var revealsStage: Bool { revealing != nil }

    /// The plan for `batch` when it is large enough to stage. A prepared
    /// subtree joins a live plain box or non-collection scroller in the window.
    func stagePlan(_ batch: Batch) -> StagePlan? {
        StagePlan(batch, joins: { id in
            guard let v = views[id] else { return false }
            return (v.kind == "view" || v.kind == "scroll") && v.window != nil
                && v.offstageAlpha == nil && !v.held && !v.groupedOwner && !collections.owns(id)
        }, holds: holds)
    }

    /// Applies `plan`'s prepared ops, attaches large child lists top-down,
    /// writes form accessibility, and scans plain retiring descendants until
    /// `deadline`. Prepared views join `views` only during a slice so nothing
    /// between slices observes them.
    func prepare(_ plan: StagePlan, until deadline: CFTimeInterval) {
        let wasApplying = applying
        applying = true
        preparing = plan
        views.merge(plan.made) { live, _ in live }
        defer {
            regridMoved()
            for id in plan.made.keys { views.removeValue(forKey: id) }
            preparing = nil
            applying = wasApplying
        }
        let ops = plan.batch.ops
        let baseDirection = plan.publication.direction ?? documentDirection
        var done = 0
        while plan.cursor < ops.count {
            if done & 15 == 15, CACurrentMediaTime() >= deadline { return }
            let index = plan.cursor
            plan.cursor += 1
            guard plan.prepared[index] else { continue }
            done += 1
            let op = plan.preparingOp(index), id = op.id
            if op.op == .children { chrome.place(id, op.ids) }
            if op.op == .children, plan.large.contains(id) { plan.attachments.append(index); continue }
            if op.op == .children { touched(id, children: true) } else if op.op != .create && op.op != .fieldContent {
                let wordsOnly = op.op == .props && op.props.keys.allSatisfy { $0 == "text" } && op.clear.allSatisfy { $0 == "text" }
                touched(id, textChanged: op.op == .props || op.op == .style, boxChanged: op.op != .paragraph && !wordsOnly)
            }
            switch op.op {
            case .create:
                let v = newStagedView(op, stage: .preparing(plan.publication), direction: baseDirection)
                views[id] = v
                plan.made[id] = v
                plan.madeOrder.append(id)
                elements.created(v)
                if let parent = plan.tops[id], let above = views[parent] {
                    v.holdOffstage()
                    mountTop(v, in: above.container, parent: parent, plan: plan)
                    above.hasChildNodes = true
                    regrid(v)
                }
            case .paragraph: applyParagraph(id, op.runs)
            case .props:
                fragmentOffsetsWritten(op)
                views[id]?.applyProps(set: op.props, clear: op.clear)
            case .style:
                guard let v = views[id] else { continue }
                let color = v.style["text_color"]
                v.applyStyle(v.presented(op.style))
                v.refreshPressInheritance()
                if v.surface != nil { v.applySurface() }
                if v.style["text_color"] != color { session?.noteAppearance(v) }
                let dir = v.style["direction"]?.string ?? baseDirection
                v.semanticContentAttribute = dir == "rtl" ? .forceRightToLeft : .forceLeftToRight
            case .children:
                if let parent = views[id] { placePreparedChildren(parent, op.ids) }
            case .frame:
                guard let v = views[id] else { continue }
                applyFrame(v, CGRect(x: op.x, y: op.y, width: op.w, height: op.h))
            case .fieldContent:
                if let v = views[id] { applyContentGeometry(v, op) }
            case .flow: views[id]?.applyFlow(op.payload["shapes"] as? [[String: Any]] ?? [])
            case .content:
                guard let v = views[id] else { continue }
                v.content = CGSize(width: op.w, height: op.h)
                v.contentOrigin = CGPoint(x: op.x, y: op.y)
                v.fitContentHeight = op.fitHeight.map { CGFloat($0) }
                v.fitScroll()
            case .rank: if let rank = op.rank { views[id]?.setRank(rank) }
            default: break
            }
        }
        if !plan.attachmentsOrdered {
            plan.attachmentsOrdered = true
            plan.attachments.sort { plan.depth[ops[$0].id] ?? 0 < plan.depth[ops[$1].id] ?? 0 }
            // What joins the window draws: the next slice starts small and learns its cost.
            if !plan.attachments.isEmpty { plan.sliceSeconds = StagePlan.firstAttachSeconds; return }
        }
        while let index = plan.attachments.first {
            let op = plan.preparingOp(index)
            if let parent = views[op.id] {
                let container = parent.container
                if plan.attachedChildren == 0 { touched(op.id, children: true) }
                while plan.attachedChildren < op.ids.count {
                    if CACurrentMediaTime() >= deadline { return }
                    let child = views[op.ids[plan.attachedChildren]]
                    plan.attachedChildren += 1
                    guard let child, child.superview !== container else { continue }
                    container.addSubview(child)
                    parent.hasChildNodes = true
                    regrid(child)
                }
                orderPreparedChildren(op.ids.compactMap { views[$0] }, in: container, text: parent.textView)
            }
            plan.attachments.removeFirst()
            plan.attachedChildren = 0
        }
        while plan.accessibilityCursor < plan.madeOrder.count {
            if plan.accessibilityCursor & 15 == 15, CACurrentMediaTime() >= deadline { return }
            let id = plan.madeOrder[plan.accessibilityCursor]
            plan.accessibilityCursor += 1
            guard let node = plan.made[id] else { continue }
            if !prepareAccessibility(node) { plan.revealAccessibility.insert(id) }
        }
        prepareRetireScan(plan, until: deadline)
    }

    private func newStagedView(_ op: BatchOp, stage: NodeView.Stage, direction: String) -> NodeView {
        let v = NodeView(id: op.id, kind: op.kind, presenter: self)
        v.stage = stage
        made(v, fresh: true)
        v.handlers = op.handlers
        v.swipeOwner = op.props["swipeContent"] != nil
        v.applyStyle(v.presented(op.style))
        v.applyProps(set: op.props, clear: [])
        v.embedFrame(self)
        let dir = v.style["direction"]?.string ?? direction
        v.semanticContentAttribute = dir == "rtl" ? .forceRightToLeft : .forceLeftToRight
        return v
    }

    /// Places a newly created empty top in its reveal slot relative to surviving
    /// siblings so the reveal does not reorder a populated subtree.
    private func mountTop(_ view: NodeView, in container: UIView, parent: UInt32, plan: StagePlan) {
        if let ids = plan.parentChildren[parent], let idx = ids.firstIndex(of: view.id) {
            for sibling in ids[(idx + 1)...] where !plan.destroyed.contains(sibling) {
                if let after = views[sibling], after.superview === container {
                    container.insertSubview(view, belowSubview: after)
                    return
                }
            }
            for sibling in ids[..<idx].reversed() where !plan.destroyed.contains(sibling) {
                if let before = views[sibling], before.superview === container {
                    container.insertSubview(view, aboveSubview: before)
                    return
                }
            }
        }
        container.addSubview(view)
    }

    private func placePreparedChildren(_ parent: NodeView, _ ids: [UInt32]) {
        let container = parent.container
        let want = ids.compactMap { views[$0] }
        parent.hasChildNodes = !want.isEmpty
        if let text = parent.textView, text.superview === container, container.subviews.first !== text {
            container.sendSubviewToBack(text)
            if container === parent { parent.insertBoxSublayer(text.layer) }
        }
        orderPreparedChildren(want, in: container, text: parent.textView)
    }

    private func orderPreparedChildren(_ children: [NodeView], in container: UIView, text: UIView?) {
        var current = container.subviews
        let offset = current.firstIndex(where: { $0 === text }).map { $0 + 1 } ?? 0
        for (rank, child) in children.enumerated() {
            let i = rank + offset
            if i < current.count && current[i] === child { continue }
            let wasHere = child.superview === container
            let was = wasHere && i < current.count ? current[i...].firstIndex { $0 === child } : nil
            container.placeChildView(child, at: i, current: current)
            if let was {
                current.remove(at: was)
                current.insert(child, at: i)
            } else if wasHere {
                current = container.subviews
            } else {
                current.insert(child, at: i)
                regrid(child)
            }
        }
    }

    /// Classifies plain destroyed descendants under a plain retiring top during
    /// preparation so the reveal retires them in one bulk pass.
    private func prepareRetireScan(_ plan: StagePlan, until deadline: CFTimeInterval) {
        guard !plan.retireScanDone else { return }
        let ops = plan.batch.ops
        if plan.retiredOps.isEmpty && !ops.isEmpty { plan.retiredOps = [Bool](repeating: false, count: ops.count) }
        let vp = viewport as? Viewport
        func hasViewportEntry(_ id: UInt32) -> Bool {
            guard let vp else { return false }
            return vp.authoredBars[id] != nil || vp.scrollportBars.contains(id) || vp.childLists[id] != nil
        }
        func validTop(of node: NodeView) -> (id: UInt32, view: ObjectIdentifier)? {
            guard let first = node.nodeSuperview, plan.destroyed.contains(first.id) else { return nil }
            var chain: [UInt32] = []
            var cur = first
            while true {
                if let known = plan.retireTopValid[cur.id] {
                    for id in chain { plan.retireTopValid[id] = known }
                    return known
                }
                chain.append(cur.id)
                let up = cur.nodeSuperview
                // Exclude routes mounted in a presentation controller (`up == nil`), pooled rows, and tracked owners.
                let ok = !plan.created.contains(cur.id) && !plan.touchedDestroyed.contains(cur.id)
                    && StagePlan.plainKinds.contains(cur.kind)
                    && cur.superview != nil && up != nil
                    && leaving[cur.id] == nil && !pool.isParked(cur)
                    && !collections.owns(cur.id) && !(up.map { collections.owns($0.id) } ?? false)
                    && cur.props["hatch"] == nil && cur.props["navigationKey"] == nil
                    && !owners.hasEntry(cur.id) && !hasViewportEntry(cur.id)
                    && !modals.retainsRemovedView(cur) && !navigation.retainsRemovedView(cur)
                    && tableGrid.sizes[cur.id] == nil && tableGrid.places[cur.id] == nil
                guard ok else {
                    for id in chain { plan.retireTopValid[id] = .some(nil) }
                    return nil
                }
                if let up, plan.destroyed.contains(up.id) { cur = up; continue }
                let top = (id: cur.id, view: ObjectIdentifier(cur))
                for id in chain { plan.retireTopValid[id] = .some(top) }
                return top
            }
        }
        while plan.retireCursor < ops.count {
            if plan.retireCursor & 63 == 63, CACurrentMediaTime() >= deadline { return }
            let index = plan.retireCursor
            plan.retireCursor += 1
            let op = ops[index]
            guard op.op == .destroy else { continue }
            let id = op.id
            guard !plan.created.contains(id), !plan.touchedDestroyed.contains(id),
                  let v = views[id], let superview = v.superview, StagePlan.plainKinds.contains(v.kind) else { continue }
            guard v.scrollView == nil, !scrollers.contains(id), listViews[id] == nil, !v.groupedOwner, !v.swipeOwner,
                  leaving[id] == nil, !pool.isParked(v), !flats.isFlat(id), !flats.holdsLeaves(id),
                  v.props["hatch"] == nil, v.props["navigationKey"] == nil, v.props["popover"] == nil,
                  v.props["contextPopover"] == nil, !v.hasInlineContextPopover,
                  v.props["listStyle"] == nil, v.props["listRows"] == nil,
                  controls.controls[id] == nil, segments.control(of: id) == nil,
                  !materialNodes.contains(id), !contextNodes.contains(id), !webNodes.contains(id),
                  !owners.hasEntry(id), !hasViewportEntry(id),
                  !boxAnimations.tracks(id), !fixedOverlay.isLifted(v), !fixedOverlay.ownsHolder(for: v), !flightHost.isFlying(v),
                  tableGrid.sizes[id] == nil, tableGrid.places[id] == nil,
                  !modals.retainsRemovedView(v), !navigation.retainsRemovedView(v),
                  v.glassGroupView == nil, v.extras?.transformRecognizer == nil, v.extras?.heightRecognizer == nil,
                  !["sticky", "fixed"].contains(v.style["position"]?.string ?? "") else { continue }
            guard let top = validTop(of: v) else { continue }
            plan.retiredOps[index] = true
            plan.retiredPlain.append(StagePlan.RetiredCandidate(id: id, view: ObjectIdentifier(v), superview: ObjectIdentifier(superview)))
            plan.retiredPlainSet.insert(id)
            plan.retiredTops[top.id] = top.view
        }
        plan.retireScanDone = true
    }

    /// Retires the plain descendants that `prepareRetireScan` pulled out of
    /// `reveal.ops`, falling back to `destroyOne` if any top or descendant changed.
    func retirePlainDescendants(_ plan: StagePlan, contextReferencesChanged: inout Bool, deferredDetaches: inout DeferredDetaches) {
        guard !plan.retiredPlain.isEmpty else { return }
        let intact = plan.retiredTops.values.allSatisfy({ teardown.holds($0) }) && plan.retiredPlain.allSatisfy { c in
            guard let v = views[c.id], ObjectIdentifier(v) == c.view else { return false }
            return v.superview.map(ObjectIdentifier.init) == c.superview
        }
        guard intact else {
            for c in plan.retiredPlain { destroyOne(c.id, stage: plan, contextReferencesChanged: &contextReferencesChanged, deferredDetaches: &deferredDetaches) }
            if !deferredDetaches.isEmpty { deferredDetaches.flush() }
            return
        }
        let hasAutofocus = !autofocusProcessed.isEmpty
        let hasPendingScrolls = !pendingScrolls.isEmpty
        let hasHover = !hoveredNodes.isEmpty
        let hasListRows = listRowDependencies != nil
        for c in plan.retiredPlain {
            let id = c.id
            chrome.unplace(id)
            if hasListRows { listRowDependencies?.forget(id) }
            focusEvents.removed(id)
            #if os(iOS)
            if #available(iOS 27.1, *), arrangementHost != nil { arrangements.remove(id) }
            #endif
            guard let gone = views.removeValue(forKey: id) else {
                chrome.forget(id)
                continue
            }
            gone.holdGone()
            glassGroups.depart(gone)
            if hoveredSvgOwner == id { hoveredSvg = []; hoveredSvgOwner = nil }
            if hasHover {
                hoveredNodes.removeAll { $0 === gone }
                if hovered === gone { hovered = hoveredNodes.first }
                if hoverTrack.target === gone { hoverTrack.target = hoveredNodes.first }
            }
            if hasAutofocus { autofocusProcessed.remove(ObjectIdentifier(gone)) }
            if gone.isParagraph {
                textViews.removeValue(forKey: id)
                owedText.remove(id)
                movingText.remove(id)
                changedText.remove(id)
                presentedText.remove(id)
            }
            scrollPump.forget(id)
            if dragsLoaded { drags.retire(id) }
            if hasPendingScrolls { pendingScrolls.remove(id) }
            chrome.forget(id)
            gone.stage = .retired
            gone.needsTeardownForget = true
        }
        if hoverTrack.point != nil { scheduleHoverReconcile() }
    }

    func destroyOne(_ id: UInt32, stage: StagePlan?, contextReferencesChanged: inout Bool, deferredDetaches: inout DeferredDetaches) {
        #if os(iOS)
        if let src = views[id] ?? leaving[id]?.view, src.props["contextPopover"] != nil || src.hasInlineContextPopover { contextReferencesChanged = true }
        #endif
        owners.applied(BatchOp(op: .destroy, nodeID: id))
        chrome.unplace(id)
        if let v = viewport as? Viewport { v.authoredBars[id] = nil; v.scrollportBars.remove(id); v.childLists[id] = nil }
        listRowDependencies?.forget(id)
        views[id]?.holdGone()
        elements.destroyed(id)
        stickies.forget(id); fixedOverlay.forget(id, owner: views[id] ?? leaving[id]?.view, members: leaving[id]?.members ?? [])
        tableGrid.forget(id)
        flightHost.forget(id)
        if flats.isFlat(id) { flats.destroy(id); return }
        if endExit(id) { return }
        if let view = views[id] { glassGroups.depart(view) }
        // A collection's retired row parks for the next of its shape.
        if let view = views[id], pool.retire(view) { return }
        let retained = views[id].map { modals.retainsRemovedView($0) || navigation.retainsRemovedView($0) } == true
        let underRetired = !retained && (stage.map { stage in views[id].map { StagePlan.plainKinds.contains($0.kind) && $0.nodeSuperview.map { stage.destroyed.contains($0.id) } == true } == true } == true)
        // Out of the map before out of the window: the editing-ended
        // notification removal fires finds no view to send for.
        let gone = release(id) { view in
            if underRetired { view.stage = .retired } else { view.forget() }
        }
        guard let gone else { return }
        if underRetired { teardown.forgetAsRemoved(gone) }
        if !retained, !(stage.map { retire(gone, $0) } ?? false) { deferredDetaches.record(gone) }
    }

    /// The reveal: prepared views join the committed tree, text and scroller
    /// tables, and after-batch work held back during preparation.
    func publish(_ plan: StagePlan) {
        plan.publication.committed = true
        for id in plan.madeOrder {
            guard let v = plan.made[id] else { continue }
            if v.isParagraph { textViews[id] = v; noteOwedText(v) }
            if v.scrollView != nil {
                scrollers.insert(id)
                scrollFitOwed.insert(id)
                scrollBackendChanged(v)
                if v.kind == "scroll", v.window != nil { session?.rasters?.viewMovedToWindow(v) }
            }
            if v.window != nil { unshown(v) }
        }
        for work in plan.afterReveal { waiting.append((nil, work, {})) }
        plan.afterReveal = []
    }

    /// Removes now the views a reveal took down: under the agent's clock with
    /// the reveal, and before a read inspects live views.
    func finishTeardown() { teardown.finish() }

    /// Ends a stage before its reveal (`ExactSession.cancelStage`): what it
    /// made leaves the window, and the views a reveal took down go at once.
    func abandon(_ plan: StagePlan?) {
        teardown.finish()
        guard let plan else { return }
        for id in plan.madeOrder {
            guard let v = plan.made[id] else { continue }
            elements.destroyed(id)
            scrollers.remove(id)
            scrollFitOwed.remove(id)
            v.forget()
        }
        for top in plan.tops.keys { plan.made[top]?.removeFromSuperview() }
    }

    /// Whether the reveal defers removal of `view` to `Teardown`. A destroyed
    /// box under another goes with it; the outermost is held offstage and
    /// torn down incrementally bottom-up.
    func retire(_ view: NodeView, _ plan: StagePlan) -> Bool {
        view.stage = .retired
        if let up = view.nodeSuperview, plan.destroyed.contains(up.id) { return true }
        guard view.superview != nil else { return false }
        // A field being edited inside the retiring subtree ends editing at once.
        if let editing, editing.isDescendant(of: view) {
            _ = editing.textArea?.resignFirstResponder()
            _ = editing.field?.resignFirstResponder()
            _ = editing.resignFirstResponder()
        } else if view.isFirstResponder {
            _ = view.resignFirstResponder()
        }
        view.endEditing(true)
        view.holdOffstage()
        teardown.add(view)
        return true
    }
}

/// Views a reveal took out, removed a few each turn, innermost first so
/// that each removal is one view's.
final class Teardown {
    private struct Branch {
        let node: NodeView
        var children: [NodeView]
        init(_ node: NodeView) {
            self.node = node
            children = node.structuralChildren
        }
    }
    private var roots: [NodeView?] = []
    private var next = 0
    private var path: [Branch] = []
    private var tops = Set<ObjectIdentifier>()
    /// Released boxes whose caches go as each is removed.
    private var forgetting: [ObjectIdentifier: NodeView] = [:]
    private var scheduled = false
    private static let turnSeconds = 0.0015

    func add(_ top: NodeView) {
        roots.append(top)
        tops.insert(ObjectIdentifier(top))
        schedule()
    }

    /// Takes every waiting view down now: the presenter's tree is being replaced, or an agent reads the window.
    func finish() {
        while hasWork { advance() }
    }

    func forgetAsRemoved(_ node: NodeView) {
        forgetting[ObjectIdentifier(node)] = node
        schedule()
    }

    /// Whether `view` is a top that waits here to be removed.
    func holds(_ view: UIView) -> Bool { !tops.isEmpty && tops.contains(ObjectIdentifier(view)) }
    func holds(_ identity: ObjectIdentifier) -> Bool { !tops.isEmpty && tops.contains(identity) }

    private var hasWork: Bool { !path.isEmpty || next < roots.count || !forgetting.isEmpty }

    private func schedule() {
        guard !scheduled, hasWork else { return }
        scheduled = true
        DispatchQueue.main.async { [weak self] in self?.step() }
    }

    private func step() {
        scheduled = false
        let deadline = CACurrentMediaTime() + Self.turnSeconds
        while hasWork, CACurrentMediaTime() < deadline { advance() }
        schedule()
    }

    /// Discover one child or remove one leaf.
    private func advance() {
        if path.isEmpty {
            guard next < roots.count, let top = roots[next] else {
                forgetting.popFirst()?.value.forget()
                return
            }
            roots[next] = nil
            next += 1
            if next == roots.count { roots = []; next = 0 }
            path.append(Branch(top))
        }
        let last = path.count - 1
        if let child = path[last].children.popLast() {
            // A child may have joined the new tree since this branch was opened.
            if case .retired = child.stage, child.nodeSuperview === path[last].node {
                path.append(Branch(child))
            }
            return
        }
        let node = path.removeLast().node
        let parent = path.last?.node
        if node.needsTeardownForget { node.needsTeardownForget = false; node.forget() }
        else { forgetting.removeValue(forKey: ObjectIdentifier(node))?.forget() }
        if parent == nil || node.nodeSuperview === parent { node.removeFromSuperview() }
        tops.remove(ObjectIdentifier(node))
    }
}

extension NodeView {
    enum Stage { case committed, preparing(StagePlan.Publication), retired }

    /// Outside the committed tree during preparation or after retirement.
    package var held: Bool {
        switch stage {
        case .committed: return false
        case .preparing(let publication): return !publication.committed
        case .retired: return true
        }
    }

    /// Preserves logical opacity while `holdOffstage()` keeps the layer invisible.
    package override var alpha: CGFloat {
        get { offstageAlpha ?? super.alpha }
        set {
            if offstageAlpha != nil { offstageAlpha = newValue; return }
            super.alpha = newValue
        }
    }

    /// Drawn but unseen, unhit and off the accessibility tree until `releaseOffstage`.
    func holdOffstage() {
        guard offstageAlpha == nil else { return }
        let saved = alpha
        super.alpha = 0
        offstageAlpha = saved
    }

    func releaseOffstage() {
        guard let saved = offstageAlpha else { return }
        offstageAlpha = nil
        alpha = saved
    }
}
#endif
