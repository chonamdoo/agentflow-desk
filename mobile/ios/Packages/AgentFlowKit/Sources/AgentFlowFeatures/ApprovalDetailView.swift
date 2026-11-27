import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ApprovalDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let approvalId: String
    private let inbox: InboxStore
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    @State private var reasonOpen = false
    @State private var reason = ""

    public init(
        approvalId: String,
        inbox: InboxStore,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        hostMode: HostMode? = nil
    ) {
        self.approvalId = approvalId
        self.inbox = inbox
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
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
                    EmptyStateCard(title: "확인 요청이 없습니다", detail: "이미 처리됐거나 만료된 요청입니다.")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle(UserFacingCopy.confirmationsTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    @ViewBuilder
    private func content(_ approval: ApprovalRequest, state: InboxState, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .top) {
                Text(approval.title)
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                CardStateBadge(state: .needsYou)
            }
            HStack(spacing: AgentFlowSpace.u3) {
                BotCharacterView(seed: approval.botId, state: .needsYou, size: 38, groundColor: palette.s1)
                VStack(alignment: .leading, spacing: 2) {
                    Text(approval.botName)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("\(approval.actionClass.localizedLabelKo) · \(Self.waitLabel(since: approval.createdAt))")
                        .font(AgentFlowFont.xxs)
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

            AuthoritySummaryCard(
                summary: approval.source == .decisionInbox
                    ? AuthoritySummary(
                        title: "",
                        runId: approval.runId,
                        sha256: "",
                        facts: [
                            AuthorityFact(label: "행동", value: approval.actionClass.localizedLabelKo),
                            AuthorityFact(label: "대상", value: approval.authorityTarget),
                            AuthorityFact(label: "영향", value: approval.reversible ? "되돌릴 수 있음" : "되돌릴 수 없음")
                        ],
                        diagnosticFacts: [
                            AuthorityFact(label: "요청 ID", value: approval.id),
                            AuthorityFact(label: "세션", value: approval.authorityTarget)
                        ]
                    )
                    : AuthoritySummary(
                        title: "",
                        runId: approval.runId,
                        sha256: approval.payloadSha256,
                        facts: Self.verifiedFacts(approval),
                        diagnosticFacts: Self.diagnosticFacts(approval)
                    )
            )

            if let sendPreview = approval.sendPreview {
                OutboundSendPreviewCard(preview: sendPreview)
            }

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

            if approval.sendPreview != nil && !MobileBotActionGate.canApproveOutboundSend(scope: sessionScope, estopActive: estopActive, hostMode: hostMode) {
                InlineNotice(
                    tone: estopActive ? .failed : .needs,
                    icon: "lock.fill",
                    title: sendGateNoticeTitle(),
                    detail: sendGateNoticeDetail()
                )
                .accessibilityIdentifier("outbound-send-gate-notice")
            }

            let phase = phase(for: approval, state: state)
            if case .accepted = phase {
                InlineNotice(tone: .done, icon: "checkmark", title: "접수됨", detail: state.acceptedMessages[approval.id] ?? "접수했습니다. 다음 상태에서 반영됩니다.")
                ResultButton(title: "승인", phase: .awaitingSnapshot) {}
            } else {
                if case .refused(let code) = phase, let refusal = state.refusals[approval.id] {
                    RefusalNoticeBanner(
                        title: "요청이 처리되지 않았습니다",
                        detail: UserFacingCopy.refusalMessageKo(code: code, fallback: refusal.message)
                    )
                }
                ForEach([ApprovalResolution.approve, .narrowScope, .deny].filter { approval.orderedActionButtons.contains($0) }, id: \.self) { resolution in
                    button(resolution, approval: approval, phase: phase, palette: palette)
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard(elevation: .lift2, borderColor: palette.needs.opacity(0.42))
        .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: reasonOpen)
    }

    @ViewBuilder
    private func button(_ resolution: ApprovalResolution, approval: ApprovalRequest, phase: ResultButtonPhase, palette: AgentFlowPalette) -> some View {
        let send = { inbox.send(.decide(approvalId: approval.id, decision: resolution)) }
        let sendGateBlocked = approval.sendPreview != nil && !MobileBotActionGate.canApproveOutboundSend(scope: sessionScope, estopActive: estopActive, hostMode: hostMode)
        let readonlyBlocked = sessionScope == .readonly || estopActive
        switch resolution {
        case .approve:
            ResultButton(
                title: approval.requiresBiometric ? "Face ID로 이번만 승인" : "이번만 승인",
                systemImage: approval.requiresBiometric ? "faceid" : "checkmark",
                phase: phase,
                action: send
            )
            .disabled(sendGateBlocked || readonlyBlocked)
        case .deny:
            denyWithReason(approval, phase: phase, disabled: readonlyBlocked, palette: palette)
        case .narrowScope:
            Button(action: send) {
                Text(approval.narrowerOptionLabel ?? "범위를 좁혀 승인").frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(isWorking(phase) || sendGateBlocked || readonlyBlocked)
        }
    }

    private func sendGateNoticeTitle() -> String {
        if estopActive { return "\(UserFacingCopy.globalHaltLabel) 적용 중" }
        if MobileBotActionGate.isHostBlocked(hostMode) { return "호스트 재개 대기 중" }
        return "보기 전용 기기"
    }

    private func sendGateNoticeDetail() -> String {
        if estopActive { return "전체 봇 멈춤이 켜져 있어 외부 전송을 승인할 수 없습니다." }
        if MobileBotActionGate.isHostBlocked(hostMode) { return "호스트가 재개 대기 상태라 외부 전송을 승인할 수 없습니다." }
        return "승인·검토 권한이 있는 기기에서만 외부 전송을 승인할 수 있습니다."
    }

    @ViewBuilder
    private func denyWithReason(_ approval: ApprovalRequest, phase: ResultButtonPhase, disabled: Bool, palette: AgentFlowPalette) -> some View {
        if reasonOpen {
            TextField("거절 이유", text: $reason, axis: .vertical)
                .lineLimit(2...5)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .padding(AgentFlowSpace.u3)
                .frame(minHeight: 44)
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
            .disabled(isWorking(phase) || disabled)
            .accessibilityIdentifier("deny-send")
        } else {
            Button {
                withAnimation(reduceMotion ? nil : AgentFlowMotion.spring) {
                    reasonOpen = true
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                    Text("거절하고 이유 적기")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(DangerButtonStyle())
            .disabled(isWorking(phase) || disabled)
            .accessibilityIdentifier("deny-open")
        }
        Text("거절 이유는 재작업 지시로 전달됩니다.")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
    }

    static func verifiedFacts(_ approval: ApprovalRequest) -> [AuthorityFact] {
        var facts: [AuthorityFact] = []
        let summary = approval.summary
        facts.append(AuthorityFact(label: "행동", value: approval.actionClass.localizedLabelKo))
        facts.append(AuthorityFact(label: "대상", value: summary?.target ?? approval.authorityTarget))
        if let amount = summary?.amount {
            facts.append(AuthorityFact(label: "금액", value: amount.display))
        }
        facts.append(AuthorityFact(label: "영향", value: approval.reversible ? "되돌릴 수 있음" : "되돌릴 수 없음"))
        if let summary {
            facts.append(AuthorityFact(label: "요청 봇", value: summary.botName))
            facts.append(AuthorityFact(label: "요청 시각", value: summary.createdAt.formatted(date: .abbreviated, time: .shortened)))
        }
        return facts
    }

    static func diagnosticFacts(_ approval: ApprovalRequest) -> [AuthorityFact] {
        let summary = approval.summary
        return [
            AuthorityFact(label: "도구", value: "\(summary?.tool ?? approval.authorityTool) (\(approval.actionClass.rawValue))"),
            AuthorityFact(label: "정책 세대", value: "\(summary?.epoch ?? approval.policyEpoch) · 1회용 확인"),
            AuthorityFact(label: "요청 ID", value: approval.id)
        ]
    }

    private static func waitLabel(since: Date, now: Date = Date()) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(since)) / 60)
        return minutes == 0 ? "방금 도착" : "\(minutes)분 대기"
    }

    private static func ttlLabel(until: Date, now: Date = Date()) -> String {
        let seconds = Int(until.timeIntervalSince(now))
        if seconds <= 0 { return "시간 만료" }
        return "\((seconds + 59) / 60)분 남음"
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
