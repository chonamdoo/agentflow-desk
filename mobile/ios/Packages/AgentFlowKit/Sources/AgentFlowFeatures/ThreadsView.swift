import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public enum NaraBotFaceMapper {
    public static func canonicalSeed(id: String) -> String {
        id
    }

    public static func preset(for seed: String, preset: BotProfilePreset? = nil) -> BotProfilePreset {
        preset ?? BotProfilePreset.resolve(avatarSeed: seed, fallbackKey: seed)
    }

    public static func identity(for seed: String, preset: BotProfilePreset? = nil) -> BotVisualIdentity {
        let resolved = Self.preset(for: seed, preset: preset)
        let all = BotSilhouette.allCases
        let index = resolved.rawValue % all.count
        return BotVisualIdentity(silhouette: all[index], hueIndex: index + 1)
    }
}

struct NaraBotFace: View {
    let seed: String
    var preset: BotProfilePreset? = nil
    var state: BotCharacterState = .idle
    var size: CGFloat = AgentFlowComponentSize.avatarSm
    var groundColor: Color? = nil
    var showPip = false

    var body: some View {
        let resolvedPreset = NaraBotFaceMapper.preset(for: seed, preset: preset)
        BotCharacterView(
            identity: NaraBotFaceMapper.identity(for: seed, preset: resolvedPreset),
            preset: resolvedPreset,
            state: state,
            size: size,
            groundColor: groundColor,
            showPip: showPip
        )
    }
}

struct NaraRemoteBotFace: View {
    let url: URL?
    let seed: String
    var preset: BotProfilePreset? = nil
    var state: BotCharacterState = .idle
    var size: CGFloat = AgentFlowComponentSize.avatarMd
    var groundColor: Color? = nil

    var body: some View {
        if let url {
            AsyncImage(url: url) { phase in
                if case .success(let image) = phase {
                    image
                        .resizable()
                        .scaledToFill()
                        .frame(width: size, height: size)
                        .clipShape(Circle())
                } else {
                    NaraBotFace(
                        seed: seed,
                        preset: preset,
                        state: state,
                        size: size,
                        groundColor: groundColor,
                        showPip: state != .idle
                    )
                }
            }
            .frame(width: size, height: size)
        } else {
            NaraBotFace(
                seed: seed,
                preset: preset,
                state: state,
                size: size,
                groundColor: groundColor,
                showPip: state != .idle
            )
        }
    }
}

public struct ThreadsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let bots: BotsStore
    private let connection: ConnectionStore
    private let estopActive: Bool
    private let onBack: (() -> Void)?
    private let onOpenBot: (BotSummary) -> Void
    private let onOpenRoom: ((RoomSummary) -> Void)?
    private let onOpenSchedules: (() -> Void)?
    private let onOpenCatalog: (() -> Void)?
    private let onOpenHealthStudio: (() -> Void)?
    private let onDeleteBot: ((String) -> Void)?
    private let onPair: () -> Void
    @State private var createRoomPresented = false
    @State private var botDetailPickerPresented = false
    @State private var estopAlertPresented = false
    @State private var searchQuery = ""
    @FocusState private var searchFocused: Bool

    package static func filterBots(_ bots: [BotSummary], query: String) -> [BotSummary] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return bots }
        return bots.filter {
            $0.displayName.localizedCaseInsensitiveContains(trimmed)
                || $0.role.localizedCaseInsensitiveContains(trimmed)
        }
    }

    package static func filterRooms(_ rooms: [RoomSummary], query: String) -> [RoomSummary] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return rooms }
        return rooms.filter {
            $0.name.localizedCaseInsensitiveContains(trimmed)
                || $0.metaLine.localizedCaseInsensitiveContains(trimmed)
        }
    }

    package static func directBotDetailTarget(bots: [BotSummary], selectedBotId: String?) -> BotSummary? {
        if let selectedBotId, let selected = bots.first(where: { $0.id == selectedBotId }) {
            return selected
        }
        if bots.count == 1 {
            return bots.first
        }
        return nil
    }

    public init(
        bots: BotsStore,
        connection: ConnectionStore,
        estopActive: Bool = false,
        onBack: (() -> Void)? = nil,
        onOpenBot: @escaping (BotSummary) -> Void,
        onOpenRoom: ((RoomSummary) -> Void)? = nil,
        onOpenSchedules: (() -> Void)? = nil,
        onOpenCatalog: (() -> Void)? = nil,
        onOpenHealthStudio: (() -> Void)? = nil,
        onDeleteBot: ((String) -> Void)? = nil,
        onPair: @escaping () -> Void
    ) {
        self.bots = bots
        self.connection = connection
        self.estopActive = estopActive
        self.onBack = onBack
        self.onOpenBot = onOpenBot
        self.onOpenRoom = onOpenRoom
        self.onOpenSchedules = onOpenSchedules
        self.onOpenCatalog = onOpenCatalog
        self.onOpenHealthStudio = onOpenHealthStudio
        self.onDeleteBot = onDeleteBot
        self.onPair = onPair
    }

    private func botFace(_ bot: BotSummary, palette: AgentFlowPalette, size: CGFloat = AgentFlowComponentSize.avatarMd) -> some View {
        NaraRemoteBotFace(
            url: bot.avatarURL,
            seed: bot.id,
            preset: bot.resolvedAvatarPreset,
            state: estopActive ? .estopped : bot.state,
            size: size,
            groundColor: palette.s1
        )
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = bots.state
        let canCreateRoom = connection.state.activeProfile != nil && MobileBotActionGate.canMutateRoom(
            scope: connection.state.activeProfile?.scope,
            estopActive: estopActive
        )
        let trimmedQuery = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let visibleBots = Self.filterBots(state.bots, query: trimmedQuery)
        let visibleRooms = Self.filterRooms(state.rooms, query: trimmedQuery)
        let leadingAction: NaraHeadAction? = {
            if let onBack {
                return NaraHeadAction(id: "bots-back-button", systemImage: "arrow.left", label: NaraCopy.backAction, action: onBack)
            }
            if let onOpenHealthStudio {
                return NaraHeadAction(id: "bots-health-studio-head", systemImage: "slider.horizontal.3", label: "봇·스킬 운영 점검", action: onOpenHealthStudio)
            }
            return nil
        }()
        let headActions: [NaraHeadAction] = {
            var list: [NaraHeadAction] = []
            if onBack != nil, let onOpenHealthStudio {
                list.append(NaraHeadAction(id: "bots-health-studio-head", systemImage: "slider.horizontal.3", label: "봇·스킬 운영 점검", action: onOpenHealthStudio))
            }
            return list
        }()

        ZStack {
            VStack(spacing: 0) {
                NaraHead(
                    title: UserFacingCopy.conversationsTitle,
                    leading: leadingAction,
                    actions: headActions
                )
                ScrollView {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        if connection.state.activeProfile == nil {
                            NaraNote(
                                message: "연결된 Nara가 없어요",
                                reason: "기기를 연결하면 봇 대화와 그룹 대화가 여기에 표시돼요.",
                                tone: .neutral,
                                actionTitle: "기기 연결",
                                onAction: onPair
                            )
                        } else {
                            if estopActive {
                                NaraNote(
                                    message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                                    reason: "전체 정지 중에는 새 그룹 대화와 봇 실행·삭제가 비활성화돼요.",
                                    tone: .failed,
                                    actionTitle: "자세히",
                                    actionIdentifier: "threads-estop-detail-button",
                                    onAction: {
                                        let alert = NaraAlertModel(
                                            id: "threads-estop-blocked",
                                            title: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                                            message: "전체 정지가 해제될 때까지 새 그룹 대화나 봇 실행을 시작할 수 없어요.",
                                            primaryLabel: NaraCopy.confirmFallback
                                        )
                                        guard sheetCoordinator?.presentAlert(alert) ?? true else { return }
                                        estopAlertPresented = true
                                    }
                                )
                                .accessibilityElement(children: .contain)
                                .accessibilityIdentifier("threads-estop-note")
                            }

                            WorkspaceSearchField(text: $searchQuery, prompt: "봇 또는 그룹 이름") {}

                            if !state.bots.isEmpty || canCreateRoom || estopActive {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    if !state.bots.isEmpty {
                                        Button {
                                            if let target = Self.directBotDetailTarget(bots: state.bots, selectedBotId: state.selectedBotId) {
                                                onOpenBot(target)
                                            } else {
                                                guard sheetCoordinator?.presentSheet(id: "threads-bot-picker") ?? true else { return }
                                                botDetailPickerPresented = true
                                            }
                                        } label: {
                                            Text("봇 상세 · 설정")
                                        }
                                        .buttonStyle(SurfaceSecondaryButtonStyle())
                                        .accessibilityIdentifier("threads-bot-detail-button")
                                    }
                                    if connection.state.activeProfile != nil {
                                        Button {
                                            if estopActive {
                                                let alert = NaraAlertModel(
                                                    id: "threads-estop-blocked",
                                                    title: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                                                    message: "전체 정지가 해제될 때까지 새 그룹 대화나 봇 실행을 시작할 수 없어요.",
                                                    primaryLabel: NaraCopy.confirmFallback
                                                )
                                                guard sheetCoordinator?.presentAlert(alert) ?? true else { return }
                                                estopAlertPresented = true
                                            } else if canCreateRoom {
                                                guard sheetCoordinator?.presentSheet(id: "threads-create-room") ?? true else { return }
                                                bots.send(.clearRoomCreationNotice)
                                                createRoomPresented = true
                                            }
                                        } label: {
                                            Label(UserFacingCopy.createRoomTitle, systemImage: "plus")
                                        }
                                        .buttonStyle(AchromaticPrimaryButtonStyle())
                                        .disabled(!canCreateRoom)
                                        .accessibilityIdentifier("threads-create-room-button")
                                    }
                                }
                            }

                            if let error = state.errorMessage {
                                NaraNote(message: "봇 목록을 불러오지 못했어요", reason: error, tone: .failed)
                            }
                        }
                        if let detail = state.detailError {
                            NaraNote(message: "일부를 불러오지 못했어요", reason: detail, tone: .failed)
                        }
                        if connection.state.activeProfile != nil,
                           (!state.resumableSessions.isEmpty || state.resumableNotice != nil || state.resumableError != nil) {
                            ResumableSessionsBanner(
                                sessions: state.resumableSessions,
                                busySessionIds: state.resumableBusySessionIds,
                                notice: state.resumableNotice,
                                error: state.resumableError,
                                canResume: MobileBotActionGate.canResumeRecovery(
                                    scope: connection.state.activeProfile?.scope,
                                    estopActive: estopActive,
                                    hostMode: nil
                                ),
                                onResume: { sessionId in
                                    bots.send(.resumeSessionRecovery(sessionId: sessionId))
                                },
                                onDismissNotice: {
                                    bots.send(.dismissResumableNotice)
                                }
                            )
                        }
                        if connection.state.activeProfile != nil, state.errorMessage == nil, state.bots.isEmpty && !state.isLoading {
                            NaraNote(message: "봇이 없어요", reason: "Nara에 등록된 봇이 생기면 여기에 표시돼요.", tone: .neutral)
                        } else if connection.state.activeProfile != nil, !trimmedQuery.isEmpty, visibleBots.isEmpty && visibleRooms.isEmpty {
                            NaraNote(message: "일치하는 봇이 없어요", reason: "다른 봇이나 그룹 이름으로 검색해 보세요.", tone: .neutral)
                        }

                        if !visibleBots.isEmpty {
                            Text("개인 봇")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                                .accessibilityAddTraits(.isHeader)
                            VStack(spacing: AgentFlowSpace.u1) {
                                ForEach(visibleBots) { bot in
                                    let rowState: NaraRowState = bot.pendingApprovals > 0
                                        ? .waiting
                                        : (bot.state == .estopped || bot.state == .blocked ? .failed : .normal)
                                    NaraRow(
                                        title: bot.displayName,
                                        subtitle: UserFacingCopy.botRoleLabelKo(bot.role),
                                        trailingText: bot.pendingApprovals > 0 ? nil : (bot.cardState == .idle ? nil : bot.cardState.localizedLabelKo),
                                        state: rowState,
                                        badgeCount: bot.pendingApprovals,
                                        action: { onOpenBot(bot) }
                                    ) {
                                        botFace(bot, palette: palette)
                                    }
                                }
                            }
                        }

                        if connection.state.activeProfile != nil {
                            Text("그룹 대화")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                                .accessibilityAddTraits(.isHeader)
                            if visibleRooms.isEmpty {
                                NaraNote(
                                    message: trimmedQuery.isEmpty ? "그룹 대화가 없어요" : "일치하는 그룹 대화가 없어요",
                                    reason: "봇 2명 이상을 묶어 함께 논의하는 그룹 대화를 만들 수 있어요.",
                                    tone: .neutral
                                )
                            } else {
                                VStack(spacing: AgentFlowSpace.u1) {
                                    ForEach(visibleRooms) { room in
                                        NaraRow(
                                            title: room.name,
                                            subtitle: room.metaLine,
                                            action: { onOpenRoom?(room) }
                                        ) {
                                            Image(systemName: "bubble.left.and.bubble.right")
                                                .foregroundStyle(palette.fg2)
                                        }
                                        .accessibilityIdentifier("threads-room-row-\(room.id)")
                                    }
                                }
                            }

                            if onOpenSchedules != nil || onOpenCatalog != nil || onOpenHealthStudio != nil {
                                Text("운영 도구")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg3)
                                    .accessibilityAddTraits(.isHeader)
                                VStack(spacing: AgentFlowSpace.u1) {
                                    if let onOpenSchedules {
                                        NaraRow(
                                            title: "예약 스케줄",
                                            subtitle: "전체 봇 일정 확인, 초안 등록 및 상세 제어",
                                            action: onOpenSchedules
                                        ) {
                                            Image(systemName: "calendar")
                                                .foregroundStyle(palette.fg3)
                                        }
                                        .accessibilityIdentifier("bots-open-schedules")
                                    }
                                    if let onOpenCatalog {
                                        NaraRow(
                                            title: UserFacingCopy.botCatalogTitle,
                                            subtitle: "템플릿 구성을 읽기 전용으로 둘러보기",
                                            action: onOpenCatalog
                                        ) {
                                            Image(systemName: "square.grid.2x2")
                                                .foregroundStyle(palette.fg3)
                                        }
                                        .accessibilityIdentifier("bots-open-catalog")
                                    }
                                    if let onOpenHealthStudio {
                                        NaraRow(
                                            title: "봇·스킬 운영 점검",
                                            subtitle: "실행 상태, 문제 재현, 스킬 자동 개선",
                                            action: onOpenHealthStudio
                                        ) {
                                            Image(systemName: "slider.horizontal.3")
                                                .foregroundStyle(palette.fg3)
                                        }
                                        .accessibilityIdentifier("bots-open-health-studio")
                                    }
                                }
                            }
                        }
                    }
                    .padding(.horizontal, AgentFlowLayout.screenHorizontalPadding)
                    .padding(.top, AgentFlowSpace.u1)
                    .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
                }
                .refreshable {
                    bots.send(.load)
                    bots.send(.loadResumableSessions)
                }
            }

            if estopAlertPresented {
                palette.scrim
                    .ignoresSafeArea()
                    .onTapGesture {
                        sheetCoordinator?.dismissAlert()
                        estopAlertPresented = false
                    }
                NaraAlert(
                    model: NaraAlertModel(
                        id: "threads-estop-blocked",
                        title: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                        message: "전체 정지가 해제될 때까지 새 그룹 대화나 봇 실행을 시작할 수 없어요.",
                        primaryLabel: NaraCopy.confirmFallback
                    ),
                    onPrimary: {
                        sheetCoordinator?.dismissAlert()
                        estopAlertPresented = false
                    }
                )
                .padding(.horizontal, AgentFlowSpace.u4)
            }
        }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .sheet(
            isPresented: $botDetailPickerPresented,
            onDismiss: { sheetCoordinator?.dismissSheet(id: "threads-bot-picker") }
        ) {
            NaraSheet(
                title: "봇 상세 · 설정",
                onClose: { botDetailPickerPresented = false }
            ) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("상세 · 설정을 열 봇 선택")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    ForEach(state.bots) { bot in
                        NaraRow(
                            title: bot.displayName,
                            subtitle: UserFacingCopy.botRoleLabelKo(bot.role),
                            action: {
                                botDetailPickerPresented = false
                                onOpenBot(bot)
                            }
                        ) {
                            botFace(bot, palette: palette)
                        }
                        .accessibilityIdentifier("threads-bot-detail-choice-\(bot.id)")
                    }
                }
            }
            .onDisappear { sheetCoordinator?.dismissSheet(id: "threads-bot-picker") }
        }
        .sheet(
            isPresented: $createRoomPresented,
            onDismiss: { sheetCoordinator?.dismissSheet(id: "threads-create-room") }
        ) {
            CreateRoomSheetView(
                bots: state.bots,
                isCreating: state.isCreatingRoom,
                errorMessage: state.roomActionError,
                estopActive: estopActive
            ) { roomName, mode, botIds, starterPrompt in
                bots.send(
                    .createRoom(
                        name: roomName,
                        mode: mode,
                        botIds: botIds,
                        maxHops: nil,
                        coordinatorBotId: botIds.first,
                        starterPrompt: starterPrompt
                    )
                )
            }
            .onDisappear { sheetCoordinator?.dismissSheet(id: "threads-create-room") }
        }
        .onChange(of: state.lastCreatedRoom) { _, created in
            guard let created else { return }
            createRoomPresented = false
            bots.send(.clearRoomCreationNotice)
            onOpenRoom?(created)
        }
        .onAppear {
            if connection.state.activeProfile != nil {
                bots.send(.loadResumableSessions)
            }
        }
        .onDisappear {
            if estopAlertPresented {
                sheetCoordinator?.dismissAlert()
                estopAlertPresented = false
            }
        }
    }
}

