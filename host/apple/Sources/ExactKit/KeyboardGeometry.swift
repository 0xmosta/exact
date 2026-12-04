// LLP 1039 D11 — `keyboardgeometrychange` reports the committed resting overlap.
// Shared per-session state machine across iOS, iPadOS, macOS and tvOS; iOS/iPadOS
// notification, multi-session ownership and cancelled-pan handling live in
// `IOS/KeyboardGeometryIOS.swift`.
import Foundation
import ExactCore
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

/// Per-session D11 state: accepted D9 overlap, last announced resting overlap,
/// motion generation, resting sample, synthetic drive override and `await keyboard` waiters.
package final class KeyboardGeometryState {
    package struct RestingSample: Equatable {
        package let generation: UInt64
        package let overlap: Double
        /// True for the cancelled-pan bounce-back fallback: restores rest and wakes waits without
        /// announcing an event.
        package let silent: Bool
    }

    private final class Waiter {
        let wantOverlap: Bool
        let timer: DispatchWorkItem
        let finish: ([String: Any]) -> Void
        var done = false

        init(wantOverlap: Bool, timer: DispatchWorkItem, finish: @escaping ([String: Any]) -> Void) {
            self.wantOverlap = wantOverlap
            self.timer = timer
            self.finish = finish
        }
    }

    /// Match `exact_view`'s 32-bit float wire representation (`host/apple/src/fold.rs`) so
    /// `KeyboardGeometryEvent.height` and `exactViewport().keyboardHeight` agree bit-for-bit.
    package static func normalize(_ height: Double) -> Double {
        guard height.isFinite else { return 0 }
        return Double(Float(max(0, height)))
    }

    package private(set) var acceptedOverlap: Double = 0
    package private(set) var announcedOverlap: Double = 0
    package private(set) var generation: UInt64 = 1
    package private(set) var restingSample: RestingSample? = RestingSample(generation: 1, overlap: 0, silent: false)
    package private(set) var lastRestingOverlap: Double? = 0
    package private(set) var syntheticOverlap: Double?
    package private(set) var hostMoving = false
    package private(set) var hostRestingOverlap: Double = 0
    package private(set) var pendingCommitOverlap: Double?

    private var waiters: [Waiter] = []
    private var delivering = false
    private var retryingCommit = false
    private var deferredDelivery: (epoch: Int, generation: UInt64, overlap: Double)?

    package var isCurrentGenerationResting: Bool {
        guard let sample = restingSample else { return false }
        return sample.generation == generation && sample.overlap == acceptedOverlap
    }

    package func effectiveOverlap(host: CGFloat) -> CGFloat {
        syntheticOverlap.map { CGFloat($0) } ?? CGFloat(Self.normalize(Double(host)))
    }

    /// D9 accepted `overlap` for this session. Clears any superseded pending commit and reconciles.
    package func didAcceptOverlap(_ overlap: Double, in session: ExactSession) {
        let normalized = Self.normalize(overlap)
        acceptedOverlap = normalized
        pendingCommitOverlap = nil
        reconcile(in: session)
    }

    /// Clear a stale refused commit when host geometry has moved back to what D9 already holds.
    package func clearSupersededPendingCommit(matching overlap: Double) {
        if pendingCommitOverlap != nil, Self.normalize(overlap) == acceptedOverlap {
            pendingCommitOverlap = nil
        }
    }

    /// D9 refused or deferred the commit carrying `overlap`; keep it pending for retry.
    package func didRefuseCommit(_ overlap: Double) {
        pendingCommitOverlap = Self.normalize(overlap)
    }

    /// Retry a previously refused D9 keyboard commit once a subsequent non-refused batch lands
    /// or a reset replay runs. Guarded against re-entrancy so a persistent refusal does not spin.
    package func retryPendingCommit(in session: ExactSession) {
        guard let pending = pendingCommitOverlap, !retryingCommit,
              session.booted, session.state != .destroyed,
              !session.presenter.applying, !Owner.shared.isServingMain,
              !session.runtime.held else { return }
        retryingCommit = true
        defer { retryingCommit = false }
        let target = syntheticOverlap ?? pending
        session.commitKeyboardOverlap(target)
    }

    /// Keys started moving on the host (iOS/iPadOS transition or interactive pan).
    @discardableResult
    package func beginHostMotion(in session: ExactSession) -> UInt64 {
        hostMoving = true
        if syntheticOverlap == nil {
            generation += 1
            restingSample = nil
        }
        return generation
    }

    /// A resting sample arrived from the host (iOS/iPadOS matched completion notification or
    /// cancelled-pan fallback). While a synthetic override is set, keep sampling without publishing.
    package func recordHostRestingSample(_ overlap: Double, generation expectedGen: UInt64? = nil, silent: Bool = false, in session: ExactSession) {
        let normalized = Self.normalize(overlap)
        hostMoving = false
        hostRestingOverlap = normalized
        guard syntheticOverlap == nil else { return }
        if let expectedGen, expectedGen != generation { return }
        restingSample = RestingSample(generation: generation, overlap: normalized, silent: silent)
        if acceptedOverlap != normalized || pendingCommitOverlap != nil {
            session.commitKeyboardOverlap(normalized)
        }
        clearSupersededPendingCommit(matching: normalized)
        reconcile(in: session)
    }

    /// Another session's field took the keys without a hide: this departing session's overlap
    /// becomes 0 as a resting overlap of its own in a new generation.
    package func transferAway(in session: ExactSession) {
        hostMoving = false
        hostRestingOverlap = 0
        guard syntheticOverlap == nil else { return }
        generation += 1
        restingSample = RestingSample(generation: generation, overlap: 0, silent: false)
        if acceptedOverlap != 0 || pendingCommitOverlap != nil {
            session.commitKeyboardOverlap(0)
        }
        reconcile(in: session)
    }

    /// Keys moved into this session from another session or window: start a new generation.
    @discardableResult
    package func transferTo(in session: ExactSession) -> UInt64 {
        guard syntheticOverlap == nil else { return generation }
        generation += 1
        restingSample = nil
        return generation
    }

    /// Drive op: `keyboard height <points>`.
    @discardableResult
    package func setSyntheticHeight(_ height: Double, in session: ExactSession) -> String? {
        guard height.isFinite, height >= 0 else { return "keyboard height must be a finite number >= 0" }
        let normalized = Self.normalize(height)
        generation += 1
        syntheticOverlap = normalized
        restingSample = RestingSample(generation: generation, overlap: normalized, silent: false)
        session.commitKeyboardOverlap(normalized)
        reconcile(in: session)
        return nil
    }

    /// Drive op: `keyboard height clear`.
    package func clearSyntheticHeight(in session: ExactSession) {
        syntheticOverlap = nil
        generation += 1
        if hostMoving {
            restingSample = nil
            session.commitHostKeyboardOverlap()
        } else {
            restingSample = RestingSample(generation: generation, overlap: hostRestingOverlap, silent: false)
            session.commitKeyboardOverlap(hostRestingOverlap)
            reconcile(in: session)
        }
    }

    /// Reconcile resting sample against accepted D9 overlap: wake drive waits and dispatch
    /// `keyboardgeometrychange` to root `main` if the resting overlap changed.
    package func reconcile(in session: ExactSession) {
        guard session.state != .destroyed, session.booted else { return }
        guard let sample = restingSample,
              sample.generation == generation,
              sample.overlap == acceptedOverlap else { return }
        let overlap = sample.overlap
        lastRestingOverlap = overlap
        wakeWaiters(overlap: overlap)
        guard !sample.silent, overlap != announcedOverlap else { return }
        deliverOrDefer(epoch: session.viewsEpoch, generation: sample.generation, overlap: overlap, in: session)
    }

    private func deliverOrDefer(epoch: Int, generation expectedGen: UInt64, overlap: Double, in session: ExactSession) {
        if session.presenter.applying {
            let shouldSchedule = deferredDelivery == nil
            deferredDelivery = (epoch, expectedGen, overlap)
            if shouldSchedule {
                session.presenter.afterBatch { [weak self, weak session] in
                    guard let self, let session, let pending = self.deferredDelivery else { return }
                    self.deferredDelivery = nil
                    self.deliverOrDefer(epoch: pending.epoch, generation: pending.generation, overlap: pending.overlap, in: session)
                }
            }
            return
        }
        if Owner.shared.isServingMain || session.runtime.held || delivering {
            let shouldSchedule = deferredDelivery == nil
            deferredDelivery = (epoch, expectedGen, overlap)
            if shouldSchedule {
                DispatchQueue.main.async { [weak self, weak session] in
                    guard let self, let session, let pending = self.deferredDelivery else { return }
                    self.deferredDelivery = nil
                    self.deliverNow(epoch: pending.epoch, generation: pending.generation, overlap: pending.overlap, in: session)
                }
            }
            return
        }
        deliverNow(epoch: epoch, generation: expectedGen, overlap: overlap, in: session)
    }

    private func deliverNow(epoch: Int, generation expectedGen: UInt64, overlap: Double, in session: ExactSession) {
        // Re-check against recipient's current state; drop if it has moved on.
        guard session.state != .destroyed, session.booted,
              session.viewsEpoch == epoch,
              self.generation == expectedGen,
              let sample = restingSample, sample.generation == expectedGen, sample.overlap == overlap, !sample.silent,
              acceptedOverlap == overlap,
              announcedOverlap != overlap else { return }
        if session.presenter.applying || Owner.shared.isServingMain || session.runtime.held || delivering {
            deliverOrDefer(epoch: epoch, generation: expectedGen, overlap: overlap, in: session)
            return
        }
        guard let root = session.keyboardGeometryRoot() else {
            announcedOverlap = overlap
            return
        }
        delivering = true
        defer { delivering = false }
        let batch = session.runtime.clipboard(root.id, 73, String(overlap), now: session.now())
        guard !batch.held, !batch.busy else { return }
        announcedOverlap = overlap
        session.apply(batch)
    }

    /// Drive op: `await keyboard overlap` / `await keyboard no overlap`.
    /// Registers before sampling, checks immediately, and times out after `timeout` seconds.
    package func awaitKeyboard(wantOverlap: Bool, timeout: TimeInterval = 5.0, in session: ExactSession, finish: @escaping ([String: Any]) -> Void) {
        var waiterBox: Waiter?
        let timer = DispatchWorkItem { [weak self, weak session] in
            guard let self, let waiter = waiterBox, !waiter.done else { return }
            waiter.done = true
            self.waiters.removeAll { $0 === waiter }
            let want = wantOverlap ? "overlap" : "no overlap"
            let accepted = Self.formatNumber(self.acceptedOverlap)
            let resting = self.lastRestingOverlap.map(Self.formatNumber) ?? "none"
            let motion = self.isCurrentGenerationResting ? "" : " (in motion)"
            let suffix = session?.state == .destroyed ? " (session destroyed)" : ""
            waiter.finish(["error": "await keyboard \(want): timed out after \(Self.formatNumber(timeout))s (last accepted overlap: \(accepted), last resting overlap: \(resting)\(motion))\(suffix)"])
        }
        let waiter = Waiter(wantOverlap: wantOverlap, timer: timer, finish: finish)
        waiterBox = waiter
        // Register BEFORE sampling (LLP 1039 D11).
        waiters.append(waiter)
        DispatchQueue.main.asyncAfter(deadline: .now() + timeout, execute: timer)
        #if os(iOS)
        KeyboardGeometryCoordinatorIOS.shared.syncOwner()
        #endif
        // Check as the step starts: a keyboard that stopped before the step counts.
        reconcile(in: session)
    }

    private func wakeWaiters(overlap: Double) {
        guard !waiters.isEmpty else { return }
        var remaining: [Waiter] = []
        var woken: [Waiter] = []
        for w in waiters {
            guard !w.done else { continue }
            let matches = w.wantOverlap ? overlap > 0 : overlap == 0
            if matches {
                w.done = true
                w.timer.cancel()
                woken.append(w)
            } else {
                remaining.append(w)
            }
        }
        waiters = remaining
        for w in woken {
            w.finish(["keyboard": ["height": overlap, "resting": true]])
        }
    }

    /// Reset per-runner overlap tracking on a fresh boot or dev reload.
    package func resetForReboot() {
        acceptedOverlap = 0
        announcedOverlap = 0
        generation += 1
        pendingCommitOverlap = nil
        deferredDelivery = nil
        if let synthetic = syntheticOverlap {
            restingSample = RestingSample(generation: generation, overlap: synthetic, silent: false)
        } else if hostMoving {
            restingSample = nil
        } else {
            hostRestingOverlap = 0
            restingSample = RestingSample(generation: generation, overlap: 0, silent: false)
        }
    }

    package func destroy() {
        deferredDelivery = nil
        let pending = waiters
        waiters = []
        for w in pending where !w.done {
            w.done = true
            w.timer.cancel()
            w.finish(["error": "await keyboard: session destroyed"])
        }
    }

    private static func formatNumber(_ value: Double) -> String {
        value.rounded() == value ? String(Int(value)) : String(format: "%.2f", value)
    }
}

