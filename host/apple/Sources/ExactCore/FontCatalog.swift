// A plan's font catalog as the text engines install it.
import CExact
import Foundation

extension TextEngine {
    /// A plan's font catalog, copied out of the C rows the font hook lends for its call only, so main can install it
    /// after the owner's call returns.
    package struct FontCatalog: Sendable {
        struct Face: Sendable {
            let stack: Int
            /// Nil where the row names no family
            let family: String?
            /// Nil where the row's source has bytes but no pointer to them
            let source: String?
            let sourceLength: Int
            let weight: Int, weightMax: Int, stretchMin: Int, stretchMax: Int
            let italic: Bool
        }
        let faces: [Face]

        package init(_ value: ExactFontCatalog) {
            faces = UnsafeBufferPointer(start: value.faces, count: value.count).map { row in
                Face(stack: Int(row.stack),
                     family: row.family.map { String(decoding: UnsafeBufferPointer(start: $0, count: row.family_len), as: UTF8.self) },
                     source: row.source.map { String(decoding: UnsafeBufferPointer(start: $0, count: row.source_len), as: UTF8.self) },
                     sourceLength: row.source_len,
                     weight: Int(row.weight), weightMax: Int(row.weight_max),
                     stretchMin: Int(row.stretch_min), stretchMax: Int(row.stretch_max), italic: row.italic != 0)
            }
        }
    }
}
