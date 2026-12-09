import ExactCore
// @ref LLP 1114.008 D1
#if os(macOS)
import AppKit
package typealias PlatformAction = NSAccessibilityCustomAction
#else
import UIKit
package typealias PlatformAction = UIAccessibilityCustomAction
#endif

/// Identifies actions Exact installed on a native field or control so its
/// own actions survive a change to the referenced elements.
private final class ReferencedAction: PlatformAction {
    weak var owner: NodeView?
    var generation: UInt64 = 0
    var reference = ""
    var targetID: UInt32 = 0
}

extension NodeView {
    private func actionRefs(_ run: UInt32?) -> [String] {
        let attrs = run.map { presenter?.inlineText($0)?.props ?? [:] } ?? props
        return Self.idRefs(attrs["accessibilityActions"] ?? "")
    }

    private var actionVisible: Bool {
        #if os(macOS)
        return accessibilityVisible && !accessibilityHiddenByProp
        #else
        guard !authoredAriaHidden else { return false }
        if accessibilityVisible && !accessibilityElementsHidden { return true }
        guard accessibilityExposed, !authoredInert else { return false }
        return presenter?.navigation.tipItem(self)?.0.isEnabled == true || projectedReorderResponder(accessibility: true) != nil
        #endif
    }

    private func canOfferActions(from run: UInt32?) -> Bool {
        guard actionVisible else { return false }
        guard let run else { return true }
        guard let presenter, let source = presenter.inlineText(run) else { return false }
        return !source.hidden && !presenter.inlineHiddenFromAccessibility(source)
    }

    private func actionTarget(_ ref: String, from source: UInt32?) -> (node: NodeView, id: UInt32, name: String)? {
        guard let presenter, presenter.views[id] === self, let id = presenter.chrome.accessibilityID(ref),
              id != (source ?? self.id), let target = presenter.textHost(id), target.actionVisible else { return nil }
        if let run = presenter.inlineText(id) {
            guard target.canActivateInline(id), !presenter.inlineAriaUnavailable(id), !run.hidden,
                  !presenter.inlineHiddenFromAccessibility(run) else { return nil }
            let name = target.inlineName(run, text: target.paragraphText as NSString)
            return (target, id, name)
        }
        guard target.handlers.contains("press") || target.defaultLink != nil, !target.disabled, !target.ariaUnavailable else { return nil }
        return (target, id, target.actionName)
    }

    private var focusedActionID: UInt32? {
        #if os(macOS)
        guard let responder = window?.firstResponder else { return nil }
        return (responder as? InlineKeyView)?.id ?? (responder as? SvgKeyView)?.id ?? presenter?.keyTarget(responder)?.id
        #else
        return presenter?.focusedNode?.id
        #endif
    }

