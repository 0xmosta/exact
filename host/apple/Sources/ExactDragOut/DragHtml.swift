// A drag's formatted text on iOS and the Mac (LLP 1094.000 D19): the
// canonical form the runner admitted (`dataTransferHtml`), split among the
// items at each file's picture, and each part's forms, RTFD when a picture
// shows, then RTF, then HTML with no `img`. The attributed string is built
// here from the canonical form, never through `NSAttributedString`'s HTML
// importer, which loads WebKit on the main thread. Pictures are read off the
// main thread, within D19's bounds.
#if os(iOS) || os(macOS)
import Foundation
import UniformTypeIdentifiers
#if os(iOS)
import UIKit
typealias DragFont = UIFont
#else
import AppKit
typealias DragFont = NSFont
#endif

enum DragHtml {
    /// One piece of the canonical form.
    enum Piece: Equatable {
        case text(String, bold: Bool, italic: Bool, link: String?)
        case picture(String, alt: String)
        case lineBreak
        /// A paragraph's end.
        case paragraph
    }

    /// A picture's bound, and a drag's pictures' together (D19).
    static let pictureBytes = 32 << 20, dragBytes = 64 << 20

    /// `html`'s pieces. The canonical form holds only `p`, `br`, `b`, `i`,
    /// `a href` and `img src alt`, attributes in double quotes and text
    /// escaped as `escapeHtml` escapes it (`exact_plan::canonical_html`), so
    /// this reads nothing else.
    static func pieces(_ html: String) -> [Piece] {
        var out: [Piece] = []
        var (bold, italic, link) = (0, 0, [String]())
        var rest = Substring(html)
        func attribute(_ name: String, in tag: Substring) -> String {
            guard let start = tag.range(of: " \(name)=\"") else { return "" }
            let value = tag[start.upperBound...].prefix { $0 != "\"" }
            return unescaped(value)
        }
        while !rest.isEmpty {
            if rest.first == "<", let close = rest.firstIndex(of: ">") {
                let tag = rest[rest.index(after: rest.startIndex)..<close]
                rest = rest[rest.index(after: close)...]
                switch tag.prefix(while: { $0 != " " }) {
                case "b": bold += 1
                case "/b": bold -= 1
                case "i": italic += 1
                case "/i": italic -= 1
                case "a": link.append(attribute("href", in: tag))
                case "/a": _ = link.popLast()
                case "br": out.append(.lineBreak)
                case "/p": out.append(.paragraph)
                case "img": out.append(.picture(attribute("src", in: tag), alt: attribute("alt", in: tag)))
                default: break
                }
                continue
            }
            let text = rest.prefix { $0 != "<" }
            rest = rest[text.endIndex...]
            out.append(.text(unescaped(text), bold: bold > 0, italic: italic > 0, link: link.last))
        }
        return out
    }

    /// The pieces each item carries, one part a file: the text after the
    /// previous file's picture through its own, the first part with a
    /// picture also what comes before and the last also what comes after; a
    /// file whose picture the text does not show carries none. With no
    /// files, or none shown, the first part carries it all.
    static func parts(_ pieces: [Piece], files: [String]) -> [[Piece]] {
        var parts = [[Piece]](repeating: [], count: max(files.count, 1))
        var current: [Piece] = [], last: Int?
        for piece in pieces {
            current.append(piece)
            if case .picture(let src, _) = piece, let at = files.firstIndex(of: src), at > (last ?? -1) {
                parts[at] = current
                current = []
                last = at
            }
        }
        parts[last ?? 0] += current
        return parts.map(trimmed)
    }

    /// Whether a part shows a picture, so its RTFD differs from its RTF.
    static func hasPicture(_ part: [Piece]) -> Bool {
        part.contains { if case .picture = $0 { return true } else { return false } }
    }

    /// The part as HTML with no `img`: its pictures are RTFD's attachments
    /// and the items' files, and an Exact entry means nothing to a page.
    static func html(_ part: [Piece]) -> String {
        var out = "<p>"
        for piece in part {
            switch piece {
            case .text(let text, let bold, let italic, let link):
                var run = escaped(text)
                if italic { run = "<i>\(run)</i>" }
                if bold { run = "<b>\(run)</b>" }
                if let link { run = "<a href=\"\(escaped(link))\">\(run)</a>" }
                out += run
            case .lineBreak: out += "<br>"
            case .paragraph: out += "</p><p>"
            case .picture: break
            }
        }
        return out + "</p>"
    }

