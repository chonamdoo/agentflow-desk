import AgentFlowDomain
import Foundation

/// Maps an AG-UI activity (`activityType == "genui"`) to a bot-drawn block. Anything the gate
/// does not allow still maps here; the design-system view turns it into plain text.
///
/// The server sends `messageId = "genui:<blockId>"` and the validated block as `content`, with
/// its own `blockId` and `status` (`open` or `submitted`). The block id is the one the submit
/// route takes.
public enum GenUiActivityMapper {
    public static let activityType = "genui"

    public static func block(from item: AgUiActivityItem, agentName: String) -> GenUiBlock? {
        guard item.activityType.lowercased() == activityType else { return nil }
        let c = item.content
        let prefix = "\(activityType):"
        let blockId = string(c["blockId"]) ?? (item.id.hasPrefix(prefix) ? String(item.id.dropFirst(prefix.count)) : item.id)
        let isSubmitted = string(c["status"]) == "submitted"
        let kind = string(c["kind"]) ?? ""

        let a2uiSource: [String: JsonValue]?
        if case .object(let embedded)? = c["a2ui"] {
            a2uiSource = embedded
        } else if c["components"] != nil {
            a2uiSource = c
        } else {
            a2uiSource = nil
        }

        if let a2uiObj = a2uiSource {
            let surface = parseA2UiSurface(a2uiObj, fallbackSurfaceId: blockId)
            switch A2UiSurfaceValidator.validate(surface, agentName: agentName, isSubmitted: isSubmitted) {
            case .rejected(let code, _, let fallbackText):
                return GenUiBlock(
                    id: blockId,
                    rawKind: "a2ui_rejected:\(code)",
                    agentName: agentName,
                    title: string(c["title"]) ?? "",
                    plainTextFallback: string(c["fallback"]) ?? fallbackText,
                    isSubmitted: isSubmitted
                )
            case .valid(let validatedBlock):
                if kind.isEmpty {
                    return attachDecisionEvidence(to: validatedBlock, content: c)
                }
            }
        }

        guard !kind.isEmpty else { return nil }
        let title = string(c["title"]) ?? ""
        let payloadObj = c["payload"]?.objectValue
        let rawOptions = resolveOptionObjects(content: c, payload: payloadObj).compactMap { o -> GenUiOption? in
            guard let rawId = string(o["id"]), let t = string(o["title"]) ?? string(o["label"]) else { return nil }
            let id = rawId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !id.isEmpty else { return nil }
            return GenUiOption(
                id: id, title: t,
                subtitle: string(o["subtitle"]) ?? string(o["detail"]) ?? "",
                selected: bool(o["selected"]),
                claims: DecisionEvidenceJsonParser.parseOptionClaims(from: o)
            )
        }
        let fieldsSource = objects(c["fields"]).isEmpty ? objects(payloadObj?["fields"]) : objects(c["fields"])
        let baseBlock = GenUiBlock(
            id: blockId,
            rawKind: kind,
            agentName: agentName,
            title: title,
            subtitle: string(c["subtitle"]),
            submitLabel: string(c["submitLabel"]),
            fields: fieldsSource.compactMap { o in
                guard let id = string(o["id"]), let label = string(o["label"]) else { return nil }
                return GenUiField(id: id, label: label, value: string(o["value"]) ?? "", placeholder: string(o["placeholder"]) ?? "", isRequired: bool(o["required"]))
            },
            options: rawOptions,
            progressItems: objects(c["progress"]).compactMap { o in
                guard let id = string(o["id"]), let label = string(o["label"]), let f = number(o["fraction"]) else { return nil }
                return GenUiProgressItem(id: id, label: label, fraction: f)
            },
            columns: strings(c["columns"]),
            rows: array(c["rows"]).map { strings($0) },
            plainTextFallback: string(c["fallback"]) ?? title,
            isSubmitted: isSubmitted
        )
        return attachDecisionEvidence(to: baseBlock, content: c)
    }

    private static func resolveDecisionContainer(content: [String: JsonValue], payload: [String: JsonValue]?) -> [String: JsonValue]? {
        if !objects(content["options"]).isEmpty { return content }
        if let payload, (!objects(payload["options"]).isEmpty || !objects(payload["items"]).isEmpty) { return payload }
        if DecisionEvidenceJsonParser.hasAnyEvidenceKey(content) { return content }
        if let payload, DecisionEvidenceJsonParser.hasAnyEvidenceKey(payload) { return payload }
        return nil
    }

    private static func resolveOptionObjects(content: [String: JsonValue], payload: [String: JsonValue]?) -> [[String: JsonValue]] {
        let contentOpts = objects(content["options"])
        if !contentOpts.isEmpty { return contentOpts }
        let payloadOpts = objects(payload?["options"])
        return payloadOpts.isEmpty ? objects(payload?["items"]) : payloadOpts
    }

