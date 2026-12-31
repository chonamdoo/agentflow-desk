import AgentFlowDomain
import SwiftUI

public enum NaraExpressReplyCheckResult: Equatable, Sendable {
    case settled
    case open
    case missing
}

public enum NaraQuestionDockKey: Hashable, Sendable {
    case respond(requestId: String)
    case a2ui(messageId: String, blockId: String)
}

public struct NaraRecommendedLabel: Equatable, Sendable {
    public let label: String
    public let isRecommended: Bool

    private static let pattern = #"^\((?:추천|Recommended)\)\s*|\s*\((?:추천|Recommended)\)$"#

    public static func parse(_ raw: String, explicitRecommended: Bool = false) -> NaraRecommendedLabel {
        let hasTag = raw.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil
        let stripped = hasTag
            ? raw.replacingOccurrences(of: pattern, with: "", options: [.regularExpression, .caseInsensitive])
                .trimmingCharacters(in: .whitespacesAndNewlines)
            : raw
        return NaraRecommendedLabel(
            label: stripped.isEmpty ? raw : stripped,
            isRecommended: explicitRecommended || hasTag
        )
    }
}

public struct NaraQuestionOption: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let label: String
    public let description: String?
    public let isRecommended: Bool

    public init(id: String, label: String, description: String? = nil, isRecommended: Bool = false) {
        self.id = id
        self.label = label
        self.description = description
        self.isRecommended = isRecommended
    }
}

public struct NaraQuestionItem: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let header: String?
    public let prompt: String
    public let options: [NaraQuestionOption]
    public let multiSelect: Bool
    public let allowsFreeText: Bool
    public let numberFormat: SessionQuestionNumberFormat?

    public init(
        id: String,
        header: String? = nil,
        prompt: String,
        options: [NaraQuestionOption] = [],
        multiSelect: Bool = false,
        allowsFreeText: Bool = true,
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

    public func displayLabel(for value: String) -> String {
        options.first { $0.id == value }?.label ?? value
    }
}

public enum NaraQuestionSource: Equatable, Hashable, Sendable {
    case respond(requestId: String)
    case a2uiMessages(blockId: String, title: String?)
}

