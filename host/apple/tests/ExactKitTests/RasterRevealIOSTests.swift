#if os(iOS)
import ImageIO
import UIKit
import XCTest
import CExact
@testable import ExactKit
@testable import ExactImages

/// LLP 1145 D6 on iOS: ready pixels on affected/laid-out views, bounded 4 ms
/// reveal waits for `decoding="sync"` pictures on discrete inputs, the
/// allowance its turn's reveals share, scroll cancellation, and ineligible
/// picture miss journaling.
final class RasterRevealIOSTests: XCTestCase {
    private func makeAppPNG(in dir: URL, name: String, width: Int, height: Int, padBytes: Int = 0) throws -> String {
        let url = dir.appendingPathComponent(name)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let data = UIGraphicsImageRenderer(size: CGSize(width: width, height: height), format: format).pngData { ctx in
            UIColor.systemTeal.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        }
        var bytes = data
        if padBytes > 0 {
            bytes.append(Data(repeating: 0, count: padBytes))
        }
        try bytes.write(to: url)
        AppFiles.learn(["roots": ["tmp": dir.path]])
        return "app:/tmp/\(name)"
    }

    private func show(_ presenter: Presenter, in scene: UIWindowScene) -> UIWindow {
        let window = UIWindow(windowScene: scene)
        let controller = UIViewController()
        window.rootViewController = controller
        window.makeKeyAndVisible()
        presenter.viewport.frame = window.bounds
        controller.view.addSubview(presenter.viewport)
        return window
    }

    /// The reveal journal's misses, which say why a wait was cut or skipped
    private func journal(_ loader: RasterLoader) -> String {
        let misses = (loader.diagnostics["reveal"] as? [String: Any])?["misses"] as? [[String: Any]] ?? []
        return "misses: \(misses.map { "\($0["view"] ?? "?") \($0["reason"] ?? "?")" })"
    }

    private func mountBatch(id: UInt32, source: String, decoding: String?, size: Int = 48, hidden: Bool = false) -> Batch {
        var props: [String: Any] = ["imageSource": source]
        if let decoding { props["decoding"] = decoding }
        var style: [String: Any] = ["width": "\(size)px", "height": "\(size)px"]
        if hidden { style["display"] = "none" }
        return wireBatch([
            ["op": "create", "id": id, "kind": "image", "props": props, "style": style],
            ["op": "roots", "ids": [id]],
            ["op": "frame", "id": id, "x": 8.0, "y": 8.0, "w": Double(size), "h": Double(size)],
        ])
    }

    func testDiscreteInputRevealWaitsAndPutsSyncPixelsInSameFrame() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-sync")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        // Warm ImageIO dylibs in a fresh simulator test process without touching
        // the loader or our cold test image.
        let warmData = UIGraphicsImageRenderer(size: CGSize(width: 2, height: 2)).pngData { _ in }
        if let src = CGImageSourceCreateWithData(warmData as CFData, nil) {
            _ = CGImageSourceCreateImageAtIndex(src, 0, nil)
        }

        // Small cold PNG under app:/tmp/ so encoded size <= 512 KiB and <= 1 MP.
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-reveal-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let appPath = try makeAppPNG(in: dir, name: "thumb-\(UUID().uuidString).png", width: 64, height: 64)

