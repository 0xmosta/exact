// @ref LLP 1044.000 §6 S8 — the unchanged Apple JSON wire, read as UTF-8.
// One cursor, no Foundation containers or speculative type decoding. Errors
// leave only through the batch boundary. Strings own their bytes before return.
import Foundation

package struct BatchReader {
    package enum Invalid: Error { case wire }
    package let bytes: UnsafeBufferPointer<UInt8>
    package var offset = 0
    package var depth = 0
    package var colorChannels: ((BatchValue, Bool) -> [Double]?)? = nil
    package var profileResolver: AssetResolver? = nil
    /// While `style` decodes a style it will cache, the depth of the
    /// style's own values: those that are arrays or objects come from
    /// `StyleCache` by their bytes (at that depth only, so no byte is hashed
    /// twice), and its keys and long strings at any depth are shared.
    private var sharing: Int? = nil

    package init(bytes: UnsafeBufferPointer<UInt8>, colorChannels: ((BatchValue, Bool) -> [Double]?)? = nil, profileResolver: AssetResolver? = nil) {
        self.bytes = bytes; self.colorChannels = colorChannels; self.profileResolver = profileResolver
    }

    // Scan forward in 16-byte SIMD chunks while every byte is plain printable ASCII
    // (32...127) and neither '"' (34), '\\' (92), nor (when checking for "icc:") ':' (58).
    // Signed Int8 comparison `< 32` rejects both control bytes (0...31) and non-ASCII
    // bytes (128...255, negative in Int8) in one vector compare.
    @inline(__always)
    private static func scanPlainAscii(
        _ base: UnsafePointer<UInt8>,
        from start: Int,
        count: Int,
        stopOnColon: Bool
    ) -> Int {
        var i = start
        let quote = SIMD16<UInt8>(repeating: 34)
        let backslash = SIMD16<UInt8>(repeating: 92)
        let colon = SIMD16<UInt8>(repeating: 58)
        let low = SIMD16<Int8>(repeating: 32)
        let ones = SIMD16<UInt8>(repeating: 0xFF)
        let zeros = SIMD16<UInt8>(repeating: 0)
        while i &+ 16 <= count {
            let v = UnsafeRawPointer(base.advanced(by: i)).loadUnaligned(as: SIMD16<UInt8>.self)
            let s = SIMD16<Int8>(truncatingIfNeeded: v)
            var hit = (s .< low) .| (v .== quote) .| (v .== backslash)
            if stopOnColon { hit = hit .| (v .== colon) }
            let maskBytes = zeros.replacing(with: ones, where: hit)
            #if _endian(little)
            let lanes = unsafeBitCast(maskBytes, to: SIMD2<UInt64>.self)
            let lo = lanes[0]
            if lo != 0 {
                return i &+ (lo.trailingZeroBitCount >> 3)
            }
            let hi = lanes[1]
            if hi != 0 {
                return i &+ 8 &+ (hi.trailingZeroBitCount >> 3)
            }
            #else
            if maskBytes != zeros { return i }
            #endif
            i &+= 16
        }
        return i
    }

    @inline(__always) package var byte: UInt8 { offset < bytes.count ? bytes.baseAddress![offset] : 0 }
    @inline(__always) package mutating func whitespace() {
        let count = bytes.count
        guard let base = bytes.baseAddress else { return }
        var i = offset
        // Skip the loop when the next byte is not JSON whitespace (wire JSON emits none)
        if i < count && base[i] > 32 { return }
        while i < count {
            let b = base[i]
            if b != 32 && b != 10 && b != 13 && b != 9 { break }
            i &+= 1
        }
        offset = i
    }
    @inline(__always) package mutating func take(_ b: UInt8) -> Bool {
        whitespace()
        if byte == b && offset < bytes.count { offset += 1; return true }
        return false
    }
    @inline(__always) package mutating func expect(_ b: UInt8) throws {
        guard take(b) else { throw Invalid.wire }
    }
    package mutating func end() throws {
        whitespace()
        guard offset == bytes.count else { throw Invalid.wire }
    }
    package mutating func literal(_ text: StaticString) throws {
        whitespace()
        let matches = text.withUTF8Buffer { word in
            guard word.count <= bytes.count - offset else { return false }
            for b in word { guard bytes[offset] == b else { return false }; offset += 1 }
            return true
        }
        guard matches else { throw Invalid.wire }
    }
    @inline(__always) package mutating func null() throws -> Bool {
        whitespace()
        if byte != 110 { return false }
        try literal("null"); return true
    }
    package mutating func bool() throws -> Bool {
        whitespace()
        if byte == 116 { try literal("true"); return true }
        try literal("false"); return false
    }

    package mutating func string() throws -> String {
        try expect(34)
        let start = offset
        let count = bytes.count
        guard let base = bytes.baseAddress else { throw Invalid.wire }
        var i = start
        var ascii = true
        while i < count {
            if ascii {
                i = Self.scanPlainAscii(base, from: i, count: count, stopOnColon: false)
                if i >= count { break }
            }
            let b = base[i]
            if b == 34 {
                let span = UnsafeBufferPointer(start: base.advanced(by: start), count: i &- start)
                // ASCII is valid UTF-8 as it stands: the standard library's
                // decoding copies it; only other text goes through
                // Foundation's validating conversion (most of a key's cost).
                let result: String
                if ascii { result = String(decoding: span, as: UTF8.self) } else {
                    guard let text = String(bytes: span, encoding: .utf8) else { throw Invalid.wire }
                    result = text
                }
                offset = i &+ 1
                return result
            }
            if b == 92 {
                offset = i
                return try escapedString(start: start)
            }
            guard b >= 32 else { throw Invalid.wire }
            if b >= 128 { ascii = false }
            i &+= 1
        }
        throw Invalid.wire
    }
    private mutating func escapedString(start: Int) throws -> String {
        var result = Array(bytes[start..<offset])
        while offset < bytes.count {
            let b = bytes[offset]; offset += 1
            switch b {
            case 34:
                guard let text = String(bytes: result, encoding: .utf8) else { throw Invalid.wire }
                return text
            case 92:
                guard offset < bytes.count else { throw Invalid.wire }
                let escape = bytes[offset]; offset += 1
                switch escape {
                case 34, 47, 92: result.append(escape)
                case 98: result.append(8)
                case 102: result.append(12)
                case 110: result.append(10)
                case 114: result.append(13)
                case 116: result.append(9)
                case 117:
                    var scalar = try hex4()
                    if (0xD800...0xDBFF).contains(scalar) {
                        // Whitespace is not legal inside a surrogate escape.
                        guard offset + 2 <= bytes.count, bytes[offset] == 92, bytes[offset + 1] == 117 else { throw Invalid.wire }
                        offset += 2
                        let low = try hex4()
                        guard (0xDC00...0xDFFF).contains(low) else { throw Invalid.wire }
                        scalar = 0x10000 + ((scalar - 0xD800) << 10) + low - 0xDC00
                    }
                    guard let unicode = Unicode.Scalar(scalar) else { throw Invalid.wire }
                    result.append(contentsOf: String(unicode).utf8)
                default: throw Invalid.wire
                }
            default:
                guard b >= 32 else { throw Invalid.wire }
                result.append(b)
            }
        }
        throw Invalid.wire
    }
    private mutating func hex4() throws -> UInt32 {
        guard offset + 4 <= bytes.count else { throw Invalid.wire }
        var n: UInt32 = 0
        for _ in 0..<4 {
            let b = bytes[offset]; offset += 1
            let digit: UInt8
            switch b {
            case 48...57: digit = b - 48
            case 65...70: digit = b - 55
            case 97...102: digit = b - 87
            default: throw Invalid.wire
            }
            n = n * 16 + UInt32(digit)
        }
        return n
    }

    // Validate JSON's grammar before Swift's correctly rounded conversion. An
    // integer accumulator covers the IDs and short integral style/geometry rows.
    package mutating func numberSpan() throws -> Range<Int> {
        whitespace()
        let start = offset
        if byte == 45 { offset += 1 }
        if byte == 48 { offset += 1 }
        else {
            guard (49...57).contains(byte) else { throw Invalid.wire }
            repeat { offset += 1 } while (48...57).contains(byte)
        }
        if byte == 46 {
            offset += 1
            guard (48...57).contains(byte) else { throw Invalid.wire }
            repeat { offset += 1 } while (48...57).contains(byte)
        }
        if byte == 101 || byte == 69 {
            offset += 1
            if byte == 43 || byte == 45 { offset += 1 }
            guard (48...57).contains(byte) else { throw Invalid.wire }
            repeat { offset += 1 } while (48...57).contains(byte)
        }
        return start..<offset
    }
    package func number(_ span: Range<Int>) throws -> Double {
        var integer: UInt64 = 0
        let negative = bytes[span.lowerBound] == 45
        let first = span.lowerBound + (negative ? 1 : 0)
        let len = span.upperBound - first
        // Use Clinger's fast path for <= 15-digit decimals without exponent, where both mantissa (< 2^53) and 10^frac are exact in binary64
        if len <= 16 {
            var digits = 0
            var frac = -1
            var fast = true
            for i in first..<span.upperBound {
                let b = bytes[i]
                if b >= 48 && b <= 57 {
                    digits += 1
                    if digits > 15 { fast = false; break }
                    integer = integer &* 10 &+ UInt64(b &- 48)
                    if frac >= 0 { frac += 1 }
                } else if b == 46 && frac < 0 {
                    frac = 0
                } else {
                    fast = false
                    break
                }
            }
            if fast {
                let mag: Double
                if frac <= 0 {
                    mag = Double(integer)
                } else {
                    mag = Double(integer) / Self.pow10[frac]
                }
                return negative ? -mag : mag
            }
        }
        guard let value = Double(String(decoding: bytes[span], as: UTF8.self)), value.isFinite else { throw Invalid.wire }
        // Foundation refuses a nonzero literal that rounds to zero, as it does one past the largest.
        if value == 0, bytes[span].prefix(while: { $0 != 101 && $0 != 69 }).contains(where: { (49...57).contains($0) }) {
            throw Invalid.wire
        }
        return value
    }
    private static let pow10: [Double] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7,
        1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
    ]
    package mutating func number() throws -> Double { try number(numberSpan()) }
    package mutating func id() throws -> UInt32 {
        whitespace()
        let start = offset
        let count = bytes.count
        if let base = bytes.baseAddress, start < count {
            let first = base[start]
            if first == 48 {
                let next = start &+ 1
                if next == count || (base[next] != 46 && base[next] != 101 && base[next] != 69 && (base[next] < 48 || base[next] > 57)) {
                    offset = next
                    return 0
                }
            } else if first >= 49 && first <= 57 {
                var n = UInt32(first &- 48)
                var i = start &+ 1
                let limit = min(count, start &+ 9)
                while i < limit {
                    let b = base[i]
                    if b < 48 || b > 57 { break }
                    n = n &* 10 &+ UInt32(b &- 48)
                    i &+= 1
                }
                if i == count || (base[i] != 46 && base[i] != 101 && base[i] != 69 && (base[i] < 48 || base[i] > 57)) {
                    offset = i
                    return n
                }
            }
        }
        let span = try numberSpan()
        // Foundation also accepts integral decimal/exponent spellings.
        guard let n = UInt32(exactly: try number(span)) else { throw Invalid.wire }
        return n
    }
    package mutating func enter(_ delimiter: UInt8) throws {
        try expect(delimiter)
        depth += 1
        guard depth <= 512 else { throw Invalid.wire }
    }
    package mutating func object(_ field: (inout BatchReader, String) throws -> Void) throws {
        try enter(123)
        if take(125) { depth -= 1; return }
        repeat {
            let key = try string(); try expect(58)
            try field(&self, key)
            if take(125) { depth -= 1; return }
            try expect(44)
        } while true
    }
    package mutating func array<T>(_ element: (inout BatchReader) throws -> T) throws -> [T] {
        try enter(91)
        var values: [T] = []
        if take(93) { depth -= 1; return values }
        repeat {
            values.append(try element(&self))
            if take(93) { depth -= 1; return values }
            try expect(44)
        } while true
    }
    package mutating func strings() throws -> [String: String] {
        var values: [String: String] = [:]
        try object { r, key in values[key] = try r.string() }
        return values
    }
    package mutating func values() throws -> NodeStyle {
        var values: NodeStyle = [:]
        try object { r, key in values[r.sharing != nil ? StyleCache.strings.share(key) : key] = try r.value() }
        return values
    }
    /// A node's style dictionary, shared with every earlier one of the same
    /// bytes: a list's rows repeat their template's styles, and building a
    /// dictionary of boxed values was most of a row's decode. The span is
    /// validated and found by `skip` (nothing materialized), then looked up.
    package mutating func style() throws -> NodeStyle {
        whitespace()
        let start = offset
        var flags: UInt8 = 0
        try skipChecking(&flags)
        let span = UnsafeRawBufferPointer(rebasing: UnsafeRawBufferPointer(bytes)[start..<offset])
        // Raw ICC paths are generation-relative; resolve them on every
        // decode. An escape can spell one out (`\u0069cc:`) that the raw
        // bytes do not show, so a style with an escape is not cached either.
        let cached = flags == 0
        let cacheKey = cached ? SpanCache<NodeStyle>.key(span) : nil
        if let cacheKey, let hit = StyleCache.styles.get(cacheKey) { return hit }
        let end = offset
        offset = start
        sharing = cached ? depth + 1 : nil
        defer { sharing = nil }
        let style = try CalculatedLength.decode(values())
        guard offset == end else { throw Invalid.wire }
        if let cacheKey { StyleCache.styles.put(cacheKey, style) }
        return style
    }
    package mutating func value() throws -> BatchValue {
        whitespace()
        if let level = sharing, depth == level, byte == 123 || byte == 91 { return try sharedValue() }
        return try plainValue()
    }
    /// An object or array in a style, as the earlier decode of the same
    /// bytes: styles that differ still repeat their colours, lengths and
    /// shadows, which would otherwise each be an array or a dictionary of
    /// their own (a colour's four channels are a 96-byte block).
    private mutating func sharedValue() throws -> BatchValue {
        let start = offset
        try skip()
        let span = UnsafeRawBufferPointer(rebasing: UnsafeRawBufferPointer(bytes)[start..<offset])
        let cacheKey = SpanCache<BatchValue>.key(span)
        if let hit = StyleCache.values.get(cacheKey) { return hit }
        let end = offset
        offset = start
        let value = try plainValue()
        guard offset == end else { throw Invalid.wire }
        StyleCache.values.put(cacheKey, value)
        return value
    }
    private mutating func plainValue() throws -> BatchValue {
        switch byte {
        case 34:
            let text = try string()
            return .string(sharing != nil ? StyleCache.strings.share(text) : text)
        case 123:
            var object = try values()
            if let name = object["s"]?.string, name.hasPrefix("icc:"),
               let handle = ProfileSpaces.bind(name, resolver: profileResolver) {
                object["s"] = .profile(handle)
            }
            return .object(object)
        case 91: return .array(try array { try $0.value() })
        case 116, 102: return .bool(try bool())
        case 110: try literal("null"); return .null
        default: return .number(try number())
        }
    }
    // Validate and advance past a JSON string without allocating any Swift String.
    // Sets bit 0 of `flags` on an escape (`\`) and bit 1 when raw `"icc:"` appears.
    private mutating func skipString(_ flags: inout UInt8) throws {
        try expect(34)
        let start = offset
        let count = bytes.count
        guard let base = bytes.baseAddress else { throw Invalid.wire }
        var i = start
        while i < count {
            i = Self.scanPlainAscii(base, from: i, count: count, stopOnColon: true)
            if i >= count { break }
            let b = base[i]
            if b == 34 {
                offset = i &+ 1
                return
            }
            if b == 58 {
                if i >= start &+ 3 && base[i &- 3] == 105 && base[i &- 2] == 99 && base[i &- 1] == 99 {
                    flags |= 2
                }
                i &+= 1
                continue
            }
            if b == 92 {
                flags |= 1
                i &+= 1
                guard i < count else { throw Invalid.wire }
                let esc = base[i]
                i &+= 1
                switch esc {
                case 34, 47, 92, 98, 102, 110, 114, 116:
                    continue
                case 117:
                    offset = i
                    var scalar = try hex4()
                    if (0xD800...0xDBFF).contains(scalar) {
                        guard offset + 2 <= count, base[offset] == 92, base[offset + 1] == 117 else { throw Invalid.wire }
                        offset += 2
                        let low = try hex4()
                        guard (0xDC00...0xDFFF).contains(low) else { throw Invalid.wire }
                        scalar = 0x10000 + ((scalar - 0xD800) << 10) + low - 0xDC00
                    }
                    guard Unicode.Scalar(scalar) != nil else { throw Invalid.wire }
                    i = offset
                default:
                    throw Invalid.wire
                }
                continue
            }
            if b < 128 {
                if b < 32 { throw Invalid.wire }
                i &+= 1
                continue
            }
            // Validate multi-byte UTF-8 scalar in place per RFC 3629
            if b >= 0xC2 && b <= 0xDF {
                guard i &+ 1 < count, (base[i &+ 1] & 0xC0) == 0x80 else { throw Invalid.wire }
                i &+= 2
            } else if b >= 0xE0 && b <= 0xEF {
                guard i &+ 2 < count else { throw Invalid.wire }
                let b1 = base[i &+ 1], b2 = base[i &+ 2]
                guard (b1 & 0xC0) == 0x80, (b2 & 0xC0) == 0x80 else { throw Invalid.wire }
                if b == 0xE0 && b1 < 0xA0 { throw Invalid.wire }
                if b == 0xED && b1 >= 0xA0 { throw Invalid.wire }
                i &+= 3
            } else if b >= 0xF0 && b <= 0xF4 {
                guard i &+ 3 < count else { throw Invalid.wire }
                let b1 = base[i &+ 1], b2 = base[i &+ 2], b3 = base[i &+ 3]
                guard (b1 & 0xC0) == 0x80, (b2 & 0xC0) == 0x80, (b3 & 0xC0) == 0x80 else { throw Invalid.wire }
                if b == 0xF0 && b1 < 0x90 { throw Invalid.wire }
                if b == 0xF4 && b1 >= 0x90 { throw Invalid.wire }
                i &+= 4
            } else {
                throw Invalid.wire
            }
        }
        throw Invalid.wire
    }

    private mutating func skipChecking(_ flags: inout UInt8) throws {
        whitespace()
        switch byte {
        case 123:
            try enter(123)
            if !take(125) {
                repeat {
                    try skipString(&flags)
                    try expect(58)
                    try skipChecking(&flags)
                    if take(125) { break }
                    try expect(44)
                } while true
            }
            depth -= 1
        case 91:
            try enter(91)
            if !take(93) {
                repeat {
                    try skipChecking(&flags)
                    if take(93) { break }
                    try expect(44)
                } while true
            }
            depth -= 1
        case 34: try skipString(&flags)
        case 116, 102: _ = try bool()
        case 110: try literal("null")
        default: _ = try numberSpan()
        }
    }

    // Validate unknown fields without materializing strings, arrays, dictionaries, or converting their numbers (Foundation likewise ignores out-of-range values)
    package mutating func skip() throws {
        var flags: UInt8 = 0
        try skipChecking(&flags)
    }
}

