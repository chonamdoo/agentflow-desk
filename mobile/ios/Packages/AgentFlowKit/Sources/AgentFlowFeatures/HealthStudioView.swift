import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct HealthStudioView: View {
    private enum ReproField: Hashable {
        case title
        case baseline
        case target
        case route
        case url
        case summary
        case log
    }

    @Environment(\.colorScheme) private var colorScheme
    private let store: HealthStudioStore
    private let connection: ConnectionStore
    private let onPair: () -> Void

    @State private var draftTitle = ""
    @State private var draftSummary = ""
    @State private var draftErrorLog = ""
    @State private var draftSurface: ReproSurface = .web
    @State private var draftBaselineRef = HealthStudioConstants.defaultBaselineRef
    @State private var draftTargetRef = HealthStudioConstants.defaultTargetRef
    @State private var draftAffectedRoute = ""
    @State private var draftTargetUrl = ""
    @State private var draftValidationError: String?
    @State private var healthDiagnosticsExpanded = false
    @FocusState private var focusedReproField: ReproField?

    public init(
        store: HealthStudioStore,
        connection: ConnectionStore,
        onPair: @escaping () -> Void = {}
    ) {
        self.store = store
        self.connection = connection
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let isConnected = connection.state.activeProfile != nil

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("봇의 실행 상태와 비용을 확인하고, 문제가 생긴 작업을 안전하게 점검·개선하는 화면입니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)

                if !isConnected {
                    EmptyStateCard(
                        title: "연결된 Nara가 없습니다",
                        detail: "기기를 연결하면 봇·스킬 실행 상태, 문제 재현, 스킬 자동 개선 기록을 확인할 수 있습니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else {
                    tabBar(state: state, palette: palette)

                    switch state.activeTab {
                    case .botHealth:
                        botHealthSection(state: state, palette: palette)
                    case .oncallRepro:
                        oncallReproSection(state: state, palette: palette)
                    case .hillClimb:
                        hillClimbSection(state: state, palette: palette)
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable {
            if isConnected {
                store.send(.loadAll)
            }
        }
        .screenBackground(palette)
        .navigationTitle("봇·스킬 운영 점검")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .toolbar {
            if isConnected {
                ToolbarItem(placement: .primaryAction) {
                    Button {
                        store.send(.loadAll)
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    }
                    .environment(\.isEnabled, !state.isRefreshingAny)
                    .accessibilityLabel("새로고침")
                    .accessibilityIdentifier("health-studio-refresh-button")
                }
            }
        }
        .onAppear {
            store.send(.updateScope(connection.state.activeProfile?.scope))
            if isConnected,
               state.healthSummary == nil,
               state.reproRuns == nil,
               state.hillClimbRuns == nil,
               !state.isRefreshingAny {
                store.send(.loadAll)
            }
        }
        .onChange(of: state.lastCreatedPlanId) { _, createdId in
            guard createdId != nil else { return }
            draftTitle = ""
            draftSummary = ""
            draftErrorLog = ""
            draftAffectedRoute = ""
            draftTargetUrl = ""
            draftValidationError = nil
        }
        .accessibilityIdentifier("health-studio-screen")
    }

    private func tabBar(state: HealthStudioState, palette: AgentFlowPalette) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(HealthStudioTab.allCases) { tab in
                    let badgeCount: Int? = tab == .oncallRepro
                        ? state.reproRuns.flatMap { $0.awaitingApproval > 0 ? $0.awaitingApproval : nil }
                        : nil
                    FilterChip(
                        title: tab.labelKo,
                        count: badgeCount,
                        isSelected: state.activeTab == tab
                    ) {
                        store.send(.selectTab(tab))
                    }
                    .accessibilityIdentifier(tab.accessibilityId)
                }
            }
        }
    }

    @ViewBuilder
    private func botHealthSection(state: HealthStudioState, palette: AgentFlowPalette) -> some View {
        NaraNote(
            message: "봇·스킬 상태 안내",
            reason: "최근 기간 동안 각 봇이 얼마나 안정적으로 완료됐는지, 캐시를 얼마나 재사용했는지, 비용이 얼마나 들었는지 한눈에 확인합니다.",
            tone: .neutral
        )
        .accessibilityIdentifier("health-studio-bot-intro")

        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(HealthWindowDays.allCases) { window in
                    FilterChip(
                        title: window.labelKo,
                        isSelected: state.windowDays == window
                    ) {
                        store.send(.selectWindow(window))
                    }
                    .accessibilityIdentifier(window.accessibilityId)
                }
            }
        }

        if let error = state.healthError {
            NaraNote(message: "봇·스킬 상태 정보를 불러오지 못했습니다", reason: error, tone: .failed)
                .accessibilityIdentifier("health-studio-health-error")
        }

        if state.isLoadingHealth && state.healthSummary == nil {
            loadingCard(title: "상태 지표를 집계하고 있습니다", palette: palette)
        } else if let summary = state.healthSummary {
            LazyVGrid(
                columns: [
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2),
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2)
                ],
                spacing: AgentFlowSpace.u2
            ) {
                kpiCard(
                    label: "전체 봇",
                    value: "\(summary.summary.totalBots)",
                    detail: "최근 \(summary.windowDays)일",
                    tone: nil,
                    palette: palette
                )
                kpiCard(
                    label: "정상",
                    value: "\(summary.summary.healthyBots)",
                    detail: "쉬는 중 \(summary.summary.idleBots)",
                    tone: .done,
                    palette: palette
                )
                kpiCard(
                    label: "주의·실패",
                    value: "\(summary.summary.attentionBots)",
                    detail: "주의 \(summary.summary.degradedBots) · 실패 \(summary.summary.failingBots)",
                    tone: summary.summary.attentionBots > 0 ? .failed : .idle,
                    palette: palette
                )
                kpiCard(
                    label: "캐시 적중률",
                    value: HealthStudioFormat.percent(summary.summary.overallCacheHitRatio),
                    detail: "입력 토큰 기준",
                    tone: .running,
                    palette: palette
                )
                kpiCard(
                    label: "추정 비용",
                    value: HealthStudioFormat.usd(summary.totalEstimatedCostUsd),
                    detail: "기록된 사용량 기준",
                    tone: nil,
                    palette: palette
                )
                kpiCard(
                    label: "고정 스킬",
                    value: "\(summary.summary.totalPinnedSkills)",
                    detail: "기본 제공 \(summary.bundledSkillCount)종",
                    tone: nil,
                    palette: palette
                )
            }

            if !summary.botsWithFailurePatterns.isEmpty || summary.summary.openOrphanedMessages > 0 {
                SectionHeading(text: "실패·주의 패턴")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if summary.summary.openOrphanedMessages > 0 {
                        InlineNotice(
                            tone: .needs,
                            icon: "exclamationmark.triangle",
                            title: "미완료 응답 \(summary.summary.openOrphanedMessages)건",
                            detail: "처리가 끝나지 않은 봇 메시지가 있습니다. 아래 봇별 상태를 확인해 주세요."
                        )
                    }
                    ForEach(summary.botsWithFailurePatterns) { bot in
                        HStack(spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text(bot.displayName)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Text("실패 \(bot.failedCount)건 · 진행 중 \(bot.openCount)건 · 완료율 \(HealthStudioFormat.percent(bot.successRate))")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            StatusPill(text: bot.healthStatus.labelKo, tone: bot.healthStatus.tone)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }
                .accessibilityIdentifier("health-studio-failure-patterns")
            }

            SectionHeading(text: "봇별 실행 상태")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: AgentFlowSpace.u2) {
                    ForEach(BotHealthFilter.allCases) { filter in
                        FilterChip(
                            title: filter.labelKo,
                            isSelected: state.botFilter == filter
                        ) {
                            store.send(.selectBotFilter(filter))
                        }
                        .accessibilityIdentifier("health-studio-bot-filter-\(filter.rawValue)")
                    }
                }
            }

            if state.filteredBots.isEmpty {
                EmptyStateCard(
                    title: "선택한 상태의 봇이 없습니다",
                    detail: "다른 상태 필터를 선택하거나 집계 기간을 넓혀 보세요."
                )
            } else {
                ForEach(state.filteredBots) { bot in
                    botHealthCard(bot: bot, palette: palette)
                }
            }

            SectionHeading(text: "스킬별 배포·상태 현황")
            if summary.skills.isEmpty {
                EmptyStateCard(
                    title: "고정된 스킬이 없습니다",
                    detail: "봇에 스킬을 연결하면 정상·실패 분포와 기본 제공 여부가 여기에 표시됩니다."
                )
            } else {
                ForEach(summary.skills) { skill in
                    skillHealthCard(skill: skill, palette: palette)
                }
            }

            DisclosureGroup(isExpanded: $healthDiagnosticsExpanded) {
                KeyValueCard(rows: [
                    ("스키마", summary.schemaVersion),
                    ("생성 시각", summary.generatedAt),
                    ("미완료 메시지", "\(summary.summary.openOrphanedMessages)건")
                ])
                .padding(.top, AgentFlowSpace.u2)
            } label: {
                Text(UserFacingCopy.diagnosticsSectionTitle)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .tint(palette.fg3)
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        } else if state.healthError == nil {
            EmptyStateCard(
                title: "표시할 상태 데이터가 없습니다",
                detail: "최근 실행 기록이 쌓이면 봇 성공률, 캐시 적중률, 비용 추이가 여기에 표시됩니다."
            )
        }
    }

    private func botHealthCard(bot: BotHealthEntry, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(bot.displayName)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Text("고정 스킬 \(bot.pinnedSkillCount)개 · 턴 \(bot.usageTurns)회")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                StatusPill(text: bot.healthStatus.labelKo, tone: bot.healthStatus.tone)
            }

            meterRow(
                label: "완료율",
                trailing: "\(HealthStudioFormat.percent(bot.successRate)) (\(bot.doneCount) 완료 · \(bot.failedCount) 실패 · \(bot.openCount) 진행 중)",
                fraction: bot.successRate ?? 0,
                tint: palette.color(for: bot.healthStatus.tone),
                palette: palette
            )

            meterRow(
                label: "캐시 적중률",
                trailing: HealthStudioFormat.percent(bot.cacheHitRatio),
                fraction: bot.cacheHitRatio ?? 0,
                tint: palette.running,
                palette: palette
            )

            HStack {
                Text("추정 비용 \(HealthStudioFormat.usd(bot.estimatedCostUsd))")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
                Text("입력 \(HealthStudioFormat.tokenCount(bot.inputTokens)) / 캐시 \(HealthStudioFormat.tokenCount(bot.cacheReadTokens))")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("health-studio-bot-card-\(bot.botId)")
    }

    private func skillHealthCard(skill: SkillHealthEntry, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                    Text(skill.skillId)
                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    StatusPill(
                        text: skill.bundledPresent ? "기본 제공" : "로컬 전용",
                        tone: skill.bundledPresent ? .done : .needs
                    )
                }
                Text("연결 봇 \(skill.pinnedBotCount)개 · 활성 \(skill.activeBots.count)개 · 정상 \(skill.healthyBots)개 · 실패 \(skill.failingBots)개")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
            StatusPill(text: skill.statusLabelKo, tone: skill.statusTone)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("health-studio-skill-card-\(skill.skillId)")
    }

    @ViewBuilder
    private func oncallReproSection(state: HealthStudioState, palette: AgentFlowPalette) -> some View {
        NaraNote(
            message: "승인·거절은 Mac Nara 소유자 세션에서만 가능합니다",
            reason: "앱이나 서비스에 문제가 생겼을 때, 최근 변경 전후를 비교해 문제를 다시 확인하는 점검 계획을 미리 만들어 둡니다. 모바일에서는 초안 작성과 상태 조회만 지원하며 코드나 실행 기록을 자동으로 바꾸지 않습니다. 민감한 정보는 저장 전에 가려지며, 재현 결과가 완료 판정이나 코드 병합 승인을 대신하지 않습니다.",
            tone: .neutral
        )
        .accessibilityIdentifier("oncall-repro-desktop-owner-notice")

        if state.reproCapabilityUnavailable {
            NaraNote(
                message: "문제 재현 기능이 비활성화되어 있습니다",
                reason: "현재 데스크톱 확장 기능이 꺼져 있어 문제 재현을 사용할 수 없습니다. 데스크톱 설정에서 확장 기능을 켠 뒤 새로고침해 주세요.",
                tone: .failed
            )
            .accessibilityIdentifier("oncall-repro-capability-unavailable-notice")
        }

        if state.isReadonlySession || state.reproCreateReadonlyBlocked {
            NaraNote(
                message: "보기 전용 권한으로 연결되어 있습니다",
                reason: "보기 전용으로 연결된 기기에서는 새 재현 계획을 만들 수 없습니다. 기존 계획과 증거 조회만 가능합니다.",
                tone: .neutral
            )
            .accessibilityIdentifier("oncall-repro-readonly-notice")
        }

        if let error = state.reproError, !state.reproCapabilityUnavailable {
            NaraNote(message: "점검 계획 목록을 불러오지 못했습니다", reason: error, tone: .failed)
                .accessibilityIdentifier("oncall-repro-load-error")
        }

        if let runsData = state.reproRuns {
            LazyVGrid(
                columns: [
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2),
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2)
                ],
                spacing: AgentFlowSpace.u2
            ) {
                kpiCard(label: "전체 점검 계획", value: "\(runsData.total)", detail: "저장된 계획", tone: nil, palette: palette)
                kpiCard(
                    label: "확인 대기",
                    value: "\(runsData.awaitingApproval)",
                    detail: "직접 검토 필요",
                    tone: runsData.awaitingApproval > 0 ? .needs : .idle,
                    palette: palette
                )
                kpiCard(label: "승인 완료", value: "\(runsData.approved)", detail: "검토 완료", tone: .done, palette: palette)
                kpiCard(label: "거절됨", value: "\(runsData.rejected)", detail: "보류·거절", tone: .refusal, palette: palette)
            }
        }

        reproDraftFormCard(state: state, palette: palette)

        SectionHeading(text: "저장된 점검 계획")
        if state.isLoadingRepro && state.reproRuns == nil {
            loadingCard(title: "점검 계획 목록을 불러오고 있습니다", palette: palette)
        } else if let runs = state.reproRuns?.runs, !runs.isEmpty {
            ForEach(runs) { plan in
                OncallReproPlanCard(
                    plan: plan,
                    isSelected: state.selectedReproPlan?.planId == plan.planId,
                    onSelect: { store.send(.selectReproPlan(plan.planId)) }
                )
            }
        } else if !state.reproCapabilityUnavailable {
            EmptyStateCard(
                title: "아직 만든 점검 계획이 없습니다",
                detail: "위 양식에 문제 내용과 비교할 버전을 입력한 뒤 '점검 계획 만들기'를 눌러 시작해 보세요."
            )
        }
    }

    private func reproDraftFormCard(state: HealthStudioState, palette: AgentFlowPalette) -> some View {
        let formDisabled = state.isSubmittingReproPlan || !state.canCreateReproPlan

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                Text("최근 변경 비교 점검 계획 만들기")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Text("확인할 영역과 문제 내용, 비교 기준을 입력하면 민감한 정보를 가린 뒤 읽기 전용 점검 계획 초안을 만듭니다. 유료 AI 호출 없이 무료로 실행됩니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                fieldLabel("확인할 영역", palette: palette)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(ReproSurface.allCases) { surface in
                            FilterChip(
                                title: surface.labelKo,
                                isSelected: draftSurface == surface
                            ) {
                                draftSurface = surface
                            }
                            .environment(\.isEnabled, !formDisabled)
                            .accessibilityIdentifier("oncall-repro-surface-\(surface.rawValue)")
                        }
                    }
                }
            }

            formTextField(
                label: "장애 제목",
                placeholder: "예: 봇 대화 화면에서 503 오류 발생",
                text: $draftTitle,
                mono: false,
                field: .title,
                disabled: formDisabled,
                identifier: "oncall-repro-title-field",
                palette: palette
            )

            HStack(spacing: AgentFlowSpace.u2) {
                formTextField(
                    label: "기준 커밋",
                    placeholder: HealthStudioConstants.defaultBaselineRef,
                    text: $draftBaselineRef,
                    mono: true,
                    field: .baseline,
                    disabled: formDisabled,
                    identifier: "oncall-repro-baseline-field",
                    palette: palette
                )
                formTextField(
                    label: "비교 대상",
                    placeholder: HealthStudioConstants.defaultTargetRef,
                    text: $draftTargetRef,
                    mono: true,
                    field: .target,
                    disabled: formDisabled,
                    identifier: "oncall-repro-target-field",
                    palette: palette
                )
            }

            formTextField(
                label: "영향 경로 (선택)",
                placeholder: "/bots 또는 /api/bots/health-summary",
                text: $draftAffectedRoute,
                mono: true,
                field: .route,
                disabled: formDisabled,
                identifier: "oncall-repro-route-field",
                palette: palette
            )

            formTextField(
                label: "대상 URL (선택, 로컬·공개 http/https)",
                placeholder: "https://example.com/bots",
                text: $draftTargetUrl,
                mono: true,
                field: .url,
                disabled: formDisabled,
                identifier: "oncall-repro-url-field",
                palette: palette
            )

            formTextField(
                label: "장애 요약",
                placeholder: "발생 조건, 기대 동작, 실제 증상을 적어 주세요.",
                text: $draftSummary,
                mono: false,
                axis: .vertical,
                field: .summary,
                disabled: formDisabled,
                identifier: "oncall-repro-summary-field",
                palette: palette
            )

            formTextField(
                label: "오류 로그·신호 (선택 · 시크릿 자동 마스킹)",
                placeholder: "오류 메시지, HTTP 상태 코드, 스택 일부를 붙여 넣어 주세요.",
                text: $draftErrorLog,
                mono: true,
                axis: .vertical,
                field: .log,
                disabled: formDisabled,
                identifier: "oncall-repro-log-field",
                palette: palette
            )

            if let errorMessage = draftValidationError ?? state.reproCreateError {
                RefusalNoticeBanner(title: "재현 계획을 만들지 못했습니다", detail: errorMessage) {
                    draftValidationError = nil
                    store.send(.clearReproCreateFeedback)
                }
                .accessibilityIdentifier("oncall-repro-form-error")
            }

            if state.lastCreatedPlanId != nil {
                InlineNotice(
                    tone: .done,
                    icon: "checkmark.circle",
                    title: "재현 계획 초안이 저장되었습니다",
                    detail: "새 재현 계획 초안이 승인 대기 목록에 추가되었습니다. Mac Nara에서 검토 후 승인할 수 있습니다."
                )
                .accessibilityIdentifier("oncall-repro-form-success")
            }

            HStack {
                Text("유료 AI 호출 없음 · 읽기 전용 점검 계획")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
            }

            Button {
                submitReproDraft()
            } label: {
                if state.isSubmittingReproPlan {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView().controlSize(.small)
                        Text("점검 계획 만드는 중…")
                    }
                    .frame(maxWidth: .infinity)
                } else {
                    Text("점검 계획 만들기")
                        .frame(maxWidth: .infinity)
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .environment(\.isEnabled, !formDisabled)
            .accessibilityIdentifier("oncall-repro-submit-button")
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .onChange(of: formDisabled, initial: true) { _, locked in
            if SafeTextInput.shouldClearFocus(isLocked: locked) {
                focusedReproField = nil
            }
        }
        .accessibilityIdentifier("oncall-repro-form-card")
    }

    private func submitReproDraft() {
        focusedReproField = nil
        let draft = CreateOncallReproPlanInput(
            title: draftTitle,
            incidentSummary: draftSummary,
            errorLog: draftErrorLog.isEmpty ? nil : draftErrorLog,
            surface: draftSurface,
            baselineRef: draftBaselineRef,
            targetRef: draftTargetRef,
            affectedRoute: draftAffectedRoute.isEmpty ? nil : draftAffectedRoute,
            targetUrl: draftTargetUrl.isEmpty ? nil : draftTargetUrl
        )
        switch ReproPlanDraftValidation.validate(draft) {
        case .failure(let error):
            draftValidationError = error.messageKo
        case .success(let validated):
            draftValidationError = nil
            store.send(.submitReproPlan(validated))
        }
    }

    @ViewBuilder
    private func hillClimbSection(state: HealthStudioState, palette: AgentFlowPalette) -> some View {
        let cap = state.hillClimbRuns?.hardMaxRoundsCap ?? HealthStudioConstants.maxHillClimbRounds

        NaraNote(
            message: "최대 \(cap)회 오프라인 시험, 실제 적용은 Mac Nara 승인 필요",
            reason: "봇이 쓰는 스킬(작업 지침)을 유료 AI 호출 없이 오프라인 시험으로 최대 \(cap)회까지 단계별로 다듬어 비교하는 기능입니다. 시험 점수가 올라도 Mac Nara에서 사용자가 직접 승인하기 전까지 실제 봇에 적용된 버전은 바뀌지 않습니다.",
            tone: .neutral
        )
        .accessibilityIdentifier("hill-climb-policy-notice")

        if let error = state.hillClimbError {
            NaraNote(message: "스킬 자동 개선 시험 기록을 불러오지 못했습니다", reason: error, tone: .failed)
                .accessibilityIdentifier("hill-climb-load-error")
        }

        if state.isLoadingHillClimb && state.hillClimbRuns == nil {
            loadingCard(title: "스킬 자동 개선 시험 기록을 불러오고 있습니다", palette: palette)
        } else if let data = state.hillClimbRuns {
            LazyVGrid(
                columns: [
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2),
                    GridItem(.flexible(), spacing: AgentFlowSpace.u2)
                ],
                spacing: AgentFlowSpace.u2
            ) {
                kpiCard(label: "전체 시험", value: "\(data.totalRuns)", detail: "오프라인 기록", tone: nil, palette: palette)
                kpiCard(label: "개선 성공", value: "\(data.passingRuns)", detail: "점수 향상 확인", tone: .done, palette: palette)
                kpiCard(
                    label: "직접 검토 필요",
                    value: "\(data.escalatedRuns)",
                    detail: "\(cap)회 제한 도달",
                    tone: data.escalatedRuns > 0 ? .needs : .idle,
                    palette: palette
                )
                kpiCard(label: "최대 반복 횟수", value: "\(cap)회", detail: "자동 중단 기준", tone: .running, palette: palette)
            }

            if data.runs.isEmpty {
                EmptyStateCard(
                    title: "아직 실행한 스킬 개선 시험이 없습니다",
                    detail: "고정된 시험 기준으로 오프라인 스킬 개선을 실행하면 단계별 점수 변화와 승인 대기 결과가 이곳에 모입니다."
                )
                .accessibilityIdentifier("hill-climb-empty-state")
            } else {
                ForEach(data.runs) { run in
                    HillClimbRunCard(run: run)
                }
            }
        } else if state.hillClimbError == nil {
            EmptyStateCard(
                title: "아직 실행한 스킬 개선 시험이 없습니다",
                detail: "고정된 시험 기준으로 오프라인 스킬 개선을 실행하면 단계별 점수 변화와 승인 대기 결과가 이곳에 모입니다."
            )
        }
    }

    private func kpiCard(
        label: String,
        value: String,
        detail: String?,
        tone: StatusTone?,
        palette: AgentFlowPalette
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return NaraNum(
            label: label,
            value: value,
            comparison: detail,
            failed: false
        )
        .overlay {
            if let tone {
                shape.strokeBorder(palette.color(for: tone).opacity(0.45), lineWidth: AgentFlowBorder.hairline)
            }
        }
        .overlay(alignment: .topTrailing) {
            if let tone {
                Circle()
                    .fill(palette.color(for: tone))
                    .frame(width: AgentFlowSpace.u1_5, height: AgentFlowSpace.u1_5)
                    .padding(AgentFlowSpace.u2_5)
                    .accessibilityHidden(true)
            }
        }
    }

    private func meterRow(
        label: String,
        trailing: String,
        fraction: Double,
        tint: Color,
        palette: AgentFlowPalette
    ) -> some View {
        let clamped = min(max(fraction.isFinite ? fraction : 0, 0), 1)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(label)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                Text(trailing)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule(style: .continuous)
                        .fill(palette.sunk)
                        .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                    Capsule(style: .continuous)
                        .fill(tint)
                        .frame(width: proxy.size.width * clamped)
                }
            }
            .frame(height: 7)
        }
    }

    private func loadingCard(title: String, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            ProgressView().controlSize(.small)
            Text(title)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func fieldLabel(_ text: String, palette: AgentFlowPalette) -> some View {
        Text(text)
            .font(AgentFlowFont.xxs.weight(.semibold))
            .foregroundStyle(palette.fg2)
    }

    private func formTextField(
        label: String,
        placeholder: String,
        text: Binding<String>,
        mono: Bool,
        axis: Axis = .horizontal,
        field: ReproField,
        disabled: Bool,
        identifier: String,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            fieldLabel(label, palette: palette)
            TextField(
                placeholder,
                text: SafeTextInput.binding(text, isLocked: disabled),
                axis: axis
            )
            .font(mono ? AgentFlowFont.monoSmall : AgentFlowFont.body)
            .foregroundStyle(palette.fg)
            .lineLimit(axis == .vertical ? 2...5 : 1...1)
            .urlInputTraits()
            .focused($focusedReproField, equals: field)
            .safeTextInputLocked(disabled, isFocused: focusedReproField == field) {
                if focusedReproField == field {
                    focusedReproField = nil
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2_5)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(palette.s2)
            )
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
            )
            .accessibilityIdentifier(identifier)
        }
    }
}