    private func referencedActions(from run: UInt32? = nil, offeredBy: NSObject? = nil) -> [ReferencedAction] {
        guard canOfferActions(from: run) else { return [] }
        let ownerID = id
        #if os(macOS)
        let generation: UInt64 = 0
        #else
        let generation = incarnation
        #endif
        var seen = Set<String>()
        return actionRefs(run).compactMap { ref in
            guard seen.insert(ref).inserted, let (_, id, name) = actionTarget(ref, from: run), !name.isEmpty else { return nil }
            let currentTarget = { [weak self] () -> (node: NodeView, id: UInt32, name: String)? in
                guard let self, self.id == ownerID, self.canOfferActions(from: run), self.actionRefs(run).contains(ref),
                      let target = self.actionTarget(ref, from: run), !target.name.isEmpty else { return nil }
                #if !os(macOS)
                guard generation != 0, self.incarnation == generation else { return nil }
                #endif
                return target
            }
            let press = { [weak self, weak offeredBy] (expected: UInt32?) in
                guard let self, let (node, id, _) = currentTarget(), expected == nil || expected == id, let presenter = self.presenter else { return false }
                let focusBefore = self.focusedActionID
                if id == node.id { presenter.press(id) }
                else if !node.activateInline(id) { return false }
                let focusAfter = self.focusedActionID
                var restore = focusBefore != id && focusAfter == id
                #if !os(macOS)
                // Disabling the pressed control may resign it before its handler returns.
                if focusAfter == nil, presenter.focusEvents.blurring == id, node.formDisabled {
                    let responder = FirstResponder.current
                    restore = responder == nil || responder === self.window
                }
                #endif
                if restore, self.id == ownerID, presenter.views[self.id] === self {
                    #if os(macOS)
                    let source = run.flatMap(presenter.inlineKeyView) ?? presenter.keyView(of: self)
                    self.window?.makeFirstResponder(source.acceptsFirstResponder ? source : nil)
                    let sourceElement: NSAccessibilityProtocol = (offeredBy as? NSAccessibilityProtocol) ?? self
                    sourceElement.setAccessibilityFocused(true)
                    #else
                    if generation != 0, self.incarnation == generation {
                        presenter.focusNode(self)
                        if presenter.focusedNode === node { self.window?.endEditing(true) }
                        UIAccessibility.post(notification: .layoutChanged, argument: offeredBy ?? self)
                    }
                    #endif
                }
                return true
            }
            #if os(macOS)
            let action = ReferencedAction(name: name) {
                guard let accepted = currentTarget()?.id else { return false }
                // Updating a control's AX properties inside AppKit's action callback can fail the client's request.
                DispatchQueue.main.async { _ = press(accepted) }
                return true
            }
            #else
            let action = ReferencedAction(name: name) { _ in press(nil) }
            #endif
            action.reference = ref
            action.owner = self
            action.generation = generation
            action.targetID = id
            return action
        }
    }

    func inlineName(_ run: InlineText, text: NSString) -> String {
        referencedLabel(run.props["accessibilityLabelledBy"]) ?? run.props["accessibilityLabel"].flatMap { $0.isEmpty ? nil : $0 } ?? spokenInlineText(in: run.range, source: text)
    }

    func hasReferencedAction(from run: UInt32? = nil) -> Bool {
        canOfferActions(from: run) && actionRefs(run).contains { actionTarget($0, from: run)?.name.isEmpty == false }
    }

    private var actionName: String {
        #if os(macOS)
        return authoredLabel ?? presenter?.controls.controls[id]?.accessibilityLabel() ?? accessibleName
        #else
        return authoredLabel ?? presenter?.controls.controls[id]?.accessibilityLabel ?? accessibilityLabel ?? accessibleName
        #endif
    }

    package func appendingActions(to platform: [PlatformAction]?, from run: UInt32? = nil, offeredBy: NSObject? = nil) -> [PlatformAction]? {
        guard run != nil || props["accessibilityActions"] != nil else { return platform }
        let actions = referencedActions(from: run, offeredBy: offeredBy)
        return actions.isEmpty ? platform : (platform ?? []) + actions
    }

    /// A native field or control answers for itself. Reconcile its list when
    /// a batch changes either end of the relation.
    func syncControlActions(_ control: PlatformView) {
        #if os(macOS)
        func sync(_ element: NSObject & NSAccessibilityProtocol) {
            if let actions = revisedActions(element.accessibilityCustomActions(), on: element) {
                element.setAccessibilityCustomActions(actions.isEmpty ? nil : actions)
            }
        }
        sync(control)
        // AppKit serves an NSButton or text field through its cell.
        if let cell = (control as? NSControl)?.cell { sync(cell) }
        #else
        syncProjectedActions(control)
        #endif
    }

    #if !os(macOS)
    package static func clearReferencedActions(from element: NSObject) {
        if let actions = element.accessibilityCustomActions, actions.contains(where: { $0 is ReferencedAction }) {
            element.accessibilityCustomActions = actions.filter { !($0 is ReferencedAction) }
        }
    }

