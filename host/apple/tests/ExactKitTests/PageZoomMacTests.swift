#if os(macOS)
import AppKit
import XCTest
@testable import ExactKit

/// LLP 1021 §5.3.1: View's zoom, and the app's `setPageZoom`, are a page
/// zoom, as Chromium's: a CSS px is the factor's points, the page lays out
/// in the view's size over it, and the page's device pixels are the
/// window's backing scale times it (text line boxes, hairlines, rasters).
final class PageZoomMacTests: XCTestCase {
    private var window: NSWindow?
    override func tearDown() { window?.close(); window = nil }

    /// The viewport's width as the page reads it, a 100px box, a paragraph,
    /// buttons that set the page zoom, and an SVG pattern, which is drawn as
    /// pixels.
    private static let plan: Result<Data, Error> = Result {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let source = """
        shape Viewport
          width: number
        component App
          resource viewport = exactViewport() as shape Viewport
          action zoom
            setPageZoom(1.25)
          action refused(factor: number)
            setPageZoom(factor)
          view
            column
              text `${viewport.width}` testId="width"
              box testId="box" width=100 height=20
              text "A paragraph of text" testId="para" font-size=14
              button "Zoom" testId="zoom" press=zoom
              button "Refused" testId="refused" press=refused(0)
              svg testId="dots" width=60 height=24 viewBox="0 0 60 24"
                defs
                  pattern id="dots" patternUnits="userSpaceOnUse" width=6 height=6
                    circle cx=3 cy=3 r=2 fill="#0f172a"
                rect width=60 height=24 fill="url(#dots)"

        """
        try source.write(to: dir.appendingPathComponent("app.contract"), atomically: true, encoding: .utf8)
        let compiler = Process()
        compiler.executableURL = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_CONTRACT"], "build.mjs --test builds the Contract compiler and names it"))
        compiler.arguments = ["build", dir.appendingPathComponent("app.contract").path, "-o", dir.appendingPathComponent("app.plan").path]
        try compiler.run(); compiler.waitUntilExit()
        XCTAssertEqual(compiler.terminationStatus, 0)
        return try Data(contentsOf: dir.appendingPathComponent("app.plan"))
    }

    func testAccumulatedZoomStepsSnapToTheNearbyLevel() {
        _ = NSApplication.shared
        let session = ExactApp.shared.makeSession(label: "page-zoom-roundoff")
        defer { session.destroy() }
        for level in PageZoom.levels {
            session.setPageZoom([NSNumber(value: level - 3e-16)])
            XCTAssertEqual(session.pageZoom, level)
        }
        session.setPageZoom([NSNumber(value: 1.23456789)])
        XCTAssertEqual(session.pageZoom, 1.23456789, accuracy: 1e-12, "custom factors keep their precision")
    }

