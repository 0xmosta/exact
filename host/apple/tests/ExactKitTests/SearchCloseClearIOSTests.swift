#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// Minimized-bar clear edits and big-X close races for paired header search (LLP 1127.000 D2–D4).
extension SearchLevelsIOSTests {
    /// Replays UIKit's measured clear-button sequence on a closed bar whose previous close kept its text:
    /// `textFieldShouldClear` -> `updateSearchResults` -> `textDidChange("")` (while `isActive == false`) ->
    /// `updateSearchResults` -> `textDidBeginEditing` -> `willPresent` -> `didPresent`.
    private func clearMinimizedBar(_ fixture: Fixture) {
        let search = fixture.search, controller = search.controller, bar = controller.searchBar
        let editor = search.bindEditor()
        XCTAssertFalse(controller.isActive, fixture.searchFacts)
        XCTAssertTrue(search.textFieldShouldClear(editor))
        bar.text = ""
        search.updateSearchResults(for: controller)
        search.searchBar(bar, textDidChange: "")
        search.updateSearchResults(for: controller)
        search.searchBarTextDidBeginEditing(bar)
        controller.isActive = true
        fixture.settle("the minimized clear opens an empty search")
    }

    func testMinimizedDetailSearchClearDeliversEmptyInputAndHidesResults() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/book/a")
        let book = try XCTUnwrap(fixture.split.detail.topViewController as? RouteController)
        let results = try XCTUnwrap(fixture.search.results)
        try fixture.openQuery("Fuji")
        XCTAssertTrue(fixture.split.detail.topViewController === results, fixture.searchFacts)
        XCTAssertTrue(results.visible, fixture.searchFacts)

        fixture.search.searchBarCancelButtonClicked(fixture.search.controller.searchBar)
        fixture.settle("the prevented close minimizes the bar with its query")
        XCTAssertFalse(fixture.search.controller.isActive)
        XCTAssertEqual(fixture.search.controller.searchBar.text, "Fuji")
        XCTAssertEqual(try fixture.value(), "Fuji")
        XCTAssertEqual(fixture.count("cancelCount"), 1)
        XCTAssertTrue(fixture.split.detail.topViewController === book, fixture.searchFacts)
        XCTAssertFalse(results.visible, fixture.searchFacts)

