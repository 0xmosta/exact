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

    /// Runs `body` where a press's handler runs: in the event dispatch of one of UIKit's updates of `view`, with the
    /// update's time before its deadline. Before iOS 18 the host reads no update, and `body` runs at once.
    private func inAnUpdate(of view: UIView, _ body: @escaping () -> Void) {
        guard #available(iOS 18, *) else { body(); return }
        var updates = 0, done = false
        let link = UIUpdateLink(view: view)
        link.addAction(to: .beforeEventDispatch) { link, info in
            updates += 1
            // Pass the first update the link's request brings: its model time has passed, so it can begin anywhere
            // in its refresh. Those after it begin at their model time, a refresh before their deadline.
            guard !done, updates > 1,
                  info.completionDeadlineTime - CACurrentMediaTime() > 1.5 * RevealCoordinator.allowanceSeconds else { return }
            link.isEnabled = false
            body()
            done = true
        }
        link.requiresContinuousUpdates = true
        link.isEnabled = true
        waitFor("one of UIKit's updates") { done }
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
        inAnUpdate(of: presenter.viewport) {
            session.withRevealSource(.key) {
                session.applyNow(self.mountBatch(id: 10, source: appPath, decoding: "sync", size: 48))
            }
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

    func testTwoEligibleChangesShareOneFrameAllowanceAndTheNextFrameArmsItsOwn() throws {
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
        inAnUpdate(of: presenter.viewport) {
            _ = loader.reveal.armAllowance(now: CACurrentMediaTime() - 0.010, for: presenter.viewport)
            session.withRevealSource(.press) {
                session.applyNow(self.mountBatch(id: 20, source: p1, decoding: "sync", size: 48))
            }
        }
        let diag1 = try XCTUnwrap(loader.diagnostics["reveal"] as? [String: Any])
        XCTAssertEqual(diag1["waits"] as? Int, 0, "spent frame allowance skips waiting")
        let misses = (diag1["misses"] as? [[String: Any]]) ?? []
        XCTAssertTrue(misses.contains { ($0["reason"] as? String) == "allowance spent" }, "should journal spent allowance: \(misses)")

        // The frame's submission ends its allowance; a reveal in the next frame arms that frame's own.
        loader.reveal.resetFrameAllowance()
        inAnUpdate(of: presenter.viewport) {
            loader.reveal.beginOrTakeOverReveal(.key)
            session.applyNow(self.mountBatch(id: 21, source: p2, decoding: "sync", size: 48))
        }
        XCTAssertNotNil(presenter.views[21]?.raster, "a reveal in the next frame arms its own allowance and lands sync pixels; \(journal(loader))")
    }

    /// An allowance armed while UIKit has an update scheduled or running is that update's. A main-queue turn before
    /// the update's commit and a later phase of the update share it; the commit ends it and its counts, also when it
    /// was armed within the update, as a press's handler arms it; and it stops at the update's deadline, after the
    /// commit too. One armed after the commit is that update's alone: a turn between updates arms its own.
    func testAnUpdatesRevealsShareItsAllowanceUntilItsCommit() throws {
        guard #available(iOS 18, *) else { throw XCTSkip("UIUpdateInfo needs iOS 18") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit runs UI updates for a scene's windows") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-update")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let reveal = try XCTUnwrap(session.rasters as? RasterLoader).reveal
        let viewport = presenter.viewport
        // Arming times behind every update, so that only a deadline a case aims at can stop an allowance
        let past = CACurrentMediaTime() - 10, whole = RevealCoordinator.allowanceSeconds
        var commits = 0
        var first: Double?, acrossTurn: Bool?, acrossPhases: Bool?, afterCommit: (end: Double, armed: Bool)?
        var stops: (deadline: Double, near: Double, far: Double)?, inEvents: Double?, afterItsCommit: (end: Double, armed: Bool)?
        var committed: (deadline: Double, near: Double)?, betweenUpdates: (end: Double, armed: Bool)?
        var countedAfterCommit: Int?, countedAfterItsCommit: Int?
        let updates = UIUpdateLink(view: viewport)
        updates.addAction(to: .afterUpdateScheduled) { _, _ in
            guard acrossTurn == nil else { return }
            reveal.resetFrameAllowance()
            let armed = reveal.armAllowance(now: past + 1, for: viewport).end, before = commits
            reveal.frameWaitedPictures = 3
            first = armed
            DispatchQueue.main.async {
                // An update scheduled late commits before this turn: the next one decides
                guard acrossTurn == nil, commits == before else { return }
                let later = reveal.armAllowance(now: past + 2, for: viewport)
                acrossTurn = later.end == armed && !later.armed
            }
        }
        updates.addAction(to: .afterEventDispatch) { _, info in
            guard afterCommit != nil, stops == nil else { return }
            let deadline = info.completionDeadlineTime
            reveal.resetFrameAllowance()
            let near = reveal.armAllowance(now: deadline - 0.001, for: viewport).end
            reveal.resetFrameAllowance()
            let far = reveal.armAllowance(now: deadline - 0.010, for: viewport).end
            stops = (deadline, near, far)
            reveal.resetFrameAllowance()
            inEvents = reveal.armAllowance(now: past + 5, for: viewport).end
            reveal.frameWaitedPictures = 5
        }
        updates.addAction(to: .beforeCATransactionCommit) { _, _ in
            guard acrossTurn != nil, acrossPhases == nil, let first else { return }
            let later = reveal.armAllowance(now: past + 3, for: viewport)
            acrossPhases = later.end == first && !later.armed
        }
        updates.addAction(to: .afterCATransactionCommit) { _, _ in commits += 1 }
        updates.addAction(to: .afterUpdateComplete) { _, info in
            if inEvents != nil, afterItsCommit == nil {
                countedAfterItsCommit = reveal.frameWaitedPictures
                afterItsCommit = reveal.armAllowance(now: past + 6, for: viewport)
                reveal.resetFrameAllowance()
                committed = (info.completionDeadlineTime, reveal.armAllowance(now: info.completionDeadlineTime - 0.001, for: viewport).end)
            }
            if committed != nil, betweenUpdates == nil {
                reveal.resetFrameAllowance()
                _ = reveal.armAllowance(now: past + 7, for: viewport)
                DispatchQueue.main.async {
                    // A turn that reads the next update, scheduled already, is not between updates: the next end decides
                    guard betweenUpdates == nil, UIUpdateInfo.current(for: viewport) == nil else { return }
                    betweenUpdates = reveal.armAllowance(now: past + 8, for: viewport)
                }
            }
            if acrossPhases != nil, afterCommit == nil {
                countedAfterCommit = reveal.frameWaitedPictures
                afterCommit = reveal.armAllowance(now: past + 4, for: viewport)
            }
        }
        updates.requiresContinuousUpdates = true
        updates.isEnabled = true
        defer { updates.isEnabled = false }
        waitFor("UIKit's updates") { betweenUpdates != nil }
        XCTAssertEqual(acrossTurn, true, "a main-queue turn before the scheduled update's commit shares its allowance")
        XCTAssertEqual(acrossPhases, true, "and so does a later phase of the update")
        XCTAssertEqual(countedAfterCommit, 0, "the commit ended it and its counts")
        XCTAssertEqual(afterCommit?.armed, true)
        XCTAssertEqual(afterCommit?.end, past + 4 + whole)
        let s = try XCTUnwrap(stops)
        XCTAssertEqual(s.near, s.deadline, "an allowance armed 1 ms before the update's deadline stops at it")
        XCTAssertEqual(s.far, s.deadline - 0.010 + whole, "one armed 10 ms before it lasts its 4 ms")
        XCTAssertEqual(inEvents, past + 5 + whole)
        XCTAssertEqual(countedAfterItsCommit, 0, "the update's commit ended the allowance armed in its event phase")
        XCTAssertEqual(afterItsCommit?.armed, true)
        XCTAssertEqual(committed?.near, committed?.deadline, "after its commit the update's deadline still stops an allowance")
        XCTAssertEqual(betweenUpdates?.armed, true, "a turn between updates does not share an allowance armed in an update")
        XCTAssertEqual(betweenUpdates?.end, past + 8 + whole)
    }

    /// An allowance armed between updates has no deadline and stands until UIKit commits. A later turn between
    /// updates shares it, and so does an update it runs into, whose commit ends it. An update that began after it
    /// ran out has its own, since the earlier wait took none of that update's time, but not its own counts.
    func testAnAllowanceArmedBetweenUpdatesStandsUntilUIKitCommits() throws {
        guard #available(iOS 18, *) else { throw XCTSkip("UIUpdateInfo needs iOS 18") }
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit runs UI updates for a scene's windows") }
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "d6-reveal-between")
        let presenter = session.presenter
        let window = show(presenter, in: scene)
        defer { session.destroy(); window.isHidden = true }
        let reveal = try XCTUnwrap(session.rasters as? RasterLoader).reveal
        let viewport = presenter.viewport
        let past = CACurrentMediaTime() - 10, whole = RevealCoordinator.allowanceSeconds
        var commits = 0
        /// What the next update's event dispatch and its end do, set by a turn between updates
        var inNextUpdate: (() -> Void)?, atItsEnd: (() -> Void)?
        let updates = UIUpdateLink(view: viewport)
        updates.addAction(to: .beforeEventDispatch) { _, _ in inNextUpdate?(); inNextUpdate = nil }
        updates.addAction(to: .afterCATransactionCommit) { _, _ in commits += 1 }
        updates.addAction(to: .afterUpdateComplete) { link, _ in
            guard inNextUpdate == nil, let end = atItsEnd else { return }
            atItsEnd = nil
            link.requiresContinuousUpdates = false
            end()
        }
        updates.isEnabled = true
        defer { updates.isEnabled = false }
        /// Runs `arm` in a main-queue turn between updates and `later` in a turn after it, then `inUpdate` in the event
        /// dispatch of the first update after them and `atEnd` as that update ends. It starts over when an update
        /// came in between.
        func betweenUpdates(_ arm: @escaping () -> Void, later: @escaping () -> Void = {}, inUpdate: @escaping () -> Void, atEnd: @escaping () -> Void) {
            func again() { betweenUpdates(arm, later: later, inUpdate: inUpdate, atEnd: atEnd) }
            DispatchQueue.main.async {
                guard UIUpdateInfo.current(for: viewport) == nil else { again(); return }
                reveal.resetFrameAllowance()
                arm()
                let before = commits
                DispatchQueue.main.async {
                    guard UIUpdateInfo.current(for: viewport) == nil, commits == before else { again(); return }
                    later()
                    inNextUpdate = {
                        guard commits == before else { atItsEnd = nil; updates.requiresContinuousUpdates = false; again(); return }
                        inUpdate()
                    }
                    atItsEnd = atEnd
                    updates.requiresContinuousUpdates = true
                }
            }
        }

        var ranOut: Double?, laterTurn: Bool?, itsOwn: (end: Double, armed: Bool)?, done = false
        var counted: Int?, countedAfterCommit: Int?
        betweenUpdates({
            ranOut = reveal.armAllowance(now: past + 1, for: viewport).end
            reveal.frameWaitedPictures = 3
        }, later: {
            let later = reveal.armAllowance(now: past + 2, for: viewport)
            laterTurn = later.end == ranOut && !later.armed
        }, inUpdate: {
            itsOwn = reveal.armAllowance(now: past + 3, for: viewport)
            counted = reveal.frameWaitedPictures
        }, atEnd: {
            countedAfterCommit = reveal.frameWaitedPictures
            done = true
        })
        waitFor("an update after an allowance that ran out") { done }
        XCTAssertEqual(ranOut, past + 1 + whole, "no deadline is known between updates")
        XCTAssertEqual(laterTurn, true, "a later main-queue turn between updates shares the allowance")
        XCTAssertEqual(itsOwn?.armed, true, "an update that began after the allowance ran out has its own")
        XCTAssertEqual(itsOwn?.end, past + 3 + whole)
        XCTAssertEqual(counted, 3, "the pictures waited for stay counted until the commit")
        XCTAssertEqual(countedAfterCommit, 0)

        var running: Double?, shared: (end: Double, armed: Bool)?, afterCommit: (end: Double, armed: Bool)?
        done = false
        betweenUpdates({
            running = reveal.armAllowance(now: CACurrentMediaTime() + 10, for: viewport).end
        }, inUpdate: {
            shared = reveal.armAllowance(now: past + 4, for: viewport)
        }, atEnd: {
            afterCommit = reveal.armAllowance(now: past + 5, for: viewport)
            done = true
        })
        waitFor("an update an allowance runs into") { done }
        XCTAssertEqual(shared?.armed, false, "an update the allowance runs into shares it")
        XCTAssertEqual(shared?.end, running)
        XCTAssertEqual(afterCommit?.armed, true, "and that update's commit ended it")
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
        inAnUpdate(of: presenter.viewport) {
            session.withRevealSource(.press) {
                session.applyNow(wireBatch(ops))
            }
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
        inAnUpdate(of: presenter.viewport) {
            session.withRevealSource(.press) {
                session.applyNow(wireBatch(revealOps))
            }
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