extension ExactSession {
    /// Root `main` node hearing `keyboardgeometrychange`, if any.
    func keyboardGeometryRoot() -> NodeView? {
        #if os(iOS) || os(tvOS)
        if let root = presenter.documentRoot, root.handlers.contains("keyboardgeometrychange") { return root }
        #endif
        return presenter.views.values.first { $0.handlers.contains("keyboardgeometrychange") }
    }

    /// Commit `overlap` to D9 through `ExactView.fit()` when mounted on iOS/tvOS, or directly via
    /// `ExactSession.view(_:)` on macOS / unmounted sessions.
    func commitKeyboardOverlap(_ overlap: Double) {
        guard booted, state != .destroyed else { return }
        #if os(iOS) || os(tvOS)
        if let view, view.window != nil, view.bounds.width > 0, view.bounds.height > 0, !view.fitting {
            view.fit()
            if keyboardGeometry.acceptedOverlap == overlap || keyboardGeometry.pendingCommitOverlap != nil { return }
        }
        #endif
        var change = Runtime.ViewChange()
        change.keyboard = CGFloat(overlap)
        _ = view(change)
    }

    /// Re-publish the host's live keyboard overlap after clearing a synthetic override.
    func commitHostKeyboardOverlap() {
        guard booted, state != .destroyed else { return }
        #if os(iOS) || os(tvOS)
        if let view, view.window != nil, view.bounds.width > 0, view.bounds.height > 0, !view.fitting {
            view.fit()
            return
        }
        #endif
        var change = Runtime.ViewChange()
        change.keyboard = CGFloat(keyboardGeometry.hostRestingOverlap)
        _ = view(change)
    }