        clearMinimizedBar(fixture)
        XCTAssertTrue(fixture.search.controller.isActive, fixture.searchFacts)
        XCTAssertEqual(fixture.search.controller.searchBar.text, "")
        XCTAssertEqual(try fixture.value(), "")
        XCTAssertEqual(fixture.count("emptyEdits"), 1)
        XCTAssertFalse(results.visible, "clearing the minimized bar hides stale results: \(fixture.searchFacts)")
        XCTAssertTrue(fixture.split.detail.topViewController === book, "detail stays visible instead of stale results: \(fixture.searchFacts)")
    }

    func testMinimizedListLocalSearchClearDeliversEmptyInput() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a window scene") }
        let fixture = try boot(regular: true, detailSearch: false)
        let search = fixture.search, bar = search.controller.searchBar
        let results = try XCTUnwrap(search.results)
        try fixture.openQuery("Fuji")
        XCTAssertTrue(results.visible, fixture.searchFacts)

        search.searchBarCancelButtonClicked(bar)
        fixture.settle("the prevented close keeps the text in the closed bar")
        XCTAssertFalse(search.controller.isActive)
        XCTAssertEqual(bar.text, "Fuji")

        // Move-time bar resets while `ownerMoving` are filtered for list-local paired search too
        fixture.split.searchState.beginOwnerMove()
        search.searchBar(bar, textDidChange: "")
        XCTAssertEqual(try fixture.value(), "Fuji", "ownerMoving filters move-time bar resets on list-local paired search")
        XCTAssertEqual(fixture.count("emptyEdits"), 0)
        fixture.split.searchState.ownerMoving = false

        clearMinimizedBar(fixture)
        XCTAssertTrue(search.controller.isActive, fixture.searchFacts)
        XCTAssertEqual(bar.text, "")
        XCTAssertEqual(try fixture.value(), "")
        XCTAssertEqual(fixture.count("emptyEdits"), 1)
        XCTAssertFalse(search.controller.showsSearchResultsController, fixture.searchFacts)
        XCTAssertFalse(results.visible, fixture.searchFacts)
    }

    func testEditAndFocusImmediatelyAfterDidDismissSettleTheCompletedClose() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "UIKit presents search in a window scene") }
        let fixture = try boot(regular: true, detailSearch: true)
        try fixture.navigate("/book/a")
        let book = try XCTUnwrap(fixture.split.detail.topViewController as? RouteController)
        let search = fixture.search, controller = search.controller, bar = controller.searchBar
        let results = try XCTUnwrap(search.results)
        try fixture.openQuery("Fuji")
        let focusesBefore = try XCTUnwrap(fixture.count("searchFocuses"))

        // Deactivate UIKit's controller with the delegate detached so `pairedClose` stays nil while UIKit settles,
        // then deliver `willDismiss` + dismissal-deferred `setValue` + `didDismiss` + immediate clear/focus in one
        // deterministic turn before `drainSplitProjection` can run.
        controller.delegate = nil
        controller.isActive = false
        waitFor("UIKit finishes deactivating search", facts: { fixture.searchFacts }) {
            !controller.isActive && !controller.isBeingDismissed && controller.transitionCoordinator == nil
        }
        controller.delegate = search
        XCTAssertEqual(fixture.count("cancelCount"), 0)

        search.willDismissSearchController(controller)
        search.setValue("stale-from-dismiss")
        search.didDismissSearchController(controller)
        XCTAssertEqual(fixture.count("cancelCount"), 0)

        bar.text = ""
        search.searchBar(bar, textDidChange: "")
        search.searchBarTextDidBeginEditing(bar)
        controller.isActive = true
        fixture.settle("the immediate clear and reopen settle")

        XCTAssertEqual(fixture.count("cancelCount"), 1, "the finished close settled before reopening: \(fixture.searchFacts)")
        XCTAssertGreaterThan(try XCTUnwrap(fixture.count("searchFocuses")), focusesBefore,
                             "focus after didDismiss is not dropped: \(fixture.searchFacts)")
        XCTAssertEqual(bar.text, "", "a dismissal-deferred value write must not overwrite the incoming clear edit")
        XCTAssertEqual(try fixture.value(), "")
        XCTAssertEqual(fixture.count("emptyEdits"), 1)
        XCTAssertFalse(results.visible, fixture.searchFacts)
        XCTAssertTrue(fixture.split.detail.topViewController === book, fixture.searchFacts)

        // Repeat on a draft field (`draft == true`, so `input("")` does not synchronously echo `valueWritten()`):
        // settling without restoring the bar must drop the dismissal-deferred held value before `flushOwedValue()`.
        try fixture.openQuery("Fuji")
        try fixture.navigate("/draft")
        controller.delegate = nil
        controller.isActive = false
        waitFor("UIKit finishes deactivating draft search", facts: { fixture.searchFacts }) {
            !controller.isActive && !controller.isBeingDismissed && controller.transitionCoordinator == nil
        }
        controller.delegate = search
        search.willDismissSearchController(controller)
        search.setValue("stale-from-dismiss")
        search.didDismissSearchController(controller)
        bar.text = ""
        search.searchBar(bar, textDidChange: "")
        XCTAssertEqual(bar.text, "", "a dismissal-deferred value write must not overwrite a draft field's incoming clear edit")
        XCTAssertEqual(fixture.count("cancelCount"), 2)
        XCTAssertEqual(fixture.count("emptyEdits"), 2)
    }
}
#endif
