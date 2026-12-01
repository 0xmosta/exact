// The scroll render bench's pictures (LLP 1144 D7), the same for both apps: `xcrun swift pictures.swift <directory>`
// writes them, computed pixel by pixel so every run makes the same files, and `pictures.json`, what each one is, and
// the calibration screen's `calibration.png`.
// Each source space has small pictures (300 by 200 pixels) and large ones (1800 by 1200), a hue sweep over a
// brightness ramp, and the HDR ones a band above SDR white at four times its luminance:
//   srgb      8-bit PNG in sRGB
//   p3        8-bit PNG in Display P3, its primaries outside sRGB
//   deep      16-bit PNG in Display P3 (deep SDR)
//   gainmap   HEIC: an SDR picture in Display P3 and an ISO 21496-1 gain map to its HDR rendition (headroom 4)
//   pq, hlg   16-bit PNG in ITU-R BT.2100 PQ or HLG, Rec. 2020 primaries
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let out = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : ".", isDirectory: true)
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

/// The SDR white of HDR content: ITU-R BT.2408's reference white, 203 cd/m²
let sdrWhite = 203.0
let headroom = 4.0

/// A pixel in linear light, 1 at SDR white, in the picture's own primaries: hue across, brightness down; an HDR
/// picture's middle band rises to `headroom` times SDR white
func pixel(_ x: Int, _ y: Int, _ width: Int, _ height: Int, variant: Int, hdr: Bool) -> (Double, Double, Double) {
    let hue = (Double(x) / Double(width) + Double(variant) / 4).truncatingRemainder(dividingBy: 1)
    let value = 0.35 + 0.65 * Double(height - 1 - y) / Double(height - 1)
    let h = hue * 6, i = Int(h) % 6, f = h - floor(h)
    let (r, g, b): (Double, Double, Double) = [(1, f, 0), (1 - f, 1, 0), (0, 1, f), (0, 1 - f, 1), (f, 0, 1), (1, 0, 1 - f)][i]
    let band = hdr && abs(Double(y) / Double(height) - 0.5) < 0.12 ? headroom : 1
    let linear = { (c: Double) in pow(c * value, 2.2) * band }
    return (linear(r), linear(g), linear(b))
}

func srgbEncode(_ c: Double) -> Double { c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055 }
func pqEncode(_ linear: Double) -> Double {
    let y = max(0, linear * sdrWhite / 10_000), m1 = 0.1593017578125, m2 = 78.84375, c1 = 0.8359375, c2 = 18.8515625, c3 = 18.6875
    let p = pow(y, m1)
    return pow((c1 + c2 * p) / (1 + c3 * p), m2)
}
/// HLG's OETF of scene light, with SDR white at 0.75 of the signal (BT.2408), so 1 here is about 0.265 of the peak
func hlgEncode(_ linear: Double) -> Double {
    let e = max(0, linear * 0.2647)
    let a = 0.17883277, b = 0.28466892, c = 0.55991073
    return e <= 1.0 / 12 ? sqrt(3 * e) : a * log(12 * e - b) + c
}

enum Kind { case png8, png16, gainmap }

