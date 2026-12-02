import XCTest
@testable import ExactKit

/// The measuring caches' budget (`RecentMeasures`): however many answers a session measures, at most two budgets of
/// them are held; an answer larger than the whole budget is given but not kept; and one asked again survives the next
/// rotation.
final class RecentMeasuresTests: XCTestCase {
    func testAtMostTwoBudgetsAreHeldAndAnOversizedAnswerIsNotKept() {
        var cache = RecentMeasures<String, Int>(entries: 4, bytes: 40) { key, _ in key.utf8.count }
        for i in 0..<100 {
            cache.insert("key-\(i)", i)
            XCTAssertLessThanOrEqual(cache.retained.entries, 8)
            XCTAssertLessThanOrEqual(cache.retained.bytes, 80)
        }
        let huge = String(repeating: "x", count: 41)
        cache.insert(huge, 0)
        XCTAssertNil(cache.value(huge), "larger than the budget: not kept")
        XCTAssertLessThanOrEqual(cache.retained.bytes, 80)

        cache.removeAll()
        cache.insert("kept", 1)
        for i in 0..<3 { cache.insert("b\(i)", i) }
        cache.insert("b3", 3)
        XCTAssertEqual(cache.value("kept"), 1, "in the older generation, and moved to the newer as it is asked")
        for i in 0..<3 { cache.insert("c\(i)", i) }
        XCTAssertEqual(cache.value("kept"), 1, "asked again, it outlives the rotation")
        for i in 0..<8 { cache.insert("d\(i)", i) }
        XCTAssertNil(cache.value("kept"), "unasked for two budgets, it is let go")
    }
}
