// UIKit applies every batch in the turn it arrives, as UIKit applies its own
// changes; only the Mac stages a large batch (LLP 1072 T13, §3.5).
#if os(iOS) || os(tvOS)
import UIKit
import ExactCore

extension Presenter {
    var revealsStage: Bool { false }
    var revealing: StagePlan? { get { nil } set {} }
    func stagePlan(_ batch: Batch) -> StagePlan? { nil }
    func prepare(_ plan: StagePlan, until deadline: CFTimeInterval) {}
    func abandon(_ plan: StagePlan?) {}
    func finishTeardown() {}
}

extension NodeView {
    var held: Bool { false }
}
#endif
