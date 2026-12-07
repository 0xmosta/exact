#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactCollections

final class CollectionPageBandIOSTests: XCTestCase {
    func testAnAuthoredOffsetWinsAfterTheListInsetChangesInABatch() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 300, height: 200)
        defer { p.onViewportFit = nil; p.reset() }
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 1, "scrollSequence": 0, "count": 20,
                "totalExtent": 1000, "rows": [["view": 2, "root": 2, "epoch": 1]], "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": ["overflow_y": "scroll"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 200],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 300, "h": 50],
            ["op": "content", "id": 1, "w": 300, "h": 1000]
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        scroll.contentInsetAdjustmentBehavior = .always
        XCTAssertTrue(p.listHost.owns(1))
        XCTAssertEqual(scroll.contentOffset.y + node.scrollTopInset(scroll), 0, accuracy: 0.5)
        var nested = 0
        p.onViewportFit = {
            XCTAssertTrue(p.applying)
            scroll.contentInset.top = 40
            p.afterBatch {
                nested += 1
                XCTAssertFalse(p.applying)
                XCTAssertEqual(scroll.contentOffset.y + node.scrollTopInset(scroll), 100, accuracy: 0.5,
                               "closing work sees the authored offset after collection finalization")
                p.apply(wireBatch([["op": "props", "id": 2, "set": ["testId": "nested-row"]]]))
            }
        }
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["viewportFit": "cover", "scrollTop": "100"]]]))
        XCTAssertEqual(nested, 1)
        XCTAssertEqual(scroll.adjustedContentInset.top, 40)
        XCTAssertEqual(scroll.contentOffset.y + node.scrollTopInset(scroll), 100, accuracy: 0.5)
    }

    /// A batch that moves a list out from under a safe area, and one that moves it back, read its new insets as they
    /// end (`batchPortInsets` lays the list out to read them; nothing else lays it out before the asserts), and the list keeps
    /// its `scrollTop` through both.
    func testABatchThatMovesAListOutFromUnderASafeAreaReadsItsNewInsets() throws {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 300, height: 400))
        let host = UIViewController()
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.additionalSafeAreaInsets.top = 100
        let p = Presenter()
        host.view.addSubview(p.viewport)
        p.viewport.frame = host.view.bounds
        defer { p.reset(); window.isHidden = true }
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 1, "scrollSequence": 0, "count": 20,
                "totalExtent": 1000, "rows": [["view": 2, "root": 2, "epoch": 1]], "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": ["overflow_y": "scroll"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 400],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 300, "h": 50],
            ["op": "content", "id": 1, "w": 300, "h": 1000]
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        scroll.contentInsetAdjustmentBehavior = .always
        window.layoutIfNeeded()
        // The 100 points add to a top safe area the window has from its device
        let safeTop = host.view.safeAreaInsets.top
        XCTAssertGreaterThanOrEqual(safeTop, 100)
        XCTAssertEqual(scroll.adjustedContentInset.top, safeTop, "the list starts under the safe area")
        scroll.contentOffset.y = 200
        window.layoutIfNeeded()
        func scrollTop() -> CGFloat { scroll.contentOffset.y + node.scrollTopInset(scroll) }
        let top = scrollTop()
        p.apply(wireBatch([["op": "frame", "id": 1, "x": 0, "y": safeTop + 50, "w": 300, "h": 350 - safeTop]]))
        XCTAssertEqual(scroll.adjustedContentInset.top, 0, "out from under the safe area as the batch ends")
        XCTAssertEqual(scrollTop(), top, accuracy: 0.5)
        window.layoutIfNeeded()
        XCTAssertEqual(scrollTop(), top, accuracy: 0.5, "and through the frame's layout")
        p.apply(wireBatch([["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 400]]))
        XCTAssertEqual(scroll.adjustedContentInset.top, safeTop, "back under it as the batch ends")
        XCTAssertEqual(scrollTop(), top, accuracy: 0.5)
        window.layoutIfNeeded()
        XCTAssertEqual(scrollTop(), top, accuracy: 0.5)
    }

    func testThePhysicalPortAndEveryOffsetConversionIncludeThePageBands() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 300, height: 200)
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 1, "scrollSequence": 0, "count": 20, "totalExtent": 1000,
                "rows": [["view": 2, "root": 2, "epoch": 1]], "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": ["overflow_y": "scroll", "padding_top": 20]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 200],
            ["op": "frame", "id": 2, "x": 0, "y": 20, "w": 300, "h": 50],
            contentOp(1, 300, 200, padding: [20, 0, 0, 0]),
            ["op": "content", "id": 1, "w": 300, "h": 1020]
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        reachBand(node, UIEdgeInsets(top: 60, left: 0, bottom: 30, right: 0))
        // What the list draws through is the band its reach and the writer's inset share (LLP 1123 D13's `scrollDrawnThrough`)
        XCTAssertEqual(node.scrollDrawnThrough(scroll), UIEdgeInsets(top: 60, left: 0, bottom: 30, right: 0))
        let rest = scroll.contentOffset.y
        let facts = try XCTUnwrap(p.listHost.geometry(1))
        XCTAssertEqual(facts.portMain, 290)
        XCTAssertEqual(facts.paddingStart, 80)
        XCTAssertEqual(facts.paddingEnd, 30)
        XCTAssertEqual(facts.offset, -80)
        XCTAssertEqual(p.listHost.covered(1), [60, 30], "what the runner aligns rows clear of: the bands, not the list's padding")
        p.listHost.keepStart(1, at: -80)
        XCTAssertEqual(scroll.contentOffset.y, rest)
        p.listHost.shift(1, by: 40, extent: 1000, from: -80)
        XCTAssertEqual(scroll.contentOffset.y, rest + 40)
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).offset, -40)
        p.listHost.correct(1, top: 200, extent: 1000)
        XCTAssertEqual(scroll.contentOffset.y, 220)
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).offset, 200)
        p.listHost.keepStart(1, at: 200)
        XCTAssertEqual(scroll.contentOffset.y, 220)
        p.listHost.correct(1, top: -80, extent: 1000)
        XCTAssertEqual(scroll.contentOffset.y, rest)
        p.listHost.beginBatch(wireBatch([]))
        reachBand(node, UIEdgeInsets(top: 80, left: 0, bottom: 30, right: 0), inBatch: true)
        p.listHost.endBatch()
        XCTAssertEqual(scroll.contentOffset.y, rest - 20, "a growing band keeps the content's resting place")
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).offset, -100)
        // A band that grows while another inset goes (a route pushed under
        // control bars: the bar's inset leaves as the band takes its place)
        // keeps the list at its top, the new band's.
        p.listHost.beginBatch(wireBatch([]))
        reachBand(node, UIEdgeInsets(top: 120, left: 0, bottom: 30, right: 0), inBatch: true)
        scroll.contentInset.top -= 10
        p.listHost.endBatch()
        XCTAssertEqual(scroll.contentOffset.y, -scroll.adjustedContentInset.top, "at the top, not 40 points into the list")
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).offset, -(scroll.adjustedContentInset.top + 20), "the band's inset and the list's padding before its first row")
    }

    /// A row list's reach across its axis, into a top band, is neither port nor padding, as a vertical list's side reach
    /// is (`testAVerticalListsSideReachIsNeitherPortNorPadding`): its port across is its box, and the band is an inset.
    func testARowListsReachAcrossIsNeitherPortNorPadding() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 300, height: 200)
        defer { p.reset() }
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "axis": "x", "revision": 1, "scrollSequence": 0, "count": 20, "totalExtent": 2000,
                "rows": [["view": 2, "root": 2, "epoch": 1]], "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": ["overflow_x": "scroll", "overflow_y": "scroll"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 300, "h": 200],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": 100, "h": 200],
            ["op": "content", "id": 1, "w": 2000, "h": 200]
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        XCTAssertEqual(p.listHost.entries[1]?.snapshot.horizontal, true)
        reachBand(node, UIEdgeInsets(top: 60, left: 0, bottom: 0, right: 0))
        XCTAssertEqual(scroll.adjustedContentInset.top, 60, "the band's inset")
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).portCross, 200, "the reached frame less the band: the box")
        XCTAssertEqual(p.listHost.portInsets(1)?.first, 60)
    }

    func testARowListDrawsThroughItsSideReachAndAddsNoRangeForIt() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 300)
        defer { p.reset() }
        let (node, scroll) = try reachedList(in: p, axis: "x", reach: UIEdgeInsets(top: 0, left: 30, bottom: 0, right: 20))
        let facts = try XCTUnwrap(p.listHost.geometry(1))
        XCTAssertEqual(facts.portMain, 350, "the reached frame")
        XCTAssertEqual(facts.portCross, 200)
        XCTAssertEqual([facts.paddingStart, facts.paddingEnd], [30, 20], "the reach it draws through")
        XCTAssertEqual(facts.offset, -30, "at rest before the first item")
        XCTAssertEqual(p.listHost.covered(1), [30, 20])
        XCTAssertEqual(p.listHost.portInsets(1), [0, 0])
        // The content is no narrower than the box, so the reach adds no range
        p.listHost.shift(1, by: 0, extent: 100, from: nil)
        XCTAssertEqual(scroll.contentSize.width, 300)
        p.listHost.correct(1, top: 200, extent: 2000)
        XCTAssertEqual(scroll.contentOffset.x, 200)
        XCTAssertEqual(try XCTUnwrap(p.listHost.geometry(1)).offset, 200)
        p.listHost.keepStart(1, at: 100)
        XCTAssertEqual(scroll.contentOffset.x, 100)
        p.listHost.shift(1, by: 40, extent: 2000, from: 100)
        XCTAssertEqual(scroll.contentOffset.x, 140)
        XCTAssertEqual(node.scrollDrawnThrough(scroll), UIEdgeInsets(top: 0, left: 30, bottom: 0, right: 20))
    }

    func testAVerticalListsSideReachIsNeitherPortNorPadding() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 300)
        defer { p.reset() }
        _ = try reachedList(in: p, axis: "y", reach: UIEdgeInsets(top: 0, left: 30, bottom: 0, right: 0))
        let facts = try XCTUnwrap(p.listHost.geometry(1))
        XCTAssertEqual(facts.portCross, 300, "the reached frame less the whole side inset: the box")
        XCTAssertEqual(facts.cross, 300, "rows as wide as the box")
        XCTAssertEqual([facts.portMain, facts.paddingStart, facts.paddingEnd], [200, 0, 0])
        XCTAssertEqual(p.listHost.covered(1), [0, 0])
        XCTAssertEqual(p.listHost.portInsets(1), [0, 30])
    }

    /// A reopened conversation's transcript as its route first appears: the list opens at its end, then its port grows,
    /// a bar's inset comes, reach grows its frame under the bar keeping CSS `scrollTop`, and a page band takes the
    /// composer's depth at its foot. Each writer moves the offset, and each layout keeps the end from the one fact the
    /// list holds, so no frame shows its end anywhere else.
    func testAListThatOpensAtItsEndKeepsItThroughEveryWriterOfAFirstAppearance() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (node, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollStart": "end"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView), end = { list.end(under: list.adjustedContentInset) }
        list.contentOffset.y = end()
        list.kept(under: list.adjustedContentInset)
        XCTAssertTrue(list.restsAtEnd)
        // The port grows, and its offset moves before its layout keeps the end: the move judges nothing
        list.frame.size.height += 38
        list.contentOffset.y -= 38
        list.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5, "the port grew")
        // A bar's inset
        list.contentInset.top += 82
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5, "the bar's inset")
        // Reach under the bar, keeping CSS scrollTop, then D14's writer
        node.setReach(UIEdgeInsets(top: 44, left: 0, bottom: 0, right: 0))
        list.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5, "reach")
        // A page band at its foot, as the composer's
        node.setReach(UIEdgeInsets(top: 0, left: 0, bottom: 69, right: 0))
        list.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5, "the page band")
        // A batch whose insets changed keeps the end, not the start it began with
        p.listHost.beginBatch(wireBatch([]))
        list.contentInset.bottom += 20
        p.listHost.endBatch()
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5, "the batch")
    }

    /// A reader who moved away from the end is not pulled back to it by a change of the port's geometry.
    func testAListAwayFromItsEndKeepsItsPlaceThroughAGeometryChange() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (_, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollStart": "end"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView), end = { list.end(under: list.adjustedContentInset) }
        list.contentOffset.y = end()
        list.kept(under: list.adjustedContentInset)
        // The reader's place, 100 points up, under the geometry it was kept in
        list.contentOffset.y = end() - 100
        XCTAssertFalse(list.restsAtEnd)
        list.contentInset.top += 82
        list.frame.size.height += 40
        list.layoutIfNeeded()
        XCTAssertNotEqual(list.contentOffset.y, end(), accuracy: 0.5)
        XCTAssertFalse(list.restsAtEnd)
    }

    /// A list at its end that the runner does not follow keeps the end of the content it rested at the end of when its
    /// content grows and a page band comes in one batch: the port follows no growth of its content itself.
    func testAListAtItsEndKeepsTheEndOfTheContentItRestedAtAsItGrowsInABatch() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (node, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollStart": "end"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView)
        list.contentOffset.y = list.end(under: list.adjustedContentInset)
        list.kept(under: list.adjustedContentInset)
        XCTAssertTrue(list.restsAtEnd)
        let footEdge = { list.contentOffset.y + list.bounds.height - list.adjustedContentInset.bottom }
        let edge = footEdge()
        // The body's `content` op, as the presenter applies it, then the band
        p.listHost.beginBatch(wireBatch([]))
        node.content.height += 500
        node.fitScroll()
        XCTAssertEqual(list.contentSize.height, 2500)
        reachBand(node, UIEdgeInsets(top: 0, left: 0, bottom: 69, right: 0))
        XCTAssertEqual(footEdge(), edge, accuracy: 0.5, "the band")
        p.listHost.endBatch()
        XCTAssertEqual(footEdge(), edge, accuracy: 0.5, "the batch")
        XCTAssertFalse(list.restsAtEnd, "the grown content's end is not where it rests")
    }

    /// A reader 30 points up is not taken for one at the end as the port shrinks and a writer raises its offset (reach
    /// going under a bar, its `scrollTop` kept) before a layout records the new geometry.
    func testAReaderAwayFromTheEndStaysAwayAsThePortShrinksUnderAWriter() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (_, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollStart": "end"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView), end = { list.end(under: list.adjustedContentInset) }
        list.contentOffset.y = end()
        list.kept(under: list.adjustedContentInset)
        list.contentOffset.y = end() - 30
        XCTAssertFalse(list.restsAtEnd)
        // The frame first, then the offset, as `reachScroll` writes them: 14 points past the end under the old geometry
        list.frame = list.frame.inset(by: UIEdgeInsets(top: 44, left: 0, bottom: 0, right: 0))
        list.contentOffset.y += 44
        list.layoutIfNeeded()
        XCTAssertFalse(list.restsAtEnd, "not taken for a reader at the end")
        XCTAssertEqual(end() - list.contentOffset.y, 30, accuracy: 0.5, "not pulled to the end")
    }

    /// A pooled scroll view goes to another list without the end it held or the geometry it kept, and judges the next
    /// list's end from that list's own geometry.
    func testARecycledScrollViewForgetsItsEndAndJudgesTheNextListsOwn() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (node, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollStart": "end"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView)
        list.contentOffset.y = list.end(under: list.adjustedContentInset)
        list.kept(under: list.adjustedContentInset)
        XCTAssertTrue(list.restsAtEnd)
        node.recycleScroll()
        XCTAssertNil(list.endContent)
        // The next list is shorter and its port taller, and its end is written before any layout: its first scroll
        // judges under that geometry
        list.frame.size.height += 100
        node.content.height = 1000
        node.fitScroll()
        list.contentOffset.y = list.end(under: list.adjustedContentInset)
        XCTAssertEqual(list.endContent, 1000)
    }

    /// A list that stops following its end keeps its offset through a geometry change, and the end it held goes with it.
    func testAListThatStopsFollowingItsEndKeepsItsOffsetThroughAGeometryChange() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (_, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollFollowEnd": "true"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView)
        list.contentOffset.y = list.end(under: list.adjustedContentInset)
        list.kept(under: list.adjustedContentInset)
        XCTAssertTrue(list.restsAtEnd)
        p.apply(wireBatch([["op": "props", "id": 1, "set": ["scrollFollowEnd": "false"]]]))
        let offset = list.contentOffset.y
        list.contentInset.bottom += 20
        list.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, offset, accuracy: 0.5)
        XCTAssertNil(list.endContent)
    }

    /// A list 50 points up whose content shrinks by 50 rests at its end with no scroll, and keeps it as a band comes.
    func testAListWhoseContentShrinksToItsOffsetKeepsItsEnd() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (node, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000], ["op": "props", "id": 1, "set": ["scrollFollowEnd": "true"]]]))
        let list = try XCTUnwrap(scroll as? ScrollView), end = { list.end(under: list.adjustedContentInset) }
        list.contentOffset.y = end()
        list.kept(under: list.adjustedContentInset)
        list.contentOffset.y = end() - 50
        XCTAssertFalse(list.restsAtEnd)
        node.content.height -= 50
        node.fitScroll()
        XCTAssertTrue(list.restsAtEnd, "the shrunk content's end is where it rests")
        node.setReach(UIEdgeInsets(top: 0, left: 0, bottom: 69, right: 0))
        list.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, end(), accuracy: 0.5)
    }

    /// A list at rest at its start keeps it as a bar's inset grows in a reaction a layout ran before.
    func testAListAtItsStartKeepsItThroughADeferredInsetReaction() throws {
        guard #available(iOS 17.4, *) else { throw XCTSkip("before iOS 17.4 nothing tells UIKit's scroll animation from rest") }
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 400, height: 900)
        defer { p.reset() }
        let (_, scroll) = try reachedList(in: p, axis: "y", reach: .zero)
        p.apply(wireBatch([["op": "content", "id": 1, "w": 300, "h": 2000]]))
        let list = try XCTUnwrap(scroll as? ScrollView)
        list.contentInset.top = 20
        list.contentOffset.y = -list.adjustedContentInset.top
        list.kept(under: list.adjustedContentInset)
        SafeAreaSteps.stepping {
            list.contentInset.top += 30
            list.layoutIfNeeded()
        }
        XCTAssertEqual(list.contentOffset.y, -list.adjustedContentInset.top, accuracy: 0.5, "it stays at its start under the grown bar")
    }

    /// Fixed-region coverage in a top-reached windowed list reads `laidOutContentBox().minY` so lead and trail
    /// spans stay in zero-origin scroll coordinates (LLP 1123 D13, D14).
    func testFixedSpansUseScrollContentCoordinatesUnderTopReach() throws {
        let p = Presenter()
        p.viewport.frame = CGRect(x: 0, y: 0, width: 300, height: 400)
        defer { p.reset() }
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 1, "scrollSequence": 0, "count": 10,
                "totalExtent": 1000, "rows": [],
                "fixed": [["view": 10, "roots": [2], "epoch": 1, "size": 300.0],
                          ["view": 11, "roots": [], "epoch": 1, "size": 0.0]],
                "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": ["overflow_y": "scroll", "padding_top": 20]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 60.0, "w": 300.0, "h": 200.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 20.0, "w": 300.0, "h": 300.0],
            contentOp(1, 300, 200, padding: [20, 0, 0, 0]),
            ["op": "content", "id": 1, "w": 300.0, "h": 1020.0],
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        reachBand(node, UIEdgeInsets(top: 60, left: 0, bottom: 0, right: 0))
        XCTAssertEqual(node.laidOutOrigin.y, 60, accuracy: 0.5, "top reach shifts laidOutOrigin.y by 60")
        // Re-commit snapshot with `laidOutOrigin.y == 60` so `CollectionRecords` builds fixed spans from
        // `laidOutContentBox().minY` (20), giving lead span 20...320.
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 2, "scrollSequence": 0, "count": 10,
                "totalExtent": 1000, "rows": [],
                "fixed": [["view": 10, "roots": [2], "epoch": 1, "size": 300.0],
                          ["view": 11, "roots": [], "epoch": 1, "size": 0.0]],
                "correction": NSNull()]]],
        ]))
        scroll.contentOffset.y = 60 // port = 60...320, covered by 20...320
        XCTAssertTrue(p.listHost.covers(1), "lead fixed span covers port 60...320")
        scroll.contentOffset.y = 80 // port = 80...340, past lead end 320 (would wrongly read covered if shifted to 80...380)
        XCTAssertFalse(p.listHost.covers(1), "lead fixed span ends at 320 rather than being shifted by laidOutOrigin.y")

        // Trail fixed span of 300 in 1000 extent spans (20 + 700)...(20 + 1000) = 720...1020.
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "revision": 3, "scrollSequence": 0, "count": 10,
                "totalExtent": 1000, "rows": [],
                "fixed": [["view": 10, "roots": [], "epoch": 1, "size": 0.0],
                          ["view": 11, "roots": [2], "epoch": 1, "size": 300.0]],
                "correction": NSNull()]]],
        ]))
        scroll.contentOffset.y = 720 // port = 720...980, covered by 720...1020 (would miss 720...780 if shifted to 780...1080)
        XCTAssertTrue(p.listHost.covers(1), "trail fixed span covers port 720...980 without laidOutOrigin.y shift")
        scroll.contentOffset.y = 700 // port = 700...960, starts before trail 720
        XCTAssertFalse(p.listHost.covers(1), "trail fixed span begins at 720")
    }

    /// `node`'s reach into a band `reach` deep, with the inset D14's writer gives it for that band (LLP 1123 D13, D14):
    /// the scroll view's frame grows into the band. Outside a batch its CSS `scrollTop` is kept, as the writer keeps it;
    /// inside one (`inBatch`) the list's batch keeps its place as it ends (`keepStart`).
    private func reachBand(_ node: NodeView, _ reach: UIEdgeInsets, inBatch: Bool = false) {
        guard let sv = node.scrollView else { return XCTFail("the list has a scroll view") }
        let old = node.reach
        node.setReach(reach)
        sv.contentInset.top += reach.top - old.top
        sv.contentInset.bottom += reach.bottom - old.bottom
        if !inBatch { sv.contentOffset.y -= reach.top - old.top }
    }

    /// A list in a 300 by 200 box, `axis` "x" for a row list, given `reach` and the insets and offset D14's writer
    /// gives it for that reach, its content back where layout put it.
    private func reachedList(in p: Presenter, axis: String, reach: UIEdgeInsets) throws -> (NodeView, UIScrollView) {
        let row = axis == "x" ? (w: 100.0, h: 200.0) : (w: 300.0, h: 50.0)
        p.apply(wireBatch([
            ["op": "collections", "items": [["view": 1, "axis": axis, "revision": 1, "scrollSequence": 0, "count": 20,
                "totalExtent": 2000, "rows": [["view": 2, "root": 2, "epoch": 1]], "correction": NSNull()]]],
            ["op": "create", "id": 1, "kind": "list", "style": axis == "x" ? ["overflow_x": "scroll"] : ["overflow_y": "scroll"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 50, "y": 50, "w": 300, "h": 200],
            ["op": "frame", "id": 2, "x": 0, "y": 0, "w": row.w, "h": row.h],
            ["op": "content", "id": 1, "w": row.w, "h": row.h]
        ]))
        let node = try XCTUnwrap(p.views[1]), scroll = try XCTUnwrap(node.scroll)
        XCTAssertEqual(p.listHost.entries[1]?.snapshot.horizontal, axis == "x")
        node.setReach(reach)
        XCTAssertEqual(scroll.frame.width, 300 + reach.left + reach.right)
        scroll.contentInset = reach
        scroll.contentOffset = CGPoint(x: -reach.left, y: -reach.top)
        return (node, scroll)
    }
}
#endif