public struct ReadOnlyMcpRowPresentation: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let authKindLabel: String?
    public let detailText: String
    public let attachmentLabel: String
    public let attachmentTone: StatusTone
    public let isAttached: Bool

    public init(install: McpInstallSummary, botId: String) {
        self.id = install.installId
        self.title = install.titleKo
        self.authKindLabel = install.authKind?.labelKo
        self.detailText = install.botStatusDetailKo(forBot: botId)
        self.attachmentLabel = install.attachmentLabelKo(forBot: botId)
        self.attachmentTone = install.attachmentTone(forBot: botId)
        self.isAttached = install.isAttached(toBot: botId)
    }
}

public struct BotLiveRunView: View {
    public static let mcpReadOnlyNoticeText = "MCP 연결은 데스크톱에서 바꿀 수 있습니다."

    public static func mcpErrorBannerTitle(source: McpFailureSource?) -> String {
        switch source {
        case .toggle:
            return "MCP 연결 변경 실패"
        case .load, .none:
            return "MCP 연결 목록 불러오기 실패"
        }
    }

    public static func readOnlyMcpRows(
        installs: [McpInstallSummary],
        botId: String
    ) -> [ReadOnlyMcpRowPresentation] {
        installs.map { ReadOnlyMcpRowPresentation(install: $0, botId: botId) }
    }
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    @Environment(\.naraMotionPausedAt) private var linkPausedAt
    @Environment(\.composerUsageSource) private var composerUsageSource
    private let botId: String
    private let botName: String
    private let runId: String?
    private let botSummary: BotSummary?
    private let activeConversationId: String?
    private let chatMessages: [BotChatMessage]
    private let chatMessagesError: String?
    private let chatLoads: Int
    private let isFetchingChatMessages: Bool
    private let checkActiveChatMessageIds: (() -> [String])?
    private let checkIsFetchingChatMessages: (() -> Bool)?
    private let deliverables: [DeliverableReceipt]
    private let hasPendingApproval: Bool
    private let promptError: String?
    private let acceptedSubmissions: [String: String]
    private let failedSubmissions: [String: String]
    private let pendingSubmissions: Set<String>
    private let resultChecklistsByKey: [String: BotResultChecklistSnapshot]
    private let checklistBusyKeys: Set<String>
    private let checklistErrorsByKey: [String: String]
    private let botsResultChecklistsSupported: Bool
    private let attachedMaterial: AttachedMaterialDraft?
    private let materialSendRefusal: MaterialSendRefusalKind?
    private let onClearAttachedMaterial: (() -> Void)?
    private let materialAccess: ComposerMaterialAccess?
    private let onLoadResultChecklist: ((String) -> Void)?
    private let onToggleResultChecklistItem: ((String, String, Bool, String?) -> Void)?
    private let mcpInstalls: [McpInstallSummary]
    private let canToggleMcp: Bool
    private let mcpBusyInstallIds: Set<String>
    private let mcpError: String?
    private let mcpErrorSource: McpFailureSource?
    private let mcpToggleAvailable: Bool
    private let mcpPreviewServers: [McpPreviewServer]
    private let mcpPreviewError: String?
    private let botIntegrations: [BotIntegrationItem]
    private let botIntegrationsError: String?
    private let botAutomations: [BotAutomationSummary]
    private let automationsError: String?
    private let resumableSessions: [ResumableSessionSummary]
    private let resumableBusySessionIds: Set<String>
    private let resumableNotice: String?
    private let resumableError: String?
    private let sessionScope: MobileScope?
    private let requiresRepair: Bool
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let browserCapabilities: BotBrowserCapabilities
    private let browserWallRequest: BrowserWallRequest?
    private let routines: [BotRoutineSummary]
    private let routineBusyIds: Set<String>
    private let routineError: String?
    private let botToggleBusy: Bool
    private let botToggleError: String?
    private let botDeleteBusy: Bool
    private let botDeleteError: String?
    private let workflowRuns: [WorkflowRunSummary]
    private let handoffsByRunId: [String: [WorkflowHandoffSummary]]
    private let workflowBusyRunIds: Set<String>
    private let workflowError: String?
    private let qaRequests: [QaRequest]
    private let qaNodeOnline: Bool
    private let qaSubmitting: Bool
    private let qaError: String?
    private let onApproveQa: ((QaRequest) -> Void)?
    private let onDiscardQa: ((QaRequest) -> Void)?
    private let onRerunQaPlatform: ((QaRequest, QaPlatform) -> Void)?
    private let onOpenQaDetail: ((QaRequest, QaPlatform?) -> Void)?
    private let onToggleMcp: ((String, Bool) -> Void)?
    private let onToggleBotState: ((Bool) -> Void)?
    private let conversationStops: [BotStopKey: BotStopRecord]
    private let botStopGeneration: Int
    private let onObserveBotStopTarget: ((BotStopTarget) -> Void)?
    private let onStopConversation: ((BotStopTarget) -> Void)?
    private let onBotConversationTerminal: ((BotChatMessageEvent) -> Void)?
    private let onDeleteBot: (() -> Void)?
    private let onToggleRoutine: ((String, Bool) -> Void)?
    private let onOpenSchedules: (() -> Void)?
    private let onOpenScheduleDetail: ((String) -> Void)?
    private let onCompleteHandoff: ((String, String, ApprovalResolution, String?) -> Void)?
    private let onLoadScreenshot: ((String) async throws -> Data)?
    private let onResolveBrowserWall: ((String, String?, String) -> Void)?
    private let onResumeSession: ((String) -> Void)?
    private let onDismissResumableNotice: (() -> Void)?
    private let onLoadPreSendContext: (() -> Void)?
    private let onRefreshMessages: (() -> Void)?
    private let hostId: String?
    private let dashboardAuthContextKey: String?
    private let dashboardMemoryClient: (any BotDashboardMemoryClientProtocol)?
    private let recallClient: (any ConversationRecallClientProtocol)?
    private let allowedProjectIds: [String]
    private let onOpenSettings: (() -> Void)?
    private let onUnauthorized: (@MainActor () -> Void)?
    private let modelRepository: (any ComposerModelRepository)?
    private let currentModel: String?
    private let sending: Bool
    private let sentCount: Int
    private let initialDraft: String?
    private let onConsumeInitialDraft: (() -> Void)?
    private let storedDraft: ComposerDraftSnapshot
    private let onUpdateDraft: ((ComposerDraftSnapshot) -> Void)?
    private let onSendPrompt: (String, ComposerModel?, [ChatAttachmentDraft], Bool?) -> Void
    private let onSubmitForm: (String, [String: String]) -> Void
    private let onOpenApproval: (String) -> Void
    private let onOpenApprovals: () -> Void
    @State private var viewModel = BotLiveStreamViewModel()
    @State private var draft = ""
    @State private var syncedDraftBotId: String
    @State private var deepDrill: Bool
    @State private var attachments: [ChatAttachmentDraft] = []
    @State private var attachmentError: String?
    @State private var choosingMaterial = false
    @State private var diagnosticsExpanded = false
    @State private var resyncRefreshTriggeredRevision = 0
    @State private var runStartedAt: Date?
    @State private var lastEventAt: Date?
    @State private var finishedElapsedSeconds: Double = 0
    @State private var selectedModel: ComposerModel?
    @State private var lastSubmittedModel: ComposerModel?
    @State private var lastSubmittedPrompt: String?
    @State private var lastSubmittedQuote: PendingSentBotQuote?
    @State private var lastSubmittedAttachments: [ChatAttachmentDraft] = []
    @State private var deleteAlertPresented = false
    @State private var pauseConfirmPresented = false
    @State private var showsBotSettings = false
    @State private var botPinnedSkills: [ComposerDirectoryEntry] = []
    @State private var botPinnedSkillsLoadedFor: String?
    @State private var dashboardMemoryViewModel = BotDashboardMemoryViewModel()
    @State private var workspaceSheetPresentation: WorkspaceSheetPresentation?
    @State private var evidencePageSummary: BotPageSummary?
    @State private var evidenceDetailNotice: BotDashboardEvidenceLink?
    private struct PendingSentBotQuote: Equatable {
        let id: String
        let quote: String
        let combined: String
        let originalDraft: String
        let sentCountAtSubmit: Int
    }

    @State private var composerQuotesByBotId: [String: String] = [:]
    @State private var pendingSentBotQuotesByBotId: [String: PendingSentBotQuote] = [:]
    @State private var activeBotSelectionByMessageId: [String: String] = [:]
    @State private var keyboardBotMenuMessageId: String?
    @State private var messageToast = NaraMessageToastState()
    @State private var turnRailBodySize: CGSize = .zero
    @Environment(\.scrollToEndTrackerOverride) private var scrollToEndOverride
    @State private var scrollToEnd = ScrollToEndTracker()
    @FocusState private var composerFocused: Bool

    private struct WorkspaceSheetPresentation: Identifiable {
        let id = UUID()
        let tab: BotDetailWorkspaceTab
        let highlightedNoteId: String?
    }

