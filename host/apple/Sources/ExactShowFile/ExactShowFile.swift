// File preview (LLP 1069.012, the roster's `show_file`): Apple's Quick Look
// preview (`QuickLook` / `QuickLookUI`), split from `ExactSharing` so links
// and `share(…)` do not pull Quick Look's framework closure into launch.
import ExactKit

public enum ExactShowFile {
    public static func install() {
        ShowFileLink.installed = BuiltInShowFile()
    }
}

private final class BuiltInShowFile: ShowFileHosting {
    func showFile(_ session: ExactSession, _ args: [Any], source: UInt32?) {
        session.showFile(args, source: source)
    }
    func sessionDestroyed(_ session: ExactSession) {
        ShowFilePreview.sessionDestroyed(session)
    }
    #if EXACT_AGENT
    func answered(_ session: ExactSession, _ reply: [String: Any]) {
        ShowFilePreview.answered(reply, in: session)
    }
    #if os(iOS)
    func agentBack(_ session: ExactSession) -> Bool {
        ShowFilePreview.agentBack(in: session)
    }
    func arriving(_ session: ExactSession) -> Bool {
        ShowFilePreview.arriving(in: session)
    }
    #endif
    #endif
}
