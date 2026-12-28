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
    public let isReplayed: Bool
    public var id: String { block.id }
    public var isSelectable: Bool { !isReplayed && block.rawKind == GenUiAllowedKind.choiceList.rawValue }

    public init(fenceIndex: Int, block: GenUiBlock, isReplayed: Bool = false) {
        self.fenceIndex = fenceIndex
        self.block = block
        self.isReplayed = isReplayed
    }

    public var canSubmitForm: Bool {
        !isReplayed && !block.isSubmitted && block.rawKind == GenUiAllowedKind.form.rawValue && block.submitLabel != nil
    }

    public func formMessage(values: [String: String]) -> String? {
        guard canSubmitForm else { return nil }
        let entries = block.fields.map { (values[$0.id] ?? $0.value).trimmingCharacters(in: .whitespacesAndNewlines) }
        guard entries.contains(where: { !$0.isEmpty }),
              !zip(block.fields, entries).contains(where: { $0.isRequired && $1.isEmpty }) else { return nil }
        return ([block.title] + zip(block.fields, entries).map { "\($0.label): \($1)" }).joined(separator: "\n")
    }

    public var canSubmitCard: Bool {
        guard !isReplayed, !block.isSubmitted, let card = block.card else { return false }
        return !A2UiCardDocument.elements(of: card).flatMap(\.buttons).isEmpty
    }

    public func selectableOption(id optionId: String) -> GenUiOption? {
        isSelectable ? block.options.first { $0.id == optionId } : nil
    }
}

public enum GenUiActivityMapper {
    public static let activityType = "genui"
    static let messageIdPrefix = "\(activityType):"
    static let rejectedContent: [String: JsonValue] = ["messages": .array([])]
    private static let rejectedKindPrefix = "a2ui_rejected:"

    static func isGenUi(_ type: String) -> Bool {
        type.utf8.map { (0x41...0x5A).contains($0) ? $0 + 0x20 : $0 } == Array(activityType.utf8)
    }

    static func verifiedBlockId(of content: [String: JsonValue], messageId: String) -> String? {
        guard content != rejectedContent, isWellFormed(content),
              let external = A2UiIdentity(text: messageBlockId(messageId)).value else { return nil }
        switch A2UiIdentity(content["blockId"]) {
        case .absent: return external
        case .exact(let id): return id
        case .null, .blank, .malformed: return nil
        }
    }

    static func blockId(ofMessage messageId: String) -> String? {
        A2UiIdentity(text: messageBlockId(messageId)).value
    }

    static func namesABlock(_ messageId: String) -> Bool {
        blockId(ofMessage: messageId) != nil
    }

    static func rejectedSurfaceContent(of content: [String: JsonValue], blockId: String) -> [String: JsonValue]? {
        let result = surfaceResult(
            of: content, blockId: blockId, submissionId: blockId, agentName: "", isSubmitted: false
        )
        guard case .rejected(_, _, let fallbackText)? = result?.outcome else { return nil }
        var kept = rejectedContent
        kept["title"] = string(content["title"]).map(JsonValue.string)
        kept["fallback"] = .string(string(content["fallback"]) ?? fallbackText)
        kept["status"] = string(content["status"]).map(JsonValue.string)
        return kept
    }

    private static func surfaceResult(
        of content: [String: JsonValue], blockId: String, submissionId: String?, agentName: String, isSubmitted: Bool, session: Bool = false
    ) -> (outcome: A2UiValidationResult, isReplayed: Bool)? {
        let read = A2UiSurfaceReader.read(content, blockId: blockId)
        if case .absent = read { return nil }
        guard case .ready(let surface, let replayed) = read, let submissionId,
              let result = validate(surface, submissionId: submissionId, agentName: agentName, isSubmitted: isSubmitted, session: session && !replayed)
        else {
            if let refused = refusal(of: content, blockId: blockId, agentName: agentName) {
                return (.valid(refused), false)
            }
            let unreadable = A2UiValidationResult.rejected(
                code: "invalid_surface", message: "Unreadable A2UI surface", fallbackText: "유효하지 않은 A2UI 블록입니다."
            )
            return (unreadable, false)
        }
        if case .rejected = result, let refused = refusal(of: content, blockId: blockId, agentName: agentName) {
            return (.valid(refused), replayed)
        }
        guard !replayed, case .valid(let flat) = result else { return (result, replayed) }
        if session && !flat.isSubmitted || flat.rawKind == GenUiBlock.textKind { return (result, false) }
        let labeled = A2UiSurfaceValidator.relabel(
            flat, title: string(content["title"]), submitLabel: string(content["submitLabel"])
        )
        return (labeled, false)
    }