    public init(
        botId: String,
        botName: String,
        runId: String?,
        modelRepository: (any ComposerModelRepository)? = nil,
        currentModel: String? = nil,
        sending: Bool = false,
        sentCount: Int = 0,
        initialDraft: String? = nil,
        onConsumeInitialDraft: (() -> Void)? = nil,
        storedDraft: ComposerDraftSnapshot = .empty,
        onUpdateDraft: ((ComposerDraftSnapshot) -> Void)? = nil,
        botSummary: BotSummary? = nil,
        activeConversationId: String? = nil,
        chatMessages: [BotChatMessage] = [],
        chatLoads: Int = 0,
        chatMessagesError: String? = nil,
        isFetchingChatMessages: Bool = false,
        checkActiveChatMessageIds: (() -> [String])? = nil,
        checkIsFetchingChatMessages: (() -> Bool)? = nil,
        deliverables: [DeliverableReceipt] = [],
        hasPendingApproval: Bool,
        promptError: String? = nil,
        acceptedSubmissions: [String: String] = [:],
        failedSubmissions: [String: String] = [:],
        pendingSubmissions: Set<String> = [],
        resultChecklistsByKey: [String: BotResultChecklistSnapshot] = [:],
        checklistBusyKeys: Set<String> = [],
        checklistErrorsByKey: [String: String] = [:],
        botsResultChecklistsSupported: Bool = false,
        attachedMaterial: AttachedMaterialDraft? = nil,
        materialSendRefusal: MaterialSendRefusalKind? = nil,
        onClearAttachedMaterial: (() -> Void)? = nil,
        materialAccess: ComposerMaterialAccess? = nil,
        onLoadResultChecklist: ((String) -> Void)? = nil,
        onToggleResultChecklistItem: ((String, String, Bool, String?) -> Void)? = nil,
        mcpInstalls: [McpInstallSummary] = [],
        canToggleMcp: Bool = false,
        mcpBusyInstallIds: Set<String> = [],
        mcpError: String? = nil,
        mcpErrorSource: McpFailureSource? = nil,
        mcpToggleAvailable: Bool = false,
        mcpPreviewServers: [McpPreviewServer] = [],
        mcpPreviewError: String? = nil,
        botIntegrations: [BotIntegrationItem] = [],
        botIntegrationsError: String? = nil,
        botAutomations: [BotAutomationSummary] = [],
        automationsError: String? = nil,
        resumableSessions: [ResumableSessionSummary] = [],
        resumableBusySessionIds: Set<String> = [],
        resumableNotice: String? = nil,
        resumableError: String? = nil,
        sessionScope: MobileScope? = .standard,
        requiresRepair: Bool = false,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        browserCapabilities: BotBrowserCapabilities = BotBrowserCapabilities(),
        browserWallRequest: BrowserWallRequest? = nil,
        routines: [BotRoutineSummary] = [],
        routineBusyIds: Set<String> = [],
        routineError: String? = nil,
        botToggleBusy: Bool = false,
        botToggleError: String? = nil,
        botDeleteBusy: Bool = false,
        botDeleteError: String? = nil,
        workflowRuns: [WorkflowRunSummary] = [],
        handoffsByRunId: [String: [WorkflowHandoffSummary]] = [:],
        workflowBusyRunIds: Set<String> = [],
        workflowError: String? = nil,
        qaRequests: [QaRequest] = [],
        qaNodeOnline: Bool = true,
        qaSubmitting: Bool = false,
        qaError: String? = nil,
        onApproveQa: ((QaRequest) -> Void)? = nil,
        onDiscardQa: ((QaRequest) -> Void)? = nil,
        onRerunQaPlatform: ((QaRequest, QaPlatform) -> Void)? = nil,
        onOpenQaDetail: ((QaRequest, QaPlatform?) -> Void)? = nil,
        onToggleMcp: ((String, Bool) -> Void)? = nil,
        onToggleBotState: ((Bool) -> Void)? = nil,
        conversationStops: [BotStopKey: BotStopRecord] = [:],
        botStopGeneration: Int = 0,
        onObserveBotStopTarget: ((BotStopTarget) -> Void)? = nil,
        onStopConversation: ((BotStopTarget) -> Void)? = nil,
        onBotConversationTerminal: ((BotChatMessageEvent) -> Void)? = nil,
        onDeleteBot: (() -> Void)? = nil,
        onToggleRoutine: ((String, Bool) -> Void)? = nil,
        onOpenSchedules: (() -> Void)? = nil,
        onOpenScheduleDetail: ((String) -> Void)? = nil,
        onCompleteHandoff: ((String, String, ApprovalResolution, String?) -> Void)? = nil,
        onLoadScreenshot: ((String) async throws -> Data)? = nil,
        onResolveBrowserWall: ((String, String?, String) -> Void)? = nil,
        onResumeSession: ((String) -> Void)? = nil,
        onDismissResumableNotice: (() -> Void)? = nil,
        onLoadPreSendContext: (() -> Void)? = nil,
        onRefreshMessages: (() -> Void)? = nil,
        hostId: String? = nil,
        dashboardAuthContextKey: String? = nil,
        dashboardMemoryClient: (any BotDashboardMemoryClientProtocol)? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        allowedProjectIds: [String] = [],
        onOpenSettings: (() -> Void)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onSendPrompt: @escaping (String, ComposerModel?, [ChatAttachmentDraft], Bool?) -> Void,
        onSubmitForm: @escaping (String, [String: String]) -> Void,
        onOpenApproval: @escaping (String) -> Void,
        onOpenApprovals: @escaping () -> Void
    ) {
        self.botId = botId
        let slugLower = (botSummary?.slug ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let defaultDeepDrill = (botSummary?.executionMode == .rewriteAndExecute)
            || slugLower == "deep-drill"
            || slugLower.hasPrefix("deep-drill-")
        _deepDrill = State(initialValue: defaultDeepDrill)
        self.botName = botName
        self.runId = runId
        self.botSummary = botSummary
        self.activeConversationId = activeConversationId
        self.chatMessages = chatMessages
        self.chatLoads = chatLoads
        self.chatMessagesError = chatMessagesError
        self.isFetchingChatMessages = isFetchingChatMessages
        self.checkActiveChatMessageIds = checkActiveChatMessageIds
        self.checkIsFetchingChatMessages = checkIsFetchingChatMessages
        self.deliverables = deliverables
        self.hasPendingApproval = hasPendingApproval
        self.promptError = promptError
        self.acceptedSubmissions = acceptedSubmissions
        self.failedSubmissions = failedSubmissions
        self.pendingSubmissions = pendingSubmissions
        self.resultChecklistsByKey = resultChecklistsByKey
        self.checklistBusyKeys = checklistBusyKeys
        self.checklistErrorsByKey = checklistErrorsByKey
        self.botsResultChecklistsSupported = botsResultChecklistsSupported
        self.attachedMaterial = attachedMaterial
        self.materialSendRefusal = materialSendRefusal
        self.onClearAttachedMaterial = onClearAttachedMaterial
        self.materialAccess = materialAccess
        self.onLoadResultChecklist = onLoadResultChecklist
        self.onToggleResultChecklistItem = onToggleResultChecklistItem
        self.mcpInstalls = mcpInstalls
        self.canToggleMcp = canToggleMcp
        self.mcpBusyInstallIds = mcpBusyInstallIds
        self.mcpError = mcpError
        self.mcpErrorSource = mcpErrorSource
        self.mcpToggleAvailable = mcpToggleAvailable
        self.mcpPreviewServers = mcpPreviewServers
        self.mcpPreviewError = mcpPreviewError
        self.botIntegrations = botIntegrations
        self.botIntegrationsError = botIntegrationsError
        self.botAutomations = botAutomations
        self.automationsError = automationsError
        self.resumableSessions = resumableSessions
        self.resumableBusySessionIds = resumableBusySessionIds
        self.resumableNotice = resumableNotice
        self.resumableError = resumableError
        self.sessionScope = sessionScope
        self.requiresRepair = requiresRepair
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.browserCapabilities = browserCapabilities
        self.browserWallRequest = browserWallRequest
        self.routines = routines
        self.routineBusyIds = routineBusyIds
        self.routineError = routineError
        self.botToggleBusy = botToggleBusy
        self.botToggleError = botToggleError
        self.botDeleteBusy = botDeleteBusy
        self.botDeleteError = botDeleteError
        self.workflowRuns = workflowRuns
        self.handoffsByRunId = handoffsByRunId
        self.workflowBusyRunIds = workflowBusyRunIds
        self.workflowError = workflowError
        self.qaRequests = qaRequests
        self.qaNodeOnline = qaNodeOnline
        self.qaSubmitting = qaSubmitting
        self.qaError = qaError
        self.onApproveQa = onApproveQa
        self.onDiscardQa = onDiscardQa
        self.onRerunQaPlatform = onRerunQaPlatform
        self.onOpenQaDetail = onOpenQaDetail
        self.onToggleMcp = onToggleMcp
        self.onToggleBotState = onToggleBotState
        self.conversationStops = conversationStops
        self.botStopGeneration = botStopGeneration
        self.onObserveBotStopTarget = onObserveBotStopTarget
        self.onStopConversation = onStopConversation
        self.onBotConversationTerminal = onBotConversationTerminal
        self.onDeleteBot = onDeleteBot
        self.onToggleRoutine = onToggleRoutine
        self.onOpenSchedules = onOpenSchedules
        self.onOpenScheduleDetail = onOpenScheduleDetail
        self.onCompleteHandoff = onCompleteHandoff
        self.onLoadScreenshot = onLoadScreenshot
        self.onResolveBrowserWall = onResolveBrowserWall
        self.onResumeSession = onResumeSession
        self.onDismissResumableNotice = onDismissResumableNotice
        self.onLoadPreSendContext = onLoadPreSendContext
        self.onRefreshMessages = onRefreshMessages
        self.hostId = hostId
        self.dashboardAuthContextKey = dashboardAuthContextKey
        self.dashboardMemoryClient = dashboardMemoryClient
        self.recallClient = recallClient
        self.allowedProjectIds = allowedProjectIds
        self.onOpenSettings = onOpenSettings
        self.onUnauthorized = onUnauthorized
        self.modelRepository = modelRepository
        self.currentModel = currentModel
        self.sending = sending
        self.sentCount = sentCount
        self.initialDraft = initialDraft
        self.onConsumeInitialDraft = onConsumeInitialDraft
        self.storedDraft = storedDraft
        self.onUpdateDraft = onUpdateDraft
        self._syncedDraftBotId = State(initialValue: botId)
        self._draft = State(initialValue: storedDraft.text.isEmpty ? Self.resolvedInitialDraft(initialDraft) : storedDraft.text)
        self._attachments = State(initialValue: storedDraft.attachments)
        self.onSendPrompt = onSendPrompt
        self.onSubmitForm = onSubmitForm
        self.onOpenApproval = onOpenApproval
        self.onOpenApprovals = onOpenApprovals
    }

    nonisolated static func resolvedInitialDraft(_ raw: String?) -> String {
        raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }

    nonisolated static func reconciledDraftAfterSend(
        currentDraft: String,
        currentAttachments: [ChatAttachmentDraft],
        storedDraft: ComposerDraftSnapshot,
        usesStoredDraft: Bool,
        lastSubmittedPrompt: String?,
        lastSubmittedAttachments: [ChatAttachmentDraft]
    ) -> ComposerDraftSnapshot {
        if usesStoredDraft {
            return storedDraft
        }
        let nextText = currentDraft.trimmingCharacters(in: .whitespacesAndNewlines) == lastSubmittedPrompt
            ? ""
            : currentDraft
        let sentIds = Set(lastSubmittedAttachments.map(\.id))
        let nextAttachments = currentAttachments.filter { !sentIds.contains($0.id) }
        return ComposerDraftSnapshot(text: nextText, attachments: nextAttachments)
    }

    private func unpersistedStreamMessages(in sessionState: AgUiSessionState) -> [AgUiTranscriptMessage] {
        let persistedIds = Set(chatMessages.map(\.messageId))
        let lastPersistedText = chatMessages
            .last(where: { $0.role == .assistant })?
            .content
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return sessionState.messages.filter { msg in
            guard !msg.text.isEmpty else { return false }
            if persistedIds.contains(msg.id) { return false }
            let trimmed = msg.text.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty || trimmed != lastPersistedText
        }
    }

    private func handleSentCountChanged() {
        let reconciled = Self.reconciledDraftAfterSend(
            currentDraft: draft,
            currentAttachments: attachments,
            storedDraft: storedDraft,
            usesStoredDraft: onUpdateDraft != nil,
            lastSubmittedPrompt: lastSubmittedPrompt,
            lastSubmittedAttachments: lastSubmittedAttachments
        )
        var nextDraft = reconciled.text
        var didClearQuotedDraft = false
        if let pending = pendingSentBotQuotesByBotId[botId],
           sentCount > pending.sentCountAtSubmit {
            pendingSentBotQuotesByBotId.removeValue(forKey: botId)
            composerQuotesByBotId.removeValue(forKey: pending.id)
            if let cleared = NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                currentDraft: nextDraft,
                originalDraft: pending.originalDraft,
                combinedDraft: pending.combined
            ) {
                nextDraft = cleared
                didClearQuotedDraft = true
            }
        }
        draft = nextDraft
        attachments = reconciled.attachments
        if didClearQuotedDraft, let onUpdateDraft {
            let nextSnapshot = ComposerDraftSnapshot(
                text: draft,
                attachments: attachments,
                attachedMaterial: attachedMaterial
            )
            if nextSnapshot != storedDraft {
                onUpdateDraft(nextSnapshot)
            }
        }
        clearLastSubmission()
    }

    private func clearLastSubmission() {
        lastSubmittedPrompt = nil
        lastSubmittedQuote = nil
        lastSubmittedModel = nil
        lastSubmittedAttachments = []
        attachmentError = nil
    }

    private func insertBotSelectedQuote(_ phrase: String) {
        let trimmed = phrase.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, canCompose else { return }
        composerQuotesByBotId[botId] = trimmed
        activeBotSelectionByMessageId.removeAll()
        composerFocused = true
        messageToast.show("선택한 구절을 인용했어요.")
    }

    private func copyBotText(_ value: String) {
        messageToast.show(NaraClipboard.copy(value))
    }