    private static func attachDecisionEvidence(to block: GenUiBlock, content: [String: JsonValue]) -> GenUiBlock {
        let payloadObj = content["payload"]?.objectValue
        guard let container = resolveDecisionContainer(content: content, payload: payloadObj) else { return block }
        var claimsByOptionId: [String: DecisionOptionClaims] = [:]
        for o in resolveOptionObjects(content: content, payload: payloadObj) {
            if let rawId = string(o["id"]) {
                let id = rawId.trimmingCharacters(in: .whitespacesAndNewlines)
                if !id.isEmpty, claimsByOptionId[id] == nil {
                    claimsByOptionId[id] = DecisionEvidenceJsonParser.parseOptionClaims(from: o)
                }
            }
        }
        let normalized = DecisionEvidenceValidator.normalizeStoredDecision(
            optionEntries: block.options.map { ($0.id, claimsByOptionId[$0.id] ?? $0.claims) },
            blockClaims: DecisionEvidenceJsonParser.parseOptionClaims(from: container),
            rawEvidence: DecisionEvidenceJsonParser.parseCardEvidence(from: container)
        )
        let mergedOptions = zip(block.options, normalized.options).map {
            GenUiOption(id: $0.id, title: $0.title, subtitle: $0.subtitle, selected: $0.selected, claims: $1.claims)
        }
        return GenUiBlock(
            id: block.id, rawKind: block.rawKind, agentName: block.agentName, title: block.title,
            subtitle: block.subtitle, submitLabel: block.submitLabel, fields: block.fields,
            options: mergedOptions, progressItems: block.progressItems, columns: block.columns,
            rows: block.rows, plainTextFallback: block.plainTextFallback, isSubmitted: block.isSubmitted,
            blockClaims: normalized.blockClaims, decisionEvidence: normalized.evidence
        )
    }

    private static func parseA2UiSurface(_ obj: [String: JsonValue], fallbackSurfaceId: String) -> A2UiSurface {
        let surfaceId = string(obj["surfaceId"]) ?? fallbackSurfaceId
        let root = string(obj["root"]) ?? string(obj["rootId"]) ?? "root"
        let kindHint = string(obj["kindHint"]) ?? string(obj["kind"])
        let nodes = objects(obj["components"]).compactMap { parseNode($0) }
        let dataModel: [String: A2UiValue]
        if case .object(let dm)? = obj["dataModel"] {
            dataModel = dm.mapValues(toA2UiValue)
        } else {
            dataModel = [:]
        }
        return A2UiSurface(
            surfaceId: surfaceId,
            root: root,
            kindHint: kindHint,
            components: nodes,
            dataModel: dataModel
        )
    }

    private static func parseNode(_ obj: [String: JsonValue]) -> A2UiComponentNode? {
        guard let id = string(obj["id"]), !id.isEmpty,
              let comp = string(obj["component"]) ?? string(obj["type"]), !comp.isEmpty else {
            return nil
        }
        let propsSource: [String: JsonValue]
        if case .object(let nested)? = obj["props"] {
            propsSource = nested
        } else {
            propsSource = obj
        }
        let child = string(obj["child"]) ?? string(propsSource["child"])
        let children = strings(obj["children"] ?? propsSource["children"])
        let excluded: Set<String> = ["id", "component", "type", "child", "children", "props"]
        var props: [String: A2UiValue] = [:]
        for (k, v) in propsSource where !excluded.contains(k) {
            props[k] = toA2UiValue(v)
        }
        return A2UiComponentNode(id: id, component: comp, child: child, children: children, props: props)
    }

    private static func toA2UiValue(_ value: JsonValue) -> A2UiValue {
        switch value {
        case .string(let s): return .string(s)
        case .double(let d): return .number(d)
        case .int(let i): return .number(Double(i))
        case .bool(let b): return .bool(b)
        case .array(let arr): return .array(arr.map(toA2UiValue))
        case .object(let dict): return .object(dict.mapValues(toA2UiValue))
        case .null: return .null
        }
    }

    private static func string(_ v: JsonValue?) -> String? {
        if case .string(let s)? = v { return s }
        return nil
    }

    private static func bool(_ v: JsonValue?) -> Bool {
        if case .bool(let b)? = v { return b }
        return false
    }

    private static func number(_ v: JsonValue?) -> Double? {
        switch v {
        case .double(let d)?: return d
        case .int(let i)?: return Double(i)
        default: return nil
        }
    }

    private static func array(_ v: JsonValue?) -> [JsonValue] {
        if case .array(let a)? = v { return a }
        return []
    }

    private static func objects(_ v: JsonValue?) -> [[String: JsonValue]] {
        array(v).compactMap { if case .object(let o) = $0 { return o } else { return nil } }
    }

    private static func strings(_ v: JsonValue?) -> [String] {
        array(v).compactMap { string($0) }
    }

    private static func strings(_ v: JsonValue) -> [String] {
        if case .array(let a) = v { return a.compactMap { string($0) } }
        return []
    }
}