    func recordKeyboardCommit(_ overlap: Double, refused: Bool) {
        if refused { keyboardGeometry.didRefuseCommit(overlap) }
        else { keyboardGeometry.didAcceptOverlap(overlap, in: self) }
    }

    func keyboardGeometryRebooted() {
        keyboardGeometry.resetForReboot()
        #if os(iOS)
        KeyboardGeometryCoordinatorIOS.shared.sessionRebooted(self)
        #endif
        if let synthetic = keyboardGeometry.syntheticOverlap {
            commitKeyboardOverlap(synthetic)
        }
    }

    func keyboardGeometryDestroyed() {
        keyboardGeometry.destroy()
        #if os(iOS)
        KeyboardGeometryCoordinatorIOS.shared.sessionDestroyed(self)
        #endif
    }
}

#if EXACT_AGENT
extension Agent {
    /// Handle `{ op: "keyboard", ... }` drive ops (LLP 1039 D11).
    /// Returns `true` when the reply is asynchronous (`await keyboard` on iOS).
    func handleKeyboard(_ req: [String: Any], emit: @escaping ([String: Any]) -> Void, completed: @escaping () -> Void) -> Bool {
        if let wait = req["await"] as? String {
            guard wait == "overlap" || wait == "no-overlap" else {
                emit(["malformed": true, "error": "await keyboard expects `overlap` or `no-overlap`"])
                return false
            }
            #if os(iOS)
            let timeout = (req["timeoutMs"] as? NSNumber).flatMap {
                CFGetTypeID($0) == CFBooleanGetTypeID() ? nil : $0.doubleValue / 1000.0
            } ?? 5.0
            session.keyboardGeometry.awaitKeyboard(wantOverlap: wait == "overlap", timeout: max(0.01, timeout), in: session) { reply in
                emit(reply)
                completed()
            }
            return true
            #else
            let label = wait == "overlap" ? "overlap" : "no overlap"
            emit(["error": "await keyboard \(label): this host has no software keyboard resting samples; use `keyboard height <points>`"])
            return false
            #endif
        }
        if req["clear"] as? Bool == true {
            session.keyboardGeometry.clearSyntheticHeight(in: session)
            emit(["keyboard": ["height": session.keyboardGeometry.acceptedOverlap, "synthetic": false]])
            return false
        }
        if let raw = req["height"] as? NSNumber, CFGetTypeID(raw) != CFBooleanGetTypeID() {
            let value = raw.doubleValue
            if let error = session.keyboardGeometry.setSyntheticHeight(value, in: session) {
                emit(["malformed": true, "error": error])
                return false
            }
            emit(["keyboard": ["height": session.keyboardGeometry.acceptedOverlap, "synthetic": true]])
            return false
        }
        emit(["malformed": true, "error": "keyboard requires `height`, `clear`, or `await`"])
        return false
    }
}
#endif