    /// The part as an attributed string: each picture whose bytes `pictures`
    /// holds an attachment of its file, named as the file is.
    static func attributed(_ part: [Piece], pictures: [String: Data]) -> NSAttributedString {
        let out = NSMutableAttributedString()
        let size = DragFont.systemFontSize
        for piece in part {
            switch piece {
            case .text(let text, let bold, let italic, let link):
                var attributes: [NSAttributedString.Key: Any] = [.font: font(size: size, bold: bold, italic: italic)]
                if let link, let url = URL(string: link) { attributes[.link] = url }
                out.append(NSAttributedString(string: text, attributes: attributes))
            case .picture(let src, _):
                guard let bytes = pictures[src] else { continue }
                let wrapper = FileWrapper(regularFileWithContents: bytes)
                wrapper.preferredFilename = (src as NSString).lastPathComponent
                let attachment = NSTextAttachment()
                attachment.fileWrapper = wrapper
                out.append(NSAttributedString(attachment: attachment))
            case .lineBreak: out.append(NSAttributedString(string: "\u{2028}"))
            case .paragraph: out.append(NSAttributedString(string: "\n"))
            }
        }
        return out
    }

    /// The part's forms in order: RTFD when it shows a picture, then RTF and
    /// HTML (D19). Off the main thread: the pictures are read.
    static func forms(_ part: [Piece], pictures: [String: Data]) -> [(UTType, Data)] {
        let string = attributed(part, pictures: pictures), range = NSRange(location: 0, length: string.length)
        var out: [(UTType, Data)] = []
        if hasPicture(part), let rtfd = try? string.data(from: range, documentAttributes: [.documentType: NSAttributedString.DocumentType.rtfd]) {
            out.append((.flatRTFD, rtfd))
        }
        if let rtf = try? string.data(from: range, documentAttributes: [.documentType: NSAttributedString.DocumentType.rtf]) {
            out.append((.rtf, rtf))
        }
        out.append((.html, Data(html(part).utf8)))
        return out
    }

    /// The bytes of each picture of `entries` that `read` gives within the
    /// bounds, a picture past them journaled (`left`) and left out.
    static func pictures(_ entries: [String], read: (String) -> Data?, left: (String, String) -> Void) -> [String: Data] {
        var out: [String: Data] = [:], total = 0
        for entry in entries where out[entry] == nil {
            let type = UTType(filenameExtension: (entry as NSString).pathExtension)
            guard type?.conforms(to: .image) == true else {
                left(entry, "it is not a picture")
                continue
            }
            guard let bytes = read(entry) else { continue }
            if bytes.count > pictureBytes || total + bytes.count > dragBytes {
                left(entry, bytes.count > pictureBytes ? "it is larger than 32 MiB" : "the drag's pictures pass 64 MiB")
                continue
            }
            total += bytes.count
            out[entry] = bytes
        }
        return out
    }

    /// The bytes behind `fd`, at most `limit` and one more, so a caller sees
    /// a file past its bound. Off the main thread.
    static func read(_ fd: Int32, limit: Int = pictureBytes) -> Data? {
        var data = Data(), buffer = [UInt8](repeating: 0, count: 1 << 16)
        while data.count <= limit {
            let n = Darwin.read(fd, &buffer, buffer.count)
            if n < 0 { return nil }
            if n == 0 { break }
            data.append(buffer, count: n)
        }
        return data
    }

    /// The pictures a part shows.
    static func sources(_ part: [Piece]) -> [String] {
        part.compactMap { if case .picture(let src, _) = $0 { return src } else { return nil } }
    }

    private static func trimmed(_ part: [Piece]) -> [Piece] {
        let breaks: (Piece) -> Bool = { $0 == .paragraph }
        return Array(part.drop(while: breaks).reversed().drop(while: breaks).reversed())
    }

    private static func font(size: CGFloat, bold: Bool, italic: Bool) -> DragFont {
        let base = DragFont.systemFont(ofSize: size)
        #if os(iOS)
        var traits: UIFontDescriptor.SymbolicTraits = []
        if bold { traits.insert(.traitBold) }
        if italic { traits.insert(.traitItalic) }
        return base.fontDescriptor.withSymbolicTraits(traits).map { UIFont(descriptor: $0, size: size) } ?? base
        #else
        var traits: NSFontDescriptor.SymbolicTraits = []
        if bold { traits.insert(.bold) }
        if italic { traits.insert(.italic) }
        return NSFont(descriptor: base.fontDescriptor.withSymbolicTraits(traits), size: size) ?? base
        #endif
    }

    private static func escaped(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;").replacingOccurrences(of: "\"", with: "&quot;")
    }

    private static func unescaped(_ text: Substring) -> String {
        var out = String(text)
        for (entity, c) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
            out = out.replacingOccurrences(of: entity, with: c)
        }
        return out
    }
}
#endif
