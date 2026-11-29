// The person's acts (LLP 1123 D6). A session keeps one budget of geometry corrections from its
// boot, which only an input the host identifies as the person's renews. The host opens one act
// where only a person can begin it; each dispatch the act makes carries the act's mark
// (`Runtime.actMark`), those it queues or a staged apply holds included, and the act ends once
// they have landed, with one `actEnd` that renews the budget. An act whose dispatch the input
// gate refuses ends with no renewal. Only the dispatches the act's source makes are marked: a
// batch being applied, a scripted press and the router's own doors are not.
import Foundation

/// A person's act in one session, from its source's scope until its dispatches have landed.
package final class PersonAct {
    /// Its source's own handling is running.
    fileprivate var scoped = true
    /// Its dispatches queued or held, not yet landed or dropped.
    fileprivate var pending = 0
    /// The input gate refused one of them (`ExactSession.admits`): it ends with no renewal.
    fileprivate(set) var refused = false
    fileprivate var ended = false
}

extension ExactSession {
    /// Run `work`, a source's handling of the person's input, as their act: each dispatch it makes
    /// carries the act's mark, and the act ends once they have landed. Inside an act already
    /// current, `work` is part of that one.
    package func personAct(_ work: () -> Void) {
        if currentAct != nil { return work() }
        let act = PersonAct()
        within(act, work)
        close(act)
    }

    /// The act current now, which a dispatch queued now is part of: it is counted until the
    /// queued work runs (`resumeAct`) or is dropped (`releaseAct`).
    package func carryAct() -> PersonAct? {
        currentAct?.pending += 1
        return currentAct
    }

    /// Run queued `work` as part of `act`, which `carryAct` counted; nil runs it with no act.
    package func resumeAct(_ act: PersonAct?, _ work: () -> Void) {
        guard let act else { return work() }
        within(act, work)
        releaseAct(act)
    }

    /// Queued work `carryAct` counted for `act` is done or dropped.
    package func releaseAct(_ act: PersonAct?) {
        guard let act else { return }
        act.pending -= 1
        endIfLanded(act)
    }

    /// The input gate refused the current act's dispatch: the act renews nothing.
    func refuseAct() { currentAct?.refused = true }

    /// A batch the current act's dispatch made, counted until it lands or is dropped
    /// (`ExactSession.order`): `landed` and `dropped`, each releasing the act after it runs.
    func actLanding(_ landed: (() -> Void)?, _ dropped: (() -> Void)?) -> (landed: (() -> Void)?, dropped: (() -> Void)?) {
        guard marksAct, let act = currentAct else { return (landed, dropped) }
        act.pending += 1
        return ({ [weak self] in landed?(); self?.releaseAct(act) }, { [weak self] in dropped?(); self?.releaseAct(act) })
    }

    /// Whether the dispatch being made is the current act's: its source is making it, not a batch
    /// being applied (a hatch's call it runs) or a script's act (`NavigationMarks.acting`).
    var marksAct: Bool {
        currentAct != nil && !presenter.applying && !NavigationMarks.shared.actingForProgram
    }

    func within(_ act: PersonAct, _ work: () -> Void) {
        let outer = currentAct
        currentAct = act
        defer { currentAct = outer }
        work()
    }

    /// Its source's scope has ended: the act ends now if nothing it dispatched is still pending.
    func close(_ act: PersonAct) {
        act.scoped = false
        endIfLanded(act)
    }

    private func endIfLanded(_ act: PersonAct) {
        guard !act.scoped, act.pending == 0, !act.ended else { return }
        act.ended = true
        guard !act.refused else {
            #if DEBUG
            log("host: act: the input gate refused a dispatch of the person's act, which renews nothing")
            #endif
            return
        }
        guard state != .destroyed, booted else { return }
        apply(runtime.clipboard(0, 0xFFFF_FFFF, "", now: now()))
    }
}

#if os(iOS)
import UIKit

/// The acts the window's dispatch of one of the person's events opens (`ExactWindow.sendEvent`):
/// a touch's, at once, for each session whose view it lands in, so a tap that dispatches nothing
/// still renews; another event's (a key, a wheel, a pointer's), for each session it dispatches to,
/// as its first dispatch is made (`ExactSession.applyInput`). Each ends after the window's dispatch.
package final class WindowActs {
    /// The window's dispatch of the person's event under way, if any.
    package private(set) static var current: WindowActs?
    private var opened: [(session: ExactSession, act: PersonAct)] = []

    /// Dispatch `event` with `send`, its acts open around it.
    package static func dispatching(_ event: UIEvent, _ send: () -> Void) {
        let personal: Set<UIEvent.EventType> = [.touches, .presses, .scroll, .hover, .transform]
        guard current == nil, personal.contains(event.type) else { return send() }
        let acts = WindowActs()
        current = acts
        defer {
            current = nil
            for (session, act) in acts.opened { session.close(act) }
        }
        if event.type == .touches {
            let views = (event.allTouches ?? []).compactMap(\.view)
            for session in ExactApp.shared.sessions where views.contains(where: { session.presenter.mounts($0) }) {
                _ = acts.act(for: session)
            }
        }
        acts.dispatch(send)
    }

    /// `session`'s act in this dispatch, opened now if it has none.
    func act(for session: ExactSession) -> PersonAct {
        if let open = opened.first(where: { $0.session === session }) { return open.act }
        let act = PersonAct()
        opened.append((session, act))
        return act
    }

    /// Run the window's dispatch with each touched session's act current in it.
    private func dispatch(_ send: () -> Void) {
        func nest(_ index: Int) {
            guard index < opened.count else { return send() }
            opened[index].session.within(opened[index].act) { nest(index + 1) }
        }
        nest(0)
    }
}
#endif