    nonisolated static func applyStagedInitialDraft(
        currentDraft: String,
        stagedInitialDraft: String?,
        consume: () -> Void
    ) -> String {
        let staged = resolvedInitialDraft(stagedInitialDraft)
        guard !staged.isEmpty else { return currentDraft }
        consume()
        if currentDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return staged
        }
        return currentDraft
    }

    nonisolated static func headerState(
        isPaused: Bool,
        hasInterrupt: Bool,
        isRunning: Bool
    ) -> (character: BotCharacterState, card: CardState) {
        if isPaused { return (.paused, .paused) }
        if hasInterrupt { return (.needsYou, .needsYou) }
        if isRunning { return (.working, .working) }
        return (.idle, .idle)
    }

    nonisolated static func headerBadge(for card: CardState, isKnownBot: Bool) -> CardState? {
        card == .idle && !isKnownBot ? nil : card
    }

    nonisolated static func composerPlaceholder(botName: String, isKnownBot: Bool) -> String {
        isKnownBot ? "\(botName)에게 말하기" : "봇에게 말하기"
    }

    nonisolated static func botComposerAutonomy(_ bot: BotSummary?) -> SessionAutonomy? {
        guard let raw = bot?.writeMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "read_only":
            return SessionAutonomy(requested: "read_only")
        case "workspace_write":
            return SessionAutonomy(requested: "auto")
        default:
            return nil
        }
    }

    public nonisolated static func shouldAnchorToBottom(
        persistedCount: Int,
        streamCount: Int,
        isRunning: Bool
    ) -> Bool {
        persistedCount > 0 || streamCount > 0 || isRunning
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = viewModel.sessionState
        let activities = viewModel.visibleActivities(hostId: hostId, botId: botId, conversationId: activeConversationId)
        let isPaused = botSummary?.state == .paused
        let hasSelectedQuote = composerQuotesByBotId[botId]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .isEmpty == false
        let canSend = canCompose && !sending && (!draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty || hasSelectedQuote)
        let header = Self.headerState(
            isPaused: isPaused,
            hasInterrupt: state.activeInterrupt != nil,
            isRunning: state.isRunning
        )
        let badge = Self.headerBadge(for: header.card, isKnownBot: botSummary != nil)
        let connection = Self.connection(state.connectionStatus, hasAttemptedConnect: viewModel.hasAttemptedConnect)
        let botTurnScopeId = activeConversationId.flatMap { $0.isEmpty ? nil : "\(botId):\($0)" } ?? botId
        let botTurnItems = TurnJumpRailItem.fromBotMessages(chatMessages, botName: botName)
        let transcript = ScrollViewReader { proxy in
            ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: AgentFlowSpace.u3) {
                    NaraBotFace(
                        seed: botId,
                        preset: botSummary?.resolvedAvatarPreset ?? BotProfilePreset.resolve(avatarSeed: nil, fallbackKey: botId),
                        state: header.character,
                        size: AgentFlowComponentSize.avatarMd,
                        groundColor: palette.bg
                    )
                    Spacer(minLength: 0)
                    if let badge {
                        CardStateBadge(state: badge)
                    }
                }

                if let botSummary {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            KindTag(UserFacingCopy.botRoleLabelKo(botSummary.role))
                            KindTag("확인 기준 · \(botSummary.approvalMode.labelKo)")
                            if browserCapabilities.readEnabled {
                                KindTag(browserCapabilities.statusLabelKo)
                            }
                        }
                    }
                }

                if dashboardMemoryClient != nil {
                    let canMutateDashboard = BotDashboardMemoryPolicy.canMutate(
                        scope: sessionScope,
                        estopActive: estopActive,
                        hostMode: hostMode,
                        isConnected: hostId != nil
                    )
                    let dashboardDisabledReason = BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                        scope: sessionScope,
                        estopActive: estopActive,
                        hostMode: hostMode,
                        isConnected: hostId != nil
                    )
                    BotDashboardSectionView(
                        botId: botId,
                        botName: botName,
                        hostId: hostId,
                        authContextKey: dashboardAuthContextKey,
                        canMutate: canMutateDashboard,
                        mutationDisabledReason: dashboardDisabledReason,
                        currentDraft: draft,
                        viewModel: dashboardMemoryViewModel,
                        client: dashboardMemoryClient,
                        recallClient: recallClient,
                        onApplyDraft: { nextDraft in
                            draft = nextDraft
                            composerFocused = true
                        },
                        onNavigateEvidence: { link in
                            handleEvidenceNavigation(link)
                        },
                        onOpenWorkspaceTab: { tab, noteId in
                            workspaceSheetPresentation = WorkspaceSheetPresentation(
                                tab: tab,
                                highlightedNoteId: noteId
                            )
                        },
                        onOpenSettings: onOpenSettings,
                        onUnauthorized: onUnauthorized,
                        onRefreshCards: { viewModel.requestCardRefresh() }
                    )
                }

                // BB-6: Built-in browser activity card
                let mergedBrowserActivity = BotBrowserActivityState(
                    capabilities: browserCapabilities,
                    steps: state.browserActivity.steps,
                    latestScreenshot: state.browserActivity.latestScreenshot,
                    wallAlert: state.browserActivity.wallAlert,
                    webExtracts: state.browserActivity.webExtracts
                )
                if browserCapabilities.readEnabled || mergedBrowserActivity.hasActivity {
                    BotBrowserCardView(
                        botId: botId,
                        activity: mergedBrowserActivity,
                        canResolveWall: MobileBotActionGate.canResolveBrowserWall(scope: sessionScope, estopActive: estopActive),
                        wallRequest: browserWallRequest,
                        loadScreenshot: onLoadScreenshot,
                        onResolveWall: onResolveBrowserWall
                    )
                }

                if !resumableSessions.isEmpty || resumableNotice != nil || resumableError != nil {
                    ResumableSessionsBanner(
                        sessions: resumableSessions,
                        busySessionIds: resumableBusySessionIds,
                        notice: resumableNotice,
                        error: resumableError,
                        canResume: MobileBotActionGate.canResumeRecovery(
                            scope: sessionScope,
                            estopActive: estopActive,
                            hostMode: hostMode
                        ),
                        onResume: { sessionId in
                            onResumeSession?(sessionId)
                        },
                        onDismissNotice: onDismissResumableNotice
                    )
                }

                let isBeforeFirstTurn = chatMessages.isEmpty && state.messages.isEmpty && !state.isRunning && runId == nil
                if isBeforeFirstTurn, !mcpPreviewServers.isEmpty || mcpPreviewError != nil {
                    PreSendMcpPreviewCard(
                        servers: mcpPreviewServers,
                        error: mcpPreviewError
                    )
                }

                if let interrupt = state.activeInterrupt {
                    InlineNotice(title: UserFacingCopy.needsConfirmationLabel, detail: interrupt.reason)
                }
                if let promptError {
                    RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: promptError)
                }
                if let banner = Self.historyErrorBanner(error: chatMessagesError) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        RefusalNoticeBanner(title: banner.title, detail: banner.detail)
                        if let onRefreshMessages {
                            Button(banner.retryTitle, action: onRefreshMessages)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .accessibilityIdentifier("bot-chat-retry-history")
                        }
                    }
                }
                if let runError = state.lastRunError {
                    RefusalNoticeBanner(title: "작업 오류", detail: runError)
                }

                if state.isRunning {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        let elapsed = runStartedAt.map { max(0, context.date.timeIntervalSince($0)) } ?? 0
                        let silence = lastEventAt.map { max(0, context.date.timeIntervalSince($0)) } ?? elapsed
                        if let workingModel = WorkingCardMapper.from(
                            sessionState: state,
                            botId: botId,
                            botName: botName,
                            botIdentity: botSummary?.visualIdentity,
                            botPreset: botSummary?.resolvedAvatarPreset,
                            elapsedSeconds: elapsed,
                            silenceSeconds: silence,
                            userStopped: currentTurnWasStopped
                        ) {
                            WorkingCardView(
                                model: workingModel,
                                onRetry: retryAction
                            )
                        }
                    }
                } else if let workingModel = WorkingCardMapper.from(
                    sessionState: state,
                    botId: botId,
                    botName: botName,
                    botIdentity: botSummary?.visualIdentity,
                    botPreset: botSummary?.resolvedAvatarPreset,
                    elapsedSeconds: finishedElapsedSeconds,
                    silenceSeconds: 0,
                    userStopped: currentTurnWasStopped
                ) {
                    WorkingCardView(
                        model: workingModel,
                        onRetry: retryAction
                    )
                }

                ForEach(activities, id: \.exactId) { activity in
                    if let block = GenUiActivityMapper.block(from: activity, agentName: botName) {
                        let submissionKey = hostId.map {
                            GenUiSubmission.storageKey(hostId: $0, botId: botId, blockId: block.id)
                        } ?? block.id
                        let approvalId = acceptedSubmissions[submissionKey]
                        let isSending = pendingSubmissions.contains(submissionKey)
                        let isChecklist = block.rawKind == GenUiAllowedKind.toggleGroup.rawValue
                        let checklistKey = BotResultChecklistSnapshot.storageKey(botId: botId, blockId: block.id)
                        let checklistSnapshot = resultChecklistsByKey[checklistKey]
                        let isHeld = !isChecklist && viewModel.isSubmissionHeld(activity, onHost: hostId)
                        GenUiFrameView(
                            block: block,
                            isSubmitted: isChecklist ? false : (approvalId != nil || block.isSubmitted),
                            isSending: !isChecklist && isSending,
                            isHeld: isHeld,
                            submittedValues: block.isSubmitted ? activity.content["submittedValues"]?.objectValue?.compactMapValues(\.stringValue) : nil,
                            checklistCheckedOverrides: isChecklist ? checklistSnapshot?.checkedByItemId : nil,
                            checklistBusy: isChecklist && checklistBusyKeys.contains(checklistKey),
                            checklistSupported: isChecklist ? botsResultChecklistsSupported : false,
                            checklistReadonly: sessionScope == .readonly,
                            checklistError: isChecklist ? checklistErrorsByKey[checklistKey] : nil,
                            onToggleChecklistItem: isChecklist ? { itemId, checked in
                                onToggleResultChecklistItem?(block.id, itemId, checked, activeConversationId)
                            } : nil,
                            onSubmitForReview: { values in
                                guard !isChecklist, !viewModel.isSubmissionHeld(activity, onHost: hostId) else { return }
                                onSubmitForm(block.id, values)
                            }
                        )
                        .hidesScrollToEndPill(
                            id: "choice-\(block.id)",
                            while: !isChecklist && approvalId == nil && !block.isSubmitted && !isSending
                        )
                        if !isChecklist {
                            if isSending {
                                InlineNotice(tone: .needs, icon: "hourglass", title: "보내는 중", detail: "호스트의 답을 기다립니다.")
                            } else if let approvalId {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                                    InlineNotice(tone: .done, icon: "checkmark", title: "확인 요청이 생성되었습니다", detail: "확인이 끝나기 전에는 아무것도 실행되지 않습니다.")
                                    Button("확인하러 가기") { onOpenApproval(approvalId) }
                                        .buttonStyle(SurfaceSecondaryButtonStyle())
                                        .accessibilityIdentifier("genui-open-approval")
                                }
                                .hidesScrollToEndPill(id: "approval-\(block.id)-\(approvalId)", while: true)
                            } else if block.isSubmitted {
                                InlineNotice(tone: .done, icon: "checkmark", title: "이미 보냈습니다", detail: "이 화면은 한 번만 보낼 수 있습니다.")
                            } else {
                                if let failure = failedSubmissions[submissionKey] {
                                    RefusalNoticeBanner(title: "보내지 못했습니다", detail: failure)
                                }
                                if isHeld, block.rawKind == GenUiAllowedKind.form.rawValue {
                                    heldCardNotice
                                }
                            }
                        }
                    }
                }

                if !qaRequests.isEmpty || qaError != nil {
                    SectionHeading(text: "모바일 QA")
                    if let qaError {
                        RefusalNoticeBanner(title: "모바일 QA 요청을 처리하지 못했습니다", detail: qaError)
                    }
                    if !qaNodeOnline {
                        QaNodeOfflineBanner()
                    }
                    ForEach(qaRequests) { qaRequest in
                        BotThreadQaCardView(
                            request: qaRequest,
                            canMutate: sessionScope == .standard,
                            isSubmitting: qaSubmitting,
                            onApprove: { onApproveQa?(qaRequest) },
                            onDiscard: { onDiscardQa?(qaRequest) },
                            onRerunPlatform: { platform in onRerunQaPlatform?(qaRequest, platform) },
                            onOpenDetail: { platform in onOpenQaDetail?(qaRequest, platform) }
                        )
                        .hidesScrollToEndPill(id: "qa-\(qaRequest.id)", while: qaRequest.state == .draft)
                    }
                }

                if !deliverables.isEmpty {
                    SectionHeading(text: "최근 결과")
                    ForEach(deliverables) { receipt in
                        HStack(spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                                Text(receipt.primaryActionLabelKo)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                if let sealedAt = receipt.sealedAt {
                                    Text(RelativeAge.label(from: sealedAt, now: Date()))
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                            Spacer(minLength: 0)
                            KindTag(receipt.primaryActionLabelKo)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }

                if hasPendingApproval {
                    Button("대기 중인 확인 보기", action: onOpenApprovals)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .hidesScrollToEndPill(id: "pending-approval", while: hasPendingApproval)
                }

                botRoutinesSection(palette: palette)

                botAutomationsSection(palette: palette)

                workflowRunsSection(palette: palette)

                botIntegrationsSection(palette: palette)

                if !mcpInstalls.isEmpty || mcpError != nil {
                    SectionHeading(text: "연결된 MCP 도구")
                    if let mcpError {
                        RefusalNoticeBanner(title: Self.mcpErrorBannerTitle(source: mcpErrorSource), detail: mcpError)
                    }
                    let showMcpToggle = mcpToggleAvailable && canToggleMcp
                    let mcpRows = Self.readOnlyMcpRows(installs: mcpInstalls, botId: botId)
                    VStack(spacing: AgentFlowSpace.u2) {
                        ForEach(mcpRows) { row in
                            let busy = mcpBusyInstallIds.contains(row.id)
                            HStack(spacing: AgentFlowSpace.u2) {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    HStack(spacing: AgentFlowSpace.u1_5) {
                                        Text(row.title)
                                            .font(AgentFlowFont.ui.weight(.semibold))
                                            .foregroundStyle(row.isAttached ? palette.fg : palette.fg2)
                                        if let authKindLabel = row.authKindLabel {
                                            KindTag(authKindLabel)
                                        }
                                    }
                                    Text(row.detailText)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Spacer(minLength: 0)
                                if showMcpToggle {
                                    Toggle(row.title, isOn: Binding(
                                        get: { row.isAttached },
                                        set: { next in
                                            onToggleMcp?(row.id, next)
                                        }
                                    ))
                                    .labelsHidden()
                                    .tint(palette.action)
                                    .disabled(busy || onToggleMcp == nil)
                                } else {
                                    StatusPill(text: row.attachmentLabel, tone: row.attachmentTone)
                                }
                            }
                            .padding(AgentFlowSpace.u3)
                            .agentFlowCard()
                            .accessibilityElement(children: .contain)
                            .accessibilityIdentifier("mcp-row-\(row.id)")
                        }
                        if !showMcpToggle {
                            Text(Self.mcpReadOnlyNoticeText)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                }

                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("봇 ID: \(botId)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        if let runId {
                            Text("작업 ID: \(runId)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        if let botSummary {
                            Text("정책 세대: \(botSummary.policyEpoch)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        ForEach(deliverables) { receipt in
                            Text("산출물 \(receipt.id) · sha \(String(receipt.artifactSha256.prefix(12)))")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, AgentFlowSpace.u1)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                if chatMessages.isEmpty && state.messages.isEmpty && isFetchingChatMessages && chatLoads == 0 {
                    ConversationLoadingSkeleton()
                }

                ForEach(chatMessages) { message in
                    botChatMessageCard(message, sessionState: state, palette: palette)
                        .id(message.messageId)
                }

                ForEach(unpersistedStreamMessages(in: state)) { message in
                    BotProseCard(agentName: botName, text: message.text, showsCopyButton: false)
                        .id(message.id)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowSpace.u3)
            #if os(iOS)
            .background(
                ChatBottomAnchor(
                    isEnabled: Self.shouldAnchorToBottom(
                        persistedCount: chatMessages.count,
                        streamCount: state.messages.count,
                        isRunning: state.isRunning
                    ),
                    tracker: scrollToEndOverride ?? scrollToEnd
                )
            )
            #endif
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            turnRailBodySize = size
        }
        #if os(macOS)
        .overlay(alignment: .leading) {
            TurnJumpRail(
                scope: .bot(botTurnScopeId),
                items: botTurnItems,
                isAuthRevoked: requiresRepair,
                isScopeRevoked: sessionScope == nil,
                bodySize: turnRailBodySize,
                isTouchOnly: false,
                onJump: { item in
                    if reduceMotion {
                        proxy.scrollTo(item.id, anchor: .top)
                    } else {
                        withAnimation(.easeOut(duration: AgentFlowDuration.d2)) {
                            proxy.scrollTo(item.id, anchor: .top)
                        }
                    }
                }
            )
        }
        #elseif os(iOS)
        .onChange(of: sessionScope == nil ? botTurnScopeId : nil, initial: true) { _, revokedBotScopeId in
            guard let revokedBotScopeId else { return }
            TurnJumpBookmarkStore.shared.clear(scope: .bot(revokedBotScopeId))
        }
        #endif
        .scrollToEndPill(scrollToEndOverride ?? scrollToEnd, gap: 0)
        .naraMessageToast(messageToast, bottomOffset: AgentFlowSpace.u2)
        .task(id: viewModel.cardQuery) {
            await viewModel.refreshSavedCards()
        }
        .refreshable {
            onRefreshMessages?()
            viewModel.requestCardRefresh()
            if dashboardMemoryClient != nil {
                await loadDashboardAndMemory()
            }
        }
        .scrollDismissesKeyboard(.immediately)
        .screenBackground(palette)
        .navigationTitle(botName)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            ToolbarItem(placement: .automatic) {
                if botSummary != nil {
                    Button {
                        showsBotSettings = true
                    } label: {
                        Image(systemName: "slider.horizontal.3")
                    }
                    .accessibilityLabel("\(botName) 설정")
                    .accessibilityIdentifier("bot-settings-button")
                }
            }
        }
        }

        VStack(spacing: AgentFlowSpace.u2) {
            transcript
            VStack(spacing: AgentFlowSpace.u2) {
                if let attachmentError {
                    RefusalNoticeBanner(title: "첨부할 수 없습니다", detail: attachmentError)
                        .padding(.horizontal, AgentFlowSpace.u4)
                }
                if let attachedMaterial {
                    AttachedMaterialBar(
                        material: attachedMaterial,
                        refusal: materialSendRefusal,
                        onRefreshMaterial: openMaterialPicker,
                        onSwitchTarget: openMaterialPicker,
                        onUnlink: { onClearAttachedMaterial?() }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                HStack(spacing: AgentFlowSpace.u2) {
                    if isPaused {
                        KindTag("이 봇은 정지 상태입니다")
                            .accessibilityIdentifier("bot-composer-paused")
                    } else {
                        FilterChip(
                            title: deepDrill ? "딥 드릴 ON" : "딥 드릴",
                            isSelected: deepDrill
                        ) {
                            deepDrill.toggle()
                        }
                        .accessibilityIdentifier("bot-deep-drill-toggle")
                    }
                    Spacer(minLength: 0)
                    ConversationConnectionLine(connection: connection)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                if case .disconnected(let reason) = connection {
                    if linkPausedAt == nil {
                        ConversationDisconnectedNote(reason: reason, onReconnect: { viewModel.reconnect() })
                            .padding(.horizontal, AgentFlowSpace.u4)
                    } else {
                        Text("글은 남겨 두고, 이어지면 보낼 수 있어요")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, AgentFlowSpace.u4)
                    }
                }
                if case .unconfirmed(let stopError) = currentStopRecord?.phase {
                    RefusalNoticeBanner(title: "중단 요청을 확인하지 못했습니다", detail: stopError)
                        .padding(.horizontal, AgentFlowSpace.u4)
                }
                let isComposerDisconnected: Bool = {
                    if case .disconnected = connection { return true }
                    return linkPausedAt != nil
                }()
                if let activeQuote = composerQuotesByBotId[botId], !activeQuote.isEmpty {
                    NaraComposerQuoteChip(
                        quote: activeQuote,
                        onRemove: {
                            composerQuotesByBotId.removeValue(forKey: botId)
                            composerFocused = true
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                UnifiedChatComposer(
                    text: $draft,
                    voiceContext: [botId, activeConversationId, hostId, dashboardAuthContextKey],
                    placeholder: Self.composerPlaceholder(botName: botName, isKnownBot: botSummary != nil),
                    compactPlaceholder: "봇과 대화",
                    isSending: sending,
                    canSend: canSend && !isComposerDisconnected,
                    isInputDisabled: !canCompose,
                    isDisconnected: isComposerDisconnected,
                    isRunning: hasActiveConversationTurn,
                    isStopping: isConversationStopInProgress,
                    onStop: isComposerDisconnected ? nil : stopActionIfAllowed,
                    isFocused: $composerFocused,
                    directoryTarget: .bot(botId),
                    quickActions: ComposerMaterialAccess.quickActions(for: materialAccess, canCompose: canCompose),
                    onQuickAction: { _ in openMaterialPicker?() },
                    attachments: $attachments,
                    onAttachmentError: { attachmentError = $0 },
                    modelConfig: modelRepository.map { repo in
                        UnifiedComposerModelConfig(
                            repository: repo,
                            target: .bot(botId),
                            currentModel: currentModel,
                            autonomy: Self.botComposerAutonomy(botSummary),
                            selection: $selectedModel,
                            isDisabled: !canCompose || sending
                        )
                    },
                    textFieldIdentifier: "bot-composer-field",
                    sendButtonIdentifier: "bot-composer-send",
                    onSubmit: {
                        guard canSend else { return }
                        let pendingAttachments = attachments
                        let selectedQuote = composerQuotesByBotId[botId]
                        let submittedPrompt = NaraMessageActionPolicy.combineQuotedDraft(
                            quote: selectedQuote,
                            draft: draft
                        )
                        if let selectedQuote, !selectedQuote.isEmpty {
                            pendingSentBotQuotesByBotId[botId] = PendingSentBotQuote(
                                id: botId,
                                quote: selectedQuote,
                                combined: submittedPrompt,
                                originalDraft: draft,
                                sentCountAtSubmit: sentCount
                            )
                        }
                        attachmentError = nil
                        lastSubmittedQuote = pendingSentBotQuotesByBotId[botId]
                        lastSubmittedPrompt = submittedPrompt
                        lastSubmittedAttachments = pendingAttachments
                        runStartedAt = Date()
                        lastEventAt = Date()
                        lastSubmittedModel = selectedModel
                        composerFocused = false
                        onSendPrompt(submittedPrompt, selectedModel, pendingAttachments, deepDrill)
                    }
                )
                .composerMaterialPicker(isPresented: $choosingMaterial, access: materialAccess)
            }
        }
        .screenBackground(palette)
        .onChange(of: botId) { _, nextBotId in
            clearLastSubmission()
            syncedDraftBotId = nextBotId
            draft = storedDraft.text.isEmpty ? Self.resolvedInitialDraft(initialDraft) : storedDraft.text
            attachments = storedDraft.attachments
            if let pending = pendingSentBotQuotesByBotId[nextBotId] {
                if sentCount > pending.sentCountAtSubmit {
                    pendingSentBotQuotesByBotId.removeValue(forKey: nextBotId)
                    composerQuotesByBotId.removeValue(forKey: nextBotId)
                    if let cleared = NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                        currentDraft: draft,
                        originalDraft: pending.originalDraft,
                        combinedDraft: pending.combined
                    ) {
                        draft = cleared
                        if let onUpdateDraft {
                            let nextSnapshot = ComposerDraftSnapshot(
                                text: cleared,
                                attachments: attachments,
                                attachedMaterial: attachedMaterial
                            )
                            if nextSnapshot != storedDraft {
                                onUpdateDraft(nextSnapshot)
                            }
                        }
                    }
                } else if let promptError, !promptError.isEmpty {
                    pendingSentBotQuotesByBotId.removeValue(forKey: nextBotId)
                    let resolution = NaraMessageActionPolicy.reconcileQuotedSendFailure(
                        currentDraft: draft,
                        originalDraft: pending.originalDraft,
                        combinedDraft: pending.combined,
                        quote: pending.quote
                    )
                    draft = resolution.draft
                    if let onUpdateDraft {
                        let nextSnapshot = ComposerDraftSnapshot(
                            text: resolution.draft,
                            attachments: attachments,
                            attachedMaterial: attachedMaterial
                        )
                        if nextSnapshot != storedDraft {
                            onUpdateDraft(nextSnapshot)
                        }
                    }
                    if resolution.shouldRestoreQuote {
                        composerQuotesByBotId[pending.id] = pending.quote
                    } else {
                        composerQuotesByBotId.removeValue(forKey: pending.id)
                    }
                }
            }
            activeBotSelectionByMessageId.removeAll()
            keyboardBotMenuMessageId = nil
        }
        .onChange(of: requiresRepair) { _, revoked in
            guard revoked else { return }
            pauseConfirmPresented = false
            deleteAlertPresented = false
            composerQuotesByBotId.removeAll()
            clearLastSubmission()
            pendingSentBotQuotesByBotId.removeAll()
            activeBotSelectionByMessageId.removeAll()
            keyboardBotMenuMessageId = nil
        }
        .onChange(of: Self.shouldDismissPendingBotAlerts(scope: sessionScope, estopActive: estopActive, requiresRepair: requiresRepair)) { _, shouldDismiss in
            guard shouldDismiss else { return }
            pauseConfirmPresented = false
            deleteAlertPresented = false
        }
        .onChange(of: draft) { _, updated in
            guard syncedDraftBotId == botId else { return }
            let nextSnapshot = ComposerDraftSnapshot(text: updated, attachments: attachments, attachedMaterial: attachedMaterial)
            guard nextSnapshot != storedDraft else { return }
            onUpdateDraft?(nextSnapshot)
        }
        .onChange(of: attachments) { _, updated in
            guard syncedDraftBotId == botId else { return }
            let nextSnapshot = ComposerDraftSnapshot(text: draft, attachments: updated, attachedMaterial: attachedMaterial)
            guard nextSnapshot != storedDraft else { return }
            onUpdateDraft?(nextSnapshot)
        }
        .onChange(of: promptError) { _, nextError in
            guard let nextError, !nextError.isEmpty else {
                return
            }
            if let pending = pendingSentBotQuotesByBotId.removeValue(forKey: botId) {
                let resolution = NaraMessageActionPolicy.reconcileQuotedSendFailure(
                    currentDraft: draft,
                    originalDraft: pending.originalDraft,
                    combinedDraft: pending.combined,
                    quote: pending.quote
                )
                draft = resolution.draft
                if let onUpdateDraft {
                    let nextSnapshot = ComposerDraftSnapshot(
                        text: resolution.draft,
                        attachments: attachments,
                        attachedMaterial: attachedMaterial
                    )
                    if nextSnapshot != storedDraft {
                        onUpdateDraft(nextSnapshot)
                    }
                }
                if resolution.shouldRestoreQuote {
                    composerQuotesByBotId[pending.id] = pending.quote
                } else {
                    composerQuotesByBotId.removeValue(forKey: pending.id)
                }
            } else if !storedDraft.text.isEmpty, storedDraft.text != draft {
                draft = storedDraft.text
            }
        }
        .onChange(of: sentCount) { _, _ in
            handleSentCountChanged()
        }
        .onChange(of: state.isRunning) { wasRunning, isRunning in
            if isRunning && !wasRunning {
                runStartedAt = Date()
                lastEventAt = Date()
            } else if wasRunning && !isRunning {
                if let started = runStartedAt {
                    finishedElapsedSeconds = max(0.1, Date().timeIntervalSince(started))
                }
                onRefreshMessages?()
            }
        }
        .modifier(ReadFinishedAnswers(moment: .bot(
            hostId: hostId, botId: botId, conversationId: activeConversationId, messages: chatMessages,
            loads: chatLoads,
            stopped: isConversationStopInProgress || state.botResyncRevision > resyncRefreshTriggeredRevision,
            resync: state.botResyncRevision
        )))
        .task(id: state.botChatRevision) {
            guard state.botChatRevision > 0 else { return }
            try? await Task.sleep(for: .milliseconds(80))
            guard !Task.isCancelled else { return }
            let pendingResync = state.botResyncRevision
            onRefreshMessages?()
            resyncRefreshTriggeredRevision = pendingResync
        }
        .task(id: "\(botId)-\(scenePhase == .active)-\(BotChatPollPolicy.activeMessageIds(in: chatMessages).joined(separator: ","))") {
            let activeIds = BotChatPollPolicy.activeMessageIds(in: chatMessages)
            guard scenePhase == .active, !activeIds.isEmpty, let onRefreshMessages else { return }
            await Self.runActiveTurnSyncLoop(
                activeMessageIds: checkActiveChatMessageIds ?? { BotChatPollPolicy.activeMessageIds(in: chatMessages) },
                isFetching: checkIsFetchingChatMessages ?? { isFetchingChatMessages },
                onPoll: onRefreshMessages
            )
        }
        .onChange(of: state.lastHeartbeatSequence) { _, _ in
            if state.isRunning {
                lastEventAt = Date()
            }
        }
        .onChange(of: state) { _, nextState in
            if nextState.isRunning {
                lastEventAt = Date()
            }
        }
        .onChange(of: canCompose) { _, enabled in
            if !enabled { composerFocused = false }
        }
        .onChange(of: botSummary == nil) { _, isNil in
            if isNil { showsBotSettings = false }
        }
        .sheet(isPresented: $showsBotSettings) {
            if let botSummary {
                botSettingsSheet(botSummary, state: state, palette: palette)
            }
        }
        .sheet(item: $workspaceSheetPresentation) { presentation in
            let canMutateDashboard = BotDashboardMemoryPolicy.canMutate(
                scope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                isConnected: hostId != nil
            )
            let dashboardDisabledReason = BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                scope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                isConnected: hostId != nil
            )
            BotDetailWorkspaceSheet(
                botId: botId,
                botName: botName,
                initialTab: presentation.tab,
                highlightedNoteId: presentation.highlightedNoteId,
                canMutate: canMutateDashboard,
                mutationDisabledReason: dashboardDisabledReason,
                viewModel: dashboardMemoryViewModel,
                client: dashboardMemoryClient,
                recallClient: recallClient,
                onOpenSettings: onOpenSettings,
                onUnauthorized: onUnauthorized
            )
        }
        .sheet(item: $evidencePageSummary) { page in
            let canMutateDashboard = BotDashboardMemoryPolicy.canMutate(
                scope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                isConnected: hostId != nil
            )
            let dashboardDisabledReason = BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                scope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                isConnected: hostId != nil
            )
            BotPageBundleViewerSheet(
                botName: botName,
                pageSummary: page,
                canMutate: canMutateDashboard,
                mutationDisabledReason: dashboardDisabledReason,
                viewModel: dashboardMemoryViewModel,
                client: dashboardMemoryClient,
                onUnauthorized: onUnauthorized
            )
        }
        .sheet(item: $evidenceDetailNotice) { link in
            evidenceDetailSheet(link, palette: palette)
        }
        .task(id: "\(botId)-\(hostId ?? "offline")-\(dashboardAuthContextKey ?? "")-\(allowedProjectIds.joined(separator: ","))") {
            if dashboardMemoryClient != nil {
                await loadDashboardAndMemory()
            }
        }
        .onChange(of: realtimeSignals.botMemoryToken(for: botId)) { _, _ in
            guard dashboardMemoryClient != nil else { return }
            Task {
                await dashboardMemoryViewModel.reloadMemory(
                    client: dashboardMemoryClient,
                    recallClient: recallClient,
                    onUnauthorized: onUnauthorized
                )
            }
        }
        .onChange(of: realtimeSignals.botDashboardToken(for: botId)) { _, _ in
            guard dashboardMemoryClient != nil else { return }
            Task {
                await dashboardMemoryViewModel.reloadDashboard(
                    client: dashboardMemoryClient,
                    onUnauthorized: onUnauthorized
                )
            }
        }
        .onChange(of: "\(sessionScope?.rawValue ?? "none"):\(estopActive):\(hostMode?.rawValue ?? "none"):\(hostId ?? "offline")") { _, _ in
            dashboardMemoryViewModel.updateMutationEligibility(
                canMutate: BotDashboardMemoryPolicy.canMutate(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isConnected: hostId != nil
                ),
                mutationDisabledReason: BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isConnected: hostId != nil
                )
            )
        }
        .onChange(of: dashboardAuthContextKey) { _, _ in
            workspaceSheetPresentation = nil
            evidencePageSummary = nil
            evidenceDetailNotice = nil
        }
        .onChange(of: hostId) { _, nextHostId in
            workspaceSheetPresentation = nil
            evidencePageSummary = nil
            evidenceDetailNotice = nil
            dashboardMemoryViewModel.resetForConnectionChange(
                hostId: nextHostId,
                canMutate: BotDashboardMemoryPolicy.canMutate(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isConnected: nextHostId != nil
                ),
                mutationDisabledReason: BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isConnected: nextHostId != nil
                )
            )
        }
        .onAppear {
            draft = Self.applyStagedInitialDraft(
                currentDraft: draft,
                stagedInitialDraft: initialDraft,
                consume: { onConsumeInitialDraft?() }
            )
            if storedDraft.text.isEmpty && !draft.isEmpty {
                onUpdateDraft?(ComposerDraftSnapshot(text: draft, attachments: attachments, attachedMaterial: attachedMaterial))
            }
            if state.isRunning, runStartedAt == nil {
                runStartedAt = Date()
                lastEventAt = Date()
            }
            viewModel.updateActiveConversationId(activeConversationId)
            viewModel.reconcileStream(with: chatMessages, conversationId: activeConversationId)
            viewModel.connect(botId: botId, runId: runId)
            if let target = activeStopTarget {
                onObserveBotStopTarget?(target)
            }
            onLoadPreSendContext?()
            hydrateVisibleResultChecklists(in: state.activities)
        }
        .onChange(of: state.botResyncRevision) { _, _ in
            hydrateVisibleResultChecklists(in: state.activities)
        }
        .onChange(of: state.activities.map(\.id)) { _, _ in
            hydrateVisibleResultChecklists(in: state.activities)
        }
        .onChange(of: activeConversationId.map { Array($0.utf8) }) { _, _ in
            viewModel.updateActiveConversationId(activeConversationId)
            viewModel.reconcileStream(with: chatMessages, conversationId: activeConversationId)
            hydrateVisibleResultChecklists(in: state.activities)
        }
        .onChange(of: chatMessages) { _, nextMessages in
            viewModel.reconcileStream(with: nextMessages, conversationId: activeConversationId)
            if let target = activeStopTarget {
                onObserveBotStopTarget?(target)
            }
        }
        .onChange(of: activeStopTarget) { _, target in
            if let target {
                onObserveBotStopTarget?(target)
            }
        }
        .onChange(of: state.lastTerminalBotChatMessage) { _, event in
            if let event {
                onBotConversationTerminal?(event)
            }
        }
        .onChange(of: pendingSubmissions) { _, _ in
            viewModel.recoverCards()
        }
        .onChange(of: runId) { _, nextRunId in
            viewModel.connect(botId: botId, runId: nextRunId)
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                viewModel.reconnect()
                onRefreshMessages?()
                hydrateVisibleResultChecklists(in: state.activities)
            }
        }
        .onDisappear {
            viewModel.disconnect()
            SpeechReader.shared.stop()
        }
    }

    @ViewBuilder
    private var heldCardNotice: some View {
        if sessionScope == .readonly {
            InlineNotice(tone: .needs, icon: "lock", title: "보낼 수 없습니다", detail: "보기 전용 연결에서는 카드를 보낼 수 없습니다.")
        } else {
            InlineNotice(tone: .needs, icon: "lock", title: "카드 상태 확인 필요", detail: "호스트에서 열린 카드로 확인되면 보낼 수 있습니다.")
            Button("다시 확인") { viewModel.recoverCards() }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("genui-check-card")
        }
    }

    private func hydrateVisibleResultChecklists(in activities: [AgUiActivityItem]) {
        guard botsResultChecklistsSupported, let onLoadResultChecklist else { return }
        for activity in activities {
            guard let block = GenUiActivityMapper.block(from: activity, agentName: botName),
                  block.rawKind == GenUiAllowedKind.toggleGroup.rawValue else {
                continue
            }
            onLoadResultChecklist(block.id)
        }
    }

    private func loadDashboardAndMemory() async {
        let canMutateDashboard = BotDashboardMemoryPolicy.canMutate(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: hostId != nil
        )
        let dashboardDisabledReason = BotDashboardMemoryPolicy.mutationDisabledReasonKo(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: hostId != nil
        )
        await dashboardMemoryViewModel.loadAll(
            botId: botId,
            hostId: hostId,
            authContextKey: dashboardAuthContextKey,
            canMutate: canMutateDashboard,
            mutationDisabledReason: dashboardDisabledReason,
            client: dashboardMemoryClient,
            recallClient: recallClient,
            allowedProjectIds: allowedProjectIds,
            onUnauthorized: onUnauthorized
        )
    }

    private func handleEvidenceNavigation(_ link: BotDashboardEvidenceLink) {
        switch link.kind {
        case .approval:
            onOpenApproval(link.targetId)
        case .memoryNote:
            workspaceSheetPresentation = WorkspaceSheetPresentation(
                tab: .memory,
                highlightedNoteId: link.targetId
            )
        case .botPage:
            let matchedPage = dashboardMemoryViewModel.pages.first { $0.pageId == link.targetId }
                ?? BotPageSummary(pageId: link.targetId, botId: botId, title: link.label)
            evidencePageSummary = matchedPage
            Task {
                await dashboardMemoryViewModel.openPageBundle(
                    pageId: link.targetId,
                    client: dashboardMemoryClient,
                    onUnauthorized: onUnauthorized
                )
            }
        case .botRun:
            diagnosticsExpanded = true
            evidenceDetailNotice = link
        case .botMessage, .workItem, .unknown:
            evidenceDetailNotice = link
        }
    }

    private func evidenceDetailSheet(_ link: BotDashboardEvidenceLink, palette: AgentFlowPalette) -> some View {
        let matchedMessage = link.kind == .botMessage
            ? chatMessages.first { $0.messageId == link.targetId }
            : nil
        return NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        KindTag(link.kind.labelKo)
                        StatusPill(
                            text: link.verified ? "저장본 확인됨" : "근거 미확인",
                            tone: link.verified ? .done : .failed
                        )
                    }
                    Text(link.label)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("대상 ID: \(link.targetId)")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                    if let matchedMessage {
                        MarkdownText(
                            matchedMessage.content,
                            font: AgentFlowFont.ui,
                            color: palette.fg,
                            lineSpacing: AgentFlowSpace.u1
                        )
                        .textSelection(.enabled)
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    } else if !link.verified {
                        RefusalNoticeBanner(
                            title: "저장본에서 근거를 찾지 못했습니다",
                            detail: "철회되었거나 삭제된 항목일 수 있습니다."
                        )
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle("근거 원문")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { evidenceDetailNotice = nil }
                }
            }
        }
    }

    nonisolated static func resolveStopTarget(
        botId: String,
        activeConversationId: String?,
        sessionState: AgUiSessionState,
        chatMessages: [BotChatMessage]
    ) -> BotStopTarget? {
        guard let normalizedBotId = BotMessageMergePolicy.normalizedId(botId) else {
            return nil
        }
        let resolvedConversationId = BotMessageMergePolicy.normalizedId(activeConversationId)
            ?? BotMessageMergePolicy.normalizedId(sessionState.activeConversationId)
        guard let conversationId = resolvedConversationId else {
            return nil
        }
        let matchingMessages = chatMessages.filter {
            $0.conversationId.utf8.elementsEqual(conversationId.utf8)
        }
        let streamOwnsConversation = BotMessageMergePolicy.normalizedId(sessionState.activeStreamConversationId).map {
            $0.utf8.elementsEqual(conversationId.utf8)
        } ?? false
        if streamOwnsConversation,
           let streamMessageId = BotMessageMergePolicy.normalizedId(sessionState.activeStreamMessageId) {
            let isAlreadyTerminal = matchingMessages.contains {
                $0.messageId.utf8.elementsEqual(streamMessageId.utf8)
                    && BotMessageMergePolicy.isTerminalMessage($0)
            }
            if !isAlreadyTerminal {
                return BotStopTarget(
                    botId: normalizedBotId,
                    conversationId: conversationId,
                    messageId: streamMessageId
                )
            }
        }
        guard let activeMessage = matchingMessages.last(where: {
            $0.role == .assistant && $0.phase.isInProgress && !BotMessageMergePolicy.isTerminalMessage($0)
        }),
        let messageId = BotMessageMergePolicy.normalizedId(activeMessage.messageId) else {
            return nil
        }
        return BotStopTarget(
            botId: normalizedBotId,
            conversationId: conversationId,
            messageId: messageId
        )
    }

    nonisolated static func resolveHasActiveConversationTurn(
        activeStopTarget: BotStopTarget?,
        activeConversationId: String?,
        sessionState: AgUiSessionState
    ) -> Bool {
        if activeStopTarget != nil {
            return true
        }
        guard sessionState.isRunning else {
            return false
        }
        guard let streamConversationId = BotMessageMergePolicy.normalizedId(sessionState.activeStreamConversationId),
              let resolvedConversationId = BotMessageMergePolicy.normalizedId(activeConversationId)
                  ?? BotMessageMergePolicy.normalizedId(sessionState.activeConversationId) else {
            return true
        }
        return streamConversationId.utf8.elementsEqual(resolvedConversationId.utf8)
    }

    private var activeStopTarget: BotStopTarget? {
        Self.resolveStopTarget(
            botId: botId,
            activeConversationId: activeConversationId,
            sessionState: viewModel.sessionState,
            chatMessages: chatMessages
        )
    }

    private var currentStopRecord: BotStopRecord? {
        guard let target = activeStopTarget else {
            return nil
        }
        return conversationStops[BotStopKey(generation: botStopGeneration, target: target)]
    }

    private var isConversationStopInProgress: Bool {
        currentStopRecord?.phase.isInProgress == true
    }

    private var hasActiveConversationTurn: Bool {
        Self.resolveHasActiveConversationTurn(
            activeStopTarget: activeStopTarget,
            activeConversationId: activeConversationId,
            sessionState: viewModel.sessionState
        )
    }

    private var currentTurnWasStopped: Bool {
        guard !viewModel.sessionState.isRunning else {
            return false
        }
        let resolvedConversationId = BotMessageMergePolicy.normalizedId(activeConversationId)
            ?? BotMessageMergePolicy.normalizedId(viewModel.sessionState.activeConversationId)
        guard let conversationId = resolvedConversationId,
              let lastAssistant = chatMessages.last(where: {
                  $0.conversationId.utf8.elementsEqual(conversationId.utf8) && $0.role == .assistant
              }),
              BotMessageMergePolicy.isTerminalMessage(lastAssistant) else {
            return false
        }
        return lastAssistant.reasonCode == "turn_cancelled"
            || lastAssistant.reasonCode == "cancelled"
            || lastAssistant.statusCode == "cancelled"
    }

    private var stopActionIfAllowed: (() -> Void)? {
        guard let onStopConversation,
              let target = activeStopTarget,
              !isConversationStopInProgress,
              canCompose else {
            return nil
        }
        return {
            onStopConversation(target)
        }
    }

    private var openMaterialPicker: (() -> Void)? {
        guard canCompose, materialAccess?.canAttach == true else { return nil }
        return {
            composerFocused = false
            choosingMaterial = true
        }
    }

    private var canCompose: Bool {
        sessionScope == .standard && !estopActive && !MobileBotActionGate.isHostBlocked(hostMode)
            && MobileBotActionGate.allowsPrompt(state: botSummary?.state, toggling: botToggleBusy)
    }

    private var retryAction: (() -> Void)? {
        guard canCompose && !sending else {
            return nil
        }
        if let quote = lastSubmittedQuote,
           quote.id != botId || composerQuotesByBotId[botId] != quote.quote {
            return nil
        }
        return {
            runStartedAt = Date()
            lastEventAt = Date()
            if let prompt = lastSubmittedPrompt {
                pendingSentBotQuotesByBotId[botId] = lastSubmittedQuote
                onSendPrompt(prompt, lastSubmittedModel, lastSubmittedAttachments, deepDrill)
            } else {
                viewModel.reconnect()
            }
        }
    }

    nonisolated static func connection(
        _ status: AgUiStreamConnectionStatus,
        hasAttemptedConnect: Bool = true
    ) -> ConversationConnection {
        switch status {
        case .connected: return .connected
        case .connecting: return .connecting
        case .reconnecting: return .reconnecting
        case .disconnected: return hasAttemptedConnect ? .disconnected(reason: nil) : .connecting
        case .failed(let message):
            return .disconnected(
                reason: UserFacingCopy.sanitizeRawMessageKo(message, defaultMessage: "서버가 이 대화를 열지 않았습니다.")
            )
        }
    }

    nonisolated static func historyErrorBanner(error: String?) -> (title: String, detail: String, retryTitle: String)? {
        guard let raw = error?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
            return nil
        }
        return (title: "대화 기록을 불러오지 못했습니다", detail: raw, retryTitle: "다시 불러오기")
    }

    nonisolated static func resolvedAssistantBody(for message: BotChatMessage) -> String {
        let trimmedBody = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
        if message.isInProgress && trimmedBody.isEmpty {
            return "생각 중…"
        }
        return UnicodeSafeText.preserveTranscriptBlock(message.content)
    }

    nonisolated static func inProgressIndicatorLabel(
        for message: BotChatMessage,
        sessionState: AgUiSessionState
    ) -> String? {
        guard message.isInProgress else { return nil }
        if sessionState.activeStreamMessageId == message.messageId,
           let liveLabel = sessionState.liveProgressLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !liveLabel.isEmpty {
            return liveLabel
        }
        return "응답 생성 중…"
    }

    @MainActor
    public static func runActiveTurnSyncLoop(
        policy: BotChatPollPolicy = .default,
        activeMessageIds: () -> [String],
        isFetching: () -> Bool,
        onPoll: () -> Void,
        sleep: (TimeInterval) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        }
    ) async {
        var activePolls = 0
        var lastActiveIds = activeMessageIds()
        while !Task.isCancelled {
            let currentIds = activeMessageIds()
            if currentIds != lastActiveIds {
                activePolls = 0
                lastActiveIds = currentIds
            }
            guard let step = policy.nextStep(hasActiveTurn: !currentIds.isEmpty, activePolls: activePolls) else {
                break
            }
            do {
                try await sleep(step.delaySeconds)
            } catch {
                break
            }
            if Task.isCancelled {
                break
            }
            let afterSleepIds = activeMessageIds()
            guard !afterSleepIds.isEmpty else {
                break
            }
            if afterSleepIds != lastActiveIds {
                activePolls = 0
                lastActiveIds = afterSleepIds
            } else {
                activePolls = step.nextActivePolls
            }
            if !isFetching() {
                onPoll()
            }
        }
    }

    @ViewBuilder
    private func botChatMessageCard(
        _ message: BotChatMessage,
        sessionState: AgUiSessionState,
        palette: AgentFlowPalette
    ) -> some View {
        switch message.role {
        case .user:
            let ageText = message.createdAt.map { RelativeAge.label(from: $0, now: Date()) }
            let trimmedUserText = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
            HStack {
                Spacer(minLength: AgentFlowSpace.u8)
                VStack(alignment: .trailing, spacing: 0) {
                    Text(verbatim: UnicodeSafeText.preserveTranscriptBlock(message.content))
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.userBubbleFg)
                        .lineSpacing(4)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.vertical, AgentFlowSpace.u2_5)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                .fill(palette.userBubbleBg)
                        )
                        .textSelection(.enabled)
                        .frame(maxWidth: 528, alignment: .trailing)
                    if !trimmedUserText.isEmpty {
                        NaraSentMessageCopyButton(text: trimmedUserText) { outcome in
                            messageToast.show(outcome)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .accessibilityLabel(ageText.map { "나, \($0): \(message.content)" } ?? "나: \(message.content)")

        case .system:
            let isFailed = message.phase == .failed || message.statusCode?.lowercased() == "failed"
            InlineNotice(
                tone: isFailed ? .failed : .idle,
                icon: isFailed ? "exclamationmark.triangle" : "info.circle",
                title: "시스템 안내",
                detail: message.content
            )

        case .assistant, .tool:
            let displayBody = Self.resolvedAssistantBody(for: message)
            let isKeyboardMenuOpen = Binding<Bool>(
                get: { keyboardBotMenuMessageId == message.messageId },
                set: { if !$0 && keyboardBotMenuMessageId == message.messageId { keyboardBotMenuMessageId = nil } }
            )
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                if let progressLabel = Self.inProgressIndicatorLabel(for: message, sessionState: sessionState) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        ProgressView()
                            .controlSize(.mini)
                        Text(progressLabel)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, AgentFlowSpace.u1)
                    .accessibilityIdentifier("bot-chat-message-progress-\(message.messageId)")
                }
                BotProseCard(
                    agentName: botName,
                    text: displayBody,
                    toolEvents: message.toolEvents,
                    showsCopyButton: false,
                    onQuoteSelection: canCompose ? { phrase in
                        insertBotSelectedQuote(phrase)
                    } : nil,
                    onSelectionChanged: { selected in
                        if let selected {
                            activeBotSelectionByMessageId[message.messageId] = selected
                        } else {
                            activeBotSelectionByMessageId.removeValue(forKey: message.messageId)
                        }
                    }
                )
            }
            .contentShape(Rectangle())
            .contextMenu {
                botAnswerMenuItems(message: message)
            }
            .accessibilityActions {
                botAnswerMenuItems(message: message)
            }
            .naraKeyboardAnswerMenu(cornerRadius: AgentFlowRadius.lg) {
                keyboardBotMenuMessageId = message.messageId
            }
            .confirmationDialog(
                "답변 메뉴",
                isPresented: isKeyboardMenuOpen,
                titleVisibility: .hidden
            ) {
                botAnswerMenuItems(message: message)
            }
            .accessibilityIdentifier("bot-chat-message-\(message.messageId)")
        }
    }

    @ViewBuilder
    private func botAnswerMenuItems(message: BotChatMessage) -> some View {
        let trimmedAnswer = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
        let activeSelection = activeBotSelectionByMessageId[message.messageId]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let phraseOrFull = (activeSelection?.isEmpty == false) ? (activeSelection ?? trimmedAnswer) : trimmedAnswer
        if canCompose {
            Section("이어서 하기") {
                Button("이 답변으로 이어 묻기") {
                    insertBotSelectedQuote(phraseOrFull)
                }
                .disabled(phraseOrFull.isEmpty)
            }
        }
        Section("복사하기") {
            Button("선택 영역 복사") {
                if let activeSelection, !activeSelection.isEmpty {
                    copyBotText(activeSelection)
                }
            }
            .disabled(activeSelection?.isEmpty != false)
            Button("답변 복사") {
                copyBotText(message.content)
            }
            .disabled(trimmedAnswer.isEmpty)
        }
        Section("봇") {
            if botSummary != nil {
                Button("봇 설정 열기") {
                    showsBotSettings = true
                }
            }
            Button("봇 ID 복사") {
                copyBotText(botId)
            }
        }
    }

    @ViewBuilder
    private func botSettingsSheet(
        _ botSummary: BotSummary,
        state: AgUiSessionState,
        palette: AgentFlowPalette
    ) -> some View {
        let isPaused = botSummary.state == .paused
        let header = Self.headerState(
            isPaused: isPaused,
            hasInterrupt: state.activeInterrupt != nil,
            isRunning: state.isRunning
        )
        let canManageSchedules = MobileBotActionGate.canManageBotRoutines(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode
        )
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    HStack(spacing: AgentFlowSpace.u3) {
                        NaraBotFace(
                            seed: botSummary.id,
                            preset: botSummary.resolvedAvatarPreset,
                            state: header.character,
                            size: AgentFlowComponentSize.avatarMd,
                            groundColor: palette.s1
                        )
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text(botSummary.displayName)
                                .font(AgentFlowFont.title.weight(.bold))
                                .foregroundStyle(palette.fg)
                            Text("\(UserFacingCopy.botRoleLabelKo(botSummary.role)) · 확인 기준 \(botSummary.approvalMode.labelKo)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                        if let badge = Self.headerBadge(for: header.card, isKnownBot: true) {
                            CardStateBadge(state: badge)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        if sessionScope != .standard {
                            NaraNote(
                                message: "조회 전용 권한",
                                reason: "보기 전용으로 연결된 기기에서는 이 봇을 멈추거나 삭제할 수 없어요.",
                                tone: .neutral
                            )
                        } else if requiresRepair {
                            NaraNote(
                                message: NaraCopy.connectionExpired,
                                reason: "연결 인증을 다시 확인한 뒤 이 봇을 제어할 수 있어요.",
                                tone: .failed
                            )
                        }
                        Text("이 봇의 새 요청만 제어합니다. 이미 시작한 실행과 다른 봇·일정은 그대로 유지됩니다.")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                        botStateControlSection(botSummary, palette: palette)
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    if !botPinnedSkills.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            Text("고정된 스킬")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                            ForEach(botPinnedSkills, id: \.self) { skill in
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    HStack(spacing: AgentFlowSpace.u2) {
                                        Text(skill.name)
                                            .font(AgentFlowFont.ui.weight(.medium))
                                            .foregroundStyle(palette.fg)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                        if skill.withdrawn != nil {
                                            Text("철회됨")
                                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                                .foregroundStyle(palette.failed)
                                                .padding(.horizontal, AgentFlowSpace.u1_5)
                                                .padding(.vertical, AgentFlowSpace.u0_5)
                                                .background(Capsule().fill(palette.s2))
                                                .accessibilityIdentifier("bot-skill-withdrawn-badge-\(skill.name)")
                                        }
                                        Spacer(minLength: 0)
                                    }
                                    if let withdrawn = skill.withdrawn {
                                        Text(withdrawn.reason)
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg2)
                                            .fixedSize(horizontal: false, vertical: true)
                                            .accessibilityIdentifier("bot-skill-withdrawn-reason-\(skill.name)")
                                        if let replacement = withdrawn.replacement, !replacement.isEmpty {
                                            Text("대체 안내: \(replacement)")
                                                .font(AgentFlowFont.xxxs)
                                                .foregroundStyle(palette.fg3)
                                                .fixedSize(horizontal: false, vertical: true)
                                                .accessibilityIdentifier("bot-skill-withdrawn-replacement-\(skill.name)")
                                        }
                                    }
                                }
                                .padding(AgentFlowSpace.u2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.s1)
                                )
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .agentFlowCard()
                        .accessibilityIdentifier("bot-settings-pinned-skills")
                    }

                    if let onOpenSchedules {
                        Button(canManageSchedules ? "예약 일정 관리" : "예약 일정 보기") {
                            showsBotSettings = false
                            onOpenSchedules()
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("bot-settings-open-schedules")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
            }
            .task(id: "\(botId)|\(composerUsageSource?.profile.id ?? "offline")|\(composerUsageSource?.generation ?? 0)") {
                let scopeKey = "\(botId)|\(composerUsageSource?.profile.id ?? "offline")|\(composerUsageSource?.generation ?? 0)"
                if botPinnedSkillsLoadedFor != scopeKey {
                    botPinnedSkills = []
                }
                guard let workspace = composerUsageSource?.workspace else {
                    botPinnedSkillsLoadedFor = scopeKey
                    return
                }
                do {
                    let loaded = try await workspace.composerEntries(for: .bot(botId), slash: true)
                    guard !Task.isCancelled else { return }
                    botPinnedSkills = loaded
                    botPinnedSkillsLoadedFor = scopeKey
                } catch {
                    guard !Task.isCancelled else { return }
                    botPinnedSkillsLoadedFor = scopeKey
                }
            }
            .screenBackground(palette)
            .navigationTitle("\(botName) 설정")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { showsBotSettings = false }
                }
            }
            .alert(UserFacingCopy.pauseThisBotLabel, isPresented: $pauseConfirmPresented) {
                Button("취소", role: .cancel) {}
                Button(UserFacingCopy.pauseThisBotConfirmAction) {
                    guard Self.canMutateBotControl(
                        scope: sessionScope,
                        estopActive: estopActive,
                        requiresRepair: requiresRepair
                    ) else {
                        pauseConfirmPresented = false
                        return
                    }
                    onToggleBotState?(false)
                }
                .accessibilityIdentifier("bot-pause-confirm-button")
            } message: {
                Text(UserFacingCopy.pauseThisBotScopeNotice(botName: botName))
            }
            .alert(UserFacingCopy.deleteBotConfirmTitle, isPresented: $deleteAlertPresented) {
                Button("삭제", role: .destructive) {
                    guard MobileBotActionGate.canDeleteBot(scope: sessionScope, estopActive: estopActive)
                        && !requiresRepair else {
                        deleteAlertPresented = false
                        return
                    }
                    onDeleteBot?()
                }
                Button("취소", role: .cancel) {}
            } message: {
                Text(UserFacingCopy.deleteBotConfirmMessage(botName: botName))
            }
        }
    }

    package nonisolated static func canMutateBotControl(
        scope: MobileScope?,
        estopActive: Bool,
        requiresRepair: Bool
    ) -> Bool {
        MobileBotActionGate.canToggleBotState(scope: scope, estopActive: estopActive) && !requiresRepair
    }

    package nonisolated static func shouldDismissPendingBotAlerts(
        scope: MobileScope?,
        estopActive: Bool,
        requiresRepair: Bool
    ) -> Bool {
        !canMutateBotControl(scope: scope, estopActive: estopActive, requiresRepair: requiresRepair)
    }

    @ViewBuilder
    private func botStateControlSection(_ botSummary: BotSummary, palette: AgentFlowPalette) -> some View {
        let isPaused = botSummary.state == .paused
        let canToggle = Self.canMutateBotControl(
            scope: sessionScope,
            estopActive: estopActive,
            requiresRepair: requiresRepair
        )
        let canDelete = MobileBotActionGate.canDeleteBot(scope: sessionScope, estopActive: estopActive)
            && !requiresRepair
            && onDeleteBot != nil
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let botToggleError {
                RefusalNoticeBanner(title: "봇 상태를 바꾸지 못했습니다", detail: botToggleError)
            }
            if let botDeleteError {
                RefusalNoticeBanner(title: "봇을 삭제하지 못했습니다", detail: botDeleteError)
            }
            if estopActive {
                NaraNote(
                    message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                    reason: "전체 봇 멈춤이 켜져 있어 개별 봇을 다시 켜거나 삭제할 수 없어요.",
                    tone: .failed
                )
            }
            HStack(spacing: AgentFlowSpace.u2) {
                if let onToggleBotState {
                    Button {
                        if isPaused {
                            onToggleBotState(true)
                        } else {
                            pauseConfirmPresented = true
                        }
                    } label: {
                        Text(botToggleBusy ? "처리 중…" : (isPaused ? UserFacingCopy.resumeBotLabel : UserFacingCopy.pauseThisBotLabel))
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canToggle || botToggleBusy)
                    .accessibilityIdentifier("bot-pause-resume-button")
                }
                if canDelete {
                    Button {
                        deleteAlertPresented = true
                    } label: {
                        Text(botDeleteBusy ? "삭제 중…" : UserFacingCopy.deleteBotLabel)
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(botDeleteBusy)
                    .accessibilityIdentifier("bot-delete-button")
                }
            }
        }
    }

    @ViewBuilder
    private func botRoutinesSection(palette: AgentFlowPalette) -> some View {
        let canManage = MobileBotActionGate.canManageBotRoutines(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode
        )
        if !routines.isEmpty || routineError != nil || (canManage && onOpenSchedules != nil) {
            HStack {
                SectionHeading(text: "예약 스케줄")
                Spacer(minLength: 0)
                if canManage, let onOpenSchedules {
                    Button("스케줄 관리", action: onOpenSchedules)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .accessibilityIdentifier("bot-manage-schedules")
                }
            }
            if let routineError {
                RefusalNoticeBanner(title: "스케줄 상태를 바꾸지 못했습니다", detail: routineError)
            }
            if hostMode == .bootHold {
                InlineNotice(
                    tone: .needs,
                    icon: "pause.circle",
                    title: "재개 대기 중 · 자동 스케줄 보류",
                    detail: "호스트를 재개하기 전에는 스케줄이 자동으로 실행되지 않습니다."
                )
                .accessibilityIdentifier("bot-routines-boothold-notice")
            }
            if routines.isEmpty {
                InlineNotice(
                    tone: .idle,
                    icon: "calendar",
                    title: "등록된 예약 스케줄이 없습니다",
                    detail: "상단의 '스케줄 관리'에서 새 일정을 만들고 일정 상세에서 켜거나 일시정지할 수 있습니다."
                )
            }
            ForEach(routines) { routine in
                let row = HStack(spacing: AgentFlowSpace.u3) {
                    VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                        Text(routine.displayTitleKo)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Text(routine.statusLabelKo)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.badgeTextColor(for: routine.statusTone, isDark: colorScheme == .dark))
                            if routine.deepDrill {
                                Text("딥 드릴")
                                    .font(AgentFlowFont.xxxs.weight(.semibold))
                                    .foregroundStyle(palette.badgeTextColor(for: .running, isDark: colorScheme == .dark))
                            }
                            if let nextRun = routine.nextRunDate, !routine.isPaused {
                                Text("다음: \(UserFacingCopy.formatDateTimeKo(nextRun, dateStyle: .abbreviated))")
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            } else if let cron = routine.cron, !cron.isEmpty {
                                Text(cron)
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                    }
                    Spacer(minLength: 0)
                    if onOpenScheduleDetail != nil || onOpenSchedules != nil {
                        Image(systemName: "chevron.right")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                if let onOpenScheduleDetail {
                    Button {
                        onOpenScheduleDetail(routine.routineId)
                    } label: {
                        row
                    }
                    .buttonStyle(TactileCardButtonStyle())
                } else if let onOpenSchedules {
                    Button(action: onOpenSchedules) {
                        row
                    }
                    .buttonStyle(TactileCardButtonStyle())
                } else {
                    row
                }
            }
        }
    }

    @ViewBuilder
    private func botAutomationsSection(palette: AgentFlowPalette) -> some View {
        let isDark = colorScheme == .dark
        if !botAutomations.isEmpty || automationsError != nil {
            SectionHeading(text: "봇 자동화")
            if let automationsError {
                RefusalNoticeBanner(title: "자동화 목록을 불러오지 못했습니다", detail: automationsError)
            }
            ForEach(botAutomations) { automation in
                HStack(spacing: AgentFlowSpace.u2) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text(automation.name)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        if let description = automation.description, !description.isEmpty {
                            Text(description)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .lineLimit(2)
                        }
                    }
                    Spacer(minLength: 0)
                    Text(automation.stateLabelKo)
                        .font(AgentFlowFont.xxxs.weight(.semibold))
                        .foregroundStyle(palette.badgeTextColor(for: automation.stateTone, isDark: isDark))
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
            }
        }
    }

    @ViewBuilder
    private func botIntegrationsSection(palette: AgentFlowPalette) -> some View {
        let isDark = colorScheme == .dark
        if !botIntegrations.isEmpty || botIntegrationsError != nil {
            SectionHeading(text: "연동 · 인증 도구")
            if let botIntegrationsError {
                RefusalNoticeBanner(title: "연동 정보를 불러오지 못했습니다", detail: botIntegrationsError)
            }
            VStack(spacing: AgentFlowSpace.u2) {
                ForEach(botIntegrations) { item in
                    let tint = palette.color(for: item.stateTone)
                    let textColor = palette.badgeTextColor(for: item.stateTone, isDark: isDark)
                    HStack(spacing: AgentFlowSpace.u2) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            HStack(spacing: AgentFlowSpace.u1_5) {
                                Text(item.name)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                KindTag(item.authKind.labelKo)
                            }
                            let detailParts = [
                                item.transport,
                                item.headerNames.isEmpty ? nil : "헤더: \(item.headerNames.joined(separator: ", "))"
                            ].compactMap { $0 }
                            if !detailParts.isEmpty {
                                Text(detailParts.joined(separator: " · "))
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                        Spacer(minLength: 0)
                        Text(item.stateLabelKo)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(textColor)
                            .padding(.horizontal, AgentFlowSpace.u2)
                            .padding(.vertical, AgentFlowLegacySpace.v3)
                            .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                            .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.30), lineWidth: AgentFlowBorder.hairline))
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }
            }
        }
    }

    @ViewBuilder
    private func workflowRunsSection(palette: AgentFlowPalette) -> some View {
        let botWorkflows = workflowRuns.filter { $0.botId == botId }
        if !botWorkflows.isEmpty || workflowError != nil {
            SectionHeading(text: "워크플로우 실행")
            if let workflowError {
                RefusalNoticeBanner(title: "워크플로우를 처리하지 못했습니다", detail: workflowError)
            }
            ForEach(botWorkflows) { run in
                let handoffs = (handoffsByRunId[run.workflowRunId] ?? []).filter(\.isActionable)
                let isBusy = workflowBusyRunIds.contains(run.workflowRunId)
                let canResolve = MobileBotActionGate.canResolveWorkflowHandoff(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode
                )
                let progress = Double(run.displayStepNumber) / Double(max(1, run.stepCount))
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    HStack {
                        Text(run.workflowId)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Text(run.status.labelKo)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.badgeTextColor(for: run.status.tone, isDark: colorScheme == .dark))
                            .padding(.horizontal, AgentFlowSpace.u2)
                            .padding(.vertical, AgentFlowLegacySpace.v3)
                            .background(Capsule(style: .continuous).fill(palette.color(for: run.status.tone).opacity(0.15)))
                    }
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView(value: min(1.0, max(0.0, progress)))
                            .tint(palette.color(for: run.status.tone))
                        Text(run.stepProgressLabel)
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                    }

                    if run.status.requiresHandoffAttention {
                        if let handoff = handoffs.first {
                            if let goal = handoff.goalText, !goal.isEmpty {
                                Text(goal)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg2)
                            }
                            if let onCompleteHandoff {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Button {
                                        onCompleteHandoff(run.workflowRunId, handoff.handoffId, .approve, nil)
                                    } label: {
                                        Text(isBusy ? "처리 중…" : UserFacingCopy.approveLabel).frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(AchromaticPrimaryButtonStyle())
                                    .disabled(!canResolve || isBusy)
                                    .accessibilityIdentifier("workflow-handoff-approve-\(run.workflowRunId)")

                                    Button {
                                        onCompleteHandoff(run.workflowRunId, handoff.handoffId, .deny, nil)
                                    } label: {
                                        Text(UserFacingCopy.denyLabel).frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(SurfaceSecondaryButtonStyle())
                                    .disabled(!canResolve || isBusy)
                                    .accessibilityIdentifier("workflow-handoff-deny-\(run.workflowRunId)")
                                }
                            }
                        } else {
                            Button("확인 화면 열기", action: onOpenApprovals)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
                .hidesScrollToEndPill(id: "handoff-\(run.workflowRunId)", while: run.status.requiresHandoffAttention)
            }
        }
    }
}

