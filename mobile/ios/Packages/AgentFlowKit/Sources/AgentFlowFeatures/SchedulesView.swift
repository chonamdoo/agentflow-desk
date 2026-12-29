import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

private let iosFeatureCompareDeepDrillPrompt =
    "대상 저장소들의 최근 변경을 단순 이슈 목록으로 나열하지 말고, 실제로 새로 추가된 기능·UX·아키텍처 개선을 중심으로 비교 분석해 주세요.\n\n" +
    "1. 저장소별 새로 추가된 핵심 기능과 해결하려는 문제\n" +
    "2. 현재 Nara 구현과 비교한 기능·UX 격차\n" +
    "3. Nara에 반영해야 할 구체적 개선 제안 TOP 3 (도입 이유 · 예상 변경 파일/모듈 · 구현 단계 · 검증 기준)\n" +
    "4. 주의할 회귀·보안·운영 교훈"

struct ScheduleEmptyAction {
    let canCreate: Bool

    init(canManage: Bool, hasBots: Bool) {
        canCreate = canManage && hasBots
    }

    var detail: String {
        canCreate
            ? "말로 초안을 채우거나 '새 일정'을 눌러 일정을 만들어 보세요. 새 일정은 일시정지 상태로 저장됩니다."
            : "새로고침을 눌러 최신 일정을 확인하세요."
    }

    var title: String {
        canCreate ? "새 일정 만들기" : "새로고침"
    }
}

private struct SelectedScheduleDetail: Identifiable {
    let fallback: BotRoutineSummary
    var id: String { fallback.routineId }
}

