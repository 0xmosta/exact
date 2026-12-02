// @ref LLP 1069.001 D5 — `input type="range"` is an `NSSlider`: HTML's
// `input` as the knob moves, `change` on release or a discrete step, each value
// clamped and snapped to `step` as HTML sanitizes it, and the knob with it. The bound
// value is written into it when it changes or the range's own action commits
// it, as the web build writes an input's `value`: an action that has not
// written it leaves the knob where the person put it (LLP 1069.001 D4).
#if os(macOS)
import AppKit
import ExactKit

extension ControlHost {
    func makeRange() -> NSControl {
        let slider = SliderMac(value: 0, minValue: 0, maxValue: 100, target: nil, action: nil)
        slider.isContinuous = true
        return slider
    }

    func configureRange(_ slider: NSSlider, _ owner: NodeView) {
        let range = RangeSpec(owner.props)
        let native = slider as? SliderMac
        let min = owner.props["min"], max = owner.props["max"]
        let previous = native?.authoredBounds
        if previous == nil || previous?.min != min { slider.minValue = range.min }
        // HTML clamps max to min, so changing min alone can also move the upper bound.
        if previous?.max != max || previous?.upper != range.max { slider.maxValue = range.max }
        native?.authoredBounds = (min, max, range.max)
        let bound = owner.props["value"] ?? ""
        // Under a drag the knob takes only what the range's own action
        // committed (`rangeChanged`); another write waits for the release.
        let held = NSApp.currentEvent?.type == .leftMouseDragged && delivering?.id != owner.id
        if !held, appliedRange[owner.id] != bound || writtenValues.contains(owner.id) {
            writtenValues.remove(owner.id)
            appliedRange[owner.id] = bound
            let shown = range.shown(owner.props)
            if slider.doubleValue != shown { slider.doubleValue = shown }
        }
        // A value set inside the knob's tracking draws only when asked to.
        slider.needsDisplay = true
        slider.setAccessibilityValue(RangeSpec.format(range.sanitize(slider.doubleValue)))
        native?.shown = slider.doubleValue
    }

    /// Mouse tracking defers `change` until release; keyboard and accessibility steps commit at once.
    func rangeChanged(_ slider: NSSlider) {
        let id = UInt32(slider.tag)
        guard let owner = presenter.views[id] else { return }
        let value = RangeSpec.format(RangeSpec(owner.props).sanitize(slider.doubleValue))
        // Snap the knob here: AppKit's own stepping draws a tick mark for every step
        if let snapped = Double(value), slider.doubleValue != snapped { slider.doubleValue = snapped }
        // Accessibility actions have no event of their own: currentEvent may be unrelated.
        let tracking = NSApp.currentEvent.map { $0.type == .leftMouseDown || $0.type == .leftMouseDragged } ?? false
        if value != lastRange[id] {
            deliver(id, value, input: true, change: false)
            // What the knob shows now, which the action may have committed:
            // the next move away from it is reported, the same value again too.
            lastRange[id] = RangeSpec.format(RangeSpec(owner.props).sanitize(slider.doubleValue))
        }
        if !tracking {
            lastRange[id] = nil
            deliver(id, RangeSpec.format(RangeSpec(owner.props).sanitize(slider.doubleValue)), input: false, change: true)
            if let owner = presenter.views[id] { configureRange(slider, owner) }
        }
        (slider as? SliderMac)?.shown = slider.doubleValue
    }

    /// The agent's `type <range> <n>` (D9): the value a drag released
    /// there reports, `input` then `change`.
    func typeRange(_ slider: NSSlider, _ node: NodeView, _ text: String) -> [String: Any] {
        guard let n = Double(text.trimmingCharacters(in: .whitespaces)), n.isFinite else { return ["error": "\"\(text)\" is not a number"] }
        let value = RangeSpec.format(RangeSpec(node.props).sanitize(n))
        slider.doubleValue = Double(value) ?? slider.doubleValue
        deliver(node.id, value, input: true, change: true)
        if let owner = presenter.views[node.id] { configureRange(slider, owner) }
        // What it shows, as the web's reply says.
        return ["typed": Int(node.id), "value": RangeSpec.format(RangeSpec(node.props).sanitize(slider.doubleValue)), "delivery": "host-activation", "native": "control"]
    }
}

/// A range's slider, AppKit's own, but for a Control-click its node's
/// `contextmenu` answers (X85, `contextClicked`).
final class SliderMac: NSSlider, AccentControl {
    fileprivate var authoredBounds: (min: String?, max: String?, upper: Double)?
    private let accent = ControlAccent()
    override var trackFillColor: NSColor? { didSet { accent.nativeFill = trackFillColor } }
    func applyAccent(_ color: NSColor?) {
        accent.apply(color, current: trackFillColor) { super.trackFillColor = $0 }
    }

    override class var cellClass: AnyClass? { get { SliderCellMac.self } set {} }
    override func accessibilityAttributeValue(_ attribute: NSAccessibility.Attribute) -> Any? {
        if attribute == .enabled, ariaUnavailableFromNode { return false }
        return super.accessibilityAttributeValue(attribute)
    }
    /// The value Exact last left the knob showing (`configureRange`, `rangeChanged`).
    fileprivate var shown: Double?
    private var tracking = false
    override func mouseDown(with event: NSEvent) {
        if contextClicked(event) { return }
        tracking = true
        defer { tracking = false }
        super.mouseDown(with: event)
    }
    /// On macOS 27, about a quarter second after a press whose tracking
    /// ended at once (the agent's), AppKit writes the pressed value again
    /// through no setter and with no action, over a value the range's own
    /// action committed meanwhile. The knob keeps what Exact left it showing.
    override func viewWillDraw() {
        if !tracking, let shown, doubleValue != shown { doubleValue = shown }
        super.viewWillDraw()
    }
}
#endif
