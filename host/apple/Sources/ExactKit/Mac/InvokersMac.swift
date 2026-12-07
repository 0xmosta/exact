#if os(macOS)
import AppKit

extension MenuHost {
    /// Keep a bubbled handler's invocation separate from this click's button, and
    /// pass neutral input when `touched` is inside a painted `NSMenu` substitute.
    func activating(from touched: NodeView, pressing target: NodeView?, inline: UInt32? = nil, _ press: (PressInput?) -> Void) {
        let input: PressInput? = inSubstitutedMenu(touched) ? .neutral : nil
        guard let presenter else { return press(input) }
        let source = presenter.activationButton(from: touched, inline: inline)
        guard source !== target else { return press(input) }
        let token = source?.pressMoves, previous = invocationOwner
        invocationOwner = target
        press(input)
        invocationOwner = previous
        guard let source, source.pressMoves == token, presenter.views[source.id] === source else { return }
        let bubbled = source.inert && !source.authoredInert
        presenter.dialogs.command(source, bubbled: bubbled)?()
        command(source, bubbled: bubbled)?()
    }
}
#endif
