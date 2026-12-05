#if os(iOS) || os(tvOS)
import UIKit
import ExactKit

extension NavigationHost {
    /// The route's last in-flow scroller can reach under the tab bar and home indicator
    /// (LLP 1116 D2). Its bottom inset takes the route's cover so in-flow content clears
    /// the bar once. The cover still places an absolute footer above the bar.
    func reachBottom(_ c: RouteController, in stack: UIViewController, presented: Bool) {
        #if os(iOS)
        // Under the owner layout the bottom edge follows the scroller the route registers there (`registerEdges`), and
        // the writer holds its insets and policy
        if presenter.session?.ownerLayout == true {
            if c.contentScrollView(for: .bottom) !== c.automaticBottomScroll { c.projectContentScrollView(c.automaticBottomScroll, for: .bottom) }
            return
        }
        #endif
        let target = bottomEdgeScroller(of: c, in: stack, presented: presented)
        if !c.bottomEdge.isProbing, c.bottomEdge.probe != .choosing {
            if target != nil { c.bottomEdge.rejection = nil }
            else if let old = c.edgeScroll, case .inset(_, let bottom)? = delivered[old.id], bottom > 0.5,
                    Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows).last === old,
                    !isCoverBanded(c, candidate: old, in: stack) {
                // `old` lost reach on a real unpadded layout; latch rejection so the re-padded answer cannot re-claim it.
                c.bottomEdge.rejection = captureRejection(for: c, candidate: old)
                c.bottomEdge.refreshBandsAfterRestore = true
                c.bottomEdge.mutated = false
                c.bottomEdge.contentChanged = false
            }
        }
        let projects = !c.nativeContentScrollEdges.contains(.bottom)
        // Collapse has already chosen the adjustment for a shared scroll view. A bottom-only scroller takes UIKit's
        // adjustment, including when it just gave up the top, unless the route has no top to inset (`insetsNoTop`):
        // UIKit's adjustment would inset that top too, and the bottom's clearance comes unadjusted. Either way it
        // follows the route as it changes, while the scroller stays mounted.
        let shown = shownScroll(target)
        let arranged = shown.map { arrangementInsets($0, in: c) } ?? false
        let wanted: UIScrollView.ContentInsetAdjustmentBehavior = RouteGeometry.insetsNoTop(c.node) && !arranged ? .never : .automatic
        let needsAdjustment = shown.map { !$0.writerHolds && $0.contentInsetAdjustmentBehavior != wanted } == true && target !== c.collapseScroll
        guard needsAdjustment || c.edgeScroll !== target || (projects && c.contentScrollView(for: .bottom) !== c.automaticBottomScroll) else { return }
        if let old = c.edgeScroll, old !== target, let sv = old.scrollView, old !== c.collapseScroll, !sv.writerHolds, !arrangementInsets(sv, in: c) {
            sv.contentInsetAdjustmentBehavior = .never
        }
        if projects, let previous = c.contentScrollView(for: .bottom), previous !== target?.scrollView,
           previous !== c.collapseScrollView, !previous.writerHolds, !arrangementInsets(previous, in: c) { previous.contentInsetAdjustmentBehavior = .never }
        c.edgeScroll = target
        // A scroller at its start stays there as its adjustment changes, either
        // way; one scrolled keeps its offset, its content where it was. One
        // made in this batch can hold a safe area from before its first frame
        // (at the route's top, under the bar): UIKit insets it by that first,
        // then, given it below, takes the inset away and moves the offset by
        // as much, scrolling its content out of its port.
        if needsAdjustment, let sv = shown {
            let atStart = abs(sv.contentOffset.y + sv.adjustedContentInset.top) <= 0.5
            sv.contentInsetAdjustmentBehavior = wanted
            if atStart, sv.contentOffset.y != -sv.adjustedContentInset.top {
                ScrollView.writingOffset { sv.contentOffset = PixelGrid.offset(CGPoint(x: sv.contentOffset.x, y: -sv.adjustedContentInset.top), in: sv) }
            }
        }
        // tvOS has no bottom bar whose edge follows a scroller.
        #if !os(tvOS)
        c.projectContentScrollView(c.automaticBottomScroll, for: .bottom)
        #endif
        presenter.session?.log("navigation: route \(c.key) \(target == nil ? "keeps its content above the bottom edge" : "scrolls its content to the bottom edge")")
    }

    /// The scroller that takes the route's bottom edge, as a hand-built screen's scroll view spans the home indicator
    /// with UIKit's inset, whatever the document's `viewport-fit` (LLP 1123 D3, D13); a launch's first route pass runs
    /// before the document reports its fit. On a cover page, a route that ends above its tab bar takes none.
    private func bottomEdgeScroller(of c: RouteController, in stack: UIViewController, presented: Bool) -> NodeView? {
        if c.bottomEdge.isProbing { return nil }
        let cover = !presented && presenter.viewportFit == "cover", tabBar = bottomTabBar(c, in: stack)
        guard RouteGeometry.clearanceOff(c.node) & 4 == 0, !cover || tabBar != .endsAbove else { return nil }
        let peers = arrangementScrollers(in: c, top: false)
        let peer = contentScroller(of: c).flatMap { node in peers.contains(where: { $0 === node }) ? node : nil } ?? peers.first
        let choosing = c.bottomEdge.probe == .choosing
        let padding = choosing ? 0 : RouteGeometry.clearancePadding(c.node, edge: 2, inset: c.bottomClearance)
        guard let found = Self.bottomScroller(in: c.node, cover: padding, lifting: c.liftedBottomRows, scale: presenter.gridScale) ?? peer else { return nil }
        if !choosing, c.bottomEdge.rejectedID == found.id { return nil }
        // A separate scroller with an open foot draws through a cover page's tab bar with a band
        // (LLP 1131 D2). Inside a clipping wrapper the wrapper must grow with it.
        if isCoverBanded(c, candidate: found, in: stack, riding: false) { return nil }
        return found
    }

    private func refreshBottomEdge(of c: RouteController) {
        if let stack = c.stack { reachBottom(c, in: stack, presented: isPresented(stack as? UINavigationController)) }
    }

    func reportCoversAfterCommit() { noteBottomEdgeCommits(); reportCovers() }

    /// Records non-paint route mutations from a batch before `sync` filters or defers it (#3324).
    /// A remembered rejection survives only app batches whose ops touching the route's subtree are
    /// provably paint-only (paint-only styles, color transitions, opacity presentation, transform
    /// presentations that cannot affect foot alignment at the current or unpadded height, or
    /// virtualized-list row fills). Cover responses (`coversCause != nil`) are evaluated against
    /// `BottomEdgeState.Rejection` in `finishBottomEdgeProbes`, plus growing duplicate `.frame` or
    /// non-paint `.style` ops on a spine node from `Host::resize_rounds`.
    @discardableResult
    func recordBottomEdgeBatch(_ batch: Batch) -> Bool {
        guard presenter.session?.ownerLayout != true, !batch.ops.isEmpty else { return false }
        let inCover = presenter.session?.coversCause != nil
        let changes = presenter.anchorChanges
        var touchedRoutes: Set<UInt32> = [], contentChanged: Set<UInt32> = [], allRoutes = false
        var firstFrame: [UInt32: (y: Double, h: Double)] = [:]
        var spineNodes: [UInt32: UInt32] = [:]
        if inCover {
            for c in controllers.values where presenter.views[c.node.id] === c.node {
                for node in Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows) {
                    spineNodes[node.id] = c.node.id
                }
            }
        }
        for op in batch.ops {
            if inCover {
                switch op.op {
                case .frame:
                    guard let routeID = spineNodes[op.id] else { continue }
                    if let first = firstFrame[op.id] {
                        if op.h > first.h + 0.5 || op.y + op.h > first.y + first.h + 0.5 { touchedRoutes.insert(routeID) }
                    } else {
                        firstFrame[op.id] = (op.y, op.h)
                    }
                case .style where !changes.isPaintOnlyStyle(op.id):
                    if let routeID = spineNodes[op.id] { touchedRoutes.insert(routeID) }
                default: break
                }
                continue
            }
            if op.op == .content { contentChanged.insert(op.id) }
            switch op.op {
            case .style where changes.isPaintOnlyStyle(op.id): continue
            case .present where op.property == "opacity": continue
            case .present where ["translate", "layout", "scale", "rotate", "flight"].contains(op.property):
                guard let before = changes.footBefore[op.id], let v = presenter.views[op.id],
                      v.footState(scale: presenter.gridScale).mayAffectFoot(from: before) else { continue }
            case .collections, .command, .hold, .auth, .shareAck, .activity, .presence, .sound, .midi, .surfaceWork, .retireMotion, .title: continue
            case .roots: allRoutes = true; continue
            default: break
            }
            guard let id = op.nodeID else { allRoutes = true; continue }
            if op.op == .children, presenter.collections.owns(id) { continue }
            guard let start = presenter.views[id] ?? presenter.flats.host(of: id) else { continue }
            for ancestor in start.authoredLine {
                if ancestor !== start, presenter.collections.owns(ancestor.id) { break }
                if controllers[ancestor.id]?.node === ancestor { touchedRoutes.insert(ancestor.id); break }
            }
        }
        var marked = false
        for c in controllers.values where presenter.views[c.node.id] === c.node {
            if allRoutes || touchedRoutes.contains(c.node.id) { c.bottomEdge.mutated = true; marked = true }
            if !contentChanged.isEmpty,
               let id = c.edgeScroll?.id ?? Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows).last?.id,
               contentChanged.contains(id) {
                c.bottomEdge.contentChanged = true; marked = true
            }
        }
        return marked
    }

    /// Arms a one-shot unpadded-bottom probe on any covered route whose bottom-edge choice went stale
    /// after an app commit (or an eligibility-changing cover response) so real layout, `reachBottom`,
    /// and `reportCovers` choose as a fresh build does (#3324).
    @discardableResult
    func noteBottomEdgeCommits(fromCoverResponse: Bool = false) -> Bool {
        guard presenter.session?.ownerLayout != true,
              fromCoverResponse || presenter.session?.coversCause == nil else { return false }
        var armed = false
        for c in controllers.values where presenter.views[c.node.id] === c.node {
            if fromCoverResponse, !c.bottomEdge.mutated, !c.bottomEdge.contentChanged { continue }
            let routeMutated = c.bottomEdge.mutated, contentMoved = c.bottomEdge.contentChanged
            c.bottomEdge.mutated = false; c.bottomEdge.contentChanged = false
            let spine = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows)
            let candidate = spine.last, oldOwner = c.bottomEdge.ownerID, oldCandidate = c.bottomEdge.candidateID
            let unpadded = candidate.flatMap { delivered[$0.id] }.map { if case .inset(_, let b) = $0 { return b > 0.5 }; return false } ?? false
            let justRejected = unpadded && candidate != nil && oldOwner == candidate?.id && c.edgeScroll == nil && c.bottomEdge.rejectedID == candidate?.id
            let mutated = !unpadded && routeMutated
            guard c.bottomEdge.probe == .idle, let candidate, RouteGeometry.clearanceOff(c.node) & 4 == 0,
                  case .edges(let e)? = delivered[c.node.id], e.bottom > 0.5 else {
                if candidate?.id != oldCandidate || (routeMutated && !justRejected) { c.bottomEdge.rejection = nil }
                c.bottomEdge.record(c.bottomEdge.probe == .idle ? c.edgeScroll?.id : oldOwner, candidate?.id)
                continue
            }
            if candidate.id != oldCandidate || (routeMutated && !justRejected) { c.bottomEdge.rejection = nil }
            let stable = oldOwner == candidate.id && c.edgeScroll === candidate && unpadded
            let banded = c.stack.map { isCoverBanded(c, candidate: candidate, in: $0) } ?? false
            // A non-growing auto-height owner whose un-inset content shrinks below its viewport may
            // reach the foot only because its own bottom `HostCover::Inset` inflates its height.
            let inflated = stable && !banded && candidate.props["flexGrows"] != "true"
                && contentMoved && candidate.content.height < candidate.bounds.height - 0.5
            let stale = (oldOwner != nil && (oldOwner != candidate.id || !unpadded)) || candidate.id != oldCandidate || mutated || inflated
            guard !stable || inflated, !justRejected, !banded, stale else {
                if unpadded, !justRejected, !banded, routeMutated {
                    let before = c.edgeScroll
                    refreshBottomEdge(of: c)
                    if c.edgeScroll == nil { c.bottomEdge.rejection = captureRejection(for: c, candidate: candidate) }
                    if c.edgeScroll !== before { armed = true }
                }
                c.bottomEdge.record(c.edgeScroll?.id, candidate.id)
                continue
            }
            c.bottomEdge.arm(candidate.id)
            armed = true
            refreshBottomEdge(of: c)
        }
        return armed
    }

    /// Re-evaluates routes whose bottom-edge spine changed foot alignment in `Presenter.applyPresentOnly`
    /// or `NodeView.applyTransform` (press feedback, flights, sticky, zoom).
    func presentFootChanged(_ ids: Set<UInt32>) {
        guard presenter.session?.ownerLayout != true else { return }
        let inCover = presenter.session?.coversCause != nil
        var report = false, deferred = false
        for c in controllers.values where presenter.views[c.node.id] === c.node {
            let spine = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows)
            guard let candidate = spine.last,
                  spine.dropFirst().contains(where: { ids.contains($0.id) }) else { continue }
            if inCover { c.bottomEdge.mutated = true; continue }
            let unpadded = delivered[candidate.id].map { if case .inset(_, let b) = $0 { return b > 0.5 }; return false } ?? false
            let footKept = spine.dropFirst().allSatisfy { $0.keepsFoot(scale: presenter.gridScale) }
            let footPossible = footKept || (!unpadded && spine.dropFirst().allSatisfy {
                $0.keepsFoot(scale: presenter.gridScale) || $0.footDependsOnHeight
            })
            if footPossible, c.bottomEdge.rejectedID == candidate.id { c.bottomEdge.rejection = nil }
            let needsChange = c.edgeScroll === candidate ? !footKept : footPossible
            if syncing || syncContinuation != nil {
                if needsChange { c.bottomEdge.mutated = true; deferred = true }
                continue
            }
            guard c.bottomEdge.probe == .idle, RouteGeometry.clearanceOff(c.node) & 4 == 0,
                  case .edges(let e)? = delivered[c.node.id], e.bottom > 0.5 else { continue }
            let banded = c.stack.map { isCoverBanded(c, candidate: candidate, in: $0) } ?? false
            guard !banded else { continue }
            if c.edgeScroll === candidate {
                if !footKept { refreshBottomEdge(of: c); report = report || c.edgeScroll !== candidate }
            } else if footPossible {
                if !unpadded { c.bottomEdge.arm(candidate.id) }
                refreshBottomEdge(of: c)
                if unpadded, c.edgeScroll == nil { c.bottomEdge.rejection = captureRejection(for: c, candidate: candidate) }
                report = report || !unpadded || c.edgeScroll === candidate
            }
        }
        if deferred { sync(Batch(ops: [], timers: false, motion: false, clock: nil, error: nil), recorded: true) }
        else if report { reportCovers() }
    }

    func applyBottomEdgeProbe(for c: RouteController, edges: inout HostCover.Edges, presented: Bool) -> Bool {
        switch c.bottomEdge.probe {
        case .needed:
            if case .edges(let e)? = delivered[c.node.id], e.bottom > 0.5 { edges.bottom = 0; return true }
            c.bottomEdge.probe = .idle
            if let stack = c.stack { reachBottom(c, in: stack, presented: presented) }
        case .waiting: edges.bottom = 0; return false
        case .idle, .choosing: break
        }
        let candidate = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows).last
        let wasBottomPadded: Bool = { if case .edges(let prev)? = delivered[c.node.id] { return prev.bottom > 0.5 }; return false }()
        if c.bottomEdge.probe == .idle, c.edgeScroll == nil, c.bottomEdge.rejection == nil,
           RouteGeometry.clearanceOff(c.node) & 4 == 0, edges.bottom > 0.5,
           !wasBottomPadded, c.node.bounds.height > 0.5,
           let candidate, c.stack.map({ !isCoverBanded(c, candidate: candidate, in: $0) }) ?? true {
            c.bottomEdge.rejection = captureRejection(for: c, candidate: candidate, edges: edges)
        }
        c.bottomEdge.record(c.edgeScroll?.id, candidate?.id)
        return false
    }

    @discardableResult
    func finishBottomEdgeProbes() -> Bool {
        let ready = controllers.values.filter {
            guard presenter.views[$0.node.id] === $0.node, case .waiting(let r) = $0.bottomEdge.probe else { return false }
            return coversAnswered >= r
        }
        if !ready.isEmpty {
            presenter.reachPageEdges()
            for c in ready {
                c.bottomEdge.mutated = false
                c.bottomEdge.contentChanged = false
                c.bottomEdge.probe = .choosing
                refreshBottomEdge(of: c)
                let candidate = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows).last
                let rejection = c.edgeScroll == nil ? candidate.map { captureRejection(for: c, candidate: $0) } : nil
                c.bottomEdge.finish(c.edgeScroll?.id, candidate?.id, rejection: rejection)
            }
            _ = noteBottomEdgeCommits(fromCoverResponse: true)
            reportCovers()
            return true
        }
        var restoreBands = false, changed = false
        for c in controllers.values where presenter.views[c.node.id] === c.node && c.bottomEdge.probe == .idle {
            if c.bottomEdge.refreshBandsAfterRestore {
                c.bottomEdge.refreshBandsAfterRestore = false
                restoreBands = true
            }
            guard c.surface.window != nil, !c.safeAreaNeedsLayout else { continue }
            let candidate = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows).last
            if let old = c.bottomEdge.rejection {
                if eligibilityChanged(for: c, from: old) { c.bottomEdge.mutated = true }
            } else if candidate?.id != c.bottomEdge.candidateID {
                c.bottomEdge.mutated = true
            } else if let owner = c.edgeScroll,
                      case .inset(_, let b)? = delivered[owner.id], b > 0.5,
                      c.stack.map({ !isCoverBanded(c, candidate: owner, in: $0) }) ?? false {
                refreshBottomEdge(of: c)
                if c.edgeScroll !== owner { changed = true }
            }
        }
        if restoreBands { presenter.reachPageEdges() }
        if noteBottomEdgeCommits(fromCoverResponse: true) || changed {
            reportCovers()
            return true
        }
        return false
    }

    private func captureRejection(for c: RouteController, candidate: NodeView, edges: HostCover.Edges? = nil) -> RouteController.BottomEdgeState.Rejection {
        let half = 0.5 / max(presenter.gridScale, 1)
        let spine = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows)
        var steps: [RouteController.BottomEdgeState.Rejection.Step] = []
        if spine.last === candidate {
            for i in 0..<(spine.count - 1) {
                let parent = spine[i], child = spine[i + 1]
                let top = ControlBars.laid(child).minY
                let blockers = Self.inFlowChildren(of: parent, lifting: c.liftedBottomRows).compactMap { flow -> UInt32? in
                    switch flow {
                    case .view(let v): v !== child && ControlBars.laid(v).maxY > top + half ? v.id : nil
                    case .leaf(let l): l.frame.maxY > top + half ? l.id : nil
                    }
                }
                let pads = parent !== c.node && parent.contentBox().maxY < parent.bounds.maxY - 0.5
                steps.append(.init(parentID: parent.id, childID: child.id, blockers: blockers,
                                   wrapperPadsBottom: pads, flexGrows: child.props["flexGrows"] == "true",
                                   transform: child.verticalTransform))
            }
        }
        let resolved: HostCover.Edges = edges ?? {
            if case .edges(let e)? = delivered[c.node.id] { return e }
            return .init(top: 0, right: 0, bottom: 0, left: 0)
        }()
        let rect = c.node.convert(ControlBars.laid(candidate), from: candidate.superview)
        return .init(candidateID: candidate.id, steps: steps,
                     top: resolved.top, right: resolved.right, bottomClearance: c.bottomClearance, left: resolved.left,
                     safeArea: c.surface.safeAreaInsets, surfaceSize: c.surface.bounds.size,
                     minY: rect.minY, maxY: rect.maxY, contentHeight: candidate.content.height)
    }

    private func eligibilityChanged(for c: RouteController, from old: RouteController.BottomEdgeState.Rejection) -> Bool {
        let spine = Self.lastFlowScrollerSpine(in: c.node, lifting: c.liftedBottomRows)
        guard let candidate = spine.last else { return true }
        if candidate.id != old.candidateID || spine.count - 1 != old.steps.count { return true }
        let now = captureRejection(for: c, candidate: candidate)
        let sameInsets = abs(now.safeArea.top - old.safeArea.top) <= 0.5
            && abs(now.safeArea.left - old.safeArea.left) <= 0.5
            && abs(now.safeArea.bottom - old.safeArea.bottom) <= 0.5
            && abs(now.safeArea.right - old.safeArea.right) <= 0.5
        if !sameInsets || abs(now.top - old.top) > 0.5 || abs(now.right - old.right) > 0.5
            || abs(now.bottomClearance - old.bottomClearance) > 0.5 || abs(now.left - old.left) > 0.5
            || abs(now.surfaceSize.width - old.surfaceSize.width) > 0.5
            || abs(now.surfaceSize.height - old.surfaceSize.height) > 0.5 {
            return true
        }
        if now.minY > old.minY + 0.5 || now.maxY > old.maxY + 0.5 || now.contentHeight > old.contentHeight + 0.5 { return true }
        for (prev, cur) in zip(old.steps, now.steps) {
            if prev.parentID != cur.parentID || prev.childID != cur.childID { return true }
            if prev.wrapperPadsBottom && !cur.wrapperPadsBottom { return true }
            if !prev.flexGrows && cur.flexGrows { return true }
            if prev.transform != cur.transform { return true }
            if !prev.blockers.isEmpty {
                let current = Set(cur.blockers)
                if prev.blockers.contains(where: { !current.contains($0) }) { return true }
            }
        }
        return false
    }

    private func isCoverBanded(_ c: RouteController, candidate: NodeView, in stack: UIViewController, riding: Bool = true) -> Bool {
        guard !isPresented(stack as? UINavigationController), presenter.viewportFit == "cover",
              bottomTabBar(c, in: stack) == .reached else { return false }
        if riding, !c.ridingBars.isEmpty { return true }
        if #available(iOS 26.0, tvOS 26.0, *), candidate !== c.collapseScroll,
           candidate.edgeEffectHidden(.bottom) || ControlBars(presenter).bars(of: candidate, in: c.node, top: false)?.isEmpty == true { return true }
        return false
    }

    private static func inFlowChildren(of parent: NodeView, lifting: [NodeView] = []) -> [FlowChild] {
        orderedChildren(of: parent).filter {
            switch $0 { case .view(let v): RouteGeometry.inFlow(v) && !lifting.contains(where: { $0 === v }); case .leaf(let l): l.isInFlow }
        }
    }

    static func lastFlowScrollerSpine(in route: NodeView, lifting: [NodeView] = [],
                                      admit: (NodeView, NodeView, [FlowChild]) -> Bool = { _, _, _ in true }) -> [NodeView] {
        var spine: [NodeView] = [route], parent = route
        while true {
            let children = inFlowChildren(of: parent, lifting: lifting)
            guard case .view(let last)? = children.last, admit(parent, last, children) else { return [] }
            precondition(last !== parent, "view tree cycle while walking bottom-edge spine")
            spine.append(last)
            if last.scrollView != nil { return ["scroll", "auto"].contains(last.style["overflow_y"]?.string ?? "") ? spine : [] }
            parent = last
        }
    }

    enum BottomTabBar { case none, reached, endsAbove }

    /// The tab bar at the foot of the route's stack, and whether the route reaches its band. An iPad's tabs at the top
    /// or in a sidebar leave the foot to the screen, as a route that hides the bar does.
    func bottomTabBar(_ c: RouteController, in stack: UIViewController) -> BottomTabBar {
        guard let tabs = stack.tabBarController, let container = tabs.viewIfLoaded else { return .none }
        if #available(iOS 18.0, tvOS 18.0, *), tabs.isTabBarHidden { return .none }
        guard let bar = RouteGeometry.shownBar(tabs.tabBar), bar.bounds.width > bar.bounds.height,
              let holder = stack.viewIfLoaded, holder.window === bar.window else { return .none }
        // Frames that agree within half a device pixel agree, as the kernel's observations judge them (LLP 1123 D9)
        let held = bar.convert(bar.bounds, to: container), half = 0.5 / max(presenter.gridScale, 1)
        guard abs(held.maxY - container.bounds.maxY) <= half else { return .none }
        // UIKit takes a pushed route's edges before attaching its view. Its authored
        // frame is already in the destination's coordinates.
        let attached = (c.bootSurface ?? c.viewIfLoaded).flatMap { $0.window === bar.window ? $0 : nil }
        guard attached != nil || !Self.hidesBar(c) else { return .none }
        let route = attached != nil ? c.node.convert(c.node.bounds, to: container) : holder.convert(c.node.frame, to: container)
        return route.maxY > held.minY + half ? .reached : .endsAbove
    }

    /// The scroller at a route's bottom edge: its last in-flow child, or
    /// that child's last, down through boxes that alone span their parent's
    /// bottom edge (a sheet's component whose root column holds its header
    /// and then its `scroll`), as a hand-built screen's scroll view pinned to
    /// its view's bottom is at the edge however deep it sits. A box that ends
    /// short of its parent's bottom (a padding, a border or a margin under
    /// it), or has a sibling beside it in a row or a grid, keeps the route's
    /// cover. One that scrolls vertically only: UIKit's bottom inset would
    /// let a sideways carousel scroll up and down. `cover` is the route's
    /// bottom cover, which the route's child may end above.
    static func bottomScroller(in route: NodeView, cover: CGFloat = 0, lifting: [NodeView] = [], scale: CGFloat) -> NodeView? {
        // The last in-flow child spans the bottom edge alone when every other
        // ends above its top, as children stacked down a block or a column
        // do. Beside it in a row or a grid, a sibling reaches the edge too
        // (a column with a Save button at its foot) and keeps the cover. The
        // laid-out frames say so, not one a transform moves (a control bar
        // riding the navigation bar); the host is not sent the flex direction.
        // Frames that agree within half a device pixel of the page's display
        // (`scale`) agree, as the kernel's observations judge them (LLP 1123
        // D9); a route being pushed may not be in a window to say its own
        let half = 0.5 / max(scale, 1)
        return lastFlowScrollerSpine(in: route, lifting: lifting) { parent, last, children in
            guard childAlone(last, among: children, half: half), last.keepsFoot(scale: scale) else { return false }
            // Each reaches the foot of its parent's content box where layout
            // put it (its drawn foot is `keepsFoot`'s): the route's child that
            // box less the cover the kernel may pad it by, a deeper one its
            // parent's bottom, with nothing (a padding, a border) under it.
            let foot = parent === route ? parent.contentBox().maxY : parent.bounds.maxY
            if parent !== route, parent.contentBox().maxY < foot - 0.5 { return false }
            let gap = foot - parent.convert(ControlBars.laid(last), from: last.superview).maxY
            return gap <= 0.5 || (parent === route && abs(gap - cover) <= 0.5)
        }.last
    }

    private static func childAlone(_ last: NodeView, among children: [FlowChild], half: CGFloat) -> Bool {
        let top = ControlBars.laid(last).minY
        return children.allSatisfy { child in
            switch child {
            case .view(let view): view === last || ControlBars.laid(view).maxY <= top + half
            case .leaf(let leaf): leaf.frame.maxY <= top + half
            }
        }
    }
}
#endif