public struct NaraQuestionDockPayload: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let source: NaraQuestionSource
    public let title: String?
    public let questions: [NaraQuestionItem]
    public let mcpServer: String?

    public init(
        id: String,
        source: NaraQuestionSource,
        title: String? = nil,
        questions: [NaraQuestionItem],
        mcpServer: String? = nil
    ) {
        self.id = id
        self.source = source
        self.title = title
        self.questions = questions
        self.mcpServer = mcpServer
    }

    public var isRespond: Bool {
        if case .respond = source { return true }
        return false
    }

    public func formatSideChatFollowUp(questionIndex: Int, followUpText: String) -> String {
        let clamped = questions.isEmpty ? 0 : min(max(questionIndex, 0), questions.count - 1)
        var lines = ["[원래 질문]"]
        if let cleanTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines),
           !cleanTitle.isEmpty,
           cleanTitle != NaraQuestionDockCopy.titleSingle {
            lines.append(cleanTitle)
        }
        if !questions.isEmpty {
            let question = questions[clamped]
            lines.append(question.prompt)
            if !question.options.isEmpty {
                lines.append("선택지: \(question.options.map(\.label).joined(separator: " / "))")
            }
        }
        lines.append("")
        lines.append("[추가 질문]")
        lines.append(followUpText.trimmingCharacters(in: .whitespacesAndNewlines))
        return lines.joined(separator: "\n")
    }

    public func matchesExpressReply(userText: String) -> Bool {
        let normalized = userText
            .replacingOccurrences(of: "\r\n", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty, !questions.isEmpty else { return false }
        let lines = normalized.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var startLine = 0
        if let cleanTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines), !cleanTitle.isEmpty {
            guard lines.first?.trimmingCharacters(in: .whitespacesAndNewlines) == cleanTitle else {
                return false
            }
            startLine = 1
        }
        let body = lines.dropFirst(startLine).joined(separator: "\n")
        guard !body.isEmpty else { return false }
        var searchStart = body.startIndex
        for (index, question) in questions.enumerated() {
            let prefix = "\(question.prompt): "
            if index == 0 {
                guard body.hasPrefix(prefix) else { return false }
                searchStart = body.index(body.startIndex, offsetBy: prefix.count)
            } else {
                let marker = "\n\(prefix)"
                guard let markerRange = body.range(of: marker, range: searchStart..<body.endIndex) else {
                    return false
                }
                if body[searchStart..<markerRange.lowerBound].trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    return false
                }
                searchStart = markerRange.upperBound
            }
        }
        return !body[searchStart..<body.endIndex].trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public func evaluateExpressReply(
        in messages: [ProjectSessionMessage],
        messageId: String,
        submittedText: String? = nil,
        clientMessageId: String? = nil
    ) -> NaraExpressReplyCheckResult {
        Self.evaluateChoiceReply(
            in: messages,
            messageId: messageId,
            payload: self,
            submittedText: submittedText,
            clientMessageId: clientMessageId
        )
    }

    public static func evaluateChoiceReply(
        in messages: [ProjectSessionMessage],
        messageId: String,
        payload: NaraQuestionDockPayload?,
        submittedText: String? = nil,
        clientMessageId: String? = nil
    ) -> NaraExpressReplyCheckResult {
        if let cleanClientId = clientMessageId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !cleanClientId.isEmpty,
           messages.contains(where: { $0.role == .user && $0.turnState != .cancelled && $0.clientMessageId == cleanClientId }) {
            return .settled
        }
        guard let cardIndex = messages.firstIndex(where: { $0.id == messageId }) else {
            return .missing
        }
        let normalizedSubmitted = submittedText?
            .replacingOccurrences(of: "\r\n", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        for message in messages.dropFirst(cardIndex + 1) where message.role == .user && message.turnState != .cancelled {
            let raw = message.rawText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? message.content
                : message.rawText
            let candidate = raw
                .replacingOccurrences(of: "\r\n", with: "\n")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if let normalizedSubmitted, !normalizedSubmitted.isEmpty, candidate == normalizedSubmitted {
                return .settled
            }
            if let payload, payload.matchesExpressReply(userText: candidate) {
                return .settled
            }
        }
        return .open
    }

    public static func from(userQuestion: SessionUserQuestion) -> NaraQuestionDockPayload {
        let items = userQuestion.questions.map { question in
            let options = question.options.map { option in
                let parsed = NaraRecommendedLabel.parse(option.label)
                let cleanDetail = option.detail?.trimmingCharacters(in: .whitespacesAndNewlines)
                return NaraQuestionOption(
                    id: option.id,
                    label: parsed.label,
                    description: cleanDetail?.isEmpty == false ? cleanDetail : nil,
                    isRecommended: parsed.isRecommended
                )
            }
            return NaraQuestionItem(
                id: question.id,
                header: question.header,
                prompt: question.prompt,
                options: options,
                multiSelect: question.multiSelect,
                allowsFreeText: question.allowsFreeText,
                numberFormat: question.numberFormat
            )
        }
        return NaraQuestionDockPayload(
            id: userQuestion.requestId,
            source: .respond(requestId: userQuestion.requestId),
            title: nil,
            questions: items,
            mcpServer: userQuestion.mcpServer
        )
    }

    public static func from(surface: A2UiSurface, blockId: String) -> NaraQuestionDockPayload? {
        guard A2UiCardPolicy.verdict(surface) == .render else { return nil }
        let nodes = Dictionary(surface.components.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        guard let root = nodes[surface.root], root.component == "Card" else { return nil }
        let containerId = root.childIds.first ?? ""
        guard let container = nodes[containerId], container.component == "Column" else { return nil }
        let children = container.childIds.compactMap { nodes[$0] }
        guard children.count == container.childIds.count, !children.isEmpty else { return nil }

        let pickers = children.filter { $0.component == "ChoicePicker" }
        let buttons = children.filter { $0.component == "Button" }
        let texts = children.filter { $0.component == "Text" }
        guard !pickers.isEmpty,
              buttons.count == 1,
              texts.count <= 1,
              pickers.count + buttons.count + texts.count == children.count,
              children.last?.id == buttons[0].id,
              (texts.isEmpty || children.first?.id == texts[0].id),
              A2UiCardDocument.actionName(buttons[0]) == "choice.submit" else {
            return nil
        }

        let model = surface.dataModel
        let titleText = texts.first.map { A2UiExpression.text($0.props["text"], model: model).trimmingCharacters(in: .whitespacesAndNewlines) }
        let title = titleText?.isEmpty == false ? titleText : nil

        var items: [NaraQuestionItem] = []
        for picker in pickers {
            guard case .array(let rawOptions)? = picker.props["options"], !rawOptions.isEmpty else { return nil }
            let options: [NaraQuestionOption] = rawOptions.compactMap { raw in
                guard case .object(let obj) = raw else { return nil }
                let id = A2UiExpression.text(obj["id"] ?? obj["value"], model: model)
                guard !id.isEmpty else { return nil }
                let rawLabel = A2UiExpression.text(obj["label"], model: model)
                let parsed = NaraRecommendedLabel.parse(
                    rawLabel.isEmpty ? id : rawLabel,
                    explicitRecommended: A2UiExpression.flag(obj["recommended"], model: model) == true
                )
                let rawDescription = A2UiExpression.text(obj["description"], model: model)
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                return NaraQuestionOption(
                    id: id,
                    label: parsed.label,
                    description: rawDescription.isEmpty ? nil : rawDescription,
                    isRecommended: parsed.isRecommended
                )
            }
            guard options.count == rawOptions.count else { return nil }
            let prompt = A2UiExpression.text(picker.props["label"], model: model)
            let isMulti = A2UiCardDocument.isMultipleChoice(picker, model: model)
            items.append(NaraQuestionItem(
                id: picker.id,
                header: nil,
                prompt: prompt,
                options: options,
                multiSelect: isMulti,
                allowsFreeText: true,
                numberFormat: nil
            ))
        }

        return NaraQuestionDockPayload(
            id: blockId,
            source: .a2uiMessages(blockId: blockId, title: title),
            title: title,
            questions: items,
            mcpServer: nil
        )
    }
}

public struct NaraQuestionAnswerLine: Equatable, Hashable, Sendable {
    public let question: String
    public let answer: String

    public init(question: String, answer: String) {
        self.question = question
        self.answer = answer
    }
}

public enum NaraQuestionDockOutcome: Equatable, Sendable {
    case answered([NaraQuestionAnswerLine])
    case closed(String)
}

public enum NaraQuestionAdvanceResult: Equatable, Sendable {
    case blocked
    case moved(to: Int)
    case jumpToUnanswered(index: Int, toast: String)
    case submitRespond(answers: [String: [String]])
    case submitMessages(text: String)
}

public enum NaraQuestionDockCopy {
    public static let titleSingle = "질문"
    public static let recommendedBadge = "추천"
    public static let nextAction = "다음"
    public static let previousAction = "이전"
    public static let sendAction = "답변 보내기"
    public static let sendingAction = "보내는 중…"
    public static let retryAction = "다시 보내기"
    public static let dismissAction = "답하지 않고 닫기"
    public static let clearTextToSelectToast = "적은 글을 지우면 고를 수 있어요"
    public static let otherAnswerLabel = "기타 답변"
    public static let freeTextPlaceholder = "기타 답변"
    public static let freeTextOnlyPlaceholder = "기타 답변"
    public static let selectOnlyPlaceholder = "위에서 골라 주세요"
    public static let closedNotice = "질문이 닫혔어요. 이어서 하려면 대화로 답해 주세요."
    public static let collapseLabel = "질문 접기"
    public static let expandLabel = "펼치기"
    public static let previousLabel = "앞 질문"
    public static let nextQuestionLabel = "다음 질문"
    public static let singleSelectMode = "하나 선택"
    public static let multiSelectMode = "여러 개 선택"
    public static let singleOtherHint = "입력한 답만 사용"
    public static let multiOtherHint = "선택에 추가"

    public static func selectionMode(multiSelect: Bool) -> String {
        multiSelect ? multiSelectMode : singleSelectMode
    }

    public static func otherAnswerHint(multiSelect: Bool) -> String {
        multiSelect ? multiOtherHint : singleOtherHint
    }

    public static func unansweredToast(at index: Int) -> String {
        "\(index + 1)번 질문에 아직 답하지 않았어요"
    }

    public static func headerTitle(stepIndex: Int, totalCount: Int) -> String {
        totalCount > 1 ? "\(titleSingle) \(stepIndex + 1) / \(totalCount)" : titleSingle
    }

    public static func collapsedSummary(unansweredCount: Int, totalCount: Int) -> String {
        unansweredCount > 0 ? "질문 \(unansweredCount)개 남음" : "답 \(totalCount)개 고름"
    }
}

public struct NaraQuestionDockState: Equatable, Sendable {
    public var stepIndex: Int
    public var isCollapsed: Bool
    public var selected: [String: [String]]
    public var freeText: [String: String]
    public var savedComposerDraft: String?
    public var outcome: NaraQuestionDockOutcome?
    public var toastMessage: String?

    public init(
        stepIndex: Int = 0,
        isCollapsed: Bool = false,
        selected: [String: [String]] = [:],
        freeText: [String: String] = [:],
        savedComposerDraft: String? = nil,
        outcome: NaraQuestionDockOutcome? = nil,
        toastMessage: String? = nil
    ) {
        self.stepIndex = stepIndex
        self.isCollapsed = isCollapsed
        self.selected = selected
        self.freeText = freeText
        self.savedComposerDraft = savedComposerDraft
        self.outcome = outcome
        self.toastMessage = toastMessage
    }

    public func clampedStepIndex(in payload: NaraQuestionDockPayload) -> Int {
        guard !payload.questions.isEmpty else { return 0 }
        return min(max(stepIndex, 0), payload.questions.count - 1)
    }

    public func currentQuestion(in payload: NaraQuestionDockPayload) -> NaraQuestionItem? {
        guard !payload.questions.isEmpty else { return nil }
        return payload.questions[clampedStepIndex(in: payload)]
    }

    public func isLastStep(in payload: NaraQuestionDockPayload) -> Bool {
        payload.questions.isEmpty || clampedStepIndex(in: payload) == payload.questions.count - 1
    }

    public func headerTitle(in payload: NaraQuestionDockPayload) -> String {
        NaraQuestionDockCopy.headerTitle(
            stepIndex: clampedStepIndex(in: payload),
            totalCount: payload.questions.count
        )
    }

    public func primaryButtonTitle(in payload: NaraQuestionDockPayload) -> String {
        isLastStep(in: payload) ? NaraQuestionDockCopy.sendAction : NaraQuestionDockCopy.nextAction
    }

    public func trimmedFreeText(for question: NaraQuestionItem) -> String {
        (freeText[question.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public func isSingleSelectDimmed(for question: NaraQuestionItem) -> Bool {
        question.allowsFreeText && !question.multiSelect && !trimmedFreeText(for: question).isEmpty
    }

    public func hasInvalidNumber(in question: NaraQuestionItem) -> Bool {
        guard let format = question.numberFormat else { return false }
        let trimmed = trimmedFreeText(for: question)
        return !trimmed.isEmpty && !format.accepts(trimmed)
    }

    public func effectiveAnswerValues(for question: NaraQuestionItem) -> [String] {
        let trimmed = trimmedFreeText(for: question)
        let savedSelection = selected[question.id] ?? []
        if trimmed.isEmpty {
            return savedSelection
        }
        let resolved = question.options.first { $0.label == trimmed }?.id ?? trimmed
        if question.multiSelect {
            var merged: [String] = []
            for value in savedSelection where !merged.contains(value) {
                merged.append(value)
            }
            if !merged.contains(resolved) {
                merged.append(resolved)
            }
            return merged
        }
        return [resolved]
    }

    public func isQuestionAnswered(_ question: NaraQuestionItem) -> Bool {
        guard !hasInvalidNumber(in: question) else { return false }
        let values = effectiveAnswerValues(for: question)
        return !values.isEmpty && (question.multiSelect || values.count == 1)
    }

    public func unansweredCount(in payload: NaraQuestionDockPayload) -> Int {
        payload.questions.filter { !isQuestionAnswered($0) }.count
    }

    public func firstUnansweredIndex(in payload: NaraQuestionDockPayload) -> Int? {
        payload.questions.firstIndex { !isQuestionAnswered($0) }
    }

    public func collapsedSummary(in payload: NaraQuestionDockPayload) -> String {
        NaraQuestionDockCopy.collapsedSummary(
            unansweredCount: unansweredCount(in: payload),
            totalCount: payload.questions.count
        )
    }

    public func canAdvanceOrSubmit(in payload: NaraQuestionDockPayload) -> Bool {
        guard let current = currentQuestion(in: payload) else { return false }
        return isQuestionAnswered(current)
    }

    @discardableResult
    public mutating func toggleOption(_ optionId: String, in question: NaraQuestionItem) -> Bool {
        guard question.options.contains(where: { $0.id == optionId }) else { return false }
        if isSingleSelectDimmed(for: question) {
            toastMessage = NaraQuestionDockCopy.clearTextToSelectToast
            return false
        }
        toastMessage = nil
        let current = selected[question.id] ?? []
        if question.multiSelect {
            selected[question.id] = current.contains(optionId)
                ? current.filter { $0 != optionId }
                : current + [optionId]
        } else {
            selected[question.id] = [optionId]
        }
        return true
    }

    public mutating func setFreeText(_ text: String, in question: NaraQuestionItem) {
        guard question.allowsFreeText else { return }
        toastMessage = nil
        freeText[question.id] = text
    }

    public mutating func step(by delta: Int, in payload: NaraQuestionDockPayload) {
        guard !payload.questions.isEmpty else { return }
        toastMessage = nil
        stepIndex = min(max(clampedStepIndex(in: payload) + delta, 0), payload.questions.count - 1)
    }

    public mutating func toggleCollapsed() {
        toastMessage = nil
        isCollapsed.toggle()
    }

    public mutating func captureComposerDraftIfNeeded(_ currentDraft: String) {
        guard savedComposerDraft == nil else { return }
        if !currentDraft.isEmpty {
            savedComposerDraft = currentDraft
        }
    }

    public mutating func takeSavedComposerDraft() -> String? {
        defer { savedComposerDraft = nil }
        return savedComposerDraft
    }

    public func respondAnswers(for payload: NaraQuestionDockPayload) -> [String: [String]]? {
        var result: [String: [String]] = [:]
        for question in payload.questions {
            guard isQuestionAnswered(question) else { return nil }
            result[question.id] = effectiveAnswerValues(for: question)
        }
        return result.isEmpty ? nil : result
    }

    public func formattedMessagesText(for payload: NaraQuestionDockPayload) -> String? {
        var lines: [String] = []
        if let title = payload.title?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty {
            lines.append(title)
        }
        for question in payload.questions {
            guard isQuestionAnswered(question) else { return nil }
            let labels = effectiveAnswerValues(for: question).map { question.displayLabel(for: $0) }
            lines.append("\(question.prompt): \(labels.joined(separator: ", "))")
        }
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }

    public func answerSummaryLines(for payload: NaraQuestionDockPayload) -> [NaraQuestionAnswerLine] {
        payload.questions.map { question in
            let labels = effectiveAnswerValues(for: question).map { question.displayLabel(for: $0) }
            return NaraQuestionAnswerLine(question: question.prompt, answer: labels.joined(separator: ", "))
        }
    }

    public mutating func advanceOrSubmit(in payload: NaraQuestionDockPayload) -> NaraQuestionAdvanceResult {
        guard canAdvanceOrSubmit(in: payload) else { return .blocked }
        if !isLastStep(in: payload) {
            step(by: 1, in: payload)
            return .moved(to: stepIndex)
        }
        if let missingIndex = firstUnansweredIndex(in: payload) {
            stepIndex = missingIndex
            isCollapsed = false
            let toast = NaraQuestionDockCopy.unansweredToast(at: missingIndex)
            toastMessage = toast
            return .jumpToUnanswered(index: missingIndex, toast: toast)
        }
        toastMessage = nil
        switch payload.source {
        case .respond:
            guard let answers = respondAnswers(for: payload) else { return .blocked }
            return .submitRespond(answers: answers)
        case .a2uiMessages:
            guard let text = formattedMessagesText(for: payload) else { return .blocked }
            return .submitMessages(text: text)
        }
    }

    public mutating func settleAnswered(for payload: NaraQuestionDockPayload) {
        outcome = .answered(answerSummaryLines(for: payload))
        toastMessage = nil
    }

    public mutating func settleClosed(_ message: String = NaraQuestionDockCopy.closedNotice) {
        outcome = .closed(message)
        toastMessage = nil
    }

    public mutating func syncFromDraft(_ draft: SessionQuestionDraft, in payload: NaraQuestionDockPayload) {
        for question in payload.questions {
            if let values = draft.selected[question.id] {
                selected[question.id] = values
            }
            if let text = draft.freeText[question.id] {
                freeText[question.id] = text
            }
        }
    }

    public static let tightKeyboardHeightThreshold: CGFloat = 240
    public static let minFocusedBodyHeight: CGFloat = 36
    public static let sideBySideTightMinInnerWidth: CGFloat = 460
    public static let stackedTightKeyboardChromeOverhead: CGFloat = 158

    public static func isTightKeyboard(viewportHeight: CGFloat) -> Bool {
        viewportHeight > 0 && viewportHeight < tightKeyboardHeightThreshold
    }

    public static func shouldUseSideBySideTightLayout(
        viewportHeight: CGFloat,
        availableWidth: CGFloat
    ) -> Bool {
        isTightKeyboard(viewportHeight: viewportHeight) && availableWidth >= sideBySideTightMinInnerWidth
    }

    public static func chromeOverhead(
        viewportHeight: CGFloat,
        isCompactLandscape: Bool,
        isStackedTightLayout: Bool = false
    ) -> CGFloat {
        if isTightKeyboard(viewportHeight: viewportHeight) {
            return isStackedTightLayout ? stackedTightKeyboardChromeOverhead : 108
        }
        return isCompactLandscape ? 184 : 210
    }

    public static func maxCardBodyHeight(
        viewportHeight: CGFloat,
        isPhone: Bool,
        isCompactLandscape: Bool,
        isStackedTightLayout: Bool = false
    ) -> CGFloat {
        let overhead = chromeOverhead(
            viewportHeight: viewportHeight,
            isCompactLandscape: isCompactLandscape,
            isStackedTightLayout: isStackedTightLayout
        )
        if isTightKeyboard(viewportHeight: viewportHeight) {
            return max(0, min(208, viewportHeight - overhead))
        }
        if isCompactLandscape {
            guard viewportHeight > 0 else { return 208 }
            return max(0, min(208, viewportHeight - overhead))
        }
        if isPhone {
            guard viewportHeight > 0 else { return 400 }
            let proportional = min(400, viewportHeight * 0.46)
            return max(0, min(proportional, viewportHeight - overhead))
        }
        guard viewportHeight > 0 else { return 430 }
        let proportional = min(430, viewportHeight * 0.50)
        return max(0, min(proportional, viewportHeight - overhead))
    }

    public static func shouldCollapseBodyForTightFocus(
        viewportHeight: CGFloat,
        isPhone: Bool,
        isCompactLandscape: Bool,
        isTextInputFocused: Bool,
        isStackedTightLayout: Bool = false
    ) -> Bool {
        guard isTextInputFocused, viewportHeight > 0 else { return false }
        let body = maxCardBodyHeight(
            viewportHeight: viewportHeight,
            isPhone: isPhone,
            isCompactLandscape: isCompactLandscape,
            isStackedTightLayout: isStackedTightLayout
        )
        return body < minFocusedBodyHeight
    }
}

public struct NaraQuestionSummaryCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let lines: [NaraQuestionAnswerLine]
    private let note: String?

    public init(lines: [NaraQuestionAnswerLine], note: String? = nil) {
        self.lines = lines
        self.note = note
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(verbatim: line.question)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: line.answer.isEmpty ? "답 없음" : line.answer)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(line.answer.isEmpty ? palette.fg3 : palette.fg)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let note, !note.isEmpty {
                Text(verbatim: note)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3_5)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s2))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-question-dock-summary")
    }
}