    package func syncProjectedActions(_ control: NSObject) {
        if let actions = revisedActions(control.accessibilityCustomActions, on: control) {
            control.accessibilityCustomActions = actions.isEmpty ? nil : actions
        }
    }
    #endif

    private func revisedActions(_ assigned: [PlatformAction]?, on element: NSObject) -> [PlatformAction]? {
        let existing = assigned ?? []
        let old = existing.compactMap { $0 as? ReferencedAction }
        let new = referencedActions(offeredBy: element)
        guard !old.elementsEqual(new, by: { $0.owner === $1.owner && $0.generation == $1.generation && $0.targetID == $1.targetID && $0.reference == $1.reference && $0.name == $1.name }) else { return nil }
        return existing.filter { !($0 is ReferencedAction) } + new
    }

    #if !os(macOS)
    func childrenWithActions(_ children: [Any]?) -> [Any]? {
        guard !actionRefs(nil).isEmpty else { actionSummary = nil; return children }
        guard !isAccessibilityElement, field == nil, textArea == nil, presenter?.controls.controls[id] == nil,
              actionSummary != nil || hasReferencedAction() else { return children }
        let summary = actionSummary ?? ParagraphAccessibility(owner: self)
        actionSummary = summary
        summary.accessibilityFrameInContainerSpace = bounds
        summary.accessibilityLabel = accessibleName
        if let children { return [summary] + children }
        let ordered = Self.accessibilityOrder(subviews).compactMap { $0 as? NSObject }
        return [summary] + nativeAccessibilityElements(declared: ordered, visibleOnly: true)
    }
    #endif
}

#if os(macOS)
/// What `Presenter.tellLanding` tells VoiceOver on the turn after a commit.
struct VoiceOverLanding {
    var scheduled = false
    /// A menu whose rows held the focus closed: the focus it left is told.
    var focusReturns = false
    /// The trigger of a popover that closed with the focus where it was, and
    /// that focus owner: VoiceOver goes to the trigger while it still is.
    var invoker: NodeView?
    weak var invokerFocus: NSView?
    /// The focus at the last landing: one changed since was told by AppKit.
    weak var toldFocus: NSView?
}
#endif

/// The views whose props carry `accessibilityDisabled`, in every presenter,
/// noted as their props change: while there are none, no view is
/// unavailable to assistive technology, and `ariaUnavailable` answers
/// without walking a row's ancestors, which a list's fills asked for each
/// view they set props on. A view stays noted after its presenter lets it
/// go (an exiting view, a popped route UIKit still shows, a parked row keep
/// their props) until its props drop the prop, or it is freed, or its
/// presenter resets and it is in no window. Main thread only.
enum AriaCarriers {
    private struct Carrier { weak var view: NodeView?; let presenter: ObjectIdentifier }
    nonisolated(unsafe) private static var carriers: [ObjectIdentifier: Carrier] = [:]
    nonisolated(unsafe) private static var asked = 0
    /// Whether a view may carry it. Freed carriers are let go every so
    /// often, so one that went with its prop does not keep every walk on.
    static var any: Bool {
        guard !carriers.isEmpty else { return false }
        asked &+= 1
        if asked & 255 == 0 { prune() }
        return !carriers.isEmpty
    }
    static var count: Int { carriers.count }
    static func prune() {
        if carriers.values.contains(where: { $0.view == nil }) { carriers = carriers.filter { $0.value.view != nil } }
    }
    static func note(_ view: NodeView, of presenter: Presenter) {
        if view.props["accessibilityDisabled"] != nil { carriers[ObjectIdentifier(view)] = Carrier(view: view, presenter: ObjectIdentifier(presenter)) }
        else if !carriers.isEmpty { carriers.removeValue(forKey: ObjectIdentifier(view)) }
    }
    /// A reset presenter's carriers that are freed or out of every window.
    static func forget(presenter: Presenter) {
        let reset = ObjectIdentifier(presenter)
        carriers = carriers.filter { $0.value.view != nil && ($0.value.presenter != reset || $0.value.view?.window != nil) }
    }
}
