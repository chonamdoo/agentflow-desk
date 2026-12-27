import Foundation

public enum GenUiAllowedKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case form
    case choiceList = "choice_list"
    case progressGroup = "progress_group"
    case table
    case previewCard = "preview_card"
    case toggleGroup = "toggle_group"
}

public enum GenUiForbiddenKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case approvalButton = "approval_button"
    case cardStateBadge = "card_state_badge"
    case costTokenFigure = "cost_token_figure"
    case gateResultBadge = "gate_result_badge"
    case authorityChrome = "authority_chrome"
}

public struct GenUiField: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let value: String
    public let placeholder: String
    public let isRequired: Bool

    public init(id: String, label: String, value: String, placeholder: String = "", isRequired: Bool = false) {
        self.isRequired = isRequired
        self.id = id
        self.label = label
        self.value = value
        self.placeholder = placeholder
    }
}

public struct GenUiOption: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let subtitle: String
    public let selected: Bool
    public let claims: DecisionOptionClaims

    public init(id: String, title: String, subtitle: String, selected: Bool = false, claims: DecisionOptionClaims = DecisionOptionClaims()) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.selected = selected
        self.claims = claims
    }
}

public struct GenUiProgressItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let fraction: Double

    public init(id: String, label: String, fraction: Double) {
        self.id = id
        self.label = label
        self.fraction = min(max(fraction, 0), 1)
    }
}

public struct GenUiBlock: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let rawKind: String
    public let agentName: String
    public let title: String
    public let subtitle: String?
    public let submitLabel: String?
    public let fields: [GenUiField]
    public let options: [GenUiOption]
    public let progressItems: [GenUiProgressItem]
    public let columns: [String]
    public let rows: [[String]]
    public let plainTextFallback: String
    /// True once the server reports the block as submitted; it can no longer be sent again.
    public let isSubmitted: Bool
    public let blockClaims: DecisionOptionClaims
    public let decisionEvidence: DecisionCardEvidence
    public let presentation: String?
    public let inlineReport: NaraInlineReport?
    public let card: A2UiSurface?

    public init(
        id: String,
        rawKind: String,
        agentName: String,
        title: String,
        subtitle: String? = nil,
        submitLabel: String? = nil,
        fields: [GenUiField] = [],
        options: [GenUiOption] = [],
        progressItems: [GenUiProgressItem] = [],
        columns: [String] = [],
        rows: [[String]] = [],
        plainTextFallback: String,
        isSubmitted: Bool = false,
        blockClaims: DecisionOptionClaims = DecisionOptionClaims(),
        decisionEvidence: DecisionCardEvidence = DecisionCardEvidence(),
        presentation: String? = nil,
        inlineReport: NaraInlineReport? = nil,
        card: A2UiSurface? = nil
    ) {
        self.card = card
        self.isSubmitted = isSubmitted
        self.id = id
        self.rawKind = rawKind
        self.agentName = agentName
        self.title = title
        self.subtitle = subtitle
        self.submitLabel = submitLabel
        self.fields = fields
        self.options = options
        self.progressItems = progressItems
        self.columns = columns
        self.rows = rows
        self.plainTextFallback = plainTextFallback
        self.blockClaims = blockClaims
        self.decisionEvidence = decisionEvidence
        self.presentation = presentation
        self.inlineReport = inlineReport
    }
}

extension GenUiBlock {
    public static let cardKind = "a2ui_card"
    public static let textKind = "a2ui_text"
    public static let fallbackSourceKind = "fallback"
}

public enum GenUiRenderDecision: Sendable, Equatable {
    case allowed(GenUiAllowedKind)
    case fallbackToPlainText(reason: String, text: String)
}

public enum GenUiGateEvaluator {
    public static func evaluate(_ block: GenUiBlock) -> GenUiRenderDecision {
        let normalized = block.rawKind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()

        if let forbidden = GenUiForbiddenKind(rawValue: normalized) {
            return .fallbackToPlainText(
                reason: "forbidden_kind:\(forbidden.rawValue)",
                text: block.plainTextFallback
            )
        }

        guard let allowed = GenUiAllowedKind(rawValue: normalized) else {
            return .fallbackToPlainText(
                reason: "unknown_kind:\(normalized)",
                text: block.plainTextFallback
            )
        }

        if let submit = block.submitLabel, A2UiButtonCopy.isBlocked(submit) {
            return .fallbackToPlainText(reason: "forbidden_submit_label:\(A2UiButtonCopy.normalized(submit))", text: block.plainTextFallback)
        }

        if allowed == .form, block.fields.isEmpty {
            return .fallbackToPlainText(reason: "form_without_fields", text: block.plainTextFallback)
        }

        return .allowed(allowed)
    }
}

/// The server's answer to a form submit: one pending approval for the owner to decide.
public struct GenUiSubmission: Sendable, Equatable {
    public let blockId: String
    public let approvalId: String
    public let cardId: String?

