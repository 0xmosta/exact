#if os(iOS)
import ImageIO
import UIKit
import XCTest
import CExact
@testable import ExactKit
@testable import ExactImages

/// LLP 1145 D6 on iOS: ready pixels on affected/laid-out views, bounded 4 ms
/// reveal waits for `decoding="sync"` pictures on discrete inputs, shared
/// per-frame allowance, expanded projection fresh allowance, scroll
/// cancellation, and ineligible picture miss journaling.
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
        XCTAssertNotNil(view.raster, "discrete-input reveal should wait for small sync thumbnail in the same frame")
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

    func testTwoEligibleChangesShareOneFrameAllowanceAndProjectionArmsFreshFrame() throws {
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

        // Exhaust the current frame's allowance before the second change in the same frame.
        _ = loader.reveal.armAllowance(now: CACurrentMediaTime() - 0.010, for: presenter.viewport)
        session.withRevealSource(.press) {
            session.applyNow(mountBatch(id: 20, source: p1, decoding: "sync", size: 48))
        }
        let diag1 = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag1["waits"] as? Int, 0, "spent frame allowance skips waiting")
        let misses = (diag1["misses"] as? [[String: Any]]) ?? []
        XCTAssertTrue(misses.contains { ($0["reason"] as? String) == "allowance spent" }, "should journal spent allowance: \(misses)")

        // Next frame submission resets allowance; a carried projection arms that frame's fresh allowance.
        loader.reveal.resetFrameAllowance()
        loader.reveal.beginOrTakeOverReveal(.key)
        session.applyNow(mountBatch(id: 21, source: p2, decoding: "sync", size: 48))
        let root = try XCTUnwrap(presenter.views[21])
        loader.presentProjection(root, in: session)
        XCTAssertNotNil(root.raster, "expanded projection on next display tick arms fresh allowance and lands sync pixels")
    }

    /// The frame an allowance belongs to is UIKit's UI update. While one is scheduled, a main-queue turn before its
    /// commit submits nothing, so the allowance stands; the commit ends it, also when the allowance was armed
    /// within the update, as a touch's handler arms it; and an allowance armed with less than 4 ms to the update's
    /// deadline stops there. Between updates, a turn that changes nothing asks UIKit for no update, and its
    /// allowance ends with it.
    func testTheAllowanceBelongsToUIKitsUpdate() throws {
        guard #available(iOS 18, *) else { throw XCTSkip("UIUpdateInfo needs iOS 18") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit runs UI updates for a scene's windows") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-update")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let reveal = try XCTUnwrap(session.rasters as? RasterLoader).reveal
        let viewport = presenter.viewport
        var commits = 0
        var stood: Bool?, fresh: Double?, stops: (deadline: Double, near: Double, far: Double)?, next: Double?
        let updates = UIUpdateLink(view: viewport)
        updates.addAction(to: .afterUpdateScheduled) { _, _ in
            guard stood == nil else { return }
            reveal.resetFrameAllowance()
            let armed = reveal.armAllowance(now: 100, for: viewport), before = commits
            DispatchQueue.main.async {
                // An update scheduled late commits before this turn: the next one decides
                guard stood == nil, commits == before else { return }
                stood = reveal.armAllowance(now: 200, for: viewport) == armed
            }
        }
        updates.addAction(to: .afterEventDispatch) { _, info in
            guard fresh != nil, stops == nil else { return }
            let deadline = info.completionDeadlineTime
            reveal.resetFrameAllowance()
            let near = reveal.armAllowance(now: deadline - 0.001, for: viewport)
            reveal.resetFrameAllowance()
            stops = (deadline, near, reveal.armAllowance(now: deadline - 0.010, for: viewport))
        }
        updates.addAction(to: .afterCATransactionCommit) { _, _ in commits += 1 }
        updates.addAction(to: .afterUpdateComplete) { _, _ in
            if stops != nil, next == nil { next = reveal.armAllowance(now: 400, for: viewport) }
            if stood != nil, fresh == nil { fresh = reveal.armAllowance(now: 300, for: viewport) }
        }
        updates.requiresContinuousUpdates = true
        updates.isEnabled = true
        defer { updates.isEnabled = false }
        waitFor("UIKit's updates") { next != nil }
        XCTAssertEqual(stood, true, "a main-queue turn before the commit ends no allowance")
        XCTAssertEqual(fresh, 300 + RevealCoordinator.allowanceSeconds, "the commit ended the allowance armed before it")
        let s = try XCTUnwrap(stops)
        XCTAssertEqual(s.near, s.deadline, "an allowance armed 1 ms before the update's deadline stops at it")
        XCTAssertEqual(s.far, s.deadline - 0.010 + RevealCoordinator.allowanceSeconds, "one armed 10 ms before it lasts its 4 ms")
        XCTAssertEqual(next, 400 + RevealCoordinator.allowanceSeconds, "the update's commit ended the allowance armed in its event phase")

        updates.requiresContinuousUpdates = false
        var ended: Bool?
        func armBetweenUpdates() {
            DispatchQueue.main.async {
                guard UIUpdateInfo.current(for: viewport) == nil else { armBetweenUpdates(); return }
                reveal.resetFrameAllowance()
                let armed = reveal.armAllowance(now: 500, for: viewport), before = commits
                DispatchQueue.main.async {
                    // An update of the scene since the arming keeps or ends the allowance itself: the next try decides
                    guard UIUpdateInfo.current(for: viewport) == nil, commits == before else { armBetweenUpdates(); return }
                    ended = reveal.armAllowance(now: 600, for: viewport) != armed
                }
            }
        }
        armBetweenUpdates()
        waitFor("a turn between UIKit's updates") { ended != nil }
        XCTAssertEqual(ended, true, "between updates, a turn that changes nothing ends its allowance")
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
        loader.reveal.resetFrameAllowance()
        session.withRevealSource(.press) {
            session.applyNow(wireBatch(ops))
        }
        let diag = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag["waits"] as? Int, 1, "bounded reveal wait should run once")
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
}
#endif
