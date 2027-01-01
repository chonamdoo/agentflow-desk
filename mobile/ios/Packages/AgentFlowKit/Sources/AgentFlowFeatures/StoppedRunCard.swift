import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct StoppedRunCopy {
    let english: Bool

    var notice: String {
        english
            ? "This run stopped when it was moved to another computer or restored from a backup. To continue, ask the bot again."
            : "컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요."
    }

    var cancel: String { english ? "Cancel run" : "실행 취소" }
    var viewOnlyTitle: String { english ? "View-only device" : "보기 전용 기기" }

    var viewOnlyDetail: String {
        english ? "A view-only device cannot cancel a run." : "보기 전용 기기에서는 실행을 취소할 수 없어요."
    }
}

struct StoppedRunCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let approval: ApprovalRequest
    var botPreset: BotProfilePreset? = nil
    let phase: ResultButtonPhase
    let refusal: ApprovalRefusal?
    let viewOnly: Bool
    let english: Bool
    let cancel: () -> Void

    nonisolated static func refusalDetail(_ refusal: ApprovalRefusal, english: Bool) -> String {
        let trimmed = refusal.message.trimmingCharacters(in: .whitespacesAndNewlines)
        if english {
            if refusal.code == "not_accepted" && (trimmed.isEmpty || trimmed == "not_accepted" || UserFacingCopy.containsHangul(trimmed)) {
                return "The server did not accept the cancellation request."
            }
            return trimmed.isEmpty ? "This run was already cancelled or finished." : trimmed
        }
        if refusal.code == "not_accepted" || trimmed == "not_accepted" {
            return UserFacingCopy.refusalMessageKo(code: "not_accepted", fallback: trimmed == "not_accepted" ? "" : trimmed)
        }
        return UserFacingCopy.refusalMessageKo(code: refusal.code, fallback: trimmed)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let copy = StoppedRunCopy(english: english)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u3) {
                BotCharacterView(seed: approval.botId, preset: botPreset, state: .needsYou, size: 38, groundColor: palette.s1)
                Text(approval.botName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                CardStateBadge(state: .needsYou)
            }

            Text(copy.notice)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("stopped-run-notice")

            if !approval.botExplanation.isEmpty {
                BotProseCard(agentName: approval.botName, text: approval.botExplanation)
                    .accessibilityIdentifier("stopped-run-bot-prose")
            }

            if let refusal {
                RefusalNoticeBanner(
                    title: english ? "The request was not processed" : "요청이 처리되지 않았습니다",
                    detail: Self.refusalDetail(refusal, english: english)
                )
                .accessibilityIdentifier("stopped-run-refusal")
            }

            if viewOnly {
                InlineNotice(tone: .needs, icon: "lock.fill", title: copy.viewOnlyTitle, detail: copy.viewOnlyDetail)
            }

            switch phase {
            case .working, .accepted, .awaitingSnapshot:
                ResultButton(title: copy.cancel, phase: phase) {}
                    .accessibilityIdentifier("stopped-run-progress")
            case .idle, .refused:
                Button(action: cancel) {
                    Label(copy.cancel, systemImage: "xmark")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(viewOnly)
                .accessibilityIdentifier("stopped-run-cancel")
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard(elevation: .lift2)
    }
}
