import CoreLocation
import Photos
import UIKit
import XCTest

/// The library edits `photokit-changes.mjs` makes between the fixture's launches (LLP 1133.019.000 piece 4), through
/// PhotoKit in the test runner, which `simctl privacy` grants. `$REACH_OUT/edits.json` lists them, each
/// `{"edit": "favorite" | "unfavorite" | "hide" | "delete" | "location" | "edit" | "revert", "ids": [localIdentifier]}`
/// or `{"edit": "import", "files": [path]}`; the ids each edit reached or made are written to
/// `$REACH_OUT/edited.json`. Where the system asks the person first, the test answers its alert.
final class PhotoChangesUITests: XCTestCase {
    private func requestInput(for asset: PHAsset) -> PHContentEditingInput? {
        var got: PHContentEditingInput?
        let ready = XCTestExpectation(description: "contentEditingInput for \(asset.localIdentifier)")
        let opts = PHContentEditingInputRequestOptions()
        opts.canHandleAdjustmentData = { _ in true }
        asset.requestContentEditingInput(with: opts) { input, _ in
            DispatchQueue.main.async {
                got = input
                ready.fulfill()
            }
        }
        _ = XCTWaiter.wait(for: [ready], timeout: 15)
        return got
    }

    private func makeEditOutput(for asset: PHAsset, tag: String) throws -> PHContentEditingOutput {
        let input = try XCTUnwrap(requestInput(for: asset), "edit: no PHContentEditingInput for \(asset.localIdentifier)")
        let url = try XCTUnwrap(input.fullSizeImageURL, "edit: no fullSizeImageURL")
        let img = try XCTUnwrap(UIImage(contentsOfFile: url.path), "edit: unreadable image")
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let rendered = UIGraphicsImageRenderer(size: img.size, format: format).image { ctx in
            img.draw(at: .zero)
            (tag == "edit-2" ? UIColor.systemBlue : UIColor.systemRed).setFill()
            ctx.fill(CGRect(x: 4, y: 4, width: 20, height: 20))
        }
        let output = PHContentEditingOutput(contentEditingInput: input)
        try XCTUnwrap(rendered.jpegData(compressionQuality: 0.9)).write(to: output.renderedContentURL)
        output.adjustmentData = PHAdjustmentData(formatIdentifier: "com.exact.photos.test", formatVersion: "1.0", data: Data(tag.utf8))
        return output
    }

    func testEdit() throws {
        let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["REACH_OUT"]!)
        let edits = try JSONSerialization.jsonObject(with: Data(contentsOf: out.appendingPathComponent("edits.json"))) as! [[String: Any]]
        XCTAssertEqual(PHPhotoLibrary.authorizationStatus(for: .readWrite), .authorized, "grant the runner photos with simctl privacy")
        let alerts = ["com.apple.springboard", Bundle.main.bundleIdentifier!].map(XCUIApplication.init(bundleIdentifier:))
        var reached: [[String]] = []
        for edit in edits {
            let word = edit["edit"] as! String, ids = edit["ids"] as? [String] ?? []
            if word == "import" {
                var made: [String] = []
                try PHPhotoLibrary.shared().performChangesAndWait {
                    for file in edit["files"] as! [String] {
                        made += [PHAssetChangeRequest.creationRequestForAssetFromImage(atFileURL: URL(fileURLWithPath: file))?.placeholderForCreatedAsset?.localIdentifier].compactMap { $0 }
                    }
                }
                reached.append(made)
                continue
            }
            let found = PHAsset.fetchAssets(withLocalIdentifiers: ids, options: nil)
            let assets = found.objects(at: IndexSet(integersIn: 0..<found.count))
            XCTAssertEqual(assets.count, ids.count, "\(word): photos not found")
            reached.append(assets.map(\.localIdentifier))
            let outputs: [String: PHContentEditingOutput]
            if word == "edit" {
                let tag = edit["tag"] as? String ?? "edit"
                outputs = Dictionary(uniqueKeysWithValues: try assets.map { ($0.localIdentifier, try makeEditOutput(for: $0, tag: tag)) })
            } else {
                outputs = [:]
            }
            var finished = false
            PHPhotoLibrary.shared().performChanges({
                if word == "delete" { return PHAssetChangeRequest.deleteAssets(assets as NSArray) }
                for asset in assets {
                    let request = PHAssetChangeRequest(for: asset)
                    switch word {
                    case "favorite", "unfavorite": request.isFavorite = word == "favorite"
                    case "location":
                        request.location = CLLocation(latitude: edit["lat"] as? Double ?? 37.7749, longitude: edit["lon"] as? Double ?? -122.4194)
                    case "edit": request.contentEditingOutput = outputs[asset.localIdentifier]
                    case "revert": request.revertAssetContentToOriginal()
                    default: request.isHidden = true
                    }
                }
            }) { ok, error in
                DispatchQueue.main.async {
                    XCTAssertTrue(ok, "\(word): \(String(describing: error))")
                    finished = true
                }
            }
            // The system's confirmation, where it asks one: its affirmative button, whichever process shows it.
            let end = Date().addingTimeInterval(30)
            while !finished, Date() < end {
                for app in alerts where app.alerts.firstMatch.exists {
                    let yes = app.alerts.firstMatch.buttons.matching(NSPredicate(format: "NOT (label IN %@)", ["Cancel", "Don’t Allow", "Don't Allow"])).firstMatch
                    if yes.exists { yes.tap() }
                }
                RunLoop.current.run(until: Date().addingTimeInterval(0.25))
            }
            XCTAssertTrue(finished, "\(word): unfinished\n\(alerts.map(\.debugDescription).joined(separator: "\n"))")
        }
        try JSONSerialization.data(withJSONObject: reached).write(to: out.appendingPathComponent("edited.json"))
    }
}
