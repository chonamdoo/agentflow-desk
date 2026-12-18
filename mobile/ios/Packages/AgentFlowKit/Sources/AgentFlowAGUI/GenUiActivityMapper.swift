import AgentFlowDomain
import Foundation

/// Maps an AG-UI activity (`activityType == "genui"`) to a bot-drawn block. Anything the gate
/// does not allow still maps here; the design-system view turns it into plain text.
///
/// The server sends `messageId = "genui:<blockId>"` and the validated block as `content`, with
/// its own `blockId` and `status` (`open` or `submitted`). The block id is the one the submit
/// route takes.
public struct CoreGenUiBlock: Identifiable, Sendable, Equatable {
    public let fenceIndex: Int
    public let block: GenUiBlock
    public var id: String { block.id }

    public init(fenceIndex: Int, block: GenUiBlock) {
        self.fenceIndex = fenceIndex
        self.block = block
    }
}

public enum GenUiActivityMapper {
    public static let activityType = "genui"

    public static func blocks(fromCoreGenuiBlocksJson json: String?, agentName: String) -> [CoreGenUiBlock] {
        guard let json, let entries = try? JSONDecoder().decode(JsonValue.self, from: Data(json.utf8)) else { return [] }
        return objects(entries).enumerated().compactMap { index, entry -> CoreGenUiBlock? in
            guard case .object(var content)? = entry["block"] else { return nil }
            let fenceIndex = number(entry["fenceIndex"]).map(Int.init) ?? index
            let blockId = string(entry["blockId"]) ?? "core-fence-\(fenceIndex)"
            content["blockId"] = .string(blockId)
            content["status"] = .string("submitted")
            let item = AgUiActivityItem(id: "\(activityType):\(blockId)", activityType: activityType, content: content, timestamp: 0)
            return block(from: item, agentName: agentName).map { CoreGenUiBlock(fenceIndex: fenceIndex, block: $0) }
        }
    }

    public static func block(from item: AgUiActivityItem, agentName: String) -> GenUiBlock? {
        guard item.activityType.lowercased() == activityType else { return nil }
        let c = item.content
        let prefix = "\(activityType):"
        let blockId = string(c["blockId"]) ?? (item.id.hasPrefix(prefix) ? String(item.id.dropFirst(prefix.count)) : item.id)
        let isSubmitted = string(c["status"]) == "submitted"
        let kind = string(c["kind"]) ?? ""

        let embedded = c["a2ui"]?.objectValue
        let sources = [
            c["messages"], messageSource(in: c["a2ui"]), messageSource(in: c["content"]),
            messageSource(in: c["content"]?.objectValue?["a2ui"])
        ].compactMap { $0 }
        guard sources.count <= 1 else { return nil }
        let messages = sources.first
        let surface: A2UiSurface?
        if let messages {
            guard let reduced = A2UiMessageReducer.reduce(messages) else { return nil }
            surface = reduced
        } else if let embedded {
            surface = parseA2UiSurface(embedded, fallbackSurfaceId: blockId)
        } else if c["components"] != nil {
            surface = parseA2UiSurface(c, fallbackSurfaceId: blockId)
        } else {
            surface = nil
        }

        if let surface {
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
                if messages != nil {
                    for value in [c["componentType"], c["kind"]].compactMap({ $0 }) {
                        guard let declared = value.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                              declared.isEmpty || declared.lowercased() == validatedBlock.rawKind else { return nil }
                    }
                    return attachDecisionEvidence(to: validatedBlock, content: c, blockId: blockId)
                }
                if kind.isEmpty {
                    return attachDecisionEvidence(to: validatedBlock, content: c)
                }
            }
        }

        guard !kind.isEmpty else { return nil }
        let title = string(c["title"]) ?? ""
        let normalizedKind = kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let allowOptions = allowsOptions(for: normalizedKind)
        let nestedContent = c["content"]?.objectValue
        let nestedPayload = nestedContent?["payload"]?.objectValue
        let payloadObj = c["payload"]?.objectValue
        let container = resolveDecisionContainer(content: c, allowOptions: allowOptions)
        let rawOptions: [GenUiOption] = if allowOptions, let container {
            optionObjects(in: container).compactMap { o -> GenUiOption? in
                guard let rawId = string(o["id"]) else { return nil }
                let id = UnicodeWhiteSpace.trimmed(rawId)
                guard !id.isEmpty else { return nil }
                let name = ["title", "label"]
                    .lazy.compactMap { string(o[$0]).map { DecisionEvidenceValidator.cleanText($0, preserveNewlines: false) } }
                    .first(where: { !$0.isEmpty }) ?? UnicodeWhiteSpace.trimmed(DecisionEvidenceValidator.cleanText(id, preserveNewlines: false))
                let detail = ["subtitle", "detail"]
                    .lazy.compactMap { string(o[$0]).map { DecisionEvidenceValidator.cleanText($0, preserveNewlines: false) } }
                    .first(where: { !$0.isEmpty }) ?? ""
                return GenUiOption(
                    id: id,
                    title: name,
                    subtitle: detail,
                    selected: bool(o["selected"]),
                    claims: DecisionEvidenceJsonParser.parseOptionClaims(from: o)
                )
            }
        } else {
            []
        }
        let fieldsSource: [[String: JsonValue]]
        if let nestedContent {
            let nestedFields = objects(nestedPayload?["fields"])
            fieldsSource = nestedFields.isEmpty ? objects(nestedContent["fields"]) : nestedFields
        } else {
            let rootFields = objects(c["fields"])
            fieldsSource = rootFields.isEmpty ? objects(payloadObj?["fields"]) : rootFields
        }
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

