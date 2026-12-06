#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation
@testable import ExactGroupedLists

/// LLP 1123 D13, D14: a search's results list runs under the bars above and below the results to their view's edges, as
/// a UIKit search results controller's list does, so the bars' glass and scroll edge effect have rows under them, while
/// its insets keep its first and last rows clear of the bars and the keys. As the keys go down, or the results' area
/// changes size as in a fold, it stays drawn to those edges, and only its insets follow.
extension SearchLevelsIOSTests {
    /// The results are a D2 owner with their ordinary band, whose content root clears the bars and whose list reaches
    /// back under them, D14's writer insetting it for the keys and the field (LLP 1123, "Paired search").
    func testTheResultsListRunsUnderTheBarsAndOnlyItsInsetsFollowTheKeysAndTheArea() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(fullScreen: true)
        let window = try XCTUnwrap(window)
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        if let keys = KeyboardSampleIOS.existing(in: window)?.sample, !keys.frame.intersects(window.bounds) {
            throw XCTSkip("the simulator laid the keyboard out at \(keys.frame), outside this window \(window.bounds); run this class alone")
        }
        let results = try XCTUnwrap(fixture.search.results)
        let view = try XCTUnwrap(results.view)
        let list = try XCTUnwrap(try fixture.node("results-list").scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        func rows() -> [CGRect] { list.subviews.filter { $0 is UICollectionViewCell && !$0.isHidden }.map(screen).sorted { $0.minY < $1.minY } }
        func check(_ moment: String, keys: Bool, file: StaticString = #filePath, line: UInt = #line) throws {
            let area = screen(view), facts = "\(moment): list \(screen(list)), area \(area), safe area \(view.safeAreaInsets), "
                + "insets \(list.adjustedContentInset). \(fixture.searchFacts)"
            XCTAssertEqual(screen(list).minY, area.minY, accuracy: 0.5, "drawn from the results' top, under the bars. \(facts)", file: file, line: line)
            let block = try XCTUnwrap(results.block)
            XCTAssertEqual(block.view.convert(block.block, to: window).maxY, area.maxY, accuracy: 1, "the results run to their foot. \(facts)", file: file, line: line)
            list.setContentOffset(CGPoint(x: list.contentOffset.x, y: -list.adjustedContentInset.top), animated: false)
            list.layoutIfNeeded()
            let first = try XCTUnwrap(rows().first, facts, file: file, line: line)
            XCTAssertGreaterThanOrEqual(first.minY, area.minY + view.safeAreaInsets.top - 0.5, "the first row rests below the bars. \(facts)", file: file, line: line)
            guard keys else { return }
            let end = max(-list.adjustedContentInset.top, list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height)
            list.setContentOffset(CGPoint(x: list.contentOffset.x, y: end), animated: false)
            list.layoutIfNeeded()
            let last = try XCTUnwrap(rows().last, facts, file: file, line: line), top = try XCTUnwrap(fixture.session.presenter.keyboardTop)
            XCTAssertLessThanOrEqual(last.maxY, top + 1, "the last row ends above the keys at \(top). \(facts)", file: file, line: line)
        }
        try check("with the keys up", keys: true)

        // The area shrinks and grows back, as a fold changes it, while the keys stay up
        let full = window.frame
        for height in [full.height - 60, full.height] {
            window.frame.size.height = height
            window.rootViewController?.view.subviews.first?.frame = window.bounds
            fixture.settle("the results fit an area \(height) tall")
            try check("in an area \(height) tall", keys: true)
        }

        // The keys going down change the list's insets, never where it is drawn, at any frame
        let drawn = list.layer.presentation()?.frame ?? list.frame
        var moved: Set<String> = []
        let sampler = Timer(timeInterval: 1.0 / 120, repeats: true) { _ in
            let frame = list.layer.presentation()?.frame ?? list.frame
            if frame != drawn { moved.insert("\(frame)") }
        }
        RunLoop.main.add(sampler, forMode: .common)
        let hidden = expectation(forNotification: UIResponder.keyboardDidHideNotification, object: nil)
        XCTAssertTrue(fixture.search.bindEditor().resignFirstResponder())
        wait(for: [hidden], timeout: 15)
        fixture.settle("the keys are down")
        sampler.invalidate()
        XCTAssertEqual(moved, [], "the list keeps its frame \(drawn) as the keys go down")
        try check("with the keys down", keys: false)
    }