        // Discrete input (key) revealing a `decoding="sync"` image waits up to 4 ms and lands pixels in the same frame.
        session.withRevealSource(.key) {
            session.applyNow(mountBatch(id: 10, source: appPath, decoding: "sync", size: 48))
        }
        let view = try XCTUnwrap(presenter.views[10])
        XCTAssertNotNil(view.raster, "discrete-input reveal should wait for small sync thumbnail in the same frame; \(journal(loader))")
        XCTAssertNotNil(view.imageContentLayer?.contents, "pixels should be placed on layer before frame commit")
        let revealDiag = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        if let waits = revealDiag["waits"] as? Int, waits > 0 {
            XCTAssertGreaterThanOrEqual(revealDiag["lastLanded"] as? Int ?? 0, 1)
        }
    }

    func testNonDiscreteBatchDoesNotWaitForSyncImage() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-non-discrete")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-nondisc-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let appPath = try makeAppPNG(in: dir, name: "nondisc-\(UUID().uuidString).png", width: 64, height: 64)

        // Timer / reply / boot batch has no discrete RevealSource -> must never arm a wait.
        session.applyNow(mountBatch(id: 11, source: appPath, decoding: "sync", size: 48))
        let revealDiag = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(revealDiag["waits"] as? Int, 0, "non-discrete batch must not run a reveal wait")
        waitFor("ordinary async decode completes") { presenter.views[11]?.raster != nil }
    }

    /// Reveals in one main-queue turn share one allowance, spent or not. The next turn ends it and its counts, and a
    /// reveal after that arms its own.
    func testRevealsInATurnShareOneAllowanceAndTheNextTurnEndsIt() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-allowance")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-allow-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let p1 = try makeAppPNG(in: dir, name: "a-\(UUID().uuidString).png", width: 64, height: 64)
        let p2 = try makeAppPNG(in: dir, name: "b-\(UUID().uuidString).png", width: 64, height: 64)

        // An earlier reveal in this turn spent the allowance, and waited for three pictures
        let spent = loader.reveal.armAllowance(now: CACurrentMediaTime() - 0.010)
        loader.reveal.frameWaitedPictures = 3
        XCTAssertEqual(loader.reveal.armAllowance(now: CACurrentMediaTime()), spent, "a later reveal in the turn shares it")
        session.withRevealSource(.press) {
            session.applyNow(mountBatch(id: 20, source: p1, decoding: "sync", size: 48))
        }
        let diag1 = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag1["waits"] as? Int, 0, "a spent allowance skips the wait")
        let misses = (diag1["misses"] as? [[String: Any]]) ?? []
        XCTAssertTrue(misses.contains { ($0["reason"] as? String) == "allowance spent" }, "should journal spent allowance: \(misses)")

        waitForMainQueue("the main queue's next turn ends the allowance")
        XCTAssertEqual(loader.reveal.frameWaitedPictures, 0, "and its counts")
        loader.reveal.beginOrTakeOverReveal(.key)
        session.applyNow(mountBatch(id: 21, source: p2, decoding: "sync", size: 48))
        XCTAssertNotNil(presenter.views[21]?.raster, "a reveal in a later turn arms its own allowance and lands sync pixels; \(journal(loader))")
    }

    func testScrollCancelsUnpresentedRevealAndCapRejectsSeventeenthPicture() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-scroll-cap")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        // Starting a scroll clears any carried unpresented reveal.
        loader.reveal.beginOrTakeOverReveal(.key)
        XCTAssertNotEqual(loader.reveal.carriedRevealID, 0)
        session.noteScrollForReveal(active: true)
        XCTAssertEqual(loader.reveal.carriedRevealID, 0)
        session.noteScrollForReveal(active: false)

        // 17 distinct small sync images in one reveal: at most 16 waited for, 17th records miss.
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-cap17-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var ops: [[String: Any]] = []
        var ids: [UInt32] = []
        let tag = UUID().uuidString
        for i in 1...17 {
            let ap = try makeAppPNG(in: dir, name: "cap-\(tag)-\(i).png", width: 16, height: 16)
            let id = UInt32(100 + i)
            ids.append(id)
            ops.append(["op": "create", "id": id, "kind": "image",
                        "props": ["imageSource": ap, "decoding": "sync"],
                        "style": ["width": "16px", "height": "16px"]])
        }
        ops.append(["op": "roots", "ids": ids])
        for (idx, id) in ids.enumerated() {
            ops.append(["op": "frame", "id": id, "x": Double((idx % 5) * 20), "y": Double((idx / 5) * 20), "w": 16.0, "h": 16.0])
        }
        // Hold worker inspection until after the reveal pass so all 17 sync images
        // enter the barrier cold and deterministically exercise the 16-picture cap
        // and the 4 ms deadline bound.
        let gate = DispatchSemaphore(value: 0)
        var waiters = 0
        let lock = NSLock()
        loader.backend.testBeforeInspect = { _ in
            lock.lock(); waiters += 1; lock.unlock()
            _ = gate.wait(timeout: .now() + 2)
        }
        defer {
            loader.backend.testBeforeInspect = nil
            lock.lock(); let n = waiters; lock.unlock()
            for _ in 0..<max(n, 32) { gate.signal() }
        }
        session.withRevealSource(.press) {
            session.applyNow(wireBatch(ops))
        }
        let diag = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag["waits"] as? Int, 1, "bounded reveal wait should run once; \(journal(loader))")
        let misses = (diag["misses"] as? [[String: Any]]) ?? []
        XCTAssertTrue(misses.contains { ($0["reason"] as? String) == "over 16 pictures" }, "17th sync image should journal cap miss: \(misses)")
    }

    func testTakeReadyPixelsReturnsImmediatelyWhenNoDeliveryWaits() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-ready-pixels-noop")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-noop-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let appPath = try makeAppPNG(in: dir, name: "settled-\(UUID().uuidString).png", width: 32, height: 32)

        session.applyNow(mountBatch(id: 30, source: appPath, decoding: "sync", size: 32))
        waitFor("settled image delivered") { presenter.views[30]?.raster != nil }
        let root = try XCTUnwrap(presenter.views[30])

        let before = loader.reveal.testReadyPixelScans
        for _ in 0..<10 {
            loader.takeReadyPixels(under: root)
        }
        XCTAssertEqual(loader.reveal.testReadyPixelScans, before,
                       "takeReadyPixels(under:) must return immediately without scanning interests when no delivery waits")
    }

    func testNaturalSizeSyncPictureDoesNotStealRevealHeaderSlotAndReadSourceLandsPixels() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-natural-slot")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-nat-slot-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let tag = UUID().uuidString

        // Warm one source ("shared.png") on view 2 so its header and pixels are already ready.
        let sharedPath = try makeAppPNG(in: dir, name: "shared-\(tag).png", width: 16, height: 16)
        session.applyNow(mountBatch(id: 2, source: sharedPath, decoding: nil, size: 16))
        waitFor("shared source warmed") { presenter.views[2]?.raster != nil }

        // Hold worker inspection so ordinary metadata admission (64 slots) fills completely,
        // forcing the next reveal's sync pictures into `deferred`.
        let gate = DispatchSemaphore(value: 0)
        var waiters = 0
        let lock = NSLock()
        loader.backend.testBeforeInspect = { _ in
            lock.lock(); waiters += 1; lock.unlock()
            _ = gate.wait(timeout: .now() + 2)
        }
        defer {
            loader.backend.testBeforeInspect = nil
            lock.lock(); let n = waiters; lock.unlock()
            for _ in 0..<max(n, 96) { gate.signal() }
        }

        var ordinaryOps: [[String: Any]] = []
        var rootIDs: [UInt32] = [2]
        for i in 1...64 {
            let ap = try makeAppPNG(in: dir, name: "ord-\(tag)-\(i).png", width: 16, height: 16)
            let id = UInt32(200 + i)
            rootIDs.append(id)
            ordinaryOps.append(["op": "create", "id": id, "kind": "image",
                                "props": ["imageSource": ap],
                                "style": ["width": "16px", "height": "16px"]])
        }
        ordinaryOps.append(["op": "roots", "ids": rootIDs])
        for i in 1...64 {
            ordinaryOps.append(["op": "frame", "id": UInt32(200 + i), "x": 0.0, "y": 0.0, "w": 16.0, "h": 16.0])
        }
        session.applyNow(wireBatch(ordinaryOps))

        // Reveal: view 300 is a NEW natural-size view of already-read `sharedPath`,
        // view 301 is a natural-size unread picture (must NOT take a reveal header slot),
        // followed by 16 fixed-size unread pictures (302..317) that need all 16 reveal slots.
        let unreadNat = try makeAppPNG(in: dir, name: "nat-\(tag).png", width: 16, height: 16)
        var revealOps: [[String: Any]] = [
            ["op": "create", "id": 300, "kind": "image",
             "props": ["imageSource": sharedPath, "decoding": "sync"],
             "style": [:]],
            ["op": "create", "id": 301, "kind": "image",
             "props": ["imageSource": unreadNat, "decoding": "sync"],
             "style": [:]],
        ]
        rootIDs.append(contentsOf: [300, 301])
        for i in 0..<16 {
            let ap = try makeAppPNG(in: dir, name: "fixed-\(tag)-\(i).png", width: 16, height: 16)
            let id = UInt32(302 + i)
            rootIDs.append(id)
            revealOps.append(["op": "create", "id": id, "kind": "image",
                              "props": ["imageSource": ap, "decoding": "sync"],
                              "style": ["width": "16px", "height": "16px"]])
        }
        revealOps.append(["op": "roots", "ids": rootIDs])
        revealOps.append(["op": "frame", "id": 300, "x": 0.0, "y": 20.0, "w": 16.0, "h": 16.0])
        revealOps.append(["op": "frame", "id": 301, "x": 20.0, "y": 20.0, "w": 16.0, "h": 16.0])
        for i in 0..<16 {
            revealOps.append(["op": "frame", "id": UInt32(302 + i), "x": Double((i % 5) * 20), "y": Double(40 + (i / 5) * 20), "w": 16.0, "h": 16.0])
        }

        loader.reveal.resetFrameAllowance()
        session.withRevealSource(.press) {
            session.applyNow(wireBatch(revealOps))
        }

        let sharedNew = try XCTUnwrap(presenter.views[300])
        XCTAssertNotNil(sharedNew.raster, "new natural-size view of already-read source should reuse its header and land pixels in-frame")
        let diag = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag["lastWaited"] as? Int, 16, "all 16 fixed-size sync pictures should enter the reveal barrier: \(diag)")
        let misses = (diag["misses"] as? [[String: Any]]) ?? []
        XCTAssertTrue(misses.contains { ($0["view"] as? NSNumber)?.uint32Value == 301 && ($0["reason"] as? String) == "depends on natural size" },
                      "unread natural-size picture should miss as depends on natural size: \(misses)")
        XCTAssertFalse(misses.contains { ($0["reason"] as? String) == "reveal header reserve full" },
                       "unread natural-size picture must not consume a reveal header slot from waited pictures: \(misses)")
    }

    /// LLP 1145 D6: `presentProjection(_:in:)` reaches the bounded reveal wait for a split's
    /// expanded search results when a discrete reveal is carried into the projection's turn.
    func testPresentProjectionRunsRevealWaitForHeldSyncPicture() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "hosted test app required") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-projection")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)

        let warmData = UIGraphicsImageRenderer(size: CGSize(width: 2, height: 2)).pngData { _ in }
        if let src = CGImageSourceCreateWithData(warmData as CFData, nil) {
            _ = CGImageSourceCreateImageAtIndex(src, 0, nil)
        }

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("d6-proj-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let appPath = try makeAppPNG(in: dir, name: "proj-\(UUID().uuidString).png", width: 64, height: 64)

        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        loader.backend.testBeforeInspect = { name in
            guard name == appPath else { return }
            entered.signal()
            _ = release.wait(timeout: .now() + 2)
        }
        defer {
            loader.backend.testBeforeInspect = nil
            release.signal()
        }

        // Mount under a container root without a reveal source while the worker is held before inspect.
        session.applyNow(wireBatch([
            ["op": "create", "id": 40, "kind": "view", "style": ["width": "120px", "height": "120px"]],
            ["op": "create", "id": 41, "kind": "image",
             "props": ["imageSource": appPath, "decoding": "sync"],
             "style": ["width": "48px", "height": "48px"]],
            ["op": "children", "id": 40, "ids": [41]],
            ["op": "roots", "ids": [40]],
            ["op": "frame", "id": 40, "x": 0.0, "y": 0.0, "w": 120.0, "h": 120.0],
            ["op": "frame", "id": 41, "x": 8.0, "y": 8.0, "w": 48.0, "h": 48.0],
        ]))
        XCTAssertEqual(entered.wait(timeout: .now() + 2), .success, "worker entered inspect hook for projection picture")
        let root = try XCTUnwrap(presenter.views[40])
        let picture = try XCTUnwrap(presenter.views[41])
        XCTAssertNil(picture.raster, "picture stays unloaded while worker is held")
        let waitsBefore = (loader.diagnostics["reveal"] as? [String: Any])?["waits"] as? Int ?? 0

        // In one turn: arm a discrete `.key` reveal, release the worker, and present the projection.
        loader.reveal.beginOrTakeOverReveal(.key)
        loader.backend.testBeforeInspect = nil
        release.signal()
        loader.presentProjection(root, in: session)

        XCTAssertNotNil(picture.raster, "presentProjection should wait and land sync pixels; \(journal(loader))")
        XCTAssertNotNil(picture.imageContentLayer?.contents, "layer contents should be placed before commit")
        let diagAfter = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diagAfter["waits"] as? Int, waitsBefore + 1, "presentProjection should increment reveal waits by 1: \(diagAfter)")
    }
}
#endif