    private static func refusal(of content: [String: JsonValue], blockId: String, agentName: String) -> GenUiBlock? {
        A2UiSurfaceReader.refusedSurface(content, blockId: blockId).map {
            A2UiSurfaceValidator.compiledCard($0, id: blockId, agentName: agentName)
        }
    }

    private static func messageBlockId(_ messageId: String) -> String {
        messageId.hasPrefix(messageIdPrefix) ? String(messageId.dropFirst(messageIdPrefix.count)) : messageId
    }

    private static func isWellFormed(_ content: [String: JsonValue]) -> Bool {
        A2UiSurfaceReader.isBounded(content) && isValidBotId(content["botId"])
    }

    static func isValidBotId(_ raw: JsonValue?) -> Bool {
        raw == nil || exactBotId(raw) != nil
    }

    static func exactBotId(_ raw: JsonValue?) -> String? {
        guard let text = raw?.stringValue, A2UiIdentity(text: text).value == text else { return nil }
        return text
    }

    public static func blocks(fromCoreGenuiBlocksJson json: String?, agentName: String) -> [CoreGenUiBlock] {
        guard let json, let entries = try? A2UiLosslessJson.storedEntries(in: json) else { return [] }
        let cores = entries.enumerated().compactMap { index, entry -> CoreGenUiBlock? in
            let topLevelA2Ui = entry.a2ui?.objectValue
            let presentation = string(entry.presentation)?.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasStandaloneA2Ui = !entry.hasObjectBlock
                && topLevelA2Ui != nil
                && !NaraInlineReportContract.isReportPresentation(presentation)
                && isCompiledSurface(topLevelA2Ui ?? [:])
            guard entry.hasObjectBlock || hasStandaloneA2Ui || entry.isMalformed else { return nil }
            let fenceIndex = number(entry.fenceIndex).flatMap { Int(exactly: $0) } ?? index
            let stored = entry.isMalformed ? nil : (entry.block?.objectValue ?? (hasStandaloneA2Ui ? topLevelA2Ui : nil))
            guard !entry.isMalformed, !entry.hasAmbiguousIdentity, !hasUnusableId(stored?["blockId"]) else {
                let id = rejectedId("\(fenceIndex):\(string(entry.blockId) ?? "")")
                let block = rejectedStoredBlock(id: id, code: "invalid_surface", content: stored, agentName: agentName)
                return CoreGenUiBlock(fenceIndex: fenceIndex, block: block)
            }
            let blockId: String
            switch A2UiIdentity(entry.blockId) {
            case .absent:
                blockId = "core-fence-\(fenceIndex)"
            case .exact(let id):
                blockId = id
            case .null, .blank, .malformed:
                let id = rejectedId("\(fenceIndex):\(string(entry.blockId) ?? "")")
                let block = rejectedStoredBlock(id: id, code: "invalid_block_id", content: stored, agentName: agentName)
                return CoreGenUiBlock(fenceIndex: fenceIndex, block: block)
            }
            guard entry.isAcceptable, var content = stored, isWellFormed(content) else {
                let block = rejectedStoredBlock(id: blockId, code: "invalid_surface", content: stored, agentName: agentName)
                return CoreGenUiBlock(fenceIndex: fenceIndex, block: block)
            }
            if string(content["kind"]) == GenUiBlock.fallbackSourceKind {
                return CoreGenUiBlock(fenceIndex: fenceIndex, block: textBlock(id: blockId, content: content, agentName: agentName), isReplayed: true)
            }
            if isCompiledSurface(content) {
                return compiledBlock(content, fenceIndex: fenceIndex, blockId: blockId, agentName: agentName)
            }
            if NaraInlineReportContract.isReportPresentation(presentation) {
                if NaraInlineReportParser.hasForbiddenReportContent(
                    topLevelKeys: entry.topLevelKeys,
                    block: content,
                    a2ui: entry.a2ui?.objectValue
                ) {
                    return nil
                }
                let fallback = NaraInlineReportParser.parseFallbackTable(block: content)
                let parsedReport = NaraInlineReportParser.parseReport(
                    presentation: presentation,
                    topLevelKeys: entry.topLevelKeys,
                    block: content,
                    a2ui: entry.a2ui?.objectValue
                )
                let fallbackText = NaraInlineReportParser.fallbackText(from: fallback)
                let reportBlock = GenUiBlock(
                    id: blockId,
                    rawKind: string(content["kind"])?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                        ? (string(content["kind"])?.trimmingCharacters(in: .whitespacesAndNewlines) ?? GenUiAllowedKind.table.rawValue)
                        : GenUiAllowedKind.table.rawValue,
                    agentName: agentName,
                    title: fallback.title,
                    columns: fallback.columns,
                    rows: fallback.rows,
                    plainTextFallback: fallbackText,
                    isSubmitted: true,
                    presentation: presentation,
                    inlineReport: parsedReport
                )
                return CoreGenUiBlock(fenceIndex: fenceIndex, block: reportBlock, isReplayed: true)
            }
            if isStoredChoice(content) { content = withoutSurface(content) }
            if isFlatForm(content, blockId: blockId) {
                guard let fields = agreedFields(in: content) else {
                    var prose = content
                    prose["fallback"] = [content["fallback"], content["title"]].compactMap { $0 }
                        .first { string($0).map { !UnicodeWhiteSpace.trimmed($0).isEmpty } ?? false }
                    let block = rejectedStoredBlock(id: blockId, code: "invalid_form_fields", content: prose, agentName: agentName)
                    return CoreGenUiBlock(fenceIndex: fenceIndex, block: block)
                }
                content = withFields(fields, in: content)
            }
            content["blockId"] = .string(blockId)
            let closed = content["status"] != nil && string(content["status"])?.lowercased() != "open"
            content["status"] = .string("submitted")
            let item = AgUiActivityItem(id: "\(activityType):\(blockId)", activityType: activityType, content: content, timestamp: 0)
            return mapped(item, agentName: agentName, isVerified: true)
                .map { CoreGenUiBlock(fenceIndex: fenceIndex, block: $0.block, isReplayed: $0.isReplayed || closed) }
        }
        func isRejected(_ core: CoreGenUiBlock) -> Bool { core.block.rawKind.hasPrefix(rejectedKindPrefix) }
        let usedFences = Set(cores.filter { !isRejected($0) }.map(\.fenceIndex))
        return cores.filter { !isRejected($0) || !usedFences.contains($0.fenceIndex) }
    }

