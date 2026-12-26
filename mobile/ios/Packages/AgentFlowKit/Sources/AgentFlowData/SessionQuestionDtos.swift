import AgentFlowAGUI
import AgentFlowDomain
import Foundation

struct SessionQuestionResponseRequestDTO: Encodable, Sendable {
    struct Response: Encodable, Sendable {
        let kind: String
        let answers: [String: [String]]?
    }

    let requestId: String
    let response: Response

    init(requestId: String, response: SessionQuestionResponse) {
        self.requestId = requestId
        switch response {
        case .answer(let answers):
            self.response = Response(kind: "answer", answers: answers)
        case .cancel:
            self.response = Response(kind: "cancel", answers: nil)
        }
    }
}

extension DtoMapper {
    static func mapSessionUserQuestions(
        _ entries: [SessionItemDTO],
        messageId: (SessionItemDTO) -> String?
    ) -> [SessionUserQuestion] {
        var precedingMessageId: String?
        var result: [SessionUserQuestion] = []
        for entry in entries {
            if let id = messageId(entry) {
                precedingMessageId = id
            } else if let question = mapSessionUserQuestion(entry, precedingMessageId: precedingMessageId) {
                result.append(question)
            }
        }
        return result
    }

    private static func mapSessionUserQuestion(
        _ entry: SessionItemDTO,
        precedingMessageId: String?
    ) -> SessionUserQuestion? {
        guard let obj = entry.item?.objectValue,
              obj["kind"]?.stringValue == "user_question",
              let requestId = obj["requestId"]?.stringValue, !requestId.isEmpty,
              let rawQuestions = obj["questions"]?.arrayValue else {
            return nil
        }
        let questions = rawQuestions.compactMap(mapSessionQuestion)
        guard !questions.isEmpty, questions.count == rawQuestions.count else { return nil }
        let status: SessionQuestionStatus
        switch obj["status"]?.stringValue {
        case "in_progress": status = .pending
        case "completed": status = .answered
        case "declined": status = .declined
        case "failed": status = .failed
        default: status = .cancelled
        }
        let answers = (obj["answers"]?.objectValue ?? [:]).mapValues { value in
            (value.arrayValue ?? []).compactMap(\.stringValue)
        }
        return SessionUserQuestion(
            id: obj["id"]?.stringValue ?? requestId,
            requestId: requestId,
            status: status,
            questions: questions,
            answers: answers,
            mcpServer: nonBlank(obj["mcpServer"]?.stringValue),
            precedingMessageId: precedingMessageId
        )
    }

    private static func mapSessionQuestion(_ value: JsonValue) -> SessionQuestion? {
        guard let obj = value.objectValue,
              let id = (obj["id"] ?? obj["key"])?.stringValue, !id.isEmpty else {
            return nil
        }
        let options = (obj["options"]?.arrayValue ?? []).compactMap { option -> SessionQuestionOption? in
            if let text = option.stringValue { return SessionQuestionOption(id: text, label: text) }
            guard let fields = option.objectValue,
                  let value = fields["id"]?.stringValue ?? fields["label"]?.stringValue else {
                return nil
            }
            return SessionQuestionOption(
                id: value,
                label: fields["label"]?.stringValue ?? value,
                detail: nonBlank(fields["description"]?.stringValue)
            )
        }
        let header = nonBlank(obj["header"]?.stringValue)
        let prompt = nonBlank(obj["question"]?.stringValue)
        return SessionQuestion(
            id: id,
            header: prompt == nil ? nil : header,
            prompt: prompt ?? header ?? id,
            options: options,
            multiSelect: obj["multiSelect"]?.boolValue ?? false,
            allowsFreeText: obj["allowFreeText"]?.boolValue
                ?? (obj["allowCustom"] ?? obj["allowOther"])?.boolValue
                ?? options.isEmpty,
            numberFormat: obj["format"]?.stringValue.flatMap(SessionQuestionNumberFormat.init(rawValue:))
        )
    }

    private static func nonBlank(_ value: String?) -> String? {
        guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}
