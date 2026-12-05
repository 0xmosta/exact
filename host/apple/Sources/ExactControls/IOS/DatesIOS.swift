// @ref LLP 1069.001 D5 — `input type="date|time|datetime-local"` is a
// `UIDatePicker` in its compact style: the value in place, the calendar or
// wheel on a tap, formatted in the reported locale. HTML's values carry no
// zone, so the picker reads and writes them at UTC and never converts; a
// choice is HTML's `input` then `change`. The bound value is written into it
// when it changes, as the web build writes an input's `value`: an action
// that has not written it yet (a `send` whose reply is in flight) leaves the
// person's choice showing (x2apps kanban2 #5).
#if os(iOS)
import UIKit
import ExactKit

extension ControlHost {
    func makeDate(_ kind: String) -> UIControl {
        let picker = BoundDatePicker()
        picker.host = self
        picker.preferredDatePickerStyle = .compact
        picker.datePickerMode = kind == "date" ? .date : kind == "time" ? .time : .dateAndTime
        picker.timeZone = DateValue.utc
        picker.addTarget(self, action: #selector(dateChanged(_:)), for: .valueChanged)
        picker.addTarget(self, action: #selector(dateBegan(_:)), for: .editingDidBegin)
        picker.addTarget(picker, action: #selector(BoundDatePicker.openEmpty), for: .touchUpInside)
        return picker
    }

    /// What a tap requires once its own callback has run (`activate`): the
    /// focus handler may have replaced, detached or disabled the picker.
    private func canAcceptDate(_ picker: UIDatePicker, _ owner: NodeView) -> Bool {
        presenter.views[owner.id] === owner && controls[owner.id] === picker && picker.window != nil
            && picker.isEnabled && !owner.disabled && !owner.inert
    }

    /// The compact picker opens its calendar or wheel: the press's focus
    /// decision, as a press elsewhere makes it, so the text editing under way
    /// ends and the keyboard does not stay behind the popover (LLP 1116.019 D5).
    @objc func dateBegan(_ picker: UIDatePicker) {
        guard let owner = presenter.views[UInt32(picker.tag)] else { return }
        owner.focusForPress(target: owner)?.dispatched()
        // UIKit sends no valueChanged for the value its picker opens on: an empty time or datetime
        // accepts it on opening, as Safari does; an empty date opens Exact's calendar (`openEmpty`).
        guard let picker = picker as? BoundDatePicker, picker.datePickerMode != .date, picker.empty,
              canAcceptDate(picker, owner), let kind = kinds[owner.id] else { return }
        picker.setDate(DateValue.initial(kind, minimum: picker.minimumDate, maximum: picker.maximumDate), animated: false)
        dateChanged(picker)
    }

    /// Opens Exact's calendar for an empty date. The picker's targets hear
    /// `.editingDidBegin` before it, on which `dateBegan` makes the press's
    /// focus decision, and `.editingDidEnd` once it closes, as around UIKit's.
    func beginEmptyDate(_ picker: BoundDatePicker) -> Bool {
        precondition(picker.datePickerMode == .date, "only a date opens Exact's calendar")
        guard let owner = presenter.views[UInt32(picker.tag)], canAcceptDate(picker, owner) else { return false }
        picker.sendActions(for: .editingDidBegin)
        guard canAcceptDate(picker, owner) else { picker.sendActions(for: .editingDidEnd); return false }
        // Today within the bounds is the month it opens on; a focus handler may have filled the field meanwhile.
        if picker.empty { picker.setDate(DateValue.initial("date", minimum: picker.minimumDate, maximum: picker.maximumDate), animated: false) }
        guard picker.presentEmptyCalendar() else { picker.sendActions(for: .editingDidEnd); return false }
        return true
    }

    /// A day chosen in Exact's calendar reaches the picker's targets as UIKit's does: `dateChanged` and a hatch's, once each.
    func emptyDateChosen(_ picker: BoundDatePicker, _ day: Date) {
        guard let owner = presenter.views[UInt32(picker.tag)], canAcceptDate(picker, owner) else { return }
        picker.setDate(day, animated: false)
        presenter.personAct { picker.sendActions(for: .valueChanged) }
    }

    /// Exact's calendar closed: the picker's targets hear `.editingDidEnd`, and the field loses the focus its opening gave it.
    func emptyDateEnded(_ picker: BoundDatePicker) {
        picker.sendActions(for: .editingDidEnd)
        guard let owner = presenter.views[UInt32(picker.tag)], controls[owner.id] === picker else { return }
        if owner.isFirstResponder { _ = owner.resignFirstResponder() } else { presenter.blur(owner.id) }
    }

    func configureDate(_ picker: UIDatePicker, _ owner: NodeView) {
        let kind = kinds[owner.id] ?? "date"
        assign(picker, \.tintColor, owner.ownTintColor("accent_color"))
        assign(picker, \.minimumDate, owner.props["min"].flatMap { DateValue.parse(kind, $0) })
        assign(picker, \.maximumDate, owner.props["max"].flatMap { DateValue.parse(kind, $0) })
        let bound = owner.props["value"] ?? ""
        (picker as? BoundDatePicker)?.placeholder = DateValue.placeholder(owner.props)
        defer {
            if let picker = picker as? BoundDatePicker, picker.emptyPopover != nil {
                if canAcceptDate(picker, owner) { picker.syncEmptyCalendar() } else { picker.dismissEmptyCalendar() }
            }
        }
        if let picker = picker as? BoundDatePicker {
            let written = writtenValues.remove(owner.id) != nil
            guard written || picker.applied != bound else { return }
            picker.applied = bound
        }
        let value = DateValue.parse(kind, bound)
        // No date is a state a picker cannot show: it is recorded, and read
        // back as "" until a value is applied or chosen, or a time opens.
        (picker as? BoundDatePicker)?.empty = value == nil
        if let value, picker.date != value {
            picker.setDate(value, animated: false)
        }
    }

    @objc func dateChanged(_ picker: UIDatePicker) {
        let id = UInt32(picker.tag)
        guard presenter.views[id] != nil, let kind = kinds[id] else { return }
        (picker as? BoundDatePicker)?.empty = false
        deliver(id, DateValue.format(kind, picker.date), input: true, change: true)
        if let owner = presenter.views[id] { configureDate(picker, owner) }
    }

    /// The agent's `type <id> <value>` (D9): the value a pick reports, in
    /// HTML's format; the runner holds it to the format and `min`/`max`.
    func typeDate(_ picker: UIDatePicker, _ node: NodeView, _ text: String) -> [String: Any] {
        let kind = kinds[node.id] ?? "date"
        // An empty value clears it, as deleting every segment does on the web.
        guard text.isEmpty || DateValue.parse(kind, text) != nil else {
            return ["error": "\"\(text)\" is not a \(kind) value (HTML's format, as 2026-09-27, 14:30 or 2026-09-27T14:30)"]
        }
        if let date = DateValue.parse(kind, text) { picker.setDate(date, animated: false) }
        (picker as? BoundDatePicker)?.empty = text.isEmpty
        deliver(node.id, text, input: true, change: true)
        if let owner = presenter.views[node.id] { configureDate(picker, owner) }
        // What it shows, as the web's reply says: the choice, or what the
        // action wrote over it.
        let shown = (picker as? BoundDatePicker)?.empty == true ? "" : DateValue.shown(kind, typed: text, picker.date)
        return ["typed": Int(node.id), "value": shown, "delivery": "host-activation", "native": "control"]
    }
}

/// Exact's calendar for an empty date, which ends once however it ends: a
/// tap outside, or a dismissal from code, which UIKit tells no delegate of.
final class EmptyDatePopover: UIViewController {
    var onDisappear: (() -> Void)?
    /// The tint above the field as the calendar opened, before UIKit dimmed the views behind it.
    var restingTint: UIColor?
    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed || presentingViewController == nil || presentingViewController?.isBeingDismissed == true { onDisappear?() }
    }
}

/// A picker that knows the bound value last written into it (`configureDate`).
/// HTML's empty date, time or datetime is a state a `UIDatePicker`, which
/// always holds a date, cannot show: it showed today (bench t7-wizard,
/// 2026-10-08). Its own content is masked out, still taking the tap that
/// opens the calendar, under the platform's pill, in the same system
/// fill, which holds the author's `placeholder` in the placeholder colour
/// and, with none, no words at all (LLP 1115.000 D13.1): a date format there
/// (Chrome's `mm/dd/yyyy`, or the locale's own) is a browser's empty field
/// drawn on a control that has none. The pill is layers, not a view, so it
/// takes no touch and no part in Auto Layout or the picker's measured size.
/// Opening an empty time or datetime accepts the wall clock's value within
/// its bounds; an empty date takes the tap and opens Exact's calendar.
final class BoundDatePicker: UIDatePicker, UIPopoverPresentationControllerDelegate, UICalendarSelectionSingleDateDelegate {
    var applied: String?
    /// The author's `placeholder`, "" when there is none.
    var placeholder = "" { didSet { if placeholder != oldValue, empty { setNeedsLayout() } } }
    /// No date: an empty bound value or a cleared one, which the picker's
    /// own `date` cannot say.
    var empty = false {
        didSet {
            guard empty != oldValue else { return }
            setNeedsLayout()
            if !empty { filled() }
        }
    }
    weak var host: ControlHost?
    /// A tap, or VoiceOver's activation, opens Exact's calendar, not UIKit's.
    var opensCalendar: Bool { empty && datePickerMode == .date }
    private(set) weak var emptyPopover: EmptyDatePopover?
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        super.hitTest(point, with: event).map { opensCalendar ? self : $0 }
    }
    override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil { dismissEmptyCalendar() }
    }
    /// Opens Exact's calendar for an empty date: a tap on the field, or VoiceOver's activation.
    @objc @discardableResult func openEmpty() -> Bool {
        opensCalendar && emptyPopover == nil && host?.beginEmptyDate(self) == true
    }
    /// Presents the calendar from the controller that shows the picker, in a window, where neither it nor a
    /// container of it presents or is in a transition: UIKit drops a presentation from one being dismissed, untold.
    func presentEmptyCalendar() -> Bool {
        guard emptyPopover == nil, let owner = ViewPresentation.controller(for: self, fallbackToWindow: true), owner.viewIfLoaded?.window != nil,
              !sequence(first: owner, next: \.parent).contains(where: { $0.presentedViewController != nil || $0.isBeingPresented || $0.isBeingDismissed })
        else { return false }
        let pop = EmptyDatePopover(), calendarView = UICalendarView()
        calendarView.selectionBehavior = UICalendarSelectionSingleDate(delegate: self)
        pop.view = calendarView
        pop.onDisappear = { [weak self, weak pop] in if let self, let pop { self.endEmptyCalendar(pop) } }
        pop.modalPresentationStyle = .popover
        if let popover = pop.popoverPresentationController { (popover.delegate, popover.sourceView, popover.sourceRect) = (self, self, bounds) }
        emptyPopover = pop
        syncEmptyCalendar(opening: true)
        pop.preferredContentSize = calendarView.systemLayoutSizeFitting(CGSize(width: 320, height: 0),
            withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel)
        owner.present(pop, animated: true)
        return true
    }
    var emptyCalendar: UICalendarView? { emptyPopover?.view as? UICalendarView }
    var emptySelection: UICalendarSelectionSingleDate? { emptyCalendar?.selectionBehavior as? UICalendarSelectionSingleDate }
    /// What the calendar shows, written here alone: the picker's calendar at UTC, where its values are read
    /// (`makeDate`), its locale, UIKit's range for its bounds, the field's accent as the picker takes it, but by
    /// `restingTint` where it names the tint, which UIKit dims, and no day while it is empty, else its day.
    func syncEmptyCalendar(opening: Bool = false) {
        guard let pop = emptyPopover, let calendarView = emptyCalendar, let selection = emptySelection,
              let owner = host?.presenter.views[UInt32(tag)] else { return }
        var calendar = calendar ?? .autoupdatingCurrent
        calendar.timeZone = DateValue.utc
        // No `max`: UIKit's end, `.distantFuture`; for a later `min`, which UIKit's picker throws on, the web's last day, 275760-09-13.
        let start = minimumDate ?? .distantPast, end = maximumDate ?? (start > .distantFuture ? Date(timeIntervalSince1970: 8.64e12) : .distantFuture)
        let days = DateInterval(start: start, end: max(start, end))
        if opening { pop.restingTint = owner.superview?.tintColor }
        let accent = owner.style["accent_color"], resting = pop.restingTint
        pop.view.tintColor = accent?.namesTint == true ? accent?.channels(dark: owner.drawsDark, contrast: owner.drawsHighContrast,
            elevated: owner.drawsElevated, tint: resting).map(TextEngine.color) ?? resting : owner.ownTintColor("accent_color") ?? resting
        assign(calendarView, \.calendar, calendar)
        assign(calendarView, \.locale, locale ?? .autoupdatingCurrent)
        assign(calendarView, \.availableDateRange, days)
        let month = calendar.dateComponents([.era, .year, .month, .day], from: min(max(date, days.start), days.end))
        if opening { calendarView.visibleDateComponents = month }
        let day = empty || !days.contains(date) ? nil : calendar.startOfDay(for: date)
        guard selection.selectedDate.flatMap(calendar.date(from:)) != day else { return }
        selection.setSelected(day.map { _ in month }, animated: false)
        if day != nil { calendarView.visibleDateComponents = month }
    }
    /// Closes the calendar from code. It ends as it disappears, once UIKit has given back the focus it took.
    func dismissEmptyCalendar() {
        guard let pop = emptyPopover else { return }
        guard let presenting = pop.presentingViewController else { return endEmptyCalendar(pop) }
        if !pop.isBeingDismissed, !presenting.isBeingDismissed { presenting.dismiss(animated: true) }
    }
    private func endEmptyCalendar(_ pop: UIViewController) {
        guard emptyPopover === pop else { return }
        emptyPopover = nil
        host?.emptyDateEnded(self)
    }
    func adaptivePresentationStyle(for controller: UIPresentationController, traitCollection: UITraitCollection) -> UIModalPresentationStyle { .none }
    /// No deselection, as UIKit's default, and no day where `max` is before `min`, which HTML's date has no value for.
    func dateSelection(_ selection: UICalendarSelectionSingleDate, canSelectDate components: DateComponents?) -> Bool {
        components != nil && (minimumDate.flatMap { minimum in maximumDate.map { minimum <= $0 } } ?? true)
    }
    func dateSelection(_ selection: UICalendarSelectionSingleDate, didSelectDate components: DateComponents?) {
        if let components, let day = emptyCalendar?.calendar.date(from: components) { host?.emptyDateChosen(self, day) }
        syncEmptyCalendar()
    }
    private let pill = CALayer(), words = CATextLayer()
    /// Exact's elements VoiceOver reads while the picker is empty, one for
    /// each of UIKit's, kept while that element lives so VoiceOver's cursor
    /// stays on one (`EmptyDateElement`).
    private var standIns: [EmptyDateElement] = []
    /// What UIKit declares as the picker's elements, before any of Exact's
    /// stand in; UIKit's answer may ask this picker again meanwhile.
    private var readingDeclared = false
    private func declared() -> [NSObject] {
        readingDeclared = true
        defer { readingDeclared = false }
        return declaredElements(super.accessibilityElements, count: super.accessibilityElementCount(), at: { super.accessibilityElement(at: $0) })
    }
    private func emptyElements() -> [EmptyDateElement] {
        let natives = nativeAccessibilityElements(declared: declared())
        standIns = natives.map { native in standIns.first { $0.native === native } ?? EmptyDateElement(standingFor: native, in: self) }
        return standIns
    }
    /// Inside a placed canvas child, UIKit's parts are stood in for at the
    /// frames the surface draws them at (PlacedAccessibilityIOS.swift).
    private let placedParts = PlacedStandIns()
    /// Exact's elements, when any stand in for UIKit's.
    private func ownElements() -> [UIAccessibilityElement]? {
        if readingDeclared { return nil }
        if empty { return emptyElements() }
        return placedParts.elements(of: self, declared: declared)
    }
    override var accessibilityElements: [Any]? {
        get { ownElements() ?? super.accessibilityElements }
        set { super.accessibilityElements = newValue }
    }
    override func accessibilityElementCount() -> Int { ownElements()?.count ?? super.accessibilityElementCount() }
    override func accessibilityElement(at index: Int) -> Any? {
        guard let elements = ownElements() else { return super.accessibilityElement(at: index) }
        return elements.indices.contains(index) ? elements[index] : nil
    }
    override func index(ofAccessibilityElement element: Any) -> Int {
        guard let elements = ownElements() else { return super.index(ofAccessibilityElement: element) }
        return elements.firstIndex { $0 === element as AnyObject } ?? NSNotFound
    }
    /// A choice ends the empty state while VoiceOver's cursor may be on one
    /// of Exact's elements, which then go: the cursor moves to UIKit's.
    private func filled() {
        let focused = standIns.first { $0.accessibilityElementIsFocused() }?.native
        standIns = []
        guard let focused, window != nil else { return }
        layoutIfNeeded() // UIKit's elements shown again
        UIAccessibility.post(notification: .layoutChanged, argument: focused)
    }
    private static let nothing = "exact.empty-date"
    override func layoutSubviews() {
        super.layoutSubviews()
        // UIKit rebuilds its content as the mode or date changes, so the
        // mask is renewed here. A mask that shows nothing hides today's date
        // whole and takes no part in hit testing, so a tap still opens the
        // calendar. (It had been faded to 2%, which iOS 26's glass label
        // still showed: a ghost of today's date under the placeholder.)
        for view in subviews {
            // Its elements too, which Exact's stand for (`accessibilityElements`),
            // so VoiceOver's touch finds those and not today's date.
            if empty, view.layer.mask?.name != Self.nothing {
                let mask = CALayer()
                mask.name = Self.nothing
                view.layer.mask = mask
                view.accessibilityElementsHidden = true
            } else if !empty, view.layer.mask?.name == Self.nothing {
                view.layer.mask = nil
                view.accessibilityElementsHidden = false
            }
        }
        CATransaction.begin(); CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        guard empty else { pill.removeFromSuperlayer(); return }
        if pill.superlayer !== layer {
            pill.zPosition = 1
            pill.addSublayer(words)
            words.alignmentMode = .center
            words.truncationMode = .end
            layer.addSublayer(pill)
        }
        let frame = subviews.map(\.frame).reduce(CGRect.null) { $0.union($1) }
        pill.frame = frame.isNull ? bounds : frame
        pill.cornerRadius = min(pill.frame.height / 2, 8)
        pill.backgroundColor = UIColor.tertiarySystemFill.resolvedColor(with: traitCollection).cgColor
        let font = UIFont.preferredFont(forTextStyle: .body, compatibleWith: traitCollection)
        words.string = placeholder
        words.font = font
        words.fontSize = font.pointSize
        words.foregroundColor = ThemeRoles.color("placeholder", in: self, or: UIColor.placeholderText).resolvedColor(with: traitCollection).cgColor
        words.contentsScale = window?.screen.scale ?? traitCollection.displayScale
        words.frame = CGRect(x: 0, y: (pill.bounds.height - font.lineHeight) / 2, width: pill.bounds.width, height: font.lineHeight)
    }
    override func traitCollectionDidChange(_ previous: UITraitCollection?) {
        super.traitCollectionDidChange(previous)
        if empty { setNeedsLayout() }
    }
    /// The pill as shown, for a test: its words and its frame.
    var placeholderShown: (text: String, frame: CGRect)? {
        pill.superlayer === layer ? ((words.string as? String) ?? "", pill.frame) : nil
    }
    override var accessibilityValue: String? {
        get { empty ? placeholder : super.accessibilityValue }
        set { super.accessibilityValue = newValue }
    }
}

extension DateValue {
    /// What a picker shows as HTML's value: "" while it holds no date.
    static func shown(_ kind: String, _ picker: UIDatePicker) -> String {
        (picker as? BoundDatePicker)?.empty == true ? "" : format(kind, picker.date)
    }
}
#endif