private struct OncallReproPlanCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let plan: OncallReproPlan
    let isSelected: Bool
    let onSelect: () -> Void
    @State private var diagnosticsExpanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button(action: onSelect) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        StatusPill(text: plan.approvalStatus.labelKo, tone: plan.approvalStatus.tone)
                        StatusPill(text: "심각도 \(plan.severity.labelKo)", tone: plan.severity.tone)
                        KindTag(plan.surface.labelKo)
                        if plan.evidenceReceipt.redactionApplied {
                            StatusPill(
                                text: "시크릿 \(plan.evidenceReceipt.redactedFieldCount)건 마스킹됨",
                                tone: .done
                            )
                        }
                    }

                    Text(plan.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .multilineTextAlignment(.leading)

                    Text("\(plan.baselineRef) → \(plan.targetRef) · \(plan.steps.count)단계")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isSelected {
                Rectangle()
                    .fill(palette.line)
                    .frame(height: 1)

                Text(plan.incidentSummary)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)

                if let actor = plan.decisionActor, !actor.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("처리자: \(HealthStudioFormat.decisionActorLabelKo(actor))")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        if let reason = plan.decisionReason, !reason.isEmpty {
                            Text("사유: \(reason)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                    .padding(AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.s2)
                    )
                } else if plan.approvalStatus == .awaitingOwnerApproval {
                    Text("승인·거절은 Mac Nara 소유자 세션에서만 처리할 수 있습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }

                if !plan.signals.isEmpty {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        ForEach(plan.signals.httpStatuses, id: \.self) { status in
                            KindTag("HTTP \(status)")
                        }
                        ForEach(plan.signals.errorClasses, id: \.self) { errorClass in
                            KindTag(errorClass)
                        }
                        ForEach(plan.signals.routes, id: \.self) { route in
                            KindTag(route)
                        }
                    }
                }

                if !plan.steps.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("읽기 전용 재현 단계 (\(plan.steps.count))")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        ForEach(plan.steps) { step in
                            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                                HStack {
                                    Text("\(step.stepIndex). \(step.title)")
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Spacer(minLength: 0)
                                    Text("최대 \(step.maxDurationSec)초 · 읽기 전용")
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Text(step.actionSummary)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(AgentFlowSpace.u2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(palette.s2)
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                            )
                        }
                    }
                }

                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        diagnosticRow("계획 ID", plan.planId, palette: palette)
                        if let actor = plan.decisionActor, !actor.isEmpty {
                            diagnosticRow("결정 주체", actor, palette: palette)
                        }
                        diagnosticRow("사양 해시", plan.evidenceReceipt.specSha256, palette: palette)
                        diagnosticRow("유료 모델 호출", "\(plan.evidenceReceipt.paidLlmCalls)회", palette: palette)
                        diagnosticRow("검증 완료 범위", plan.evidenceReceipt.verifiedScope.joined(separator: ", "), palette: palette)
                        diagnosticRow("미검증 범위", plan.evidenceReceipt.unverifiedScope.joined(separator: ", "), palette: palette)
                    }
                    .padding(.top, AgentFlowSpace.u1)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(borderColor: isSelected ? palette.line2 : nil)
        .accessibilityIdentifier("oncall-repro-plan-card-\(plan.planId)")
    }

    private func diagnosticRow(_ label: String, _ value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
            Text(label)
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .frame(minWidth: 82, alignment: .leading)
            Text(value)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(palette.fg2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
    }
}

