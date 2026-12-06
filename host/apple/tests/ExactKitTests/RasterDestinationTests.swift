#if os(macOS)
import AppKit
import ImageIO
import XCTest
@testable import ExactImages
@testable import ExactKit

/// A picture under `display: none` is not decoded; its natural size and its
/// `load` come from its header, and a source that fails for good leaves no
/// picture (LLP 1145 D5).
final class RasterDestinationTests: XCTestCase {
    func testAffectedRevealKeepsDistinctRootsInFirstSeenOrderUntilCleared() {
        _ = NSApplication.shared
        let presenter = Presenter()
        defer { presenter.reset() }
        let reveal = RevealCoordinator()
        let first = NodeView(id: 1, kind: "view", presenter: presenter)
        let second = NodeView(id: 1, kind: "view", presenter: presenter)
        reveal.noteAffected(under: first)
        reveal.noteAffected(under: second)
        reveal.noteAffected(under: first)
        XCTAssertEqual(reveal.affectedSubtrees.compactMap(\.view).map(ObjectIdentifier.init),
                       [ObjectIdentifier(first), ObjectIdentifier(second)])

        weak var released: NodeView?
        autoreleasepool {
            let temporary = NodeView(id: 2, kind: "view", presenter: presenter)
            released = temporary
            reveal.noteAffected(under: temporary)
            reveal.noteAffected(under: temporary)
            XCTAssertEqual(reveal.affectedSubtrees.count, 3)
        }
        XCTAssertNil(released, "observing a subtree does not keep it mounted")
        XCTAssertNil(reveal.affectedSubtrees.last?.view)

        reveal.noteAffected(under: nil)
        XCTAssertTrue(reveal.affectedAll)
        reveal.clearBatchAffected()
        XCTAssertTrue(reveal.affectedSubtrees.isEmpty)
        XCTAssertFalse(reveal.affectedAll)
        reveal.noteAffected(under: second)
        reveal.noteAffected(under: first)
        XCTAssertEqual(reveal.affectedSubtrees.compactMap(\.view).map(ObjectIdentifier.init),
                       [ObjectIdentifier(second), ObjectIdentifier(first)])
    }