    private static func textBlock(id: String, content: [String: JsonValue], agentName: String) -> GenUiBlock {
        let text = string(content["text"]) ?? string(content["fallback"]) ?? "카드를 불러오지 못했어요"
        return GenUiBlock(
            id: id, rawKind: GenUiBlock.textKind, agentName: agentName, title: "", plainTextFallback: text, isSubmitted: true
        )
    }

    private static func isCompiledSurface(_ content: [String: JsonValue]) -> Bool {
        content["kind"] == nil && content["components"] != nil && string(content["catalogId"]) == A2UiSpec.catalogId
    }

    private static func compiledBlock(
        _ content: [String: JsonValue], fenceIndex: Int, blockId: String, agentName: String
    ) -> CoreGenUiBlock {
        guard case .ready(let surface, let replayed) = A2UiSurfaceReader.read(content, blockId: blockId) else {
            let block = refusal(of: content, blockId: blockId, agentName: agentName)
                ?? rejectedStoredBlock(id: blockId, code: "invalid_surface", content: content, agentName: agentName)
            return CoreGenUiBlock(fenceIndex: fenceIndex, block: block)
        }
        let bound = A2UiSurface(
            surfaceId: blockId, root: surface.root, components: surface.components, dataModel: surface.dataModel
        )
        let block = A2UiSurfaceValidator.compiledCard(bound, id: blockId, agentName: agentName)
        let closed = content["status"] != nil && string(content["status"])?.lowercased() != "open"
        return CoreGenUiBlock(fenceIndex: fenceIndex, block: block, isReplayed: replayed || closed)
    }

