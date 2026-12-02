// The first root's `overscan` as its screen's overscan compensation on tvOS (LLP 1123 D16).
#if os(tvOS)
import UIKit

extension Presenter {
    /// Asks the session's screen for the first root's `overscan`, or withdraws the ask: when a batch changes it and
    /// when the session view moves between windows (`ExactView.didMoveToWindow`), as a batch can come before the view
    /// has a window and the view can leave its window with no batch. A change of the screen's compensation samples this
    /// session's owners again, whose updates report it (D6's `chrome.overscan`) whether or not their geometry moves; another
    /// session on the screen that asked for none reports it with its next sample.
    func compensateOverscan() {
        let screen = session?.view?.window?.windowScene?.screen
        let mode = OverscanClaims.mode(overscanWord)
        var wrote = false
        if let held = overscanScreen, held !== screen || mode == nil {
            wrote = OverscanClaims.withdraw(self, from: held)
            overscanScreen = nil
        }
        if let screen, let mode {
            wrote = OverscanClaims.ask(self, mode, of: screen) || wrote
            overscanScreen = screen
        }
        if wrote { owners.publish() }
    }
}

/// Each screen's overscan compensation as the sessions on it ask for it (LLP 1123 D16), since tvOS keeps one for the
/// screen: the latest ask applies, and once none asks the screen takes back the compensation it had before the first.
enum OverscanClaims {
    private struct Claims {
        var own: UIScreen.OverscanCompensation
        var asks: [(asker: ObjectIdentifier, mode: UIScreen.OverscanCompensation)]
    }
    nonisolated(unsafe) private static var screens: [ObjectIdentifier: Claims] = [:]

    /// The mode an `overscan` word names; `nil` unsaid, and for a word the compiler did not see, a bound one.
    static func mode(_ word: String?) -> UIScreen.OverscanCompensation? {
        switch word {
        case "scale": .scale
        case "inset-bounds": .insetBounds
        case "none": UIScreen.OverscanCompensation.none
        default: nil
        }
    }

    /// Whether the ask changed the screen's compensation.
    static func ask(_ asker: AnyObject, _ mode: UIScreen.OverscanCompensation, of screen: UIScreen) -> Bool {
        let key = ObjectIdentifier(screen), id = ObjectIdentifier(asker)
        var claims = screens[key] ?? Claims(own: screen.overscanCompensation, asks: [])
        claims.asks.removeAll { $0.asker == id }
        claims.asks.append((id, mode))
        screens[key] = claims
        return apply(mode, to: screen)
    }

    /// Whether the withdrawal changed the screen's compensation.
    static func withdraw(_ asker: AnyObject, from screen: UIScreen) -> Bool {
        let key = ObjectIdentifier(screen), id = ObjectIdentifier(asker)
        guard var claims = screens[key] else { return false }
        claims.asks.removeAll { $0.asker == id }
        screens[key] = claims.asks.isEmpty ? nil : claims
        return apply(claims.asks.last?.mode ?? claims.own, to: screen)
    }

    private static func apply(_ mode: UIScreen.OverscanCompensation, to screen: UIScreen) -> Bool {
        guard screen.overscanCompensation != mode else { return false }
        screen.overscanCompensation = mode
        return true
    }
}
#endif