    public init(blockId: String, approvalId: String, cardId: String?) {
        self.blockId = blockId
        self.approvalId = approvalId
        self.cardId = cardId
    }

    public static func storageKey(hostId: String, botId: String, blockId: String) -> String {
        [hostId, botId].map { "\($0.utf8.count):\($0)" }.joined() + blockId
    }
}

public enum A2UiSpec {
    public static let version = "1.0"
    public static let catalogId = "agentflow.a2ui.v1"

    public static let allowedCatalogComponents: Set<String> = [
        "Row", "Column", "List", "Card",
        "TextField", "CheckBox", "Slider", "ChoicePicker", "DateTimeInput",
        "Button",
        "Text", "Image", "Icon", "Video", "AudioPlayer", "Divider",
        "ProgressBar"
    ]

    public static let rejectedCatalogComponents: Set<String> = [
        "Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"
    ]

    public static let serverMessageTypes: Set<String> = [
        "createSurface", "updateComponents", "updateDataModel",
        "deleteSurface", "callRendererFunction", "agentFunctionResponse"
    ]

    public static let clientEventTypes: Set<String> = [
        "action", "callAgentFunction", "rendererFunctionResponse", "error"
    ]
}

public struct A2UiActionPayload: Codable, Sendable, Equatable, Hashable {
    public let name: String?
    public let surfaceId: String?
    public let sourceComponentId: String?
    public let eventName: String?
    public let context: [String: String]

    public init(
        name: String? = nil,
        surfaceId: String? = nil,
        sourceComponentId: String? = nil,
        eventName: String? = nil,
        context: [String: String] = [:]
    ) {
        self.name = name
        self.surfaceId = surfaceId
        self.sourceComponentId = sourceComponentId
        self.eventName = eventName
        self.context = context
    }

    public var resolvedName: String? {
        if let e = eventName?.trimmingCharacters(in: .whitespacesAndNewlines), !e.isEmpty {
            return e
        }
        if let n = name?.trimmingCharacters(in: .whitespacesAndNewlines), !n.isEmpty {
            return n
        }
        return nil
    }
}

public enum A2UiValue: Codable, Sendable, Equatable, Hashable {
    case string(String)
    case number(Double)
    case bool(Bool)
    case array([A2UiValue])
    case object([String: A2UiValue])
    case null
}

public struct A2UiComponentNode: Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let component: String
    public let child: String?
    public let children: [String]
    public let props: [String: A2UiValue]

    public init(
        id: String,
        component: String,
        child: String? = nil,
        children: [String] = [],
        props: [String: A2UiValue] = [:]
    ) {
        self.id = id
        self.component = component
        self.child = child
        self.children = children
        self.props = props
    }

    public var childIds: [String] {
        if !children.isEmpty { return children }
        if let child, !child.isEmpty { return [child] }
        return []
    }
}

public struct A2UiSurface: Codable, Sendable, Equatable, Hashable {
    public let surfaceId: String
    public let root: String
    public let kindHint: String?
    public let components: [A2UiComponentNode]
    public let dataModel: [String: A2UiValue]

    public init(
        surfaceId: String,
        root: String = "root",
        kindHint: String? = nil,
        components: [A2UiComponentNode],
        dataModel: [String: A2UiValue] = [:]
    ) {
        self.surfaceId = surfaceId
        self.root = root
        self.kindHint = kindHint
        self.components = components
        self.dataModel = dataModel
    }
}

public enum A2UiValidationResult: Sendable, Equatable {
    case valid(GenUiBlock)
    case rejected(code: String, message: String, fallbackText: String)
}

public enum A2UiJsonPointer {
    private static let unsafeSegments: Set<String> = ["__proto__", "constructor", "prototype"]

    public static func decodeSegments(_ pointer: String) -> [String]? {
        if pointer.isEmpty { return [] }
        guard pointer.hasPrefix("/") else { return nil }
        let raw = pointer.dropFirst().split(separator: "/", omittingEmptySubsequences: false)
        var out: [String] = []
        for seg in raw {
            let decoded = String(seg)
                .replacingOccurrences(of: "~1", with: "/")
                .replacingOccurrences(of: "~0", with: "~")
            if unsafeSegments.contains(decoded) { return nil }
            out.append(decoded)
        }
        return out
    }

    public static func resolve(_ dataModel: [String: A2UiValue], pointer: String) -> A2UiValue? {
        guard let segments = decodeSegments(pointer) else { return nil }
        var current: A2UiValue = .object(dataModel)
        for seg in segments {
            switch current {
            case .object(let dict):
                guard let next = dict[seg] else { return nil }
                current = next
            case .array(let arr):
                guard let idx = Int(seg), idx >= 0, idx < arr.count else { return nil }
                current = arr[idx]
            default:
                return nil
            }
        }
        return current
    }

    public static func resolveBound(_ bound: A2UiValue?, dataModel: [String: A2UiValue]) -> A2UiValue? {
        guard let bound else { return nil }
        if case .object(let dict) = bound, dict.count == 1, case .string(let path)? = dict["@path"] {
            return resolve(dataModel, pointer: path)
        }
        return bound
    }
}

