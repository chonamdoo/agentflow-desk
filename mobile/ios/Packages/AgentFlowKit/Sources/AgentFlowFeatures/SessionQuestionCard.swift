import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct SessionQuestionCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let item: SessionUserQuestion
    private let draft: SessionQuestionDraft
    private let phase: SessionQuestionPhase?
    private let blockedReason: String?
    private let send: (ProjectSessionIntent) -> Void
    @FocusState private var focusedQuestionId: String?

    public init(
        item: SessionUserQuestion,
        draft: SessionQuestionDraft,
        phase: SessionQuestionPhase?,
        blockedReason: String?,
        send: @escaping (ProjectSessionIntent) -> Void
    ) {
        self.item = item
        self.draft = draft
        self.phase = phase
        self.blockedReason = blockedReason
        self.send = send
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
        if isArchived { return "보관한 대화에는 답을 보낼 수 없습니다. 보관을 해제한 뒤 답해 주세요." }
        return nil
    }

    private var acceptsInput: Bool {
        blockedReason == nil && (phase?.acceptsInput ?? true)
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if item.status == .pending {
                Label(
                    item.questions.count > 1 ? "질문 \(item.questions.count)개" : "질문",
                    systemImage: "questionmark.bubble"
                )
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.needs)
                ForEach(item.questions) { pendingQuestion($0, palette: palette) }
                footer(palette: palette)
            } else {
                ForEach(item.questions) { settledQuestion($0, palette: palette) }
                if let note = settledNote {
                    Text(note)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .onChange(of: acceptsInput, initial: true) { _, accepts in
            if SafeTextInput.shouldClearFocus(isLocked: !accepts) {
                focusedQuestionId = nil
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session-question-\(item.requestId)")
    }

    private var settledNote: String? {
        switch item.status {
        case .pending, .answered: nil
        case .declined: "거절로 처리되었습니다."
        case .cancelled: "답하지 않고 닫힌 질문입니다."
        case .failed: "질문을 처리하지 못했습니다."
        }
    }

    private func pendingQuestion(_ question: SessionQuestion, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let header = question.header { KindTag(header) }
            Text(question.prompt)
                .font(AgentFlowFont.ui.weight(.medium))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            ForEach(question.options) { option in
                optionButton(option, question: question, palette: palette)
            }
            if question.allowsFreeText {
                TextField(
                    question.numberFormat == nil ? "직접 입력" : "숫자 입력",
                    text: SafeTextInput.binding(
                        get: { draft.freeText[question.id] ?? "" },
                        set: { send(.updateQuestionText(requestId: item.requestId, questionId: question.id, text: $0)) },
                        isLocked: !acceptsInput
                    ),
                    axis: .vertical
                )
                .lineLimit(1...5)
                .textFieldStyle(.plain)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .focused($focusedQuestionId, equals: question.id)
                .padding(.horizontal, AgentFlowSpace.u2_5)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .fill(palette.s2)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                )
                .safeTextInputLocked(!acceptsInput, isFocused: focusedQuestionId == question.id) {
                    if focusedQuestionId == question.id {
                        focusedQuestionId = nil
                    }
                }
                .accessibilityIdentifier("session-question-text-\(question.id)")
            }
            if draft.hasInvalidNumber(in: question) {
                Text(question.numberFormat == .integer
                    ? "정수를 입력해 주세요. 예: 3 또는 1,000"
                    : "숫자를 입력해 주세요. 예: 2.5 또는 1,000")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.failed)
            }
        }
    }

    private func optionButton(
        _ option: SessionQuestionOption,
        question: SessionQuestion,
        palette: AgentFlowPalette
    ) -> some View {
        let isSelected = draft.selected[question.id]?.contains(option.id) == true
        let symbol = question.multiSelect
            ? (isSelected ? "checkmark.square.fill" : "square")
            : (isSelected ? "largecircle.fill.circle" : "circle")
        return Button {
            send(.toggleQuestionOption(requestId: item.requestId, questionId: question.id, optionId: option.id))
        } label: {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
                Image(systemName: symbol)
                    .foregroundStyle(isSelected ? palette.fg : palette.fg3)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(option.label)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                    if let detail = option.detail {
                        Text(detail)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u2_5)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(isSelected ? palette.sel : palette.s2)
            )
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .strokeBorder(isSelected ? palette.fg3 : palette.line, lineWidth: isSelected ? AgentFlowBorder.focus : AgentFlowBorder.hairline)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!acceptsInput)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("session-question-option-\(option.id)")
    }

    @ViewBuilder
    private func footer(palette: AgentFlowPalette) -> some View {
        switch phase {
        case .closed(let message):
            NaraNote(message: "답할 수 없는 질문이에요", reason: message, tone: .neutral)
        case .sent:
            NaraNote(message: "답을 보냈어요", tone: .neutral)
        case .sending, .failed, nil:
            if case .failed(let message) = phase {
                NaraNote(message: "답을 보내지 못했어요", reason: message, tone: .failed)
            }
            if let blockedReason {
                NaraNote(message: "지금은 답할 수 없어요", reason: blockedReason, tone: .neutral)
            } else {
                Text(item.mcpServer.map { "답은 \($0)에 전달됩니다. 답하거나 닫을 때까지 에이전트가 기다립니다." }
                    ?? "답할 때까지 에이전트가 기다립니다. 오래 답하지 않으면 거절로 처리될 수 있습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button {
                focusedQuestionId = nil
                send(.answerQuestion(requestId: item.requestId))
            } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    if phase == .sending { ProgressView() }
                    Text(sendLabel)
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(!acceptsInput || draft.answers(for: item.questions) == nil)
            .accessibilityIdentifier("session-question-send")
            if item.mcpServer != nil {
                Button("답하지 않고 닫기") {
                    focusedQuestionId = nil
                    send(.dismissQuestion(requestId: item.requestId))
                }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!acceptsInput)
                    .accessibilityIdentifier("session-question-dismiss")
            }
        }
    }

    private var sendLabel: String {
        switch phase {
        case .sending: "보내는 중…"
        case .failed: "다시 보내기"
        default: "답 보내기"
        }
    }

    private func settledQuestion(_ question: SessionQuestion, palette: AgentFlowPalette) -> some View {
        let answers = item.answers[question.id] ?? []
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(question.prompt)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text(answers.isEmpty ? "답 없음" : answers.map(question.displayAnswer).joined(separator: ", "))
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(answers.isEmpty ? palette.fg3 : palette.fg)
                .textSelection(.enabled)
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
