// A drag's formatted text on iOS and the Mac (LLP 1094.000 D19): the
// canonical form read into pieces and split among the items at each file's
// picture, each item's forms ahead of its file (RTFD when a picture shows,
// then RTF, then HTML with no `img`), made only when asked for, and an Exact
// drop still reading the item's file.
import UniformTypeIdentifiers
import XCTest
@testable import ExactCore
@testable import ExactDragOut
@testable import ExactKit
#if os(iOS)
import UIKit
@testable import ExactDragIn
#elseif os(macOS)
import AppKit
#endif

/// The collection D19 names: a title, a description, then each place's name
/// and picture, each picture a file of the drag.
private let collection = """
<p><b>Peaks</b></p><p>Two &amp; more</p><p>Fuji</p><p><img src="app:/data/fuji.jpg" alt="Fuji"></p>\
<p>Hood <a href="https://example.com/hood">map</a></p><p><img src="app:/data/hood.jpg" alt="Hood"></p><p>The end</p>
"""

/// A stand-in for the session's `shareOpen`: a descriptor of a small file
/// named for each `app:/` entry, and on which thread it was asked.
private final class Opened {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("drag-html-\(UUID().uuidString)", isDirectory: true)
    var onMain: [Bool] = []
    init() { try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
    deinit { try? FileManager.default.removeItem(at: folder) }
    func open(_ entry: String, _ journal: DragFiles.Journal) -> Result<Int32, Error> {
        onMain.append(Thread.isMainThread)
        let file = folder.appendingPathComponent((entry as NSString).lastPathComponent)
        try? Data("picture of \(entry)".utf8).write(to: file)
        return .success(Darwin.open(file.path, O_RDONLY))
    }
}

/// The attachments and the text of an RTFD form.
private func readRTFD(_ data: Data) throws -> (attachments: Int, text: String) {
    let string = try NSAttributedString(data: data, options: [.documentType: NSAttributedString.DocumentType.rtfd], documentAttributes: nil)
    var attachments = 0
    string.enumerateAttribute(.attachment, in: NSRange(location: 0, length: string.length)) { value, _, _ in
        if value != nil { attachments += 1 }
    }
    return (attachments, string.string.replacingOccurrences(of: "\u{FFFC}", with: ""))
}

final class DragHtmlTests: XCTestCase {
    func testTheTextSplitsAtEachFilesPicture() {
        let pieces = DragHtml.pieces(collection)
        let parts = DragHtml.parts(pieces, files: ["app:/data/fuji.jpg", "app:/data/hood.jpg"])
        XCTAssertEqual(parts.count, 2, "one part a file")
        XCTAssertEqual(DragHtml.sources(parts[0]), ["app:/data/fuji.jpg"])
        XCTAssertEqual(DragHtml.sources(parts[1]), ["app:/data/hood.jpg"])
        XCTAssertEqual(DragHtml.html(parts[0]), "<p><b>Peaks</b></p><p>Two &amp; more</p><p>Fuji</p><p></p>", "the title and description with the first place, no img")
        XCTAssertEqual(DragHtml.html(parts[1]), "<p>Hood <a href=\"https://example.com/hood\">map</a></p><p></p><p>The end</p>", "the last place keeps what follows")
        // A file the text does not show carries none; with no files one part carries it all
        let unshown = DragHtml.parts(pieces, files: ["assets/other.jpg", "app:/data/fuji.jpg"])
        XCTAssertEqual(unshown[0], [])
        XCTAssertEqual(DragHtml.parts(pieces, files: []).count, 1)
        XCTAssertEqual(DragHtml.sources(DragHtml.parts(pieces, files: [])[0]), ["app:/data/fuji.jpg", "app:/data/hood.jpg"])
    }

