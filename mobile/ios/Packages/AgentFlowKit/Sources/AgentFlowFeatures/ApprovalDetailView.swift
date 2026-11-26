import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// Approval: the app-drawn AgentFlow summary (no band) above the bot's own words. Buttons only
/// report what the server answered; nothing is shown as done before then.
public struct ApprovalDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let approvalId: String
    private let inbox: InboxStore
    @State private var reasonOpen = false
    @State private var reason = ""

    public init(approvalId: String, inbox: InboxStore) {
        self.approvalId = approvalId
        self.inbox = inbox
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = inbox.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let approval = state.approvals.first(where: { $0.id == approvalId }) {
                    content(approval, state: state, palette: palette)
                } else if let message = state.acceptedMessages[approvalId] {
                    InlineNotice(tone: .done, icon: "checkmark", title: "접수됨", detail: message)
                } else {
                    EmptyStateCard(title: "승인 요청이 없습니다", detail: "이미 처리됐거나 만료된 요청입니다.")
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .screenBackground(palette)
        .navigationTitle("승인")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    @ViewBuilder
    private func content(_ approval: ApprovalRequest, state: InboxState, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top) {
            Text(approval.title)
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Spacer(minLength: AgentFlowSpace.u2)
            CardStateBadge(state: .needsYou)
        }
        HStack(spacing: AgentFlowSpace.u3) {
            BotCharacterView(seed: approval.botId, state: .needsYou, size: 38, groundColor: palette.bg)
            VStack(alignment: .leading, spacing: 2) {
                Text(approval.botName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text(approval.source == .botApproval ? "\(approval.runId) · \(Self.waitLabel(since: approval.createdAt))" : approval.runId)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
            if approval.source == .botApproval {
                let ttlTone = approval.requiresBiometric ? palette.failed : palette.needs
                let ttlTextColor = palette.badgeTextColor(
                    for: approval.requiresBiometric ? .failed : .needs,
                    isDark: colorScheme == .dark
                )
                HStack(spacing: 4) {
                    DsGlyphView(.ci, size: 12, color: ttlTone)
                    Text(Self.ttlLabel(until: approval.expiresAt))
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(ttlTextColor)
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 4)
                .background(Capsule(style: .continuous).fill(ttlTone.opacity(0.13)))
                .overlay(Capsule(style: .continuous).strokeBorder(ttlTone.opacity(0.26), lineWidth: 1))
            }
        }

        if let amount = approval.summary?.amount {
            Text(amount.display)
                .font(AgentFlowFont.display)
                .foregroundStyle(palette.fg)
                .accessibilityLabel("금액 \(amount.display)")
        }

        // A Desk inbox request carries no tool, hash or epoch; only what the server sent is shown.
        AuthoritySummaryCard(
            summary: approval.source == .decisionInbox
                ? AuthoritySummary(
                    title: "",
                    runId: approval.runId,
                    cardState: .needsYou,
                    sha256: "",
                    facts: [AuthorityFact(label: "세션", value: approval.authorityTarget)]
                )
                : AuthoritySummary(
                    title: "",
                    runId: approval.runId,
                    cardState: .needsYou,
                    sha256: approval.payloadSha256,
                    facts: Self.verifiedFacts(approval)
                )
        )

        if approval.tainted {
            InlineNotice(tone: .failed, icon: "exclamationmark.triangle", title: "외부 입력이 섞인 요청입니다", detail: "봇이 읽은 외부 내용이 영향을 줬을 수 있습니다.")
        }

        BotProseCard(agentName: approval.botName, text: approval.botExplanation)

        if approval.requiresBiometric {
            InlineNotice(
                tone: .needs,
                icon: "faceid",
                title: "Face ID가 필요합니다",
                detail: "결제와 영구 삭제는 Face ID로 확인한 뒤에만 보냅니다. 음성으로는 승인할 수 없습니다."
            )
        }

        let phase = phase(for: approval, state: state)
        if case .accepted = phase {
            InlineNotice(tone: .done, icon: "checkmark", title: "접수됨", detail: state.acceptedMessages[approval.id] ?? "접수했습니다. 다음 스냅샷에서 반영됩니다.")
            ResultButton(title: "승인", phase: .awaitingSnapshot) {}
        } else {
            if case .refused(let code) = phase, let refusal = state.refusals[approval.id] {
                RefusalNoticeBanner(title: refusal.message, detail: code)
            }
            ForEach([ApprovalResolution.approve, .narrowScope, .deny].filter { approval.orderedActionButtons.contains($0) }, id: \.self) { resolution in
                button(resolution, approval: approval, phase: phase, palette: palette)
            }
        }
    }

    @ViewBuilder
    private func button(_ resolution: ApprovalResolution, approval: ApprovalRequest, phase: ResultButtonPhase, palette: AgentFlowPalette) -> some View {
        let send = { inbox.send(.decide(approvalId: approval.id, decision: resolution)) }
        switch resolution {
        case .approve:
            ResultButton(
                title: approval.requiresBiometric ? "Face ID로 이번만 승인" : "이번만 승인",
                systemImage: approval.requiresBiometric ? "faceid" : nil,
                phase: phase,
                action: send
            )
        case .deny:
            // Both paths forward the note: the inbox as RuntimeResponse.message, a bot approval as
            // the ticket `reason` that becomes a rework instruction on the run.
            denyWithReason(approval, phase: phase, palette: palette)
        case .narrowScope:
            Button(action: send) {
                Text(approval.narrowerOptionLabel ?? "범위를 좁혀 승인").frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(isWorking(phase))
        }
    }

    @ViewBuilder
    private func denyWithReason(_ approval: ApprovalRequest, phase: ResultButtonPhase, palette: AgentFlowPalette) -> some View {
        if reasonOpen {
            TextField("거절 이유", text: $reason, axis: .vertical)
                .lineLimit(2...5)
                .font(AgentFlowFont.ui)
                .padding(AgentFlowSpace.u3)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                .accessibilityIdentifier("deny-reason-field")
            Button {
                let note = String(reason.trimmingCharacters(in: .whitespacesAndNewlines).prefix(2000))
                inbox.send(.decide(approvalId: approval.id, decision: .deny, reason: note.isEmpty ? nil : note))
            } label: {
                Text("거절 보내기").frame(maxWidth: .infinity)
            }
            .buttonStyle(DangerButtonStyle())
            .disabled(isWorking(phase))
            .accessibilityIdentifier("deny-send")
        } else {
            Button { reasonOpen = true } label: {
                HStack(spacing: 6) {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                    Text("거절하고 이유 적기")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(DangerButtonStyle())
            .disabled(isWorking(phase))
            .accessibilityIdentifier("deny-open")
        }
        Text("거절 이유는 재작업 지시로 전달됩니다.")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
    }

    /// 검증 요약 rows. With a server summary every row is the server's own record; without one only
    /// the fields the approval list itself carried are shown.
    static func verifiedFacts(_ approval: ApprovalRequest) -> [AuthorityFact] {
        var facts: [AuthorityFact] = []
        let summary = approval.summary
        facts.append(AuthorityFact(label: "tool", value: "\(summary?.tool ?? approval.authorityTool) (\(approval.actionClass.rawValue))"))
        facts.append(AuthorityFact(label: "target", value: summary?.target ?? approval.authorityTarget))
        if let amount = summary?.amount {
            facts.append(AuthorityFact(label: "금액", value: amount.display))
        }
        facts.append(AuthorityFact(label: "되돌리기", value: approval.reversible ? "가능" : "불가"))
        facts.append(AuthorityFact(label: "epoch", value: "\(summary?.epoch ?? approval.policyEpoch) · CAS single-use"))
        if let summary {
            facts.append(AuthorityFact(label: "봇", value: summary.botName))
            facts.append(AuthorityFact(label: "요청 시각", value: summary.createdAt.formatted(date: .abbreviated, time: .shortened)))
        }
        return facts
    }

    private static func waitLabel(since: Date, now: Date = Date()) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(since)) / 60)
        return minutes == 0 ? "방금 도착" : "\(minutes)분 대기"
    }

    private static func ttlLabel(until: Date, now: Date = Date()) -> String {
        let seconds = Int(until.timeIntervalSince(now))
        if seconds <= 0 { return "TTL 만료" }
        return "TTL \((seconds + 59) / 60)분"
    }

    private func isWorking(_ phase: ResultButtonPhase) -> Bool {
        if case .working = phase { return true }
        return false
    }

    private func phase(for approval: ApprovalRequest, state: InboxState) -> ResultButtonPhase {
        if state.pendingSubmissionIds.contains(approval.id) {
            return .working(approval.requiresBiometric ? "Face ID 확인 중" : "요청 중")
        }
        if state.acceptedMessages[approval.id] != nil { return .accepted }
        if let refusal = state.refusals[approval.id] { return .refused(code: refusal.code) }
        return .idle
    }
}
