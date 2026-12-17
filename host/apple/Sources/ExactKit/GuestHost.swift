// The apps a page hosts: a node of the reserved module tag `exact-app_experimental` runs a compiled plan (its `plan`
// prop, in base64), with its TypeScript's bytecode and module receipt where it has them (`logic`, `receipt`), as a
// guest app, in a session of its own (`ExactApp.makeGuestSession`) shown by an embedded `ExactView` on the node's
// content box. A guest boots with no data, store or I/O (`ExactSession.bootGuest`): it runs in a sandbox, and LLP 1217
// states what that guarantees and what it does not. One with a `guestKey` is kept, paused, with its state, when its
// node leaves (a list's row scrolled away), and comes back when a node with the same key and plan shows; the newest
// few are kept, and none past a memory warning. iOS only: elsewhere the node stays empty.
//
// Guest apps are experimental, as their tag's name says: the tag, its props and what a guest can do may change or be
// removed.
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

package final class GuestHost {
    unowned let session: ExactSession

    init(session: ExactSession) {
        self.session = session
        #if os(iOS)
        memoryWarning = NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.dropKept() }
        }
        #endif
    }

    deinit {
        #if os(iOS)
        memoryWarning.map(NotificationCenter.default.removeObserver)
        #endif
    }

    /// The reserved module tag of an app a page hosts, whose name says that guest apps are experimental
    package static let tag = "exact-app_experimental"

    /// Whether `owner` is an app a page hosts: a module view of the reserved tag
    package static func hosts(_ owner: NodeView) -> Bool { owner.props["nativeViewModuleName"] == tag }

    #if os(iOS)
    private final class Guest {
        let session: ExactSession
        let view: ExactView
        let code: GuestCode
        let key: String
        let title: String
        var booted = false

        init(session: ExactSession, code: GuestCode, key: String, title: String) {
            self.session = session
            view = ExactView(session: session, embedded: true)
            self.code = code
            self.key = key
            self.title = title
        }
    }

    private var guests: [UInt32: Guest] = [:]
    /// The title shown in a node whose plan could not run, with what it was given, so a later prop leaves it be
    private var refused: [UInt32: (label: UILabel, code: GuestCode?, title: String)] = [:]
    /// Guests whose nodes left, newest last, by key
    private var kept: [Guest] = []
    private static let keptLimit = 6
    private var memoryWarning: NSObjectProtocol?

    package func owns(_ owner: NodeView) -> Bool { guests[owner.id] != nil || refused[owner.id] != nil }

    /// `owner`'s props are set: its guest boots, or a new one for a new plan or key, or a kept one comes back
    package func update(_ owner: NodeView) {
        let props = (try? JSONSerialization.jsonObject(with: Data((owner.props["nativeViewProps"] ?? "{}").utf8))) as? [String: Any] ?? [:]
        let title = props["appTitle"] as? String ?? "App"
        let key = props["guestKey"] as? String ?? ""
        // A guest hosts no guest
        let code = session.isGuest ? nil : GuestCode(props)
        if let guest = guests[owner.id], guest.code == code, guest.key == key { return }
        if let shown = refused[owner.id], shown.code == code, shown.title == title { return }
        // A key swapped on the same node keeps the guest it showed; a new plan for the same key replaces it
        remove(owner.id, keeping: guests[owner.id].map { $0.key != key } ?? false)
        guard let code else { return refuse(owner, code: nil, title: title) }
        if !key.isEmpty, let index = kept.firstIndex(where: { $0.key == key }) {
            let guest = kept.remove(at: index)
            if guest.code == code { return attach(guest, to: owner) }
            guest.session.destroy()
        }
        let guest = Guest(session: session.app.makeGuestSession(label: "\(session.label)/app-\(owner.id)"), code: code, key: key, title: title)
        attach(guest, to: owner)
        boot(guest, in: owner)
    }

    /// `owner`'s box changed: its guest fills the content box, and boots once that has a size
    package func laidOut(_ owner: NodeView) {
        refused[owner.id]?.label.frame = owner.contentBox()
        guard let guest = guests[owner.id] else { return }
        guest.view.frame = owner.contentBox()
        if guest.booted { guest.view.fit() } else { boot(guest, in: owner) }
    }

    /// The node `id` left: its guest is kept by its key, else ends
    package func destroy(id: UInt32) { remove(id, keeping: true) }

    /// The page ends or reloads: every guest ends with it
    package func destroyAll() {
        for id in Array(guests.keys) { remove(id, keeping: false) }
        for shown in refused.values { shown.label.removeFromSuperview() }
        refused.removeAll()
        dropKept()
    }

    private func dropKept() {
        kept.forEach { $0.session.destroy() }
        kept.removeAll()
    }

    private func attach(_ guest: Guest, to owner: NodeView) {
        guests[owner.id] = guest
        guest.view.frame = owner.contentBox()
        (owner.clipBox ?? owner).addSubview(guest.view)
        guest.view.page = session.presenter
        if guest.booted { guest.view.fit() }
    }

    /// The guest boots once its view has a size, never inside the page's own batch: that waits for the next turn
    private func boot(_ guest: Guest, in owner: NodeView) {
        let size = guest.view.bounds.size
        guard !guest.booted, size.width > 0, size.height > 0 else { return }
        if session.presenter.applying {
            DispatchQueue.main.async { [weak self, weak owner] in
                guard let self, let owner, self.guests[owner.id] === guest else { return }
                self.boot(guest, in: owner)
            }
            return
        }
        guest.booted = true
        if guest.session.bootGuest(guest.code, size: size).error != nil {
            remove(owner.id, keeping: false)
            refuse(owner, code: guest.code, title: guest.title)
        }
    }

    private func remove(_ id: UInt32, keeping: Bool) {
        refused.removeValue(forKey: id)?.label.removeFromSuperview()
        guard let guest = guests.removeValue(forKey: id) else { return }
        guest.view.removeFromSuperview()
        guard keeping, guest.booted, !guest.key.isEmpty else { return guest.session.destroy() }
        kept.removeAll { other in
            guard other.key == guest.key else { return false }
            other.session.destroy()
            return true
        }
        kept.append(guest)
        while kept.count > Self.keptLimit { kept.removeFirst().session.destroy() }
    }

    /// A plan that cannot run here (missing, made by another Exact, or with TypeScript this app cannot run) shows the
    /// app's title in its place
    private func refuse(_ owner: NodeView, code: GuestCode?, title: String) {
        let label = UILabel()
        label.text = title
        label.textAlignment = .center
        label.textColor = .secondaryLabel
        label.font = .preferredFont(forTextStyle: .footnote)
        label.frame = owner.contentBox()
        (owner.clipBox ?? owner).addSubview(label)
        refused[owner.id] = (label, code, title)
    }
    #else
    package func owns(_ owner: NodeView) -> Bool { false }
    package func update(_ owner: NodeView) {}
    package func laidOut(_ owner: NodeView) {}
    package func destroy(id: UInt32) {}
    package func destroyAll() {}
    #endif
}

