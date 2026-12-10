#if EXACT_INSPECT && os(iOS) && !targetEnvironment(macCatalyst)
// What the scroll-feel recorder's render inventories wait for before they read a screen at rest (LLP 1144 D7;
// host/apple/feel/render.m, which finds the class by its Objective-C name): the app's pictures on screen still loading
// and its paragraphs still rastering. A development build has it; nothing in Exact calls it.
import Foundation

@objc(FeelPendingWork)
public final class FeelPendingWork: NSObject {
    /// The pictures on screen still loading and the paragraphs still rastering in the session the developer menu
    /// serves, the app's own; -1 off the main thread or before there is one
    @objc public static func pending() -> Int {
        guard Thread.isMainThread else { return -1 }
        return MainActor.assumeIsolated {
            guard let session = DevMenu.session else { return -1 }
            return (session.rasters?.loadingOnScreen ?? 0) + session.presenter.textRasters.rastering
        }
    }
}
#endif
