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

    public init(id: String, title: String, subtitle: String, selected: Bool = false) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.selected = selected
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
        isSubmitted: Bool = false
    ) {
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
    }
}

public enum GenUiRenderDecision: Sendable, Equatable {
    case allowed(GenUiAllowedKind)
    case fallbackToPlainText(reason: String, text: String)
}

public enum GenUiGateEvaluator {
    private static let forbiddenSubmitTokens: Set<String> = [
        "approve",
        "allow",
        "confirm",
        "승인",
        "허용",
        "확인"
    ]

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

        if let submit = block.submitLabel?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           let matchedToken = forbiddenSubmitTokens.first(where: { token in
               submit == token || submit.contains(token)
           }) {
            return .fallbackToPlainText(
                reason: "forbidden_submit_label:\(matchedToken)",
                text: block.plainTextFallback
            )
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
}