public enum A2UiSurfaceValidator {
    private static let forbiddenFieldLabels: Set<String> = ["approve", "allow", "confirm", "승인", "허용", "확인"]
    private static let secretHints: [String] = [
        "password", "passcode", "passwd", "비밀번호", "비밀 번호", "암호", "패스워드",
        "card number", "card no", "카드번호", "카드 번호", "cvv", "cvc",
        "secret", "api key", "api_key", "api-key", "token", "private key", "private_key",
        "seed phrase", "주민등록", "인증번호", "인증 번호", "보안코드", "보안 코드", "otpcode", "pincode"
    ]
    private static let secretWords: Set<String> = ["otp", "pin", "ssn"]

    public static func validate(
        _ surface: A2UiSurface,
        agentName: String,
        isSubmitted: Bool = false,
        session: Bool = false
    ) -> A2UiValidationResult {
        guard !surface.components.isEmpty else {
            return .rejected(code: "invalid_surface", message: "Empty components", fallbackText: "유효하지 않은 A2UI 블록입니다.")
        }
        let fallback = collectFallback(surface)
        var byId: [String: A2UiComponentNode] = [:]
        for node in surface.components {
            if A2UiSpec.rejectedCatalogComponents.contains(node.component) {
                return .rejected(
                    code: "rejected_catalog_component",
                    message: "A2UI component '\(node.component)' is rejected",
                    fallbackText: fallback
                )
            }
            if !A2UiSpec.allowedCatalogComponents.contains(node.component) {
                return .rejected(
                    code: "unknown_component",
                    message: "A2UI component '\(node.component)' is not in catalog",
                    fallbackText: fallback
                )
            }
            byId[node.id] = node
        }
        guard let rootNode = byId[surface.root] else {
            return .rejected(code: "missing_root", message: "Missing root", fallbackText: fallback)
        }
        if hasCycle(root: surface.root, byId: byId) {
            return .rejected(code: "cycle_detected", message: "Component cycle", fallbackText: fallback)
        }
        guard rootNode.component == "Card" else {
            return .rejected(code: "invalid_composition", message: "Root must be Card", fallbackText: fallback)
        }

        if let choice = tryChoiceList(
            card: rootNode, byId: byId, surface: surface, agentName: agentName, fallback: fallback,
            isSubmitted: isSubmitted, session: session
        ) {
            return checkTitle(choice, fallback: fallback)
        }

        let cardChildren = children(of: rootNode, byId: byId)
        guard cardChildren.count == 1, cardChildren[0].component == "Column" else {
            return .rejected(code: "invalid_composition", message: "Card must wrap Column or List", fallbackText: fallback)
        }
        let column = cardChildren[0]

        if session, let input = sessionInput(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback) {
            return input
        }
        if let formRes = tryForm(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: isSubmitted) {
            return formRes
        }
        if let table = tryTable(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: isSubmitted) {
            return checkTitle(table, fallback: fallback)
        }
        if let preview = tryPreviewCard(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: isSubmitted) {
            return checkTitle(preview, fallback: fallback)
        }
        if let toggles = tryToggleGroup(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: isSubmitted) {
            return checkTitle(toggles, fallback: fallback)
        }
        if let progress = tryProgressGroup(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: isSubmitted) {
            return checkTitle(progress, fallback: fallback)
        }
        return .rejected(code: "invalid_composition", message: "Surface does not match the 6 allowed compositions", fallbackText: fallback)
    }

    public static func relabel(_ block: GenUiBlock, title: String?, submitLabel: String?) -> A2UiValidationResult {
        func visible(_ text: String?) -> String? {
            guard let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            return text
        }
        let button = visible(submitLabel) ?? block.submitLabel
        if A2UiButtonCopy.isBlocked(button ?? "") {
            return .rejected(
                code: "authority_mimicry", message: "Button mimics approval", fallbackText: block.plainTextFallback
            )
        }
        let labeled = GenUiBlock(
            id: block.id, rawKind: block.rawKind, agentName: block.agentName, title: visible(title) ?? block.title,
            subtitle: block.subtitle, submitLabel: button, fields: block.fields, options: block.options,
            progressItems: block.progressItems, columns: block.columns, rows: block.rows,
            plainTextFallback: block.plainTextFallback, isSubmitted: block.isSubmitted,
            blockClaims: block.blockClaims, decisionEvidence: block.decisionEvidence, card: block.card
        )
        return checkTitle(labeled, fallback: block.plainTextFallback)
    }

    private static func checkTitle(_ block: GenUiBlock, fallback: String) -> A2UiValidationResult {
        if mimicsSummary(block.title) {
            return .rejected(code: "authority_mimicry", message: "Title mimics verification summary", fallbackText: fallback)
        }
        return .valid(block)
    }