public enum WorkingCardMapper {
    public static func from(
        sessionState: AgUiSessionState,
        botId: String,
        botName: String,
        botIdentity: BotVisualIdentity? = nil,
        botPreset: BotProfilePreset? = nil,
        isPlain: Bool = false,
        elapsedSeconds: Double,
        silenceSeconds: Double = 0,
        userStopped: Bool = false
    ) -> WorkingCardModel? {
        let streamingMessage = sessionState.messages.last { !$0.isFinished && $0.role == .assistant }
        let hasSteps = !sessionState.activeSteps.isEmpty || !sessionState.completedSteps.isEmpty
        let hasTools = !sessionState.toolCalls.isEmpty
        let hasRunTrace = sessionState.isRunning || userStopped || sessionState.lastRunError != nil || hasSteps || hasTools || streamingMessage != nil
        guard hasRunTrace else { return nil }

        let cardState = resolveState(
            sessionState: sessionState,
            silenceSeconds: silenceSeconds,
            userStopped: userStopped
        )
        let steps = buildSteps(sessionState: sessionState, cardState: cardState)
        let stage = resolveStage(
            sessionState: sessionState,
            cardState: cardState,
            steps: steps,
            streamingText: streamingMessage?.text
        )
        let note = resolveNote(sessionState: sessionState, cardState: cardState, silenceSeconds: silenceSeconds)
        let details = buildDetails(sessionState: sessionState, elapsedSeconds: elapsedSeconds)

        return WorkingCardModel(
            id: sessionState.activeRunId ?? botId,
            isPlain: isPlain,
            botName: isPlain ? nil : botName,
            botIdentity: isPlain ? nil : (botIdentity ?? NaraBotFaceMapper.identity(for: botId, preset: botPreset)),
            botPreset: isPlain ? nil : (botPreset ?? BotProfilePreset.resolve(avatarSeed: nil, fallbackKey: botId)),
            stage: stage,
            state: cardState,
            elapsedSeconds: elapsedSeconds,
            steps: steps,
            streamingText: cardState == .running ? streamingMessage?.text : nil,
            liveHeartbeatLabel: cardState == .running ? sessionState.liveProgressLabel : nil,
            note: note,
            details: details
        )
    }