    private static func rejectedStoredBlock(
        id: String, code: String, content: [String: JsonValue]?, agentName: String, isSubmitted: Bool = true
    ) -> GenUiBlock {
        GenUiBlock(
            id: id,
            rawKind: rejectedKindPrefix + code,
            agentName: agentName,
            title: string(content?["title"]) ?? "",
            plainTextFallback: string(content?["fallback"]) ?? "유효하지 않은 A2UI 블록입니다.",
            isSubmitted: isSubmitted
        )
    }

    private static func hasUnusableId(_ declared: JsonValue?) -> Bool {
        switch A2UiIdentity(declared) {
        case .null, .blank, .malformed: return true
        case .absent, .exact: return false
        }
    }

    public static func storedBlocks(
        inSessionDetail data: Data
    ) -> (sources: [String?], focusedSources: [String?], envelope: Data)? {
        try? A2UiLosslessJson.sessionBlocks(in: data)
    }

    private static func isStoredChoice(_ block: [String: JsonValue]) -> Bool {
        guard A2UiIdentity(block["kind"]).value?.lowercased() == GenUiAllowedKind.choiceList.rawValue else { return false }
        let nested = block["content"]?.objectValue
        let containers = [nested?["payload"]?.objectValue, nested, block["payload"]?.objectValue, block]
        return containers.compactMap { $0 }.contains {
            $0["options"]?.arrayValue != nil || $0["items"]?.arrayValue != nil
        }
    }

    private static func isFlatForm(_ block: [String: JsonValue], blockId: String) -> Bool {
        let kind = string(block["kind"])?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard kind == GenUiAllowedKind.form.rawValue else { return false }
        if case .absent = A2UiSurfaceReader.read(block, blockId: blockId) { return true }
        return false
    }

    static func hasReadableFields(_ block: [String: JsonValue], blockId: String) -> Bool {
        !isFlatForm(block, blockId: blockId) || agreedFields(in: block) != nil
    }

    private static func agreedFields(in block: [String: JsonValue]) -> JsonValue? {
        let nested = block["content"]?.objectValue
        let containers = [block, block["payload"]?.objectValue, nested, nested?["payload"]?.objectValue]
        let declared = containers.compactMap { $0?["fields"] }.filter { $0 != .null && $0 != .array([]) }
        guard let first = declared.first, declared.allSatisfy({ $0 == first }), let fields = first.arrayValue else { return nil }
        let isReadable = fields.allSatisfy {
            string($0.objectValue?["id"]) != nil && string($0.objectValue?["label"]) != nil
        }
        return isReadable ? first : nil
    }

    private static func withFields(_ fields: JsonValue, in block: [String: JsonValue]) -> [String: JsonValue] {
        var result = block
        if var nested = block["content"]?.objectValue {
            nested["fields"] = fields
            result["content"] = .object(nested)
        } else {
            result["fields"] = fields
        }
        return result
    }

    static func withoutSurface(_ block: [String: JsonValue]) -> [String: JsonValue] {
        let removedKeys = A2UiSurfaceReader.operationNames.union(["a2ui", "components", "messages"])
        var result = block.filter { !removedKeys.contains($0.key) }
        switch block["content"] {
        case .array?:
            result["content"] = nil
        case .object(let nested)?:
            result["content"] = .object(nested.filter { !removedKeys.contains($0.key) })
        default:
            break
        }
        return result
    }

    private static func rejectedId(_ raw: String) -> String {
        let digest = raw.utf8.reduce(UInt64(0xCBF2_9CE4_8422_2325)) { ($0 ^ UInt64($1)) &* 0x100_0000_01B3 }
        return "rejected-" + String(digest, radix: 16)
    }

    public static func block(from item: AgUiActivityItem, agentName: String) -> GenUiBlock? {
        mapped(item, agentName: agentName, isVerified: false)?.block
    }