    private static func allowsOptions(for normalizedKind: String) -> Bool {
        normalizedKind == GenUiAllowedKind.choiceList.rawValue || normalizedKind == GenUiAllowedKind.toggleGroup.rawValue
    }

    private static func hasNonEmptyOptions(_ container: [String: JsonValue]?) -> Bool {
        guard let container else { return false }
        return !objects(container["options"]).isEmpty || !objects(container["items"]).isEmpty
    }

    private static func resolveDecisionContainer(content: [String: JsonValue], allowOptions: Bool) -> [String: JsonValue]? {
        if let nestedContent = content["content"]?.objectValue {
            let nestedPayload = nestedContent["payload"]?.objectValue
            if allowOptions && hasNonEmptyOptions(nestedPayload) { return nestedPayload }
            if allowOptions && hasNonEmptyOptions(nestedContent) { return nestedContent }
            if let nestedPayload, DecisionEvidenceJsonParser.hasAnyEvidenceKey(nestedPayload) { return nestedPayload }
            if DecisionEvidenceJsonParser.hasAnyEvidenceKey(nestedContent) { return nestedContent }
            return nestedPayload ?? nestedContent
        }
        let payload = content["payload"]?.objectValue
        if allowOptions && hasNonEmptyOptions(payload) { return payload }
        if allowOptions && hasNonEmptyOptions(content) { return content }
        if let payload, DecisionEvidenceJsonParser.hasAnyEvidenceKey(payload) { return payload }
        if DecisionEvidenceJsonParser.hasAnyEvidenceKey(content) { return content }
        return payload ?? content
    }

    private static func optionObjects(in container: [String: JsonValue]) -> [[String: JsonValue]] {
        let opts = objects(container["options"])
        return opts.isEmpty ? objects(container["items"]) : opts
    }

    private static func attachDecisionEvidence(
        to block: GenUiBlock, content: [String: JsonValue], blockId: String? = nil
    ) -> GenUiBlock {
        let normalizedKind = block.rawKind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let allowOptions = allowsOptions(for: normalizedKind)
        guard let container = resolveDecisionContainer(content: content, allowOptions: allowOptions) else { return block }
        let entries: [(id: String, claims: DecisionOptionClaims)]
        if !allowOptions {
            entries = []
        } else if block.options.contains(where: { !$0.claims.isEmpty }) {
            entries = block.options.map { ($0.id, $0.claims) }
        } else {
            var queuesByOptionId: [String: [DecisionOptionClaims]] = [:]
            for o in optionObjects(in: container) {
                if let rawId = string(o["id"]) {
                    let id = UnicodeWhiteSpace.trimmed(rawId)
                    if !id.isEmpty {
                        queuesByOptionId[id, default: []].append(DecisionEvidenceJsonParser.parseOptionClaims(from: o))
                    }
                }
            }
            entries = block.options.map { opt in
                if var queue = queuesByOptionId[opt.id], !queue.isEmpty {
                    let first = queue.removeFirst()
                    queuesByOptionId[opt.id] = queue
                    return (opt.id, first)
                }
                return (opt.id, opt.claims)
            }
        }
        let normalized = DecisionEvidenceValidator.normalizeStoredDecision(
            optionEntries: entries,
            blockClaims: DecisionEvidenceJsonParser.parseOptionClaims(from: container),
            rawEvidence: DecisionEvidenceJsonParser.parseCardEvidence(from: container)
        )
        let mergedOptions: [GenUiOption] = if !allowOptions {
            []
        } else {
            zip(block.options, normalized.options).map {
                GenUiOption(id: $0.id, title: $0.title, subtitle: $0.subtitle, selected: $0.selected, claims: $1.claims)
            }
        }
        return GenUiBlock(
            id: blockId ?? block.id, rawKind: block.rawKind, agentName: block.agentName, title: block.title,
            subtitle: block.subtitle, submitLabel: block.submitLabel, fields: block.fields,
            options: mergedOptions, progressItems: block.progressItems, columns: block.columns,
            rows: block.rows, plainTextFallback: block.plainTextFallback, isSubmitted: block.isSubmitted,
            blockClaims: normalized.blockClaims, decisionEvidence: normalized.evidence
        )
    }

    private static func messageSource(in value: JsonValue?) -> JsonValue? {
        if case .array? = value { return value }
        return value?.objectValue?["messages"]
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

    static func parseNode(_ obj: [String: JsonValue]) -> A2UiComponentNode? {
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

    static func toA2UiValue(_ value: JsonValue) -> A2UiValue {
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