    /// The route that holds a paired search keeps its own list at its foot while the results show, as with none: UIKit's
    /// results controller holds the results' root out of the route, so the route's list still runs to the route's foot
    /// under the bottom band, the band its inset, and under `resizes-visual` the keys going down change that inset, never
    /// its frame.
    func testAPairedSearchsRouteKeepsItsListAtItsFootWhileTheResultsShow() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let route = fixture.list, books = try fixture.node("books"), list = try XCTUnwrap(books.scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        func check(_ moment: String, file: StaticString = #filePath, line: UInt = #line) {
            let foot = screen(route.view).maxY, facts = "\(moment): list \(screen(list)), route \(screen(route.view)), route safe area "
                + "\(route.view.safeAreaInsets), insets \(list.adjustedContentInset), edge scroller \(route.edgeScroll?.props["testId"] ?? "none"), "
                + "books box \(screen(books)), route node \(screen(route.node)) padding \(String(describing: route.node.kernelPadding)) content box \(route.node.contentBox()), "
                + "cover \(String(describing: fixture.host.covers[route.node.id])), books cover \(String(describing: fixture.host.covers[books.id])), "
                + "policy \(fixture.session.presenter.keyboardPolicy). \(fixture.searchFacts)"
            XCTAssertTrue(route.edgeScroll === books, "the route's list takes its foot. \(facts)", file: file, line: line)
            XCTAssertEqual(screen(list).maxY, foot, accuracy: 0.5, "the route's list runs to its foot. \(facts)", file: file, line: line)
            XCTAssertGreaterThanOrEqual(list.adjustedContentInset.bottom, route.view.safeAreaInsets.bottom - 0.5, "the band is its inset. \(facts)", file: file, line: line)
        }
        check("before the search")
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        XCTAssertTrue(try XCTUnwrap(fixture.search.results).visible, "the results show. \(fixture.searchFacts)")
        check("with the results and the keys up")

        let drawn = list.layer.presentation()?.frame ?? list.frame
        var moved: Set<String> = []
        let sampler = Timer(timeInterval: 1.0 / 120, repeats: true) { _ in
            let frame = list.layer.presentation()?.frame ?? list.frame
            if frame != drawn { moved.insert("\(frame)") }
        }
        RunLoop.main.add(sampler, forMode: .common)
        let hidden = expectation(forNotification: UIResponder.keyboardDidHideNotification, object: nil)
        XCTAssertTrue(fixture.search.bindEditor().resignFirstResponder())
        wait(for: [hidden], timeout: 15)
        fixture.settle("the keys are down")
        sampler.invalidate()
        XCTAssertEqual(moved, [], "the route's list keeps its frame \(drawn) as the keys go down")
        check("with the results and the keys down")
    }

    /// The visible fallback list, the route's own list while a paired search's results hide,
    /// takes the paired search rule (LLP 1123, "Paired search"): the route keeps its size, so its list still runs to
    /// the route's foot, and the list's inset, not its frame, clears the keys and the field.
    func testTheFallbackListRunsToItsFootAndItsInsetClearsTheKeys() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let route = fixture.list, list = try XCTUnwrap(try fixture.node("books").scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys are up over the list")
        XCTAssertNotEqual(fixture.search.results?.visible, true, "no query shows no results. \(fixture.searchFacts)")
        let top = try XCTUnwrap(fixture.session.presenter.keyboardTop)
        waitFor("the list runs to the route's foot and its inset clears the keys", facts: {
            "list \(screen(list)), route \(screen(route.view)), inset \(list.adjustedContentInset), keys at \(top). \(fixture.searchFacts)"
        }) {
            abs(screen(list).maxY - screen(route.view).maxY) < 0.5 && screen(list).maxY - list.adjustedContentInset.bottom <= top + 0.5
        }
    }