extension ExactApp {
    /// A guest app's session: kept out of the app's sessions, so neither the dev loop nor an update gives it the
    /// app's plan, and out of the app's pushes, host events and shared store
    package func makeGuestSession(label: String) -> ExactSession {
        ExactSession(app: self, label: label, isGuest: true)
    }
}

/// What a guest app runs: its plan, and its TypeScript's module receipt and bytecode, empty for a Contract app.
/// Nil for props without a plan, or with one or bytecode that is not base64.
package struct GuestCode: Equatable {
    let plan: Data, receipt: Data, logic: Data

    init?(_ props: [String: Any]) {
        guard let plan = (props["plan"] as? String).flatMap({ Data(base64Encoded: $0) }) else { return nil }
        let text = props["logic"] as? String ?? ""
        guard let logic = text.isEmpty ? Data() : Data(base64Encoded: text) else { return nil }
        (self.plan, self.logic) = (plan, logic)
        receipt = Data((props["receipt"] as? String ?? "").utf8)
    }
}

extension ExactSession {
    /// Boot a guest app from its code at `size`: the runtime's guest boot, with no store or I/O (`Runtime.bootPlan`),
    /// and none of the app's start location, dev generation, share claim or profile resolver
    @discardableResult
    package func bootGuest(_ code: GuestCode, size: CGSize) -> Batch {
        let started = CACurrentMediaTime()
        primePreferences()
        primeTime()
        let checkpoint = text.checkpoint()
        let batch = runtime.bootPlan(code.plan, width: size.width, height: size.height, guest: (code.receipt, code.logic))
        if batch.error == nil { committedViewportSize = size } else { text.restore(checkpoint) }
        return finishBoot(batch, started: started)
    }

    /// Whether a guest app keeps command `name`: its page's own (dialogs, popovers, focus and selection in its fields,
    /// scrolling inside it, haptics), never the app's (a reload, pickers, sharing, files, permissions, the window's)
    static func guestKeeps(_ name: String, _ args: [Any]) -> Bool {
        switch name {
        case "haptic", "blur", "selectText", "setSelectionRange", "setRangeText", "removeAllRanges", "cancelReorder", "showPopover",
             "hidePopover", "togglePopover", "showModal", "scrollIntoView", "scrollToFragment", "format", "postMessage": true
        case "focus": !args.isEmpty
        case "close": args.first is String
        case "scrollBy": args.count == 3 && args.first is String
        default: false
        }
    }

    /// A kept guest away from its node (`GuestHost`): its clock, timers and frames wait until it shows again
    package var pausedAsGuest: Bool {
        #if os(iOS) || os(tvOS)
        isGuest && view?.window == nil
        #else
        false
        #endif
    }
}

#if os(iOS) || os(tvOS)
extension Presenter {
    /// The presenter that keeps a field above the keys: a guest's page's, whose scrollers hold the guest, else this one
    var revealOwner: Presenter? { session?.isGuest == true ? session?.view?.page : self }

    /// A press's end of editing, `endEditing(pressed:)`: in a guest whose own editing it ends none of, its page's, as
    /// a press on the page would end it. A guest's `blur` command stays its own.
    @discardableResult
    package func endEditingForPress(_ view: UIView?) -> Bool {
        if endEditing(pressed: view) { return true }
        guard let page = revealOwner, page !== self else { return false }
        return page.endEditing(pressed: view)
    }
}

extension NodeView {
    /// Whether a guest app's view lies between `view` and `top`, its ancestor: a touch or a long press there is the
    /// guest's. A `view` outside `top`, such as one in a guest's own popover, is not.
    package static func inGuest(_ view: UIView?, below top: UIView) -> Bool {
        var guest = false, at = view
        while let current = at {
            if current === top { return guest }
            if let page = current as? ExactView, page.embedded { guest = true }
            at = current.superview
        }
        return false
    }
}
#endif