    func testAPageZoomScalesThePageAndShrinksItsViewport() throws {
        _ = NSApplication.shared
        let session = ExactApp.shared.makeSession(label: "page-zoom")
        defer { session.destroy() }
        let shown = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        shown.isReleasedWhenClosed = false
        window = shown
        let view = ExactView(session: session)
        shown.contentView = view
        XCTAssertNil(session.boot(plan: try Self.plan.get(), size: CGSize(width: 400, height: 300)).error)
        shown.makeKeyAndOrderFront(nil)
        view.layoutSubtreeIfNeeded()
        let backing = shown.backingScaleFactor
        func node(_ id: String) throws -> NodeView { try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == id }) }
        func tap(_ id: String) throws {
            XCTAssertNil(session.agentInstance.tap(["op": "tap", "id": Int(try node(id).id)])["error"])
            RunLoop.main.run(until: Date().addingTimeInterval(0.05)) // the command is delivered on the main queue
            view.layoutSubtreeIfNeeded()
        }
        XCTAssertEqual(try node("width").props["text"], "400")
        XCTAssertEqual(session.text.lineScale, backing)

        try tap("zoom")
        XCTAssertEqual(session.pageZoom, 1.25)
        XCTAssertEqual(session.presenter.viewportSize.width, 320, "the view's 400 points over the zoom")
        XCTAssertEqual(try node("width").props["text"], "320", "the page reads its viewport in CSS px")
        let box = try node("box")
        XCTAssertEqual(box.frame.width, 100, "laid out in CSS px")
        XCTAssertEqual(box.convert(box.bounds, to: nil).width, 125, accuracy: 0.01, "drawn at 1.25 points a CSS px")
        XCTAssertEqual(try node("para").pixelScale ?? 0, backing * 1.25, accuracy: 0.001, "the page's device pixels")
        XCTAssertEqual(session.text.lineScale, backing * 1.25, "line boxes round to them, as Chromium's do")
        XCTAssertEqual(PageFacts.displayScale(session.presenter.viewport), Double(backing) * 1.25, "and hairlines are one of them")

        try tap("refused")
        XCTAssertEqual(session.pageZoom, 1.25, "a factor that is not above 0 changes nothing")

        // View ▸ Actual Size, with no menu to send it.
        session.pageZoom = 1
        view.layoutSubtreeIfNeeded()
        XCTAssertEqual(try node("width").props["text"], "400")
        XCTAssertEqual(try node("box").convert(try node("box").bounds, to: nil).width, 100, accuracy: 0.01)
        XCTAssertEqual(session.text.lineScale, backing)
        session.presenter.viewport.scrollerStyle = .legacy
        for _ in 0..<3 {
            session.pageZoom = 1.25
            session.setPageZoom([NSNumber(value: 0.9999999999999997)])
            view.layoutSubtreeIfNeeded()
            XCTAssertEqual(session.pageZoom, 1)
            XCTAssertEqual(session.presenter.viewportSize, CGSize(width: 400, height: 300))
            XCTAssertTrue(session.presenter.viewport.horizontalScroller!.isHidden)
            XCTAssertTrue(session.presenter.viewport.verticalScroller!.isHidden)
        }
        // Clamped to Chromium's limits.
        session.pageZoom = 9
        XCTAssertEqual(session.pageZoom, 5)
    }

    /// An SVG's pictures (here a pattern's tile) are drawn at the page's
    /// device pixels, which AppKit does not put in the layer's
    /// `contentsScale`, and drawn again when the zoom changes.
    func testAnSvgPictureIsDrawnAtThePageZoomsPixels() throws {
        _ = NSApplication.shared
        let session = ExactApp.shared.makeSession(label: "page-zoom-svg")
        defer { session.destroy() }
        let shown = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        shown.isReleasedWhenClosed = false
        window = shown
        let view = ExactView(session: session)
        shown.contentView = view
        XCTAssertNil(session.boot(plan: try Self.plan.get(), size: CGSize(width: 400, height: 300)).error)
        shown.makeKeyAndOrderFront(nil)
        view.layoutSubtreeIfNeeded()
        let svg = try XCTUnwrap(session.presenter.views.values.first { $0.props["testId"] == "dots" })
        // Device pixels per unit of the widest picture in the scene.
        func pictureScale() throws -> CGFloat {
            var widest: (pixels: Int, units: CGFloat) = (0, 0)
            func walk(_ layer: CALayer) {
                if let contents = layer.contents, CFGetTypeID(contents as CFTypeRef) == CGImage.typeID, layer.bounds.width > widest.units {
                    widest = ((contents as! CGImage).width, layer.bounds.width)
                }
                layer.sublayers?.forEach(walk)
            }
            walk(try XCTUnwrap(svg.layer))
            XCTAssertGreaterThan(widest.units, 0, "the pattern is a picture")
            return CGFloat(widest.pixels) / max(widest.units, 1)
        }
        let backing = shown.backingScaleFactor
        XCTAssertEqual(try pictureScale(), backing, accuracy: 0.1)
        session.pageZoom = 3
        view.layoutSubtreeIfNeeded()
        XCTAssertEqual(svg.pixelScale ?? 0, backing * 3, accuracy: 0.001)
        XCTAssertEqual(try pictureScale(), backing * 3, accuracy: 0.1, "the tile at the zoom's pixels, not stretched")
        session.pageZoom = 1
        XCTAssertEqual(try pictureScale(), backing, accuracy: 0.1)
    }

    /// A `text-shadow`'s offset and blur are CSS px, which a page zoom scales
    /// with the page, in the window as in the agent's capture. A label AppKit
    /// draws casts it through Core Graphics, in the context's base space,
    /// which AppKit keeps at the view's own units whatever magnifies the
    /// view; a paragraph the host rasters casts it from its layer.
    func testATextShadowScalesWithThePageZoom() throws {
        _ = NSApplication.shared
        let session = ExactApp.shared.makeSession(label: "page-zoom-text-shadow")
        defer { session.destroy() }
        let p = session.presenter
        p.viewport.frame = NSRect(x: 0, y: 0, width: 420, height: 340)
        let shown = NSWindow(contentRect: p.viewport.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        shown.isReleasedWhenClosed = false
        window = shown
        shown.contentView = p.viewport
        // A box's paint keeps the label out of a raster at every scale, and
        // the paragraph's size keeps it in one.
        let white = [255, 255, 255, 255], black = [0, 0, 0, 255]
        let shadow: [String: Any] = ["o": [100, 12], "b": 6, "c": black]
        p.apply(wireBatch([
            ["op": "create", "id": 1, "kind": "view", "style": ["background_color": white]],
            ["op": "create", "id": 2, "kind": "text", "props": ["text": "Ink"],
             "style": ["font_size": 16, "text_color": black, "background_color": white, "text_shadow": shadow]],
            ["op": "create", "id": 3, "kind": "text", "props": ["text": "Ink"],
             "style": ["font_size": 32, "text_color": black, "text_shadow": shadow]],
            ["op": "children", "id": 1, "ids": [2, 3]], ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0, "y": 0, "w": 200, "h": 164],
            ["op": "frame", "id": 2, "x": 10, "y": 4, "w": 150, "h": 50],
            ["op": "frame", "id": 3, "x": 5, "y": 60, "w": 190, "h": 100],
        ]))
        let root = try XCTUnwrap(p.views[1]), label = try XCTUnwrap(p.views[2]), paragraph = try XCTUnwrap(p.views[3])
        shown.orderFrontRegardless()
        /// What is dark on one side of a node's box, in CSS px: its centre,
        /// its area and its horizontal variance.
        struct Side { var centre: CGPoint, area: CGFloat, variance: CGFloat }
        /// A node's ink and its shadow in a picture of the viewport, which
        /// fills the window: the ink in the first 70 CSS px of `box` (the
        /// node's coordinates), the shadow past them, dark on white. Read in
        /// the picture's own colour space, where darkness is coverage; a
        /// twentieth of each side's darkest is its floor, since a display's
        /// white can be a level off.
        func sides(of node: NodeView, _ box: CGRect, in picture: CGImage, zoom: Double) -> (ink: Side?, shadow: Side?) {
            let at = node.convert(box, to: nil), pixels = CGFloat(picture.width) / shown.frame.width, scale = pixels * zoom
            let place = CGRect(x: at.minX * pixels, y: (shown.frame.height - at.maxY) * pixels, width: at.width * pixels, height: at.height * pixels)
            guard let crop = picture.cropping(to: place.integral) else { return (nil, nil) }
            let (w, h) = (crop.width, crop.height)
            var bytes = [UInt8](repeating: 0, count: w * h * 4)
            let drawn = bytes.withUnsafeMutableBytes { raw -> Bool in
                guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                          space: crop.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!,
                                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
                ctx.draw(crop, in: CGRect(x: 0, y: 0, width: w, height: h))
                return true
            }
            let split = min(w, Int(70 * scale))
            guard drawn else { return (nil, nil) }
            func dark(_ x: Int, _ y: Int) -> CGFloat { 1 - CGFloat(bytes[(y * w + x) * 4 + 1]) / 255 }
            func side(_ columns: Range<Int>) -> Side? {
                var darkest: CGFloat = 0
                for y in 0..<h { for x in columns { darkest = max(darkest, dark(x, y)) } }
                var weight: CGFloat = 0, sum = CGPoint.zero, squares: CGFloat = 0
                for y in 0..<h {
                    for x in columns {
                        let d = dark(x, y)
                        guard d > darkest / 20 else { continue }
                        let at = CGPoint(x: (CGFloat(x) + 0.5) / scale, y: (CGFloat(y) + 0.5) / scale)
                        weight += d; sum.x += at.x * d; sum.y += at.y * d; squares += at.x * at.x * d
                    }
                }
                guard weight > 0 else { return nil }
                let centre = CGPoint(x: sum.x / weight, y: sum.y / weight)
                return Side(centre: centre, area: weight / (scale * scale), variance: squares / weight - centre.x * centre.x)
            }
            return (side(0..<split), side(split..<w))
        }
        let backing = shown.backingScaleFactor
        let nodes = [(name: "the label", node: label, box: CGRect(x: 0, y: 0, width: 150, height: 50)),
                     (name: "the paragraph", node: paragraph, box: CGRect(x: 0, y: 0, width: 170, height: 70))]
        // The page at one device pixel a CSS px, and at twice the window's points.
        for zoom in [1 / Double(backing), 2] {
            session.pageZoom = zoom
            shown.displayIfNeeded()
            XCTAssertEqual(try XCTUnwrap(root.pixelScale), backing * zoom, accuracy: 0.001)
            // A fresh raster, not an asynchronous replacement.
            paragraph.dropTextRaster()
            XCTAssertTrue(p.textRasters.ensure(paragraph, urgent: true))
            XCTAssertNotNil(paragraph.textRaster, "the host rasters the paragraph")
            XCTAssertNil(label.textRaster)
            // As the agent's screenshot takes it (`Agent.screenshot`).
            let capture = try XCTUnwrap(Capture.picture(of: p.viewport, flipped: p.viewport.isFlipped)?.cgImage)
            let captured = nodes.map { sides(of: $0.node, $0.box, in: capture, zoom: zoom) }
            let inks = try captured.map { try XCTUnwrap($0.ink) }
            // The window's picture trails the commit: it is this zoom's once
            // each node's ink is where the capture has it.
            var live: CGImage?, answered = false, failure = ""
            waitFor("the window server to show the page at a zoom of \(zoom)", late: 0.5, cap: 10,
                    facts: { answered ? "its picture has the ink elsewhere" : "it gave no picture" }, onFailure: { failure = $0 }) {
                if live != nil { return true }
                guard let picture = Agent.ownWindowImage(shown.windowNumber) else { return false }
                answered = true
                let there = zip(nodes, inks).allSatisfy { node, ink in
                    guard let now = sides(of: node.node, node.box, in: picture, zoom: zoom).ink else { return false }
                    return abs(now.centre.x - ink.centre.x) < 0.5 && abs(now.centre.y - ink.centre.y) < 0.5 && abs(now.area - ink.area) < ink.area / 10
                }
                if there { live = picture }
                return there
            }
            guard answered else { throw XCTSkip("the window server gave no picture (the screen is locked or the display is asleep)") }
            let window = try XCTUnwrap(live, failure)
            let drawn = try XCTUnwrap(label.layer)
            XCTAssertTrue(Capture.borrowsBackingStore(drawn) || drawn.sublayers?.contains(where: Capture.borrowsBackingStore) == true, "AppKit draws the label")
            for (node, capture) in zip(nodes, captured) {
                let what = "\(node.name) at a zoom of \(zoom)"
                // The shadow's centre less the ink's, and its variance less
                // the ink's: the blur's. CSS's blur of 6 is a Gaussian of σ 3,
                // a variance of 9, of which the floor leaves 5 to 6.
                let casts = try [("the window", sides(of: node.node, node.box, in: window, zoom: zoom)), ("the capture", capture)].map { place, sides in
                    let ink = try XCTUnwrap(sides.ink, "\(what) in \(place)"), shadow = try XCTUnwrap(sides.shadow, "the shadow of \(what) in \(place)")
                    let offset = CGPoint(x: shadow.centre.x - ink.centre.x, y: shadow.centre.y - ink.centre.y), blur = shadow.variance - ink.variance
                    XCTAssertEqual(offset.x, 100, accuracy: 1, "\(what) in \(place)")
                    XCTAssertEqual(offset.y, 12, accuracy: 1, "\(what) in \(place)")
                    XCTAssertEqual(blur, 5.5, accuracy: 2, "\(what) in \(place)")
                    return (offset: offset, blur: blur)
                }
                XCTAssertEqual(casts[0].offset.x, casts[1].offset.x, accuracy: 0.5, "the window and the capture, \(what)")
                XCTAssertEqual(casts[0].offset.y, casts[1].offset.y, accuracy: 0.5, "the window and the capture, \(what)")
                XCTAssertEqual(casts[0].blur, casts[1].blur, accuracy: 1.5, "the window and the capture, \(what)")
            }
        }
    }
}
#endif