    func testTheFormsAreRTFDWithItsAttachmentsThenRTFThenHTML() throws {
        let opened = Opened()
        let part = DragHtml.parts(DragHtml.pieces(collection), files: ["app:/data/fuji.jpg", "app:/data/hood.jpg"])[0]
        let pictures = DragHtml.pictures(DragHtml.sources(part), read: { entry in
            guard case .success(let fd) = opened.open(entry, DragFiles.Journal()) else { return nil }
            defer { Darwin.close(fd) }
            return DragHtml.read(fd)
        }, left: { _, _ in XCTFail("nothing is left out") })
        let forms = DragHtml.forms(part, pictures: pictures)
        XCTAssertEqual(forms.map(\.0), [.flatRTFD, .rtf, .html])
        let rtfd = try readRTFD(forms[0].1)
        XCTAssertEqual(rtfd.attachments, 1, "the picture is an attachment of its file")
        XCTAssertTrue(rtfd.text.hasPrefix("Peaks\nTwo & more\nFuji"), rtfd.text)
        let bold = try NSAttributedString(data: forms[1].1, options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil)
        let font = try XCTUnwrap(bold.attribute(.font, at: 0, effectiveRange: nil) as? DragFont)
        #if os(iOS)
        XCTAssertTrue(font.fontDescriptor.symbolicTraits.contains(.traitBold), "the title is bold in RTF")
        #else
        XCTAssertTrue(font.fontDescriptor.symbolicTraits.contains(.bold), "the title is bold in RTF")
        #endif
        XCTAssertFalse(String(decoding: forms[2].1, as: UTF8.self).contains("<img"), "the HTML form carries no picture")
        // A part with no picture has no RTFD
        let plain = DragHtml.forms(DragHtml.pieces("<p>Fuji</p>"), pictures: [:])
        XCTAssertEqual(plain.map(\.0), [.rtf, .html])
    }

    func testAPictureOverItsBoundIsLeftOutAndJournaled() {
        var left: [String] = []
        let big = Data(count: DragHtml.pictureBytes + 1)
        let pictures = DragHtml.pictures(["app:/data/big.jpg", "app:/data/notes.txt"], read: { _ in big }, left: { entry, why in left.append("\(entry): \(why)") })
        XCTAssertTrue(pictures.isEmpty)
        XCTAssertEqual(left, ["app:/data/big.jpg: it is larger than 32 MiB", "app:/data/notes.txt: it is not a picture"])
    }
}

#if os(iOS)
final class DragHtmlIOSTests: XCTestCase {
    private var window: UIWindow!

    private func node(_ props: [String: Any]) throws -> NodeView {
        let p = Presenter()
        window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        p.viewport.frame = window.bounds
        window.addSubview(p.viewport)
        window.makeKeyAndVisible()
        p.apply(wireBatch([["op": "create", "id": 10, "kind": "view", "props": props],
                           ["op": "create", "id": 1, "kind": "view"], ["op": "children", "id": 1, "ids": [10]],
                           ["op": "roots", "ids": [1]], ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 400.0, "h": 800.0],
                           ["op": "frame", "id": 10, "x": 20.0, "y": 20.0, "w": 200.0, "h": 120.0]]))
        return try XCTUnwrap(p.views[10])
    }

    private func load(_ provider: NSItemProvider, _ type: String) throws -> Data {
        let done = expectation(description: "the form loads")
        var loaded: Data?
        _ = provider.loadDataRepresentation(forTypeIdentifier: type) { data, _ in loaded = data; done.fulfill() }
        wait(for: [done], timeout: 15)
        return try XCTUnwrap(loaded)
    }