public struct NaraQuestionInputWellStyle: Equatable, Sendable {
    public let fill: Color
    public let border: Color?
    public let borderWidth: CGFloat
    public let promptColor: Color?

    public static func resolve(
        palette: AgentFlowPalette,
        colorScheme: ColorScheme,
        isPhone: Bool,
        isEditable: Bool,
        isFocused: Bool
    ) -> NaraQuestionInputWellStyle {
        let fill = colorScheme == .light ? palette.bg : palette.sunk
        guard isPhone && colorScheme == .light else {
            return NaraQuestionInputWellStyle(
                fill: fill,
                border: nil,
                borderWidth: 0,
                promptColor: nil
            )
        }
        let border = isFocused
            ? palette.ring
            : (isEditable ? palette.line2 : palette.line)
        let borderWidth = isFocused
            ? AgentFlowBorder.focus
            : AgentFlowBorder.hairline
        return NaraQuestionInputWellStyle(
            fill: fill,
            border: border,
            borderWidth: borderWidth,
            promptColor: palette.fg4
        )
    }
}

public struct NaraQuestionDock: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraLayoutTier) private var layoutTier
    @Environment(\.naraIsCompactLandscape) private var envCompactLandscape
    private let payload: NaraQuestionDockPayload
    @Binding private var state: NaraQuestionDockState
    private let isLocked: Bool
    private let isSendLocked: Bool
    private let isSending: Bool
    private let isStopping: Bool
    private let phaseNotice: String?
    private let phaseIsFailure: Bool
    private let blockedReason: String?
    private let showsDismiss: Bool
    private let isFailed: Bool
    private let isOutcomeUncertain: Bool
    private let isCheckingOutcome: Bool
    private let isCompactLandscapeOverride: Bool?
    private let viewportHeight: CGFloat
    private let onToggleOption: ((String, String) -> Void)?
    private let onUpdateText: ((String, String) -> Void)?
    private let onSubmit: (NaraQuestionAdvanceResult) -> Void
    private let onCheckOutcome: (() -> Void)?
    private let onStop: (() -> Void)?
    private let onDismiss: (() -> Void)?
    @FocusState private var focusedQuestionId: String?
    @State private var dockWidth: CGFloat = 0

    public init(
        payload: NaraQuestionDockPayload,
        state: Binding<NaraQuestionDockState>,
        isLocked: Bool = false,
        isSendLocked: Bool = false,
        isSending: Bool = false,
        isStopping: Bool = false,
        isFailed: Bool = false,
        phaseNotice: String? = nil,
        phaseIsFailure: Bool = false,
        blockedReason: String? = nil,
        showsDismiss: Bool = false,
        isOutcomeUncertain: Bool = false,
        isCheckingOutcome: Bool = false,
        isCompactLandscape: Bool? = nil,
        viewportHeight: CGFloat = 0,
        onToggleOption: ((String, String) -> Void)? = nil,
        onUpdateText: ((String, String) -> Void)? = nil,
        onSubmit: @escaping (NaraQuestionAdvanceResult) -> Void,
        onCheckOutcome: (() -> Void)? = nil,
        onStop: (() -> Void)? = nil,
        onDismiss: (() -> Void)? = nil
    ) {
        self.payload = payload
        self._state = state
        self.isLocked = isLocked
        self.isSendLocked = isSendLocked
        self.isSending = isSending
        self.isStopping = isStopping
        self.isFailed = isFailed
        self.phaseNotice = phaseNotice
        self.phaseIsFailure = phaseIsFailure
        self.blockedReason = blockedReason
        self.showsDismiss = showsDismiss
        self.isOutcomeUncertain = isOutcomeUncertain
        self.isCheckingOutcome = isCheckingOutcome
        self.isCompactLandscapeOverride = isCompactLandscape
        self.viewportHeight = viewportHeight
        self.onToggleOption = onToggleOption
        self.onUpdateText = onUpdateText
        self.onSubmit = onSubmit
        self.onCheckOutcome = onCheckOutcome
        self.onStop = onStop
        self.onDismiss = onDismiss
    }

    private var isCompactLandscape: Bool {
        isCompactLandscapeOverride ?? envCompactLandscape
    }

    private var isPhone: Bool {
        layoutTier == .phone
    }

    private var acceptsEdit: Bool {
        !isLocked && !isSending && !isOutcomeUncertain
    }

    private var acceptsSubmit: Bool {
        acceptsEdit && !isSendLocked
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let cardShape = RoundedRectangle(
            cornerRadius: AgentFlowRadius.xl,
            style: .continuous
        )
        Group {
            if let outcome = state.outcome {
                switch outcome {
                case .answered(let lines):
                    NaraQuestionSummaryCard(lines: lines)
                case .closed(let message):
                    NaraNote(message: message, tone: .neutral)
                        .accessibilityIdentifier("nara-question-dock-closed")
                }
            } else if let question = state.currentQuestion(in: payload) {
                let isTightKeyboard = NaraQuestionDockState.isTightKeyboard(viewportHeight: viewportHeight)
                let useSideBySideTightLayout = NaraQuestionDockState.shouldUseSideBySideTightLayout(
                    viewportHeight: viewportHeight,
                    availableWidth: dockWidth
                )
                let isStackedTightLayout = isTightKeyboard && !useSideBySideTightLayout
                let isCollapsedForTightFocus = NaraQuestionDockState.shouldCollapseBodyForTightFocus(
                    viewportHeight: viewportHeight,
                    isPhone: isPhone,
                    isCompactLandscape: isCompactLandscape,
                    isTextInputFocused: focusedQuestionId == question.id,
                    isStackedTightLayout: isStackedTightLayout
                )
                Group {
                    if state.isCollapsed {
                        collapsedBar(
                            question: question,
                            palette: palette,
                            shape: cardShape,
                            isCollapsedForTightFocus: false
                        )
                    } else {
                        expandedCard(
                            question: question,
                            palette: palette,
                            shape: cardShape,
                            isTightKeyboard: isTightKeyboard,
                            useSideBySideTightLayout: useSideBySideTightLayout,
                            isCollapsedForTightFocus: isCollapsedForTightFocus
                        )
                    }
                }
                .padding(.horizontal, isPhone ? AgentFlowSpace.u2 : 0)
            }
        }
        .onChange(of: acceptsEdit, initial: true) { _, accepts in
            if SafeTextInput.shouldClearFocus(isLocked: !accepts) {
                focusedQuestionId = nil
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session-question-\(payload.id)")
    }

    private func collapsedBar(
        question: NaraQuestionItem,
        palette: AgentFlowPalette,
        shape: RoundedRectangle,
        isCollapsedForTightFocus: Bool
    ) -> some View {
        Button {
            if isCollapsedForTightFocus {
                focusedQuestionId = nil
                if state.isCollapsed {
                    state.toggleCollapsed()
                }
            } else {
                state.toggleCollapsed()
            }
        } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                Text(state.collapsedSummary(in: payload))
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Text(verbatim: question.prompt)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                Image(systemName: "chevron.up")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg3)
            }
            .padding(.horizontal, isPhone ? AgentFlowSpace.u3 : AgentFlowSpace.u4)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
            .background(shape.fill(palette.lift))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(state.collapsedSummary(in: payload)), \(NaraQuestionDockCopy.expandLabel)")
        .accessibilityIdentifier("nara-question-dock-toggle")
    }

    private func expandedCard(
        question: NaraQuestionItem,
        palette: AgentFlowPalette,
        shape: RoundedRectangle,
        isTightKeyboard: Bool,
        useSideBySideTightLayout: Bool,
        isCollapsedForTightFocus: Bool
    ) -> some View {
        let step = state.clampedStepIndex(in: payload)
        let isStackedTightLayout = isTightKeyboard && !useSideBySideTightLayout
        let maxBodyHeight = NaraQuestionDockState.maxCardBodyHeight(
            viewportHeight: viewportHeight,
            isPhone: isPhone,
            isCompactLandscape: isCompactLandscape,
            isStackedTightLayout: isStackedTightLayout
        )
        let horizontalPad = isPhone
            ? (dockWidth > 0 && dockWidth < 280 ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
            : AgentFlowSpace.u4
        let isDimmed = state.isSingleSelectDimmed(for: question)
        let values = state.effectiveAnswerValues(for: question)
        let useCompactSpacing = isCompactLandscape || isTightKeyboard

        return VStack(alignment: .leading, spacing: 0) {
            Button {
                focusedQuestionId = nil
                if isCollapsedForTightFocus {
                    return
                }
                state.toggleCollapsed()
            } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(state.headerTitle(in: payload))
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(palette.fg2)
                        .monospacedDigit()
                    Text(NaraQuestionDockCopy.selectionMode(multiSelect: question.multiSelect))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    Image(systemName: isCollapsedForTightFocus ? "chevron.up" : "chevron.down")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(
                isCollapsedForTightFocus
                    ? "\(state.headerTitle(in: payload)), \(NaraQuestionDockCopy.selectionMode(multiSelect: question.multiSelect)), \(NaraQuestionDockCopy.expandLabel)"
                    : "\(state.headerTitle(in: payload)), \(NaraQuestionDockCopy.selectionMode(multiSelect: question.multiSelect)), \(NaraQuestionDockCopy.collapseLabel)"
            )
            .accessibilityIdentifier("nara-question-dock-toggle")

            if !isCollapsedForTightFocus && maxBodyHeight > 0 {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: useCompactSpacing ? AgentFlowSpace.u1 : AgentFlowSpace.u2) {
                        if let title = payload.title, step == 0, !useCompactSpacing {
                            Text(verbatim: title)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .lineLimit(1)
                        }

                        Text(verbatim: question.prompt)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)

                        if !question.options.isEmpty {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                ForEach(question.options) { option in
                                    optionRow(
                                        option: option,
                                        question: question,
                                        isSelected: values.contains(option.id),
                                        isDimmed: isDimmed,
                                        palette: palette
                                    )
                                }
                            }
                        }
                    }
                    .padding(.bottom, useCompactSpacing ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: maxBodyHeight)
            }

            if let toast = state.toastMessage, !toast.isEmpty {
                Text(verbatim: toast)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, AgentFlowSpace.u1)
                    .accessibilityIdentifier("nara-question-dock-toast")
            }

            if state.hasInvalidNumber(in: question) {
                Text(question.numberFormat == .integer
                    ? "정수를 입력해 주세요. 예: 3 또는 1,000"
                    : "숫자를 입력해 주세요. 예: 2.5 또는 1,000")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.failed)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, AgentFlowSpace.u1)
            }

            if let phaseNotice, !phaseNotice.isEmpty {
                Text(verbatim: phaseNotice)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(phaseIsFailure ? palette.failed : palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, AgentFlowSpace.u1)
                    .accessibilityIdentifier("nara-question-dock-notice")
            }

            if let blockedReason, !blockedReason.isEmpty {
                Text(verbatim: blockedReason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, AgentFlowSpace.u1)
            }

            sharedInputAndFooter(
                question: question,
                palette: palette,
                isTightKeyboard: isTightKeyboard,
                useSideBySideTightLayout: useSideBySideTightLayout,
                useCompactSpacing: useCompactSpacing
            )
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
            if abs(dockWidth - width) > 0.5 {
                dockWidth = width
            }
        }
        .padding(.horizontal, horizontalPad)
        .padding(.top, useCompactSpacing ? AgentFlowSpace.u1 : AgentFlowSpace.u1_5)
        .padding(.bottom, useCompactSpacing ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.lift))
    }

    private func optionRow(
        option: NaraQuestionOption,
        question: NaraQuestionItem,
        isSelected: Bool,
        isDimmed: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let symbol = question.multiSelect
            ? (isSelected ? "checkmark.square.fill" : "square")
            : (isSelected ? "checkmark.circle.fill" : "circle")
        let rowShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return Button {
            if state.toggleOption(option.id, in: question) {
                onToggleOption?(question.id, option.id)
            }
        } label: {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
                Image(systemName: symbol)
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(isSelected && !isDimmed ? palette.fg : palette.fg3)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text(verbatim: option.label)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(isDimmed ? palette.fg3 : palette.fg)
                            .multilineTextAlignment(.leading)
                        if option.isRecommended {
                            Text(NaraQuestionDockCopy.recommendedBadge)
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg2)
                                .padding(.horizontal, AgentFlowSpace.u2)
                                .padding(.vertical, AgentFlowSpace.u0_5)
                                .background(Capsule(style: .continuous).fill(palette.hov))
                        }
                    }
                    if let description = option.description, !description.isEmpty {
                        Text(verbatim: description)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
            .background(rowShape.fill(isSelected && !isDimmed ? palette.s3 : Color.clear))
            .opacity(isDimmed ? AgentFlowOpacity.muted : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!acceptsEdit)
        .accessibilityAddTraits(isSelected && !isDimmed ? .isSelected : [])
        .accessibilityIdentifier("session-question-option-\(option.id)")
    }

    private func sharedInputAndFooter(
        question: NaraQuestionItem,
        palette: AgentFlowPalette,
        isTightKeyboard: Bool,
        useSideBySideTightLayout: Bool,
        useCompactSpacing: Bool
    ) -> some View {
        let step = state.clampedStepIndex(in: payload)
        let isLast = state.isLastStep(in: payload)
        let isFieldEditable = question.allowsFreeText && acceptsEdit
        let hasOtherText = question.allowsFreeText && !state.trimmedFreeText(for: question).isEmpty
        let canPressPrimary: Bool = {
            guard state.canAdvanceOrSubmit(in: payload) else { return false }
            return isLast ? acceptsSubmit : acceptsEdit
        }()
        let primaryLabel: String = {
            if isSending { return NaraQuestionDockCopy.sendingAction }
            if isFailed && isLast { return NaraQuestionDockCopy.retryAction }
            return state.primaryButtonTitle(in: payload)
        }()
        let isInputFocused = focusedQuestionId == question.id
        let wellStyle = NaraQuestionInputWellStyle.resolve(
            palette: palette,
            colorScheme: colorScheme,
            isPhone: isPhone,
            isEditable: isFieldEditable,
            isFocused: isInputFocused
        )
        let inputShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let wellPrompt: Text? = wellStyle.promptColor.map {
            Text(NaraQuestionDockCopy.freeTextPlaceholder).foregroundStyle($0)
        }
        let isUltraNarrowRow = dockWidth > 0 && dockWidth < 280
        let compactDismissIcon = isTightKeyboard
            || (dockWidth > 0 && dockWidth < 320)
            || (isPhone && (step > 0 || onStop != nil || hasOtherText))
        let compactPrevIcon = isUltraNarrowRow && showsDismiss && onStop != nil
        let buttonSpacing = isUltraNarrowRow ? AgentFlowSpace.u1 : AgentFlowSpace.u2
        let buttonBudget: CGFloat = (step > 0 ? (compactPrevIcon ? 48 : 64) : 0)
            + (showsDismiss ? (compactDismissIcon ? 52 : 138) : 0)
            + (onStop != nil ? 52 : 0)
            + 108
        let showOtherHint = hasOtherText
            && !isTightKeyboard
            && (dockWidth == 0 ? !isPhone : (dockWidth - buttonBudget) >= 110)
        let containerLayout = useSideBySideTightLayout
            ? AnyLayout(HStackLayout(alignment: .center, spacing: AgentFlowSpace.u2))
            : AnyLayout(VStackLayout(alignment: .leading, spacing: useCompactSpacing ? AgentFlowSpace.u1 : AgentFlowSpace.u2))

        return containerLayout {
            if question.allowsFreeText {
                TextField(
                    NaraQuestionDockCopy.freeTextPlaceholder,
                    text: SafeTextInput.binding(
                        get: { state.freeText[question.id] ?? "" },
                        set: { value in
                            state.setFreeText(value, in: question)
                            onUpdateText?(question.id, value)
                        },
                        isLocked: !isFieldEditable
                    ),
                    prompt: wellPrompt,
                    axis: .vertical
                )
                .lineLimit(useCompactSpacing ? 1...2 : 1...4)
                .submitLabel(.return)
                .textFieldStyle(.plain)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .focused($focusedQuestionId, equals: question.id)
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, isTightKeyboard ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                .background {
                    inputShape
                        .fill(wellStyle.fill)
                        .contentShape(inputShape)
                        .onTapGesture {
                            guard isFieldEditable else { return }
                            focusedQuestionId = question.id
                        }
                        .accessibilityHidden(true)
                }
                .overlay {
                    if let border = wellStyle.border {
                        inputShape
                            .strokeBorder(border, lineWidth: wellStyle.borderWidth)
                            .allowsHitTesting(false)
                    }
                }
                .disabled(!isFieldEditable)
                .safeTextInputLocked(!isFieldEditable, isFocused: isInputFocused) {
                    if focusedQuestionId == question.id {
                        focusedQuestionId = nil
                    }
                }
                .accessibilityLabel(NaraQuestionDockCopy.otherAnswerLabel)
                .accessibilityIdentifier("session-question-text-\(question.id)")
            }

            HStack(spacing: buttonSpacing) {
                if step > 0 {
                    Button {
                        focusedQuestionId = nil
                        state.step(by: -1, in: payload)
                    } label: {
                        if compactPrevIcon {
                            Image(systemName: "chevron.left")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                                .contentShape(Rectangle())
                        } else {
                            HStack(spacing: AgentFlowSpace.u1) {
                                Image(systemName: "chevron.left")
                                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                Text(NaraQuestionDockCopy.previousAction)
                                    .font(AgentFlowFont.ui.weight(.medium))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(palette.fg2)
                            .padding(.horizontal, isTightKeyboard ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .contentShape(Rectangle())
                        }
                    }
                    .buttonStyle(.plain)
                    .fixedSize(horizontal: true, vertical: false)
                    .layoutPriority(2)
                    .accessibilityLabel(NaraQuestionDockCopy.previousAction)
                    .accessibilityIdentifier("nara-question-dock-prev")
                }

                if showOtherHint {
                    Text(NaraQuestionDockCopy.otherAnswerHint(multiSelect: question.multiSelect))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .layoutPriority(-1)
                }

                if !useSideBySideTightLayout {
                    Spacer(minLength: 0)
                }

                if showsDismiss, let onDismiss {
                    if compactDismissIcon {
                        Button {
                            focusedQuestionId = nil
                            onDismiss()
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!acceptsSubmit)
                        .accessibilityLabel(NaraQuestionDockCopy.dismissAction)
                        .accessibilityIdentifier("session-question-dismiss")
                    } else {
                        Button {
                            focusedQuestionId = nil
                            onDismiss()
                        } label: {
                            Text(NaraQuestionDockCopy.dismissAction)
                                .lineLimit(1)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .fixedSize(horizontal: true, vertical: false)
                        .layoutPriority(1)
                        .disabled(!acceptsSubmit)
                        .accessibilityIdentifier("session-question-dismiss")
                    }
                }
                if let onStop {
                    Button {
                        focusedQuestionId = nil
                        onStop()
                    } label: {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                            .foregroundStyle(palette.stopFg)
                            .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                            .background(Circle().fill(palette.stopBg))
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .disabled(isStopping)
                    .accessibilityLabel("멈추기")
                    .accessibilityIdentifier("session-question-stop")
                }
                if isOutcomeUncertain && !isLast {
                    Button {
                        focusedQuestionId = nil
                        state.step(by: 1, in: payload)
                    } label: {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Text(NaraQuestionDockCopy.nextAction)
                                .lineLimit(1)
                            Image(systemName: "chevron.right")
                                .font(.system(
                                    size: isPhone ? AgentFlowLayout.phoneNextChevronSize : AgentFlowComponentSize.iconSm,
                                    weight: .semibold
                                ))
                        }
                    }
                    .buttonStyle(
                        AchromaticPrimaryButtonStyle(
                            fillsWidth: false,
                            backgroundMinWidth: isPhone ? AgentFlowLayout.phoneQuestionPrimaryMinWidth : nil,
                            backgroundVerticalInset: isPhone ? AgentFlowLayout.phoneQuestionPrimaryVerticalInset : 0
                        )
                    )
                    .fixedSize(horizontal: true, vertical: false)
                    .layoutPriority(2)
                    .accessibilityIdentifier("session-question-next")
                } else if isOutcomeUncertain {
                    Button {
                        focusedQuestionId = nil
                        onCheckOutcome?()
                    } label: {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            if isCheckingOutcome { ProgressView() }
                            Text(isCheckingOutcome
                                ? SessionQuestionOutcomeCopy.checkingAction
                                : SessionQuestionOutcomeCopy.checkAction)
                                .lineLimit(1)
                        }
                    }
                    .buttonStyle(
                        AchromaticPrimaryButtonStyle(
                            fillsWidth: false,
                            backgroundMinWidth: isPhone ? AgentFlowLayout.phoneQuestionPrimaryMinWidth : nil,
                            backgroundVerticalInset: isPhone ? AgentFlowLayout.phoneQuestionPrimaryVerticalInset : 0
                        )
                    )
                    .fixedSize(horizontal: true, vertical: false)
                    .layoutPriority(2)
                    .disabled(isCheckingOutcome || onCheckOutcome == nil)
                    .accessibilityIdentifier("session-question-check")
                } else {
                    Button {
                        focusedQuestionId = nil
                        let result = state.advanceOrSubmit(in: payload)
                        onSubmit(result)
                    } label: {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            if isSending { ProgressView() }
                            Text(primaryLabel)
                                .lineLimit(1)
                            if !isLast && !isSending {
                                Image(systemName: "chevron.right")
                                    .font(.system(
                                        size: isPhone ? AgentFlowLayout.phoneNextChevronSize : AgentFlowComponentSize.iconSm,
                                        weight: .semibold
                                    ))
                            }
                        }
                    }
                    .buttonStyle(
                        AchromaticPrimaryButtonStyle(
                            fillsWidth: false,
                            backgroundMinWidth: isPhone ? AgentFlowLayout.phoneQuestionPrimaryMinWidth : nil,
                            backgroundVerticalInset: isPhone ? AgentFlowLayout.phoneQuestionPrimaryVerticalInset : 0
                        )
                    )
                    .fixedSize(horizontal: true, vertical: false)
                    .layoutPriority(2)
                    .disabled(!canPressPrimary)
                    .accessibilityIdentifier("session-question-send")
                }
            }
            .fixedSize(horizontal: useSideBySideTightLayout, vertical: false)
        }
        .padding(.top, question.allowsFreeText ? (useCompactSpacing ? AgentFlowSpace.u1 : AgentFlowSpace.u2) : AgentFlowSpace.u1_5)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
