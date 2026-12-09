// Display-link-aligned landing for late-arriving async list fills during active
// UIKit scroll/fling (#3285, LLP 1072): a fill arriving more than a third of a
// frame past the frame start while a scroller is actively tracking or decelerating
// parks on a one-shot `FrameClock` tick and lands at the start of the next frame,
// unless an uncovered gap, synchronous read/input, or scroll end requires immediate landing.
#if os(iOS) || os(tvOS)
import UIKit
import QuartzCore

final class FillLandingAligner {
    /// Distinct token registered with `FrameClock.shared` for one-shot fill alignment.
    private final class Token {}
    private let token = Token()

    #if DEBUG
    var enabled = true
    var deferredCountForTests = 0
    var alignedLandCountForTests = 0
    var immediateLandCountForTests = 0
    /// Optional test override for active-scroll state when UIKit touch state is not driven.
    var scrollingOverrideForTests: Bool?
    /// Optional test override for the current display-link deadline (`RevealFrameClock`).
    var frameDeadlineOverrideForTests: TimeInterval?
    /// Optional test override for the frame duration (e.g. `1.0 / 120.0`).
    var frameDurationOverrideForTests: TimeInterval?
    /// True while a one-shot `FrameClock` alignment callback is armed.
    var isArmedForTests: Bool { FrameClock.shared.wants(token) }

    func resetStatsForTests() {
        deferredCountForTests = 0
        alignedLandCountForTests = 0
        immediateLandCountForTests = 0
    }
    #endif

    func arm(session: ExactSession) {
        FrameClock.shared.want(token, .fillAlign, rate: .default) { [weak self, weak session] _ in
            guard let self else { return }
            FrameClock.shared.drop(self.token)
            guard let session, session.published.takeDeferred() else { return }
            #if DEBUG
            self.alignedLandCountForTests += 1
            #endif
            session.landPublished(aligned: true)
        }
    }

    func disarm() {
        FrameClock.shared.drop(token)
    }

    deinit {
        if Thread.isMainThread {
            FrameClock.shared.drop(token)
        }
    }
}

extension ExactSession {
    /// Whether the head publication is a late-arriving async list fill during active
    /// scrolling that should wait for the start of the next display-link frame.
    func shouldDeferLateFill() -> Bool {
        guard ExactSession.asyncFills,
              clock == nil,
              state != .destroyed,
              !drainingForQuit,
              !landing,
              !applying,
              stage == nil,
              pending.isEmpty else { return false }
        #if DEBUG
        guard published.aligner.enabled else { return false }
        #endif
        guard let head = published.peek(),
              case .fill(let view) = head.kind,
              !published.hasNonFill else { return false }
        // Never delay an uncovered viewport gap or glimpse rescue.
        guard presenter.collections.covers(view),
              !presenter.collections.glimpses.contains(view) else { return false }
        let pump = presenter.scrollPump
        #if DEBUG
        let scrolling = published.aligner.scrollingOverrideForTests ?? pump.isUserScrolling
        #else
        let scrolling = pump.isUserScrolling
        #endif
        guard scrolling else { return false }

        #if DEBUG
        let frameDuration = published.aligner.frameDurationOverrideForTests ?? pump.currentFrameDuration
        #else
        let frameDuration = pump.currentFrameDuration
        #endif
        let now = pump.currentTime
        let threshold = frameDuration / 3.0

        #if DEBUG
        let deadline = published.aligner.frameDeadlineOverrideForTests ?? RevealFrameClock.shared.currentDeadline
        #else
        let deadline = RevealFrameClock.shared.currentDeadline
        #endif
        if let deadline, deadline > now, deadline - now <= frameDuration * 1.5 {
            let elapsed = frameDuration - (deadline - now)
            return elapsed > threshold
        }
        let lastScroll = pump.lastScrollTime
        guard lastScroll.isFinite, now >= lastScroll else { return false }
        let sinceScroll = now - lastScroll
        return sinceScroll > threshold && sinceScroll < frameDuration * 1.5
    }

    /// Parks the queued late fill until the start of the next display-link frame.
    func deferLateFillLanding() -> Bool {
        guard shouldDeferLateFill(), published.deferDrain() else { return false }
        #if DEBUG
        published.aligner.deferredCountForTests += 1
        #endif
        published.aligner.arm(session: self)
        return true
    }

    /// Cancels any pending display-link fill deferral ahead of a synchronous landing,
    /// `drainFill()`, reset, or session teardown.
    func cancelDeferredFillLanding() {
        published.aligner.disarm()
        _ = published.cancelDeferred()
    }

    /// Lands a deferred fill immediately when scrolling ends or a non-fill batch arrives.
    func flushDeferredFillLanding(onlyIfNonFill: Bool = false) {
        if onlyIfNonFill, !published.hasNonFill { return }
        published.aligner.disarm()
        guard published.takeDeferred() else { return }
        landPublished(aligned: true)
    }

    func noteImmediatePublishedLanding() {
        #if DEBUG
        if case .fill? = published.peek()?.kind {
            published.aligner.immediateLandCountForTests += 1
        }
        #endif
    }
}
#else
final class FillLandingAligner {}

extension ExactSession {
    func deferLateFillLanding() -> Bool { false }
    func cancelDeferredFillLanding() {}
    func flushDeferredFillLanding(onlyIfNonFill: Bool = false) {}
    func noteImmediatePublishedLanding() {}
}
#endif
