import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerUsageSource: Sendable {
    let profile: RemoteHostProfile
    let repository: any ComposerUsageRepository
    let compactionRepository: (any SessionCompactionPolicyRepository)?
    let estopActive: Bool
    let hostMode: HostMode?
    let workspace: WorkspaceClient?
    let generation: UInt64
    let isConnected: Bool

    init(
        profile: RemoteHostProfile,
        repository: any ComposerUsageRepository,
        compactionRepository: (any SessionCompactionPolicyRepository)? = nil,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        workspace: WorkspaceClient? = nil,
        generation: UInt64 = 0,
        isConnected: Bool = true
    ) {
        self.profile = profile
        self.repository = repository
        self.compactionRepository = compactionRepository ?? (repository as? any SessionCompactionPolicyRepository)
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.workspace = workspace
        self.generation = generation
        self.isConnected = isConnected
    }

    var canMutateCompaction: Bool {
        BotDashboardMemoryPolicy.canMutate(
            scope: profile.scope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: isConnected
        )
    }

    var mutationDisabledReason: String? {
        BotDashboardMemoryPolicy.mutationDisabledReasonKo(
            scope: profile.scope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: isConnected
        )
    }

    static func sessionID(for target: ComposerModelTarget?, roomID: String?) -> String? {
        if let roomID { return roomID.isEmpty ? nil : "room:\(roomID)" }
        switch target {
        case .session(let id): return id.isEmpty ? nil : id
        case .bot(let id): return id.isEmpty ? nil : "bot:\(id)"
        case nil: return nil
        }
    }
}

private struct ComposerUsageKey: EnvironmentKey {
    static let defaultValue: ComposerUsageSource? = nil
}

extension EnvironmentValues {
    var composerUsageSource: ComposerUsageSource? {
        get { self[ComposerUsageKey.self] }
        set { self[ComposerUsageKey.self] = newValue }
    }
}

public struct ContextUsageDetailPanel: View {
    @Environment(\.colorScheme) private var colorScheme
    private let scope: ComposerUsageScope
    private let usage: ComposerUsage
    private let isStale: Bool
    private let busy: Bool
    private let canMutate: Bool
    private let mutationDisabledReason: String?
    private let compactionRepository: (any SessionCompactionPolicyRepository)?
    private let compactionPhase: SessionCompactionPhase?
    private let onCompactNow: ((ComposerUsageScope) -> Bool)?
    private let onRefreshUsage: () -> Void
    @State private var actionController = ComposerCompactionActionController()
    @State private var thresholdDraft: String
    @State private var pendingCompactScope: ComposerUsageScope?
    @FocusState private var thresholdFieldFocused: Bool

    public init(
        scope: ComposerUsageScope,
        usage: ComposerUsage,
        isStale: Bool = false,
        busy: Bool = false,
        canMutate: Bool = true,
        mutationDisabledReason: String? = nil,
        compactionRepository: (any SessionCompactionPolicyRepository)? = nil,
        compactionPhase: SessionCompactionPhase? = nil,
        onCompactNow: ((ComposerUsageScope) -> Bool)? = nil,
        onRefreshUsage: @escaping () -> Void = {}
    ) {
        self.scope = scope
        self.usage = usage
        self.isStale = isStale
        self.busy = busy
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.compactionRepository = compactionRepository
        self.compactionPhase = compactionPhase
        self.onCompactNow = onCompactNow
        self.onRefreshUsage = onRefreshUsage
        let initialThreshold = usage.compaction?.thresholdPercent.map(String.init) ?? "70"
        _thresholdDraft = State(initialValue: initialThreshold)
    }

    private var isReducerCompacting: Bool {
        if case .busy = compactionPhase {
            return true
        }
        return false
    }

    private var supportsSessionCompactionControls: Bool {
        !scope.sessionID.hasPrefix("bot:") && !scope.sessionID.hasPrefix("room:")
    }

