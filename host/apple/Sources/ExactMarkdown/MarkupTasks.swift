// Interactive task checkboxes in Apple's Markdown editor (LLP 1045 D5/D6, #2418):
// each task prefix (`- [ ] `, `- [x] `) draws as a picture-only `NSTextAttachment`
// on its first code unit, with the remaining code units as word joiners, so source
// offsets and native undo stay intact and no attachment view outlives a restyle.
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import ExactKit

final class TaskBoxAttachment: NSTextAttachment {
    let task: MarkupTask
    init(_ task: MarkupTask) {
        self.task = task
        super.init(data: nil, ofType: nil)
        allowsTextAttachmentView = false
    }
    required init?(coder: NSCoder) { fatalError("not coded") }
    #if os(macOS)
    override func viewProvider(for parentView: NSView?, location: NSTextLocation, textContainer: NSTextContainer?) -> NSTextAttachmentViewProvider? { nil }
    #else
    override func viewProvider(for parentView: UIView?, location: NSTextLocation, textContainer: NSTextContainer?) -> NSTextAttachmentViewProvider? { nil }
    #endif

    /// The checkbox's side, scaled with the paragraph's font size: on iOS
    /// matching Apple Notes / `ExactCheckbox`, on macOS matching `NSButton`'s checkbox.
    static func boxSide(for face: PlatformFont) -> CGFloat {
        #if os(macOS)
        min(32, max(14, (face.pointSize * 1.05).rounded()))
        #else
        min(44, max(16, (face.pointSize * 1.18).rounded()))
        #endif
    }

    /// Trailing space between the checkbox and the task's text.
    static func gap(for face: PlatformFont) -> CGFloat {
        (face.pointSize * 0.42).rounded()
    }

    /// Total inline advance of the checkbox plus its trailing gap (also the
    /// wrapped-line `headIndent` offset so wrapped task lines align under text).
    static func width(for face: PlatformFont) -> CGFloat {
        boxSide(for: face) + gap(for: face)
    }

    static func bounds(for face: PlatformFont) -> CGRect {
        let side = boxSide(for: face)
        return CGRect(x: 0, y: ((face.capHeight - side) / 2).rounded(), width: side + gap(for: face), height: side)
    }

    override func attachmentBounds(for attributes: [NSAttributedString.Key: Any], location: NSTextLocation, textContainer: NSTextContainer?,
                                   proposedLineFragment: CGRect, position: CGPoint) -> CGRect {
        Self.bounds(for: AtomAttachment.font(attributes))
    }

    override func image(for bounds: CGRect, attributes: [NSAttributedString.Key: Any], location: NSTextLocation, textContainer: NSTextContainer?) -> AtomImage? {
        let face = AtomAttachment.font(attributes)
        let side = Self.boxSide(for: face)
        let total = max(side, bounds.width)
        let rtl = (attributes[.paragraphStyle] as? NSParagraphStyle)?.baseWritingDirection == .rightToLeft
        let box = CGRect(x: rtl ? max(0, total - side) : 0, y: 0, width: side, height: side)
        #if canImport(UIKit)
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: total, height: side))
        return renderer.image { _ in
            let config = UIImage.SymbolConfiguration(pointSize: side * 0.88, weight: .regular)
            let symbol: UIImage?
            if task.checked {
                symbol = UIImage(systemName: "checkmark.circle.fill",
                                 withConfiguration: config.applying(UIImage.SymbolConfiguration(paletteColors: [.white, task.accent])))
            } else {
                let stroke = task.ink.withAlphaComponent(task.contrast ? 0.65 : 0.38)
                symbol = UIImage(systemName: "circle", withConfiguration: config)?.withTintColor(stroke, renderingMode: .alwaysOriginal)
            }
            guard let symbol else { return }
            let scale = min(box.width / max(1, symbol.size.width), box.height / max(1, symbol.size.height))
            let drawSize = CGSize(width: symbol.size.width * scale, height: symbol.size.height * scale)
            symbol.draw(in: CGRect(x: box.midX - drawSize.width / 2, y: box.midY - drawSize.height / 2, width: drawSize.width, height: drawSize.height))
        }
        #else
        return NSImage(size: CGSize(width: total, height: side), flipped: true) { _ in
            let inset = box.insetBy(dx: 1, dy: 1)
            let radius = max(3, (inset.height * 0.24).rounded())
            let path = NSBezierPath(roundedRect: inset, xRadius: radius, yRadius: radius)
            if self.task.checked {
                self.task.accent.setFill()
                path.fill()
                let check = NSBezierPath()
                check.move(to: NSPoint(x: inset.minX + inset.width * 0.24, y: inset.minY + inset.height * 0.52))
                check.line(to: NSPoint(x: inset.minX + inset.width * 0.43, y: inset.minY + inset.height * 0.72))
                check.line(to: NSPoint(x: inset.minX + inset.width * 0.77, y: inset.minY + inset.height * 0.30))
                check.lineWidth = max(1.6, inset.height * 0.13)
                check.lineCapStyle = .round
                check.lineJoinStyle = .round
                NSColor.white.setStroke()
                check.stroke()
            } else {
                let stroke = NSBezierPath(roundedRect: inset.insetBy(dx: 0.6, dy: 0.6), xRadius: max(2.5, radius - 0.5), yRadius: max(2.5, radius - 0.5))
                stroke.lineWidth = 1.25
                self.task.ink.withAlphaComponent(self.task.contrast ? 0.7 : 0.38).setStroke()
                stroke.stroke()
            }
            return true
        }
        #endif
    }
}
