#if os(iOS)
import ImageIO
import UIKit
import XCTest
@testable import ExactImages
@testable import ExactKit

/// Pictures in an iOS arranged pane UIKit hides, or under `display: none`, are
/// not decoded until shown (LLP 1145 D5).
final class RasterDestinationTests: XCTestCase {
    @available(iOS 27.1, *)
    private func arrangementFixture(label: String, imageSize: CGSize?) throws -> (ExactSession, RasterLoader, UIWindow, UIArrangementViewController, ArrangementPaneController) {
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: label)
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let p = session.presenter, host = UIViewController()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 600, height: 800))
        window.rootViewController = host
        window.makeKeyAndVisible()
        p.viewport.frame = host.view.bounds
        host.view.addSubview(p.viewport)
        var ops: [[String: Any]] = [
            ["op": "create", "id": 1, "kind": "view", "props": ["hatch": "arrangement"]],
            ["op": "create", "id": 2, "kind": "view"],
            ["op": "create", "id": 3, "kind": "view"],
            ["op": "children", "id": 1, "ids": [2, 3]],
            ["op": "roots", "ids": [1]],
            ["op": "frame", "id": 1, "x": 0.0, "y": 0.0, "w": 600.0, "h": 800.0],
            ["op": "frame", "id": 2, "x": 0.0, "y": 0.0, "w": 600.0, "h": 400.0],
            ["op": "frame", "id": 3, "x": 0.0, "y": 400.0, "w": 600.0, "h": 400.0],
        ]
        if let size = imageSize {
            ops += [
                ["op": "create", "id": 4, "kind": "image"],
                ["op": "children", "id": 3, "ids": [4]],
                ["op": "frame", "id": 4, "x": 0.0, "y": 0.0, "w": Double(size.width), "h": Double(size.height)],
            ]
        }
        p.apply(wireBatch(ops))
        let controller = UIArrangementViewController()
        XCTAssertTrue(p.arrangements.set(1, controller: controller))
        let holder = try XCTUnwrap(controller.viewController(for: .secondary) as? ArrangementPaneController)
        waitForMainQueue("the arrangement's setup pass")
        return (session, loader, window, controller, holder)
    }

    func testAPictureInAHiddenArrangedPaneIsNotDecodedUntilShown() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, holder) = try arrangementFixture(label: "raster-destination-arrangement", imageSize: CGSize(width: 100, height: 50))
        defer { window.isHidden = true; session.destroy() }
        let p = session.presenter, image = try XCTUnwrap(p.views[4])

        controller.setViewController(nil, for: .secondary)
        waitFor("the secondary pane is hidden") { p.arrangements.hidden.contains(3) }
        XCTAssertFalse(image.hasLayoutBox)

        var reported: [CGSize?] = []
        p.onIntrinsic = { sizes in reported += sizes.filter { $0.0 == 4 }.map(\.1) }
        image.applyProps(set: ["imageSource": try dataURL(width: 120, height: 60)], clear: [])
        waitFor("header load while pane is hidden") {
            loader.testAnnounced.contains { $0.view == 4 } && reported.contains(.some(CGSize(width: 120, height: 60)))
        }
        XCTAssertNil(image.raster)
        XCTAssertEqual(loader.testWorkerRequests, 0, "worker handoff starts no decode in a hidden arranged pane")
        XCTAssertFalse(loader.testHasRequest(image.id), "hidden pane interest holds no decode request")
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0, "no decode in a hidden arranged pane")

        controller.setViewController(holder, for: .secondary)
        controller.view.layoutIfNeeded()
        waitFor("the pane's picture decodes once shown") { image.raster != nil }
        XCTAssertTrue(image.hasLayoutBox)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 1)
        XCTAssertEqual(loader.testAnnounced.filter { $0.view == 4 }.count, 1, "one event per source")
    }

    func testHidingAnArrangedPaneSynchronouslyCancelsInFlightWorkerHandoff() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, _) = try arrangementFixture(label: "raster-destination-arrangement-sync-hide", imageSize: CGSize(width: 100, height: 50))
        defer { loader.backend.testBeforeInspect = nil; loader.backend.testAfterInspect = nil; window.isHidden = true; session.destroy() }
        let p = session.presenter, image = try XCTUnwrap(p.views[4])
        XCTAssertTrue(image.hasLayoutBox)

        let entered = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0), finished = DispatchSemaphore(value: 0)
        loader.backend.testBeforeInspect = { _ in entered.signal(); _ = release.wait(timeout: .now() + 5) }
        loader.backend.testAfterInspect = { _ in finished.signal() }
        image.applyProps(set: ["imageSource": try dataURL(width: 120, height: 60)], clear: [])
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success, "worker reached header inspection while pane was shown")

        // Hide the pane synchronously and let the worker complete BEFORE the deferred arrangement pass runs.
        controller.setViewController(nil, for: .secondary)
        controller.view.layoutIfNeeded()
        XCTAssertFalse(p.arrangements.hidden.contains(3), "deferred arrangement pass has not run yet")
        XCTAssertFalse(image.hasLayoutBox, "pane is already hidden live")
        release.signal()
        XCTAssertEqual(finished.wait(timeout: .now() + 5), .success, "worker finished inspection before deferred pass")
        XCTAssertEqual(loader.testWorkerRequests, 0, "synchronous pane hide invalidated the worker handoff")

        waitFor("deferred pass settles header load with no decode") {
            p.arrangements.hidden.contains(3) && loader.testAnnounced.contains { $0.view == 4 }
        }
        XCTAssertNil(image.raster)
        XCTAssertEqual(loader.testWorkerRequests, 0)
        XCTAssertFalse(loader.testHasRequest(image.id))
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)
    }

    func testSecondArrangedPaneHideInSameTurnCancelsInFlightWorkerHandoff() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, holder) = try arrangementFixture(label: "raster-destination-arrangement-second-hide", imageSize: CGSize(width: 100, height: 50))
        defer { loader.backend.testBeforeInspect = nil; loader.backend.testAfterInspect = nil; window.isHidden = true; session.destroy() }
        let p = session.presenter, image = try XCTUnwrap(p.views[4])

        // Publish an initial hide first so `p.arrangements.hidden` already contains pane 3.
        controller.setViewController(nil, for: .secondary)
        waitFor("initial hide published") { p.arrangements.hidden.contains(3) }

        // In one main turn (before main drains): reattach pane, hold header, then detach pane again.
        controller.setViewController(holder, for: .secondary)
        controller.view.layoutIfNeeded()
        XCTAssertTrue(image.hasLayoutBox)
        XCTAssertTrue(p.arrangements.hidden.contains(3), "published hidden set still holds the initial hide")

        let entered = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0), finished = DispatchSemaphore(value: 0)
        loader.backend.testBeforeInspect = { _ in entered.signal(); _ = release.wait(timeout: .now() + 5) }
        loader.backend.testAfterInspect = { _ in finished.signal() }
        image.applyProps(set: ["imageSource": try dataURL(width: 120, height: 60)], clear: [])
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)

        controller.setViewController(nil, for: .secondary)
        controller.view.layoutIfNeeded()
        XCTAssertFalse(image.hasLayoutBox)
        release.signal()
        XCTAssertEqual(finished.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(loader.testWorkerRequests, 0)
        XCTAssertEqual(loader.diagnostics["cancelled"] as? UInt64, 0)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)

        waitFor("header load settles with no decode") { loader.testAnnounced.contains { $0.view == 4 } }
        XCTAssertNil(image.raster)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)
    }

    func testDeferredShowFollowedBySynchronousHideCancelsInFlightWorkerHandoff() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, holder) = try arrangementFixture(label: "raster-destination-arrangement-deferred-show-hide", imageSize: CGSize(width: 100, height: 50))
        defer { loader.backend.testBeforeInspect = nil; loader.backend.testAfterInspect = nil; window.isHidden = true; session.destroy() }
        let p = session.presenter, image = try XCTUnwrap(p.views[4])

        // Begin hidden and published.
        controller.setViewController(nil, for: .secondary)
        waitFor("initial hide published") { p.arrangements.hidden.contains(3) }

        // Reattach while `holder.view.isHidden` is true so the synchronous layout callback still sees it hidden,
        // then flip `holder.view.isHidden = false` silently so only the deferred pass observes the show.
        holder.view.isHidden = true
        controller.setViewController(holder, for: .secondary)
        controller.view.layoutIfNeeded()
        holder.view.isHidden = false
        waitFor("deferred pass reconciles show into hidden and liveHidden") { !p.arrangements.hidden.contains(3) }
        XCTAssertTrue(image.hasLayoutBox)

        // Hold header while shown, then hide synchronously and release BEFORE the next deferred pass runs.
        let entered = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0), finished = DispatchSemaphore(value: 0)
        loader.backend.testBeforeInspect = { _ in entered.signal(); _ = release.wait(timeout: .now() + 5) }
        loader.backend.testAfterInspect = { _ in finished.signal() }
        image.applyProps(set: ["imageSource": try dataURL(width: 120, height: 60)], clear: [])
        XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)

        controller.setViewController(nil, for: .secondary)
        controller.view.layoutIfNeeded()
        XCTAssertFalse(p.arrangements.hidden.contains(3), "next deferred pass has not run yet")
        XCTAssertFalse(image.hasLayoutBox)
        release.signal()
        XCTAssertEqual(finished.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(loader.testWorkerRequests, 0)
        XCTAssertEqual(loader.diagnostics["cancelled"] as? UInt64, 0)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)

        waitFor("header load settles with no decode") { p.arrangements.hidden.contains(3) && loader.testAnnounced.contains { $0.view == 4 } }
        XCTAssertNil(image.raster)
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)
    }

    func testAnEmptyPackagePictureReShownThroughAnArrangementWithNoNewFrameAsksAndDraws() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, holder) = try arrangementFixture(label: "raster-destination-arrangement-empty-package", imageSize: .zero)
        defer { window.isHidden = true; session.destroy() }
        let p = session.presenter, image = try XCTUnwrap(p.views[4])
        XCTAssertTrue(image.hasPresenterFrame, "initial presenter frame recorded empty layout")

        let picture = try cgImage(width: 40, height: 30)
        var asks: [(source: String, w: Int, h: Int)] = []
        loader.pictures.testAdmit = { source, _ in source.hasPrefix("photos:") ? ["extension": "photos", "scheme": "photos", "agent": true] : nil }
        loader.pictures.testAsk = { source, w, h, _, done in asks.append((source, w, h)); done(.success(RasterInput.picture(picture))) }

        controller.setViewController(nil, for: .secondary)
        waitFor("secondary pane hidden") { p.arrangements.hidden.contains(3) }
        image.applyProps(set: ["imageSource": "photos:arranged-empty"], clear: [])
        waitForMainQueue("hidden package stays waiting")
        XCTAssertTrue(asks.isEmpty)
        XCTAssertEqual(loader.testPictureWaits, 1)

        controller.setViewController(holder, for: .secondary)
        controller.view.layoutIfNeeded()
        waitFor("re-shown empty package draws without a new frame") {
            image.raster != nil && loader.testAnnounced.contains { $0.view == 4 && $0.failure == nil }
        }
        let thumb = max(1, Int((512 * max(1, image.traitCollection.displayScale)).rounded(.up)))
        let ask = try XCTUnwrap(asks.first { $0.source == "photos:arranged-empty" })
        XCTAssertEqual(ask.w, thumb); XCTAssertEqual(ask.h, thumb)
    }

    func testAnEmptyPackagePictureFirstFramedWhileHiddenInAnArrangementAsksWhenShown() throws {
        guard #available(iOS 27.1, *) else { throw XCTSkip("arrangements require iOS 27.1") }
        let (session, loader, window, controller, holder) = try arrangementFixture(label: "raster-destination-arrangement-hidden-first-empty", imageSize: nil)
        defer { window.isHidden = true; session.destroy() }
        let p = session.presenter

        let picture = try cgImage(width: 40, height: 30)
        var asks: [(source: String, w: Int, h: Int)] = []
        loader.pictures.testAdmit = { source, _ in source.hasPrefix("photos:") ? ["extension": "photos", "scheme": "photos", "agent": true] : nil }
        loader.pictures.testAsk = { source, w, h, _, done in asks.append((source, w, h)); done(.success(RasterInput.picture(picture))) }

        controller.setViewController(nil, for: .secondary)
        waitFor("secondary pane hidden") { p.arrangements.hidden.contains(3) }
        p.apply(wireBatch([
            ["op": "create", "id": 4, "kind": "image", "props": ["imageSource": "photos:hidden-first-empty"]],
            ["op": "children", "id": 3, "ids": [4]],
            ["op": "frame", "id": 4, "x": 0.0, "y": 0.0, "w": 0.0, "h": 0.0],
        ]))
        let image = try XCTUnwrap(p.views[4])
        waitForMainQueue("hidden first empty frame stays waiting")
        XCTAssertTrue(image.hasPresenterFrame, "first empty frame while hidden is recorded")
        XCTAssertTrue(asks.isEmpty)
        XCTAssertEqual(loader.testPictureWaits, 1)

        controller.setViewController(holder, for: .secondary)
        controller.view.layoutIfNeeded()
        waitFor("shown empty package draws without a new presenter batch") {
            image.raster != nil && loader.testAnnounced.contains { $0.view == 4 && $0.failure == nil }
        }
        let thumb = max(1, Int((512 * max(1, image.traitCollection.displayScale)).rounded(.up)))
        let ask = try XCTUnwrap(asks.first { $0.source == "photos:hidden-first-empty" })
        XCTAssertEqual(ask.w, thumb); XCTAssertEqual(ask.h, thumb)
    }

    private func cgImage(width: Int, height: Int) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
            bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(red: 0.2, green: 0.4, blue: 0.6, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return try XCTUnwrap(context.makeImage())
    }

    func testDisplayNoneAndSyncRefusalRecoveryOnIOS() throws {
        ExactImages.install()
        let session = ExactApp.shared.makeSession(label: "raster-destination-ios")
        defer { session.destroy() }
        let loader = try XCTUnwrap(session.rasters as? RasterLoader)
        let p = session.presenter, host = UIViewController()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 320, height: 200))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        p.viewport.frame = host.view.bounds
        host.view.addSubview(p.viewport)
        let column = NodeView(id: 1, kind: "view", presenter: p)
        let node = NodeView(id: 2, kind: "image", presenter: p)
        p.views[1] = column; p.views[2] = node
        column.frame = CGRect(x: 0, y: 0, width: 200, height: 100)
        node.frame = CGRect(x: 0, y: 0, width: 100, height: 50)
        p.viewport.addSubview(column); column.addSubview(node)

        var reported: [CGSize?] = []
        p.onIntrinsic = { sizes in reported += sizes.filter { $0.0 == 2 }.map(\.1) }
        let first = try dataURL(width: 48, height: 24)
        column.applyStyle(["display": .string("none")])
        node.applyProps(set: ["imageSource": first], clear: [])
        waitFor("header load under display: none") {
            loader.testAnnounced.contains { $0.view == 2 } && reported.contains(.some(CGSize(width: 48, height: 24)))
        }
        XCTAssertNil(node.raster)
        XCTAssertEqual(loader.testWorkerRequests, 0)
        XCTAssertFalse(loader.testHasRequest(node.id))
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 0)

        column.applyStyle(["display": .string("block")])
        waitFor("decodes once shown") { node.raster != nil }
        XCTAssertEqual(loader.diagnostics["decoded"] as? Int, 1)

        // Synchronous refusal withdraws pixels and natural size, and setting
        // the previous source again loads it rather than matching stale state.
        node.applyProps(set: ["imageSource": "data:image/png;base64," + String(repeating: "A", count: RasterInput.dataLimit)], clear: [])
        XCTAssertNil(node.raster)
        waitFor("refused source clears natural size") { reported.last == .some(nil) }
        node.applyProps(set: ["imageSource": first], clear: [])
        waitFor("previous source reloads") { node.raster != nil }
    }

    private func dataURL(width: Int, height: Int) throws -> String {
        let data = NSMutableData()
        let destination = try XCTUnwrap(CGImageDestinationCreateWithData(data as CFMutableData, "public.png" as CFString, 1, nil))
        CGImageDestinationAddImage(destination, try cgImage(width: width, height: height), nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
        return "data:image/png;base64," + (data as Data).base64EncodedString()
    }
}
#endif
