// The session's update on AppKit (LLP 1123 D2): what the session view reports in the document's space, which the boxes
// outside every owner read, sampled from the same AppKit values as an owner's update (`OwnerUpdateMac`).
#if os(macOS)
import AppKit

extension Presenter {
    /// The session's update for the session view `view`, in the document's space as the kernel reads each field.
    ///
    /// The band is the session view's safe area, the title bar and toolbar over a full-size content view, in CSS pixels
    /// at the page's zoom: the page's viewport fills the view and fits nothing inside its safe area, so the document
    /// covers all of it. For the same reason the session has no margins on AppKit (LLP 1123 D13, D17). The chain and the
    /// relations are the view's, as an owner's are, the session view among them, and the configuration is its window's.
    /// AppKit has no software keyboard and no reserved regions, so neither is reported, nor a keyboard policy; no window
    /// map is reported, as on iOS.
    package func sessionUpdate(of view: NSView) -> SessionUpdateWire {
        var update = SessionUpdateWire()
        let sampled = OwnerUpdateMac.sample(view, session: view)
        let zoom = max(viewport.magnification, 0.01), safe = view.safeAreaInsets
        update.band = .init(top: safe.top / zoom, right: safe.right / zoom, bottom: safe.bottom / zoom, left: safe.left / zoom)
        update.chain = sampled.chain
        update.relations = sampled.relations
        update.configuration = sampled.configuration
        return update
    }
}
#endif
