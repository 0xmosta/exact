#if os(iOS)
@testable import ExactKit
@testable import ExactNavigation
import UIKit
import XCTest

/// An arranged pane's safe area (LLP 1123 D11): the band nested containment withholds from it is
/// Exact's contribution on its holder's ledger, beside what the app adds there.
extension ContentOwnersIOSTests {
    func testAnAppsOwnInsetOnAnArrangedPaneStaysThroughItsSafeAreaPasses() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "arranged panes take their safe area in a window") }
        guard let (session, _, _, _, _, _) = try arrangedPeers(in: scene) else { throw missing("hinge", "the scene must show both panes side by side") }
        let p = session.presenter
        let holder = try XCTUnwrap(p.arrangements.entries.values.first?.holders.first)
        holder.additionalSafeAreaInsets.left += 6
        for _ in 0..<2 { p.arrangements.sync() }
        XCTAssertEqual(holder.additionalSafeAreaInsets.left, 6, accuracy: 0.5, "an app's own inset on a pane stays")
        holder.additionalSafeAreaInsets.left -= 6
    }

    /// A pane is a container of its own (LLP 1123 D9): its content reads what UIKit gives its controller, not what UIKit
    /// gives the route, whose side bar the other pane is clear of.
    func testAnArrangedPanesContentReadsThePanesOwnInsets() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "arranged panes take their safe area in a window") }
        guard let (session, root, first, second, _, _) = try arrangedPeers(in: scene) else { throw missing("hinge", "the scene must show both panes side by side") }
        let p = session.presenter, holders = try XCTUnwrap(p.arrangements.entries[root.id]).holders
        let rows = try (node(session, "first-row-1"), node(session, "second-row-1"))
        // Each row's text starts past its padding by the right inset it reads
        func read(_ row: NodeView, in holder: ArrangementPaneController) -> CGFloat { row.convert(row.bounds, to: holder.view).minX - 16 }
        holders[1].additionalSafeAreaInsets.right += 84
        until("each pane's content reads its own right inset") {
            self.window?.layoutIfNeeded()
            return abs(read(rows.0, in: holders[0]) - holders[0].view.safeAreaInsets.right) < 0.5
                && abs(read(rows.1, in: holders[1]) - holders[1].view.safeAreaInsets.right) < 0.5
        }
        XCTAssertEqual(read(rows.1, in: holders[1]) - read(rows.0, in: holders[0]), 84, accuracy: 0.5)
        for (pane, holder) in [(first, holders[0]), (second, holders[1])] {
            let safe = holder.view.safeAreaInsets
            XCTAssertEqual(p.arrangements.insets.wanted[pane.id], [safe.top, safe.right, safe.bottom, safe.left])
        }
        holders[1].additionalSafeAreaInsets.right -= 84
    }

    /// Shown panes reach their route's edges on the first split and through axis changes. Each
    /// clears its own band once, with no inset at a seam (LLP 1123 D2, "Nested owners clear once", D13, D14).
    func testUnderTheOwnerLayoutArrangedPanesReachTheirRouteEdgesAndClearTheirOwnBands() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "pane owners take the safe areas of a hosted route") }
        let (session, route, panes) = try ownerPanes(in: scene)
        let p = session.presenter, box = try node(session, "panes")
        let routeNode = try XCTUnwrap(p.navigationHost.activeRoute?.node)
        let place = try XCTUnwrap(box.grid)
        let authoredLine = Array(box.authoredLine.map(\.id))
        let controller = UIArrangementViewController()
        controller.updateArrangement(.split, animated: false)
        XCTAssertTrue(p.arrangements.set(box.id, controller: controller))
        let entry = try XCTUnwrap(p.arrangements.entries[box.id])
        var twoPaneArrangements = 0

        func splitFits(_ first: CGRect, _ second: CGRect, horizontal: Bool) -> Bool {
            let (start, end) = horizontal ? (route.bounds.minX, route.bounds.maxX) : (route.bounds.minY, route.bounds.maxY)
            let (leading, seam, next, trailing) = horizontal
                ? (first.minX, first.maxX, second.minX, second.maxX)
                : (first.minY, first.maxY, second.minY, second.maxY)
            // Across the split each pane runs from one edge of the route to the other
            let across = [first, second].allSatisfy {
                horizontal ? sameEdge($0.minY, route.bounds.minY) && sameEdge($0.maxY, route.bounds.maxY)
                    : sameEdge($0.minX, route.bounds.minX) && sameEdge($0.maxX, route.bounds.maxX)
            }
            return across && sameEdge(leading, start) && sameEdge(seam, next) && sameEdge(trailing, end)
                && seam > start + 1 && next < end - 1
        }

        func checkPanes(_ arrangement: String, horizontal: Bool? = nil) {
            func shown() -> [(OwnerPane, ArrangementPaneController)] {
                zip(panes, entry.holders).compactMap { pane, holder in
                    entry.isHidden(holder) || holder.view.bounds.isEmpty ? nil : (pane, holder)
                }
            }
            func registers(_ holder: ArrangementPaneController, _ pane: OwnerPane) -> Bool {
                holder.contentScrollView(for: .top) === pane.scroll && holder.contentScrollView(for: .bottom) === pane.scroll
            }
            func allocation(_ holder: ArrangementPaneController) -> CGRect { holder.view.convert(holder.view.bounds, to: route) }
            func meetsAtSeam(_ visible: [(OwnerPane, ArrangementPaneController)]) -> Bool {
                // A pane shown alone has the whole route
                guard visible.count == 2 else {
                    return visible.count == 1 && edges(of: allocation(visible[0].1)).elementsEqual(edges(of: route.bounds), by: sameEdge)
                }
                let first = allocation(visible[0].1), second = allocation(visible[1].1)
                if let horizontal { return splitFits(first, second, horizontal: horizontal) }
                return splitFits(first, second, horizontal: true) || splitFits(first, second, horizontal: false)
            }
            until("\(arrangement) lays its panes out in the route's band") {
                self.window?.layoutIfNeeded()
                controller.view.layoutIfNeeded()
                let visible = shown()
                let frame = controller.view.convert(controller.view.bounds, to: route)
                return !visible.isEmpty
                    && self.edges(of: frame).elementsEqual(self.edges(of: route.bounds), by: self.sameEdge)
                    && meetsAtSeam(visible)
                    && visible.allSatisfy { pane, holder in
                        return p.owners.told[pane.node.id]?.block == .size(holder.view.bounds.size) && registers(holder, pane)
                            && self.paneFits(pane, allocation: allocation(holder), in: route)
                    }
            }
            let frame = controller.view.convert(controller.view.bounds, to: route)
            for (edge, expected) in zip(edges(of: frame), edges(of: route.bounds)) {
                XCTAssertEqual(edge, expected, accuracy: 1, arrangement)
            }
            XCTAssertEqual(box.grid?.layout, place.layout, "reach keeps the authored box in \(arrangement)")
            XCTAssertEqual(Array(box.authoredLine.map(\.id)), authoredLine, arrangement)
            XCTAssertEqual(routeNode.reach, .zero, arrangement)
            let visible = shown()
            XCTAssertFalse(visible.isEmpty, arrangement)
            if visible.count == 2 { twoPaneArrangements += 1 }
            XCTAssertTrue(meetsAtSeam(visible), "\(arrangement): two panes meet at an interior edge and span the route, and one shown alone has it whole")
            for (pane, holder) in visible {
                assertPane(pane, allocation: allocation(holder), in: route)
                XCTAssertTrue(registers(holder, pane), "\(arrangement): a pane's edges follow the scroller it registers")
            }
        }

        checkPanes("the initial split")
        controller.updateArrangement(.split.axes(.horizontal), animated: false)
        checkPanes("the horizontal split", horizontal: true)
        controller.updateArrangement(.split.axes(.vertical), animated: false)
        checkPanes("the vertical split", horizontal: false)

        XCTAssertTrue(p.arrangements.set(box.id, controller: nil))
        until("retiring the arrangement returns the box and the CSS scrollers to their route") {
            self.window?.layoutIfNeeded()
            return box.reach == .zero && box.frame == place.drawn && panes.allSatisfy {
                p.owners.told[$0.node.id] == nil && $0.node.superview === box.container
                    && self.paneFits($0, allocation: self.cssAllocation($0, in: route), in: route)
            }
        }
        XCTAssertEqual(box.grid?.layout, place.layout)
        XCTAssertEqual(box.reach, .zero)
        XCTAssertEqual(box.frame, place.drawn)
        for pane in panes { assertPane(pane, allocation: cssAllocation(pane, in: route), in: route) }
        if twoPaneArrangements == 0 { throw XCTSkip("This scene shows one pane at a time.") }
    }

    /// Both side-by-side scrollers reach their route's top and bottom and inset their own content
    /// by the band's depth (LLP 1123 D13, D14).
    func testUnderTheOwnerLayoutSideBySideScrollersReachTheirRouteEdges() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "side-by-side scrollers take the safe area of a hosted route") }
        let (_, route, panes) = try ownerPanes(in: scene)
        XCTAssertEqual(panes[0].node.convert(panes[0].node.bounds, to: route).maxX,
                       panes[1].node.convert(panes[1].node.bounds, to: route).minX, accuracy: 1)
        for pane in panes { assertPane(pane, allocation: cssAllocation(pane, in: route), in: route) }
    }

    private typealias OwnerPane = (node: NodeView, scroll: UIScrollView, firstRow: NodeView)

    private func ownerPanes(in scene: UIWindowScene) throws -> (ExactSession, UIView, [OwnerPane]) {
        let session = try fixture("owner-panes", scene.coordinateSpace.bounds.size, plan: "EXACT_OWNER_PANES_PLAN", ownerLayout: true)
        let route = try XCTUnwrap(session.presenter.navigationHost.activeRoute?.view)
        let panes: [OwnerPane] = try ["first", "second"].map { name in
            let pane = try node(session, "pane-\(name)")
            return (pane, try XCTUnwrap(pane.scrollView), try node(session, "\(name)-top"))
        }
        until("both CSS scrollers reach the route's band") {
            self.window?.layoutIfNeeded()
            return route.safeAreaInsets.top > 0 && panes.allSatisfy {
                self.paneFits($0, allocation: self.cssAllocation($0, in: route), in: route)
            }
        }
        return (session, route, panes)
    }

    private func cssAllocation(_ pane: OwnerPane, in route: UIView) -> CGRect {
        let box = pane.node.convert(pane.node.bounds, to: route), band = route.safeAreaInsets
        let left = sameEdge(box.minX, route.bounds.minX + band.left) ? route.bounds.minX : box.minX
        let right = sameEdge(box.maxX, route.bounds.maxX - band.right) ? route.bounds.maxX : box.maxX
        return CGRect(x: left, y: route.bounds.minY, width: right - left, height: route.bounds.height)
    }

    private func edges(of rect: CGRect) -> [CGFloat] { [rect.minY, rect.maxX, rect.maxY, rect.minX] }

    private func sameEdge(_ lhs: CGFloat, _ rhs: CGFloat) -> Bool { abs(lhs - rhs) < 1 }

    private func paneGeometry(_ pane: OwnerPane, allocation: CGRect, in route: UIView) -> (frame: [CGFloat], insets: [CGFloat], expected: [CGFloat], row: CGFloat) {
        let frame = edges(of: pane.scroll.convert(pane.scroll.bounds, to: route))
        let inset = pane.scroll.adjustedContentInset, band = route.safeAreaInsets
        let expected = zip(zip(edges(of: allocation), edges(of: route.bounds)), [band.top, band.right, band.bottom, band.left]).map {
            sameEdge($0.0, $0.1) ? $1 : 0
        }
        let row = pane.firstRow.convert(pane.firstRow.bounds, to: route).minY
        return (frame, [inset.top, inset.right, inset.bottom, inset.left], expected, row)
    }

    private func paneFits(_ pane: OwnerPane, allocation: CGRect, in route: UIView) -> Bool {
        let g = paneGeometry(pane, allocation: allocation, in: route)
        return pane.scroll.writerHolds && pane.scroll.contentInsetAdjustmentBehavior == .automatic
            && g.frame.elementsEqual(edges(of: allocation), by: sameEdge)
            && g.insets.elementsEqual(g.expected, by: sameEdge) && sameEdge(g.row, allocation.minY + g.expected[0])
    }

    private func assertPane(_ pane: OwnerPane, allocation: CGRect, in route: UIView, file: StaticString = #filePath, line: UInt = #line) {
        let g = paneGeometry(pane, allocation: allocation, in: route), name = pane.node.props["testId"] ?? "pane"
        let owner = ViewPresentation.controller(for: pane.node, layout: true)
        XCTAssertTrue(pane.scroll.writerHolds, name, file: file, line: line)
        XCTAssertEqual(pane.scroll.contentInsetAdjustmentBehavior, .automatic, name, file: file, line: line)
        for (i, edge) in ["top", "right", "bottom", "left"].enumerated() {
            XCTAssertEqual(g.frame[i], edges(of: allocation)[i], accuracy: 1, "\(name) \(edge) frame", file: file, line: line)
            XCTAssertEqual(g.insets[i], g.expected[i], accuracy: 1,
                           "\(name) \(edge) inset, owner band \(String(describing: owner?.view.safeAreaInsets)), scroll band \(pane.scroll.safeAreaInsets)",
                           file: file, line: line)
        }
        XCTAssertEqual(g.row, allocation.minY + g.expected[0], accuracy: 1, "\(name) first row", file: file, line: line)
    }
}
#endif
