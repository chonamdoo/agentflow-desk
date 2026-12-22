import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorkTaskReviewCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let review: WorkTaskReview
    let blockedReason: String?
    let isSending: Bool
    let isSent: Bool
    let errorMessage: String?
    let answer: (WorkTaskAnswer) -> Void
    @State private var chosen: String?
    @State private var comment = ""

    private var note: String? {
        let text = comment.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }

    private var acceptsInput: Bool { blockedReason == nil && !isSending && !isSent }

    private var heading: String {
        if case .send = review { "보내기 전에 확인" } else { "결과 확인" }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(heading)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.needs)
            Text(title)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
            content(palette)
            if isSent {
                InlineNotice(tone: .done, icon: "checkmark.circle", title: "답을 보냈습니다")
            } else {
                footer(palette)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work-task-review")
    }

    @ViewBuilder
    private func content(_ palette: AgentFlowPalette) -> some View {
        switch review {
        case .choice(let summary, let choices):
            if let summary { summaryText(summary, palette) }
            ForEach(choices) { choice in
                choiceButton(choice, palette)
                WorkDocumentView(document: choice.document, title: choice.title)
            }
        case .approval(let summary, let document):
            if let summary { summaryText(summary, palette) }
            WorkDocumentView(document: document, title: title)
        case .send(let send):
            WorkSendFacts(send: send)
        }
    }

    private func summaryText(_ summary: String, _ palette: AgentFlowPalette) -> some View {
        Text(summary)
            .font(AgentFlowFont.ui)
            .foregroundStyle(palette.fg2)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func choiceButton(_ choice: WorkChoice, _ palette: AgentFlowPalette) -> some View {
        let isSelected = chosen == choice.id
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return Button { chosen = choice.id } label: {
            HStack(spacing: AgentFlowSpace.u2_5) {
                Image(systemName: isSelected ? "largecircle.fill.circle" : "circle")
                    .foregroundStyle(isSelected ? palette.needs : palette.fg3)
                Text(choice.title)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u2_5)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
            .background(shape.fill(isSelected ? palette.s3 : palette.s2))
            .overlay(shape.strokeBorder(isSelected ? palette.needs : palette.line2, lineWidth: AgentFlowBorder.hairline))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!acceptsInput)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("work-choice-\(choice.id)")
    }

    @ViewBuilder
    private func footer(_ palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
        if let blockedReason { InlineNotice(title: "지금은 답할 수 없습니다", detail: blockedReason) }
        if let errorMessage { RefusalNoticeBanner(title: "답을 보내지 못했습니다", detail: errorMessage) }
        TextField("고칠 점", text: $comment, axis: .vertical)
            .lineLimit(1...4)
            .textFieldStyle(.plain)
            .font(AgentFlowFont.ui)
            .foregroundStyle(palette.fg)
            .padding(.horizontal, AgentFlowSpace.u2_5)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
            .background(shape.fill(palette.s2))
            .overlay(shape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
            .disabled(!acceptsInput)
            .accessibilityIdentifier("work-task-comment")
        switch review {
        case .choice:
            accept("이 결과로 정하기", chosen.map(WorkTaskAnswer.choose))
            decline("고쳐 달라고 하기", note.map(WorkTaskAnswer.revise))
        case .approval:
            accept("승인", .approve)
            decline("고쳐 달라고 하기", note.map { .deny($0) })
        case .send:
            accept("보내기 승인", .approve)
            decline("보내지 않기", .deny(note))
        }
    }

    private func accept(_ label: String, _ value: WorkTaskAnswer?) -> some View {
        Button { value.map(answer) } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                if isSending { ProgressView() }
                Text(label)
            }
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
        .disabled(!acceptsInput || value == nil)
        .accessibilityIdentifier("work-task-accept")
    }

    private func decline(_ label: String, _ value: WorkTaskAnswer?) -> some View {
        Button(label) { value.map(answer) }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(!acceptsInput || value == nil)
            .accessibilityIdentifier("work-task-decline")
    }
}

struct WorkSendFacts: View {
    @Environment(\.colorScheme) private var colorScheme
    let send: WorkSend

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            fact("보내는 계정", send.account)
            fact("받는 곳 \(send.recipients.count)", send.recipients.joined(separator: "\n"))
            fact("제목", send.subject ?? "없음")
            if let threadId = send.threadId { fact("이어지는 글", threadId) }
            fact("본문", send.body)
        }
        .textSelection(.enabled)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work-send-facts")
    }

    private func fact(_ label: String, _ value: String) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            Text(label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            Text(value)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkTaskOutcomeCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let outcome: WorkTaskOutcome

    var body: some View {
        switch outcome.review {
        case .choice(_, let choices):
            if let choice = choices.first(where: { $0.id == outcome.chosenId }) {
                card("정한 결과", title: choice.title) { WorkDocumentView(document: choice.document, title: choice.title) }
            }
        case .approval(_, let document):
            card("정한 결과", title: outcome.title) { WorkDocumentView(document: document, title: outcome.title) }
        case .send(let send):
            card("보낸 내용", title: nil) { WorkSendFacts(send: send) }
        case nil:
            EmptyView()
        }
    }

    private func card(_ heading: String, title: String?, @ViewBuilder content: () -> some View) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(heading)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
            if let title {
                Text(title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
            }
            content()
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work-task-outcome")
    }
}

struct ProposedPlan: View {
    @Environment(\.colorScheme) private var colorScheme
    let tasks: [WorkTask]
    let plans: [WorkPlan]
    @State private var opened: Set<String> = []

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let readable = Set(plans.map(\.batchId))
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            SectionHeading(text: "승인할 계획")
                .padding(.vertical, AgentFlowSpace.u2)
            InlineNotice(icon: "desktopcomputer", title: "Mac에서 승인해 주세요", detail: "휴대폰에서는 계획을 볼 수만 있어요.")
            ForEach(plans) { plan in
                ForEach(plan.items) { item in row(item, key: "\(plan.batchId)/\(item.ref)", palette) }
            }
            ForEach(tasks.filter { task in task.batchId.map { !readable.contains($0) } ?? true }) { task in
                Text(task.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .accessibilityIdentifier("work-plan-title-\(task.id)")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work-plan")
    }

    @ViewBuilder
    private func row(_ item: WorkPlanItem, key: String, _ palette: AgentFlowPalette) -> some View {
        let isOpen = opened.contains(key)
        Button { opened.formSymmetricDifference([key]) } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(item.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    if !item.note.isEmpty {
                        Text(item.note)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                    }
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: isOpen ? "chevron.up" : "chevron.down")
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                    .accessibilityHidden(true)
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint(isOpen ? "내용 접기" : "내용 보기")
        .accessibilityIdentifier("work-plan-\(item.ref)")
        if isOpen {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(item.goal)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .accessibilityIdentifier("work-plan-goal-\(item.ref)")
                if let check = item.check { code("검사 명령", check, palette) }
                if !item.files.isEmpty { code("고칠 파일", item.files.joined(separator: "\n"), palette) }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        Divider().overlay(palette.line)
    }

    @ViewBuilder
    private func code(_ label: String, _ text: String, _ palette: AgentFlowPalette) -> some View {
        Text(label)
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg2)
        Text(text)
            .font(AgentFlowFont.monoXxs)
            .foregroundStyle(palette.fg)
            .textSelection(.enabled)
    }
}
