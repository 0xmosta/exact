// The person's swipe back is their act (LLP 1123 D6). UIKit begins the swipe's transition after the window's
// dispatch of the touch its pop recognizer recognized, so the touch's act is over by then: the transition opens its
// own act where one of the stack's pop recognizers is tracking the person's finger, which an interactive pop the app
// drives has none of. The act rides the transition to its end, the end's deferrals included (a departing search
// field's end of editing, a split's move, a paired split's projection), and ends once the owners' sample has been
// told there (`completeTransition`, or `settleSplitProjection` for a paired split's column): after the Back a
// committed swipe takes has landed, or the geometry a swipe let go restores.
#if os(iOS) || os(tvOS)
import UIKit
import ExactKit

extension NavigationHost {
    /// Run `end` at `transition`'s end, inside the act of the person's swipe that began it, if one did.
    func endingSwipe(_ transition: UIViewControllerTransitionCoordinator, on nav: UINavigationController,
                     _ end: @escaping (_ cancelled: Bool) -> Void) {
        let carried = swipeAct(transition, on: nav)
        transition.animate(alongsideTransition: nil) { context in
            guard let carried else { return end(context.isCancelled) }
            carried.run { end(context.isCancelled) }
        }
    }

    /// The act of the person's swipe that began `transition` on `nav`, opened and carried to what runs at the
    /// transition's end; nil where no swipe began it.
    func swipeAct(_ transition: UIViewControllerTransitionCoordinator, on nav: UINavigationController) -> CarriedAct? {
        transition.initiallyInteractive && swiping(nav) ? presenter.personAct { CarriedAct(in: presenter.session) } : nil
    }

    /// Whether the person's finger drives one of `nav`'s pop recognizers, from the edge or, on iOS 26, the content.
    private func swiping(_ nav: UINavigationController) -> Bool {
        #if os(iOS)
        var recognizers = [nav.interactivePopGestureRecognizer]
        if #available(iOS 26.0, *) { recognizers.append(nav.interactiveContentPopGestureRecognizer) }
        return recognizers.contains { $0.map { [.began, .changed, .ended].contains($0.state) } == true }
        #else
        return false
        #endif
    }
}
#endif
