// `perf render` (LLP 1144 D10): what the session's window gives Core Animation that can cost the render server an
// offscreen pass, read once from the model layer tree at rest. It joins no work. Each turn of the main run loop ends
// with Core Animation committing what UIKit changed to the render server; after each, the read samples the state each
// part of the host keeps of its own work, without waiting, and the window's layers, and it reads once nothing is
// pending and the layers have rested, within one deadline from the request's arrival. It starts no measurement. The
// counter is the traces family's (`RenderInventoryIOS.swift`), which a development build always links.
#if EXACT_AGENT && (os(iOS) || os(tvOS))
import UIKit

extension Agent {
    /// The read, its waits within `end`: the request's arrival and six seconds, as the dispatcher passes it.
    func render(_ req: [String: Any], until end: ContinuousClock.Instant = .now + .seconds(6)) -> [String: Any] {
        guard let inventory = TraceLink.renderInventory else {
            return ["error": "perf render: this build has no render inventory, which the traces family (ExactTraces) counts; an embedder calls ExactTraces.install() before it makes a session"]
        }
        let followed = req["scroller"]
        guard followed == nil || followed is Int || followed as? String == "page" else {
            return ["malformed": true, "error": "perf render: scroller is a view id or \"page\""]
        }
        // A full-screen presentation can detach the viewport from the window it covers
        func window() -> UIWindow? { presenter.viewport.window ?? session.view?.window }
        guard let first = window() else { return ["error": "perf render: the app has no window yet"] }
        // A turn of a frame's length, by the display's refresh rate
        let frame = 1 / Double(max(first.windowScene?.screen.maximumFramesPerSecond ?? 60, 1))
        var waiting = RenderPending(), shown: UIWindow?, print = 0, restingSince: ContinuousClock.Instant?, rested = false
        repeat {
            // What the pump owes now is made, as for a screenshot; a paragraph's worker publishes its pixels itself
            presenter.settlePump(until: .now)
            RunLoop.main.run(until: Date(timeIntervalSinceNow: frame))
            let now = ContinuousClock.now, current = window()
            waiting = renderPending()
            // At rest: the same window as the turn before, its layers' geometry unchanged and none animating, and no
            // system sheet arriving to cover it
            let resting = current.map { Agent.restingPrint(under: $0.layer) } ?? 0
            if let current, current === shown, resting == print, !Agent.wallMotion(under: current.layer), !systemSheetArriving {
                restingSince = restingSince ?? now
            } else {
                restingSince = nil
            }
            (shown, print) = (current, resting)
            rested = restingSince.map { now - $0 >= .milliseconds(50) } ?? false
        } while !(waiting.none && rested) && ContinuousClock.now < end
        guard let window = window() else { return ["error": "perf render: the app's window went away while it settled"] }
        // The scroller is looked up after the wait, in which a batch can replace it
        var scroller: UIScrollView?
        if let id = followed as? Int {
            guard let node = presenter.views[UInt32(clamping: id)] else { return ["error": "perf render: no view \(id) is mounted"] }
            guard let scroll = node.scrollView else {
                return ["error": "perf render: view \(id) does not scroll; name the node whose overflow scrolls, or page for the document's own scroller"]
            }
            scroller = scroll
        } else if followed != nil {
            scroller = presenter.documentScroller
        }
        if let scroller, scroller.window !== window {
            return ["error": "perf render: the scroller \(FrameSampler.scrollerName(scroller)) is not in the app's window"]
        }
        let began = CACurrentMediaTime()
        var r = inventory(window, scroller, scroller.map { presenter.scrollContent(of: $0).map(\.layer) } ?? [])
        r["ms"] = ((CACurrentMediaTime() - began) * 100_000).rounded() / 100
        if let scroller {
            r["scroller"] = FrameSampler.scrollerName(scroller)
            r["offset"] = (scroller.scrollSample.0 * 100).rounded() / 100
        }
        if waiting.landing { r["landing"] = true }
        if waiting.loading > 0 { r["loading"] = waiting.loading }
        if waiting.drawing { r["drawing"] = true }
        if !rested { r["moving"] = true }
        if waiting.rastering > 0 { r["rastering"] = waiting.rastering }
        return r
    }

    /// What a read waits for that has not landed, each part of the host's own state, sampled without waiting: the
    /// runner's work not yet landed (`fillPending`); the pictures on screen loading; a canvas being created (a GPU
    /// canvas's deferred artifact among them), a 2D canvas's replays or an SVG picture's draws; the paragraphs
    /// rastering, those waiting on a pre-raster among them.
    private func renderPending() -> RenderPending {
        let drawing = !session.canvases.waitUntilReady(until: .now) || !presenter.canvas2d.waitForReplays(timeout: 0) || (SvgLink.drawing?() ?? 0) > 0
        return RenderPending(landing: session.fillPending, loading: session.rasters?.loadingOnScreen ?? 0, drawing: drawing,
                             rastering: presenter.textRasters.rastering)
    }
}

private struct RenderPending {
    var landing = false, loading = 0, drawing = false, rastering = 0
    var none: Bool { !landing && loading == 0 && !drawing && rastering == 0 }
}
#endif
