// The agent's drag from another app over a window: `tap <target> drop`,
// `dragenter` and `dragleave` (LLP 1094.001, LLP 1094.002 D6).
#if os(macOS) && EXACT_AGENT
import AppKit

extension Agent {
    /// `tap <target> drop [<path…>] [--item <mime>=<val>] [--text "…"] [--url "…"]`,
    /// `dragenter` alike and `dragleave`: the drag another app would bring to the window
    /// point `p` over `v`, through the same routing, minting and events: the node that
    /// takes the drop hears no `dragleave`, and every other node it entered, a sibling the
    /// release crossed among them, hears its `dragleave` after the drop. Nil for any other tap.
    func fileDragTap(_ req: [String: Any], _ v: NodeView, at p: NSPoint, in win: NSWindow, reply at: [Double]) -> [String: Any]? {
        if req["dragleave"] != nil {
            FileDrag.ended()
            session.presenter.settlePump()
            return ["tapped": Int(v.id), "dragleave": true, "delivery": "presenter"]
        }
        let text = req["text"] as? String ?? "", url = req["url"] as? String ?? ""
        // Keep each entry in its place, valid or not, as a native item whose value fails validation keeps its index (LLP 1094.002 D1)
        guard let rawItems = (req["items"] ?? [[String: Any]]()) as? [[String: Any]] else {
            return ["malformed": true, "error": "items is a list of type and value pairs"]
        }
        let customEntries: [(type: String, data: String)] = rawItems.compactMap { entry in
            guard let ty = entry["type"] as? String, let data = entry["data"] as? String else { return nil }
            return (ty, data)
        }
        guard customEntries.count == rawItems.count else { return ["malformed": true, "error": "each --item needs a type and a value"] }
        guard let dragged = req["dragenter"] as? [String] ?? req["drop"] as? [String] else { return nil }
        let payload = dragged + [text, url] + customEntries.flatMap { [$0.type, $0.data] }
        if let held = FileDrag.agentPayload, held != payload { FileDrag.ended() }

        var offerItems: [DragAccept.OfferItem] = []
        for path in dragged {
            let fileURL = URL(fileURLWithPath: path)
            offerItems.append(DragAccept.OfferItem(hasFile: true, fileMimes: FileDrag.concreteMimes(for: fileURL)))
        }
        if !text.isEmpty || !url.isEmpty {
            offerItems.append(DragAccept.OfferItem(hasText: !text.isEmpty, hasUrl: !url.isEmpty))
        }
        let customBase = offerItems.count
        for (idx, entry) in customEntries.enumerated() {
            let advertised = customBase + idx < DragAccept.maxDropCustomItems && DragAccept.isValidCustomType(entry.type)
            offerItems.append(DragAccept.OfferItem(customTypes: advertised ? [entry.type] : []))
        }
        let syntheticOffer = FileDrag.Offer(
            items: offerItems,
            carries: !dragged.isEmpty || !text.isEmpty || !url.isEmpty || !customEntries.isEmpty,
            hasFiles: !dragged.isEmpty,
            copy: true,
            localProvenance: false
        )

        if let paths = req["dragenter"] as? [String] {
            guard !paths.isEmpty || !text.isEmpty || !url.isEmpty || !customEntries.isEmpty else {
                return ["malformed": true, "error": "dragenter: expected the dragged paths, --item, --text or --url"]
            }
            FileDrag.agentHover(at: p, in: win, offer: syntheticOffer, owner: session.presenter)
            FileDrag.agentPayload = payload
            session.presenter.settlePump()
            return ["tapped": Int(v.id), "at": at, "dragenter": paths.count, "delivery": "presenter"]
        }
        guard let paths = req["drop"] as? [String] else { return nil }
        guard !paths.isEmpty || !text.isEmpty || !url.isEmpty || !customEntries.isEmpty else {
            return ["malformed": true, "error": "drop: expected the dropped paths, --item, --text or --url"]
        }
        let hit = FileDrag.hit(at: p, in: win) ?? v
        let node = NodeView.dropTarget(hit)
        let field = FileDrag.fieldView(for: hit)
        let parsed = node.map { DragAccept.rule(of: $0.props) } ?? (.omitted, [], [])
        let fieldKeeps: Bool
        if let field, let node, node.textArea !== field && node.field !== field {
            switch parsed.rule {
            case .omitted: fieldKeeps = paths.isEmpty
            case .none: fieldKeeps = true
            case .tokens: fieldKeeps = !syntheticOffer.matchesFilesOrCustom(rule: parsed.rule, reject: parsed.reject)
            }
        } else {
            fieldKeeps = false
        }
        let accepts = node != nil && !fieldKeeps && syntheticOffer.accepts(rule: parsed.rule, reject: parsed.reject)
        guard let node, accepts else {
            FileDrag.agentOfferForRelease(syntheticOffer)
            let rel = FileDrag.agentRelease(at: p, in: win, owner: session.presenter)
            if !rel.crossingLeaves.isEmpty { FileDrag.leave(rel.crossingLeaves) }
            FileDrag.ended(records: rel.records)
            if fieldKeeps {
                return ["error": "drop: the field under the point inserts text and links itself (LLP 1094.001 D2), which the agent's drop does not: drop on the node's own box, or declare `drop` on the field"]
            }
            if NodeView.dropTarget(hit) == nil {
                return ["error": "view \(v.id) takes no drop: nothing under it declares `drop`"]
            }
            return ["error": "drop: refused: target refused the drag", "refused": true]
        }
        let line = node.dragLine(p), id = node.id, renewals = node.renewals
        FileDrag.agentOfferForRelease(syntheticOffer)
        let rel = FileDrag.agentRelease(at: p, in: win, owner: session.presenter)
        let live = node.presenter?.views[id] === node && node.renewals == renewals && node.handlers.contains("drop") && !node.inert && !node.disabled
        let filteredURLs = live && parsed.rule.allowsAnyFile
            ? paths.map { URL(fileURLWithPath: $0) }.filter { FileDrag.fileURLMatchesRule($0, rule: parsed.rule) }
            : []
        let outText = (live && parsed.rule.allowsText) ? text : ""
        let outUrl = (live && parsed.rule.allowsUrl) ? url : ""
        let decoded: [DragAccept.DecodedCustomItem] = (live && parsed.rule.acceptsCustom)
            ? customEntries.enumerated().compactMap { idx, entry in
                let physical = customBase + idx
                guard physical < DragAccept.maxDropCustomItems, DragAccept.isValidCustomType(entry.type),
                      let winner = parsed.rule.winningCustomType(from: [entry.type]) else { return nil }
                guard DragAccept.isValidCustomData(entry.data) else { session.log("drop: custom item \(physical) (\(winner)) exceeds 64 KiB"); return nil }
                return DragAccept.DecodedCustomItem(index: physical, customType: winner, data: entry.data)
            }
            : []
        if live, parsed.rule.acceptsCustom, offerItems.count > DragAccept.maxDropCustomItems {
            session.log("drop: skipped \(offerItems.count - DragAccept.maxDropCustomItems) custom items past the \(DragAccept.maxDropCustomItems)-item limit")
        }
        let (admittedItems, skippedBudget) = DragAccept.filterAndBudgetCustomItems(decoded, reject: parsed.reject)
        if skippedBudget > 0 { session.log("drop: skipped \(skippedBudget) custom items past the 1 MiB limit") }
        let ok = live && node.drop(filteredURLs, text: outText, url: outUrl, types: syntheticOffer.types, items: admittedItems, line: line)
        // The taker's `drop` ran first: send the held crossing leaves, then the other leaves (LLP 1094.002 D3)
        if !rel.crossingLeaves.isEmpty { FileDrag.leave(rel.crossingLeaves) }
        if ok {
            FileDrag.ended(dropped: false, excluding: node, records: rel.records)
        } else {
            FileDrag.ended(dropped: false, records: rel.records)
        }
        session.presenter.settlePump()
        guard ok else { return ["error": "drop: refused: no accepted items survived filtering", "refused": true] }
        return ["tapped": Int(node.id), "at": at, "drop": paths.count, "delivery": "presenter"]
    }
}
#endif