    public static func stage(forProgressPhase rawPhase: String?) -> WorkingStage {
        let normalized = rawPhase?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch normalized {
        case "pass1", "thinking", "planning", "rewrite":
            return .thinking
        case "reading", "search", "inspect":
            return .reading
        case "writing", "drafting", "streaming":
            return .writing
        case "pass2", "executing", "tools", "command":
            return .usingTools
        default:
            return .thinking
        }
    }

    public static func roomEntries(
        for room: RoomSummary,
        bots: [BotSummary],
        elapsedSecondsByBotId: [String: Double] = [:]
    ) -> [WorkingCardModel] {
        let normalizedState = room.state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard normalizedState == "active" || normalizedState == "running" else { return [] }
        let candidateBots: [BotSummary]
        if !room.members.isEmpty {
            let botsById = Dictionary(uniqueKeysWithValues: bots.map { ($0.id, $0) })
            candidateBots = room.members.compactMap { botsById[$0] }
        } else {
            candidateBots = bots
        }
        let relevantBots = candidateBots.filter { $0.state == .working || $0.state == .paused || $0.state == .blocked }
        guard !relevantBots.isEmpty else { return [] }

        return relevantBots.map { bot in
            let elapsed = elapsedSecondsByBotId[bot.id] ?? 0
            let cardState: WorkingCardState
            let stage: WorkingStage
            let step: WorkingStep

            switch bot.state {
            case .working:
                cardState = elapsed >= WorkingElapsedFormatter.lateSilenceThresholdSeconds ? .late : .running
                stage = .usingTools
                step = WorkingStep(
                    id: "\(bot.id)-active",
                    kind: .command,
                    label: stage.defaultStepLabelKo,
                    status: .running
                )
            case .blocked:
                cardState = .failed
                stage = .usingTools
                step = WorkingStep(
                    id: "\(bot.id)-failed",
                    kind: .command,
                    label: "명령 실행 실패",
                    status: .failed
                )
            case .paused:
                cardState = .waiting
                stage = .thinking
                step = WorkingStep(
                    id: "\(bot.id)-waiting",
                    kind: .thinking,
                    label: "차례를 기다리는 중",
                    status: .skipped
                )
            default:
                cardState = .done
                stage = .done
                step = WorkingStep(
                    id: "\(bot.id)-done",
                    kind: .thinking,
                    label: "완료",
                    status: .done
                )
            }

            return WorkingCardModel(
                id: bot.id,
                isPlain: false,
                botName: bot.displayName,
                botIdentity: bot.visualIdentity,
                botPreset: bot.resolvedAvatarPreset,
                stage: stage,
                state: cardState,
                elapsedSeconds: elapsed,
                steps: [step],
                note: cardState == .late ? .lateSilence(seconds: Int(elapsed)) : nil
            )
        }
    }

