#if os(iOS) || os(tvOS)
import UIKit

extension NodeView {
    func applyProps(set: [String: String], clear: [String]) {
        if set.isEmpty && clear.isEmpty && storedProps.isEmpty {
            syncMaterial()
            if textArea != nil { applyTextArea(value: nil) }
            if let f = field { applyField(f, value: nil) }
            if a11yTouched {
                if super.accessibilityElementsHidden != hidesAccessibility { super.accessibilityElementsHidden = hidesAccessibility }
                if accessibilityTraits.contains(.notEnabled) != ariaUnavailable { accessibilityTraits.formSymmetricDifference(.notEnabled) }
                if accessibilityIdentifier != nil { accessibilityIdentifier = nil }
                if accessibilityLabel != nil { accessibilityLabel = nil }
            }
            if isParagraph { a11yTouched = true; updateTextAccessibility() }
            if actsAsButton {
                a11yTouched = true
                isAccessibilityElement = true
                accessibilityTraits.insert(.button); accessibilityTraits.remove(.link)
                accessibilityTraits.remove(.selected)
                setAccessibilityToggle(nil)
                if #available(iOS 18, tvOS 18, *) { accessibilityExpandedStatus = .unsupported }
            } else if kind == "image" {
                a11yTouched = true
                updateImageAccessibility()
            }
            if kind == "image", imageSource != nil {
                loadGeneration += 1; presenter?.session?.rasters?.cancel(id)
                raster = nil; imageSource = nil; clearSymbol(); image = nil; presenter?.intrinsic(id, nil)
            }
            if kind == "iframe" || kind == "native" { updateEmbedded() }
            video?.update()
            setNeedsDisplay()
            return
        }
        var popoverTouched = false, fixedHiddenTouched = false, fixedHostTouched = false
        var listMarkerTouched = false, paragraphPropTouched = false, declaredParentTouched = false
        var textGeomTouched = false, groupedSepTouched = false, symbolTouched = false
        var inertTouched = false, kbDismissTouched = false, materialTouched = false
        var boxExtCleared = false, boxExtendEdgesCleared = false
        for k in clear {
            switch k {
            case "action": cancelSurfaceControls()
            case "scrollLeft": pendingScrollLeft = nil
            case "scrollTop": pendingScrollTop = nil
            case "popover": popoverTouched = true
            case "fixedHidden": fixedHiddenTouched = true
            case "fixedHost": fixedHostTouched = true
            case "listMarker": listMarkerTouched = true
            case "declaredParent": declaredParentTouched = true
            case "boxExtension": boxExtCleared = true
            case "boxExtendEdges": boxExtendEdgesCleared = true
            case "textOffset", "textLeft", "textWidth": textGeomTouched = true
            case "groupedSeparator": groupedSepTouched = true
            case "symbolEffectValue", "symbolColorWritten", "symbolFillRule", "symbolAsset": symbolTouched = true
            case "inert": inertTouched = true
            case "keyboardDismissMode": kbDismissTouched = true
            case "backgroundMaterial", "defaultSurface", "glassGroup", "glassGroupAuto": materialTouched = true
            default: break
            }
            if isParagraph && Self.paragraphProps.contains(k) { paragraphPropTouched = true }
        }
        for (k, v) in set {
            switch k {
            case "scrollLeft": if let left = Double(v), left.isFinite { pendingScrollLeft = left; askedToScroll() }
            case "scrollTop": if let top = Double(v), top.isFinite { pendingScrollTop = top; askedToScroll() }
            case "scrollZoom": if let zoom = Double(v), zoom.isFinite, zoom > 0 { more.pendingZoom = zoom }
            case "popover": popoverTouched = true
            case "fixedHidden": fixedHiddenTouched = true
            case "fixedHost": fixedHostTouched = true
            case "listMarker": listMarkerTouched = true
            case "declaredParent": declaredParentTouched = true
            case "textOffset", "textLeft", "textWidth": textGeomTouched = true
            case "groupedSeparator": groupedSepTouched = true
            case "symbolEffectValue", "symbolColorWritten", "symbolFillRule", "symbolAsset": symbolTouched = true
            case "inert": inertTouched = true
            case "keyboardDismissMode": kbDismissTouched = true
            case "backgroundMaterial", "defaultSurface", "glassGroup", "glassGroupAuto": materialTouched = true
            default: break
            }
            if isParagraph && Self.paragraphProps.contains(k) { paragraphPropTouched = true }
        }
        let wasOutOfFlow = popoverTouched ? ["absolute", "fixed"].contains(layoutPosition) : false
        // One assignment: `props` tells the presenter of each.
        var next = storedProps
        for k in clear { next.removeValue(forKey: k) }
        for (k, v) in set { next[k] = v }
        props = next
        let value = fieldValueWrite(set: set, clear: clear)
        if popoverTouched { popoverFlowChanged(wasOutOfFlow: wasOutOfFlow) }
        if fixedHiddenTouched { isHidden = hostHidden }
        if fixedHostTouched { presenter?.fixedOverlay.noteHost(id) }
        if listMarkerTouched { layoutProseMarker() }
        if paragraphPropTouched { invalidateText() }
        #if os(iOS)
        if declaredParentTouched { syncPortalRelay() }
        if let edges = set["boxExtension"]?.split(separator: " ").compactMap({ Double($0) }), edges.count == 4 {
            setExtension(UIEdgeInsets(top: edges[0], left: edges[3], bottom: edges[2], right: edges[1]))
        } else if boxExtCleared {
            setExtension(.zero)
        }
        if set["boxExtendEdges"] != nil { Self.namesExtension.add(self) } else if boxExtendEdgesCleared {
            Self.namesExtension.remove(self)
            if storedProps["boxExtension"] == nil { setExtension(.zero) }
        }
        let nativeList = kind == "list" && next["listStyle"] != nil
        if groupedOwner != nativeList { groupedOwner = nativeList; syncScroll() }
        #endif
        if disabled { pressEpoch &+= 1; cancelPressContact() }
        if storedProps["inert"] == "true" { cancelPressContactsInSubtree() }
        swipeOwner = storedProps["swipeContent"] != nil
        if isParagraph && textGeomTouched { textRasterGeometryChanged() }
        if groupedSepTouched { applyGroupedSeparator() }
        if symbolTouched { updateSymbol() }
        if (pendingScrollLeft ?? 0) != 0 || (pendingScrollTop ?? 0) != 0 { needScroll() }
        if inertTouched {
            let ownInert = storedProps["inert"] == "true"
            if ownInert { endEditing(true) }
            isUserInteractionEnabled = !ownInert
        }
        if a11yTouched || hidesAccessibility {
            if super.accessibilityElementsHidden != hidesAccessibility { a11yTouched = true; super.accessibilityElementsHidden = hidesAccessibility }
        }
        if kbDismissTouched { presenter?.keyboardDismissalCommitted(self) }
        syncMaterial(always: materialTouched)
        if kind == "textarea" || textArea != nil { applyTextArea(value: value) }
        if let f = field {
            applyField(f, value: value, emojiPickerChanged: set["emojiPicker"] != nil || clear.contains("emojiPicker"))
        }
        #if os(iOS)
        if value != nil { headerSearch?.valueWritten() }
        #endif
        let notEnabled = disabled || ariaUnavailable
        if a11yTouched || notEnabled {
            if accessibilityTraits.contains(.notEnabled) != notEnabled { a11yTouched = true; accessibilityTraits.formSymmetricDifference(.notEnabled) }
        }
        let testId = storedProps["testId"]
        if a11yTouched || testId != nil {
            if accessibilityIdentifier != testId { a11yTouched = true; accessibilityIdentifier = testId }
        }
        let a11yLabel = storedProps["accessibilityLabel"]
        if a11yTouched || a11yLabel != nil {
            if accessibilityLabel != a11yLabel { a11yTouched = true; accessibilityLabel = a11yLabel }
        }
        if isParagraph { a11yTouched = true; updateTextAccessibility() }
        else if a11yTouched { updateTextAccessibility() }
        if actsAsButton {
            a11yTouched = true
            isAccessibilityElement = true
            let link = storedProps["accessibilityRole"] == "link" && !listRow
            accessibilityTraits.insert(link ? .link : .button); accessibilityTraits.remove(link ? .button : .link)
            let current = storedProps["accessibilityCurrent"].map { !["", "false"].contains($0) } ?? false
            if storedProps["accessibilitySelected"] == "true" || current { accessibilityTraits.insert(.selected) } else { accessibilityTraits.remove(.selected) }
            setAccessibilityToggle(pressedState)
            if let checked = checkedRole { setAccessibilityChecked(checked.role, checked.checked) }
            if #available(iOS 18, tvOS 18, *) {
                accessibilityExpandedStatus = storedProps["accessibilityExpanded"].map { $0 == "true" ? .expanded : .collapsed } ?? .unsupported
            }
        } else if rangeRole != nil {
            a11yTouched = true
            isAccessibilityElement = true
            accessibilityTraits.remove(.image)
            accessibilityValue = rangeValueText
        } else if kind == "image" || storedProps["accessibilityRole"] == "img" {
            a11yTouched = true
            updateImageAccessibility()
        }
        let adj = adjustsRange && !actsAsButton
        if a11yTouched || adj {
            if accessibilityTraits.contains(.adjustable) != adj { a11yTouched = true; accessibilityTraits.formSymmetricDifference(.adjustable) }
        }
        if kind == "image", let src = storedProps["imageSource"], src != imageSource { loadImage(src) }
        if kind == "image", storedProps["imageSource"] == nil, imageSource != nil {
            loadGeneration += 1; presenter?.session?.rasters?.cancel(id)
            raster = nil; imageSource = nil; clearSymbol(); image = nil; presenter?.intrinsic(id, nil)
        }
        if kind == "iframe" || kind == "native" || web != nil { updateEmbedded() }
        video?.update()
        let wordsOnly = isParagraph && set.keys.allSatisfy { $0 == "text" } && clear.allSatisfy { $0 == "text" }
        if !wordsOnly || !canRasterText { setNeedsDisplay() }
    }
}
#endif
