#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// What `sample` reads where Core Animation's CPU renderer does not draw what the screen shows: an extended-range
/// gradient, which it clips to SDR white, and a box shadow, which it leaves out (LLP 1100 D12).
final class AgentSampleHDRIOSTests: XCTestCase {
    private var sessions: [ExactSession] = []
    private var windows: [UIWindow] = []

    override func tearDown() {
        sessions.forEach { $0.destroy() }
        sessions = []
        windows.forEach { $0.isHidden = true }
        windows = []
        super.tearDown()
    }

    func testSampleReadsAnHDRGradientAndAnHDRBoxShadow() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "no hosted window scene") }
        let session = ExactApp.shared.makeSession(label: "ios-sample-hdr")
        sessions.append(session)
        // Taller than the 200 points drawn, so every sample is in the page's area, which is the view's less its safe area (LLP 1130 D1)
        let size = CGSize(width: 300, height: 400)
        XCTAssertNil(session.boot(size: size).error)
        let win = UIWindow(windowScene: scene)
        win.frame = CGRect(origin: .zero, size: size)
        let root = UIViewController()
        let exactView = ExactView(session: session)
        exactView.frame = CGRect(origin: .zero, size: size)
        root.view.addSubview(exactView)
        win.rootViewController = root
        win.makeKeyAndVisible()
        windows.append(win)
        waitForActivation(session)

        let four: [String: Any] = ["cs": [["s": "srgb-linear", "v": [4.0, 4.0, 4.0, 1.0]]], "c": [255, 255, 255, 255]]
        // `linear-gradient(in srgb-linear to right, 1×, 4×)` as the kernel sends it: its stops already sampled sixteen
        // times along the stretch, in extended linear sRGB (LLP 1100 D2)
        let stops: [Double] = (0...16).flatMap { k -> [Double] in let t = Double(k) / 16, v = 1 + 3 * t; return [t, v, v, v, 1] }
        session.presenter.apply(wireBatch([
            ["op": "create", "id": 8001, "kind": "view", "style": ["background_color": [0, 0, 0, 255]]],
            // A gradient from SDR white to four times it, in linear light, along 200 points
            ["op": "create", "id": 8002, "kind": "view", "props": ["testId": "gradient"],
             "style": ["background_image": ["linear": 90, "space": "srgb-linear", "stops": stops]]],
            // A black box casting four times SDR white, spread 4 points and blurred 10
            ["op": "create", "id": 8003, "kind": "view", "props": ["testId": "shadow"],
             "style": ["background_color": [0, 0, 0, 255], "box_shadow": [["o": [0, 0], "b": 10, "s": 4, "c": four]]]],
            ["op": "children", "id": 8001, "ids": [8002, 8003]],
            ["op": "roots", "ids": [8001]],
            ["op": "frame", "id": 8001, "x": 0.0, "y": 0.0, "w": 300.0, "h": 200.0],
            ["op": "frame", "id": 8002, "x": 20.0, "y": 20.0, "w": 200.0, "h": 40.0],
            ["op": "frame", "id": 8003, "x": 100.0, "y": 120.0, "w": 60.0, "h": 12.0],
        ]))

        let reply = Agent(session: session).sample(["strict": true, "points": [[30, 40], [120, 40], [210, 40], [130, 118], [130, 126], [130, 170]]])
        XCTAssertNil(reply["error"], "\(reply)")
        let values = try XCTUnwrap(reply["values"] as? [[Double]], "\(reply)")
        XCTAssertEqual(values.count, 6, "\(reply)")
        guard values.count == 6 else { return }
        // Along the gradient, linear light rises from 1 to 4: a twentieth, half and nineteen twentieths of the way
        for (value, expected) in zip(values[0..<3], [1.15, 2.5, 3.85]) {
            XCTAssertEqual(value[0], expected, accuracy: 0.15, "gradient red at \(expected): \(values)")
            XCTAssertEqual(value[2], expected, accuracy: 0.15, "gradient blue at \(expected): \(values)")
        }
        // Two points above the box, inside the shadow's spread, the shadow glows past SDR white; the box covers its own
        // shadow, and 38 points below the box there is none
        XCTAssertGreaterThan(values[3][0], 1.2, "shadow beside the box: \(values)")
        XCTAssertEqual(values[4][0], 0, accuracy: 0.01, "the box over its shadow: \(values)")
        XCTAssertEqual(values[5][0], 0, accuracy: 0.01, "past the shadow: \(values)")
    }
}
#endif