    /// Focusing a search field that kept its query brings its results back as they were, without animating their rows,
    /// as UIKit fades a search's results in (LLP 1127.000 D2): at each display frame until the keys are up and the list
    /// rests, each row and each view UIKit lays out in it (its background, its content) is drawn where it is laid out,
    /// never on its way from where an earlier layout put it, and the list and its rows end as wide and as far in as they were.
    func testAKeptQuerysResultsComeBackWithoutAnimatingTheirRows() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        let list = try XCTUnwrap(try fixture.node("results-list").scrollView)
        func sides(_ view: UIView) -> [CGFloat] { let r = view.convert(view.bounds, to: window); return [r.minX, r.width] }
        func rowSides() -> Set<[CGFloat]> { Set(list.subviews.filter { $0 is UICollectionViewCell && !$0.isHidden }.map(sides)) }
        let before = (list: sides(list), rows: rowSides())
        fixture.search.controller.isActive = false
        fixture.settle("the search closes with its query kept")
        XCTAssertEqual(try fixture.value(), "Fuji", "the query stays. \(fixture.searchFacts)")
        func presented(_ view: UIView) -> CGRect {
            guard let p = view.layer.presentation(), let w = window.layer.presentation() else { return view.convert(view.bounds, to: window) }
            return p.convert(p.bounds, to: w)
        }
        func differ(_ a: CGRect, _ b: CGRect) -> Bool {
            abs(a.minX - b.minX) > 0.5 || abs(a.minY - b.minY) > 0.5 || abs(a.width - b.width) > 0.5 || abs(a.height - b.height) > 0.5
        }
        // Each display frame from the focus until the keys are up and the shown results have not moved for ten frames:
        // each row, its content view and the other views UIKit lays out in it and in them, drawn against laid out
        var rows = 0, contents = 0, others = 0, still = 0, keysUp = false, moving: [String] = [], parts: [String] = []
        var lastRows: [CGRect] = []
        let up = NotificationCenter.default.addObserver(forName: UIResponder.keyboardDidShowNotification, object: nil, queue: .main) { _ in keysUp = true }
        defer { NotificationCenter.default.removeObserver(up) }
        let start = CACurrentMediaTime()
        let sampler = EachFrame {
            let at = String(format: "%.3f", CACurrentMediaTime() - start)
            var animating = list.layer.animationKeys() != nil, shownRows: [CGRect] = []
            for case let cell as UICollectionViewCell in list.subviews where !cell.isHidden && cell.window != nil {
                rows += 1
                let shown = presented(cell), laid = cell.convert(cell.bounds, to: window)
                shownRows.append(laid)
                if differ(shown, laid) { moving.append("\(at) row \(Int(laid.minY)) drawn \(shown) laid \(laid)") }
                animating = animating || cell.layer.animationKeys() != nil
                for part in cell.subviews + cell.subviews.flatMap(\.subviews) {
                    // A part not yet committed has no presentation; it is compared from its first commit on
                    guard let shown = part.layer.presentation()?.frame else { continue }
                    if part === cell.contentView { contents += 1 } else { others += 1 }
                    animating = animating || part.layer.animationKeys() != nil
                    if differ(shown, part.frame) { parts.append("\(at) row \(Int(laid.minY)) \(part === cell.contentView ? "content" : String(describing: type(of: part))) drawn \(shown) laid \(part.frame)") }
                }
            }
            let rests = keysUp && !animating && !shownRows.isEmpty && fixture.search.results?.visible == true && !fixture.agent.nativeInFlight()
                && shownRows == lastRows
            still = rests ? still + 1 : 0
            lastRows = shownRows
        }
        XCTAssertTrue(fixture.search.bindEditor().becomeFirstResponder())
        waitFor("the keys are up and the shown results rest for ten frames", cap: 10) { still >= 10 }
        sampler.stop()
        XCTAssertGreaterThan(rows, 0, "rows were sampled. \(fixture.searchFacts)")
        XCTAssertGreaterThan(contents, rows / 2, "the rows' content views were compared as drawn")
        XCTAssertGreaterThan(others, 0, "the rows' backgrounds were compared as drawn")
        XCTAssertEqual(moving.count, 0, "rows drawn on their way at \(moving.count) of \(rows) samples: " + moving.prefix(12).joined(separator: "; "))
        XCTAssertEqual(parts.count, 0, "rows' backgrounds and contents drawn on their way at \(parts.count) samples: " + parts.prefix(6).joined(separator: "; "))
        XCTAssertEqual(sides(list), before.list, "the list comes back across the width it had")
        XCTAssertEqual(rowSides(), before.rows, "the rows come back as wide and as far in as they were")
    }

    /// Focusing again a search field that kept its query moves the rows of the route's own list once, to where they
    /// rest: at each display frame until the keys are up and the rows rest, a row never goes back the way it came, and
    /// once it has stopped (a frame's step of half a point or less) it does not jump on (a step of more than 2 points,
    /// which a frame the display skipped at the end of an ease does not reach); a fresh layout then leaves it there. Unfolded on the iPhone Duo the rows once rose partway with the field, stopped and then jumped the rest
    /// at the layout after UIKit's animation. The route keeps the keys out of its layout, as a UIKit sidebar's list keeps
    /// its frame under them.
    func testAKeptQuerysFocusMovesTheRoutesRowsOnceToWhereTheyRest() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/keys-over-sidebar")
        let window = try XCTUnwrap(window)
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        fixture.search.controller.isActive = false
        fixture.settle("the search closes with its query kept")
        XCTAssertEqual(try fixture.value(), "Fuji", "the query stays. \(fixture.searchFacts)")
        let collection = try XCTUnwrap(try fixture.node("books").scrollView as? UICollectionView, "the route's list is a grouped list")
        func presented(_ view: UIView) -> CGRect {
            guard let p = view.layer.presentation(), let w = window.layer.presentation() else { return view.convert(view.bounds, to: window) }
            return p.convert(p.bounds, to: w)
        }
        // Each row's top on screen as drawn, keyed by its index path
        func tops() -> [IndexPath: CGFloat] {
            Dictionary(collection.indexPathsForVisibleItems.compactMap { path in collection.cellForItem(at: path).map { (path, presented($0).minY) } }) { a, _ in a }
        }
        // Each display frame from the focus until the keys are up and the rows have not moved for ten frames
        var samples: [(at: String, tops: [IndexPath: CGFloat])] = [], still = 0, keysUp = false
        let up = NotificationCenter.default.addObserver(forName: UIResponder.keyboardDidShowNotification, object: nil, queue: .main) { _ in keysUp = true }
        defer { NotificationCenter.default.removeObserver(up) }
        let start = CACurrentMediaTime()
        let sampler = EachFrame {
            let now = tops()
            still = keysUp && !now.isEmpty && !fixture.agent.nativeInFlight() && now == samples.last?.tops ? still + 1 : 0
            samples.append((String(format: "%.3f", CACurrentMediaTime() - start), now))
        }
        XCTAssertTrue(fixture.search.bindEditor().becomeFirstResponder())
        waitFor("the keys are up and the route's rows rest for ten frames", cap: 10) { still >= 10 }
        sampler.stop()
        let rest = try XCTUnwrap(samples.last).tops
        XCTAssertFalse(rest.isEmpty, "the route's rows were sampled. \(fixture.searchFacts)")

        var again: [String] = [], reversals: [String] = [], direction: [IndexPath: CGFloat] = [:], stopped: Set<IndexPath> = []
        for (before, after) in zip(samples, samples.dropFirst()) {
            for (path, top) in after.tops {
                guard let was = before.tops[path] else { continue }
                let step = top - was
                guard abs(step) > 0.5 else {
                    if direction[path] != nil { stopped.insert(path) }
                    continue
                }
                if stopped.contains(path), abs(step) > 2 { again.append("\(after.at) row \(path.item) \(was) to \(top)") }
                if let way = direction[path], way * step < 0 { reversals.append("\(after.at) row \(path.item) \(was) to \(top)") }
                direction[path] = step
            }
        }
        let moved = rest.compactMap { path, top in samples.first?.tops[path].map { abs(top - $0) } }.max() ?? 0
        let facts = "moved up to \(moved) points over \(samples.count) frames. \(fixture.searchFacts)"
        XCTAssertEqual(again, [], "rows moved again after they had stopped. \(facts)")
        XCTAssertEqual(reversals, [], "rows went back the way they came. \(facts)")

        window.setNeedsLayout()
        window.layoutIfNeeded()
        fixture.settle("a fresh layout")
        let after = tops()
        for (path, top) in rest {
            guard let now = after[path] else { continue }
            XCTAssertEqual(now, top, accuracy: 0.5, "row \(path.item) stays where it rested. \(facts)")
        }
    }

    /// Results in the detail column clear the search field UIKit carries above the keys from the sidebar's bar: UIKit
    /// fits that field into the safe area of the sidebar's own views, not the detail's, so the results' list takes it
    /// into its inset, and its last row ends above the field.
    func testDetailResultsClearTheSearchFieldAboveTheKeys() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        if let keys = KeyboardSampleIOS.existing(in: window)?.sample, !keys.frame.intersects(window.bounds) {
            throw XCTSkip("the simulator laid the keyboard out at \(keys.frame), outside this window \(window.bounds); run this class alone")
        }
        let results = try XCTUnwrap(fixture.search.results)
        XCTAssertTrue(results.parent === fixture.split.detail, fixture.searchFacts)
        let list = try XCTUnwrap(try fixture.node("results-list").scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        let insets = list.adjustedContentInset
        list.setContentOffset(CGPoint(x: list.contentOffset.x, y: max(-insets.top, list.contentSize.height + insets.bottom - list.bounds.height)), animated: false)
        list.layoutIfNeeded()
        let row = try XCTUnwrap(list.subviews.filter { $0 is UICollectionViewCell && !$0.isHidden }.map(screen).max { $0.maxY < $1.maxY })
        let field = fixture.search.bindEditor(), drawn = screen(field)
        let chain = sequence(first: field as UIView, next: \.superview).prefix(8).map { "\(type(of: $0)) \(screen($0))" }.joined(separator: " < ")
        let facts = "last row \(row), field \(drawn), keys top \(String(describing: fixture.session.presenter.keyboardTop)), list \(screen(list)) "
            + "insets \(list.adjustedContentInset), field's views \(chain)"
        XCTAssertTrue(drawn.minX < row.maxX && drawn.maxX > row.minX, "the field lies over the results' column. \(facts)")
        XCTAssertLessThanOrEqual(row.maxY, drawn.minY + 0.5, "the last row ends above the field. \(facts)")
    }

    /// The results' inset follows the field UIKit floats above the keys wherever UIKit moves it. Back from the background
    /// on an open iPhone Duo, UIKit first shows the field as wide as the sidebar and reaching past the keys' top, as it
    /// laid it out for the system's snapshots, then lifts and widens it above the keys on an animation of its own, with
    /// no layout of the session's views. No test can send its app to the background, so this one moves the view that
    /// holds the field as UIKit does: reaching past the keys' top, the field is not one the results clear, and above the
    /// keys at its full width it is again.
    func testDetailResultsFollowTheFieldAboveTheKeysWhereverUIKitMovesIt() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        guard let keys = KeyboardSampleIOS.existing(in: window)?.sample, keys.frame.intersects(window.bounds) else {
            throw XCTSkip("the simulator laid the keyboard out outside this window \(window.bounds); run this class alone")
        }
        let field = fixture.search.bindEditor(), holder = try XCTUnwrap(field.superview)
        let list = try XCTUnwrap(try fixture.node("results-list").scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        let wide = holder.frame, port = screen(list), sidebar = screen(try XCTUnwrap(fixture.split.list.viewIfLoaded))
        // The edge the results' rows scroll under at the bottom, on screen
        func edge() -> CGFloat { port.maxY - list.adjustedContentInset.bottom }
        func facts() -> String { "field \(screen(field)), list \(port) insets \(list.adjustedContentInset), keys \(keys.frame)" }
        XCTAssertLessThanOrEqual(edge(), screen(field).minY + 0.5, "the results clear the field. \(facts())")

        let lower = keys.frame.minY - field.bounds.height + 3 - screen(field).minY
        holder.frame = CGRect(x: wide.minX, y: wide.minY + lower, width: sidebar.width - 40, height: wide.height)
        waitFor("the results take only the keys with the field reaching past their top", cap: 5, facts: facts) {
            screen(field).maxY > keys.frame.minY + 1 && abs(edge() - keys.frame.minY) < 0.5
        }
        holder.frame = wide
        waitFor("the results clear the field above the keys again", cap: 5, facts: facts) {
            screen(field).maxY <= keys.frame.minY && edge() <= screen(field).minY + 0.5
        }
    }

    /// On the folded iPhone Duo the list a search covers keeps its rows as the search opens and closes: the results
    /// cover it and go, and its rows are drawn as they were, never laid out at another width or moving while the results
    /// fade.
    func testAFoldedListKeepsItsRowsAsItsSearchOpensAndCloses() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search and its keyboard in a window scene") }
        let fixture = try boot(fullScreen: true)
        try fixture.navigate("/visual")
        let window = try XCTUnwrap(window)
        let list = try XCTUnwrap(try fixture.node("books").scrollView)
        func screen(_ v: UIView) -> CGRect { v.convert(v.bounds, to: window) }
        func rows() -> [CGRect] { list.subviews.filter { $0 is UICollectionViewCell && !$0.isHidden }.map(screen).sorted { $0.minY < $1.minY } }
        func facts(_ moment: String) -> String {
            "\(moment): rows \(rows().map { "\(Int($0.minX))..\(Int($0.maxX))@\(Int($0.minY))" }), list \(screen(list)), list safe area \(list.safeAreaInsets), "
                + "route safe area \(fixture.list.view.safeAreaInsets), window \(window.bounds), traits \(window.traitCollection.horizontalSizeClass.rawValue)"
        }
        let before = rows(), atRest = facts("before")
        let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
        try fixture.openQuery("Fuji")
        wait(for: [shown], timeout: 15)
        fixture.settle("the keys and the results are in place")
        let during = facts("during")
        func presented(_ view: UIView) -> CGRect {
            guard let p = view.layer.presentation(), let w = window.layer.presentation() else { return screen(view) }
            return p.convert(p.bounds, to: w)
        }
        var moving: [String] = []
        let start = CACurrentMediaTime()
        let sampler = Timer(timeInterval: 1.0 / 120, repeats: true) { _ in
            for cell in list.subviews where cell is UICollectionViewCell && !cell.isHidden && cell.window != nil {
                let drawn = presented(cell), laid = screen(cell)
                if abs(drawn.minX - laid.minX) > 0.5 || abs(drawn.width - laid.width) > 0.5 || abs(drawn.minY - laid.minY) > 0.5 {
                    moving.append(String(format: "%.3f", CACurrentMediaTime() - start) + " drawn \(drawn) laid \(laid)")
                }
            }
        }
        RunLoop.main.add(sampler, forMode: .common)
        fixture.search.controller.isActive = false
        fixture.settle("the search closes")
        RunLoop.main.run(until: Date().addingTimeInterval(0.8))
        sampler.invalidate()
        let after = facts("after")
        XCTAssertEqual(rows().map(\.width), before.map(\.width), "the rows keep their width. \(atRest) | \(during) | \(after)")
        XCTAssertEqual(moving.count, 0, "rows drawn on their way at \(moving.count) samples: " + moving.prefix(3).joined(separator: "; ") + " | \(atRest) | \(during) | \(after)")
    }

    /// Closing compact search (for example on a folded iPhone Duo cover screen where UIKit briefly widens the vertical
    /// bar's safe area during search dismissal) never re-measures or animates the route's list rows to a different
    /// width: neither the leaf keyboard guide nor a transient safe-area callback lays out the split or route mid-close.
    func testClosingCompactSearchKeepsTheRoutesRowsAtTheirWidth() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else {
            throw missing("scene", "UIKit presents search and its keyboard in a window scene")
        }
        guard #available(iOS 26.0, *) else { throw XCTSkip("integrated search is available from iOS 26") }
        guard ProcessInfo.processInfo.environment["EXACT_TOUCH_PORT"] != nil else {
            throw missing("touch", "build.mjs --test --ios starts the XCTest touch runner")
        }
        try closingCompactSearchKeepsRowWidth(queries: ["", "Fuji"])
    }

    @available(iOS 26.0, *)
    private func closingCompactSearchKeepsRowWidth(queries: [String]) throws {
        let fixture = try boot(fullScreen: true)
        let sceneWindow = try XCTUnwrap(window)
        let scene = try XCTUnwrap(sceneWindow.windowScene)
        try fixture.navigate("/cover-search")
        try fixture.navigate("/keys-over-sidebar")
        fixture.settle("the compact home route is settled")

        let books = try fixture.node("books")
        let collection = try XCTUnwrap(books.scrollView as? UICollectionView, "the route's list is a grouped list")
        let searchNode = try fixture.node("search")
        let resting = try XCTUnwrap(collection.visibleCells.sorted { $0.frame.minY < $1.frame.minY }.first).frame.width
        XCTAssertGreaterThan(resting, 0, "rows have a laid-out width before search opens")

        let touch = try TouchRunner(self)
        defer { touch.connection.cancel() }
        func closeButtonFrame() throws -> CGRect? {
            let elements = (try touch.ask(["op": "tree"])["elements"] as? [[String: Any]]) ?? []
            return elements.first {
                ["Button", "ToolbarButton"].contains($0["type"] as? String ?? "")
                    && ["close", "cancel"].contains(($0["label"] as? String ?? "").lowercased())
                    && $0["enabled"] as? Bool == true
            }.flatMap { el -> CGRect? in
                guard let f = el["frame"] as? [Double], f.count == 4 else { return nil }
                return CGRect(x: f[0], y: f[1], width: f[2], height: f[3])
            }
        }

        for query in queries {
            let shown = expectation(forNotification: UIResponder.keyboardDidShowNotification, object: nil)
            XCTAssertNil(fixture.agent.tap(["id": Int(searchNode.id)])["error"], fixture.searchFacts)
            wait(for: [shown], timeout: 15)
            waitFor("search opens", facts: { fixture.searchFacts }) { fixture.search.controller.isActive }
            fixture.settle("search is open")
            if !query.isEmpty {
                XCTAssertNil(fixture.agent.type(["id": Int(searchNode.id), "text": query])["error"], fixture.searchFacts)
                fixture.settle("query is delivered")
            }

            var samples = 0, still = 0, keysDown = false
            var deviations: [String] = []
            let down = NotificationCenter.default.addObserver(forName: UIResponder.keyboardDidHideNotification, object: nil, queue: .main) { _ in keysDown = true }
            defer { NotificationCenter.default.removeObserver(down) }
            let start = CACurrentMediaTime()
            let sampler = EachFrame {
                let at = String(format: "%.3f", CACurrentMediaTime() - start)
                var animating = false
                for cell in collection.visibleCells where !cell.isHidden && cell.window != nil {
                    samples += 1
                    let laid = cell.frame.width
                    let shownWidth = cell.layer.presentation()?.frame.width ?? laid
                    if abs(laid - resting) > 0.5 || abs(shownWidth - resting) > 0.5 {
                        deviations.append("\(at) laid \(String(format: "%.1f", laid)) drawn \(String(format: "%.1f", shownWidth)) rest \(String(format: "%.1f", resting)) anim \(cell.layer.animationKeys() ?? [])")
                    }
                    animating = animating || cell.layer.animationKeys() != nil
                }
                let rests = keysDown && !fixture.search.controller.isActive && !animating && !fixture.agent.nativeInFlight()
                still = rests ? still + 1 : 0
            }
            if let btn = try closeButtonFrame() {
                let point = scene.coordinateSpace.convert(CGPoint(x: btn.midX, y: btn.midY), from: sceneWindow.screen.coordinateSpace)
                var request = try TouchRunner.aim(point, in: sceneWindow)
                request["op"] = "tap"
                XCTAssertEqual(try touch.ask(request)["done"] as? Bool, true, "tapping native Close button \(btn)")
            } else {
                fixture.search.controller.isActive = false
            }
            waitFor("search closes and rows rest for ten frames", cap: 10, facts: { fixture.searchFacts }) { still >= 10 }
            sampler.stop()

            XCTAssertGreaterThan(samples, 0, "rows were sampled during search close (query='\(query)')")
            XCTAssertEqual(deviations, [], "rows changed width while closing search (query='\(query)'): " + deviations.prefix(10).joined(separator: "; "))
        }
    }
}

/// Runs `body` on each display frame until `stop`, which ends the display link's hold on it.
private final class EachFrame: NSObject {
    private let body: () -> Void
    private var link: CADisplayLink?
    init(_ body: @escaping () -> Void) {
        self.body = body
        super.init()
        link = CADisplayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
    }
    @objc private func tick() { body() }
    func stop() { link?.invalidate(); link = nil }
}
#endif
