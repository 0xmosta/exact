import XCTest
@testable import ExactCore
@testable import ExactKit
@testable import ExactEffects
@testable import ExactSvg

/// A batch's SVG scene, prepared on the owner (LLP 1072 stage 4), draws as
/// the raw one does: a shape whose path changes is redrawn, and one that
/// did not change is left alone (LLP 1055.000 D14).
class PreparedSvgTests: XCTestCase {
    private func scene(_ path: [Double], prepared: Bool) -> [String: Any] {
        let shape: [String: Any] = ["id": 1, "n": 7, "o": 1, "p": path.map { NSNumber(value: $0) }, "f": [255, 0, 0, 255].map { NSNumber(value: $0) }]
        var s: [String: Any] = ["box": [0, 0, 100, 100].map { NSNumber(value: $0) }, "t": [1, 0, 0, 1, 0, 0].map { NSNumber(value: $0) }, "els": [shape]]
        if prepared { SvgPrepare.scene(&s) }
        return s
    }

    private func shapePath(_ scene: SvgScene) throws -> CGPath {
        #if os(macOS)
        let content = scene.root
        #else
        let content = try XCTUnwrap(scene.root.sublayers?.first)
        #endif
        let shape = try XCTUnwrap(content.sublayers?.first as? CAShapeLayer)
        return try XCTUnwrap(shape.path)
    }

    func testAPreparedPathThatChangesIsRedrawn() throws {
        let svg = SvgScene()
        svg.apply(scene([0, 0, 0, 1, 10, 0, 1, 10, 10, 3], prepared: true), dark: false, clock: nil)
        let first = try shapePath(svg)
        XCTAssertEqual(first.boundingBox, CGRect(x: 0, y: 0, width: 10, height: 10))
        svg.apply(scene([0, 0, 0, 1, 40, 0, 1, 40, 30, 3], prepared: true), dark: false, clock: nil)
        XCTAssertEqual(try shapePath(svg).boundingBox, CGRect(x: 0, y: 0, width: 40, height: 30))
    }

    func testAPreparedPathThatDidNotChangeIsLeftAlone() throws {
        let svg = SvgScene()
        let path: [Double] = [0, 0, 0, 1, 10, 0, 1, 10, 10, 3]
        svg.apply(scene(path, prepared: true), dark: false, clock: nil)
        let first = try shapePath(svg)
        svg.apply(scene(path, prepared: true), dark: false, clock: nil)
        XCTAssertTrue(try shapePath(svg) === first)
    }

    func testAPreparedPathIsTheRawOne() throws {
        let path: [Double] = [0, 2, 3, 2, 5, 7, 11, 13, 17, 19, 23, 1, 4, 9, 3]
        let raw = SvgScene(), prepared = SvgScene()
        raw.apply(scene(path, prepared: false), dark: false, clock: nil)
        prepared.apply(scene(path, prepared: true), dark: false, clock: nil)
        XCTAssertEqual(try shapePath(raw), try shapePath(prepared))
    }

    func testSimpleSvgSceneMatchesJsonAndReusesRecycledShapes() throws {
        // Encode a 1-shape OP_SVG_SIMPLE payload with a light-dark fill and stroke.
        var payload = Data()
        func appendU32(_ v: UInt32) { var le = v.littleEndian; withUnsafeBytes(of: &le) { payload.append(contentsOf: $0) } }
        func appendU64(_ v: UInt64) { var le = v.littleEndian; withUnsafeBytes(of: &le) { payload.append(contentsOf: $0) } }
        func appendF32(_ v: Float) { appendU32(v.bitPattern) }
        payload.append(0x03) // clip | has_view
        appendF32(0); appendF32(0); appendF32(24); appendF32(24) // box
        appendF32(1); appendF32(0); appendF32(0); appendF32(1); appendF32(0); appendF32(0) // view
        payload.append(1) // shape_count
        payload.append(1) // uid = 1
        appendU32(7) // node = 7
        appendU64(0x1234_5678_9ABC_DEF0) // digest
        payload.append((1 << 3) | (1 << 4) | (1 << 5)) // hit_fill | hit_stroke | has_stroke
        appendF32(1.0) // opacity
        // fill: light-dark (#FF0000 light, #00FF00 dark)
        payload.append(2); payload.append(contentsOf: [255, 0, 0, 255, 0, 255, 0, 255])
        // stroke: fixed (#0000FF)
        payload.append(1); payload.append(contentsOf: [0, 0, 255, 255])
        payload.append(1 | (1 << 2)) // round cap, round join
        appendF32(2.0); appendF32(4.0) // width, miter
        // seg_count = 4: Move(0,0), Line(10,0), Line(10,10), Close
        payload.append(4)
        payload.append(0); appendF32(0); appendF32(0)
        payload.append(1); appendF32(10); appendF32(0)
        payload.append(1); appendF32(10); appendF32(10)
        payload.append(3)

        let simple = try payload.withUnsafeBytes { raw -> SimpleSvgScene in
            var reader = BinaryBatchReader(bytes: raw.bindMemory(to: UInt8.self))
            return try reader.readSimpleSvgScene(payload: payload)
        }
        let svg = SvgScene()
        svg.applySimple(simple, dark: false)
        #if os(macOS)
        let content = svg.root
        #else
        let content = try XCTUnwrap(svg.root.sublayers?.first)
        #endif
        let firstLayer = try XCTUnwrap(content.sublayers?.first as? CAShapeLayer)
        let firstPath = try XCTUnwrap(firstLayer.path)
        XCTAssertEqual(firstPath.boundingBox, CGRect(x: 0, y: 0, width: 10, height: 10))
        XCTAssertEqual(firstLayer.lineWidth, 2.0)
        XCTAssertEqual(firstLayer.lineCap, .round)
        XCTAssertEqual(firstLayer.lineJoin, .round)
        XCTAssertEqual(firstLayer.fillColor?.components?.first ?? -1, 1.0, accuracy: 0.01)

        // Park and re-apply identical scene in light mode: must reuse the exact CAShapeLayer and CGPath.
        svg.park()
        svg.applySimple(simple, dark: false)
        let reusedLayer = try XCTUnwrap(content.sublayers?.first as? CAShapeLayer)
        XCTAssertTrue(reusedLayer === firstLayer, "recycled shape layer should be reused")
        XCTAssertTrue(reusedLayer.path === firstPath, "digest hit should skip rebuilding CGPath")

        // Dark mode updates light-dark fill color.
        svg.applySimple(simple, dark: true)
        let darkFill = try XCTUnwrap(reusedLayer.fillColor?.components)
        XCTAssertEqual(darkFill[0], 0.0, accuracy: 0.01)
        XCTAssertEqual(darkFill[1], 1.0, accuracy: 0.01)
    }
}