    private var parsedThresholdPercent: Int? {
        let trimmed = thresholdDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.allSatisfy(\.isNumber), let value = Int(trimmed), (1...100).contains(value) else {
            return nil
        }
        return value
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let percentLabel = usage.percent.map { $0.formatted(.number.precision(.fractionLength(0))) + "%" } ?? "미확인"
        let usageBadgeText: String = {
            if usage.isObservedZero { return "관측됨 · 0 토큰" }
            if usage.isObserved { return "관측됨" }
            return "사용량 미확인"
        }()
        let usageBadgeTone: StatusTone = usage.isObserved ? .done : .idle

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("대화 문맥 · \(percentLabel)")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        if let model = usage.model, !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Text("모델: \(model)")
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("context-usage-model")
                        }
                    }
                    Spacer(minLength: 0)
                    StatusPill(text: usageBadgeText, tone: usageBadgeTone)
                        .accessibilityIdentifier("context-usage-status-pill")
                }

                if isStale {
                    NaraNote(
                        message: "이전 사용량 표시 중",
                        reason: "새로고침하지 못해 마지막으로 확인된 사용량을 표시합니다.",
                        tone: .offline
                    )
                }

                if !usage.isObserved {
                    NaraNote(
                        message: "사용량 미확인",
                        reason: "제공자가 현재 턴의 토큰 사용량을 아직 보고하지 않았습니다. 0 토큰과 구별됩니다.",
                        tone: .neutral
                    )
                    .accessibilityIdentifier("context-usage-unknown-notice")
                }

                NaraNum(
                    label: "대화 문맥",
                    value: usage.isObserved ? usage.percent.map { $0.formatted(.number.precision(.fractionLength(0))) } : nil,
                    unit: usage.isObserved && usage.percent != nil ? "%" : nil,
                    comparison: usage.contextWindowTokens.map { "전체 \($0.formatted()) 토큰" },
                    ratio: usage.isObserved ? usage.percent.map { $0 / 100 } : nil,
                    sampledAt: isStale ? "이전 값 표시 중" : nil,
                    failed: false
                )

                VStack(spacing: AgentFlowSpace.u2) {
                    LabeledContent("사용한 토큰", value: usage.isObserved ? (usage.usedTokens?.formatted() ?? "—") : "미확인")
                        .accessibilityIdentifier("context-usage-used-tokens")
                    LabeledContent("남은 토큰", value: usage.isObserved ? (usage.remainingTokens?.formatted() ?? "—") : "미확인")
                        .accessibilityIdentifier("context-usage-remaining-tokens")
                    LabeledContent("전체 문맥 창", value: usage.contextWindowTokens?.formatted() ?? "미확인")
                        .accessibilityIdentifier("context-usage-window-tokens")
                }
                .font(AgentFlowFont.xxs)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                if let compaction = usage.compaction {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text("조기 압축 정책")
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            StatusPill(
                                text: compaction.sourceLabelKo,
                                tone: compaction.hasSessionOverride ? .running : .idle
                            )
                            .accessibilityIdentifier("context-compaction-source-pill")
                        }

                        LabeledContent("조기 압축 주체", value: compaction.ownerLabelKo)
                            .font(AgentFlowFont.xxs)
                            .accessibilityIdentifier("context-compaction-owner")

                        if let inherited = compaction.inheritedFrom, !inherited.isEmpty {
                            LabeledContent("상속 출처", value: inherited)
                                .font(AgentFlowFont.xxs)
                        }

                        if let pct = compaction.thresholdPercent {
                            let tokensDetail = compaction.thresholdTokens.map { " (\($0.formatted()) 토큰)" } ?? ""
                            let triggerDetail = compaction.wouldTrigger == true ? " · 기준 도달" : ""
                            LabeledContent("자동 압축 기준", value: "\(pct)%\(tokensDetail)\(triggerDetail)")
                                .font(AgentFlowFont.xxs)
                                .accessibilityIdentifier("context-compaction-threshold")
                        } else if compaction.source == "desk_bot_window" {
                            LabeledContent(
                                "자동 압축 기준",
                                value: "최근 \(compaction.recentMessagesWindow ?? 20)개 유지 · 전역 기준 미적용"
                            )
                            .font(AgentFlowFont.xxs)
                            .accessibilityIdentifier("context-compaction-threshold")
                        } else {
                            LabeledContent("자동 압축 기준", value: "제공자 기본 기준")
                                .font(AgentFlowFont.xxs)
                                .accessibilityIdentifier("context-compaction-threshold")
                        }

                        let countsValue: String = {
                            if compaction.countStatus == "unknown" {
                                return "미확인 (과거 요약 미기록)"
                            }
                            if compaction.owner.lowercased() == "desk" {
                                let partialSuffix = compaction.countStatus == "partial" ? " · 이전 미기록" : ""
                                return "Nara \(compaction.deskCompactCount) · 제공자 \(compaction.providerCompactCount) · 합계 \(compaction.totalCompactCount)\(partialSuffix)"
                            }
                            return "자동 \(compaction.autoCompactCount) · 수동 \(compaction.manualCompactCount) · 합계 \(compaction.totalCompactCount)"
                        }()
                        LabeledContent("압축 호출 횟수", value: countsValue)
                            .font(AgentFlowFont.xxs)
                            .accessibilityIdentifier("context-compaction-counts")

                        if supportsSessionCompactionControls {
                            let isBusy = actionController.isMutating || isReducerCompacting
                            let canEditControls = canMutate && compactionRepository != nil && !isBusy
                            let canCompactControls = canMutate && (onCompactNow != nil || compactionRepository != nil) && !isBusy && !busy

                            Divider()

                            HStack(spacing: AgentFlowSpace.u2) {
                                TextField(
                                    "1~100",
                                    text: SafeTextInput.binding($thresholdDraft, isLocked: !canEditControls)
                                )
                                .font(AgentFlowFont.monoSmall)
                                .focused($thresholdFieldFocused)
                                .padding(.horizontal, AgentFlowSpace.u2_5)
                                .frame(minHeight: 44)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                        .fill(palette.s2)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                                )
                                .safeTextInputLocked(!canEditControls, isFocused: thresholdFieldFocused) {
                                    thresholdFieldFocused = false
                                }
                                .accessibilityLabel("세션 자동 압축 임계값(%)")
                                .accessibilityIdentifier("context-compaction-threshold-field")

                                Button("임계값 적용") {
                                    guard let pct = parsedThresholdPercent else { return }
                                    thresholdFieldFocused = false
                                    Task {
                                        let ok = await actionController.updatePolicy(
                                            scope: scope,
                                            mode: .custom,
                                            thresholdPercent: pct,
                                            canMutate: canMutate,
                                            disabledReason: mutationDisabledReason,
                                            repository: compactionRepository
                                        )
                                        if ok { onRefreshUsage() }
                                    }
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .disabled(!canEditControls || parsedThresholdPercent == nil)
                                .accessibilityIdentifier("context-compaction-apply-button")
                            }

                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                                Button("제공자 위임") {
                                    thresholdFieldFocused = false
                                    Task {
                                        let ok = await actionController.updatePolicy(
                                            scope: scope,
                                            mode: .provider,
                                            thresholdPercent: nil,
                                            canMutate: canMutate,
                                            disabledReason: mutationDisabledReason,
                                            repository: compactionRepository
                                        )
                                        if ok { onRefreshUsage() }
                                    }
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .disabled(!canEditControls || compaction.source == "session_provider_delegation")
                                .accessibilityIdentifier("context-compaction-provider-button")

                                Button("세션 설정 해제") {
                                    thresholdFieldFocused = false
                                    Task {
                                        let ok = await actionController.updatePolicy(
                                            scope: scope,
                                            mode: .inherit,
                                            thresholdPercent: nil,
                                            canMutate: canMutate,
                                            disabledReason: mutationDisabledReason,
                                            repository: compactionRepository
                                        )
                                        if ok { onRefreshUsage() }
                                    }
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .disabled(!canEditControls || !compaction.hasSessionOverride)
                                .accessibilityIdentifier("context-compaction-release-button")

                                Button("지금 문맥 압축") {
                                    thresholdFieldFocused = false
                                    pendingCompactScope = scope
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .disabled(!canCompactControls)
                                .accessibilityIdentifier("context-compaction-compact-now-button")
                            }

                            if !canMutate {
                                Text(mutationDisabledReason ?? "보기 전용 연결에서는 압축 설정과 수동 압축을 실행할 수 없습니다.")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityIdentifier("context-compaction-readonly-reason")
                            } else if isReducerCompacting {
                                Text("대화 문맥 압축을 요청하고 있습니다.")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            } else if busy {
                                Text("답변이 진행 중일 때는 수동 문맥 압축을 실행할 수 없습니다.")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        if let notice = actionController.noticeMessage {
                            NaraNote(message: "압축 정책 반영됨", reason: notice, tone: .neutral)
                        }
                        if let error = actionController.errorMessage {
                            NaraNote(
                                message: "압축 요청 실패",
                                reason: error,
                                tone: .failed,
                                actionTitle: NaraCopy.closeAction,
                                onAction: { actionController.errorMessage = nil }
                            )
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .interactiveDismissDisabled(actionController.isMutating || isReducerCompacting)
        .onChange(of: scope) { _, nextScope in
            thresholdFieldFocused = false
            pendingCompactScope = nil
            actionController.resetForConnectionChange(scope: nextScope)
        }
        .onChange(of: compactionPhase) { _, nextPhase in
            if actionController.handleCompactionPhaseChange(nextPhase, scope: scope) {
                onRefreshUsage()
            }
        }
        .onChange(of: usage.compaction?.thresholdPercent) { _, nextPct in
            if let nextPct {
                thresholdDraft = String(nextPct)
            }
        }
        .naraManagedAlert(
            model: pendingCompactScope.map { _ in
                NaraAlertModel(
                    id: "composer-compact-confirm",
                    title: "이 대화의 문맥을 압축할까요?",
                    message: "다음 답변부터 대화 문맥을 다시 구성합니다. 필요한 세부 내용은 다시 알려 주세요.",
                    primaryLabel: "지금 압축",
                    secondaryLabel: "취소"
                )
            },
            onPrimary: {
                guard let capturedScope = pendingCompactScope else { return }
                pendingCompactScope = nil
                if let onCompactNow {
                    if isReducerCompacting {
                        actionController.errorMessage = "이미 대화 문맥 압축을 요청하고 있습니다."
                        return
                    }
                    actionController.beginReducerCompact(
                        scope: capturedScope,
                        canMutate: canMutate,
                        busy: busy,
                        disabledReason: mutationDisabledReason,
                        handler: onCompactNow
                    )
                } else {
                    Task {
                        let ok = await actionController.compactNow(
                            scope: capturedScope,
                            canMutate: canMutate,
                            busy: busy,
                            disabledReason: mutationDisabledReason,
                            repository: compactionRepository
                        )
                        if ok { onRefreshUsage() }
                    }
                }
            },
            onSecondary: {
                pendingCompactScope = nil
            }
        )
    }
}

struct ComposerUsageButton: View {
    let repository: any ComposerUsageRepository
    let compactionRepository: (any SessionCompactionPolicyRepository)?
    let scope: ComposerUsageScope
    let busy: Bool
    let canMutate: Bool
    let mutationDisabledReason: String?
    let compactionPhase: SessionCompactionPhase?
    let onCompactNow: ((ComposerUsageScope) -> Bool)?
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Binding private var state: ComposerUsageState
    @State private var expanded = false
    @State private var refresh = 0

    init(
        repository: any ComposerUsageRepository,
        compactionRepository: (any SessionCompactionPolicyRepository)? = nil,
        scope: ComposerUsageScope,
        busy: Bool,
        state: Binding<ComposerUsageState>,
        canMutate: Bool = true,
        mutationDisabledReason: String? = nil,
        compactionPhase: SessionCompactionPhase? = nil,
        onCompactNow: ((ComposerUsageScope) -> Bool)? = nil
    ) {
        self.repository = repository
        self.compactionRepository = compactionRepository ?? (repository as? any SessionCompactionPolicyRepository)
        self.scope = scope
        self.busy = busy
        self._state = state
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.compactionPhase = compactionPhase
        self.onCompactNow = onCompactNow
    }

    private struct RefreshTrigger: Equatable {
        let scope: ComposerUsageScope
        let busy: Bool
        let refresh: Int
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ZStack {
            if let reading = state.current(for: scope) {
                let usage = reading.usage
                let label = usage.percent.map { $0.formatted(.number.precision(.fractionLength(0))) + "%" } ?? "미확인"
                Button {
                    if NaraSheetSlotHelper.acquire(id: "composer-usage-sheet", coordinator: sheetCoordinator) {
                        expanded = true
                        refresh += 1
                    }
                } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        ZStack {
                            Circle().stroke(reading.stale ? palette.needs : palette.line2, lineWidth: AgentFlowBorder.thick)
                            if let percent = usage.percent {
                                Circle()
                                    .trim(from: 0, to: min(1, percent / 100))
                                    .stroke(reading.stale ? palette.fg2 : palette.ring, lineWidth: AgentFlowBorder.thick)
                                    .rotationEffect(.degrees(-90))
                            } else {
                                Capsule()
                                    .fill(palette.fg2)
                                    .frame(width: AgentFlowSpace.u2, height: AgentFlowBorder.thick)
                            }
                        }
                        .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                        Text("컨텍스트")
                        Spacer()
                        Text(reading.stale ? "이전 사용량 · " + label : label)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(minWidth: ComposerLayoutMetrics.buttonTouchTarget, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("컨텍스트")
                .accessibilityValue(reading.stale ? "이전 사용량 · \(label)" : label)
                .accessibilityIdentifier("composer-usage")
                .sheet(
                    isPresented: $expanded,
                    onDismiss: { NaraSheetSlotHelper.release(id: "composer-usage-sheet", coordinator: sheetCoordinator) }
                ) {
                    NaraSheet(
                        title: "대화 문맥",
                        onClose: {
                            NaraSheetSlotHelper.release(id: "composer-usage-sheet", coordinator: sheetCoordinator)
                            expanded = false
                        }
                    ) {
                        ContextUsageDetailPanel(
                            scope: scope,
                            usage: usage,
                            isStale: reading.stale,
                            busy: busy,
                            canMutate: canMutate,
                            mutationDisabledReason: mutationDisabledReason,
                            compactionRepository: compactionRepository,
                            compactionPhase: compactionPhase,
                            onCompactNow: onCompactNow,
                            onRefreshUsage: { refresh += 1 }
                        )
                    }
                    .presentationDetents([.medium, .large])
                }
            } else {
                Label("컨텍스트 · 사용량 미확인", systemImage: "circle.dashed")
                    .foregroundStyle(palette.fg2)
            }
        }
        .onChange(of: scope) { _, _ in
            expanded = false
            NaraSheetSlotHelper.release(id: "composer-usage-sheet", coordinator: sheetCoordinator)
            state.resetForConnectionChange()
        }
        .onDisappear {
            NaraSheetSlotHelper.release(id: "composer-usage-sheet", coordinator: sheetCoordinator)
        }
        .task(id: RefreshTrigger(scope: scope, busy: busy, refresh: refresh)) {
            guard !busy || expanded || state.current(for: scope) == nil else { return }
            let request = state.begin(scope)
            let next = await request.load(using: repository)
            guard !Task.isCancelled else { return }
            state.finish(request, usage: next)
        }
    }
}
