import Foundation
import QuartzCore
#if os(macOS)
import AppKit
package typealias RevealPlatformView = NSView
#else
import UIKit
package typealias RevealPlatformView = UIView
#endif

/// Which discrete user input caused a reveal eligible for a bounded D6 wait
/// (LLP 1145 D6). Scroll, timer, network, boot, geometry, and screenshot paths
/// carry none.
package enum RevealSource: String, Sendable {
    case press, key, textInput, focus, drop
}

/// Process-wide monotonic frame deadline published by `UIUpdateLink` /
/// `CADisplayLink` so a reveal wait stops at whichever comes first: 4 ms of
/// reveal work or the current frame's commit deadline (LLP 1145 D6).
package final class RevealFrameClock: @unchecked Sendable {
    package static let shared = RevealFrameClock()
    private let lock = NSLock()
    private var deadline: Double?
    private var submittedFrame: UInt64 = 0

    package func noteDeadline(_ time: Double) {
        guard time.isFinite, time > 0 else { return }
        lock.lock()
        deadline = time
        lock.unlock()
    }

    package func clearDeadline() {
        lock.lock()
        deadline = nil
        lock.unlock()
    }

    package func noteFrameSubmitted() {
        lock.lock()
        deadline = nil
        submittedFrame &+= 1
        lock.unlock()
    }

    package var currentDeadline: Double? {
        let now = CACurrentMediaTime()
        lock.lock()
        let current = deadline
        lock.unlock()
        guard let current, current > now else { return nil }
        return current
    }

    package var frameID: UInt64 {
        lock.lock(); defer { lock.unlock() }
        return submittedFrame
    }
}

/// Per-session state tracking discrete-input reveal eligibility, re-entrant
/// presentation detection during scoped subtree layout, and search projection
/// containers (LLP 1145 D6).
package final class SessionRevealState {
    package var activeSource: RevealSource?
    /// Incremented on every `applyNow` entry so scoped layout can detect
    /// re-entrant presentation work and give up its wait.
    package var applyEpoch: UInt64 = 0
    /// True while a scroll drag or scroll event is active in this session.
    package var scrolling = false
    /// Returns UIKit's search results container (`results.view.superview`) in
    /// compact iOS search so scoped layout can size the results view.
    package var compactSearchResultsContainer: (() -> RevealPlatformView?)?
    /// Returns whether a native navigation/modal transition is currently open.
    package var transitionOpen: (() -> Bool)?
    /// Returns whether an expanded split search projection is pending on a
    /// later turn/frame so the reveal keeps its identity across turns.
    package var hasPendingProjection: (() -> Bool)?
}

extension ExactSession {
    package func withRevealSource<T>(_ source: RevealSource, _ body: () -> T) -> T {
        let previous = revealState.activeSource
        if previous == nil { revealState.activeSource = source }
        defer { revealState.activeSource = previous }
        return body()
    }

    /// Outermost post-`Presenter.apply` hook (LLP 1145 D6): drains ready
    /// delivery cells, puts ready pixels on affected laid-out views, and — for
    /// discrete-input reveals holding `decoding="sync"` pictures — performs
    /// scoped layout and waits up to 4 ms (or frame deadline).
    package func finishOutermostReveal() {
        guard state != .destroyed else { return }
        rasters?.finishBatchReveal(in: self, cause: revealState.activeSource)
    }

    package func noteScrollForReveal(active: Bool) {
        revealState.scrolling = active
        if active { rasters?.cancelReveal(reason: "scroll") }
    }
}
