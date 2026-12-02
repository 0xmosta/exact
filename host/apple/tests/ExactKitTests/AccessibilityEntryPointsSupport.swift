#if os(macOS)
import AppKit
import XCTest

/// The action names from the entry point AppKit's accessibility server calls in its `CopyActionNames` handler.
/// The in-process `accessibilityActionNames()` lists legacy ones only.
func offered(_ element: Any) throws -> Set<String> {
    typealias Names = @convention(c) (AnyObject) -> Unmanaged<NSArray>?
    let symbol = try XCTUnwrap(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "NSAccessibilityEntryPointActionNames"))
    return Set(unsafeBitCast(symbol, to: Names.self)(element as AnyObject)?.takeUnretainedValue() as? [String] ?? [])
}

/// The attribute value from the entry point AppKit's accessibility server calls in its `CopyAttributeValue` handler.
func servedAccessibilityValue(_ element: AnyObject, _ attribute: NSString) throws -> AnyObject? {
    typealias Value = @convention(c) (AnyObject, NSString) -> Unmanaged<AnyObject>?
    let symbol = try XCTUnwrap(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "NSAccessibilityEntryPointValueForAttribute"))
    return unsafeBitCast(symbol, to: Value.self)(element, attribute)?.takeUnretainedValue()
}
#endif
