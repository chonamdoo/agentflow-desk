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
            ? "위 입력창에 자연어로 입력하거나 '+ 추가'를 눌러 봇 스케줄을 만들어 보세요."
            : "새로고침을 눌러 최신 스케줄을 확인하세요."
    }

    var title: String {
        canCreate ? "새 스케줄 만들기" : "새로고침"
    }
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
    private let onOpenBot: (BotSummary) -> Void

    @State private var showsTimeBasis = false
    @State private var snapshot = ScheduleCalendarSnapshot()
    @State private var isLoading = false
    @State private var loadGeneration: UInt64 = 0
    @State private var errorMessage: String?
    @State private var noticeMessage: String?
    @State private var busyRoutineIds: Set<String> = []

    @State private var quickInput = ""
    @State private var quickBotId = ""
    @State private var quickDeepDrill = false
    @State private var userToggledDeepDrill = false
    @State private var parsedDraft: ParsedScheduleDraft?
    @State private var parsedSourceText: String?
    @State private var isParsing = false
    @State private var isQuickSubmitting = false

    @State private var showCreateSheet = false
    @State private var editingRoutine: BotRoutineSummary?
    @State private var pendingDeleteRoutine: BotRoutineSummary?
    @State private var pendingRunRoutine: BotRoutineSummary?
    @State private var calendarWindow = ScheduleCalendarWindow(range: .week, containing: Date(), calendar: .current)

    public init(
        botRepo: any BotRepository,
        bots: [BotSummary],
        sessionScope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        onOpenBot: @escaping (BotSummary) -> Void
    ) {
        self.botRepo = botRepo
        self.bots = bots
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.onOpenBot = onOpenBot
    }

    private var tzOffsetMinutes: Int {
        TimeZone.current.secondsFromGMT() / 60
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
                        Button("+ 추가") { showCreateSheet = true }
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
                    quickAddCard(palette: palette)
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
                            if let bot = bots.first(where: { $0.id == item.botId }) {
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
                                showCreateSheet = true
                            } else {
                                Task { await reload() }
                            }
                        }
                    )
                } else {
                    ForEach(snapshot.routines) { routine in
                        routineCard(routine, palette: palette)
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
        .sheet(isPresented: $showCreateSheet) {
            RoutineEditorSheetView(
                titleLabel: "새 스케줄 만들기",
                bots: bots,
                initialBotId: effectiveQuickBotId,
                lockBot: false,
                initialRoutine: nil,
                onCancel: { showCreateSheet = false },
                onSave: { botId, spec in
                    _ = try await botRepo.createBotRoutine(botId: botId, spec: spec)
                    showCreateSheet = false
                    noticeMessage = "새 스케줄을 추가했습니다"
                    errorMessage = nil
                    await reload()
                }
            )
        }
        .sheet(item: $editingRoutine) { routine in
            RoutineEditorSheetView(
                titleLabel: "스케줄 편집",
                bots: bots,
                initialBotId: routine.botId,
                lockBot: true,
                initialRoutine: routine,
                onCancel: { editingRoutine = nil },
                onSave: { botId, spec in
                    _ = try await botRepo.updateBotRoutine(botId: botId, routineId: routine.routineId, spec: spec)
                    editingRoutine = nil
                    noticeMessage = "스케줄을 수정했습니다"
                    errorMessage = nil
                    await reload()
                }
            )
        }
        .alert("스케줄 삭제", isPresented: Binding(
            get: { pendingDeleteRoutine != nil },
            set: { if !$0 { pendingDeleteRoutine = nil } }
        )) {
            Button("취소", role: .cancel) { pendingDeleteRoutine = nil }
            Button("삭제", role: .destructive) {
                guard let target = pendingDeleteRoutine else { return }
                pendingDeleteRoutine = nil
                Task { await deleteRoutine(target) }
            }
        } message: {
            Text("'\(pendingDeleteRoutine?.displayTitleKo ?? "")' 스케줄을 삭제할까요?")
        }
        .alert("예약 스케줄 지금 실행", isPresented: Binding(
            get: { pendingRunRoutine != nil },
            set: { if !$0 { pendingRunRoutine = nil } }
        )) {
            Button("취소", role: .cancel) { pendingRunRoutine = nil }
            Button("지금 실행") {
                guard let target = pendingRunRoutine else { return }
                pendingRunRoutine = nil
                Task { await runNow(target) }
            }
        } message: {
            Text(preRunNoticeMessage(for: pendingRunRoutine))
        }
    }

    private func upcomingRow(_ item: ScheduleUpcomingItem, palette: AgentFlowPalette) -> some View {
        let isRunning = item.isRunning
        let formattedDate = UserFacingCopy.formatDateTimeKo(
            Date(timeIntervalSince1970: Double(item.scheduledAtMs) / 1000.0),
            dateStyle: .abbreviated
        )
        let timeStr = isRunning ? "\(item.botName) · 실행 중" : "\(item.botName) · \(formattedDate)"
        return HStack(spacing: AgentFlowSpace.u3) {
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
        .onTapGesture {
            if let bot = bots.first(where: { $0.id == item.botId }) {
                onOpenBot(bot)
            }
        }
    }

    private func quickAddCard(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("말로 빠르게 스케줄 만들기")
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
            TextField("예: 매일 밤 10시 딥드릴로 업스트림 기능 비교 분석", text: $quickInput, axis: .vertical)
                .lineLimit(2...4)
                .textFieldStyle(.roundedBorder)
                .onChange(of: quickInput) { _, next in
                    parsedDraft = nil
                    parsedSourceText = nil
                    let trimmed = next.trimmingCharacters(in: .whitespacesAndNewlines)
                    if trimmed.isEmpty {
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

            if let draft = parsedDraft {
                let summary = draft.scheduleSummary.isEmpty ? (draft.cron ?? draft.scheduleMode) : draft.scheduleSummary
                let previewDeep = userToggledDeepDrill ? quickDeepDrill : (draft.deepDrill || quickDeepDrill)
                InlineNotice(
                    tone: .done,
                    icon: "calendar",
                    title: "해석된 일정 · \(summary)\(previewDeep ? " · 딥 드릴" : "")",
                    detail: draft.title
                )
            }

            HStack(spacing: AgentFlowSpace.u2) {
                Button(isParsing ? "해석 중…" : "미리보기") {
                    Task { await parseQuick() }
                }
                .buttonStyle(.bordered)
                .environment(\.isEnabled, canManage && !quickInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isParsing)

                Button(isQuickSubmitting ? "등록 중…" : "바로 등록") {
                    Task { await submitQuick() }
                }
                .buttonStyle(.borderedProminent)
                .environment(\.isEnabled, canManage && !quickInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !effectiveQuickBotId.isEmpty && !isQuickSubmitting)
                .accessibilityIdentifier("schedules-quick-submit")
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }

    private func routineCard(_ routine: BotRoutineSummary, palette: AgentFlowPalette) -> some View {
        let busy = busyRoutineIds.contains(routine.routineId)
        let canToggle = MobileBotActionGate.canToggleBotRoutine(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            currentlyPaused: routine.isPaused
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    if !routine.botName.isEmpty {
                        Text(routine.botName)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Text(routine.displayTitleKo)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    if let summary = routine.scheduleSummary, !summary.isEmpty {
                        Text(summary)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else if let cron = routine.cron, !cron.isEmpty {
                        Text("일정 · \(cron)")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                    }
                    if let nextRun = routine.nextRunDate {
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
            }

            if sessionScope == .standard {
                VStack(spacing: AgentFlowSpace.u2) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Button(busy ? "처리 중…" : "지금 실행") {
                            pendingRunRoutine = routine
                        }
                        .frame(maxWidth: .infinity)
                        .buttonStyle(.borderedProminent)
                        .environment(\.isEnabled, canRunNow && !busy)

                        Button(routine.isPaused ? "다시 켜기" : "일시 멈춤") {
                            Task { await togglePaused(routine) }
                        }
                        .frame(maxWidth: .infinity)
                        .buttonStyle(.bordered)
                        .environment(\.isEnabled, canToggle && !busy)
                    }
                    HStack(spacing: AgentFlowSpace.u2) {
                        Button("편집") { editingRoutine = routine }
                            .frame(maxWidth: .infinity)
                            .buttonStyle(.bordered)
                            .environment(\.isEnabled, canManage && !busy)

                        Button("삭제", role: .destructive) { pendingDeleteRoutine = routine }
                            .frame(maxWidth: .infinity)
                            .buttonStyle(.bordered)
                            .environment(\.isEnabled, canManage && !busy)
                    }
                }
                .font(AgentFlowFont.xxs.weight(.semibold))
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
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
            errorMessage = nil
        } catch {
            guard !Task.isCancelled, loadGeneration == generation, requested.loadKey == calendarWindow.loadKey else { return }
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func parseQuick() async {
        let trimmed = quickInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isParsing else { return }
        isParsing = true
        defer { isParsing = false }
        do {
            let draft = try await botRepo.parseNaturalLanguageSchedule(text: trimmed, tzOffsetMinutes: tzOffsetMinutes)
            parsedDraft = draft
            parsedSourceText = trimmed
            if !userToggledDeepDrill {
                quickDeepDrill = draft.deepDrill
            }
            errorMessage = nil
        } catch {
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func submitQuick() async {
        let trimmed = quickInput.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetBot = effectiveQuickBotId
        guard !trimmed.isEmpty, !targetBot.isEmpty, !isQuickSubmitting else { return }
        isQuickSubmitting = true
        defer { isQuickSubmitting = false }
        do {
            let draft: ParsedScheduleDraft
            if let existing = parsedDraft, parsedSourceText == trimmed {
                draft = existing
            } else {
                draft = try await botRepo.parseNaturalLanguageSchedule(text: trimmed, tzOffsetMinutes: tzOffsetMinutes)
            }
            let effectiveDeepDrill = userToggledDeepDrill ? quickDeepDrill : (draft.deepDrill || quickDeepDrill)
            let spec = RoutineWriteSpec(
                title: draft.title.isEmpty ? String(trimmed.prefix(60)) : draft.title,
                promptMd: draft.promptMd.isEmpty ? trimmed : draft.promptMd,
                scheduleMode: draft.scheduleMode,
                timeOfDay: draft.timeOfDay,
                daysOfWeek: draft.daysOfWeek.isEmpty ? nil : draft.daysOfWeek,
                dayOfMonth: draft.dayOfMonth,
                cron: draft.cron,
                timezone: draft.timezone ?? snapshot.timezone,
                deepDrill: effectiveDeepDrill,
                paused: false
            )
            _ = try await botRepo.createBotRoutine(botId: targetBot, spec: spec)
            quickInput = ""
            parsedDraft = nil
            parsedSourceText = nil
            quickDeepDrill = false
            userToggledDeepDrill = false
            noticeMessage = "새 스케줄을 등록했습니다"
            errorMessage = nil
            await reload()
        } catch {
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func togglePaused(_ routine: BotRoutineSummary) async {
        guard !busyRoutineIds.contains(routine.routineId) else { return }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        do {
            _ = try await botRepo.toggleBotRoutine(botId: routine.botId, routineId: routine.routineId, paused: !routine.isPaused)
            noticeMessage = routine.isPaused ? "스케줄을 다시 켰습니다" : "스케줄을 일시 멈춤했습니다"
            errorMessage = nil
            await reload()
        } catch {
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func deleteRoutine(_ routine: BotRoutineSummary) async {
        guard !busyRoutineIds.contains(routine.routineId) else { return }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        do {
            try await botRepo.deleteBotRoutine(botId: routine.botId, routineId: routine.routineId)
            noticeMessage = "스케줄을 삭제했습니다"
            errorMessage = nil
            await reload()
        } catch {
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }

    private func preRunNoticeMessage(for routine: BotRoutineSummary?) -> String {
        guard let routine else { return "" }
        var lines: [String] = []
        let header = routine.botName.isEmpty ? routine.displayTitleKo : "\(routine.botName) · \(routine.displayTitleKo)"
        lines.append(header)
        lines.append("데스크톱 호스트에서 즉시 1회 실행되며 기존 정기 예약 일정은 그대로 유지됩니다.")
        if routine.deepDrill {
            lines.append("딥 드릴이 켜져 있어 1단계 전문가 재작성 뒤 2단계 심층 분석을 실행합니다.")
        }
        if routine.isPaused {
            lines.append("현재 일시 멈춤 상태지만 1회 즉시 실행은 진행됩니다.")
        }
        return lines.joined(separator: "\n")
    }

    private func runNow(_ routine: BotRoutineSummary) async {
        guard !busyRoutineIds.contains(routine.routineId) else { return }
        busyRoutineIds.insert(routine.routineId)
        defer { busyRoutineIds.remove(routine.routineId) }
        do {
            _ = try await botRepo.runBotRoutineNow(botId: routine.botId, routineId: routine.routineId)
            noticeMessage = "스케줄을 지금 실행했습니다"
            errorMessage = nil
            await reload()
        } catch {
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }
}

public struct RoutineEditorSheetView: View {
    private let titleLabel: String
    private let bots: [BotSummary]
    private let lockBot: Bool
    private let initialRoutine: BotRoutineSummary?
    private let onCancel: () -> Void
    private let onSave: (String, RoutineWriteSpec) async throws -> Void

    @State private var selectedBotId: String
    @State private var title: String
    @State private var scheduleMode: String
    @State private var selectedWeekdays: Set<Int>
    @State private var timeOfDay: String
    @State private var cron: String
    @State private var deepDrill: Bool
    @State private var promptMd: String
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
        onCancel: @escaping () -> Void,
        onSave: @escaping (String, RoutineWriteSpec) async throws -> Void
    ) {
        self.titleLabel = titleLabel
        self.bots = bots
        self.lockBot = lockBot
        self.initialRoutine = initialRoutine
        self.onCancel = onCancel
        self.onSave = onSave
        let initialDays = Set((initialRoutine?.daysOfWeek ?? []).filter { (0...6).contains($0) })
        _selectedBotId = State(initialValue: initialBotId)
        _title = State(initialValue: initialRoutine?.title ?? "")
        _scheduleMode = State(initialValue: initialRoutine?.scheduleMode ?? "daily")
        _selectedWeekdays = State(initialValue: initialDays.isEmpty ? [1] : initialDays)
        _timeOfDay = State(initialValue: initialRoutine?.timeOfDay ?? "22:00")
        _cron = State(initialValue: initialRoutine?.cron ?? "")
        _deepDrill = State(initialValue: initialRoutine?.deepDrill ?? true)
        _promptMd = State(initialValue: initialRoutine?.promptMd ?? "")
    }

    public var body: some View {
        NavigationStack {
            Form {
                if let saveError {
                    Section {
                        Text(saveError)
                            .foregroundStyle(.red)
                    }
                }
                if !lockBot, !bots.isEmpty {
                    Section("대상 봇") {
                        Picker("봇", selection: $selectedBotId) {
                            ForEach(bots) { bot in
                                Text(bot.displayName).tag(bot.id)
                            }
                        }
                    }
                }
                Section("스케줄") {
                    TextField("스케줄 이름", text: $title)
                    Picker("반복 주기", selection: $scheduleMode) {
                        ForEach(modes, id: \.0) { item in
                            Text(item.1).tag(item.0)
                        }
                    }
                    if scheduleMode == "weekly" {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            ForEach(weekdayChoices, id: \.0) { day in
                                let active = selectedWeekdays.contains(day.0)
                                Button(day.1) {
                                    if active {
                                        if selectedWeekdays.count > 1 {
                                            selectedWeekdays.remove(day.0)
                                        }
                                    } else {
                                        selectedWeekdays.insert(day.0)
                                    }
                                }
                                .buttonStyle(.bordered)
                                .tint(active ? .accentColor : .secondary)
                            }
                        }
                    }
                    if scheduleMode == "custom" {
                        TextField("Cron 식 (예: 0 22 * * *)", text: $cron)
                    } else {
                        TextField("실행 시각 (HH:MM)", text: $timeOfDay)
                    }
                    Toggle("딥 드릴 (2단계 심화 분석)", isOn: $deepDrill)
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
                } header: {
                    Text("실행 지시")
                }
            }
            .navigationTitle(titleLabel)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소", action: onCancel)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(isSaving ? "저장 중…" : "저장") {
                        guard !isSaving else { return }
                        isSaving = true
                        saveError = nil
                        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
                        let cleanPrompt = promptMd.trimmingCharacters(in: .whitespacesAndNewlines)
                        let effectiveDays: [Int]?
                        switch scheduleMode {
                        case "weekly":
                            let chosen = selectedWeekdays.sorted()
                            effectiveDays = chosen.isEmpty ? [1] : chosen
                        case "weekdays":
                            effectiveDays = [1, 2, 3, 4, 5]
                        default:
                            effectiveDays = nil
                        }
                        let effectiveDom = scheduleMode == "monthly" ? (initialRoutine?.dayOfMonth ?? 1) : nil
                        let effectiveCron = scheduleMode == "custom"
                            ? (cron.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : cron.trimmingCharacters(in: .whitespacesAndNewlines))
                            : buildPresetCron(mode: scheduleMode, timeOfDay: timeOfDay, daysOfWeek: effectiveDays, dayOfMonth: effectiveDom)
                        let spec = RoutineWriteSpec(
                            title: cleanTitle.isEmpty ? String(cleanPrompt.prefix(48)) : cleanTitle,
                            promptMd: cleanPrompt.isEmpty ? cleanTitle : cleanPrompt,
                            scheduleMode: scheduleMode,
                            timeOfDay: scheduleMode == "custom" ? nil : timeOfDay.trimmingCharacters(in: .whitespacesAndNewlines),
                            daysOfWeek: effectiveDays,
                            dayOfMonth: effectiveDom,
                            cron: effectiveCron,
                            timezone: initialRoutine?.timezone ?? "Asia/Seoul",
                            deepDrill: deepDrill,
                            paused: initialRoutine?.isPaused ?? false
                        )
                        Task {
                            defer { isSaving = false }
                            do {
                                try await onSave(selectedBotId, spec)
                            } catch {
                                saveError = UserFacingCopy.errorMessageKo(error)
                            }
                        }
                    }
                    .environment(\.isEnabled, !isSaving && !selectedBotId.isEmpty && (!title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !promptMd.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))
                }
            }
        }
    }

    private func buildPresetCron(
        mode: String,
        timeOfDay: String,
        daysOfWeek: [Int]?,
        dayOfMonth: Int?
    ) -> String? {
        let parts = timeOfDay.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ":")
        guard let h = parts.first.flatMap({ Int($0) }), (0...23).contains(h) else { return nil }
        let m = parts.dropFirst().first.flatMap({ Int($0) }).map { max(0, min(59, $0)) } ?? 0
        switch mode {
        case "weekdays": return "\(m) \(h) * * 1-5"
        case "weekly":
            let valid = (daysOfWeek ?? [1]).filter { (0...6).contains($0) }.sorted()
            let csv = (valid.isEmpty ? [1] : valid).map(String.init).joined(separator: ",")
            return "\(m) \(h) * * \(csv)"
        case "monthly":
            let dom = max(1, min(31, dayOfMonth ?? 1))
            return "\(m) \(h) \(dom) * *"
        default: return "\(m) \(h) * * *"
        }
    }
}
