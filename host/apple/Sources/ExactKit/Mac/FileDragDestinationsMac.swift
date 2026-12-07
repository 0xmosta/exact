// AppKit drag and spring-loading destinations (`DropClipView`, presenter type registration,
// and native text editors forwarding drag and spring-loading callbacks to `FileDrag` and
// `SpringLoadMac`; LLP 1094.000 D15, LLP 1094.002 D2, D4, D5).
#if os(macOS)
import AppKit

/// A scroller's clip view: the one `NSDraggingDestination` and
/// `NSSpringLoadingDestination` Exact registers for a scroller and the native
/// tables in it (LLP 1094.000 D15, LLP 1094.002 D5).
package class DropClipView: NSClipView, NSSpringLoadingDestination {
    weak var presenter: Presenter?
    package var registeredTypes: [NSPasteboard.PasteboardType] = [] {
        didSet {
            guard registeredTypes != oldValue else { return }
            if registeredTypes.isEmpty { unregisterDraggedTypes() }
            else { registerForDraggedTypes(registeredTypes) }
        }
    }
    package var isDestination: Bool {
        get { !registeredTypes.isEmpty }
        set {
            let types = presenter?.registeredDragTypes.isEmpty == false ? presenter!.registeredDragTypes : FileDrag.baseTypes
            registeredTypes = newValue ? types : []
        }
    }
    package override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? [] }
    package override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? [] }
    package override func draggingExited(_ sender: NSDraggingInfo?) { FileDrag.exited(self, sender) }
    package override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        if let result = FileDrag.perform(self, sender) { return result }
        FileDrag.unclaimedDrop(sender)
        return false
    }
    package override func draggingEnded(_ sender: NSDraggingInfo) { FileDrag.ended(sender) }

    // MARK: NSSpringLoadingDestination (LLP 1094.002 D5)
    package func springLoadingEntered(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions {
        SpringLoadMac.entered(self, draggingInfo)
    }
    package func springLoadingUpdated(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions {
        SpringLoadMac.updated(self, draggingInfo)
    }
    package func springLoadingHighlightChanged(_ draggingInfo: NSDraggingInfo) {
        SpringLoadMac.highlightChanged(draggingInfo)
    }
    package func springLoadingActivated(_ activated: Bool, draggingInfo: NSDraggingInfo) {
        SpringLoadMac.activated(activated, draggingInfo)
    }
    package func springLoadingExited(_ draggingInfo: NSDraggingInfo) {
        SpringLoadMac.exited(draggingInfo)
    }
}

extension Presenter {
    /// The presenter's drag types, the base types with the plan's literal custom types
    /// (`dragTypes`) and those its mounted nodes name, registered on every `DropClipView`
    /// and every `NodeView` outside one as the set changes (LLP 1094.002 D4, D5)
    func syncDragDestinations() {
        let liveIds = Set(views.keys)
        loggedDropRuleProps = loggedDropRuleProps.filter { liveIds.contains($0.key) }
        for view in views.values {
            let pair = (view.props["dropAccept"], view.props["dropReject"])
            if pair.0 != nil || pair.1 != nil {
                let prev = loggedDropRuleProps[view.id]
                if prev?.0 != pair.0 || prev?.1 != pair.1 {
                    loggedDropRuleProps[view.id] = pair
                    for refusal in DragAccept.rule(of: view.props).refusals { session?.log(refusal) }
                }
            } else {
                loggedDropRuleProps[view.id] = nil
            }
        }
        let listens = views.values.contains {
            !$0.handlers.isDisjoint(with: FileDrag.events) || $0.props["springload"] != nil
        }
        let hovers = listens && views.values.contains {
            $0.handlers.contains("dragover")
                || $0.props["dropAccept"] != nil
                || $0.props["dropReject"] != nil
                || $0.props["springload"] != nil
        }
        if hovers { FileDrag.hovering.add(self) } else { FileDrag.hovering.remove(self) }
        guard listens || dragDestinations else { return }

        if listens && planDragTypes == nil,
           let types = session?.runtime.command(["command": "dragTypes"])["types"] as? [String] {
            planDragTypes = types
        }
        var customSet = Set<String>()
        for ty in planDragTypes ?? [] {
            if let apple = DragAccept.appleCustomType(ty) { customSet.insert(apple) }
        }
        for view in views.values {
            if let ty = view.props["dataTransferType"], let apple = DragAccept.appleCustomType(ty) {
                customSet.insert(apple)
            }
            if let raw = view.props["dropAccept"] {
                let (rule, _) = DragAccept.parseDropAcceptBound(raw)
                for ty in rule.customTypes {
                    if let apple = DragAccept.appleCustomType(ty) { customSet.insert(apple) }
                }
            }
        }
        let desiredTypes: [NSPasteboard.PasteboardType] = listens
            ? FileDrag.baseTypes + customSet.sorted().map { NSPasteboard.PasteboardType($0) }
            : []

        let typesChanged = desiredTypes != registeredDragTypes || listens != dragDestinations
        dragDestinations = listens
        registeredDragTypes = desiredTypes
        let clips = [viewport.contentView as? DropClipView] + views.values.map { $0.scroll?.contentView as? DropClipView }
        for clip in clips.compactMap({ $0 }) + dataTables.clips {
            clip.presenter = self
            clip.registeredTypes = desiredTypes
        }
        for view in views.values where !view.handlers.isDisjoint(with: FileDrag.events) || view.props["springload"] != nil || !view.registeredDraggedTypes.isEmpty {
            view.syncDropTypes(types: desiredTypes)
        }
        sidebar.syncDragTypes(desiredTypes)
        if listens || typesChanged { FileDrag.owe() }
    }

    /// Whether `node`'s verdict on `info` is copy, for the sidebar's spring loading in `ExactNavigation`
    package func acceptsDrag(_ node: NodeView, _ info: NSDraggingInfo) -> Bool {
        FileDrag.accepts(node, info)
    }
}

// The native text editors forward their drag callbacks (LLP 1094.002 D2, D4, D5). Where Exact takes the drag
// or refuses it, Exact answers and `super` is not called; where Exact leaves the editor its native editing
// (`nil`), `super` answers and its result settles `OwnDrag`. `NSSpringLoadingDestination` goes to
// `SpringLoadMac`, which offers no spring loading while native editing owns the drag.
extension TextArea: NSSpringLoadingDestination {
    package override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingEntered(sender) }
    package override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingUpdated(sender) }
    package override func draggingExited(_ sender: NSDraggingInfo?) { FileDrag.exited(self, sender); super.draggingExited(sender) }
    package override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { FileDrag.prepare(self, sender) ?? super.prepareForDragOperation(sender) }
    package override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        if let taken = FileDrag.performOnField(self, sender) { return taken }
        let ok = super.performDragOperation(sender)
        FileDrag.nativeFieldPerformed(sender, delivered: ok)
        return ok
    }
    package override func concludeDragOperation(_ sender: NSDraggingInfo?) { FileDrag.concludeOnField(self, sender) { super.concludeDragOperation(sender) } }
    package func springLoadingEntered(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.entered(self, draggingInfo) }
    package func springLoadingUpdated(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.updated(self, draggingInfo) }
    package func springLoadingHighlightChanged(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.highlightChanged(draggingInfo) }
    package func springLoadingActivated(_ activated: Bool, draggingInfo: NSDraggingInfo) { SpringLoadMac.activated(activated, draggingInfo) }
    package func springLoadingExited(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.exited(draggingInfo) }
}