/// One picture: its pixels computed, in `space`, encoded as `kind`
func write(_ name: String, width: Int, height: Int, variant: Int, space: CFString, kind: Kind, hdr: Bool, encode: (Double) -> Double) throws -> [String: Any] {
    let url = out.appendingPathComponent(name)
    let cs = CGColorSpace(name: space)!
    let image: CGImage
    switch kind {
    case .png8:
        var bytes = [UInt8](repeating: 255, count: width * height * 4)
        for y in 0..<height { for x in 0..<width {
            let (r, g, b) = pixel(x, y, width, height, variant: variant, hdr: hdr), i = (y * width + x) * 4
            bytes[i] = UInt8((encode(r) * 255).rounded()); bytes[i + 1] = UInt8((encode(g) * 255).rounded()); bytes[i + 2] = UInt8((encode(b) * 255).rounded())
        } }
        image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: cs,
                        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: CGDataProvider(data: Data(bytes) as CFData)!,
                        decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
    case .png16:
        var words = [UInt16](repeating: 65535, count: width * height * 4)
        for y in 0..<height { for x in 0..<width {
            let (r, g, b) = pixel(x, y, width, height, variant: variant, hdr: hdr), i = (y * width + x) * 4
            words[i] = UInt16((min(1, encode(r)) * 65535).rounded()); words[i + 1] = UInt16((min(1, encode(g)) * 65535).rounded())
            words[i + 2] = UInt16((min(1, encode(b)) * 65535).rounded())
        } }
        let data = words.withUnsafeBufferPointer { Data(buffer: $0) }
        image = CGImage(width: width, height: height, bitsPerComponent: 16, bitsPerPixel: 64, bytesPerRow: width * 8, space: cs,
                        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue | CGBitmapInfo.byteOrder16Little.rawValue),
                        provider: CGDataProvider(data: data as CFData)!, decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
    case .gainmap:
        // The HDR rendition in extended linear Display P3, which ImageIO splits into an SDR picture and a gain map
        var floats = [Float](repeating: 1, count: width * height * 4)
        for y in 0..<height { for x in 0..<width {
            let (r, g, b) = pixel(x, y, width, height, variant: variant, hdr: true), i = (y * width + x) * 4
            floats[i] = Float(r); floats[i + 1] = Float(g); floats[i + 2] = Float(b)
        } }
        let data = floats.withUnsafeBufferPointer { Data(buffer: $0) }
        let linear = CGImage(width: width, height: height, bitsPerComponent: 32, bitsPerPixel: 128, bytesPerRow: width * 16,
                             space: CGColorSpace(name: CGColorSpace.extendedLinearDisplayP3)!,
                             bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue | CGBitmapInfo.floatComponents.rawValue | CGBitmapInfo.byteOrder32Little.rawValue),
                             provider: CGDataProvider(data: data as CFData)!, decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
        image = CGImageCreateCopyWithContentHeadroom(Float(headroom), linear) ?? linear
    }
    let type = kind == .gainmap ? UTType.heic : UTType.png
    guard let destination = CGImageDestinationCreateWithURL(url as CFURL, type.identifier as CFString, 1, nil) else { throw NSError(domain: "pictures", code: 1) }
    let options: [CFString: Any] = kind == .gainmap ? [kCGImageDestinationEncodeRequest: kCGImageDestinationEncodeToISOGainmap, kCGImageDestinationLossyCompressionQuality: 0.9] : [:]
    CGImageDestinationAddImage(destination, image, options as CFDictionary)
    guard CGImageDestinationFinalize(destination) else { throw NSError(domain: "pictures", code: 2, userInfo: [NSLocalizedDescriptionKey: "could not write \(name)"]) }
    return ["file": name, "width": width, "height": height]
}

let spaces: [(name: String, space: CFString, kind: Kind, hdr: Bool, encode: (Double) -> Double, ext: String)] = [
    ("srgb", CGColorSpace.sRGB, .png8, false, srgbEncode, "png"),
    ("p3", CGColorSpace.displayP3, .png8, false, srgbEncode, "png"),
    ("deep", CGColorSpace.displayP3, .png16, false, srgbEncode, "png"),
    ("gainmap", CGColorSpace.displayP3, .gainmap, true, { $0 }, "heic"),
    ("pq", CGColorSpace.itur_2100_PQ, .png16, true, pqEncode, "png"),
    ("hlg", CGColorSpace.itur_2100_HLG, .png16, true, hlgEncode, "png"),
]
var listed: [[String: Any]] = []
for s in spaces {
    for (size, width, height, count) in [("small", 300, 200, 4), ("large", 1800, 1200, 2)] {
        for variant in 0..<count {
            var entry = try write("\(s.name)-\(size)-\(variant).\(s.ext)", width: width, height: height, variant: variant, space: s.space, kind: s.kind, hdr: s.hdr, encode: s.encode)
            entry["space"] = s.name; entry["size"] = size
            listed.append(entry)
        }
    }
}
// The calibration screen's picture: 96 by 96 pixels, 8-bit sRGB
_ = try write("calibration.png", width: 96, height: 96, variant: 0, space: CGColorSpace.sRGB, kind: .png8, hdr: false, encode: srgbEncode)
let json = try JSONSerialization.data(withJSONObject: ["pictures": listed], options: [.prettyPrinted, .sortedKeys])
try json.write(to: out.appendingPathComponent("pictures.json"))
print("wrote \(listed.count) pictures to \(out.path)")
