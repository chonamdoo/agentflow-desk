import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

extension ApprovalRequest {
    func requesterName(providers: ProviderDirectory) -> String {
        source == .sessionTool ? ComposerModelFormatters.providerDisplayName(botName, providers: providers) : botName
    }
}

public struct ApprovalDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.locale) private var locale
    @Environment(\.providerDirectory) private var providers
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let linkedApprovalId: String
    private let inbox: InboxStore
    private let bots: BotsStore?
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let onOpenApproval: (String) -> Void
    @State private var confirmation: ApprovalRequest?
    @State private var activeConfirmationSheetId: String?
    @State private var requestedId: String?
    @State private var denial: ApprovalRequest?
    @State private var activeDenialSheetId: String?
    @FocusState private var reasonFocused: Bool

    private func confirmationSheetId(_ id: String) -> String { "approval-confirm-\(id)" }
    private func denialSheetId(_ id: String) -> String { "approval-deny-\(id)" }

    private func presentConfirmation(_ approval: ApprovalRequest) {
        let sheetId = confirmationSheetId(approval.id)
        guard let coordinator = sheetCoordinator,
              coordinator.presentSheet(id: sheetId) else { return }
        activeConfirmationSheetId = sheetId
        confirmation = approval
    }

    private func dismissConfirmation() {
        let sheetId = activeConfirmationSheetId ?? confirmation.map { confirmationSheetId($0.id) }
        confirmation = nil
        activeConfirmationSheetId = nil
        if let sheetId {
            sheetCoordinator?.dismissSheet(id: sheetId)
        }
    }

    private func presentDenial(_ approval: ApprovalRequest) {
        let sheetId = denialSheetId(approval.id)
        guard let coordinator = sheetCoordinator,
              coordinator.presentSheet(id: sheetId) else { return }
        activeDenialSheetId = sheetId
        denial = approval
    }

    private func dismissDenial() {
        let sheetId = activeDenialSheetId ?? denial.map { denialSheetId($0.id) }
        denial = nil
        activeDenialSheetId = nil
        if let sheetId {
            sheetCoordinator?.dismissSheet(id: sheetId)
        }
    }

    private var english: Bool {
        if locale != .current { return locale.language.languageCode == "en" }
        return Locale.preferredLanguages.first.map { Locale.Language(identifier: $0).languageCode == "en" } ?? false
    }

    public init(
        approvalId: String,
        inbox: InboxStore,
        bots: BotsStore? = nil,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        onOpenApproval: @escaping (String) -> Void = { _ in }
    ) {
        self.linkedApprovalId = approvalId
        self.inbox = inbox
        self.bots = bots
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.onOpenApproval = onOpenApproval
    }

    private func botPreset(for botId: String) -> BotProfilePreset {
        bots?.state.bots.first { $0.id == botId }?.resolvedAvatarPreset
            ?? BotProfilePreset.resolve(avatarSeed: nil, fallbackKey: botId)
    }

    private var approvalId: String { inbox.state.canonicalApprovalId(linkedApprovalId) }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = inbox.state
        let current = OutboundSendStatus.approval(approvalId, in: state)
        let actionable = state.acceptedMessages[approvalId] == nil ? current : nil
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let approval = current, approval.source == .stoppedRun {
                        StoppedRunCard(
                            approval: approval,
                            botPreset: botPreset(for: approval.botId),
                            phase: Self.phase(for: approval, state: state),
                            refusal: state.refusals[approval.id],
                            viewOnly: sessionScope == .readonly,
                            english: english,
                            cancel: { inbox.send(.decide(approvalId: approval.id, decision: .deny)) }
                        )
                    } else if let approval = current {
                        content(approval, state: state, palette: palette)
                    } else if let message = state.settledMessage(for: approvalId) {
                        let cancelled = state.settledSource(for: approvalId) == .stoppedRun
                        let denied = state.settledDecision(for: approvalId) == .deny
                        let title = cancelled
                            ? (english ? "Cancelled" : "취소됨")
                            : (denied ? "거절됨" : "접수됨")
                        NaraNote(
                            message: title,
                            reason: message,
                            tone: .neutral
                        )
                    } else if let refusal = state.refusals[approvalId] {
                        RefusalNoticeBanner(
                            title: "요청이 처리되지 않았습니다",
                            detail: UserFacingCopy.refusalMessageKo(code: refusal.code, fallback: refusal.message)
                        )
                    } else if state.isLoading || requestedId != approvalId {
                        ProgressView()
                    } else {
                        if let message = state.errorMessage {
                            NaraNote(
                                message: "요청을 불러오지 못했어요",
                                reason: message,
                                tone: .failed,
                                actionTitle: NaraCopy.retryAction,
                                onAction: { inbox.send(.load) }
                            )
                        } else if let warning = state.toolApprovalsWarning {
                            NaraNote(
                                message: "도구 승인 요청을 불러오지 못했어요",
                                reason: warning,
                                tone: .failed,
                                actionTitle: NaraCopy.retryAction,
                                onAction: { inbox.send(.load) }
                            )
                        } else {
                            EmptyStateCard(title: "요청을 찾을 수 없어요", detail: "현재 확인 목록에 이 요청이 없어요.")
                        }
                    }
                    if let message = state.decisionErrors[approvalId] {
                        NaraNote(message: "처리 상태를 확인하세요", reason: message, tone: .failed)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
            }
            if let approval = current, approval.source != .stoppedRun {
                stickyDecisionBar(approval, state: state, palette: palette)
            }
        }
        .screenBackground(palette)
        .task(id: approvalId) {
            if current == nil, !state.isLoading { inbox.send(.load) }
            requestedId = approvalId
        }
        .onDisappear {
            dismissConfirmation()
            dismissDenial()
        }
        .onChange(of: actionable) { _, next in
            if denial != next { dismissDenial() }
        }
        .onChange(of: confirmation.map { shown in actionable.map(shown.isIdentical) ?? false } ?? true) { _, current in
            if !current { dismissConfirmation() }
        }
        #if os(iOS)
        .fullScreenCover(item: $confirmation, onDismiss: dismissConfirmation) { original in
            confirmationSheet(original)
        }
        #else
        .sheet(item: $confirmation, onDismiss: dismissConfirmation) { original in
            confirmationSheet(original)
        }
        #endif
        .sheet(item: $denial, onDismiss: dismissDenial) { original in
            denialSheet(original)
        }
        .navigationTitle(UserFacingCopy.confirmationsTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    @ViewBuilder
    func content(_ approval: ApprovalRequest, state: InboxState, palette: AgentFlowPalette) -> some View {
        let send = OutboundSendStatus(approval: approval, card: state.outboundSends[approval.id])
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .top) {
                Text(approval.title)
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                if !send.isFinished { CardStateBadge(state: .needsYou) }
            }
            HStack(spacing: AgentFlowSpace.u3) {
                BotCharacterView(
                    seed: approval.botId,
                    preset: botPreset(for: approval.botId),
                    state: .needsYou,
                    size: 38,
                    groundColor: palette.s1
                )
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(approval.requesterName(providers: providers))
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(Self.subtitle(for: approval))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                if approval.source != .decisionInbox, !send.isFinished {
                    let ttlTone = approval.requiresBiometric ? palette.failed : palette.needs
                    let ttlTextColor = palette.badgeTextColor(
                        for: approval.requiresBiometric ? .failed : .needs,
                        isDark: colorScheme == .dark
                    )
                    HStack(spacing: AgentFlowSpace.u1) {
                        DsGlyphView(.ci, size: 12, color: ttlTone)
                        Text(Self.ttlLabel(until: approval.expiresAt))
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(ttlTextColor)
                    }
                    .padding(.horizontal, AgentFlowLegacySpace.v9)
                    .padding(.vertical, AgentFlowSpace.u1)
                    .background(Capsule(style: .continuous).fill(ttlTone.opacity(0.13)))
                    .overlay(Capsule(style: .continuous).strokeBorder(ttlTone.opacity(0.26), lineWidth: AgentFlowBorder.hairline))
                }
            }

            if let amount = approval.summary?.amount {
                Text(amount.display)
                    .font(AgentFlowFont.display)
                    .foregroundStyle(palette.fg)
                    .accessibilityLabel("금액 \(amount.display)")
            }

            if let script = approval.skillScript {
                SkillScriptApprovalCard(
                    script: script,
                    runId: approval.runId,
                    policyEpoch: approval.policyEpoch,
                    approvalId: approval.id
                )
            } else {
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
            }

            let unifiedWarning = Self.unifiedWarningModel(for: approval)
            if !unifiedWarning.isEmpty {
                NaraApprovalWarningSlot(model: unifiedWarning)
            }

            if let tool = approval.sessionTool {
                let scannedCommand = NaraInvisibleCharacterScanner.scan(approval.botExplanation)
                Text(verbatim: approval.authorityTarget)
                    .font(AgentFlowFont.ui)
                Text(verbatim: scannedCommand.hasHiddenCharacters ? scannedCommand.annotatedText : approval.botExplanation)
                    .font(AgentFlowFont.ui.monospaced())
                    .textSelection(.enabled)
                if Self.isDesktopOnly(tool) && !approval.isPlanApprovalBlockedByEmptyBody {
                    InlineNotice(tone: .needs, icon: "lock", title: "데스크톱에서 승인해 주세요", detail: "이 기기에서는 이 요청을 승인할 수 없습니다.")
                } else if MobileBotActionGate.isHostBlocked(hostMode) {
                    InlineNotice(tone: .needs, icon: "lock", title: "호스트 재개 대기 중", detail: "호스트가 재개되면 승인할 수 있습니다.")
                }
            } else if approval.skillScript == nil {
                let scannedExplanation = NaraInvisibleCharacterScanner.scan(approval.botExplanation)
                BotProseCard(
                    agentName: approval.requesterName(providers: providers),
                    text: scannedExplanation.hasHiddenCharacters ? scannedExplanation.annotatedText : approval.botExplanation
                )
            }

            if approval.requiresBiometric, !send.replacesDecision {
                InlineNotice(
                    tone: .needs,
                    icon: "faceid",
                    title: "Face ID가 필요합니다",
                    detail: "이 요청은 Face ID로 확인한 뒤에만 승인할 수 있습니다. 음성으로는 승인할 수 없습니다."
                )
            }

            if send.showsSendGate(scope: sessionScope, estopActive: estopActive, hostMode: hostMode) {
                InlineNotice(
                    tone: estopActive ? .failed : .needs,
                    icon: "lock.fill",
                    title: sendGateNoticeTitle(),
                    detail: sendGateNoticeDetail()
                )
                .accessibilityIdentifier("outbound-send-gate-notice")
            }

            if approval.skillScript != nil && sessionScope == .readonly {
                InlineNotice(
                    tone: .needs,
                    icon: "lock",
                    title: "보기 전용 기기",
                    detail: "보기 전용 연결에서는 승인하거나 거절할 수 없어요."
                )
            }

            let phase = Self.phase(for: approval, state: state)
            if send.replacesDecision {
                OutboundSendStatusView(
                    status: send,
                    canAct: MobileBotActionGate.canApproveOutboundSend(scope: sessionScope, estopActive: estopActive, hostMode: hostMode),
                    canCheck: OutboundSendStatus.canCheck(scope: sessionScope),
                    onSend: { inbox.send(.decide(approvalId: approval.id, decision: .approve)) },
                    onCheck: { inbox.send(.checkSend(approvalId: approval.id)) },
                    onOpenApproval: onOpenApproval
                )
            } else if case .accepted = phase {
                let denied = state.settledDecision(for: approval.id) == .deny
                InlineNotice(
                    tone: denied ? .idle : .done,
                    icon: denied ? "xmark.circle" : "checkmark",
                    title: denied ? "거절됨" : "접수됨",
                    detail: state.acceptedMessages[approval.id] ?? (denied ? "요청을 거절했습니다. 다음 상태에서 반영됩니다." : "접수했습니다. 다음 상태에서 반영됩니다.")
                )
            } else if case .refused(let code) = phase, let refusal = state.refusals[approval.id] {
                if code == "remote_unreachable" {
                    InlineNotice(
                        tone: .needs,
                        icon: "clock",
                        title: "결과를 확인하고 있어요",
                        detail: UserFacingCopy.refusalMessageKo(code: code, fallback: refusal.message)
                    )
                } else {
                    RefusalNoticeBanner(
                        title: "요청이 처리되지 않았습니다",
                        detail: UserFacingCopy.refusalMessageKo(code: code, fallback: refusal.message)
                    )
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard(elevation: .lift2)
    }

    static func unifiedWarningModel(for approval: ApprovalRequest) -> NaraApprovalWarningModel {
        var reasons: [NaraApprovalWarningReason] = []
        if let rawWarning = approval.securityWarning?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawWarning.isEmpty {
            let scannedWarning = NaraInvisibleCharacterScanner.scan(rawWarning)
            reasons.append(
                NaraApprovalWarningReason(
                    kind: .securityWarning,
                    title: "보안 경고",
                    summary: "이 요청은 보안 경고가 포함돼 자동 허용에서 제외됐어요. 명령과 대상을 직접 확인하세요.",
                    rawText: rawWarning,
                    hiddenCharacterCount: scannedWarning.count,
                    annotatedText: scannedWarning.hasHiddenCharacters ? scannedWarning.annotatedText : rawWarning
                )
            )
        }
        let bodyScan = NaraInvisibleCharacterScanner.scan("\(approval.title)\n\(approval.authorityTarget)\n\(approval.botExplanation)")
        let hiddenTotal = max(bodyScan.count, approval.rawHiddenCharacterCount)
        if hiddenTotal > 0 {
            reasons.append(
                NaraApprovalWarningReason(
                    kind: .hiddenCharacters,
                    title: "숨은 문자 감지",
                    summary: "화면에 보이지 않는 제어·방향 문자 \(hiddenTotal)개가 포함돼 코드로 표시했어요.",
                    hiddenCharacterCount: hiddenTotal
                )
            )
        }
        if approval.tainted {
            reasons.append(
                NaraApprovalWarningReason(
                    kind: .taintedInput,
                    title: "외부 입력이 섞인 요청",
                    summary: "봇이 읽은 외부 내용이 영향을 줬을 수 있습니다."
                )
            )
        }
        if approval.isPlanApprovalBlockedByEmptyBody {
            reasons.append(
                NaraApprovalWarningReason(
                    kind: .emptyPlanBlocked,
                    title: "빈 계획은 승인할 수 없어요",
                    summary: "계획 본문이 비어 있어 승인이 차단됐어요. 수정 요청하거나 계획을 그만둘 수 있어요."
                )
            )
        }
        return NaraApprovalWarningModel(
            requestId: approval.id,
            reasons: reasons,
            accessibilityIdentifier: "approval-security-warning"
        )
    }

    @ViewBuilder
    private func stickyDecisionBar(_ approval: ApprovalRequest, state: InboxState, palette: AgentFlowPalette) -> some View {
        let send = OutboundSendStatus(approval: approval, card: state.outboundSends[approval.id])
        let phase = Self.phase(for: approval, state: state)
        if !send.replacesDecision, case .accepted = phase {
            EmptyView()
        } else if !send.replacesDecision, !(approval.skillScript != nil && sessionScope == .readonly) {
            let buttonPhase: ResultButtonPhase = {
                if case .refused("remote_unreachable") = phase { return .idle }
                return phase
            }()
            VStack(spacing: 0) {
                Rectangle()
                    .fill(palette.line)
                    .frame(height: AgentFlowBorder.hairline)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if approval.isPlanApproval {
                        planApprovalActions(approval: approval, phase: buttonPhase, palette: palette)
                    } else {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                if approval.orderedActionButtons.contains(.deny) {
                                    button(.deny, approval: approval, phase: buttonPhase, palette: palette)
                                }
                                if approval.orderedActionButtons.contains(.approve) {
                                    button(.approve, approval: approval, phase: buttonPhase, palette: palette)
                                }
                            }
                            VStack(spacing: AgentFlowSpace.u2) {
                                if approval.orderedActionButtons.contains(.approve) {
                                    button(.approve, approval: approval, phase: buttonPhase, palette: palette)
                                }
                                if approval.orderedActionButtons.contains(.deny) {
                                    button(.deny, approval: approval, phase: buttonPhase, palette: palette)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
                .background(palette.bg)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("approval-sticky-decision-bar")
        }
    }

    @ViewBuilder
    private func planApprovalActions(approval: ApprovalRequest, phase: ResultButtonPhase, palette: AgentFlowPalette) -> some View {
        let readonlyBlocked = sessionScope == .readonly || (approval.sessionTool != nil && sessionScope != .standard)
        let hostBlocked = approval.sessionTool != nil && MobileBotActionGate.isHostBlocked(hostMode)
        let approveDisabled = readonlyBlocked || estopActive || hostBlocked || approval.isPlanApprovalBlockedByEmptyBody || !approval.orderedActionButtons.contains(.approve)
        let denyDisabled = isWorking(phase) || readonlyBlocked || (approval.sessionTool == nil && estopActive)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ResultButton(
                title: "승인",
                systemImage: "checkmark",
                phase: phase,
                action: {
                    guard !approval.isPlanApprovalBlockedByEmptyBody else { return }
                    if approval.sessionTool == nil {
                        inbox.send(.decide(approvalId: approval.id, decision: .approve))
                    } else if approval.isExpired(at: Date()) {
                        inbox.send(.load)
                    } else {
                        presentConfirmation(approval)
                    }
                }
            )
            .disabled(approveDisabled)
            .accessibilityIdentifier("plan-approval-approve")

            HStack(spacing: AgentFlowSpace.u2) {
                Button {
                    presentDenial(approval)
                } label: {
                    Text("고쳐 달라고 하기")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(denyDisabled)
                .accessibilityIdentifier("plan-approval-revise")

                Button {
                    inbox.send(.decide(approvalId: approval.id, decision: .deny, reason: "계획 모드를 그만두기로 선택했어요."))
                } label: {
                    Text("그만두기")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(denyDisabled)
                .accessibilityIdentifier("plan-approval-stop")
            }
        }
    }

    @ViewBuilder
    private func button(_ resolution: ApprovalResolution, approval: ApprovalRequest, phase: ResultButtonPhase, palette: AgentFlowPalette) -> some View {
        let send = { inbox.send(.decide(approvalId: approval.id, decision: resolution)) }
        let sendGateBlocked = approval.sendPreview != nil && !MobileBotActionGate.canApproveOutboundSend(scope: sessionScope, estopActive: estopActive, hostMode: hostMode)
        let readonlyBlocked = sessionScope == .readonly || (approval.sessionTool != nil && sessionScope != .standard)
        let approveBlocked = readonlyBlocked || estopActive || (approval.sessionTool != nil && MobileBotActionGate.isHostBlocked(hostMode))
        switch resolution {
        case .approve:
            ResultButton(
                title: approval.skillScript != nil ? "승인하고 쓰기" : (approval.requiresBiometric ? "Face ID로 이번만 승인" : "이번만 승인"),
                systemImage: approval.requiresBiometric ? "faceid" : "checkmark",
                phase: phase,
                action: {
                    if approval.sessionTool == nil {
                        send()
                    } else if approval.isExpired(at: Date()) {
                        inbox.send(.load)
                    } else {
                        presentConfirmation(approval)
                    }
                }
            )
            .disabled(sendGateBlocked || approveBlocked || approval.needsRunScreen)
            .accessibilityIdentifier("approve-once")
        case .deny:
            if approval.skillScript != nil {
                Button(action: send) {
                    Text("쓰지 않기")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(isWorking(phase) || readonlyBlocked || estopActive)
            } else {
                Button {
                    presentDenial(approval)
                } label: {
                    Label(english ? "Reject with a reason" : "거절하고 이유 적기", systemImage: "xmark")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(isWorking(phase) || readonlyBlocked || approval.runAction != nil || approval.needsRunScreen || (approval.sessionTool == nil && estopActive))
                .accessibilityIdentifier("deny-open")
            }
            if approval.runAction != nil || approval.needsRunScreen {
                Text(approval.needsRunScreen ? UserFacingCopy.runApprovalNeedsRunScreen : UserFacingCopy.runApprovalHasNoReject)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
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

    private static func isDesktopOnly(_ tool: SessionToolBinding) -> Bool {
        tool.host.scope != .standard || !tool.mayApprove
    }

    private func canConfirm(_ original: ApprovalRequest) -> Bool {
        let state = inbox.state
        return sessionScope == .standard && !estopActive && !MobileBotActionGate.isHostBlocked(hostMode)
            && original.orderedActionButtons.contains(.approve) && !original.isExpired(at: Date())
            && (state.approvals.first(where: { $0.id == approvalId }).map(original.isIdentical) ?? false) && !state.isLoading
            && !state.pendingSubmissionIds.contains(approvalId) && state.acceptedMessages[approvalId] == nil
    }

    private func confirmationSheet(_ original: ApprovalRequest) -> some View {
        ToolApprovalConfirmationPanel(
            palette: AgentFlowPalette.resolved(for: colorScheme),
            english: english,
            summary: "\(original.authorityTool) · \(original.runId)\n\(original.authorityTarget)",
            input: original.botExplanation,
            canConfirm: canConfirm(original) && !original.isPlanApprovalBlockedByEmptyBody,
            securityWarning: original.securityWarning,
            onApprove: {
                dismissConfirmation()
                guard canConfirm(original), !original.isPlanApprovalBlockedByEmptyBody else {
                    inbox.send(.load)
                    return
                }
                inbox.send(.decide(approvalId: original.id, decision: .approve))
            },
            onCancel: { dismissConfirmation() }
        )
        .presentationBackground(.clear)
    }

    private func reasonBinding(for original: ApprovalRequest) -> Binding<String> {
        let key = ApprovalDraftKey(approval: original)
        return Binding(
            get: { inbox.state.denialDraft(for: original) },
            set: { inbox.send(.updateDenialDraft(key, $0)) }
        )
    }

    private func canDeny(_ original: ApprovalRequest) -> Bool {
        let state = inbox.state
        let allowed = original.sessionTool == nil ? sessionScope != .readonly && !estopActive : sessionScope == .standard
        return allowed && state.denialDraft(for: original).count <= 2000
            && original == state.approvals.first(where: { $0.id == approvalId })
            && !state.pendingSubmissionIds.contains(approvalId) && state.acceptedMessages[approvalId] == nil
    }

    private func denialSheet(_ original: ApprovalRequest) -> some View {
        let working = inbox.state.pendingSubmissionIds.contains(original.id)
        let reason = reasonBinding(for: original)
        return NavigationStack {
                Form {
                    Section {
                        TextField(english ? "Reason for rejection" : "거절 이유", text: reason, axis: .vertical)
                            .lineLimit(1...5)
                            .focused($reasonFocused)
                            .accessibilityIdentifier("deny-reason-field")
                    } footer: {
                        if reason.wrappedValue.count > 2000 {
                            Text(english ? "Use 2,000 characters or fewer." : "2,000자 이내로 적어 주세요.")
                        } else if original.source == .botApproval {
                            Text(english ? "The reason will be sent as a revision request." : "거절 이유는 재작업 지시로 전달됩니다.")
                        }
                    }
                    if let refusal = inbox.state.refusals[original.id] {
                        Text(english ? "Rejection was not accepted (\(refusal.code))." : UserFacingCopy.refusalMessageKo(code: refusal.code, fallback: refusal.message))
                    } else if let message = inbox.state.decisionErrors[original.id] {
                        Text(message)
                    }
                    Text(original.title)
                }
                .scrollDismissesKeyboard(.interactively)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(english ? "Cancel" : "취소") {
                            reason.wrappedValue = ""
                            dismissDenial()
                        }
                            .disabled(working)
                            .accessibilityIdentifier("deny-cancel")
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button(english ? "Reject" : "거절 보내기") {
                            guard canDeny(original) else { return }
                            reasonFocused = false
                            let note = reason.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines)
                            inbox.send(.decide(approvalId: approvalId, decision: .deny, reason: note.isEmpty ? nil : note))
                        }
                        .disabled(!canDeny(original))
                        .accessibilityIdentifier("deny-send")
                    }
                }
                .interactiveDismissDisabled(working)
        }
    }

    static func verifiedFacts(_ approval: ApprovalRequest) -> [AuthorityFact] {
        if let tool = approval.sessionTool {
            return [
                AuthorityFact(label: "도구", value: approval.authorityTool),
                AuthorityFact(label: "위험도", value: UserFacingCopy.toolRiskLevelLabelKo(tool.risk))
            ]
        }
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
            facts.append(AuthorityFact(label: "요청 시각", value: UserFacingCopy.formatDateTimeKo(summary.createdAt, dateStyle: .abbreviated)))
        }
        return facts
    }

    static func diagnosticFacts(_ approval: ApprovalRequest) -> [AuthorityFact] {
        if let tool = approval.sessionTool {
            return [
                AuthorityFact(label: "요청 ID", value: approval.actionId),
                AuthorityFact(label: "승인 ID", value: tool.approvalId),
                AuthorityFact(label: "턴 ID", value: tool.turnId)
            ]
        }
        let summary = approval.summary
        return [
            AuthorityFact(label: "도구", value: "\(summary?.tool ?? approval.authorityTool) (\(approval.actionClass.rawValue))"),
            AuthorityFact(label: "정책 세대", value: "\(summary?.epoch ?? approval.policyEpoch) · 1회용 확인"),
            AuthorityFact(label: "요청 ID", value: approval.id)
        ]
    }

    private static func subtitle(for approval: ApprovalRequest) -> String {
        let lead: String
        if let script = approval.skillScript {
            lead = script.skillName.isEmpty ? script.skillId : script.skillName
        } else {
            lead = approval.sessionTool == nil ? approval.actionClass.localizedLabelKo : approval.authorityTool
        }
        return "\(lead) · \(waitLabel(since: approval.createdAt))"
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

    static func phase(for approval: ApprovalRequest, state: InboxState) -> ResultButtonPhase {
        if state.pendingSubmissionIds.contains(approval.id) {
            let usesFaceId = approval.requiresBiometric && state.pendingDecisions[approval.id] != .deny
            return .working(usesFaceId ? "Face ID 확인 중" : "요청 중")
        }
        if state.acceptedMessages[approval.id] != nil { return .accepted }
        if let refusal = state.refusals[approval.id] { return .refused(code: refusal.code) }
        return .idle
    }
}