    func testAHiddenPictureIsNotDecodedAndLoadsFromItsHeader() throws {
        let (root, resolver, presenter, column, node, loader, window) = try fixture()
        defer { loader.shutdown(); node.raster = nil; window.close(); try? FileManager.default.removeItem(at: root) }
        try png(root, "hidden.png", width: 1200, height: 600)
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in reported.append(sizes.last?.1) }
        hide(column, loader)
        node.loadGeneration = 1
        loader.load(node, source: "hidden.png", resolver: resolver)
        waitFor("hidden header load") { loader.testAnnounced.contains { $0.view == node.id } && !reported.isEmpty }
        XCTAssertNil(node.raster)
        XCTAssertEqual(loader.testWorkerRequests, 0, "worker handoff starts no decode while hidden")
        XCTAssertFalse(loader.testHasRequest(node.id), "hidden interest holds no decode request")
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0, "no decode for a picture that shows nothing")
        XCTAssertEqual(reported, [CGSize(width: 1200, height: 600)])
        XCTAssertNil(loader.testAnnounced.first { $0.view == node.id }?.failure)
        XCTAssertFalse(loader.loading(inside: column))
        XCTAssertEqual(loader.loadingOnScreen, 0, "hidden header-loaded picture is not loading on screen")

        show(column, loader)
        XCTAssertTrue(loader.loading(inside: column), "its first pixels are still owed")
        XCTAssertEqual(loader.loadingOnScreen, 1, "shown header-loaded picture counts immediately before wake")
        waitFor("shown picture decodes") { node.raster != nil }
        XCTAssertFalse(loader.loading(inside: column))
        XCTAssertEqual(loader.loadingOnScreen, 0)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == node.id }.count, 1, "one event per source")
    }

    func testHidingBeforeWorkerSubmissionPreventsQueueAdmissionAndDecode() throws {
        let (root, resolver, presenter, column, node, loader, window) = try fixture()
        defer {
            loader.backend.testBeforeSubmit = nil; loader.backend.testAfterInspect = nil
            loader.shutdown(); node.raster = nil; window.close(); try? FileManager.default.removeItem(at: root)
        }
        try png(root, "picture.png", width: 800, height: 600)
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in reported.append(sizes.last?.1) }
        let entered = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0), finished = DispatchSemaphore(value: 0)
        loader.backend.testBeforeSubmit = { _ in entered.signal(); _ = release.wait(timeout: .now() + 5) }
        loader.backend.testAfterInspect = { _ in finished.signal() }
        node.loadGeneration = 1
        loader.load(node, source: "picture.png", resolver: resolver)
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success, "worker paused immediately before submission")

        // Hide on main, retiring the handoff before the worker enters atomic submit.
        hide(column, loader)
        release.signal()
        XCTAssertEqual(finished.wait(timeout: .now() + 5), .success, "worker completed after hide")
        let d = loader.diagnostics
        XCTAssertEqual(d["cancelled"] as? UInt64, 0, "no request was admitted and later cancelled")
        XCTAssertEqual(d["decoded"] as? Int, 0, "no decode ran")
        XCTAssertEqual(d["pending"] as? UInt64, 0); XCTAssertEqual(d["sessionRunning"] as? UInt64, 0); XCTAssertEqual(d["ready"] as? UInt64, 0)
        XCTAssertEqual(loader.testWorkerRequests, 0)

        waitFor("hidden header load settles") { loader.testAnnounced.contains { $0.view == node.id } && reported == [CGSize(width: 800, height: 600)] }
        XCTAssertNil(node.raster)
        XCTAssertEqual(loader.diagnostics["cancelled"] as? UInt64, 0)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)
    }

    func testHidingAPictureWhileItsDecodeWaitsLetsItGoAndLoadsFromItsHeader() throws {
        let (root, resolver, presenter, column, node, loader, window) = try fixture()
        let seed = NodeView(id: 3, kind: "image", presenter: presenter)
        let probe = NodeView(id: 4, kind: "image", presenter: presenter)
        defer {
            loader.testRequest = nil; loader.shutdown(); node.raster = nil; seed.raster = nil; probe.raster = nil; window.close()
            try? FileManager.default.removeItem(at: root)
        }
        try png(root, "picture.png", width: 1200, height: 600)
        try png(root, "probe.png", width: 64, height: 64)
        // Another view reads the header first, so the next view's decode is asked for at once.
        presenter.views[seed.id] = seed; presenter.viewport.addSubview(seed)
        seed.frame = NSRect(x: 0, y: 100, width: 32, height: 32); seed.loadGeneration = 1
        loader.load(seed, source: "picture.png", resolver: resolver)
        waitFor("seed picture decodes") { seed.raster != nil }
        // The core's queue is full: the decode waits, as a busy machine's does.
        var refused = false
        loader.testRequest = { _ in refused = true; return (0, 8) }
        node.loadGeneration = 1
        loader.load(node, source: "picture.png", resolver: resolver)
        waitFor("queue refusal") { refused }
        XCTAssertEqual(loader.diagnostics["deferred"] as? Int, 1)
        hide(column, loader)
        waitFor("hidden header load") { loader.testAnnounced.contains { $0.view == node.id } }
        XCTAssertEqual(loader.diagnostics["deferred"] as? Int, 0, "its decode is let go")
        loader.testRequest = nil
        presenter.views[probe.id] = probe; presenter.viewport.addSubview(probe)
        probe.frame = NSRect(x: 40, y: 100, width: 32, height: 32); probe.loadGeneration = 1
        loader.load(probe, source: "probe.png", resolver: resolver)
        waitFor("probe picture decodes") { probe.raster != nil }
        XCTAssertNil(node.raster)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 2, "only the shown views'")
    }

    func testADecodeThatFailsAfterAHeaderLoadFiresNothingAndLeavesNoSize() throws {
        let (root, resolver, presenter, column, node, loader, window) = try fixture()
        defer { loader.shutdown(); node.raster = nil; window.close(); try? FileManager.default.removeItem(at: root) }
        try png(root, "hidden.png", width: 1200, height: 600)
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in reported.append(sizes.last?.1) }
        hide(column, loader)
        node.loadGeneration = 1
        loader.load(node, source: "hidden.png", resolver: resolver)
        waitFor("hidden header load") { loader.testAnnounced.contains { $0.view == node.id } && !reported.isEmpty }
        // The decode the shown picture asks for fails for good (the core's "decode failed").
        loader.testRequest = { _ in (0, 15) }
        show(column, loader)
        waitFor("natural size cleared on decode failure") { reported.count == 2 }
        XCTAssertEqual(reported.last, .some(nil), "a picture that fails for good has no natural size")
        XCTAssertNil(node.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == node.id }.map(\.failure), [nil], "no error follows the load")
    }

    func testAReplacementThatFailsTakesTheOldPictureDown() throws {
        let (root, resolver, presenter, _, node, loader, window) = try fixture()
        defer { loader.shutdown(); node.raster = nil; window.close(); try? FileManager.default.removeItem(at: root) }
        try png(root, "first.png", width: 120, height: 80)
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in reported.append(sizes.last?.1) }
        for (generation, replacement) in [(2, "missing.png"), (3, "data:image/png;base64," + String(repeating: "A", count: RasterInput.dataLimit))] {
            node.loadGeneration = generation - 1
            loader.load(node, source: "first.png", resolver: resolver)
            waitFor("first picture decodes") { node.raster != nil }
            reported.removeAll()
            node.loadGeneration = generation
            loader.load(node, source: replacement, resolver: resolver)
            waitFor("replacement failure clears size") { reported.last == .some(nil) }
            XCTAssertNil(node.raster, "\(replacement.prefix(20)) leaves no picture")
        }
    }

    func testASourceRefusedAtOnceIsTheViewsAndTheOldSourceLoadsAgain() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination")
        defer { session.destroy() }
        let presenter = Presenter(); presenter.session = session
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        presenter.views[2] = node
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 80, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; window.close() }
        window.contentView = presenter.viewport; presenter.viewport.addSubview(node)
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in reported.append(sizes.last?.1) }
        let first = try dataURL(width: 12, height: 8)
        let second = try dataURL(width: 24, height: 16)
        let overLimit = "data:image/png;base64," + String(repeating: "A", count: RasterInput.dataLimit)
        node.applyProps(set: ["imageSource": first], clear: [])
        waitFor("first data URL decodes") { node.raster != nil }
        node.applyProps(set: ["imageSource": overLimit], clear: [])
        XCTAssertNil(node.raster)
        waitFor("over-limit refusal clears size") { reported.last == .some(nil) }
        node.applyProps(set: ["imageSource": first], clear: [])
        waitFor("previous source reloads") { node.raster != nil }
        XCTAssertEqual(reported.last, .some(CGSize(width: 12, height: 8)))

        // Replacing again on the same turn before `withdraw`'s async clear or
        // `refuse`'s queued error runs must neither clobber the newer source's
        // natural size nor deliver the stale refusal's `error`.
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let deliveredBefore = loader.testDelivered.count
        reported.removeAll()
        node.applyProps(set: ["imageSource": overLimit], clear: [])
        node.applyProps(set: ["imageSource": second], clear: [])
        waitFor("replacement data URL decodes") { node.raster != nil && reported.contains(.some(CGSize(width: 24, height: 16))) }
        waitForMainQueue("any stale withdraw clear or error")
        XCTAssertEqual(reported, [.some(CGSize(width: 24, height: 16))])
        let delivered = loader.testDelivered.dropFirst(deliveredBefore).filter { $0.view == node.id }
        XCTAssertEqual(delivered.map(\.failure), [nil], "the superseded synchronous refusal delivers no error")
    }

    func testAPackagePictureUnderDisplayNoneWaitsUntilShownAndRevokesWhileHidden() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 3, kind: "image", presenter: presenter)
        presenter.views[1] = column; presenter.views[2] = node; presenter.views[3] = sentinel
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 60, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; sentinel.raster = nil; window.close() }
        window.contentView = presenter.viewport; presenter.viewport.addSubview(column); column.addSubview(node)
        presenter.viewport.addSubview(sentinel)

        let picture = try cgImage(width: 40, height: 30)
        var admissions: [(String, Bool)] = []
        var asks: [String] = []
        loader.pictures.testAdmit = { source, count in
            guard source.hasPrefix("photos:") else { return nil }
            admissions.append((source, count))
            if source == "photos:denied" { return ["error": "NotAllowedError", "message": "permission photos is denied"] }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            done(.success(RasterInput.picture(picture)))
        }

        // First load of a hidden package picture admits once and never asks until shown.
        column.applyStyle(["display": .string("none")])
        node.applyProps(set: ["imageSource": "photos:first"], clear: [])
        XCTAssertFalse(loader.loading(inside: column), "hidden wait is not loading")
        XCTAssertEqual(loader.loadingOnScreen, 0, "hidden package wait is not loading on screen")
        // A visible sentinel completes a full worker+main ask round before asserting the negative.
        sentinel.applyProps(set: ["imageSource": "photos:sentinel-1"], clear: [])
        waitFor("sentinel-1 decodes") { sentinel.raster != nil }
        XCTAssertEqual(admissions.filter { $0.0 == "photos:first" }.map(\.1), [true])
        XCTAssertEqual(asks, ["photos:sentinel-1"], "a hidden package picture is not asked of its implementation")
        XCTAssertNil(node.raster)

        // Showing immediately counts as loading (both fragment and on-screen, before async wake),
        // rechecks without double-counting, and asks once.
        column.applyStyle(["display": .string("block")])
        XCTAssertTrue(loader.loading(inside: column), "shown package wait is loading before wake runs")
        XCTAssertEqual(loader.loadingOnScreen, 1, "shown package wait counts on screen before wake runs")
        waitFor("shown package picture decodes") { node.raster != nil }
        XCTAssertFalse(loader.loading(inside: column))
        XCTAssertEqual(loader.loadingOnScreen, 0)
        XCTAssertEqual(admissions.filter { $0.0 == "photos:first" }.map(\.1), [true, false, false])
        XCTAssertEqual(asks, ["photos:sentinel-1", "photos:first"])

        // A hidden package picture revoked while waiting fires `error` and is never asked when shown.
        column.applyStyle(["display": .string("none")])
        node.applyProps(set: ["imageSource": "photos:revoked"], clear: [])
        loader.revokePicture("photos:revoked")
        XCTAssertNil(node.raster, "revoking a replacement clears the old picture")
        XCTAssertEqual(loader.testAnnounced.last?.failure, "revoked")
        column.applyStyle(["display": .string("block")])
        sentinel.raster = nil
        sentinel.applyProps(set: ["imageSource": "photos:sentinel-2"], clear: [])
        waitFor("sentinel-2 decodes") { asks.contains("photos:sentinel-2") && sentinel.raster != nil }
        XCTAssertFalse(asks.contains("photos:revoked"))

        // A refused package picture under `display: none` fails immediately.
        column.applyStyle(["display": .string("none")])
        node.applyProps(set: ["imageSource": "photos:denied"], clear: [])
        XCTAssertEqual(loader.testAnnounced.last?.failure, "permission photos is denied")
        XCTAssertFalse(asks.contains("photos:denied"))
    }

    func testAPackagePictureHiddenBeforeAskedIsNotAskedAtPlaceholderSize() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-hidden-queued")
        defer { session.destroy() }
        let loader = RasterLoader(metadataLimit: 1)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let holdNode = NodeView(id: 2, kind: "image", presenter: presenter)
        let secondNode = NodeView(id: 3, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 4, kind: "image", presenter: presenter)
        let sentinel2 = NodeView(id: 5, kind: "image", presenter: presenter)
        let queuedNode = NodeView(id: 7, kind: "image", presenter: presenter)
        for v in [column, holdNode, secondNode, sentinel, sentinel2, queuedNode] { presenter.views[v.id] = v }
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        holdNode.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        secondNode.frame = NSRect(x: 50, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 100, y: 0, width: 40, height: 30)
        sentinel2.frame = NSRect(x: 150, y: 0, width: 40, height: 30)
        queuedNode.frame = NSRect(x: 50, y: 40, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 240, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            loader.shutdown()
            for v in [holdNode, secondNode, sentinel, sentinel2, queuedNode] { v.raster = nil }
            window.close()
        }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(holdNode); presenter.viewport.addSubview(column)
        column.addSubview(secondNode); column.addSubview(queuedNode)
        presenter.viewport.addSubview(sentinel); presenter.viewport.addSubview(sentinel2)

        let picture = try cgImage(width: 40, height: 30)
        let resolver = AssetResolver(root: URL(fileURLWithPath: NSTemporaryDirectory()))
        var asks: [(source: String, w: Int, h: Int)] = []
        var holdDone: ((Result<RasterInput, Error>) -> Void)?
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, w, h, _, done in
            asks.append((source, w, h))
            if source == "photos:hold" { holdDone = done; return }
            done(.success(RasterInput.picture(picture)))
        }

        // First picture holds the single metadata slot; second is deferred while visible, then hidden with zero frame before admitted.
        holdNode.loadGeneration = 1
        loader.load(holdNode, source: "photos:hold", resolver: resolver)
        waitFor("hold ask starts") { holdDone != nil }
        secondNode.loadGeneration = 1
        loader.load(secondNode, source: "photos:second", resolver: resolver)
        secondNode.frame = .zero
        hide(column, loader)
        sentinel.loadGeneration = 1
        loader.load(sentinel, source: "photos:sentinel", resolver: resolver)
        holdDone?(.success(RasterInput.picture(picture)))
        waitFor("deferred second moves to pictureWaits") {
            holdNode.raster != nil && sentinel.raster != nil
                && loader.diagnostics["deferredAdmission"] as? Int == 0
                && loader.testPictureWaits == 1 && !loader.testHasInterest(secondNode.id)
        }
        XCTAssertFalse(asks.contains { $0.source == "photos:second" }, "a deferred package picture hidden before admitted is not asked")
        XCTAssertNil(secondNode.raster)

        // Showing it with its real frame asks at its device-pixel size, never 512x512.
        let scale = window.backingScaleFactor
        let expectedW = max(1, Int((40 * scale).rounded(.up)))
        let expectedH = max(1, Int((30 * scale).rounded(.up)))
        secondNode.frame = NSRect(x: 50, y: 0, width: 40, height: 30)
        show(column, loader)
        waitFor("second decodes once shown") { secondNode.raster != nil }
        let secondAsk = try XCTUnwrap(asks.first { $0.source == "photos:second" })
        XCTAssertEqual(secondAsk.w, expectedW); XCTAssertEqual(secondAsk.h, expectedH)

        // An already-admitted package picture hidden on the same turn before askPicture runs returns to pictureWaits without asking.
        queuedNode.loadGeneration = 1
        loader.load(queuedNode, source: "photos:queued", resolver: resolver)
        XCTAssertTrue(loader.testHasInterest(queuedNode.id))
        queuedNode.frame = .zero
        hide(column, loader)
        sentinel2.loadGeneration = 1
        loader.load(sentinel2, source: "photos:sentinel-2", resolver: resolver)
        waitFor("queued returns to pictureWaits and sentinel-2 completes") {
            sentinel2.raster != nil && loader.testPictureWaits == 1 && !loader.testHasInterest(queuedNode.id)
        }
        XCTAssertFalse(asks.contains { $0.source == "photos:queued" }, "an admitted package picture hidden before asked is not asked")
        XCTAssertNil(queuedNode.raster)
    }

    func testSharedSourcePackageAskSelectsShownViewWhenBothInterestsAreLive() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-shared")
        defer { session.destroy() }
        // Standalone loader (not `session.rasters`) so hiding `hiddenShared` on the same turn
        // does not schedule a wake that removes `hiddenShared` before `askPicture` runs.
        let loader = RasterLoader()
        let presenter = Presenter(); presenter.session = session
        let hiddenShared = NodeView(id: 5, kind: "image", presenter: presenter)
        let visibleShared = NodeView(id: 6, kind: "image", presenter: presenter)
        presenter.views[5] = hiddenShared; presenter.views[6] = visibleShared
        hiddenShared.frame = NSRect(x: 0, y: 0, width: 12, height: 8)
        visibleShared.frame = NSRect(x: 20, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 120, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { loader.shutdown(); hiddenShared.raster = nil; visibleShared.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(hiddenShared); presenter.viewport.addSubview(visibleShared)

        let picture = try cgImage(width: 40, height: 30)
        let resolver = AssetResolver(root: URL(fileURLWithPath: NSTemporaryDirectory()))
        var sawBothInterestsAtAsk = false
        var sharedAsk: (w: Int, h: Int)?
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { _, w, h, _, done in
            sawBothInterestsAtAsk = loader.testHasInterest(hiddenShared.id) && loader.testHasInterest(visibleShared.id)
            sharedAsk = (w, h)
            done(.success(RasterInput.picture(picture)))
        }

        hiddenShared.loadGeneration = 1; visibleShared.loadGeneration = 1
        loader.load(hiddenShared, source: "photos:shared", resolver: resolver)
        loader.load(visibleShared, source: "photos:shared", resolver: resolver)
        XCTAssertTrue(loader.testHasInterest(hiddenShared.id) && loader.testHasInterest(visibleShared.id))
        hiddenShared.applyStyle(["display": .string("none")])
        hiddenShared.frame = .zero
        waitFor("visible shared decodes") { visibleShared.raster != nil }

        let scale = window.backingScaleFactor
        let expectedW = max(1, Int((40 * scale).rounded(.up)))
        let expectedH = max(1, Int((30 * scale).rounded(.up)))
        XCTAssertTrue(sawBothInterestsAtAsk, "both interests were live when askPicture chose the size")
        let ask = try XCTUnwrap(sharedAsk)
        XCTAssertEqual(ask.w, expectedW); XCTAssertEqual(ask.h, expectedH)
        XCTAssertNil(hiddenShared.raster)
    }

    func testShownPackagePictureWithEmptyLayoutBoxAsksThumbnailAndDraws() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-empty-box")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let zeroNode = NodeView(id: 2, kind: "image", presenter: presenter)
        let wideNode = NodeView(id: 3, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 4, kind: "image", presenter: presenter)
        for v in [zeroNode, wideNode, sentinel] { presenter.views[v.id] = v }
        zeroNode.frame = .zero
        wideNode.frame = .zero
        sentinel.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            for v in [zeroNode, wideNode, sentinel] { v.raster = nil }
            window.close()
        }
        window.contentView = presenter.viewport
        for v in [zeroNode, wideNode, sentinel] { presenter.viewport.addSubview(v) }

        let picture = try cgImage(width: 40, height: 30)
        var asks: [(source: String, w: Int, h: Int)] = []
        var reported: [(UInt32, CGSize?)] = []
        presenter.onIntrinsic = { sizes in reported.append(contentsOf: sizes) }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, w, h, _, done in
            asks.append((source, w, h))
            done(.success(RasterInput.picture(picture)))
        }

        // Before first presenter layout, native `layout()` and `image_rendering` changes must not trigger 512pt asks.
        zeroNode.applyProps(set: ["imageSource": "photos:zero"], clear: [])
        wideNode.applyProps(set: ["imageSource": "photos:wide"], clear: [])
        zeroNode.needsLayout = true; wideNode.needsLayout = true
        window.layoutIfNeeded()
        zeroNode.applyStyle(["image_rendering": .string("pixelated")])
        XCTAssertEqual(loader.testPictureWaits, 2)
        sentinel.applyProps(set: ["imageSource": "photos:sentinel"], clear: [])
        waitFor("sentinel decodes while empty views await presenter layout") { sentinel.raster != nil }
        XCTAssertEqual(asks.map(\.source), ["photos:sentinel"], "unlaid-out package pictures wait for presenter layout")

        // Once presenter layout gives them 0x0 and 120x0, both ask the 512pt thumbnail (never 360x1), draw, and fire load.
        let scale = window.backingScaleFactor
        let thumb = max(1, Int((512 * scale).rounded(.up)))
        presenter.applyFrame(zeroNode, .zero)
        presenter.applyFrame(wideNode, CGRect(x: 0, y: 0, width: 120, height: 0))
        waitFor("empty-box package pictures draw and fire load") {
            zeroNode.raster != nil && wideNode.raster != nil
                && loader.testAnnounced.contains { $0.view == zeroNode.id && $0.failure == nil }
                && loader.testAnnounced.contains { $0.view == wideNode.id && $0.failure == nil }
                && reported.contains { $0.0 == zeroNode.id && $0.1 == CGSize(width: 40, height: 30) }
                && reported.contains { $0.0 == wideNode.id && $0.1 == CGSize(width: 40, height: 30) }
        }
        let zeroAsk = try XCTUnwrap(asks.first { $0.source == "photos:zero" })
        let wideAsk = try XCTUnwrap(asks.first { $0.source == "photos:wide" })
        XCTAssertEqual(zeroAsk.w, thumb); XCTAssertEqual(zeroAsk.h, thumb)
        XCTAssertEqual(wideAsk.w, thumb); XCTAssertEqual(wideAsk.h, thumb, "one-sided 120x0 box never asks a 1-pixel height")
    }

    func testPackagePictureHiddenAfterHeaderLandsFiresNoLoadUntilShown() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-hidden-after-header")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 3, kind: "image", presenter: presenter)
        for v in [column, node, sentinel] { presenter.views[v.id] = v }
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 60, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            loader.testRequest = nil; node.raster = nil; sentinel.raster = nil; window.close()
        }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(column); column.addSubview(node); presenter.viewport.addSubview(sentinel)

        let picture = try cgImage(width: 40, height: 30)
        var reportedForNode: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reportedForNode.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { _, _, _, _, done in done(.success(RasterInput.picture(picture))) }

        // Hold decode admission so the package picture's header lands while its decode has not yet run.
        loader.testRequest = { _ in (0, 8) }
        node.applyProps(set: ["imageSource": "photos:midflight"], clear: [])
        waitFor("header lands while decode waits") { loader.diagnostics["deferred"] as? Int == 1 }
        XCTAssertTrue(reportedForNode.isEmpty)
        XCTAssertTrue(loader.testAnnounced.filter { $0.view == node.id }.isEmpty)

        // Hide before pixels land: must neither fire `load` nor report a natural size.
        column.applyStyle(["display": .string("none")])
        waitFor("hidden package returns to pictureWaits") { loader.testPictureWaits == 1 && loader.diagnostics["deferred"] as? Int == 0 }
        loader.testRequest = nil
        sentinel.applyProps(set: ["imageSource": "photos:sentinel"], clear: [])
        waitFor("sentinel decodes") { sentinel.raster != nil }
        XCTAssertNil(node.raster)
        XCTAssertTrue(reportedForNode.isEmpty, "hidden package picture reports no natural size")
        XCTAssertTrue(loader.testAnnounced.filter { $0.view == node.id }.isEmpty, "hidden package picture fires no header load")

        // Show: draws, reports natural size, and fires `load`.
        column.applyStyle(["display": .string("block")])
        waitFor("shown package draws and fires load") {
            node.raster != nil && reportedForNode == [.some(CGSize(width: 40, height: 30))]
                && loader.testAnnounced.filter { $0.view == node.id }.map(\.failure) == [nil]
        }
    }

    func testHidingAPackagePictureDuringResolutionUpdateFiresOneLoad() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-resize-hide")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        presenter.views[1] = column; presenter.views[2] = node
        column.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        node.frame = NSRect(x: 0, y: 0, width: 20, height: 15)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { loader.testRequest = nil; node.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(column); column.addSubview(node)

        let picture = try cgImage(width: 320, height: 240)
        var reportedForNode: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reportedForNode.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { _, _, _, _, done in done(.success(RasterInput.picture(picture))) }

        // First draw delivers pixels, natural size, and one `load`.
        node.applyProps(set: ["imageSource": "photos:resize"], clear: [])
        waitFor("first draw and load") {
            node.raster != nil && loader.testDelivered.contains { $0.view == node.id && $0.failure == nil }
        }
        let firstRaster = try XCTUnwrap(node.raster)

        // Grow past the decode band with the new decode held, then hide and re-show.
        loader.testRequest = { _ in (0, 8) }
        node.frame = NSRect(x: 0, y: 0, width: 160, height: 120)
        loader.resized(node)
        waitFor("resize decode waits") { loader.diagnostics["deferred"] as? Int == 1 }
        column.applyStyle(["display": .string("none")])
        waitFor("hiding during resize returns to pictureWaits") { loader.testPictureWaits == 1 }

        loader.testRequest = nil
        column.applyStyle(["display": .string("block")])
        waitFor("larger raster lands after re-show") {
            loader.testPictureWaits == 0 && (node.raster.map { $0 !== firstRaster } ?? false)
        }
        waitForMainQueue("any duplicate load delivery")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == node.id }.map(\.failure), [nil], "no second load announced")
        XCTAssertEqual(loader.testDelivered.filter { $0.view == node.id }.map(\.failure), [nil], "exactly one load delivered")
        XCTAssertEqual(reportedForNode.count, 1, "natural size reported once")
    }

    func testCancelledPackageAskFreesMetadataSlotAndRevocationDrainsDeferred() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-package-cancel-slot")
        defer { session.destroy() }
        let loader = RasterLoader(metadataLimit: 1)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let holdNode = NodeView(id: 2, kind: "image", presenter: presenter)
        let otherNode = NodeView(id: 3, kind: "image", presenter: presenter)
        let deferredNode = NodeView(id: 4, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 5, kind: "image", presenter: presenter)
        for v in [column, holdNode, otherNode, deferredNode, sentinel] { presenter.views[v.id] = v }
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        holdNode.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        otherNode.frame = NSRect(x: 50, y: 0, width: 40, height: 30)
        deferredNode.frame = NSRect(x: 100, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 150, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 240, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            loader.shutdown()
            for v in [holdNode, otherNode, deferredNode, sentinel] { v.raster = nil }
            window.close()
        }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(column); column.addSubview(holdNode)
        presenter.viewport.addSubview(otherNode); presenter.viewport.addSubview(deferredNode); presenter.viewport.addSubview(sentinel)

        let picture = try cgImage(width: 40, height: 30)
        let resolver = AssetResolver(root: URL(fileURLWithPath: NSTemporaryDirectory()))
        var asks: [String] = []
        var heldReplies: [String: (Result<RasterInput, Error>) -> Void] = [:]
        var holdOnce = true
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            if source == "photos:hold", holdOnce { holdOnce = false; heldReplies[source] = done; return }
            if source == "photos:hold-2" { heldReplies[source] = done; return }
            done(.success(RasterInput.picture(picture)))
        }

        // Part A: hold reply for `photos:hold`, then hide `holdNode`. The single metadata slot frees at once for `photos:other`.
        holdNode.loadGeneration = 1
        loader.load(holdNode, source: "photos:hold", resolver: resolver)
        waitFor("first hold ask") { heldReplies["photos:hold"] != nil }
        hide(column, loader)
        otherNode.loadGeneration = 1
        loader.load(otherNode, source: "photos:other", resolver: resolver)
        waitFor("other photo admitted while abandoned reply is still held") { otherNode.raster != nil }

        // Showing `holdNode` asks fresh and draws; delivering the stale reply afterwards perturbs nothing.
        show(column, loader)
        waitFor("re-shown holdNode draws from fresh ask") { holdNode.raster != nil }
        heldReplies["photos:hold"]?(.failure(RasterFailure.decode))
        waitForMainQueue("late cancelled reply ignored")
        XCTAssertNotNil(holdNode.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == holdNode.id }.map(\.failure), [nil])

        // Part B: a deferred package picture hidden and revoked before wake is drained and never inspected as a file.
        holdNode.loadGeneration = 2
        loader.load(holdNode, source: "photos:hold-2", resolver: resolver)
        waitFor("second hold ask occupies single slot") { heldReplies["photos:hold-2"] != nil }
        deferredNode.loadGeneration = 1
        loader.load(deferredNode, source: "photos:revoked-deferred", resolver: resolver)
        XCTAssertEqual(loader.diagnostics["deferredAdmission"] as? Int, 1)
        deferredNode.applyStyle(["display": .string("none")])
        loader.revokePicture("photos:revoked-deferred")
        XCTAssertEqual(loader.diagnostics["deferredAdmission"] as? Int, 0, "revocation drains deferred assignments")
        XCTAssertEqual(loader.testAnnounced.last?.failure, "revoked")
        heldReplies["photos:hold-2"]?(.success(RasterInput.picture(picture)))
        deferredNode.applyStyle(["display": .string("block")])
        sentinel.loadGeneration = 1
        loader.load(sentinel, source: "photos:sentinel-after-revoke", resolver: resolver)
        waitFor("sentinel after revoke decodes") { sentinel.raster != nil }
        XCTAssertFalse(asks.contains("photos:revoked-deferred"))
        XCTAssertNil(deferredNode.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == deferredNode.id }.map(\.failure), ["revoked"])
    }

    func testOverLimitDataClearsRefusedPictureAndReadmitChecksGeneration() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-refused-cleared")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 3, kind: "image", presenter: presenter)
        presenter.views[2] = node; presenter.views[3] = sentinel
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 50, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 120, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; sentinel.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(node); presenter.viewport.addSubview(sentinel)

        let picture = try cgImage(width: 40, height: 30)
        var denied = true
        var asks: [String] = []
        var reportedForNode: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reportedForNode.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            if source == "photos:abc", denied { return ["error": "NotAllowedError", "message": "denied"] }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            done(.success(RasterInput.picture(picture)))
        }

        // Denied package picture followed by an over-limit `data:` source must not be readmitted later.
        node.applyProps(set: ["imageSource": "photos:abc"], clear: [])
        let overLimit = "data:image/png;base64," + String(repeating: "A", count: RasterInput.dataLimit)
        node.applyProps(set: ["imageSource": overLimit], clear: [])
        waitFor("over-limit refusal clears size") { reportedForNode.last == .some(nil) }
        reportedForNode.removeAll()
        denied = false
        loader.readmitPictures()
        sentinel.applyProps(set: ["imageSource": "photos:after"], clear: [])
        waitFor("sentinel after readmit decodes") { sentinel.raster != nil }
        XCTAssertEqual(asks, ["photos:after"], "stale refused package picture is not readmitted after replacement")
        XCTAssertNil(node.raster)
        XCTAssertTrue(reportedForNode.isEmpty)
    }

    func testRevokingDisplayedPackagePictureDuringReplacementWithdrawsImmediatelyAndKeepsReplacement() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let root = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("exact-revoke-replacing-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        try png(root, "b.png", width: 90, height: 45)
        let resolver = AssetResolver(root: root)
        let session = ExactApp.shared.makeSession(label: "raster-destination-revoke-replacing")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        presenter.views[1] = column; presenter.views[2] = node
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 240, height: 140), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(column); column.addSubview(node)

        let picA = try cgImage(width: 40, height: 30)
        let picB = try cgImage(width: 80, height: 60)
        var heldB: ((Result<RasterInput, Error>) -> Void)?
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reported.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            if source == "photos:b" { heldB = done } else { done(.success(RasterInput.picture(picA))) }
        }

        // Show A, assign slow B, revoke A before B replies: A's pixels and natural size go immediately while B stays live.
        node.applyProps(set: ["imageSource": "photos:a"], clear: [])
        waitFor("photo A draws") { node.raster != nil && reported.contains(.some(CGSize(width: 40, height: 30))) }
        reported.removeAll()
        node.applyProps(set: ["imageSource": "photos:b"], clear: [])
        waitFor("photo B ask is held") { heldB != nil }
        XCTAssertNotNil(node.raster, "replacement keeps A visible until B or revocation")
        loader.revokePicture("photos:a")
        XCTAssertNil(node.raster, "revoking A removes A's pixels immediately even while B loads")
        waitFor("revoking A clears A's stale natural size") { reported.last == .some(nil) }
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == node.id }.map(\.failure), [nil], "no revoked error for B")
        heldB?(.success(RasterInput.picture(picB)))
        waitFor("photo B still lands and draws") {
            node.raster != nil && reported.last == .some(CGSize(width: 80, height: 60))
        }
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == node.id }.map(\.failure), [nil, nil])

        // If replacement B already reported its own natural size from its header while hidden,
        // revoking A removes A's pixels without clearing B's reported size.
        node.applyProps(set: ["imageSource": "photos:a2"], clear: [])
        waitFor("photo A2 draws") { node.displayedSource == "photos:a2" }
        reported.removeAll()
        hide(column, loader)
        node.loadGeneration += 1
        loader.load(node, source: "b.png", resolver: resolver)
        waitFor("hidden b.png reports its own natural size") { reported.contains(.some(CGSize(width: 90, height: 45))) }
        XCTAssertEqual(node.displayedSource, "photos:a2")
        loader.revokePicture("photos:a2")
        XCTAssertNil(node.raster, "revoking A2 removes A2's pixels immediately")
        waitForMainQueue("no clear overwrites b.png's reported size")
        XCTAssertEqual(reported.last, .some(CGSize(width: 90, height: 45)))
    }

    func testDeniedPackagePictureReadmissionFiresErrorOnceAndDrawsWithoutSecondLoad() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-denied-readmit")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        presenter.views[2] = node
        node.frame = NSRect(x: 0, y: 0, width: 20, height: 15)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 160), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(node)

        let picture = try cgImage(width: 240, height: 180)
        var denied = true
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reported.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            if denied { return ["error": "NotAllowedError", "message": "denied"] }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { _, _, _, _, done in
            done(.success(RasterInput.picture(picture)))
        }

        node.applyProps(set: ["imageSource": "photos:perm"], clear: [])
        waitFor("denied error fires once") { loader.testAnnounced.contains { $0.view == 2 && $0.failure == "denied" } }
        XCTAssertNil(node.raster)

        denied = false
        loader.readmitPictures()
        waitFor("readmitted picture draws and reports natural size") {
            node.raster != nil && reported.last == .some(CGSize(width: 240, height: 180))
        }
        waitForMainQueue("no duplicate load arrives")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), ["denied"],
                       "admission refusal followed by readmission emits only the first outcome")

        // If permission is later denied before re-entering from `pictureWaits` during
        // a resolution update, the displayed backing is withdrawn while preserving first-event accounting.
        loader.testRequest = { _ in (0, 8) }
        node.frame = NSRect(x: 0, y: 0, width: 160, height: 120)
        loader.resized(node)
        waitFor("resize decode waits") { loader.diagnostics["deferred"] as? Int == 1 }
        node.applyStyle(["display": .string("none")])
        waitFor("hidden shown package moves to pictureWaits") { loader.testPictureWaits == 1 }
        loader.testRequest = nil
        denied = true
        node.applyStyle(["display": .string("block")])
        waitFor("re-denied wait withdraws previous backing") { node.raster == nil && loader.testPictureWaits == 0 }
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), ["denied"])
    }

    func testDeferredPackagePictureRevalidatesAdmissionBeforeAskingImplementation() throws {
        let (root, resolver, presenter, column, _, _, window) = try fixture()
        defer { window.close(); try? FileManager.default.removeItem(at: root) }
        let session = ExactApp.shared.makeSession(label: "raster-destination-deferred-revalidate")
        defer { session.destroy() }
        presenter.session = session
        let loader = RasterLoader(budget: 32 * 1024 * 1024, sourceLimit: 8, metadataLimit: 1)
        defer { loader.shutdown() }

        let holdNode = NodeView(id: 10, kind: "image", presenter: presenter)
        let deferredNode = NodeView(id: 11, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 12, kind: "image", presenter: presenter)
        for v in [holdNode, deferredNode, sentinel] {
            presenter.views[v.id] = v
            v.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
            column.addSubview(v)
        }
        defer { holdNode.raster = nil; deferredNode.raster = nil; sentinel.raster = nil }

        let picture = try cgImage(width: 40, height: 30)
        var deniedSources = Set<String>()
        var asks: [String] = []
        var heldReply: ((Result<RasterInput, Error>) -> Void)?
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            if deniedSources.contains(source) { return ["error": "NotAllowedError", "message": "denied"] }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            if source == "photos:hold" { heldReply = done } else { done(.success(RasterInput.picture(picture))) }
        }

        // First draw an initial picture on deferredNode so we also verify withdrawal on later denial.
        deferredNode.loadGeneration = 1
        loader.load(deferredNode, source: "photos:initial", resolver: resolver)
        waitFor("initial photo draws") { deferredNode.raster != nil }

        // Hold the sole metadata slot, enqueue deferredNode while admitted, then revoke permission before slot opens.
        holdNode.loadGeneration = 1
        loader.load(holdNode, source: "photos:hold", resolver: resolver)
        waitFor("hold ask occupies single metadata slot") { heldReply != nil }

        deferredNode.loadGeneration = 2
        loader.load(deferredNode, source: "photos:denied-later", resolver: resolver)
        XCTAssertEqual(loader.diagnostics["deferredAdmission"] as? Int, 1)
        deniedSources.insert("photos:denied-later")

        heldReply?(.success(RasterInput.picture(picture)))
        waitFor("hold photo draws") { holdNode.raster != nil }
        sentinel.loadGeneration = 1
        loader.load(sentinel, source: "photos:sentinel", resolver: resolver)
        waitFor("sentinel decodes after deferred revalidation") { sentinel.raster != nil }

        XCTAssertFalse(asks.contains("photos:denied-later"), "denied deferred picture must never ask implementation")
        XCTAssertNil(deferredNode.raster, "denied read withdraws previous backing")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == deferredNode.id }.map(\.failure), [nil, "denied"])
    }

    func testDisplayedPackageIndexStaysBoundedAcrossViewRetirementSymbolAndReuse() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-displayed-index-bounded")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 120), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = presenter.viewport

        let picture = try cgImage(width: 40, height: 30)
        var heldB: ((Result<RasterInput, Error>) -> Void)?
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            if source == "photos:slow-b" { heldB = done } else { done(.success(RasterInput.picture(picture))) }
        }

        // Realize and retire distinct photo view IDs via forget, symbol replacement, and withdrawRaster.
        for i in 0..<18 {
            let id = UInt32(100 + i)
            let node = NodeView(id: id, kind: "image", presenter: presenter)
            presenter.views[id] = node
            node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
            presenter.viewport.addSubview(node)
            node.applyProps(set: ["imageSource": "photos:item-\(i)"], clear: [])
            waitFor("photo \(i) draws") { node.raster != nil }
            XCTAssertEqual(loader.testDisplayedPictures, 1)
            switch i % 3 {
            case 0:
                node.forget(); presenter.views[id] = nil; node.removeFromSuperview()
            case 1:
                node.applyProps(set: ["imageSource": "symbol:star"], clear: [])
                node.forget(); presenter.views[id] = nil; node.removeFromSuperview()
            default:
                node.withdrawRaster()
                node.forget(); presenter.views[id] = nil; node.removeFromSuperview()
            }
            XCTAssertEqual(loader.testDisplayedPictures, 0, "retired view \(id) must not remain indexed")
        }

        // Replacing A with slow B keeps A indexed until withdrawn.
        let keep = NodeView(id: 200, kind: "image", presenter: presenter)
        presenter.views[200] = keep
        keep.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        presenter.viewport.addSubview(keep)
        defer { keep.raster = nil }
        keep.applyProps(set: ["imageSource": "photos:keep-a"], clear: [])
        waitFor("keep-a draws") { keep.raster != nil }
        keep.applyProps(set: ["imageSource": "photos:slow-b"], clear: [])
        waitFor("slow-b ask starts") { heldB != nil }
        XCTAssertEqual(loader.testDisplayedPictures, 1, "index retained while A's pixels stay shown")
        loader.revokePicture("photos:keep-a")
        XCTAssertEqual(loader.testDisplayedPictures, 0)
        XCTAssertNil(keep.raster)
        heldB?(.failure(RasterFailure.decode))
    }

    func testPackagePictureChangedRefreshesPixelsAndSizeWithoutSecondEvent() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-picture-changed-event")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 3, kind: "image", presenter: presenter)
        presenter.views[2] = node; presenter.views[3] = sentinel
        node.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        sentinel.frame = NSRect(x: 50, y: 0, width: 40, height: 30)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 140, height: 80), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { node.raster = nil; sentinel.raster = nil; window.close() }
        window.contentView = presenter.viewport
        presenter.viewport.addSubview(node); presenter.viewport.addSubview(sentinel)

        let pic1 = try cgImage(width: 40, height: 30)
        let pic2 = try cgImage(width: 80, height: 60)
        var step = 0
        var reported: [CGSize?] = []
        presenter.onIntrinsic = { sizes in
            for (id, sz) in sizes where id == node.id { reported.append(sz) }
        }
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            if source == "photos:sentinel" { done(.success(RasterInput.picture(pic1))); return }
            step += 1
            if step == 1 { done(.success(RasterInput.picture(pic1))) }
            else if step == 2 { done(.success(RasterInput.picture(pic2))) }
            else { done(.failure(PackagePictureFailure(description: "NotFoundError"))) }
        }

        // Initial load delivers pixels, size, and one `load`.
        node.applyProps(set: ["imageSource": "photos:changing"], clear: [])
        waitFor("initial photo draws") { node.raster != nil && reported.last == .some(CGSize(width: 40, height: 30)) }
        let firstRaster = try XCTUnwrap(node.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), [nil])

        // Successful content-change refresh updates pixels and natural size with no second `load`.
        loader.pictureChanged("photos:changing")
        waitFor("refreshed pixels and size land") {
            (node.raster.map { $0 !== firstRaster } ?? false) && reported.last == .some(CGSize(width: 80, height: 60))
        }
        waitForMainQueue("no duplicate load after refresh")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), [nil])

        // Failed content-change refresh emits no `error` after the initial `load`.
        loader.pictureChanged("photos:changing")
        sentinel.applyProps(set: ["imageSource": "photos:sentinel"], clear: [])
        waitFor("sentinel finishes after failed refresh") { sentinel.raster != nil && step == 3 }
        waitForMainQueue("no error after failed refresh")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), [nil])
    }

    func testExplicitRevocationRetiresDeniedPictureAndIsIdempotent() throws {
        _ = NSApplication.shared
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-revoke-denied-idempotent")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let presenter = Presenter(); presenter.session = session
        let deniedNode = NodeView(id: 2, kind: "image", presenter: presenter)
        let shownNode = NodeView(id: 3, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 4, kind: "image", presenter: presenter)
        for v in [deniedNode, shownNode, sentinel] {
            presenter.views[v.id] = v
            v.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
            presenter.viewport.addSubview(v)
        }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 160, height: 80), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { deniedNode.raster = nil; shownNode.raster = nil; sentinel.raster = nil; window.close() }
        window.contentView = presenter.viewport

        let picture = try cgImage(width: 40, height: 30)
        var denied = true
        var asks: [String] = []
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            if source == "photos:deny-revoke", denied { return ["error": "NotAllowedError", "message": "denied"] }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            done(.success(RasterInput.picture(picture)))
        }

        // Part A: denial -> explicit revocation -> later grant must not restart the revoked assignment.
        deniedNode.applyProps(set: ["imageSource": "photos:deny-revoke"], clear: [])
        waitFor("denied error fires once") { loader.testAnnounced.contains { $0.view == 2 && $0.failure == "denied" } }
        loader.revokePicture("photos:deny-revoke")
        denied = false
        loader.readmitPictures()
        sentinel.applyProps(set: ["imageSource": "photos:after"], clear: [])
        waitFor("sentinel decodes") { sentinel.raster != nil }
        XCTAssertFalse(asks.contains("photos:deny-revoke"), "explicitly revoked denied picture must not readmit")
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 2 }.map(\.failure), ["denied"])

        // Part B: successive revocations of a displayed photo emit one `revoked` error.
        shownNode.applyProps(set: ["imageSource": "photos:twice"], clear: [])
        waitFor("shown photo draws") { shownNode.raster != nil }
        loader.revokePicture("photos:twice")
        loader.revokePicture("photos:twice")
        waitForMainQueue("revocation announcements settle")
        XCTAssertNil(shownNode.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 3 }.map(\.failure), [nil, "revoked"])
    }

    func testRevokingReadmittedUnshownAndDeferredPicturesEmitsNoSecondError() throws {
        let (root, resolver, presenter, _, _, _, window) = try fixture()
        defer { window.close(); try? FileManager.default.removeItem(at: root) }
        let session = ExactApp.shared.makeSession(label: "raster-destination-revoke-readmitted-unshown")
        defer { session.destroy() }
        presenter.session = session
        let loader = RasterLoader(budget: 32 * 1024 * 1024, sourceLimit: 1, metadataLimit: 1)
        defer { loader.shutdown() }
        let hiddenCol = NodeView(id: 10, kind: "view", presenter: presenter)
        let waitNode = NodeView(id: 11, kind: "image", presenter: presenter)
        let blocker = NodeView(id: 12, kind: "image", presenter: presenter)
        let deferredNode = NodeView(id: 13, kind: "image", presenter: presenter)
        let sentinel = NodeView(id: 14, kind: "image", presenter: presenter)
        for v in [hiddenCol, waitNode, blocker, deferredNode, sentinel] {
            presenter.views[v.id] = v
            v.frame = NSRect(x: 0, y: 0, width: 40, height: 30)
        }
        hiddenCol.applyStyle(["display": .string("none")])
        hiddenCol.addSubview(waitNode)
        for v in [hiddenCol, blocker, deferredNode, sentinel] { presenter.viewport.addSubview(v) }
        defer { waitNode.raster = nil; blocker.raster = nil; deferredNode.raster = nil; sentinel.raster = nil }

        let picture = try cgImage(width: 40, height: 30)
        var denied = true
        var asks: [String] = []
        var blockerReply: ((Result<RasterInput, Error>) -> Void)?
        loader.pictures.testAdmit = { source, _ in
            guard source.hasPrefix("photos:") else { return nil }
            if source != "photos:blocker", source != "photos:sentinel", denied {
                return ["error": "NotAllowedError", "message": "denied"]
            }
            return ["extension": "photos", "scheme": "photos", "agent": true]
        }
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            if source == "photos:blocker" { blockerReply = done; return }
            done(.success(RasterInput.picture(picture)))
        }

        // Hold the sole source slot so readmission of `deferredNode` lands in `deferred`.
        blocker.loadGeneration = 1
        loader.load(blocker, source: "photos:blocker", resolver: resolver)
        waitFor("blocker occupies the source slot") { blockerReply != nil }

        // Both hidden (`pictureWaits` target) and shown (`deferred` target) fail admission once.
        waitNode.loadGeneration = 1
        deferredNode.loadGeneration = 1
        loader.load(waitNode, source: "photos:wait-revoke", resolver: resolver)
        loader.load(deferredNode, source: "photos:deferred-revoke", resolver: resolver)
        waitFor("both initial denials announce once") {
            loader.testAnnounced.contains { $0.view == 11 && $0.failure == "denied" }
                && loader.testAnnounced.contains { $0.view == 13 && $0.failure == "denied" }
        }

        // Grant admission while `waitNode` is still hidden and `deferredNode` is blocked by sourceLimit.
        denied = false
        loader.readmitPictures()

        // Revoke both before either draws: neither emits a second `error`.
        loader.revokePicture("photos:wait-revoke")
        loader.revokePicture("photos:deferred-revoke")
        show(hiddenCol, loader)
        blockerReply?(.success(RasterInput.picture(picture)))
        waitFor("blocker finishes") { blocker.raster != nil }
        loader.cancel(blocker.id); blocker.raster = nil
        sentinel.loadGeneration = 1
        loader.load(sentinel, source: "photos:sentinel", resolver: resolver)
        waitFor("sentinel draws") { sentinel.raster != nil }
        waitForMainQueue("post-revoke announcements settle")

        XCTAssertNil(waitNode.raster)
        XCTAssertNil(deferredNode.raster)
        XCTAssertFalse(asks.contains("photos:wait-revoke"))
        XCTAssertFalse(asks.contains("photos:deferred-revoke"))
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 11 }.map(\.failure), ["denied"])
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 13 }.map(\.failure), ["denied"])

        // Inspecting variant: denied -> readmitted into `interests` (ask held) -> revoked before drawing.
        denied = true
        var heldReply: ((Result<RasterInput, Error>) -> Void)?
        loader.pictures.testAsk = { source, _, _, _, done in
            asks.append(source)
            if source == "photos:inspect-revoke" { heldReply = done; return }
            done(.success(RasterInput.picture(picture)))
        }
        loader.cancel(sentinel.id); sentinel.raster = nil
        waitNode.loadGeneration = 2
        loader.load(waitNode, source: "photos:inspect-revoke", resolver: resolver)
        waitFor("inspecting node denied once") { loader.testAnnounced.filter { $0.view == 11 }.count == 2 }
        denied = false
        loader.readmitPictures()
        waitFor("readmitted inspecting node asks implementation") { heldReply != nil }
        loader.revokePicture("photos:inspect-revoke")
        heldReply?(.success(RasterInput.picture(picture)))
        waitForMainQueue("inspecting revoke settles")
        XCTAssertNil(waitNode.raster)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 11 }.map(\.failure), ["denied", "denied"])
    }

    func testTheLayoutBoxIsWalkedOncePerChangeAndMovesWithItsAncestors() throws {
        let (root, _, presenter, column, node, loader, window) = try fixture()
        defer { loader.shutdown(); window.close(); try? FileManager.default.removeItem(at: root) }
        XCTAssertTrue(node.hasLayoutBox)
        let walks = NodeView.scrollLayoutWalksForTests
        XCTAssertTrue(node.hasLayoutBox)
        XCTAssertEqual(NodeView.scrollLayoutWalksForTests, walks, "kept until something changes")
        hide(column, loader)
        XCTAssertFalse(node.hasLayoutBox)
        // Moved out from under the hidden column: it has a box again.
        presenter.viewport.addSubview(node)
        XCTAssertTrue(node.hasLayoutBox)
    }

    private func dataURL(width: Int, height: Int) throws -> String {
        let directory = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("exact-data-url-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        try png(directory, "p.png", width: width, height: height)
        return "data:image/png;base64," + (try Data(contentsOf: directory.appendingPathComponent("p.png"))).base64EncodedString()
    }
    private func hide(_ column: NodeView, _ loader: RasterLoader) {
        column.applyStyle(["display": .string("none")]); loader.destinationsChanged()
    }
    private func show(_ column: NodeView, _ loader: RasterLoader) {
        column.applyStyle(["display": .string("block")]); loader.destinationsChanged()
    }
    private func cgImage(width: Int, height: Int) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
            bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(red: 0.2, green: 0.4, blue: 0.6, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return try XCTUnwrap(context.makeImage())
    }
    private func png(_ root: URL, _ name: String, width: Int, height: Int) throws {
        let image = try cgImage(width: width, height: height)
        let destination = try XCTUnwrap(CGImageDestinationCreateWithURL(root.appendingPathComponent(name) as CFURL, "public.png" as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
    }
    /// An image in a column, as a search's results sit in theirs.
    private func fixture() throws -> (URL, AssetResolver, Presenter, NodeView, NodeView, RasterLoader, NSWindow) {
        _ = NSApplication.shared
        let root = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("exact-destination-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        let presenter = Presenter()
        let column = NodeView(id: 1, kind: "view", presenter: presenter)
        let node = NodeView(id: 2, kind: "image", presenter: presenter)
        presenter.views[1] = column; presenter.views[2] = node
        column.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        node.frame = NSRect(x: 0, y: 0, width: 100, height: 50)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = presenter.viewport; presenter.viewport.addSubview(column); column.addSubview(node)
        return (root, AssetResolver(root: root), presenter, column, node, RasterLoader(budget: 32 * 1024 * 1024), window)
    }
}
#endif
