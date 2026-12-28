import Foundation

public struct SessionQuestionOption: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let detail: String?

    public init(id: String, label: String, detail: String? = nil) {
        self.id = id
        self.label = label
        self.detail = detail
    }
}

public enum SessionQuestionNumberFormat: String, Codable, Sendable, Equatable, Hashable {
    case number
    case integer

    public func accepts(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count <= 100 else { return false }
        let grouped = #"^[+-]?[0-9]{1,3}([,_ \x{00a0}\x{202f}])[0-9]{3}(?:\1[0-9]{3})*(?:\.[0-9]+)?$"#
        let plainPattern = #"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$"#
        let plain = trimmed.range(of: grouped, options: .regularExpression) == nil
            ? trimmed
            : trimmed.filter { !",_ \u{00a0}\u{202f}".contains($0) }
        guard plain.range(of: plainPattern, options: .regularExpression) != nil,
              let value = Double(plain), value.isFinite else {
            return false
        }
        switch self {
        case .number: return true
        case .integer: return value.rounded() == value && abs(value) <= 9_007_199_254_740_991
        }
    }
}

public struct SessionQuestion: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let header: String?
    public let prompt: String
    public let options: [SessionQuestionOption]
    public let multiSelect: Bool
    public let allowsFreeText: Bool
    public let numberFormat: SessionQuestionNumberFormat?

    public init(
        id: String,
        header: String? = nil,
        prompt: String,
        options: [SessionQuestionOption] = [],
        multiSelect: Bool = false,
        allowsFreeText: Bool = false,
        numberFormat: SessionQuestionNumberFormat? = nil
    ) {
        self.id = id
        self.header = header
        self.prompt = prompt
        self.options = options
        self.multiSelect = multiSelect
        self.allowsFreeText = allowsFreeText
        self.numberFormat = numberFormat
    }

    public func displayAnswer(_ value: String) -> String {
        options.first { $0.id == value }?.label ?? value
    }
}

public enum SessionQuestionStatus: String, Codable, Sendable, Equatable, Hashable {
    case pending
    case answered
    case declined
    case cancelled
    case failed
}

public struct SessionUserQuestion: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let requestId: String
    public let status: SessionQuestionStatus
    public let questions: [SessionQuestion]
    public let answers: [String: [String]]
    public let mcpServer: String?
    public let precedingMessageId: String?

    public init(
        id: String,
        requestId: String,
        status: SessionQuestionStatus,
        questions: [SessionQuestion],
        answers: [String: [String]] = [:],
        mcpServer: String? = nil,
        precedingMessageId: String? = nil
    ) {
        self.id = id
        self.requestId = requestId
        self.status = status
        self.questions = questions
        self.answers = answers
        self.mcpServer = mcpServer
        self.precedingMessageId = precedingMessageId
    }
}

public struct SessionQuestionDraft: Sendable, Equatable, Hashable {
    public var selected: [String: [String]]
    public var freeText: [String: String]

    public init(selected: [String: [String]] = [:], freeText: [String: String] = [:]) {
        self.selected = selected
        self.freeText = freeText
    }

    public mutating func toggle(optionId: String, in question: SessionQuestion) {
        guard question.options.contains(where: { $0.id == optionId }) else { return }
        let current = selected[question.id] ?? []
        if question.multiSelect {
            selected[question.id] = current.contains(optionId)
                ? current.filter { $0 != optionId }
                : current + [optionId]
        } else {
            selected[question.id] = [optionId]
            freeText[question.id] = nil
        }
    }

    public mutating func setText(_ text: String, in question: SessionQuestion) {
        guard question.allowsFreeText else { return }
        freeText[question.id] = text
    }

    public func hasInvalidNumber(in question: SessionQuestion) -> Bool {
        guard let format = question.numberFormat else { return false }
        let text = Self.trimmed(freeText[question.id] ?? "")
        return !text.isEmpty && !format.accepts(text)
    }

    public func answers(for questions: [SessionQuestion]) -> [String: [String]]? {
        var result: [String: [String]] = [:]
        for question in questions {
            guard !hasInvalidNumber(in: question) else { return nil }
            let saved = selected[question.id] ?? []
            let text = Self.trimmed(freeText[question.id] ?? "")
            let values: [String]
            if text.isEmpty {
                values = saved
            } else {
                let resolved = question.options.first {
                    $0.label == text || Self.stripRecommendedTag($0.label) == text
                }?.id ?? text
                if question.multiSelect {
                    var merged: [String] = []
                    for item in saved where !merged.contains(item) {
                        merged.append(item)
                    }
                    if !merged.contains(resolved) {
                        merged.append(resolved)
                    }
                    values = merged
                } else {
                    values = [resolved]
                }
            }
            guard !values.isEmpty, question.multiSelect || values.count == 1 else { return nil }
            result[question.id] = values
        }
        return result.isEmpty ? nil : result
    }

    private static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func stripRecommendedTag(_ raw: String) -> String {
        let pattern = #"^\((?:추천|Recommended)\)\s*|\s*\((?:추천|Recommended)\)$"#
        guard raw.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil else {
            return raw
        }
        let stripped = raw.replacingOccurrences(of: pattern, with: "", options: [.regularExpression, .caseInsensitive])
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return stripped.isEmpty ? raw : stripped
    }
}

public enum SessionQuestionResponse: Sendable, Equatable {
    case answer([String: [String]])
    case cancel
}

public enum SessionQuestionPhase: Sendable, Equatable, Hashable {
    case sending
    case sent
    case failed(String)
    case closed(String)

    public var acceptsInput: Bool {
        if case .failed = self { return true }
        return false
    }

    public static func refusal(code: String?, message: String) -> SessionQuestionPhase {
        switch code {
        case "request_already_settled", "turn_not_active":
            return .closed("이미 답했거나 답할 시간이 지난 질문입니다.")
        case "request_not_found", "session_not_found":
            return .closed("서버에서 이 질문을 찾을 수 없습니다.")
        case "session_archived":
            return .closed("보관된 대화의 질문에는 답할 수 없습니다.")
        case "mobile_readonly", "readonly_forbidden", "forbidden", "mobile_scope_denied":
            return .failed("이 기기에는 질문에 답할 권한이 없습니다.")
        case "project_forbidden":
            return .failed("이 기기에는 이 프로젝트의 질문에 답할 권한이 없습니다.")
        case "invalid_question_answer", "invalid_runtime_response":
            return .failed("서버가 이 답을 받지 않았습니다. 답을 고쳐 다시 보내 주세요.")
        default:
            if let code, !code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return .failed(UserFacingCopy.refusalMessageKo(code: code, fallback: message))
            }
            return .failed(UserFacingCopy.sanitizeRawMessageKo(message, defaultMessage: "답을 보내지 못했습니다."))
        }
    }
}
