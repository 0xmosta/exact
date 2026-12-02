#if os(iOS)
import XCTest

final class TouchRunnerIOSTests: XCTestCase {
    /// A runner let go without a cancel, as a throw before its test's `defer` lets it go, hangs up: the touch runner
    /// takes the next connection only once the last one closes, so the next runner's hello is answered.
    func testARunnerLetGoHangsUpForTheNextOne() throws {
        guard ProcessInfo.processInfo.environment["EXACT_TOUCH_PORT"] != nil else {
            throw missing("touch", "build.mjs --test --ios starts the XCTest touch runner")
        }
        _ = try TouchRunner(self)
        let next = try TouchRunner(self)
        XCTAssertNotNil(try next.ask(["op": "foreground"])["state"], "the next runner's session is served")
    }
}
#endif