    private static func resolveState(
        sessionState: AgUiSessionState,
        silenceSeconds: Double,
        userStopped: Bool
    ) -> WorkingCardState {
        if userStopped {
            return .stopped
        }
        if sessionState.lastRunError != nil {
            return .failed
        }
        if sessionState.isRunning {
            if silenceSeconds >= WorkingElapsedFormatter.lateSilenceThresholdSeconds {
                return .late
            }
            return .running
        }
        return .done
    }

    private static func resolveStage(
        sessionState: AgUiSessionState,
        cardState: WorkingCardState,
        steps: [WorkingStep],
        streamingText: String?
    ) -> WorkingStage {
        if cardState == .done {
            return .done
        }
        if let text = streamingText, !text.isEmpty {
            return .writing
        }
        if let activeTool = sessionState.toolCalls.last(where: { !$0.isFinished }) {
            return stepKind(for: activeTool.name) == .file ? .reading : .usingTools
        }
        if let progressPhase = sessionState.liveProgressPhase, !progressPhase.isEmpty {
            return stage(forProgressPhase: progressPhase)
        }
        if let lastRunning = steps.last(where: { $0.status == .running }) {
            switch lastRunning.kind {
            case .thinking: return .thinking
            case .file: return .reading
            case .command: return .usingTools
            case .writing: return .writing
            }
        }
        return .thinking
    }

