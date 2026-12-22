import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerUsageSource: Sendable {
    let profile: RemoteHostProfile
    let repository: any ComposerUsageRepository
    let compactionRepository: (any SessionCompactionRepository)?
    let estopActive: Bool
    let hostMode: HostMode?
    let workspace: WorkspaceClient?
    let generation: UInt64

    init(
        profile: RemoteHostProfile,
        repository: any ComposerUsageRepository,
        compactionRepository: (any SessionCompactionRepository)? = nil,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        workspace: WorkspaceClient? = nil,
        generation: UInt64 = 0
    ) {
        self.profile = profile
        self.repository = repository
        self.compactionRepository = compactionRepository ?? (repository as? any SessionCompactionRepository)
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.workspace = workspace
        self.generation = generation
    }

    var canMutateCompaction: Bool {
        BotDashboardMemoryPolicy.canMutate(
            scope: profile.scope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: true
        )
    }

    var mutationDisabledReason: String? {
        BotDashboardMemoryPolicy.mutationDisabledReasonKo(
            scope: profile.scope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: true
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
    private let compactionRepository: (any SessionCompactionRepository)?
    private let onRefreshUsage: () -> Void
    @State private var actionController = ComposerCompactionActionController()
    @State private var pendingCompactScope: ComposerUsageScope?

    public init(
        scope: ComposerUsageScope,
        usage: ComposerUsage,
        isStale: Bool = false,
        busy: Bool = false,
        canMutate: Bool = true,
        mutationDisabledReason: String? = nil,
        compactionRepository: (any SessionCompactionRepository)? = nil,
        onRefreshUsage: @escaping () -> Void = {}
    ) {
        self.scope = scope
        self.usage = usage
        self.isStale = isStale
        self.busy = busy
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.compactionRepository = compactionRepository
        self.onRefreshUsage = onRefreshUsage
    }

    private var supportsSessionCompactionControls: Bool {
        !scope.sessionID.hasPrefix("bot:") && !scope.sessionID.hasPrefix("room:")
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
                    InlineNotice(
                        tone: .needs,
                        icon: "exclamationmark.triangle",
                        title: "이전 사용량 표시 중",
                        detail: "새로고침하지 못해 마지막으로 확인된 사용량을 표시합니다."
                    )
                }

                if !usage.isObserved {
                    InlineNotice(
                        tone: .idle,
                        icon: "questionmark.circle",
                        title: "사용량 미확인",
                        detail: "제공자가 현재 턴의 토큰 사용량을 아직 보고하지 않았습니다. 0 토큰과 구별됩니다."
                    )
                    .accessibilityIdentifier("context-usage-unknown-notice")
                }

                VStack(spacing: AgentFlowSpace.u2) {
                    LabeledContent("사용한 토큰", value: usage.isObserved ? (usage.usedTokens?.formatted() ?? "—") : "미확인")
                        .accessibilityIdentifier("context-usage-used-tokens")
                    LabeledContent("남은 토큰", value: usage.isObserved ? (usage.remainingTokens?.formatted() ?? "—") : "미확인")
                        .accessibilityIdentifier("context-usage-remaining-tokens")
                    LabeledContent("전체 문맥 창", value: usage.contextWindowTokens?.formatted() ?? "미확인")
                        .accessibilityIdentifier("context-usage-window-tokens")
                    if let compaction = usage.compaction {
                        LabeledContent("압축한 횟수", value: Self.compactionCounts(compaction))
                            .accessibilityIdentifier("context-compaction-counts")
                    }
                }
                .font(AgentFlowFont.xxs)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                if usage.compaction != nil, supportsSessionCompactionControls {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Button("지금 압축") { pendingCompactScope = scope }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(!canMutate || compactionRepository == nil || actionController.isMutating || busy)
                            .accessibilityIdentifier("context-compaction-compact-now-button")
                        if !canMutate {
                            Text(mutationDisabledReason ?? "보기 전용 연결에서는 압축할 수 없습니다.")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("context-compaction-readonly-reason")
                        } else if busy {
                            Text("답변이 끝나면 압축할 수 있습니다.")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        if let notice = actionController.noticeMessage {
                            InlineNotice(tone: .done, icon: "checkmark.circle", title: "압축을 요청했습니다", detail: notice)
                        }
                        if let error = actionController.errorMessage {
                            RefusalNoticeBanner(title: "압축 요청 실패", detail: error) {
                                actionController.errorMessage = nil
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .onChange(of: scope) { _, nextScope in
            pendingCompactScope = nil
            actionController.resetForConnectionChange(scope: nextScope)
        }
        .alert(
            "이 대화의 문맥을 압축할까요?",
            isPresented: Binding(
                get: { pendingCompactScope != nil },
                set: { if !$0 { pendingCompactScope = nil } }
            ),
            presenting: pendingCompactScope
        ) { capturedScope in
            Button("지금 압축") {
                pendingCompactScope = nil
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
            Button("취소", role: .cancel) {
                pendingCompactScope = nil
            }
        } message: { _ in
            Text("다음 답변부터 대화 문맥을 다시 구성합니다. 필요한 세부 내용은 다시 알려 주세요.")
        }
    }

    private static func compactionCounts(_ compaction: SessionCompactionPolicy) -> String {
        if compaction.countStatus == "unknown" { return "미확인" }
        if compaction.owner.lowercased() == "desk" {
            let partial = compaction.countStatus == "partial" ? " · 이전 미기록" : ""
            return "Desk \(compaction.deskCompactCount) · 모델 \(compaction.providerCompactCount)\(partial)"
        }
        return "자동 \(compaction.autoCompactCount) · 수동 \(compaction.manualCompactCount)"
    }
}

struct ComposerUsageButton: View {
    let repository: any ComposerUsageRepository
    let compactionRepository: (any SessionCompactionRepository)?
    let scope: ComposerUsageScope
    let busy: Bool
    let canMutate: Bool
    let mutationDisabledReason: String?
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var state: ComposerUsageState
    @State private var expanded = false
    @State private var refresh = 0

    init(
        repository: any ComposerUsageRepository,
        compactionRepository: (any SessionCompactionRepository)? = nil,
        scope: ComposerUsageScope,
        busy: Bool,
        state: Binding<ComposerUsageState>,
        canMutate: Bool = true,
        mutationDisabledReason: String? = nil
    ) {
        self.repository = repository
        self.compactionRepository = compactionRepository ?? (repository as? any SessionCompactionRepository)
        self.scope = scope
        self.busy = busy
        self._state = state
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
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
                    expanded = true
                    refresh += 1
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
                .popover(isPresented: $expanded) {
                    ContextUsageDetailPanel(
                        scope: scope,
                        usage: usage,
                        isStale: reading.stale,
                        busy: busy,
                        canMutate: canMutate,
                        mutationDisabledReason: mutationDisabledReason,
                        compactionRepository: compactionRepository,
                        onRefreshUsage: { refresh += 1 }
                    )
                    .frame(idealWidth: AgentFlowComponentSize.composerPanel, idealHeight: 420)
                    .presentationDetents([.medium, .large])
                }
            } else {
                Label("컨텍스트 · 사용량 미확인", systemImage: "circle.dashed")
                    .foregroundStyle(palette.fg2)
            }
        }
        .onChange(of: scope) { _, _ in
            expanded = false
            state.resetForConnectionChange()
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