public struct SchedulesView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    private let botRepo: any BotRepository
    private let bots: [BotSummary]
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let initialRoutineId: String?
    private let onConsumeInitialRoutineId: (() -> Void)?
    private let onOpenBot: (BotSummary) -> Void

    @State private var showsTimeBasis = false
    @State private var snapshot = ScheduleCalendarSnapshot()
    @State private var hasLoadedSnapshot = false
    @State private var isLoading = false
    @State private var loadGeneration: UInt64 = 0
    @State private var errorMessage: String?
    @State private var noticeMessage: String?
    @State private var busyRoutineIds: Set<String> = []

    @State private var quickInput = ""
    @State private var quickBotId = ""
    @State private var quickDeepDrill = false
    @State private var userToggledDeepDrill = false
    @State private var isParsing = false
    @State private var quickParseError: String?

    @State private var showCreateSheet = false
    @State private var createInitialDraft: ScheduleDraftInput?
    @State private var selectedDetail: SelectedScheduleDetail?
    @State private var calendarWindow = ScheduleCalendarWindow(range: .week, containing: Date(), calendar: .current)

    public init(
        botRepo: any BotRepository,
        bots: [BotSummary],
        sessionScope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        initialRoutineId: String? = nil,
        onConsumeInitialRoutineId: (() -> Void)? = nil,
        onOpenBot: @escaping (BotSummary) -> Void
    ) {
        self.botRepo = botRepo
        self.bots = bots
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.initialRoutineId = initialRoutineId
        self.onConsumeInitialRoutineId = onConsumeInitialRoutineId
        self.onOpenBot = onOpenBot
    }

    private var tzOffsetMinutes: Int {
        TimeZone.current.secondsFromGMT() / 60
    }

    private var deviceTimezone: String {
        SchedulePreviewCalculator.serverSupportedTimezone(for: .current)
    }

    private var editFallbackTimezone: String {
        hasLoadedSnapshot
            ? SchedulePreviewCalculator.normalizedTimezone(snapshot.timezone, fallback: deviceTimezone)
            : deviceTimezone
    }

    private var manageDisabledReason: String? {
        if canManage { return nil }
        if sessionScope == .readonly {
            return "보기 전용으로 연결된 기기에서는 일정을 만들거나 수정할 수 없어요."
        }
        if estopActive {
            return "전체 봇 멈춤이 켜져 있어 일정을 만들거나 수정할 수 없어요."
        }
        if let hostMode, hostMode == .quarantine || hostMode == .adopting {
            return "호스트 상태 때문에 일정을 만들거나 수정할 수 없어요. 호스트가 정상 상태로 돌아오면 다시 시도할 수 있습니다."
        }
        return "현재 권한으로는 일정을 만들거나 수정할 수 없어요."
    }

    private var effectiveQuickBotId: String {
        if !quickBotId.isEmpty { return quickBotId }
        return bots.first?.id ?? ""
    }

    private var canManage: Bool {
        MobileBotActionGate.canManageBotRoutines(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode
        )
    }

    private var canRunNow: Bool {
        MobileBotActionGate.canRunBotRoutineNow(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode
        )
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let emptyAction = ScheduleEmptyAction(canManage: canManage, hasBots: !bots.isEmpty)
        let activeCount = snapshot.routines.filter { !$0.isPaused }.count
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack {
                    Text("활성 \(activeCount)건 · 전체 \(snapshot.routines.count)건")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    if snapshot.calendarOccurrences == nil, !snapshot.routines.isEmpty {
                        ScheduleTimeHelpButton(isExpanded: $showsTimeBasis)
                    }
                    if emptyAction.canCreate {
                        Button("새 일정") {
                            createInitialDraft = nil
                            showCreateSheet = true
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .accessibilityIdentifier("schedules-add-button")
                    }
                }

                if hostMode == .bootHold {
                    InlineNotice(
                        tone: .needs,
                        icon: "pause.circle",
                        title: "재개 대기 중 · 자동 스케줄 보류",
                        detail: "호스트를 재개하기 전에는 예약 작업이 자동으로 실행되지 않습니다."
                    )
                }
                if let errorMessage {
                    RefusalNoticeBanner(title: "스케줄 작업에 실패했습니다", detail: errorMessage)
                }
                if let noticeMessage {
                    InlineNotice(tone: .done, icon: "checkmark.circle", title: noticeMessage, detail: "")
                }

                if sessionScope == .standard, !bots.isEmpty {
                    quickDraftCard(palette: palette)
                }

                if snapshot.calendarOccurrences != nil {
                    ScheduleCalendarSection(
                        showsTimeBasis: $showsTimeBasis,
                        snapshot: snapshot,
                        window: calendarWindow,
                        calendar: .current,
                        isLoading: isLoading,
                        today: Date(),
                        onChangeWindow: { calendarWindow = $0 },
                        onReload: { Task { await reload() } },
                        onOpenOccurrence: { item in
                            if let routine = snapshot.routines.first(where: { $0.routineId == item.routineId }) {
                                selectedDetail = SelectedScheduleDetail(fallback: routine)
                            } else if let bot = bots.first(where: { $0.id == item.botId }) {
                                onOpenBot(bot)
                            }
                        }
                    )
                } else if showsTimeBasis, !snapshot.routines.isEmpty {
                    Text(snapshot.timeBasisDescription(calendar: .current))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("schedule-calendar-time-description")
                }

                let rows = snapshot.upcomingRows
                if !rows.isEmpty {
                    SectionHeading(text: snapshot.upcomingHeading)
                    ForEach(rows) { item in
                        upcomingRow(item, palette: palette)
                    }
                }

                SectionHeading(text: "전체 봇 스케줄")
                if snapshot.routines.isEmpty && !isLoading {
                    EmptyStateCard(
                        title: "등록된 스케줄이 없습니다",
                        detail: emptyAction.detail,
                        actionTitle: emptyAction.title,
                        action: {
                            if emptyAction.canCreate {
                                createInitialDraft = nil
                                showCreateSheet = true
                            } else {
                                Task { await reload() }
                            }
                        }
                    )
                } else {
                    ForEach(snapshot.routines) { routine in
                        routineStatusRow(routine, palette: palette)
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u3)
        }
        .navigationTitle("예약 스케줄")
        .toolbar {
            ToolbarItem(placement: .automatic) {
                Button("새로고침") { Task { await reload() } }
            }
        }
        .task(id: calendarWindow.loadKey) {
            await reload()
        }
        .onChange(of: realtimeSignals.scheduleAnyToken) { _, _ in
            Task { await reload() }
        }
        .onChange(of: scenePhase) { oldPhase, newPhase in
            guard newPhase == .active, oldPhase != .active else { return }
            Task { await reload() }
        }
        .onDisappear {
            onConsumeInitialRoutineId?()
        }
        .sheet(isPresented: $showCreateSheet, onDismiss: {
            createInitialDraft = nil
        }) {
            RoutineEditorSheetView(
                titleLabel: "새 일정",
                bots: bots,
                initialBotId: createInitialDraft?.botId ?? effectiveQuickBotId,
                lockBot: false,
                initialRoutine: nil,
                initialDraft: createInitialDraft,
                defaultTimezone: deviceTimezone,
                canManage: canManage,
                disabledReason: manageDisabledReason,
                onParseNaturalLanguage: { text, offset in
                    try await botRepo.parseNaturalLanguageSchedule(text: text, tzOffsetMinutes: offset)
                },
                onCancel: {
                    showCreateSheet = false
                },
                onSave: { botId, spec in
                    let pausedSpec = RoutineWriteSpec(
                        title: spec.title,
                        promptMd: spec.promptMd,
                        scheduleMode: spec.scheduleMode,
                        timeOfDay: spec.timeOfDay,
                        daysOfWeek: spec.daysOfWeek,
                        dayOfMonth: spec.dayOfMonth,
                        cron: spec.cron,
                        timezone: spec.timezone,
                        deepDrill: spec.deepDrill,
                        paused: true
                    )
                    _ = try await botRepo.createBotRoutine(botId: botId, spec: pausedSpec)
                    showCreateSheet = false
                    createInitialDraft = nil
                    quickInput = ""
                    quickDeepDrill = false
                    userToggledDeepDrill = false
                    quickParseError = nil
                    noticeMessage = "새 일정을 일시정지 상태로 저장했습니다"
                    errorMessage = nil
                    await reload()
                }
            )
        }
        .sheet(item: $selectedDetail) { item in
            let current = snapshot.routines.first(where: { $0.routineId == item.id }) ?? item.fallback
            let canToggle = MobileBotActionGate.canToggleBotRoutine(
                scope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                currentlyPaused: current.isPaused
            )
            ScheduleDetailSheetView(
                routine: current,
                fallbackTimezone: editFallbackTimezone,
                bots: bots,
                sessionScope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                canToggle: canToggle,
                canManage: canManage,
                manageDisabledReason: manageDisabledReason,
                canRunNow: canRunNow,
                isBusy: busyRoutineIds.contains(current.routineId),
                onTogglePaused: { target in
                    try await togglePaused(target)
                },
                onUpdate: { target, spec in
                    let forwardedSpec = RoutineWriteSpec(
                        title: spec.title,
                        promptMd: spec.promptMd,
                        scheduleMode: spec.scheduleMode,
                        timeOfDay: spec.timeOfDay,
                        daysOfWeek: spec.daysOfWeek,
                        dayOfMonth: spec.dayOfMonth,
                        cron: spec.cron,
                        timezone: spec.timezone,
                        deepDrill: spec.deepDrill,
                        paused: nil,
                        omitScheduleFields: spec.omitScheduleFields,
                        omitTimezone: spec.omitTimezone,
                        omitDeepDrill: spec.omitDeepDrill
                    )
                    _ = try await botRepo.updateBotRoutine(
                        botId: target.botId,
                        routineId: target.routineId,
                        spec: forwardedSpec
                    )
                    noticeMessage = "일정을 수정했습니다"
                    errorMessage = nil
                    await reload()
                },
                onRunNow: { target in
                    try await runNow(target)
                },
                onDelete: { target in
                    try await deleteRoutine(target)
                    selectedDetail = nil
                },
                onParseNaturalLanguage: { text, offset in
                    try await botRepo.parseNaturalLanguageSchedule(text: text, tzOffsetMinutes: offset)
                },
                onOpenBot: { bot in
                    selectedDetail = nil
                    onOpenBot(bot)
                },
                onClose: {
                    selectedDetail = nil
                }
            )
        }
    }

    private func upcomingRow(_ item: ScheduleUpcomingItem, palette: AgentFlowPalette) -> some View {
        let isRunning = item.isRunning
        let formattedDate = UserFacingCopy.formatDateTimeKo(
            Date(timeIntervalSince1970: Double(item.scheduledAtMs) / 1000.0),
            dateStyle: .abbreviated
        )
        let timeStr = isRunning ? "\(item.botName) · 실행 중" : "\(item.botName) · \(formattedDate)"
        return Button {
            if let routine = snapshot.routines.first(where: { $0.routineId == item.routineId }) {
                selectedDetail = SelectedScheduleDetail(fallback: routine)
            } else if let bot = bots.first(where: { $0.id == item.botId }) {
                onOpenBot(bot)
            }
        } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    Text(item.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(timeStr)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                StatusPill(
                    text: isRunning ? "실행 중" : "예정",
                    tone: isRunning ? .running : .idle
                )
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
    }

    private func quickDraftCard(palette: AgentFlowPalette) -> some View {
        let trimmed = quickInput.trimmingCharacters(in: .whitespacesAndNewlines)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("말로 초안 채우기")
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
            Text("입력한 문장으로 새 일정 초안만 채웁니다. 바로 등록되지 않으며, 저장 후에도 일시정지 상태입니다.")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg3)
            if let manageDisabledReason {
                NaraNote(
                    message: "초안을 채우거나 저장할 수 없어요",
                    reason: manageDisabledReason,
                    tone: .neutral
                )
            }
            TextField("예: 매일 밤 10시 딥드릴로 업스트림 기능 비교 분석", text: $quickInput, axis: .vertical)
                .lineLimit(2...4)
                .textFieldStyle(.roundedBorder)
                .environment(\.isEnabled, canManage)
                .onChange(of: quickInput) { _, next in
                    quickParseError = nil
                    let clean = next.trimmingCharacters(in: .whitespacesAndNewlines)
                    if clean.isEmpty {
                        quickDeepDrill = false
                        userToggledDeepDrill = false
                    } else if !userToggledDeepDrill {
                        quickDeepDrill = next.contains("딥드릴")
                            || next.contains("딥 드릴")
                            || next.lowercased().contains("deep drill")
                    }
                }
                .accessibilityIdentifier("schedules-quick-input")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: AgentFlowSpace.u2) {
                    ForEach(bots) { bot in
                        let selected = bot.id == effectiveQuickBotId
                        Button(bot.displayName) { quickBotId = bot.id }
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(selected ? palette.bg : palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u1_5)
                            .background(Capsule().fill(selected ? palette.fg : palette.s2))
                            .environment(\.isEnabled, canManage)
                    }
                }
            }
            Toggle(isOn: Binding(
                get: { quickDeepDrill },
                set: { next in
                    quickDeepDrill = next
                    userToggledDeepDrill = true
                }
            )) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("딥 드릴 (2단계 심화 분석)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("1단계 전문가 재작성 뒤 2단계 심층 실행")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            .environment(\.isEnabled, canManage)

            if let quickParseError {
                RefusalNoticeBanner(title: "초안을 채우지 못했습니다", detail: quickParseError)
            }

            Button(isParsing ? "채우는 중…" : "초안 채우기") {
                Task { await parseQuickIntoDraft() }
            }
            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            .environment(\.isEnabled, canManage && !trimmed.isEmpty && !effectiveQuickBotId.isEmpty && !isParsing)
            .accessibilityIdentifier("schedules-quick-parse")
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }

    private func routineStatusRow(_ routine: BotRoutineSummary, palette: AgentFlowPalette) -> some View {
        Button {
            selectedDetail = SelectedScheduleDetail(fallback: routine)
        } label: {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    if !routine.botName.isEmpty {
                        Text(routine.botName)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Text(routine.displayTitleKo)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(routine.isPaused ? palette.fg2 : palette.fg)
                        .multilineTextAlignment(.leading)
                    if let summary = routine.scheduleSummary, !summary.isEmpty {
                        Text(summary)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else if let cron = routine.cron, !cron.isEmpty {
                        Text("일정 · \(cron)")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                    }
                    if let tz = routine.timezone, !tz.isEmpty {
                        Text("시간대 · \(tz)")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    if routine.isPaused {
                        Text("일시정지 중 · 상세에서 켜거나 편집")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    } else if let nextRun = routine.nextRunDate {
                        Text("다음 실행: \(UserFacingCopy.formatDateTimeKo(nextRun, dateStyle: .abbreviated))")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                    StatusPill(text: routine.statusLabelKo, tone: routine.statusTone)
                    if routine.deepDrill {
                        StatusPill(text: "딥 드릴", tone: .running)
                    }
                }
                Image(systemName: "chevron.right")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityIdentifier("schedule-row-\(routine.routineId)")
    }

    private func reload() async {
        loadGeneration &+= 1
        let generation = loadGeneration
        let requested = calendarWindow
        isLoading = true
        defer {
            if loadGeneration == generation {
                isLoading = false
            }
        }
        do {
            let loaded = try await botRepo.fetchScheduleCalendar(
                tzOffsetMinutes: tzOffsetMinutes,
                startMs: requested.startMs,
                endMs: requested.endMs
            )
            guard !Task.isCancelled, loadGeneration == generation, requested.loadKey == calendarWindow.loadKey else { return }
            snapshot = loaded
            hasLoadedSnapshot = true
            errorMessage = nil
            if let initialRoutineId, !initialRoutineId.isEmpty {
                if let matched = loaded.routines.first(where: { $0.routineId == initialRoutineId }) {
                    selectedDetail = SelectedScheduleDetail(fallback: matched)
                }
                onConsumeInitialRoutineId?()
            }
        } catch {
            guard !Task.isCancelled, loadGeneration == generation, requested.loadKey == calendarWindow.loadKey else { return }
            errorMessage = UserFacingCopy.errorMessageKo(error)
            if initialRoutineId != nil {
                onConsumeInitialRoutineId?()
            }
        }
    }

    private func parseQuickIntoDraft() async {
        let trimmed = quickInput.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetBot = effectiveQuickBotId
        guard !trimmed.isEmpty, !targetBot.isEmpty, !isParsing else { return }
        isParsing = true
        defer { isParsing = false }
        do {
            let parsed = try await botRepo.parseNaturalLanguageSchedule(text: trimmed, tzOffsetMinutes: tzOffsetMinutes)
            let overrideDeep = userToggledDeepDrill ? quickDeepDrill : (parsed.deepDrill || quickDeepDrill)
            createInitialDraft = ScheduleDraftInput.from(
                draft: parsed,
                botId: targetBot,
                fallbackTimezone: deviceTimezone,
                deepDrillOverride: overrideDeep
            )
            quickParseError = nil
            showCreateSheet = true
        } catch {
            quickParseError = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func replaceRoutineInSnapshot(_ updated: BotRoutineSummary, fallbackBotName: String) {
        let merged = updated.botName.isEmpty && !fallbackBotName.isEmpty
            ? BotRoutineSummary(
                routineId: updated.routineId,
                botId: updated.botId,
                botName: fallbackBotName,
                title: updated.title,
                promptMd: updated.promptMd,
                triggerKind: updated.triggerKind,
                state: updated.state,
                watchDisabled: updated.watchDisabled,
                cron: updated.cron,
                timeOfDay: updated.timeOfDay,
                timezone: updated.timezone,
                scheduleMode: updated.scheduleMode,
                scheduleSummary: updated.scheduleSummary,
                daysOfWeek: updated.daysOfWeek,
                dayOfMonth: updated.dayOfMonth,
                deepDrill: updated.deepDrill,
                nextRunAtMs: updated.nextRunAtMs,
                consecutiveErrors: updated.consecutiveErrors,
                needsYouCardId: updated.needsYouCardId
            )
            : updated
        let updatedRoutines = snapshot.routines.map { existing in
            existing.routineId == merged.routineId ? merged : existing
        }
        snapshot = ScheduleCalendarSnapshot(
            timezone: snapshot.timezone,
            routines: updatedRoutines,
            upcoming: snapshot.upcoming,
            occurrences: snapshot.calendarOccurrences
        )
    }

    private func togglePaused(_ routine: BotRoutineSummary) async throws -> String {
        guard !busyRoutineIds.contains(routine.routineId) else {
            throw DomainError.serverRefused(code: "routine_busy", message: "이미 상태를 바꾸는 중입니다.")
        }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        let updated = try await botRepo.toggleBotRoutine(
            botId: routine.botId,
            routineId: routine.routineId,
            paused: !routine.isPaused
        )
        let patched = updated.title == nil ? routine.withPaused(updated.isPaused, state: updated.state) : updated
        replaceRoutineInSnapshot(patched, fallbackBotName: routine.botName)
        let message = routine.isPaused ? "일정을 켰습니다" : "일정을 일시정지했습니다"
        noticeMessage = message
        errorMessage = nil
        await reload()
        return message
    }

    private func deleteRoutine(_ routine: BotRoutineSummary) async throws {
        guard !busyRoutineIds.contains(routine.routineId) else {
            throw DomainError.serverRefused(code: "routine_busy", message: "이미 처리 중입니다.")
        }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        try await botRepo.deleteBotRoutine(botId: routine.botId, routineId: routine.routineId)
        noticeMessage = "일정을 삭제했습니다"
        errorMessage = nil
        await reload()
    }

    private func runNow(_ routine: BotRoutineSummary) async throws -> String {
        guard !busyRoutineIds.contains(routine.routineId) else {
            throw DomainError.serverRefused(code: "routine_busy", message: "이미 처리 중입니다.")
        }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        _ = try await botRepo.runBotRoutineNow(botId: routine.botId, routineId: routine.routineId)
        let message = "일정을 지금 실행했습니다"
        noticeMessage = message
        errorMessage = nil
        await reload()
        return message
    }
}

private struct ScheduleNextRunsPreviewView: View {
    @Environment(\.colorScheme) private var colorScheme
    let heading: String
    let timezone: String
    let result: Result<[Date], SchedulePreviewError>
    var preservesUnsupportedTimezone: Bool = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack {
                Text(heading)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
                Text(timezone)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
            }
            switch result {
            case .success(let dates):
                ForEach(Array(dates.enumerated()), id: \.offset) { index, date in
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("\(index + 1).")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                        Text(SchedulePreviewCalculator.formatRun(date, timezone: timezone))
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg)
                    }
                }
            case .failure(let error):
                let isNeutralTimezone: Bool = {
                    if case .invalidTimezone = error {
                        return preservesUnsupportedTimezone
                    }
                    return false
                }()
                let isNeutral = error.isInformational || isNeutralTimezone
                NaraNote(
                    message: isNeutral ? (isNeutralTimezone ? "시간대 미리보기 미지원" : "반복 안내") : "미리보기를 계산할 수 없어요",
                    reason: error.messageKo,
                    tone: isNeutral ? .neutral : .failed
                )
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("schedule-preview-runs")
    }
}

public struct ScheduleDetailSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    let routine: BotRoutineSummary
    let fallbackTimezone: String
    let bots: [BotSummary]
    let sessionScope: MobileScope?
    let estopActive: Bool
    let hostMode: HostMode?
    let canToggle: Bool
    let canManage: Bool
    let manageDisabledReason: String?
    let canRunNow: Bool
    let isBusy: Bool
    let onTogglePaused: (BotRoutineSummary) async throws -> String
    let onUpdate: (BotRoutineSummary, RoutineWriteSpec) async throws -> Void
    let onRunNow: (BotRoutineSummary) async throws -> String
    let onDelete: (BotRoutineSummary) async throws -> Void
    let onParseNaturalLanguage: ((String, Int) async throws -> ParsedScheduleDraft)?
    let onOpenBot: (BotSummary) -> Void
    let onClose: () -> Void

    @State private var detailError: String?
    @State private var detailNotice: String?
    @State private var editingRoutine: BotRoutineSummary?
    @State private var confirmDelete = false
    @State private var confirmRunNow = false

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rawTz = routine.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let hasUnsupportedRawTz = !rawTz.isEmpty && SchedulePreviewCalculator.serverOffsetMinutes(for: rawTz) == nil
        let displayTz = rawTz.isEmpty ? "미지정 (\(fallbackTimezone) 기준)" : rawTz
        let previewTimezoneLabel = rawTz.isEmpty ? fallbackTimezone : rawTz
        let previewResult = SchedulePreviewCalculator.nextRuns(for: routine, fallbackTimezone: fallbackTimezone)
        let matchedBot = bots.first(where: { $0.id == routine.botId })
        let displayBotName = !routine.botName.isEmpty ? routine.botName : (matchedBot?.displayName ?? "")
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if hostMode == .bootHold {
                        InlineNotice(
                            tone: .needs,
                            icon: "pause.circle",
                            title: "재개 대기 중 · 자동 스케줄 보류",
                            detail: "호스트를 재개하기 전에는 일정이 자동으로 실행되지 않습니다."
                        )
                    }
                    if let detailError {
                        RefusalNoticeBanner(title: "일정 작업을 처리하지 못했습니다", detail: detailError)
                    }
                    if let detailNotice {
                        InlineNotice(tone: .done, icon: "checkmark.circle", title: detailNotice, detail: "")
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                if !displayBotName.isEmpty {
                                    Text(displayBotName)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Text(routine.displayTitleKo)
                                    .font(AgentFlowFont.title.weight(.bold))
                                    .foregroundStyle(palette.fg)
                            }
                            Spacer(minLength: 0)
                            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                                StatusPill(text: routine.statusLabelKo, tone: routine.statusTone)
                                if routine.deepDrill {
                                    StatusPill(text: "딥 드릴", tone: .running)
                                }
                            }
                        }
                        if let summary = routine.scheduleSummary, !summary.isEmpty {
                            Text(summary)
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg2)
                        }
                        if let cron = routine.cron, !cron.isEmpty {
                            Text("반복 식 · \(cron)")
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Text("시간대 · \(displayTz)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                        if routine.consecutiveErrors > 0 {
                            NaraNote(
                                message: "연속 오류 \(routine.consecutiveErrors)회",
                                reason: "최근 자동 실행에 실패했습니다. 지침과 권한을 확인해 주세요.",
                                tone: .failed
                            )
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        ScheduleNextRunsPreviewView(
                            heading: routine.isPaused ? "켜면 예정되는 다음 3회" : "다음 3회 예정",
                            timezone: previewTimezoneLabel,
                            result: previewResult,
                            preservesUnsupportedTimezone: hasUnsupportedRawTz
                        )
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("작업 지침")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        Text(promptText)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()

                    if sessionScope == .standard {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            Text("이 일정의 다음 자동 실행만 바꿉니다. 이미 시작한 실행과 다른 봇·일정은 그대로 유지됩니다.")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                            if estopActive {
                                NaraNote(
                                    message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                                    reason: "전체 정지가 켜져 있어 일정을 켜거나 수정할 수 없어요.",
                                    tone: .failed
                                )
                            } else if routine.isPaused && MobileBotActionGate.isHostBlocked(hostMode) {
                                NaraNote(
                                    message: "호스트 상태 때문에 켤 수 없어요",
                                    reason: "호스트가 정상 상태로 돌아오면 일정을 켤 수 있습니다.",
                                    tone: .neutral
                                )
                            }
                            Button(isBusy ? "처리 중…" : (routine.isPaused ? "일정 켜기" : "일시정지")) {
                                Task {
                                    detailError = nil
                                    detailNotice = nil
                                    do {
                                        detailNotice = try await onTogglePaused(routine)
                                    } catch {
                                        detailError = UserFacingCopy.errorMessageKo(error)
                                    }
                                }
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .environment(\.isEnabled, canToggle && !isBusy)
                            .accessibilityIdentifier("schedule-detail-toggle")

                            HStack(spacing: AgentFlowSpace.u2) {
                                Button("편집") { editingRoutine = routine }
                                    .buttonStyle(SurfaceSecondaryButtonStyle())
                                    .environment(\.isEnabled, canManage && !isBusy)
                                    .accessibilityIdentifier("schedule-detail-edit")

                                Button("지금 실행") { confirmRunNow = true }
                                    .buttonStyle(SurfaceSecondaryButtonStyle())
                                    .environment(\.isEnabled, canRunNow && !isBusy)
                                    .accessibilityIdentifier("schedule-detail-run-now")
                            }
                            Button("삭제") { confirmDelete = true }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .environment(\.isEnabled, canManage && !isBusy)
                                .accessibilityIdentifier("schedule-detail-delete")
                        }
                        .padding(AgentFlowSpace.u3)
                        .agentFlowCard()
                    } else {
                        NaraNote(
                            message: "조회 전용 권한",
                            reason: "보기 전용으로 연결된 기기에서는 일정을 켜거나 수정할 수 없어요.",
                            tone: .neutral
                        )
                    }

                    if let matchedBot {
                        Button("\(matchedBot.displayName) 대화 열기") {
                            onOpenBot(matchedBot)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("schedule-detail-open-bot")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
            }
            .navigationTitle("일정 상세")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
            .sheet(item: $editingRoutine) { target in
                RoutineEditorSheetView(
                    titleLabel: "일정 편집",
                    bots: bots,
                    initialBotId: target.botId,
                    lockBot: true,
                    initialRoutine: target,
                    initialDraft: nil,
                    defaultTimezone: fallbackTimezone,
                    canManage: canManage,
                    disabledReason: manageDisabledReason,
                    onParseNaturalLanguage: onParseNaturalLanguage,
                    onCancel: { editingRoutine = nil },
                    onSave: { _, spec in
                        detailError = nil
                        detailNotice = nil
                        try await onUpdate(target, spec)
                        editingRoutine = nil
                        detailNotice = "일정을 수정했습니다"
                    }
                )
            }
            .alert("일정 삭제", isPresented: $confirmDelete) {
                Button("취소", role: .cancel) {}
                Button("삭제") {
                    Task {
                        detailError = nil
                        detailNotice = nil
                        do {
                            try await onDelete(routine)
                        } catch {
                            detailError = UserFacingCopy.errorMessageKo(error)
                        }
                    }
                }
            } message: {
                Text("'\(routine.displayTitleKo)' 일정을 삭제할까요?")
            }
            .alert("예약 일정 지금 실행", isPresented: $confirmRunNow) {
                Button("취소", role: .cancel) {}
                Button("지금 실행") {
                    Task {
                        detailError = nil
                        detailNotice = nil
                        do {
                            detailNotice = try await onRunNow(routine)
                        } catch {
                            detailError = UserFacingCopy.errorMessageKo(error)
                        }
                    }
                }
            } message: {
                Text(preRunNoticeMessage(for: routine))
            }
        }
    }

    private var promptText: String {
        let trimmed = (routine.promptMd ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "등록된 작업 지침이 없습니다." : trimmed
    }

    private func preRunNoticeMessage(for routine: BotRoutineSummary) -> String {
        var lines: [String] = []
        let header = routine.botName.isEmpty ? routine.displayTitleKo : "\(routine.botName) · \(routine.displayTitleKo)"
        lines.append(header)
        lines.append("데스크톱 호스트에서 즉시 1회 실행되며 기존 정기 예약 일정은 그대로 유지됩니다.")
        if routine.deepDrill {
            lines.append("딥 드릴이 켜져 있어 1단계 전문가 재작성 뒤 2단계 심층 분석을 실행합니다.")
        }
        if routine.isPaused {
            lines.append("현재 일시정지 상태지만 1회 즉시 실행은 진행되며 상태는 일시정지로 남습니다.")
        }
        return lines.joined(separator: "\n")
    }
}

public struct RoutineEditorSheetView: View {
    private let titleLabel: String
    private let bots: [BotSummary]
    private let lockBot: Bool
    private let initialRoutine: BotRoutineSummary?
    private let initialDraftSnapshot: ScheduleDraftInput
    private let defaultTimezone: String
    private let canManage: Bool
    private let disabledReason: String?
    private let onParseNaturalLanguage: ((String, Int) async throws -> ParsedScheduleDraft)?
    private let onCancel: () -> Void
    private let onSave: (String, RoutineWriteSpec) async throws -> Void

    @State private var selectedBotId: String
    @State private var title: String
    @State private var scheduleMode: String
    @State private var selectedWeekdays: Set<Int>
    @State private var dayOfMonth: Int
    @State private var timeOfDay: String
    @State private var cron: String
    @State private var timezone: String
    @State private var deepDrill: Bool
    @State private var userToggledDeepDrill = false
    @State private var promptMd: String
    @State private var nlInput = ""
    @State private var isParsingNL = false
    @State private var nlError: String?
    @State private var nlNotice: String?
    @State private var isSaving = false
    @State private var saveError: String?

    private let modes: [(String, String)] = [
        ("daily", "매일"),
        ("weekdays", "평일"),
        ("weekly", "매주"),
        ("monthly", "매월"),
        ("custom", "직접 cron"),
    ]

    private let weekdayChoices: [(Int, String)] = [
        (1, "월"),
        (2, "화"),
        (3, "수"),
        (4, "목"),
        (5, "금"),
        (6, "토"),
        (0, "일"),
    ]

    public init(
        titleLabel: String,
        bots: [BotSummary],
        initialBotId: String,
        lockBot: Bool,
        initialRoutine: BotRoutineSummary?,
        initialDraft: ScheduleDraftInput? = nil,
        defaultTimezone: String = TimeZone.current.identifier,
        canManage: Bool = true,
        disabledReason: String? = nil,
        onParseNaturalLanguage: ((String, Int) async throws -> ParsedScheduleDraft)? = nil,
        onCancel: @escaping () -> Void,
        onSave: @escaping (String, RoutineWriteSpec) async throws -> Void
    ) {
        self.titleLabel = titleLabel
        self.bots = bots
        self.lockBot = lockBot
        self.initialRoutine = initialRoutine
        self.defaultTimezone = defaultTimezone
        self.canManage = canManage
        self.disabledReason = disabledReason
        self.onParseNaturalLanguage = onParseNaturalLanguage
        self.onCancel = onCancel
        self.onSave = onSave

        let fallbackTz = SchedulePreviewCalculator.normalizedTimezone(
            defaultTimezone,
            fallback: SchedulePreviewCalculator.serverSupportedTimezone(for: .current)
        )
        let seed: ScheduleDraftInput
        if let initialDraft {
            seed = initialDraft
        } else if let initialRoutine {
            seed = ScheduleDraftInput.from(routine: initialRoutine, fallbackTimezone: "")
        } else {
            seed = ScheduleDraftInput(
                botId: initialBotId,
                timezone: fallbackTz,
                deepDrill: true
            )
        }
        self.initialDraftSnapshot = seed
        let resolvedBot = !seed.botId.isEmpty ? seed.botId : (!initialBotId.isEmpty ? initialBotId : (bots.first?.id ?? ""))
        _selectedBotId = State(initialValue: resolvedBot)
        _title = State(initialValue: seed.title)
        _scheduleMode = State(initialValue: seed.scheduleMode)
        _selectedWeekdays = State(initialValue: seed.daysOfWeek.isEmpty ? [1] : seed.daysOfWeek)
        _dayOfMonth = State(initialValue: max(1, min(31, seed.dayOfMonth)))
        _timeOfDay = State(initialValue: seed.timeOfDay)
        _cron = State(initialValue: seed.cron)
        let initialTz = initialRoutine != nil
            ? seed.timezone
            : SchedulePreviewCalculator.normalizedTimezone(seed.timezone, fallback: fallbackTz)
        _timezone = State(initialValue: initialTz)
        _deepDrill = State(initialValue: seed.deepDrill)
        _promptMd = State(initialValue: seed.promptMd)
    }

    private var currentDraft: ScheduleDraftInput {
        ScheduleDraftInput(
            title: title,
            botId: selectedBotId,
            promptMd: promptMd,
            scheduleMode: scheduleMode,
            timeOfDay: timeOfDay,
            daysOfWeek: selectedWeekdays,
            dayOfMonth: dayOfMonth,
            cron: cron,
            timezone: timezone,
            deepDrill: deepDrill
        )
    }

    private var selectableTimezones: [String] {
        var zones = SchedulePreviewCalculator.selectableTimezones(
            including: [
                timezone,
                initialRoutine?.timezone,
                defaultTimezone,
                SchedulePreviewCalculator.serverSupportedTimezone(for: .current),
            ]
        )
        if initialRoutine != nil {
            let initialRaw = initialDraftSnapshot.timezone
            if initialRaw.isEmpty {
                if !zones.contains("") {
                    zones.insert("", at: 0)
                }
            } else if !zones.contains(initialRaw) {
                zones.insert(initialRaw, at: 0)
            }
        }
        return zones
    }

    private var scheduleChanged: Bool {
        guard initialRoutine != nil, !isPreservingUnsupportedMode else { return false }
        return currentDraft.scheduleMode != initialDraftSnapshot.scheduleMode
            || currentDraft.timeOfDay != initialDraftSnapshot.timeOfDay
            || currentDraft.daysOfWeek != initialDraftSnapshot.daysOfWeek
            || currentDraft.dayOfMonth != initialDraftSnapshot.dayOfMonth
            || currentDraft.cron != initialDraftSnapshot.cron
    }

    private var timezoneChanged: Bool {
        guard initialRoutine != nil, !isPreservingUnsupportedMode else { return false }
        return currentDraft.timezone != initialDraftSnapshot.timezone
    }

    private var preservesUnsupportedExistingTimezone: Bool {
        guard initialRoutine != nil, !timezoneChanged else { return false }
        let raw = initialDraftSnapshot.timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        return !raw.isEmpty && SchedulePreviewCalculator.serverOffsetMinutes(for: raw) == nil
    }

    private var previewTimezone: String {
        let trimmed = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? defaultTimezone : trimmed
    }

    private var isPreservingUnsupportedMode: Bool {
        initialRoutine != nil && !ScheduleDraftInput.isEditableScheduleMode(scheduleMode)
    }

    private var previewResult: Result<[Date], SchedulePreviewError> {
        if isPreservingUnsupportedMode, let initialRoutine {
            return SchedulePreviewCalculator.nextRuns(for: initialRoutine, fallbackTimezone: previewTimezone)
        }
        return SchedulePreviewCalculator.nextRuns(
            mode: scheduleMode,
            timeOfDay: timeOfDay,
            daysOfWeek: currentDraft.effectiveDaysOfWeek(),
            dayOfMonth: currentDraft.effectiveDayOfMonth(),
            customCron: cron,
            timezone: previewTimezone
        )
    }

    private var canSaveDraft: Bool {
        guard canManage, !isSaving, !selectedBotId.isEmpty else { return false }
        let hasText = !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !promptMd.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        guard hasText else { return false }
        return SchedulePreviewCalculator.canSaveDraft(
            isEditing: initialRoutine != nil,
            isPreservingUnsupportedMode: isPreservingUnsupportedMode,
            scheduleChanged: scheduleChanged,
            timezoneChanged: timezoneChanged,
            previewResult: previewResult
        )
    }

    public var body: some View {
        NavigationStack {
            Form {
                if let disabledReason {
                    Section {
                        NaraNote(message: "지금은 저장할 수 없어요", reason: disabledReason, tone: .neutral)
                    }
                }
                if let saveError {
                    Section {
                        NaraNote(message: "저장하지 못했어요", reason: saveError, tone: .failed)
                    }
                }
                if let onParseNaturalLanguage, !isPreservingUnsupportedMode {
                    Section {
                        TextField("예: 평일 오전 9시 PR 요약", text: $nlInput, axis: .vertical)
                            .lineLimit(1...3)
                            .environment(\.isEnabled, canManage)
                            .accessibilityIdentifier("schedule-editor-nl-input")
                        if let nlError {
                            NaraNote(message: "초안을 채우지 못했어요", reason: nlError, tone: .failed)
                        }
                        if let nlNotice {
                            InlineNotice(tone: .done, icon: "checkmark.circle", title: nlNotice, detail: "")
                        }
                        Button(isParsingNL ? "채우는 중…" : "초안 채우기") {
                            Task { await applyNaturalLanguageDraft(using: onParseNaturalLanguage) }
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .environment(\.isEnabled, canManage && !isParsingNL && !nlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .accessibilityIdentifier("schedule-editor-nl-fill")
                    } header: {
                        Text("말로 채우기 (초안만)")
                    } footer: {
                        Text("입력한 문장으로 아래 칸만 채웁니다. 이미 작성한 제목·지침·딥 드릴 설정은 보존합니다.")
                    }
                }
                if !lockBot, !bots.isEmpty {
                    Section("담당 봇") {
                        Picker("봇", selection: $selectedBotId) {
                            ForEach(bots) { bot in
                                Text(bot.displayName).tag(bot.id)
                            }
                        }
                    }
                }
                Section("반복 시각 · 시간대") {
                    TextField("제목", text: $title)
                        .accessibilityIdentifier("schedule-editor-title")
                    if isPreservingUnsupportedMode {
                        NaraNote(
                            message: "기존 반복 방식 유지 · \(scheduleMode)",
                            reason: "이 반복 방식은 앱에서 바꾸지 않습니다. 제목과 작업 지침만 수정할 수 있어요.",
                            tone: .neutral
                        )
                    } else {
                        Picker("반복 주기", selection: $scheduleMode) {
                            ForEach(modes, id: \.0) { item in
                                Text(item.1).tag(item.0)
                            }
                        }
                        if scheduleMode == "weekly" {
                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                                ForEach(weekdayChoices, id: \.0) { day in
                                    let active = selectedWeekdays.contains(day.0)
                                    FilterChip(title: day.1, isSelected: active) {
                                        if active {
                                            if selectedWeekdays.count > 1 {
                                                selectedWeekdays.remove(day.0)
                                            }
                                        } else {
                                            selectedWeekdays.insert(day.0)
                                        }
                                    }
                                }
                            }
                        }
                        if scheduleMode == "monthly" {
                            Stepper("매월 \(dayOfMonth)일", value: $dayOfMonth, in: 1...31)
                        }
                        if scheduleMode == "custom" {
                            TextField("Cron 식 (예: 0 22 * * *)", text: $cron)
                                .accessibilityIdentifier("schedule-editor-cron")
                        } else {
                            TextField("실행 시각 (HH:MM)", text: $timeOfDay)
                                .accessibilityIdentifier("schedule-editor-time")
                        }
                        Picker("시간대", selection: $timezone) {
                            ForEach(selectableTimezones, id: \.self) { zone in
                                if zone.isEmpty {
                                    Text("미지정 (기존 유지)").tag(zone)
                                } else if SchedulePreviewCalculator.serverOffsetMinutes(for: zone) == nil {
                                    Text("\(zone) (기존 유지)").tag(zone)
                                } else {
                                    Text(zone).tag(zone)
                                }
                            }
                        }
                        .accessibilityIdentifier("schedule-editor-timezone")
                    }
                    Toggle("딥 드릴 (2단계 심화 분석)", isOn: Binding(
                        get: { deepDrill },
                        set: { next in
                            deepDrill = next
                            userToggledDeepDrill = true
                        }
                    ))
                }
                Section("다음 3회 미리보기") {
                    ScheduleNextRunsPreviewView(
                        heading: "예상 실행 시각",
                        timezone: previewTimezone,
                        result: previewResult,
                        preservesUnsupportedTimezone: preservesUnsupportedExistingTimezone
                    )
                }
                Section {
                    Button("기능 비교 딥드릴 프리셋 채우기") {
                        promptMd = iosFeatureCompareDeepDrillPrompt
                        deepDrill = true
                        if title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            title = "기능 추가 비교 · 반영 제안"
                        }
                    }
                    TextEditor(text: $promptMd)
                        .frame(minHeight: 120)
                        .accessibilityIdentifier("schedule-editor-prompt")
                } header: {
                    Text("작업 지침")
                }
                Section {
                    if let initialRoutine {
                        NaraNote(
                            message: initialRoutine.isPaused ? "현재 상태: 일시정지" : "현재 상태: 켜짐",
                            reason: "저장해도 켜짐·일시정지 상태와 진행 중인 실행은 바뀌지 않습니다. 켜기·일시정지는 일정 상세에서만 바꿉니다.",
                            tone: .neutral
                        )
                    } else {
                        NaraNote(
                            message: "일시정지 상태로 저장됩니다",
                            reason: "새 일정은 꺼진 상태로 저장되며, 일정 상세에서 확인한 뒤 켤 수 있어요.",
                            tone: .neutral
                        )
                    }
                }
            }
            .navigationTitle(titleLabel)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소", action: onCancel)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(isSaving ? "저장 중…" : "저장") {
                        guard canSaveDraft else { return }
                        isSaving = true
                        saveError = nil
                        let resolvedPaused: Bool? = initialRoutine == nil ? true : nil
                        let spec: RoutineWriteSpec
                        if let initialRoutine {
                            let deepDrillChanged = currentDraft.deepDrill != initialDraftSnapshot.deepDrill
                            if isPreservingUnsupportedMode {
                                spec = currentDraft.makePreservingWriteSpec(
                                    for: initialRoutine,
                                    paused: resolvedPaused,
                                    omitDeepDrill: !deepDrillChanged
                                )
                            } else {
                                spec = currentDraft.makeWriteSpec(
                                    paused: resolvedPaused,
                                    omitScheduleFields: !scheduleChanged,
                                    omitTimezone: !timezoneChanged,
                                    omitDeepDrill: !deepDrillChanged
                                )
                            }
                        } else {
                            spec = currentDraft.makeWriteSpec(paused: resolvedPaused)
                        }
                        Task {
                            defer { isSaving = false }
                            do {
                                try await onSave(selectedBotId, spec)
                            } catch {
                                saveError = UserFacingCopy.errorMessageKo(error)
                            }
                        }
                    }
                    .environment(\.isEnabled, canSaveDraft)
                    .accessibilityIdentifier("schedule-editor-save")
                }
            }
        }
    }

    private func applyNaturalLanguageDraft(
        using parse: (String, Int) async throws -> ParsedScheduleDraft
    ) async {
        let trimmed = nlInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isParsingNL else { return }
        isParsingNL = true
        nlError = nil
        nlNotice = nil
        defer { isParsingNL = false }
        do {
            let offset = SchedulePreviewCalculator.tzOffsetMinutes(for: previewTimezone)
            let parsed = try await parse(trimmed, offset)
            let (merged, preservedContent) = currentDraft.mergingNaturalLanguageDraft(
                parsed,
                fallbackTimezone: previewTimezone,
                preserveExistingContent: initialRoutine != nil,
                preserveDeepDrill: userToggledDeepDrill
            )
            title = merged.title
            promptMd = merged.promptMd
            scheduleMode = merged.scheduleMode
            selectedWeekdays = merged.daysOfWeek
            dayOfMonth = merged.dayOfMonth
            timeOfDay = merged.timeOfDay
            cron = merged.cron
            timezone = merged.timezone
            deepDrill = merged.deepDrill
            nlNotice = preservedContent
                ? "일정 칸만 채웠습니다. 기존 제목·지침·딥 드릴 설정은 유지했습니다."
                : "초안을 채웠습니다. 내용을 확인한 뒤 저장하세요."
        } catch {
            nlError = UserFacingCopy.errorMessageKo(error)
        }
    }
}
