import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct SessionQuestionCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let item: SessionUserQuestion
    private let draft: SessionQuestionDraft
    private let phase: SessionQuestionPhase?
    private let blockedReason: String?
    private let isEditLockedOverride: Bool?
    private let dockStateOverride: Binding<NaraQuestionDockState>?
    private let isCompactLandscape: Bool?
    private let viewportHeight: CGFloat
    private let isStopping: Bool
    private let onStop: (() -> Void)?
    private let onCheckOutcome: (() -> Void)?
    private let send: (ProjectSessionIntent) -> Void
    @State private var localDockState = NaraQuestionDockState()

    public init(
        item: SessionUserQuestion,
        draft: SessionQuestionDraft,
        phase: SessionQuestionPhase?,
        blockedReason: String?,
        isEditLocked: Bool? = nil,
        dockState: Binding<NaraQuestionDockState>? = nil,
        isCompactLandscape: Bool? = nil,
        viewportHeight: CGFloat = 0,
        isStopping: Bool = false,
        onStop: (() -> Void)? = nil,
        onCheckOutcome: (() -> Void)? = nil,
        send: @escaping (ProjectSessionIntent) -> Void
    ) {
        self.item = item
        self.draft = draft
        self.phase = phase
        self.blockedReason = blockedReason
        self.isEditLockedOverride = isEditLocked
        self.dockStateOverride = dockState
        self.isCompactLandscape = isCompactLandscape
        self.viewportHeight = viewportHeight
        self.isStopping = isStopping
        self.onStop = onStop
        self.onCheckOutcome = onCheckOutcome
        self.send = send
    }

    public static func editLocked(
        sessionScope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isArchived: Bool
    ) -> Bool {
        sessionScope == nil
            || sessionScope != .standard
            || estopActive
            || hostMode == .quarantine
            || hostMode == .adopting
            || isArchived
    }

    public static func blockedReason(
        sessionScope: MobileScope?,
        isConnected: Bool,
        estopActive: Bool,
        hostMode: HostMode?,
        isArchived: Bool
    ) -> String? {
        if !isConnected || sessionScope == nil {
            return "Nara 연결이 끊겨 답을 보낼 수 없습니다. 다시 연결한 뒤 답해 주세요."
        }
        if sessionScope != .standard {
            return "보기 전용으로 연결된 기기에서는 질문에 답할 수 없습니다."
        }
        if estopActive { return "전체 정지 중에는 답을 보낼 수 없습니다." }
        if hostMode == .quarantine || hostMode == .adopting {
            return "호스트 점검 중에는 답을 보낼 수 없습니다."
        }
        if isArchived { return "보관한 대화에는 답할 수 없습니다. 보관을 해제한 뒤 답해 주세요." }
        return nil
    }

    private var payload: NaraQuestionDockPayload {
        NaraQuestionDockPayload.from(userQuestion: item)
    }

    private var acceptsEdit: Bool {
        let editLocked = isEditLockedOverride ?? (blockedReason != nil)
        return !editLocked && (phase?.acceptsInput ?? true)
    }

    private var acceptsSubmit: Bool {
        blockedReason == nil && (phase?.acceptsInput ?? true)
    }

    private var settledNote: String? {
        switch item.status {
        case .pending, .answered: return nil
        case .declined: return "거절로 처리되었습니다."
        case .cancelled: return "답하지 않고 닫힌 질문입니다."
        case .failed: return "질문을 처리하지 못했습니다."
        }
    }

    private var phaseNotice: (text: String, isFailure: Bool)? {
        switch phase {
        case .failed(let message):
            return (message, true)
        case .uncertain(let checkState, let message):
            return (message, checkState != .checking)
        case .sending, .sent, .closed, nil:
            return nil
        }
    }

    private var isFailed: Bool {
        if case .failed = phase { return true }
        return false
    }

    private var isOutcomeUncertain: Bool {
        phase?.isUncertainOutcome ?? false
    }

    private var isCheckingOutcome: Bool {
        phase?.isCheckingOutcome ?? false
    }

    private var stateBinding: Binding<NaraQuestionDockState> {
        dockStateOverride ?? $localDockState
    }

    public var body: some View {
        Group {
            if item.status != .pending {
                let lines = item.questions.map { question in
                    let values = item.answers[question.id] ?? []
                    let text = values.map(question.displayAnswer).joined(separator: ", ")
                    return NaraQuestionAnswerLine(question: question.prompt, answer: text)
                }
                if item.status == .cancelled && lines.allSatisfy({ $0.answer.isEmpty }) {
                    NaraNote(message: settledNote ?? NaraQuestionDockCopy.closedNotice, tone: .neutral)
                        .accessibilityIdentifier("session-question-\(item.requestId)")
                } else {
                    NaraQuestionSummaryCard(lines: lines, note: settledNote)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("session-question-\(item.requestId)")
                }
            } else if case .closed(let message) = phase {
                NaraNote(message: message.isEmpty ? NaraQuestionDockCopy.closedNotice : message, tone: .neutral)
                    .accessibilityIdentifier("session-question-\(item.requestId)")
            } else if case .sent = phase {
                let stateLines = stateBinding.wrappedValue.answerSummaryLines(for: payload)
                let lines: [NaraQuestionAnswerLine] = {
                    if stateLines.contains(where: { !$0.answer.isEmpty }) {
                        return stateLines
                    }
                    if let draftAnswers = draft.answers(for: item.questions) {
                        return item.questions.map { question in
                            let values = draftAnswers[question.id] ?? []
                            let text = values.map(question.displayAnswer).joined(separator: ", ")
                            return NaraQuestionAnswerLine(question: question.prompt, answer: text)
                        }
                    }
                    return item.questions.map { question in
                        let values = item.answers[question.id] ?? []
                        let text = values.map(question.displayAnswer).joined(separator: ", ")
                        return NaraQuestionAnswerLine(question: question.prompt, answer: text)
                    }
                }()
                NaraQuestionSummaryCard(lines: lines, note: "답을 보냈어요")
                    .accessibilityIdentifier("session-question-\(item.requestId)")
            } else {
                let currentPayload = payload
                NaraQuestionDock(
                    payload: currentPayload,
                    state: stateBinding,
                    isLocked: !acceptsEdit,
                    isSendLocked: !acceptsSubmit,
                    isSending: phase == .sending,
                    isStopping: isStopping,
                    isFailed: isFailed,
                    phaseNotice: phaseNotice?.text,
                    phaseIsFailure: phaseNotice?.isFailure ?? false,
                    blockedReason: blockedReason,
                    showsDismiss: item.mcpServer != nil,
                    isOutcomeUncertain: isOutcomeUncertain,
                    isCheckingOutcome: isCheckingOutcome,
                    isCompactLandscape: isCompactLandscape,
                    viewportHeight: viewportHeight,
                    onToggleOption: { questionId, optionId in
                        send(.toggleQuestionOption(requestId: item.requestId, questionId: questionId, optionId: optionId))
                    },
                    onUpdateText: { questionId, text in
                        send(.updateQuestionText(requestId: item.requestId, questionId: questionId, text: text))
                    },
                    onSubmit: { result in
                        guard case .submitRespond = result else { return }
                        for question in currentPayload.questions {
                            let desiredText = stateBinding.wrappedValue.freeText[question.id] ?? ""
                            if (draft.freeText[question.id] ?? "") != desiredText {
                                send(.updateQuestionText(requestId: item.requestId, questionId: question.id, text: desiredText))
                            }
                            let desiredSelected = stateBinding.wrappedValue.selected[question.id] ?? []
                            let currentSelected = draft.selected[question.id] ?? []
                            if currentSelected != desiredSelected {
                                if question.multiSelect {
                                    for removed in currentSelected where !desiredSelected.contains(removed) {
                                        send(.toggleQuestionOption(requestId: item.requestId, questionId: question.id, optionId: removed))
                                    }
                                    for added in desiredSelected where !currentSelected.contains(added) {
                                        send(.toggleQuestionOption(requestId: item.requestId, questionId: question.id, optionId: added))
                                    }
                                } else if desiredText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                                          let chosen = desiredSelected.first,
                                          question.options.contains(where: { $0.id == chosen }) {
                                    send(.toggleQuestionOption(requestId: item.requestId, questionId: question.id, optionId: chosen))
                                }
                            }
                        }
                        send(.answerQuestion(requestId: item.requestId))
                    },
                    onCheckOutcome: onCheckOutcome,
                    onStop: onStop,
                    onDismiss: item.mcpServer != nil ? {
                        send(.dismissQuestion(requestId: item.requestId))
                    } : nil
                )
                .onChange(of: draft, initial: true) { _, latestDraft in
                    var synced = stateBinding.wrappedValue
                    var changed = false
                    for question in currentPayload.questions {
                        if let values = latestDraft.selected[question.id], synced.selected[question.id] != values {
                            synced.selected[question.id] = values
                            changed = true
                        }
                        if let text = latestDraft.freeText[question.id], synced.freeText[question.id] != text {
                            synced.freeText[question.id] = text
                            changed = true
                        }
                    }
                    if changed {
                        stateBinding.wrappedValue = synced
                    }
                }
            }
        }
    }
}