private struct HillClimbRunCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let run: HillClimbRunSummary
    @State private var diagnosticsExpanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let bestFraction = min(max(run.bestScore.isFinite ? run.bestScore : 0, 0), 1)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("\(run.skillId) v\(run.skillVersion)")
                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Text("실행 라운드 \(run.roundsExecuted) / \(run.maxRounds) (누적 \(run.cumulativeRoundsUsed) / \(run.hardMaxRoundsCap))")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                StatusPill(text: run.verdictLabelKo, tone: run.verdictTone)
            }

            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                StatusPill(
                    text: "향상폭 \(HealthStudioFormat.liftPoints(run.skillLift))",
                    tone: run.skillLift > 0 ? .done : .idle
                )
                KindTag("블라인드 A/B · \(run.blindAbWinnerLabelKo)")
                if run.requiresOwnerApprovalToSwapPin {
                    KindTag("배포 변경: Mac Nara 승인 필요")
                }
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack {
                    Text("기준 점수 → 최고 점수")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    Text("\(HealthStudioFormat.scorePercent(run.baselineScore)) → \(HealthStudioFormat.scorePercent(run.bestScore))")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg)
                }
                GeometryReader { proxy in
                    ZStack(alignment: .leading) {
                        Capsule(style: .continuous)
                            .fill(palette.sunk)
                            .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                        Capsule(style: .continuous)
                            .fill(palette.color(for: run.verdictTone))
                            .frame(width: proxy.size.width * bestFraction)
                    }
                }
                .frame(height: 7)
            }

            if !run.rounds.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("라운드별 점수 변화")
                        .font(AgentFlowFont.xxxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    ForEach(run.rounds) { round in
                        HStack(spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text("라운드 \(round.roundNumber) · \(round.candidateLabel)")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .lineLimit(1)
                                Text("\(HealthStudioFormat.scorePercent(round.incumbentScore)) → \(HealthStudioFormat.scorePercent(round.candidateScore)) (\(HealthStudioFormat.liftPoints(round.scoreDelta)))")
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            StatusPill(
                                text: round.accepted ? "채택" : "기각",
                                tone: round.accepted ? .done : .refusal
                            )
                        }
                        .padding(AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                    }
                }
            }

            DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    diagnosticRow("실행 ID", run.runId, palette: palette)
                    diagnosticRow("원시 판정 코드", run.verdict, palette: palette)
                    diagnosticRow("벤치마크 해시", run.benchmarkSha256 ?? "—", palette: palette)
                    diagnosticRow("유료 모델 호출", "\(run.paidLlmCalls)회", palette: palette)
                    diagnosticRow("배포 버전 교체", run.requiresOwnerApprovalToSwapPin ? "소유자 승인 필수" : "확인 필요", palette: palette)
                }
                .padding(.top, AgentFlowSpace.u1)
            } label: {
                Text(UserFacingCopy.diagnosticsSectionTitle)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .tint(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("hill-climb-run-card-\(run.runId)")
    }

    private func diagnosticRow(_ label: String, _ value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
            Text(label)
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .frame(minWidth: 82, alignment: .leading)
            Text(value)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(palette.fg2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
    }
}