    private static func mapped(
        _ item: AgUiActivityItem, agentName: String, isVerified: Bool
    ) -> (block: GenUiBlock, isReplayed: Bool)? {
        guard isGenUi(item.activityType) else { return nil }
        let c = item.content
        let messageBlockId = Self.messageBlockId(item.id)
        let rawBlockId = string(c["blockId"]) ?? messageBlockId
        let hasBoundedId = A2UiIdentity.fits(rawBlockId)
        let blockId = hasBoundedId ? rawBlockId : rejectedId(rawBlockId)
        let isSubmitted = string(c["status"]) == "submitted"
        let rawKind = string(c["kind"]) ?? ""
        let kind = rawKind.isEmpty || (hasBoundedId && A2UiIdentity.fits(rawKind)) ? rawKind : "unsupported"

        let submissionId = item.boundBlockId ?? exactSubmissionId(declared: c["blockId"], messageBlockId: messageBlockId)
        let safeId = submissionId ?? rejectedId(rawBlockId)
        guard !item.isRejected, isVerified || isWellFormed(c) else {
            let rejected = rejectedStoredBlock(
                id: safeId, code: "invalid_surface", content: c, agentName: agentName, isSubmitted: isSubmitted
            )
            return (rejected, false)
        }
        if let result = surfaceResult(
            of: c, blockId: safeId, submissionId: submissionId, agentName: agentName, isSubmitted: isSubmitted, session: isVerified
        ) {
            switch result.outcome {
            case .rejected(let code, _, let fallbackText):
                let rejected = GenUiBlock(
                    id: safeId,
                    rawKind: rejectedKindPrefix + code,
                    agentName: agentName,
                    title: string(c["title"]) ?? "",
                    plainTextFallback: string(c["fallback"]) ?? fallbackText,
                    isSubmitted: isSubmitted
                )
                return (rejected, result.isReplayed)
            case .valid(let validatedBlock):
                return (attachDecisionEvidence(to: validatedBlock, content: c), result.isReplayed)
            }
        }

        guard !kind.isEmpty else { return nil }
        guard !hasBoundedId || (submissionId != nil && !hasUnusableId(c["blockId"])) else {
            let rejected = rejectedStoredBlock(
                id: safeId, code: "invalid_surface", content: c, agentName: agentName, isSubmitted: isSubmitted
            )
            return (rejected, false)
        }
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
            id: submissionId ?? blockId,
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
        return (attachDecisionEvidence(to: baseBlock, content: c), false)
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

    private static func attachDecisionEvidence(to block: GenUiBlock, content: [String: JsonValue]) -> GenUiBlock {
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
            id: block.id, rawKind: block.rawKind, agentName: block.agentName, title: block.title,
            subtitle: block.subtitle, submitLabel: block.submitLabel, fields: block.fields,
            options: mergedOptions, progressItems: block.progressItems, columns: block.columns,
            rows: block.rows, plainTextFallback: block.plainTextFallback, isSubmitted: block.isSubmitted,
            blockClaims: normalized.blockClaims, decisionEvidence: normalized.evidence, card: block.card
        )
    }

    private static func exactSubmissionId(declared: JsonValue?, messageBlockId: String) -> String? {
        switch A2UiIdentity(declared) {
        case .absent, .null: return A2UiIdentity(text: messageBlockId).value
        case .exact(let id): return id
        case .blank, .malformed: return nil
        }
    }

    private static func validate(
        _ surface: A2UiSurface, submissionId: String, agentName: String, isSubmitted: Bool, session: Bool
    ) -> A2UiValidationResult? {
        let submittable = A2UiSurface(
            surfaceId: submissionId,
            root: surface.root,
            kindHint: surface.kindHint,
            components: surface.components,
            dataModel: surface.dataModel
        )
        let result = A2UiSurfaceValidator.validate(submittable, agentName: agentName, isSubmitted: isSubmitted, session: session)
        if case .valid(let block) = result, let declared = surface.kindHint, declared != block.rawKind {
            guard declared == GenUiAllowedKind.choiceList.rawValue,
                  block.card != nil || block.rawKind == GenUiBlock.textKind else { return nil }
        }
        return result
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