/// What `BatchReader.style` keeps: whole style dictionaries by their exact
/// bytes, the arrays and objects inside them by theirs, and one copy of each
/// long string they hold.
package enum StyleCache {
    package static let styles = SpanCache<NodeStyle>()
    package static let values = SpanCache<BatchValue>()
    package static let strings = SharedStrings()
}

/// Decoded values by their exact bytes. An entry keeps the bytes' length and
/// two independent 64-bit hashes computed in one 8-byte-chunked pass, stored in
/// a flat open-addressed power-of-2 table guarded by `os_unfair_lock`; equality
/// is probabilistic (no defence against crafted input). Bounded: when full it
/// starts over.
package final class SpanCache<Value>: @unchecked Sendable {
    private struct Slot {
        var h1: UInt64 = 0
        var h2: UInt64 = 0
        var count: Int = -1
        var value: Value? = nil
    }
    private static var tableSize: Int { 2048 }
    private static var tableMask: Int { 2047 }
    private var slots: UnsafeMutablePointer<Slot>
    private var used = 0
    private let lock: UnsafeMutablePointer<os_unfair_lock>
    private let capacity = 1024

    package init() {
        self.slots = UnsafeMutablePointer<Slot>.allocate(capacity: Self.tableSize)
        self.slots.initialize(repeating: Slot(), count: Self.tableSize)
        self.lock = UnsafeMutablePointer<os_unfair_lock>.allocate(capacity: 1)
        self.lock.initialize(to: os_unfair_lock())
    }

    deinit {
        slots.deinitialize(count: Self.tableSize)
        slots.deallocate()
        lock.deinitialize(count: 1)
        lock.deallocate()
    }

    @inline(__always)
    private static func hashPair(_ b: UnsafeRawBufferPointer) -> (UInt64, UInt64) {
        let len = b.count
        var h1: UInt64 = 0x9e37_79b9_7f4a_7c15 ^ UInt64(bitPattern: Int64(len))
        var h2: UInt64 = 0xbf58_476d_1ce4_e5b9 ^ (UInt64(bitPattern: Int64(len)) &* 0x94d0_49bb_1331_11eb)
        if let base = b.baseAddress {
            var i = 0
            let limit = len &- 7
            while i < limit {
                let w = base.loadUnaligned(fromByteOffset: i, as: UInt64.self)
                h1 = (h1 ^ w) &* 0x9e37_79b9_7f4a_7c15
                h1 ^= h1 >> 31
                h2 = (h2 &+ w) &* 0xbf58_476d_1ce4_e5b9
                h2 = (h2 << 27) | (h2 >> 37)
                i &+= 8
            }
            if i < len {
                var tail: UInt64 = 0
                var shift: UInt64 = 0
                while i < len {
                    tail |= UInt64(base.load(fromByteOffset: i, as: UInt8.self)) << shift
                    shift &+= 8
                    i &+= 1
                }
                h1 = (h1 ^ tail) &* 0x9e37_79b9_7f4a_7c15
                h2 = (h2 &+ tail) &* 0xbf58_476d_1ce4_e5b9
            }
        }
        h1 ^= h1 >> 33; h1 &*= 0xff51_afd7_ed55_8ccd; h1 ^= h1 >> 33
        h2 ^= h2 >> 30; h2 &*= 0xbf58_476d_1ce4_e5b9; h2 ^= h2 >> 27; h2 &*= 0x94d0_49bb_1331_11eb; h2 ^= h2 >> 31
        return (h1, h2)
    }

    package struct Key {
        let h1: UInt64
        let h2: UInt64
        let count: Int
    }

    @inline(__always)
    package static func key(_ b: UnsafeRawBufferPointer) -> Key {
        let (h1, h2) = hashPair(b)
        return Key(h1: h1, h2: h2, count: b.count)
    }

    package func get(_ b: UnsafeRawBufferPointer) -> Value? {
        get(Self.key(b))
    }

    package func get(_ k: Key) -> Value? {
        let h1 = k.h1, h2 = k.h2, count = k.count
        os_unfair_lock_lock(lock)
        var idx = Int(truncatingIfNeeded: h1) & Self.tableMask
        while true {
            let p = slots.advanced(by: idx)
            let c = p.pointee.count
            if c < 0 {
                os_unfair_lock_unlock(lock)
                return nil
            }
            if c == count && p.pointee.h1 == h1 && p.pointee.h2 == h2 {
                let val = p.pointee.value
                os_unfair_lock_unlock(lock)
                return val
            }
            idx = (idx &+ 1) & Self.tableMask
        }
    }

    package func put(_ b: UnsafeRawBufferPointer, _ value: Value) {
        put(Self.key(b), value)
    }

    package func put(_ k: Key, _ value: Value) {
        guard k.count > 2 else { return }
        let h1 = k.h1, h2 = k.h2, count = k.count
        os_unfair_lock_lock(lock)
        if used >= capacity {
            for i in 0..<Self.tableSize {
                slots[i] = Slot()
            }
            used = 0
        }
        var idx = Int(truncatingIfNeeded: h1) & Self.tableMask
        while true {
            let p = slots.advanced(by: idx)
            let c = p.pointee.count
            if c < 0 {
                p.pointee = Slot(h1: h1, h2: h2, count: count, value: value)
                used += 1
                break
            }
            if c == count && p.pointee.h1 == h1 && p.pointee.h2 == h2 {
                p.pointee.value = value
                break
            }
            idx = (idx &+ 1) & Self.tableMask
        }
        os_unfair_lock_unlock(lock)
    }
}

/// One copy of each long string the styles hold (a key such as
/// `border_radius_top_left`, a font family): Swift keeps a string of up to
/// 15 UTF-8 bytes inline and allocates storage for each longer one. Bounded
/// as `SpanCache` is.
package final class SharedStrings: @unchecked Sendable {
    private var strings: Set<String> = []
    private let lock: UnsafeMutablePointer<os_unfair_lock>

    package init() {
        self.lock = UnsafeMutablePointer<os_unfair_lock>.allocate(capacity: 1)
        self.lock.initialize(to: os_unfair_lock())
    }

    deinit {
        lock.deinitialize(count: 1)
        lock.deallocate()
    }

    /// `s`, or the earlier copy of it. Only ASCII: Swift's `==` also equates
    /// canonically equivalent Unicode spellings, which are different bytes.
    package func share(_ s: String) -> String {
        guard s.utf8.count > 15, s.utf8.allSatisfy({ $0 < 128 }) else { return s }
        os_unfair_lock_lock(lock)
        defer { os_unfair_lock_unlock(lock) }
        if strings.count >= 1024, !strings.contains(s) { strings.removeAll(keepingCapacity: true) }
        return strings.insert(s).memberAfterInsert
    }
}