extension FieldEditor: NSSpringLoadingDestination {
    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingEntered(sender) }
    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingUpdated(sender) }
    override func draggingExited(_ sender: NSDraggingInfo?) { FileDrag.exited(self, sender); super.draggingExited(sender) }
    override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { FileDrag.prepare(self, sender) ?? super.prepareForDragOperation(sender) }
    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        if let taken = FileDrag.performOnField(self, sender) { return taken }
        let ok = super.performDragOperation(sender)
        FileDrag.nativeFieldPerformed(sender, delivered: ok)
        return ok
    }
    override func concludeDragOperation(_ sender: NSDraggingInfo?) { FileDrag.concludeOnField(self, sender) { super.concludeDragOperation(sender) } }
    func springLoadingEntered(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.entered(self, draggingInfo) }
    func springLoadingUpdated(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.updated(self, draggingInfo) }
    func springLoadingHighlightChanged(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.highlightChanged(draggingInfo) }
    func springLoadingActivated(_ activated: Bool, draggingInfo: NSDraggingInfo) { SpringLoadMac.activated(activated, draggingInfo) }
    func springLoadingExited(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.exited(draggingInfo) }
}

extension Field: NSSpringLoadingDestination {
    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingEntered(sender) }
    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { FileDrag.moved(self, sender) ?? super.draggingUpdated(sender) }
    override func draggingExited(_ sender: NSDraggingInfo?) { FileDrag.exited(self, sender); super.draggingExited(sender) }
    override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { FileDrag.prepare(self, sender) ?? super.prepareForDragOperation(sender) }
    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        if let taken = FileDrag.performOnField(self, sender) { return taken }
        let ok = super.performDragOperation(sender)
        FileDrag.nativeFieldPerformed(sender, delivered: ok)
        return ok
    }
    override func concludeDragOperation(_ sender: NSDraggingInfo?) { FileDrag.concludeOnField(self, sender) { super.concludeDragOperation(sender) } }
    func springLoadingEntered(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.entered(self, draggingInfo) }
    func springLoadingUpdated(_ draggingInfo: NSDraggingInfo) -> NSSpringLoadingOptions { SpringLoadMac.updated(self, draggingInfo) }
    func springLoadingHighlightChanged(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.highlightChanged(draggingInfo) }
    func springLoadingActivated(_ activated: Bool, draggingInfo: NSDraggingInfo) { SpringLoadMac.activated(activated, draggingInfo) }
    func springLoadingExited(_ draggingInfo: NSDraggingInfo) { SpringLoadMac.exited(draggingInfo) }
}
#endif
