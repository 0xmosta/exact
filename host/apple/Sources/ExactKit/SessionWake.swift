// A session booted with no view presented (LLP 1133.017 D7), for what
// launches the app with no scene: a wake, a notification's background action
// or a tool call. Core, since each of those families boots through it.
#if os(iOS)
import OSLog
import UIKit

extension ExactSession {
    /// Boot for a wake that found no module ready: the plan at the screen's
    /// size, its page hidden, then at once what first pixel opens on a
    /// launch with a view (the app's module, its extensions, the data
    /// module), since nothing presents and no pixel waits. A launch in the
    /// background may connect a scene, whose view is never drawn there, so a
    /// session already booted under one is opened the same way. A view that
    /// is attached or drawn later takes the session as it stands, and its
    /// next layout tells the runner its size and insets.
    ///
    /// On first activation, `firstDrawMs` records its time, and the
    /// update store's after-pixel check runs in the wake. In front, a wake
    /// waits for first pixel, as every event of a launch with a view does.
    public func bootForWake(allowingInactive: Bool = false) {
        let appState = UIApplication.shared.applicationState
        guard state != .destroyed, appState == .background || (allowingInactive && appState == .inactive && view == nil) else { return }
        let started = ExactEnv.wall()
        if !booted {
            // A speculative boot the scene started is this boot
            if finishPreboot() == nil { boot(size: UIScreen.main.bounds.size) }
            guard booted else { return Self.wakeLog("wakes: the boot with no view was refused: \(bootError ?? "?")") }
            Self.wakeLog("wakes: booted \(view == nil ? "with no view" : "under an undrawn view") in \(Int(ExactEnv.wall() - started)) ms")
        }
        guard activatedGeneration != generation else { return }
        activatedWithoutView = true
        Self.wakeLog("wakes: the module and the data open for the wake, \(view == nil ? "no view" : "a view") attached")
        firstDrawn(generation: generation, token: updateToken)
    }

    /// A line to every live session's journal and the system log, as the
    /// wakes family journals.
    private static func wakeLog(_ line: String) {
        ExactApp.shared.sessions.filter { $0.state != .destroyed }.forEach { $0.log(line) }
        Logger(subsystem: "dev.exact", category: "wakes").notice("\(line, privacy: .public)")
    }
}
#endif