    func testEachFilesItemLeadsWithItsPartOfTheFormattedText() throws {
        let opened = Opened()
        let card = try node(["draggable": "true", "dataTransferFiles": "app:/data/fuji.jpg\napp:/data/hood.jpg",
                             "dataTransferText": "Peaks", "dataTransferHtml": collection])
        let items = DragItems.items(of: card, in: nil, open: opened.open)
        XCTAssertEqual(items.count, 2, "one item a file")
        let first = items[0].itemProvider.registeredTypeIdentifiers
        XCTAssertEqual(Array(first.prefix(4)), [UTType.flatRTFD.identifier, UTType.rtf.identifier, UTType.html.identifier, UTType.jpeg.identifier], "the forms, then the file")
        XCTAssertTrue(first.contains(UTType.utf8PlainText.identifier), "the text on the first file's item")
        XCTAssertFalse(first.contains("com.apple.uikit.attributedstring"), "no attributed string object, whose plain text would lead")
        XCTAssertTrue(opened.onMain.isEmpty, "the lift opens no picture")
        let rtfd = try readRTFD(try load(items[1].itemProvider, UTType.flatRTFD.identifier))
        XCTAssertEqual(rtfd.attachments, 1)
        XCTAssertTrue(rtfd.text.hasPrefix("Hood map"), rtfd.text)
        XCTAssertEqual(String(decoding: try load(items[0].itemProvider, NodeItem.type), as: UTF8.self), UTType.jpeg.identifier, "the node item names the file's type")
        // An Exact drop reads the file behind the forms
        guard case .fileAndWords(let type, _, _) = DropItems.kind(of: items[0].itemProvider) else { return XCTFail("\(DropItems.kind(of: items[0].itemProvider))") }
        XCTAssertEqual(type, UTType.jpeg.identifier)
    }

    func testWithNoFileOneItemCarriesTheFormattedTextAndItsPictures() throws {
        let opened = Opened()
        let card = try node(["draggable": "true", "dataTransferText": "Fuji", "dataTransferPictures": "app:/data/fuji.jpg",
                             "dataTransferHtml": "<p>Fuji</p><p><img src=\"app:/data/fuji.jpg\"></p>"])
        let items = DragItems.items(of: card, in: nil, open: opened.open)
        XCTAssertEqual(items.count, 1)
        let types = items[0].itemProvider.registeredTypeIdentifiers
        XCTAssertEqual(Array(types.prefix(3)), [UTType.flatRTFD.identifier, UTType.rtf.identifier, UTType.html.identifier])
        XCTAssertEqual(try readRTFD(try load(items[0].itemProvider, UTType.flatRTFD.identifier)).attachments, 1, "the card lands as its name above its picture")
        XCTAssertEqual(opened.onMain, [false], "its picture read off the main thread, when asked")
    }
}
#endif

#if os(macOS)
final class DragHtmlMacTests: XCTestCase {
    private var window: NSWindow!