    private static func buildSteps(
        sessionState: AgUiSessionState,
        cardState: WorkingCardState
    ) -> [WorkingStep] {
        var rows: [WorkingStep] = []

        for (index, stepName) in sessionState.completedSteps.enumerated() {
            rows.append(
                WorkingStep(
                    id: "completed-\(index)-\(stepName)",
                    kind: stepKind(for: stepName),
                    label: stepName,
                    status: .done
                )
            )
        }

        for tool in sessionState.toolCalls {
            let kind = stepKind(for: tool.name)
            let status: WorkingStepStatus
            if tool.isFinished {
                status = .done
            } else if cardState == .stopped {
                status = .skipped
            } else if cardState == .failed {
                status = .failed
            } else {
                status = .running
            }
            let detail = tool.resultContent ?? (tool.argumentsBuffer.isEmpty ? nil : tool.argumentsBuffer)
            rows.append(
                WorkingStep(
                    id: "tool-\(tool.id)",
                    kind: kind,
                    label: toolStepLabel(name: tool.name, kind: kind, status: status),
                    detail: detail,
                    status: status
                )
            )
        }

        for (index, stepName) in sessionState.activeSteps.enumerated() {
            let status: WorkingStepStatus
            if cardState == .stopped {
                status = .skipped
            } else if cardState == .failed {
                status = .failed
            } else if cardState == .done {
                status = .done
            } else {
                status = .running
            }
            rows.append(
                WorkingStep(
                    id: "active-\(index)-\(stepName)",
                    kind: stepKind(for: stepName),
                    label: stepName,
                    status: status
                )
            )
        }

        if rows.isEmpty && cardState != .done {
            rows.append(
                WorkingStep(
                    id: "default-thinking",
                    kind: .thinking,
                    label: WorkingStage.thinking.defaultStepLabelKo,
                    status: cardState == .stopped ? .skipped : .running
                )
            )
        }

        return rows
    }

    private static func resolveNote(
        sessionState: AgUiSessionState,
        cardState: WorkingCardState,
        silenceSeconds: Double
    ) -> WorkingNote? {
        switch cardState {
        case .late:
            return .lateSilence(seconds: max(20, Int(silenceSeconds.rounded(.down))))
        case .stopped:
            return .stoppedRepositoryIntact
        case .failed:
            if let error = sessionState.lastRunError, !error.isEmpty {
                return WorkingNote(
                    kind: .bad,
                    emphasis: "명령이 실패했습니다.",
                    body: error
                )
            }
            return .commandFailed
        case .running, .waiting, .done:
            return nil
        }
    }

    private static func buildDetails(
        sessionState: AgUiSessionState,
        elapsedSeconds: Double
    ) -> WorkingDetailPayload? {
        let commands = sessionState.toolCalls.compactMap { tool -> String? in
            let args = tool.argumentsBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
            if !args.isEmpty { return "\(tool.name) \(args)" }
            return tool.name
        }
        let fullCommand = commands.isEmpty ? nil : commands.joined(separator: "\n")
        let files = sessionState.toolCalls.compactMap { tool -> WorkingReadFile? in
            guard stepKind(for: tool.name) == .file else { return nil }
            let path = tool.argumentsBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !path.isEmpty else { return nil }
            return WorkingReadFile(id: tool.id, path: path, lineCount: max(1, tool.resultContent?.split(separator: "\n").count ?? 1))
        }
        let payload = WorkingDetailPayload(
            fullCommand: fullCommand,
            readFiles: files,
            timeBreakdown: elapsedSeconds > 0 && !sessionState.isRunning
                ? WorkingTimeBreakdown(
                    thinkingSeconds: elapsedSeconds * 0.25,
                    commandSeconds: elapsedSeconds * 0.35,
                    writingSeconds: elapsedSeconds * 0.40
                )
                : nil
        )
        return payload.isEmpty ? nil : payload
    }

    private static func stepKind(for rawName: String) -> WorkingStepKind {
        let lower = rawName.lowercased()
        if lower.contains("read") || lower.contains("file") || lower.contains("파일") || lower.contains("읽") {
            return .file
        }
        if lower.contains("write") || lower.contains("draft") || lower.contains("초안") || lower.contains("쓰") {
            return .writing
        }
        if lower.contains("think") || lower.contains("plan") || lower.contains("고르") || lower.contains("생각") {
            return .thinking
        }
        return .command
    }

    private static func toolStepLabel(name: String, kind: WorkingStepKind, status: WorkingStepStatus) -> String {
        switch (kind, status) {
        case (.file, .done): return "파일 읽음"
        case (.file, .running): return "파일 읽는 중"
        case (.command, .done): return "\(name) 실행함"
        case (.command, .failed): return "\(name) 실패"
        case (.command, .running), (.command, .skipped): return "\(name) 실행 중"
        default: return name
        }
    }
}

/// App-authored inline QA draft or result card inside a bot thread (`m-qabot` & `m-qabotres`).
public struct BotThreadQaCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let request: QaRequest
    private let canMutate: Bool
    private let isSubmitting: Bool
    private let onApprove: (() -> Void)?
    private let onDiscard: (() -> Void)?
    private let onRerunPlatform: ((QaPlatform) -> Void)?
    private let onOpenDetail: ((QaPlatform?) -> Void)?

    public init(
        request: QaRequest,
        canMutate: Bool,
        isSubmitting: Bool = false,
        onApprove: (() -> Void)? = nil,
        onDiscard: (() -> Void)? = nil,
        onRerunPlatform: ((QaPlatform) -> Void)? = nil,
        onOpenDetail: ((QaPlatform?) -> Void)? = nil
    ) {
        self.request = request
        self.canMutate = canMutate
        self.isSubmitting = isSubmitting
        self.onApprove = onApprove
        self.onDiscard = onDiscard
        self.onRerunPlatform = onRerunPlatform
        self.onOpenDetail = onOpenDetail
    }

    public static let appSourceBadgeText = "Nara가 만든 카드"

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)

        VStack(alignment: .leading, spacing: 0) {
            if request.state != .draft, let approvedBy = request.approvedBy, !approvedBy.isEmpty {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "checkmark")
                        .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                    Text("\(UserFacingCopy.actorLabelKo(approvedBy)) 승인함 · \(request.shortPayloadSha)")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                }
                .padding(.bottom, AgentFlowSpace.u1_5)
            }

            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "checkmark.shield")
                        .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                        .foregroundStyle(palette.fg2)
                    Text(Self.appSourceBadgeText)
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .foregroundStyle(palette.fg2)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowLegacySpace.v9)
                .background(palette.s2)

                Rectangle().fill(palette.line).frame(height: 1)

                if request.state == .draft {
                    draftBody(palette: palette)
                } else {
                    resultBody(palette: palette)
                }
            }
            .clipShape(shape)
            .background(shape.fill(palette.s1))
            .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.xl, color: palette.hl))
            .overlay(shape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
        }
    }

    private var draftFacts: [AuthorityFact] {
        request.approvalFacts(participantsLabel: "참여 봇").map { AuthorityFact(label: $0.label, value: $0.value) }
    }

    @ViewBuilder
    private func draftBody(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("모바일 QA 요청 · 초안")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                KindTag(request.isDiscarded ? "버려짐" : "승인 대기")
            }

            AuthoritySummaryCard(
                summary: AuthoritySummary(
                    title: "승인하면 이 해시가 고정됩니다",
                    runId: request.afRun,
                    sha256: request.shortPayloadSha,
                    facts: draftFacts
                )
            )

            if canMutate && !request.isDiscarded {
                VStack(spacing: AgentFlowSpace.u2) {
                    if let onApprove {
                        Button(isSubmitting ? "승인 요청 중…" : "승인하고 실행", action: onApprove)
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .disabled(isSubmitting)
                            .accessibilityIdentifier("bot-qa-approve-\(request.requestId)")
                    }
                    if let onDiscard {
                        Button("초안 버리기", action: onDiscard)
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(isSubmitting)
                            .accessibilityIdentifier("bot-qa-discard-\(request.requestId)")
                    }
                }
            } else if !canMutate && !request.isDiscarded {
                Text("읽기 전용 프로필에서는 승인·버리기 버튼이 표시되지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }

            Text("봇이 고른 것은 플랫폼뿐입니다. 커밋과 suite는 앱이 채웠습니다.")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
        }
        .padding(AgentFlowSpace.u3)
    }

    @ViewBuilder
    private func resultBody(palette: AgentFlowPalette) -> some View {
        let verdict = request.overallVerdict
        let latestAttempts = request.requiredPlatforms.compactMap { request.latestAttempt(for: $0) }
        let blockedStep = latestAttempts.compactMap { $0.result?.failedStep }.first(where: { !$0.isEmpty })
        let blockedCode = latestAttempts.compactMap(\.effectiveReasonCode).first(where: { !$0.isEmpty })
        let blockedLabel = QaBlockedReason.describe(code: blockedCode)?.titleKo
        let rerunPlatforms = request.requiredPlatforms.filter { platform in
            let status = request.latestAttempt(for: platform)?.effectiveStatus
            return status == .fail || status == .blocked
        }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                QaVerdictBadge(status: verdict)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(request.isDiscarded ? "모바일 QA 초안 버려짐" : "모바일 QA \(verdict.labelKo)")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("\(request.requestId) · \(request.shortCommitSha) · \(request.suiteId)")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg4)
                }
                Spacer(minLength: 0)
            }

            if let participants = request.participants, !participants.isEmpty {
                Text("참여 봇 · \(participants.joined(separator: ", "))")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            }

            VStack(spacing: AgentFlowSpace.u1_5) {
                ForEach(request.requiredPlatforms, id: \.self) { platform in
                    let attempt = request.latestAttempt(for: platform)
                    let total = attempt?.result?.requiredTestIds.count ?? 0
                    let passed = attempt?.result?.tests.filter { $0.status == .pass }.count ?? 0
                    let countLabel = attempt?.effectiveStatus == .unknown || attempt?.effectiveStatus == .queued
                        ? "— / \(total)"
                        : "\(passed) / \(total)"
                    HStack(spacing: AgentFlowSpace.u2) {
                        Image(systemName: platform.symbolName)
                            .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                        Text(platform.displayName)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(platform.deviceCatalogLabel)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg4)
                        Spacer(minLength: 0)
                        Text(countLabel)
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                        QaVerdictBadge(status: attempt?.effectiveStatus ?? .queued)
                    }
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .padding(.vertical, AgentFlowLegacySpace.v7)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                }
            }

            if let blockedStep {
                Text("막힌 단계 — \(blockedStep)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
            }
            if let blockedLabel, let blockedCode {
                Text("사유 — \(blockedLabel) (\(blockedCode))")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.refusal)
            }

            if !request.isDiscarded {
                VStack(spacing: AgentFlowSpace.u2) {
                    if let onOpenDetail {
                        Button("QA 결과 열기") {
                            onOpenDetail(request.requiredPlatforms.first)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("bot-qa-open-detail-\(request.requestId)")
                    }
                    if canMutate, let onRerunPlatform {
                        ForEach(rerunPlatforms, id: \.self) { platform in
                            Button("\(platform.displayName) 다시 실행") {
                                onRerunPlatform(platform)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(isSubmitting)
                            .accessibilityIdentifier("bot-qa-rerun-\(request.requestId)-\(platform.rawValue)")
                        }
                    }
                }
            }

            Text("통과해도 머지·완료는 승인되지 않습니다")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
        }
        .padding(AgentFlowSpace.u3)
    }
}

/// Compact 1-line restart recovery card shown when interrupted sessions exist (`O2`).
public struct ResumableSessionsBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    private let sessions: [ResumableSessionSummary]
    private let busySessionIds: Set<String>
    private let notice: String?
    private let error: String?
    private let canResume: Bool
    private let onResume: (String) -> Void
    private let onDismissNotice: (() -> Void)?

    public init(
        sessions: [ResumableSessionSummary],
        busySessionIds: Set<String> = [],
        notice: String? = nil,
        error: String? = nil,
        canResume: Bool,
        onResume: @escaping (String) -> Void,
        onDismissNotice: (() -> Void)? = nil
    ) {
        self.sessions = sessions
        self.busySessionIds = busySessionIds
        self.notice = notice
        self.error = error
        self.canResume = canResume
        self.onResume = onResume
        self.onDismissNotice = onDismissNotice
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let error {
                RefusalNoticeBanner(title: "세션 복구 실패", detail: error, onDismiss: onDismissNotice)
            }
            if let notice {
                InlineNotice(tone: .done, icon: "arrow.triangle.2.circlepath", title: "복구 요청 접수", detail: notice)
            }
            ForEach(sessions) { session in
                let busy = busySessionIds.contains(session.id)
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "arrow.clockwise.circle")
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                        .foregroundStyle(palette.needs)
                    Text(session.displayTitleKo)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    KindTag(session.statusLabelKo)
                    Spacer(minLength: 0)
                    if canResume {
                        Button(busy ? "재개 중…" : "이어서 실행") {
                            onResume(session.id)
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.actionInk)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.action))
                        .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
                        .disabled(busy)
                        .opacity(busy ? 0.5 : 1.0)
                        .accessibilityIdentifier("resumable-session-resume-\(session.id)")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowSpace.u2)
                .agentFlowCard()
            }
        }
        .accessibilityIdentifier("resumable-sessions-banner")
    }
}

/// Pre-send MCP server status tray shown before the first turn (`GET /api/mcp/preview`, `O3`).
public struct PreSendMcpPreviewCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let servers: [McpPreviewServer]
    private let error: String?

    public init(servers: [McpPreviewServer], error: String? = nil) {
        self.servers = servers
        self.error = error
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let error {
                RefusalNoticeBanner(title: "MCP 미리보기를 불러오지 못했습니다", detail: error)
            }
            if !servers.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("전송 전 MCP 미리보기")
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .foregroundStyle(palette.fg3)
                    ForEach(servers) { server in
                        let tint = palette.color(for: server.status.tone)
                        let textColor = palette.badgeTextColor(for: server.status.tone, isDark: isDark)
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(server.name)
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .lineLimit(1)
                            Text(server.transport)
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg4)
                            Spacer(minLength: 0)
                            Text(server.status.labelKo)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(textColor)
                                .padding(.horizontal, AgentFlowSpace.u2)
                                .padding(.vertical, AgentFlowSpace.u0_5)
                                .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                                .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.30), lineWidth: AgentFlowBorder.hairline))
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
        }
        .accessibilityIdentifier("pre-send-mcp-preview-card")
    }
}