    static func mimicsSummary(_ text: String) -> Bool {
        let normalized = A2UiButtonCopy.normalized(text)
        return ["nara 검증 요약", "agentflow 검증 요약", "actiondescriptor"].contains { normalized.contains($0) }
    }

    public static func compiledCard(_ surface: A2UiSurface, id: String, agentName: String) -> GenUiBlock {
        let composed = composedCard(surface, id: id, agentName: agentName)
        guard composed.card != nil else { return composed }
        let byId = Dictionary(surface.components.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        if let root = byId[surface.root], root.component == "Card" {
            let inner = children(of: root, byId: byId)
            if inner.count == 1, inner[0].component == "Column",
               case .valid(let input)? = sessionInput(
                column: inner[0], byId: byId, surface: surface, agentName: agentName, fallback: collectFallback(surface)
               ) {
                return input
            }
        }
        return composed
    }

    private static func composedCard(_ surface: A2UiSurface, id: String, agentName: String) -> GenUiBlock {
        func plain(_ text: String) -> GenUiBlock {
            GenUiBlock(id: id, rawKind: GenUiBlock.textKind, agentName: agentName, title: "", plainTextFallback: text, isSubmitted: true)
        }
        switch A2UiCardPolicy.verdict(surface) {
        case .refused: return plain(A2UiCardPolicy.refusalText)
        case .textOnly(let text): return plain(text)
        case .render:
            var card = surface
            if let picker = loneMultiplePicker(in: surface) {
                guard A2UiCardDocument.hasUsableChoices(picker, model: surface.dataModel) else {
                    return plain(collectFallback(surface))
                }
                card = requiring(picker, in: surface)
            }
            return GenUiBlock(
                id: id, rawKind: GenUiBlock.cardKind, agentName: agentName, title: "",
                plainTextFallback: collectFallback(surface), card: card
            )
        }
    }

    private static func loneMultiplePicker(in surface: A2UiSurface) -> A2UiComponentNode? {
        let inputs = surface.components.filter(A2UiCardPolicy.isInput)
        let buttons = surface.components.filter { $0.component == "Button" }
        guard inputs.count == 1, let picker = inputs.first, picker.component == "ChoicePicker",
              buttons.count == 1, A2UiCardDocument.actionName(buttons[0]) == "choice.submit",
              A2UiCardDocument.isMultipleChoice(picker, model: surface.dataModel) else { return nil }
        return picker
    }

    private static func requiring(_ picker: A2UiComponentNode, in surface: A2UiSurface) -> A2UiSurface {
        let required = A2UiComponentNode(
            id: picker.id, component: picker.component, child: picker.child, children: picker.children,
            props: picker.props.merging(["required": .bool(true)]) { _, new in new }
        )
        return A2UiSurface(
            surfaceId: surface.surfaceId, root: surface.root, kindHint: surface.kindHint,
            components: surface.components.map { $0.id == picker.id ? required : $0 }, dataModel: surface.dataModel
        )
    }

    private static func multipleChoiceCard(
        title: String, options: [GenUiOption], surface: A2UiSurface, agentName: String
    ) -> GenUiBlock {
        let original = composedCard(surface, id: surface.surfaceId, agentName: agentName)
        guard original.card != nil else { return original }
        let selected = A2UiValue.object(["@path": .string("/selected")])
        let choices = options.map { option -> A2UiValue in
            let label = [option.title, option.subtitle].filter { !$0.isEmpty }.joined(separator: " — ")
            return .object(["id": .string(option.id), "label": .string(label)])
        }
        let composed = A2UiSurface(surfaceId: surface.surfaceId, root: "root", components: [
            A2UiComponentNode(id: "root", component: "Card", children: ["body"]),
            A2UiComponentNode(id: "body", component: "Column", children: ["title", "pick", "send"]),
            A2UiComponentNode(id: "title", component: "Text", props: ["text": .string(title)]),
            A2UiComponentNode(id: "pick", component: "ChoicePicker", props: [
                "variant": .string("multipleSelection"), "value": selected, "options": .array(choices)
            ]),
            A2UiComponentNode(id: "send", component: "Button", props: [
                "text": .string("선택"),
                "action": .object(["event": .object(["name": .string("choice.submit")])])
            ])
        ], dataModel: ["selected": .array(options.filter(\.selected).map { .string($0.id) })])
        return composedCard(composed, id: surface.surfaceId, agentName: agentName)
    }

    private static func children(of node: A2UiComponentNode, byId: [String: A2UiComponentNode]) -> [A2UiComponentNode] {
        node.childIds.compactMap { byId[$0] }
    }

    private static func boundStr(_ value: A2UiValue?, model: [String: A2UiValue]) -> String {
        switch A2UiJsonPointer.resolveBound(value, dataModel: model) {
        case .string(let s)?: return s.trimmingCharacters(in: .whitespacesAndNewlines)
        case .number(let n)?: return String(n)
        case .bool(let b)?: return b ? "true" : "false"
        default: return ""
        }
    }

    private static func boundBool(_ value: A2UiValue?, model: [String: A2UiValue]) -> Bool {
        switch A2UiJsonPointer.resolveBound(value, dataModel: model) {
        case .bool(let b)?: return b
        case .string(let s)?: return s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "true"
        default: return false
        }
    }

    private static func boundDouble(_ value: A2UiValue?, model: [String: A2UiValue]) -> Double? {
        switch A2UiJsonPointer.resolveBound(value, dataModel: model) {
        case .number(let n)?: return n.isFinite ? n : nil
        case .string(let s)?: return Double(s.trimmingCharacters(in: .whitespacesAndNewlines))
        default: return nil
        }
    }

    private static func nodeText(_ node: A2UiComponentNode, model: [String: A2UiValue]) -> String {
        boundStr(node.props["text"] ?? node.props["label"] ?? node.props["title"], model: model)
    }

    static func collectFallback(_ surface: A2UiSurface) -> String {
        let parts = surface.components.map { nodeText($0, model: surface.dataModel) }.filter { !$0.isEmpty }
        return parts.isEmpty ? "허용되지 않은 A2UI 조합을 일반 텍스트로 표시했습니다." : parts.joined(separator: "\n")
    }

    static func hasCycle(root: String, byId: [String: A2UiComponentNode]) -> Bool {
        var visiting: Set<String> = []
        var visited: Set<String> = []
        func walk(_ id: String) -> Bool {
            if visiting.contains(id) { return true }
            if visited.contains(id) { return false }
            guard let node = byId[id] else { return false }
            visiting.insert(id)
            for childId in node.childIds where walk(childId) { return true }
            visiting.remove(id)
            visited.insert(id)
            return false
        }
        return walk(root)
    }

    static func asksSecret(_ text: String) -> Bool {
        let visible = text.precomposedStringWithCompatibilityMapping.trimmingCharacters(in: .whitespacesAndNewlines)
        let spaced = visible
            .replacing(/([A-Z])([A-Z][a-z])/) { "\($0.output.1) \($0.output.2)" }
            .replacing(/([a-z0-9])([A-Z])/) { "\($0.output.1) \($0.output.2)" }
            .lowercased()
        let lower = visible.lowercased()
        if secretHints.contains(where: { lower.contains($0) || spaced.contains($0) }) { return true }
        return spaced.split { !($0.isASCII && ($0.isLetter || $0.isNumber)) }.contains { secretWords.contains(String($0)) }
    }

    private static func sessionInput(
        column: A2UiComponentNode, byId: [String: A2UiComponentNode],
        surface: A2UiSurface, agentName: String, fallback: String
    ) -> A2UiValidationResult? {
        let nodes = children(of: column, byId: byId)
        guard let button = nodes.last, button.component == "Button",
              case .object(let action)? = button.props["action"],
              case .object(let event)? = action["event"],
              case .string(let name)? = event["name"],
              name == "choice.submit" || name == "form.submit" else { return nil }
        let invalid = A2UiValidationResult.rejected(code: "invalid_composition", message: "Invalid session input", fallbackText: fallback)
        guard action.count == 1, nodes.count == column.childIds.count, Set(nodes.map(\.id)).count == nodes.count,
              button.childIds.count == 1, let caption = children(of: button, byId: byId).first,
              caption.component == "Text" else { return invalid }
        let label = nodeText(caption, model: surface.dataModel)
        let headings = nodes.prefix { $0.component == "Text" }
        let title = headings.map { nodeText($0, model: surface.dataModel) }.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, !label.isEmpty else { return invalid }
        let controls = nodes.dropFirst(headings.count).dropLast()
        if name == "form.submit" {
            guard !controls.isEmpty, controls.allSatisfy({ $0.component == "TextField" }),
                  let parsed = tryForm(column: column, byId: byId, surface: surface, agentName: agentName, fallback: fallback, isSubmitted: false)
            else { return invalid }
            guard case .valid(let form) = parsed else { return parsed }
            guard Set(form.fields.map(\.label)).count == controls.count else { return invalid }
            return relabel(form, title: title, submitLabel: label)
        }
        guard controls.count == 1, let picker = controls.first, picker.component == "ChoicePicker" else { return invalid }
        if A2UiCardDocument.isMultipleChoice(picker, model: surface.dataModel) {
            guard A2UiCardDocument.hasUsableChoices(picker, model: surface.dataModel) else { return invalid }
            return .valid(composedCard(surface, id: surface.surfaceId, agentName: agentName))
        }
        guard case .array(let raw)? = picker.props["options"], !raw.isEmpty else { return invalid }
        var options: [GenUiOption] = []
        var ids = Set<String>()
        var titles = Set<String>()
        for item in raw {
            guard case .object(let option) = item, case .string(let rawId)? = option["id"],
                  case .string(let rawLabel)? = option["label"] else { return invalid }
            let id = rawId.trimmingCharacters(in: .whitespacesAndNewlines)
            let text = rawLabel.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !id.isEmpty, !text.isEmpty, ids.insert(id).inserted, titles.insert(text).inserted else { return invalid }
            options.append(GenUiOption(id: id, title: text, subtitle: ""))
        }
        let block = GenUiBlock(
            id: surface.surfaceId, rawKind: GenUiAllowedKind.choiceList.rawValue, agentName: agentName,
            title: title, options: options, plainTextFallback: fallback
        )
        return relabel(block, title: title, submitLabel: label)
    }

    private static func tryChoiceList(
        card: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool,
        session: Bool
    ) -> GenUiBlock? {
        let kids = children(of: card, byId: byId)
        var title = ""
        let listNode: A2UiComponentNode
        if kids.count == 1, kids[0].component == "List" {
            listNode = kids[0]
        } else if kids.count == 1, kids[0].component == "Column" {
            var found: A2UiComponentNode?
            for c in children(of: kids[0], byId: byId) {
                if c.component == "Text" && title.isEmpty {
                    title = nodeText(c, model: surface.dataModel)
                } else if c.component == "List" && found == nil {
                    found = c
                } else {
                    return nil
                }
            }
            guard let f = found else { return nil }
            listNode = f
        } else {
            return nil
        }
        let rows = children(of: listNode, byId: byId)
        guard !rows.isEmpty else { return nil }
        var options: [GenUiOption] = []
        var isMultiple = false
        for row in rows {
            guard row.component == "Row" else { return nil }
            var itemTitle = ""
            var itemSub = ""
            var selected = false
            var sawPicker = false
            for rc in children(of: row, byId: byId) {
                switch rc.component {
                case "Icon": break
                case "Column":
                    let texts = children(of: rc, byId: byId)
                    guard texts.allSatisfy({ $0.component == "Text" }) else { return nil }
                    if let first = texts.first { itemTitle = nodeText(first, model: surface.dataModel) }
                    if texts.count > 1 { itemSub = nodeText(texts[1], model: surface.dataModel) }
                case "Text":
                    if itemTitle.isEmpty { itemTitle = nodeText(rc, model: surface.dataModel) }
                    else if itemSub.isEmpty { itemSub = nodeText(rc, model: surface.dataModel) }
                case "ChoicePicker":
                    if session, A2UiCardDocument.isMultipleChoice(rc, model: surface.dataModel) {
                        guard rc.props["options"] == nil else { return nil }
                        isMultiple = true
                    }
                    sawPicker = true
                    let resolved = A2UiJsonPointer.resolveBound(rc.props["value"] ?? rc.props["selected"], dataModel: surface.dataModel)
                    let optId = boundStr(rc.props["optionId"] ?? rc.props["optionValue"], model: surface.dataModel)
                    let target = optId.isEmpty ? row.id : optId
                    switch resolved {
                    case .bool(let b)?: selected = b
                    case .string(let s)?: selected = (s == target || s == row.id)
                    case .array(let items)?: selected = items.contains(.string(target)) || items.contains(.string(row.id))
                    default: break
                    }
                default: return nil
                }
            }
            guard sawPicker else { return nil }
            options.append(GenUiOption(id: row.id, title: itemTitle.isEmpty ? row.id : itemTitle, subtitle: itemSub, selected: selected))
        }
        let heading = title.isEmpty ? "선택 목록" : title
        if isMultiple {
            return multipleChoiceCard(title: heading, options: options, surface: surface, agentName: agentName)
        }
        return GenUiBlock(
            id: surface.surfaceId,
            rawKind: GenUiAllowedKind.choiceList.rawValue,
            agentName: agentName,
            title: heading,
            options: options,
            plainTextFallback: fallback,
            isSubmitted: isSubmitted
        )
    }

    private static func tryForm(
        column: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool
    ) -> A2UiValidationResult? {
        let kids = children(of: column, byId: byId)
        let allowed: Set<String> = ["Text", "TextField", "CheckBox", "Button"]
        guard !kids.isEmpty, kids.allSatisfy({ allowed.contains($0.component) }) else { return nil }
        guard kids.contains(where: { $0.component == "TextField" }),
              kids.filter({ $0.component == "Button" }).count <= 1 else { return nil }
        var title = ""
        var pendingLabel: String?
        var submitLabel: String?
        var fields: [GenUiField] = []

        for child in kids {
            switch child.component {
            case "Text":
                let txt = nodeText(child, model: surface.dataModel)
                if title.isEmpty && fields.isEmpty && pendingLabel == nil { title = txt } else { pendingLabel = txt }
            case "TextField":
                let explicit = boundStr(child.props["label"], model: surface.dataModel)
                let label = explicit.isEmpty ? (pendingLabel ?? child.id) : explicit
                pendingLabel = nil
                let placeholder = boundStr(child.props["placeholder"], model: surface.dataModel)
                let value = boundStr(child.props["value"] ?? child.props["text"], model: surface.dataModel)
                let req = boundBool(child.props["required"], model: surface.dataModel)
                if asksSecret(child.id) || asksSecret(label) || asksSecret(placeholder) {
                    return .rejected(code: "secret_field_forbidden", message: "Secret field forbidden", fallbackText: fallback)
                }
                if forbiddenFieldLabels.contains(label.lowercased()) {
                    return .rejected(code: "authority_mimicry", message: "Forbidden approval label", fallbackText: fallback)
                }
                fields.append(GenUiField(id: child.id, label: label, value: value, placeholder: placeholder, isRequired: req))
            case "CheckBox":
                let explicit = boundStr(child.props["label"], model: surface.dataModel)
                let label = explicit.isEmpty ? (pendingLabel ?? child.id) : explicit
                pendingLabel = nil
                let checked = boundBool(child.props["value"] ?? child.props["checked"], model: surface.dataModel)
                fields.append(GenUiField(id: child.id, label: label, value: checked ? "true" : "false"))
            case "Button":
                let lbl = boundStr(child.props["label"] ?? child.props["text"], model: surface.dataModel)
                if !lbl.isEmpty {
                    if A2UiButtonCopy.isBlocked(lbl) {
                        return .rejected(code: "authority_mimicry", message: "Button mimics approval", fallbackText: fallback)
                    }
                    submitLabel = lbl
                }
            default: return nil
            }
        }
        return checkTitle(
            GenUiBlock(
                id: surface.surfaceId,
                rawKind: GenUiAllowedKind.form.rawValue,
                agentName: agentName,
                title: title.isEmpty ? "폼" : title,
                submitLabel: submitLabel,
                fields: fields,
                plainTextFallback: fallback,
                isSubmitted: isSubmitted
            ),
            fallback: fallback
        )
    }

    private static func tryTable(
        column: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool
    ) -> GenUiBlock? {
        let kids = children(of: column, byId: byId)
        guard let divIdx = kids.firstIndex(where: { $0.component == "Divider" }), divIdx >= 1 else { return nil }
        var title = ""
        var headerRows: [A2UiComponentNode] = []
        for i in 0..<divIdx {
            let n = kids[i]
            if n.component == "Text" && headerRows.isEmpty && title.isEmpty {
                title = nodeText(n, model: surface.dataModel)
            } else if n.component == "Row" {
                headerRows.append(n)
            } else {
                return nil
            }
        }
        guard headerRows.count == 1 else { return nil }
        func cells(_ row: A2UiComponentNode) -> [String]? {
            let c = children(of: row, byId: byId)
            guard !c.isEmpty, c.allSatisfy({ $0.component == "Text" }) else { return nil }
            return c.map { nodeText($0, model: surface.dataModel) }
        }
        guard let columns = cells(headerRows[0]) else { return nil }
        var rows: [[String]] = []
        for i in (divIdx + 1)..<kids.count {
            guard kids[i].component == "Row", let r = cells(kids[i]) else { return nil }
            rows.append(r)
        }
        return GenUiBlock(
            id: surface.surfaceId,
            rawKind: GenUiAllowedKind.table.rawValue,
            agentName: agentName,
            title: title.isEmpty ? "표" : title,
            columns: columns,
            rows: rows,
            plainTextFallback: fallback,
            isSubmitted: isSubmitted
        )
    }

    private static func tryPreviewCard(
        column: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool
    ) -> GenUiBlock? {
        let kids = children(of: column, byId: byId)
        let allowed: Set<String> = ["Image", "Video", "Text", "Button"]
        guard kids.count >= 2, kids.allSatisfy({ allowed.contains($0.component) }) else { return nil }
        guard kids.contains(where: { $0.component == "Image" || $0.component == "Video" }) else { return nil }
        let texts = kids.filter { $0.component == "Text" }.map { nodeText($0, model: surface.dataModel) }.filter { !$0.isEmpty }
        guard let title = texts.first else { return nil }
        return GenUiBlock(
            id: surface.surfaceId,
            rawKind: GenUiAllowedKind.previewCard.rawValue,
            agentName: agentName,
            title: title,
            subtitle: texts.count > 1 ? texts[1] : nil,
            plainTextFallback: fallback,
            isSubmitted: isSubmitted
        )
    }

    private static func tryToggleGroup(
        column: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool
    ) -> GenUiBlock? {
        let kids = children(of: column, byId: byId)
        guard !kids.isEmpty else { return nil }
        var title = ""
        var options: [GenUiOption] = []
        for child in kids {
            if child.component == "Text" && options.isEmpty && title.isEmpty {
                title = nodeText(child, model: surface.dataModel)
                continue
            }
            guard child.component == "Row" else { return nil }
            var cbCount = 0
            var itemTitle = ""
            var itemSubtitle = ""
            var checked = false
            var checkboxId: String?
            for rc in children(of: child, byId: byId) {
                switch rc.component {
                case "Text":
                    let txt = nodeText(rc, model: surface.dataModel)
                    if itemTitle.isEmpty {
                        itemTitle = txt
                    } else if itemSubtitle.isEmpty {
                        itemSubtitle = txt
                    }
                case "Column":
                    let texts = children(of: rc, byId: byId)
                    guard texts.allSatisfy({ $0.component == "Text" }) else { return nil }
                    if let first = texts.first, itemTitle.isEmpty {
                        itemTitle = nodeText(first, model: surface.dataModel)
                    }
                    if texts.count > 1, itemSubtitle.isEmpty {
                        itemSubtitle = nodeText(texts[1], model: surface.dataModel)
                    }
                case "CheckBox":
                    cbCount += 1
                    checkboxId = rc.id
                    checked = boundBool(rc.props["value"] ?? rc.props["checked"], model: surface.dataModel)
                    if itemTitle.isEmpty {
                        itemTitle = boundStr(rc.props["label"] ?? rc.props["text"], model: surface.dataModel)
                    }
                default: return nil
                }
            }
            guard cbCount == 1 else { return nil }
            let resolvedId = child.id.isEmpty ? (checkboxId ?? "item-\(options.count + 1)") : child.id
            options.append(
                GenUiOption(
                    id: resolvedId,
                    title: itemTitle.isEmpty ? resolvedId : itemTitle,
                    subtitle: itemSubtitle,
                    selected: checked
                )
            )
        }
        guard !options.isEmpty else { return nil }
        return GenUiBlock(
            id: surface.surfaceId,
            rawKind: GenUiAllowedKind.toggleGroup.rawValue,
            agentName: agentName,
            title: title.isEmpty ? "토글 묶음" : title,
            options: options,
            plainTextFallback: fallback,
            isSubmitted: isSubmitted
        )
    }

    private static func tryProgressGroup(
        column: A2UiComponentNode,
        byId: [String: A2UiComponentNode],
        surface: A2UiSurface,
        agentName: String,
        fallback: String,
        isSubmitted: Bool
    ) -> GenUiBlock? {
        let kids = children(of: column, byId: byId)
        guard !kids.isEmpty else { return nil }
        var title = ""
        var hasBar = false
        var items: [GenUiProgressItem] = []
        for child in kids {
            if child.component == "Text" && items.isEmpty && title.isEmpty {
                title = nodeText(child, model: surface.dataModel)
                continue
            }
            guard child.component == "Row" else { return nil }
            var label = ""
            var fraction: Double?
            var rowBar = false
            for rc in children(of: child, byId: byId) {
                switch rc.component {
                case "Icon": break
                case "Column":
                    let sub = children(of: rc, byId: byId)
                    guard sub.allSatisfy({ $0.component == "Text" }) else { return nil }
                    if let first = sub.first { label = nodeText(first, model: surface.dataModel) }
                case "Text":
                    let txt = nodeText(rc, model: surface.dataModel)
                    if let r = parseRatio(txt), !label.isEmpty, fraction == nil {
                        fraction = r
                    } else if label.isEmpty {
                        label = txt
                    }
                case "ProgressBar":
                    hasBar = true
                    rowBar = true
                    if let n = boundDouble(rc.props["value"] ?? rc.props["fraction"], model: surface.dataModel) {
                        fraction = n > 1 ? min(max(n / 100, 0), 1) : min(max(n, 0), 1)
                    }
                    if label.isEmpty { label = boundStr(rc.props["label"], model: surface.dataModel) }
                default: return nil
                }
            }
            guard rowBar || fraction != nil || surface.kindHint == "progress_group" else { return nil }
            items.append(GenUiProgressItem(id: child.id, label: label.isEmpty ? child.id : label, fraction: fraction ?? 0))
        }
        guard !items.isEmpty else { return nil }
        guard hasBar || surface.kindHint == "progress_group" || items.contains(where: { $0.fraction > 0 }) else { return nil }
        return GenUiBlock(
            id: surface.surfaceId,
            rawKind: GenUiAllowedKind.progressGroup.rawValue,
            agentName: agentName,
            title: title.isEmpty ? "진행 상황" : title,
            progressItems: items,
            plainTextFallback: fallback,
            isSubmitted: isSubmitted
        )
    }

    private static func parseRatio(_ text: String) -> Double? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed == "완료" || trimmed.lowercased() == "done" { return 1.0 }
        if let pctIdx = trimmed.firstIndex(of: "%") {
            let prefix = trimmed[..<pctIdx].reversed().prefix { $0.isNumber || $0 == "." }.reversed()
            if let pct = Double(String(prefix)) { return min(max(pct / 100.0, 0), 1) }
        }
        if let slash = trimmed.firstIndex(of: "/") {
            let left = trimmed[..<slash].reversed().prefix { $0.isNumber }.reversed()
            let right = trimmed[trimmed.index(after: slash)...].prefix { $0.isNumber }
            if let num = Double(String(left)), let den = Double(String(right)), den > 0 {
                return min(max(num / den, 0), 1)
            }
        }
        return nil
    }
}