    private func node(_ props: [String: Any]) throws -> NodeView {
        let p = Presenter()
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = p.viewport
        p.apply(wireBatch([["op": "create", "id": 1, "kind": "view"], ["op": "create", "id": 10, "kind": "view", "props": props],
                           ["op": "children", "id": 1, "ids": [10]], ["op": "roots", "ids": [1]],
                           ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 400.0, "h": 400.0],
                           ["op": "frame", "id": 10, "x": 20.0, "y": 20.0, "w": 200.0, "h": 120.0]]))
        return try XCTUnwrap(p.views[10])
    }

    func testEachFilesItemCarriesItsPartAsRTFAndHTMLAfterThePromise() throws {
        let opened = Opened()
        let card = try node(["draggable": "true", "dataTransferFiles": "app:/data/fuji.jpg\napp:/data/hood.jpg",
                             "dataTransferText": "Peaks", "dataTransferHtml": collection])
        let items = DragItemsMac.items(of: card, in: nil, open: opened.open)
        XCTAssertEqual(opened.onMain, [], "a file's item reads no picture: the pictures are the items' files")
        let first = try XCTUnwrap(items.first?.item as? FormsPromiseProvider)
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("exact-drag-html-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        let types = first.writableTypes(for: pasteboard)
        let promised = NSPasteboard.PasteboardType("com.apple.pasteboard.promised-file-content-type")
        XCTAssertLessThan(try XCTUnwrap(types.firstIndex(of: promised)), try XCTUnwrap(types.firstIndex(of: .rtf)), "the promise first, which AppKit reads it as a promise by")
        XCTAssertFalse(types.contains(.init(UTType.flatRTFD.identifier)), "no RTFD without its pictures")
        XCTAssertEqual(first.writingOptions(forType: .rtf, pasteboard: pasteboard), [], "written as the drag begins: AppKit asks a promise for no type it promises")
        let name = NSPasteboard.PasteboardType("com.apple.pasteboard.promised-file-name")
        let own = NSFilePromiseProvider(fileType: UTType.jpeg.identifier, delegate: DragItemsMac.PromiseWriter(entry: "", name: "", resolver: nil, journal: DragFiles.Journal()))
        XCTAssertEqual(first.writingOptions(forType: name, pasteboard: pasteboard), own.writingOptions(forType: name, pasteboard: pasteboard), "the promise's own types keep their options")
        pasteboard.clearContents()
        XCTAssertTrue(pasteboard.writeObjects([first]))
        let item = try XCTUnwrap(pasteboard.pasteboardItems?.first)
        let rtf = try NSAttributedString(data: try XCTUnwrap(item.data(forType: .rtf)), options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil)
        XCTAssertTrue(rtf.string.hasPrefix("Peaks\nTwo & more\nFuji"), rtf.string)
        XCTAssertFalse(item.string(forType: .html)?.contains("<img") ?? true, "the HTML form carries no picture")
        XCTAssertEqual(item.data(forType: .init(NodeItem.type)), Data(UTType.jpeg.identifier.utf8), "the node item names the file's type")
        XCTAssertEqual(pasteboard.string(forType: promised), UTType.jpeg.identifier, "and the file is still promised")
    }

    func testWithNoFileOneItemCarriesTheFormattedTextThenTheText() throws {
        let card = try node(["draggable": "true", "dataTransferText": "Fuji", "dataTransferHtml": "<p><b>Fuji</b></p>"])
        let items = DragItemsMac.items(of: card, in: nil)
        let item = try XCTUnwrap(items.first?.item as? FormattedItem)
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("exact-drag-html-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        XCTAssertEqual(item.writableTypes(for: pasteboard), [.rtf, .html, .string], "no picture, no RTFD")
        pasteboard.clearContents()
        XCTAssertTrue(pasteboard.writeObjects([item]))
        XCTAssertEqual(pasteboard.string(forType: .string), "Fuji", "the plain text once")
        XCTAssertNotNil(pasteboard.data(forType: .rtf), "and the RTF, made when asked")
    }

    func testACardsPromisedPictureIsReadAsTheDragBeginsAndAnEarlyRequestWaitsForIt() throws {
        let opened = Opened()
        // A form asked for while the pictures are still being read waits for them, off the main thread too
        DragFiles.copies.isSuspended = true
        let card = try node(["draggable": "true", "dataTransferText": "Fuji", "dataTransferPictures": "app:/data/fuji.jpg",
                             "dataTransferHtml": "<p>Fuji</p><p><img src=\"app:/data/fuji.jpg\"></p>"])
        let item = try XCTUnwrap(DragItemsMac.items(of: card, in: nil, open: opened.open).first?.item as? FormattedItem)
        XCTAssertEqual(opened.onMain, [true], "its app:/ picture's descriptor opened as the drag begins, on the main thread")
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("exact-drag-html-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        XCTAssertEqual(item.writableTypes(for: pasteboard).first, .init(UTType.flatRTFD.identifier))
        XCTAssertEqual(item.writingOptions(forType: .init(UTType.flatRTFD.identifier), pasteboard: pasteboard), .promised)
        let asked = expectation(description: "the early request answers")
        var answered: Data?
        DispatchQueue.global().async {
            answered = item.pasteboardPropertyList(forType: .init(UTType.flatRTFD.identifier)) as? Data
            asked.fulfill()
        }
        DragFiles.copies.isSuspended = false
        wait(for: [asked], timeout: 15)
        XCTAssertEqual(try readRTFD(try XCTUnwrap(answered)).attachments, 1, "the early request gets the picture")
    }
}
#endif
