import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

private struct RecommendedRoomPresetItem: Identifiable {
    let id: String
    let title: String
    let mode: RoomMode
}

private let recommendedRoomPresets: [RecommendedRoomPresetItem] = [
    RecommendedRoomPresetItem(id: "idea-to-mvp", title: "아이템 발굴 → PRD → 심플 앱/웹 빌드", mode: .pipeline),
    RecommendedRoomPresetItem(id: "prd-review", title: "아이디어 → PRD → 구현 리뷰 파이프라인", mode: .pipeline),
    RecommendedRoomPresetItem(id: "new-biz", title: "신사업·기능 검증 파이프라인", mode: .pipeline),
    RecommendedRoomPresetItem(id: "launch-gonogo", title: "런칭 전 최종 점검실 (Go / No-Go)", mode: .standup),
]

private func isRoomEligibleBot(_ bot: BotSummary) -> Bool {
    let slug = bot.slug.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    let role = bot.role.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    let isScheduleOnly = ["scheduler", "schedule", "cron"].contains(slug)
        || slug.hasPrefix("schedule-")
        || slug.hasPrefix("scheduler-")
        || slug.hasPrefix("routine-")
        || slug.hasPrefix("cron-")
        || slug.hasPrefix("daily-watch")
        || slug.hasPrefix("repo-watch")
        || slug.hasPrefix("competitor-watch")
        || ["schedule_only", "routine_only"].contains(role)
        || role.contains("스케줄 전용")
        || role.contains("예약 실행 전용")
        || role.contains("자동 감시 전용")
    return !isScheduleOnly
}

extension ConnectionState {
    var roomActionScope: MobileScope? { requiresRepair ? nil : activeProfile?.scope }
}

struct RoomBotDisplay {
    let state: BotCharacterState
    let isSpeaking: Bool

    init(id: String, bot: BotSummary?, room: RoomSummary?, estopActive: Bool) {
        let member = room?.memberDetails.first { $0.botId == id }
        let rawStates = [member?.state, bot?.serverState].compactMap {
            $0?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        let stopped = estopActive || bot?.state == .estopped || rawStates.contains("estopped")
        let paused = bot?.state == .paused || bot?.cardState == .paused ||
            rawStates.contains { ["paused", "archived", "disabled"].contains($0) }
        isSpeaking = !stopped && !paused && room?.isActive == true && room?.turnOwner == id
        if stopped {
            state = .estopped
        } else if paused {
            state = .paused
        } else if isSpeaking {
            state = .working
        } else {
            state = bot?.state ?? .idle
        }
    }
}

/// Modal sheet for creating a multi-bot group room with at least two selected bots.
public struct CreateRoomSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    private let bots: [BotSummary]
    private let isCreating: Bool
    private let estopActive: Bool
    private let scope: MobileScope?
    private let errorMessage: String?
    private let onCreate: (String, String, [String], String?) -> Void

    @State private var name = ""
    @State private var selectedMode: RoomMode = .coordinator
    @State private var selectedBotIds: [String] = []
    @State private var starterPrompt = ""

    public init(
        bots: [BotSummary],
        isCreating: Bool,
        errorMessage: String?,
        estopActive: Bool,
        scope: MobileScope?,
        onCreate: @escaping (String, String, [String], String?) -> Void
    ) {
        self.bots = bots.filter(isRoomEligibleBot)
        self.isCreating = isCreating
        self.estopActive = estopActive
        self.scope = scope
        self.errorMessage = errorMessage
        self.onCreate = onCreate
    }

    private var canSubmit: Bool {
        MobileBotActionGate.canMutateRoom(scope: scope, estopActive: estopActive)
            && !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && selectedBotIds.count >= 2
            && !isCreating
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            Capsule(style: .continuous)
                .fill(palette.line2)
                .frame(width: AgentFlowSpace.u7, height: AgentFlowSpace.u1)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityHidden(true)
            NaraHead(
                title: UserFacingCopy.createRoomTitle,
                actions: [
                    NaraHeadAction(
                        id: "create-room-close",
                        systemImage: "xmark",
                        label: NaraCopy.closeAction,
                        action: { dismiss() }
                    )
                ]
            )
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let errorMessage {
                        NaraNote(message: "그룹 대화를 만들지 못했어요", reason: errorMessage, tone: .failed)
                    }

                    Text("추천 그룹")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(recommendedRoomPresets) { preset in
                                FilterChip(
                                    title: preset.title,
                                    isSelected: name.trimmingCharacters(in: .whitespacesAndNewlines) == preset.title
                                ) {
                                    name = preset.title
                                    selectedMode = preset.mode
                                    if selectedBotIds.count < 2 {
                                        selectedBotIds = Array(bots.prefix(4).map(\.id))
                                    }
                                }
                            }
                        }
                    }

                    Text("그룹 이름")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    TextField("예: 릴리스 점검 그룹", text: $name)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                        .accessibilityIdentifier("create-room-name-field")

                    Text("진행 방식")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach([RoomMode.coordinator, .pipeline, .standup], id: \.rawValue) { mode in
                            FilterChip(
                                title: mode.labelKo,
                                isSelected: selectedMode == mode
                            ) {
                                selectedMode = mode
                            }
                        }
                    }

                    Text("참여 봇 (2명 이상 선택 · 현재 \(selectedBotIds.count)명)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    if bots.count < 2 {
                        NaraNote(
                            message: "봇이 2명 이상 필요해요",
                            reason: "현재 등록된 봇이 \(bots.count)명입니다. Nara에서 봇을 추가한 뒤 그룹 대화를 만들 수 있어요.",
                            tone: .neutral
                        )
                    } else {
                        VStack(spacing: AgentFlowSpace.u1) {
                            ForEach(bots) { bot in
                                let isSelected = selectedBotIds.contains(bot.id)
                                let display = RoomBotDisplay(id: bot.id, bot: bot, room: nil, estopActive: estopActive)
                                NaraRow(
                                    title: bot.displayName,
                                    subtitle: "\(display.state.localizedLabelKo) · \(UserFacingCopy.botRoleLabelKo(bot.role))",
                                    trailingText: isSelected ? "선택됨" : nil,
                                    state: isSelected ? .selected : .normal,
                                    action: { toggleSelection(bot.id) }
                                ) {
                                    NaraRemoteBotFace(
                                        url: bot.avatarURL,
                                        seed: bot.id,
                                        preset: bot.resolvedAvatarPreset,
                                        state: display.state,
                                        size: AgentFlowComponentSize.avatarMd,
                                        groundColor: .clear
                                    )
                                }
                                .accessibilityAddTraits(isSelected ? .isSelected : [])
                                .accessibilityIdentifier("create-room-bot-\(bot.id)")
                            }
                        }
                    }

                    Text("시작 안내 (선택)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    TextField("그룹에서 다룰 주제나 목표", text: $starterPrompt)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowSpace.u4)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            VStack(spacing: 0) {
                Divider().overlay(palette.line)
                Button {
                    guard canSubmit else { return }
                    let prompt = starterPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
                    onCreate(
                        name.trimmingCharacters(in: .whitespacesAndNewlines),
                        selectedMode.rawValue,
                        selectedBotIds,
                        prompt.isEmpty ? nil : prompt
                    )
                } label: {
                    Text(isCreating ? "만드는 중…" : "그룹 대화 만들기")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(!canSubmit)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
                .accessibilityIdentifier("create-room-submit")
            }
            .background(palette.sheetBg)
        }
        .background(palette.sheetBg.ignoresSafeArea())
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.hidden)
    }

    private func toggleSelection(_ botId: String) {
        if let idx = selectedBotIds.firstIndex(of: botId) {
            selectedBotIds.remove(at: idx)
        } else {
            selectedBotIds.append(botId)
        }
    }
}

/// Modal sheet for editing room name, orchestration mode, and member bots (`PATCH /api/bots/rooms/:id`).
public struct EditRoomMembersSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    private let room: RoomSummary
    private let allBots: [BotSummary]
    private let isUpdating: Bool
    private let liveRoom: RoomSummary
    private let saveRevision: Int?
    private let refreshingMembers: Bool
    private let estopActive: Bool
    private let scope: MobileScope?
    private let errorMessage: String?
    private let onSave: (String?, [String], String?, Int) -> Void

    @State private var name: String
    @State private var selectedBotIds: [String]
    @State private var selectedMode: RoomMode
    @State private var finishingSave = false
    @State private var preservedMemberIds: Set<String>
    @State private var submittedDraft: Draft?
    @State private var openingSaveRevision: Int?

    private struct Draft: Equatable {
        let name: String
        let members: [String]
        let mode: RoomMode
    }

    private var currentDraft: Draft {
        Draft(name: name, members: selectedBotIds, mode: selectedMode)
    }

    nonisolated static func changedSinceOpening(_ original: RoomSummary, live: RoomSummary) -> Bool {
        !live.matchesMemberEdit(original)
    }

    private var needsRefresh: Bool {
        refreshingMembers || Self.changedSinceOpening(room, live: liveRoom)
    }

    nonisolated public static func initialMemberIds(for room: RoomSummary) -> [String] {
        room.editableMemberIds
    }

    nonisolated public static func selectableBots(
        from allBots: [BotSummary],
        preservingMemberIds: Set<String>
    ) -> [BotSummary] {
        allBots.filter { preservingMemberIds.contains($0.id) || isRoomEligibleBot($0) }
    }

    public init(
        room: RoomSummary,
        allBots: [BotSummary],
        isUpdating: Bool,
        errorMessage: String? = nil,
        liveRoom: RoomSummary? = nil,
        saveRevision: Int? = nil,
        refreshingMembers: Bool = false,
        estopActive: Bool,
        scope: MobileScope?,
        onSave: @escaping (String?, [String], String?, Int) -> Void
    ) {
        self.room = room
        self.allBots = allBots
        self.isUpdating = isUpdating
        self.liveRoom = liveRoom.flatMap { $0.id == room.id ? $0 : nil } ?? room
        self.estopActive = estopActive
        self.scope = scope
        self.errorMessage = errorMessage
        self.onSave = onSave
        let initialMembers = Self.initialMemberIds(for: room)
        self._name = State(initialValue: room.name)
        self._selectedBotIds = State(initialValue: initialMembers)
        self._selectedMode = State(initialValue: room.roomMode)
        self.saveRevision = saveRevision
        self._openingSaveRevision = State(initialValue: saveRevision)
        self.refreshingMembers = refreshingMembers
        self._preservedMemberIds = State(initialValue: Set(initialMembers))
    }

    public init(
        room: RoomSummary,
        allBots: [BotSummary],
        isUpdating: Bool,
        errorMessage: String? = nil,
        estopActive: Bool,
        scope: MobileScope?,
        onSave: @escaping (String?, [String], String?) -> Void
    ) {
        self.init(
            room: room,
            allBots: allBots,
            isUpdating: isUpdating,
            errorMessage: errorMessage,
            estopActive: estopActive,
            scope: scope,
            onSave: { name, botIds, mode, _ in
                onSave(name, botIds, mode)
            }
        )
    }

    private var canSave: Bool {
        MobileBotActionGate.canMutateRoom(scope: scope, estopActive: estopActive)
            && !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && selectedBotIds.count >= 2
            && !isUpdating && !finishingSave && !needsRefresh
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            Capsule(style: .continuous)
                .fill(palette.line2)
                .frame(width: AgentFlowSpace.u7, height: AgentFlowSpace.u1)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityHidden(true)
            NaraHead(
                title: UserFacingCopy.editRoomMembersTitle,
                actions: [
                    NaraHeadAction(
                        id: "edit-room-members-close",
                        systemImage: "xmark",
                        label: NaraCopy.closeAction,
                        action: { dismiss() }
                    )
                ]
            )
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if !isUpdating && !finishingSave && submittedDraft == nil && needsRefresh {
                        RefusalNoticeBanner(
                            title: "편집 중 그룹 대화가 바뀌었어요",
                            detail: "입력한 내용은 이 창에 남아 있어요. 필요한 내용을 복사한 뒤 닫고 다시 열어 최신 내용을 확인해 주세요."
                        )
                    } else if let errorMessage, saveRevision == nil || saveRevision != openingSaveRevision {
                        RefusalNoticeBanner(title: "그룹 대화를 저장하지 못했어요", detail: errorMessage)
                    }
                    Text("그룹 이름")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    TextField("그룹 이름", text: $name)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))

                    Text("진행 방식")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach([RoomMode.coordinator, .pipeline, .standup], id: \.rawValue) { mode in
                            FilterChip(
                                title: mode.labelKo,
                                isSelected: selectedMode == mode
                            ) {
                                selectedMode = mode
                            }
                        }
                    }

                    Text("구성원 선택 (2명 이상 · 현재 \(selectedBotIds.count)명)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    let displayedBots = Self.selectableBots(
                        from: allBots,
                        preservingMemberIds: preservedMemberIds
                    )
                    VStack(spacing: AgentFlowSpace.u1) {
                        ForEach(displayedBots) { bot in
                            let isSelected = selectedBotIds.contains(bot.id)
                            let display = RoomBotDisplay(id: bot.id, bot: bot, room: liveRoom, estopActive: estopActive)
                            NaraRow(
                                title: bot.displayName,
                                subtitle: "\(display.state.localizedLabelKo) · \(UserFacingCopy.botRoleLabelKo(bot.role))",
                                trailingText: isSelected ? "선택됨" : nil,
                                state: isSelected ? .selected : .normal,
                                action: { toggleSelection(bot.id) }
                            ) {
                                NaraRemoteBotFace(
                                    url: bot.avatarURL,
                                    seed: bot.id,
                                    preset: bot.resolvedAvatarPreset,
                                    state: display.state,
                                    size: AgentFlowComponentSize.avatarMd,
                                    groundColor: .clear
                                )
                            }
                            .accessibilityAddTraits(isSelected ? .isSelected : [])
                            .accessibilityIdentifier("edit-room-member-\(bot.id)")
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowSpace.u4)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            VStack(spacing: 0) {
                Divider().overlay(palette.line)
                Button {
                    guard canSave else { return }
                    submittedDraft = currentDraft
                    onSave(
                        name.trimmingCharacters(in: .whitespacesAndNewlines),
                        selectedBotIds,
                        selectedMode.rawValue,
                        room.turnSeq
                    )
                } label: {
                    Text(isUpdating ? "저장 중…" : "구성원 저장")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(!canSave)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
                .accessibilityIdentifier("edit-room-members-save")
            }
            .background(palette.sheetBg)
        }
        .background(palette.sheetBg.ignoresSafeArea())
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .onChange(of: saveRevision) { _, _ in
            finishSubmittedEdit()
        }
        .onChange(of: isUpdating) { wasUpdating, nowUpdating in
            if saveRevision == nil && wasUpdating && !nowUpdating { finishSubmittedEdit() }
        }
        .presentationDragIndicator(.hidden)
    }

    private func finishSubmittedEdit() {
        guard let submitted = submittedDraft else { return }
        submittedDraft = nil
        if errorMessage == nil && submitted == currentDraft {
            finishingSave = true
            dismiss()
        }
    }

    private func toggleSelection(_ botId: String) {
        if let idx = selectedBotIds.firstIndex(of: botId) {
            selectedBotIds.remove(at: idx)
        } else {
            selectedBotIds.append(botId)
        }
    }
}

/// Multi-bot group room detail screen with live WebSocket events, per-bot provider/model badges,
/// `@bot` mention composer, follow-up messaging after `COMPLETED`, member editing, and stop control.
public struct RoomDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.providerDirectory) private var providers
    @Environment(\.naraMotionPausedAt) private var linkPausedAt
    private let roomId: String
    private let initialRoomName: String
    private let store: RoomDetailStore
    private let allBots: [BotSummary]
    private let realtimeClient: any RoomRealtimeClient
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let requiresRepair: Bool
    private let pairedGeneration: UInt64
    private let onOpenBotHandoff: ((RoomBotHandoff) -> Void)?
    private let onOpenConnection: (() -> Void)?
    private let materialAccess: ComposerMaterialAccess?

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dismiss) private var dismiss
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @State private var memberSheetRequest: UUID?
    @State private var memberNoticeHeight = AgentFlowComponentSize.controlMd
    @State private var choosingMaterial = false
    @State private var scrollToEnd = ScrollToEndTracker()
    @State private var isReconnecting = false
    private struct PendingSentRoomQuote: Equatable {
        let id: String
        let quote: String
        let combined: String
        let originalDraft: String
    }

    @State private var composerQuotesByRoomId: [String: String] = [:]
    @State private var pendingSentRoomQuotesByRoomId: [String: PendingSentRoomQuote] = [:]
    @State private var activeRoomSelectionByMessageId: [String: String] = [:]
    @State private var keyboardRoomMenuMessageId: String?
    @State private var messageToast = NaraMessageToastState()
    @State private var turnRailBodySize: CGSize = .zero
    @FocusState private var composerFocused: Bool

    public init(
        roomId: String,
        initialRoomName: String,
        store: RoomDetailStore,
        allBots: [BotSummary],
        realtimeClient: any RoomRealtimeClient,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        requiresRepair: Bool = false,
        pairedGeneration: UInt64 = 0,
        onOpenBotHandoff: ((RoomBotHandoff) -> Void)? = nil,
        onOpenConnection: (() -> Void)? = nil,
        materialAccess: ComposerMaterialAccess? = nil
    ) {
        self.materialAccess = materialAccess
        self.roomId = roomId
        self.initialRoomName = initialRoomName
        self.store = store
        self.allBots = allBots
        self.realtimeClient = realtimeClient
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.requiresRepair = requiresRepair
        self.pairedGeneration = pairedGeneration
        self.onOpenBotHandoff = onOpenBotHandoff
        self.onOpenConnection = onOpenConnection
    }

    private var canMutate: Bool {
        MobileBotActionGate.canMutateRoom(scope: sessionScope, estopActive: estopActive)
    }

    private var botById: [String: BotSummary] {
        Dictionary(allBots.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    }

    static func turnJumpRailItems(
        room: RoomSummary?,
        roomId: String,
        botById: [String: BotSummary]
    ) -> [TurnJumpRailItem] {
        guard let currentRoom = room, currentRoom.id == roomId else {
            return []
        }
        return TurnJumpRailItem.fromRoomMessages(currentRoom.messages) { message in
            let id = message.senderBotId ?? "bot"
            let detail = currentRoom.memberDetails.first { $0.botId == id }
            return detail?.displayName ?? botById[id]?.displayName ?? id
        }
    }

    nonisolated static func canReplyToMessage(
        _ message: RoomMessage,
        in room: RoomSummary,
        botById: [String: BotSummary],
        canMutate: Bool
    ) -> Bool {
        guard canMutate, room.canSendMessage, message.senderRole == .assistant else {
            return false
        }
        guard let replyBotId = message.senderBotId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !replyBotId.isEmpty,
              room.isActiveMemberBot(replyBotId) else {
            return false
        }
        if let summary = botById[replyBotId], summary.state == .paused || summary.state == .estopped {
            return false
        }
        return true
    }

    private func activeReplyCandidates(for room: RoomSummary?, from candidates: [RoomMentionParser.MentionCandidate]) -> [RoomMentionParser.MentionCandidate] {
        guard let room else { return candidates }
        return candidates.filter { candidate in
            guard room.isActiveMemberBot(candidate.botId) else { return false }
            if let summary = botById[candidate.botId], summary.state == .paused || summary.state == .estopped {
                return false
            }
            return true
        }
    }

    private func memberCandidates(for room: RoomSummary?) -> [RoomMentionParser.MentionCandidate] {
        guard let room else { return [] }
        let memberIds = room.members.isEmpty ? room.memberDetails.map(\.botId) : room.members
        let detailById = Dictionary(uniqueKeysWithValues: room.memberDetails.map { ($0.botId, $0) })
        return memberIds.map { botId in
            let bot = botById[botId]
            let detail = detailById[botId]
            let slug = detail?.slug ?? bot?.slug ?? botId
            let displayName = detail?.displayName ?? bot?.displayName ?? botId
            return RoomMentionParser.MentionCandidate(botId: botId, slug: slug, displayName: displayName)
        }
    }

    private func presentMemberEditor() {
        guard memberSheetRequest == nil, store.state.room?.id == roomId, canMutate, !requiresRepair else { return }
        guard sheetCoordinator?.presentSheet(id: "room-edit-members-\(roomId)") ?? true else { return }
        readMembers()
    }

    private func readMembers() {
        guard canMutate, !requiresRepair, store.state.room?.id == roomId else { return }
        let request = UUID()
        memberSheetRequest = request
        store.send(.readMembers(roomId: roomId, request: request))
    }

    private func closeMemberEditor() {
        guard let request = memberSheetRequest else { return }
        memberSheetRequest = nil
        store.send(.closeMembers(request: request))
    }

    @ViewBuilder private var memberEditor: some View {
        let state = store.state
        if let read = state.memberRead, read.id == memberSheetRequest {
            if let draft = read.source {
                EditRoomMembersSheetView(
                    room: draft,
                    allBots: allBots,
                    isUpdating: state.isUpdatingMembers,
                    errorMessage: state.memberSaveError,
                    liveRoom: state.room,
                    saveRevision: state.memberSaveRevision,
                    refreshingMembers: read.changed || state.needsMemberRefresh || state.room?.id != draft.id,
                    estopActive: estopActive,
                    scope: requiresRepair ? nil : sessionScope
                ) { name, botIds, mode, _ in
                    guard canMutate, !requiresRepair else { return }
                    store.send(.updateMembers(name: name, botIds: botIds, mode: mode, request: read.id))
                }
                .id(read.id)
            } else {
                NaraSheet(title: UserFacingCopy.editRoomMembersTitle, onClose: closeMemberEditor) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        Text(read.failed ? "멤버를 불러오지 못했어요." : "최신 멤버를 확인하고 있어요.")
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if read.failed {
                            Button(action: readMembers) {
                                Text(NaraCopy.retryAction)
                                    .frame(minWidth: AgentFlowComponentSize.controlLg, minHeight: AgentFlowComponentSize.controlLg)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(!canMutate || requiresRepair)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                        }
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                        memberNoticeHeight = max(height, AgentFlowComponentSize.controlMd)
                    }
                }
                .presentationDetents([.height(AgentFlowLayout.phoneHeaderHeight + AgentFlowSpace.u3 + memberNoticeHeight + AgentFlowSpace.u4)])
            }
        }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let room = state.room
        let candidates = memberCandidates(for: room)
        let memberSubtitle = Self.memberSubtitle(
            for: room,
            resolvedNames: room.map { currentRoom in
                resolvedMemberDetails(for: currentRoom).map { member in
                    member.displayName ?? botById[member.botId]?.displayName ?? member.botId
                }
            } ?? []
        )

        VStack(spacing: 0) {
            #if os(iOS)
            AgentFlowMobileHeader(
                title: room?.name ?? initialRoomName,
                subtitle: memberSubtitle,
                subtitleIdentifier: "room-member-subtitle"
            ) {
                AgentFlowCircleIconButton(
                    systemName: "arrow.left",
                    accessibilityLabel: "뒤로",
                    accessibilityIdentifier: "room-back-button"
                ) {
                    dismiss()
                }
            } trailing: {
                if let onOpenConnection {
                    AgentFlowCircleIconButton(
                        systemName: "laptopcomputer",
                        accessibilityLabel: "기기 연결",
                        accessibilityIdentifier: "room-connection-button",
                        action: onOpenConnection
                    )
                } else if canMutate, room != nil {
                    AgentFlowCircleIconButton(
                        systemName: "person.2",
                        accessibilityLabel: UserFacingCopy.editRoomMembersTitle,
                        accessibilityIdentifier: "room-edit-members-button"
                    ) {
                        presentMemberEditor()
                    }
                } else {
                    Color.clear.frame(width: 44, height: 44)
                }
            }
            #endif

            if let error = state.errorMessage, !Self.isOfflineConnectionError(error) {
                RefusalNoticeBanner(title: "그룹 대화 오류", detail: error)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.top, AgentFlowSpace.u2)
                    .accessibilityIdentifier("room-error-banner")
            }

            ScrollViewReader { proxy in
            ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {

                if let room {
                    let isIdleStarterRoom = room.messages.isEmpty
                        && !room.isActive
                        && !room.isHalted
                        && state.liveProgress == nil
                        && room.activeChainTokensUsed == 0
                        && room.ownerCards.isEmpty
                        && state.pendingCommitHandoff == nil
                        && (state.commitStatusBanner?.isEmpty ?? true)
                        && (room.starterPrompt?.isEmpty ?? true)
                    if !isIdleStarterRoom {
                        roomHeaderCard(room, palette: palette)
                        if let progress = room.replyProgress {
                            Text(progress.label)
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg2)
                        }
                    }

                    let now = Date()
                    let hasActiveHaltedCard = room.ownerCards.contains {
                        ($0.kind == .haltedLoop || $0.kind == .haltedBudget) && $0.isActionable(at: now)
                    }
                    if room.isHalted {
                        let haltDetail = UserFacingCopy.roomHaltReasonLabelKo(room.haltReason)
                            ?? UserFacingCopy.roomStateLabelKo(room.state, haltReason: room.haltReason)
                        let haltTitle: String = {
                            if room.isManualHalt { return "그룹 대화를 멈췄습니다" }
                            if room.isHaltedBudget { return "토큰 예산 한도로 중단되었습니다" }
                            return "그룹 대화가 중단되었습니다"
                        }()
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            InlineNotice(
                                tone: .needs,
                                icon: "exclamationmark.triangle",
                                title: haltTitle,
                                detail: haltDetail
                            )
                            .accessibilityIdentifier("room-halt-reason-banner")

                            if room.canResume && !hasActiveHaltedCard && canMutate && state.canStartDelivery {
                                Button {
                                    guard !state.isSending else { return }
                                    store.send(.resumeRoom(prompt: nil, now: Date()))
                                } label: {
                                    Text(state.isSending ? "재개하는 중…" : "다시 이어서 실행")
                                        .frame(maxWidth: .infinity)
                                }
                                .buttonStyle(AchromaticPrimaryButtonStyle())
                                .disabled(state.isSending || state.isLoading)
                                .accessibilityIdentifier("room-resume-button")
                            }
                        }
                    }

                    if let handoff = state.pendingCommitHandoff {
                        commitHandoffCard(handoff, palette: palette)
                            .accessibilityIdentifier("room-commit-handoff-card")
                            .hidesScrollToEndPill(id: "commit-handoff", while: true)
                    } else if let banner = state.commitStatusBanner, !banner.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            InlineNotice(
                                tone: .done,
                                icon: "checkmark.circle",
                                title: "작업 안내",
                                detail: banner
                            )
                            Button {
                                store.send(.dismissCommitStatusBanner)
                            } label: {
                                Text("닫기")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("room-commit-status-dismiss")
                        }
                        .accessibilityIdentifier("room-commit-status-banner")
                    }

                    if !room.ownerCards.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowLayout.decisionCardGap) {
                            ForEach(room.ownerCards) { card in
                                ownerCardView(card, room: room, palette: palette, now: now)
                                    .hidesScrollToEndPill(id: "owner-card-\(card.cardId)", while: card.isActionable(at: now))
                            }
                        }
                        .accessibilityIdentifier("room-owner-cards-section")
                    }

                    if let starterPrompt = room.starterPrompt, !starterPrompt.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text("시작 주제")
                                .font(AgentFlowFont.xxxs.weight(.bold))
                                .foregroundStyle(palette.fg4)
                            Text(starterPrompt)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                } else if state.errorMessage == nil {
                    ConversationLoadingSkeleton()
                }

                if let room {
                    if room.messages.isEmpty && state.liveProgress == nil {
                        let participantCount = max(resolvedMemberDetails(for: room).count, room.memberCount)
                        Text(Self.participantIntroCopy(memberCount: participantCount))
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .lineSpacing(AgentFlowSpace.u1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.top, AgentFlowSpace.u1)
                            .accessibilityIdentifier("room-participant-intro")
                    } else {
                        VStack(alignment: .leading, spacing: AgentFlowLayout.decisionCardGap) {
                            if state.hasMoreMessages {
                                OlderMessagesButton(
                                    isLoading: state.isLoadingOlderMessages,
                                    hasFailed: state.olderMessagesLoadFailed,
                                    onLoad: { store.send(.loadOlderMessages) }
                                )
                                .accessibilityIdentifier("room-load-older-messages-button")
                            }
                            ForEach(room.messages) { message in
                                messageCard(message, room: room, palette: palette)
                                    .id(message.messageId)
                                if let progress = room.replyProgress {
                                    ForEach(progress.pairs.filter { $0.originMessageId == message.messageId }, id: \.recipientId) { pair in
                                        let name = candidates.first { $0.botId == pair.recipientId }?.displayName ?? pair.recipientId
                                        Text(pair.label(name: name))
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg2)
                                    }
                                }
                                if let id = message.heldClientMessageId, let context = state.delivery,
                                   context.roomId == message.roomId, context.roomId == room.id,
                                   state.heldExecutions[id] != .accepted {
                                    HeldExecutionCard(
                                        status: state.heldExecutions[id],
                                        enabled: canMutate && state.canStartDelivery && !state.isLoading &&
                                            !Self.isOfflineConnectionError(state.errorMessage)
                                    ) { resume in
                                        store.send(.checkExecution(context, id, resume: resume))
                                    }
                                }
                            }
                        }
                    }
                }

                if state.isSending {
                    let uploadLabel = state.sendingAttachmentCount > 0
                        ? "파일 전송 중… (\(state.sendingAttachmentCount)개)"
                        : "메시지 전송 중…"
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView()
                        Text(uploadLabel)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
                if let progress = state.liveProgress {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        let elapsed = state.progressStartedAt.map { max(0, context.date.timeIntervalSince($0)) } ?? 0
                        let silence = state.lastProgressAt.map { max(0, context.date.timeIntervalSince($0)) } ?? 0
                        WorkingCardView(
                            model: roomWorkingCardModel(
                                progress: progress,
                                room: room,
                                elapsedSeconds: elapsed,
                                silenceSeconds: silence
                            ),
                            isInRoom: true,
                            onStop: canMutate && !state.isStopping
                                ? { store.send(.stopBot(botId: progress.botId)) }
                                : nil
                        )
                    }
                } else if let since = state.awaitingReplySince {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        if state.showsAwaitingReply(at: context.date) {
                            WorkingCardView(
                                model: RoomAwaitingReplyCard.model(
                                    roomId: roomId,
                                    elapsedSeconds: max(0, context.date.timeIntervalSince(since))
                                ),
                                isInRoom: true
                            )
                        }
                    }
                    .accessibilityIdentifier("room-awaiting-reply-card")
                    .task(id: since) {
                        let remaining = RoomDetailState.awaitingReplyTimeoutSeconds - Date().timeIntervalSince(since)
                        if remaining > 0 {
                            try? await Task.sleep(for: .seconds(remaining))
                        }
                        guard !Task.isCancelled else { return }
                        store.send(.awaitingReplyTimedOut(since: since))
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
            #if os(iOS)
            .background(ChatBottomAnchor(tracker: scrollToEnd))
            #endif
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            turnRailBodySize = size
        }
        #if os(macOS)
            .overlay(alignment: .leading) {
                let roomTurnItems = Self.turnJumpRailItems(
                    room: room,
                    roomId: roomId,
                    botById: botById
                )
                TurnJumpRail(
                    scope: .room(roomId),
                    items: roomTurnItems,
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
        .onChange(of: sessionScope == nil ? roomId : nil, initial: true) { _, revokedRoomId in
            guard let revokedRoomId else { return }
            TurnJumpBookmarkStore.shared.clear(scope: .room(revokedRoomId))
        }
        #endif
            .scrollToEndPill(scrollToEnd)
            .naraMessageToast(messageToast, bottomOffset: AgentFlowSpace.u2)
            .refreshable {
                store.send(.refresh)
            }
            .scrollDismissesKeyboard(.immediately)
            }
        }
        .onChange(of: roomId) { _, _ in
            activeRoomSelectionByMessageId.removeAll()
            keyboardRoomMenuMessageId = nil
        }
        .onChange(of: requiresRepair) { _, revoked in
            guard revoked else { return }
            composerQuotesByRoomId.removeAll()
            pendingSentRoomQuotesByRoomId.removeAll()
            activeRoomSelectionByMessageId.removeAll()
            keyboardRoomMenuMessageId = nil
        }
        .onChange(of: store.state.sendingRoomIds) { previousIds, nextIds in
            let finishedIds = previousIds.subtracting(nextIds)
            for finishedRoomId in finishedIds {
                guard let pending = pendingSentRoomQuotesByRoomId.removeValue(forKey: finishedRoomId) else {
                    continue
                }
                if finishedRoomId == roomId {
                    if store.state.pending != nil || store.state.pendingByRoomId[finishedRoomId] != nil {
                        composerQuotesByRoomId.removeValue(forKey: pending.id)
                    } else if store.state.errorMessage != nil {
                        let resolution = NaraMessageActionPolicy.reconcileQuotedSendFailure(
                            currentDraft: store.state.composerText,
                            originalDraft: pending.originalDraft,
                            combinedDraft: pending.combined,
                            quote: pending.quote
                        )
                        if resolution.draft != store.state.composerText {
                            store.send(.updateComposer(resolution.draft))
                        }
                        if resolution.shouldRestoreQuote {
                            composerQuotesByRoomId[pending.id] = pending.quote
                        } else {
                            composerQuotesByRoomId.removeValue(forKey: pending.id)
                        }
                    } else {
                        composerQuotesByRoomId.removeValue(forKey: pending.id)
                    }
                } else {
                    composerQuotesByRoomId.removeValue(forKey: pending.id)
                }
            }
        }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #else
        .navigationTitle(room?.name ?? initialRoomName)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: AgentFlowSpace.u0_5) {
                    Text(room?.name ?? initialRoomName)
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    if let memberSubtitle {
                        Text(memberSubtitle)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(1)
                            .accessibilityIdentifier("room-member-subtitle")
                    }
                }
            }
            if let onOpenConnection {
                ToolbarItem(placement: .primaryAction) {
                    Button(action: onOpenConnection) {
                        Image(systemName: "laptopcomputer")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(palette.fg)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Circle())
                    }
                    .accessibilityLabel("기기 연결")
                    .accessibilityIdentifier("room-connection-button")
                }
            } else if canMutate, room != nil {
                ToolbarItem(placement: .primaryAction) {
                    Button(UserFacingCopy.editRoomMembersTitle) {
                        presentMemberEditor()
                    }
                    .accessibilityIdentifier("room-edit-members-button")
                }
            }
        }
        #endif
        .safeAreaInset(edge: .bottom, spacing: 0) {
            composerBar(room: room, candidates: candidates, palette: palette)
        }
        .sheet(
            isPresented: Binding(
                get: { memberSheetRequest != nil },
                set: { if !$0 { closeMemberEditor() } }
            ),
            onDismiss: { sheetCoordinator?.dismissSheet(id: "room-edit-members-\(roomId)") }
        ) {
            VStack(spacing: 0) { memberEditor }
                .onDisappear { sheetCoordinator?.dismissSheet(id: "room-edit-members-\(roomId)") }
        }
        .onAppear {
            store.send(.open(roomId: roomId))
        }
        .onChange(of: store.state.roomId) { previous, current in
            if current != roomId { closeMemberEditor() }
            if previous == roomId, current == nil {
                store.send(.open(roomId: roomId))
            }
        }
        .onChange(of: store.state.isLoading) { _, isLoading in
            if !isLoading { isReconnecting = false }
        }
        .onChange(of: store.state.pendingBotHandoff) { _, handoff in
            guard let handoff else { return }
            onOpenBotHandoff?(handoff)
            store.send(.consumeBotHandoff)
        }
        .task(id: "\(roomId)-\(pairedGeneration)-\(scenePhase == .active)-\(requiresRepair)") {
            guard scenePhase == .active, !requiresRepair else { return }
            store.send(.refresh)
            for await event in realtimeClient.streamRoomEvents(roomId: roomId) {
                if Task.isCancelled { break }
                store.send(.realtimeEvent(event, receivedAt: Date()))
            }
        }
    }

    private func reconnect() {
        isReconnecting = true
        store.send(.refresh)
    }

    @ViewBuilder
    private func roomHeaderCard(_ room: RoomSummary, palette: AgentFlowPalette) -> some View {
        let isDark = colorScheme == .dark
        let tone = room.statusTone
        let tint = palette.color(for: tone)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                KindTag(room.roomMode.labelKo)
                Text(UserFacingCopy.roomStateLabelKo(room.state, haltReason: room.haltReason))
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.badgeTextColor(for: tone, isDark: isDark))
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
                Spacer(minLength: 0)
                Text("단계 \(room.hopCount > 0 ? room.hopCount : room.turnSeq)/\(room.maxHops)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
            }

            if room.hasTokenBudget {
                KindTag(Self.tokenBudgetLabel(used: room.activeChainTokensUsed, budget: room.activeChainTokenBudget))
                    .accessibilityIdentifier("room-token-budget-badge")
            }

            let details = resolvedMemberDetails(for: room)
            if !details.isEmpty {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                    ForEach(details) { member in
                        let resolvedName = member.displayName ?? botById[member.botId]?.displayName ?? member.botId
                        let display = RoomBotDisplay(
                            id: member.botId,
                            bot: botById[member.botId],
                            room: room,
                            estopActive: estopActive
                        )
                        HStack(spacing: AgentFlowLegacySpace.v5) {
                            BotCharacterView(
                                seed: member.botId,
                                preset: botById[member.botId]?.resolvedAvatarPreset
                                    ?? BotProfilePreset.resolve(avatarSeed: member.avatarSeed, fallbackKey: member.botId),
                                state: display.state,
                                size: AgentFlowComponentSize.avatarSm,
                                groundColor: palette.s2
                            )
                            Text(resolvedName)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            if let providerBadge = member.providerModelBadge {
                                Text(providerBadge)
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u1)
                        .background(Capsule(style: .continuous).fill(palette.s2))
                        .overlay(
                            Capsule(style: .continuous)
                                .strokeBorder(display.isSpeaking ? palette.running : palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func insertRoomSelectedQuote(_ phrase: String, in room: RoomSummary) {
        guard canMutate && room.canSendMessage else { return }
        let trimmed = phrase.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        composerQuotesByRoomId[roomId] = trimmed
        activeRoomSelectionByMessageId.removeAll()
        composerFocused = true
        messageToast.show("선택한 구절을 인용했어요.")
    }

    private func copyRoomText(_ value: String) {
        messageToast.show(NaraClipboard.copy(value))
    }

    @ViewBuilder
    private func messageCard(
        _ message: RoomMessage,
        room: RoomSummary,
        palette: AgentFlowPalette
    ) -> some View {
        switch message.senderRole {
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
            InlineNotice(
                tone: message.isFailed ? .failed : .idle,
                icon: message.isFailed ? "exclamationmark.triangle" : "info.circle",
                title: "시스템 안내",
                detail: message.content
            )

        case .assistant, .unknown:
            let botId = message.senderBotId ?? "bot"
            let memberDetail = room.memberDetails.first { $0.botId == botId }
            let matchedBot = botById[botId]
            let senderName = memberDetail?.displayName ?? matchedBot?.displayName ?? botId
            let providerBadge = message.providerModelBadge ?? memberDetail?.providerModelBadge

            if message.isPassSignal {
                InlineNotice(
                    tone: .idle,
                    icon: "arrow.right.circle",
                    title: "\(senderName) 차례 넘김",
                    detail: "추가 의견이 없어 다음 차례로 넘어갔습니다."
                )
            } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    NaraBotFace(
                        seed: botId,
                        preset: matchedBot?.resolvedAvatarPreset
                            ?? BotProfilePreset.resolve(avatarSeed: memberDetail?.avatarSeed, fallbackKey: botId),
                        state: message.isFailed ? .blocked : .idle,
                        size: AgentFlowComponentSize.avatarSm,
                        groundColor: palette.s1
                    )
                    .fixedSize()
                    Text(senderName)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if let durationBadge = message.durationBadgeKo {
                        KindTag(durationBadge)
                            .lineLimit(1)
                            .fixedSize()
                            .layoutPriority(1)
                            .accessibilityIdentifier("room-message-duration-badge-\(message.messageId)")
                    }
                    Spacer(minLength: AgentFlowSpace.u1)
                    HStack(spacing: AgentFlowSpace.u1) {
                        if message.isFailed {
                            KindTag("실패")
                        }
                        if Self.canReplyToMessage(message, in: room, botById: botById, canMutate: canMutate),
                           let replyBotId = message.senderBotId {
                            Button {
                                store.send(.selectReplyTarget(.bot(botId: replyBotId, displayName: senderName)))
                                composerFocused = true
                            } label: {
                                Image(systemName: "arrow.uturn.backward")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg3)
                                    .frame(width: 28, height: 28)
                                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                                    .frame(minWidth: 44, minHeight: 44)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(TactilePillButtonStyle())
                            .accessibilityLabel("\(senderName)에게 답장")
                            .accessibilityHint("이 봇에게 답장")
                            .accessibilityIdentifier("room-message-reply-button-\(message.messageId)")
                        }
                    }
                    .fixedSize(horizontal: true, vertical: false)
                    .layoutPriority(2)
                }

                if providerBadge != nil || message.hop > 0 {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        if let providerBadge {
                            KindTag(providerBadge)
                                .lineLimit(1)
                                .accessibilityIdentifier("room-message-provider-badge-\(message.messageId)")
                        }
                        if message.hop > 0 {
                            Text("단계 \(message.hop)")
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg4)
                                .fixedSize()
                        }
                        Spacer(minLength: 0)
                    }
                }

                NaraSelectableAnswerText(
                    UnicodeSafeText.preserveTranscriptBlock(message.content),
                    font: AgentFlowFont.body,
                    color: palette.fg2,
                    lineSpacing: 5,
                    highlightsMentions: true,
                    onQuoteSelection: (canMutate && room.canSendMessage) ? { phrase in
                        insertRoomSelectedQuote(phrase, in: room)
                    } : nil,
                    onSelectionChanged: { selected in
                        if let selected {
                            activeRoomSelectionByMessageId[message.messageId] = selected
                        } else {
                            activeRoomSelectionByMessageId.removeValue(forKey: message.messageId)
                        }
                    }
                )

                if !message.toolEvents.isEmpty {
                    BotToolActivityStrip(activities: message.toolEvents)
                        .accessibilityIdentifier("room-message-tool-events-\(message.messageId)")
                }

                if let handoffTo = message.handoffTo, !handoffTo.isEmpty {
                    let nextName = botById[handoffTo]?.displayName ?? handoffTo
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Image(systemName: "arrow.turn.down.right")
                            .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                        Text("다음 담당: \(nextName)")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        if let summary = message.handoffSummary, !summary.isEmpty {
                            Text("· \(summary)")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg4)
                                .lineLimit(1)
                        }
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
            .contentShape(Rectangle())
            .contextMenu {
                roomAnswerMenuItems(message: message, room: room, senderName: senderName)
            }
            .accessibilityActions {
                roomAnswerMenuItems(message: message, room: room, senderName: senderName)
            }
            .naraKeyboardAnswerMenu(cornerRadius: AgentFlowRadius.lg) {
                keyboardRoomMenuMessageId = message.messageId
            }
            .confirmationDialog(
                "답변 메뉴",
                isPresented: Binding<Bool>(
                    get: { keyboardRoomMenuMessageId == message.messageId },
                    set: { if !$0 && keyboardRoomMenuMessageId == message.messageId { keyboardRoomMenuMessageId = nil } }
                ),
                titleVisibility: .hidden
            ) {
                roomAnswerMenuItems(message: message, room: room, senderName: senderName)
            }
            }
        }
    }

    @ViewBuilder
    private func roomAnswerMenuItems(
        message: RoomMessage,
        room: RoomSummary,
        senderName: String
    ) -> some View {
        let trimmedAnswer = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
        let activeSelection = activeRoomSelectionByMessageId[message.messageId]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let phraseOrFull = (activeSelection?.isEmpty == false) ? (activeSelection ?? trimmedAnswer) : trimmedAnswer
        let canQuote = canMutate && room.canSendMessage
        let canReply = Self.canReplyToMessage(message, in: room, botById: botById, canMutate: canMutate)
        if canQuote || canReply {
            Section("이어서 하기") {
                if canQuote {
                    Button {
                        insertRoomSelectedQuote(phraseOrFull, in: room)
                    } label: {
                        Label("이 답변으로 이어 묻기", systemImage: "text.quote")
                    }
                    .disabled(phraseOrFull.isEmpty)
                }
                if canReply, let replyBotId = message.senderBotId {
                    Button {
                        store.send(.selectReplyTarget(.bot(botId: replyBotId, displayName: senderName)))
                        composerFocused = true
                    } label: {
                        Label("\(senderName)에게 답장", systemImage: "arrow.uturn.backward")
                    }
                }
            }
        }
        Section("복사하기") {
            Button {
                if let activeSelection, !activeSelection.isEmpty {
                    copyRoomText(activeSelection)
                }
            } label: {
                Label("선택 영역 복사", systemImage: "selection.pin.in.out")
            }
            .disabled(activeSelection?.isEmpty != false)
            Button {
                copyRoomText(message.content)
            } label: {
                Label("답변 복사", systemImage: "doc.on.doc")
            }
            .disabled(trimmedAnswer.isEmpty)
        }
    }

    @ViewBuilder
    private func ownerCardView(
        _ card: RoomOwnerCard,
        room: RoomSummary,
        palette: AgentFlowPalette,
        now: Date
    ) -> some View {
        let isDark = colorScheme == .dark
        let effectiveStatus = card.effectiveStatus(at: now)
        let isSettled = effectiveStatus.isSettled
        let isCommitting = store.state.committingCardIds.contains(card.cardId)
        let statusTone: StatusTone = {
            switch effectiveStatus {
            case .pending: return .needs
            case .committed: return .done
            case .dismissed: return .idle
            case .expired: return .failed
            }
        }()
        let tint = palette.color(for: statusTone)
        let botName = card.botId.map { id in
            room.memberDetails.first { $0.botId == id }?.displayName ?? botById[id]?.displayName ?? id
        }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(card.displayKindLabelKo)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text(effectiveStatus.labelKo)
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.badgeTextColor(for: statusTone, isDark: isDark))
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
                if let botName {
                    KindTag(botName)
                }
                Spacer(minLength: 0)
            }

            if let prompt = card.prompt, !prompt.isEmpty {
                Text(prompt)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let reasonText = card.displayReasonKo, !reasonText.isEmpty {
                Text(reasonText)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            let decisionPresentation = card.kind == .actionProposal
                ? DecisionCardPresentation(roomCard: card)
                : DecisionCardPresentation.empty
            if !decisionPresentation.isEmpty {
                DecisionCardHeaderSectionsView(presentation: decisionPresentation)
            }

            if isSettled {
                if !decisionPresentation.isEmpty {
                    readOnlyOptionClaimsView(card: card, presentation: decisionPresentation)
                    DecisionUnverifiedSectionView(
                        items: decisionPresentation.unverifiedItems,
                        overflowText: decisionPresentation.unverifiedOverflowText,
                        skippedText: decisionPresentation.groundingSkippedText
                    )
                }
                let actionLabel = RoomCardActionKind(wireValue: card.committedAction)?.settledLabelKo
                let summaryText = if let actionLabel, actionLabel != effectiveStatus.labelKo {
                    "\(effectiveStatus.labelKo) · \(actionLabel)"
                } else {
                    effectiveStatus.labelKo
                }
                KindTag(summaryText)
                    .accessibilityIdentifier("room-owner-card-settled-\(card.cardId)")
            } else if store.state.settledElsewhereCardIds.contains(card.cardId) {
                Text("이미 처리된 카드입니다. 화면을 당겨 새로 고치면 결과가 보입니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .accessibilityIdentifier("room-owner-card-settled-elsewhere-\(card.cardId)")
            } else if !canMutate {
                if !decisionPresentation.isEmpty {
                    readOnlyOptionClaimsView(card: card, presentation: decisionPresentation)
                    DecisionUnverifiedSectionView(
                        items: decisionPresentation.unverifiedItems,
                        overflowText: decisionPresentation.unverifiedOverflowText,
                        skippedText: decisionPresentation.groundingSkippedText
                    )
                }
                Text(estopActive ? "전체 정지 상태에서는 실행하거나 재개할 수 없습니다." : "보기 전용 기기에서는 실행하거나 재개할 수 없습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .accessibilityIdentifier("room-owner-card-readonly-\(card.cardId)")
            } else {
                switch card.kind {
                case .haltedLoop, .haltedBudget:
                    if room.canResume && store.state.canStartDelivery {
                        Button {
                            guard !store.state.isSending else { return }
                            store.send(.resumeRoom(prompt: nil, now: Date()))
                        } label: {
                            Text(store.state.isSending ? "재개하는 중…" : "다시 이어서 실행")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(store.state.isSending || store.state.isLoading)
                        .accessibilityIdentifier("room-owner-card-resume-\(card.cardId)")
                    } else {
                        Text(room.isEstopped ? "전체 정지가 해제된 뒤 다시 실행할 수 있습니다." : "현재 상태에서는 다시 실행할 수 없습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }

                case .actionProposal:
                    let actionOptions = card.options.filter { $0.actionKind != .dismiss }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        ForEach(Array(actionOptions.enumerated()), id: \.element.id) { idx, option in
                            let canonicalLabel = option.actionKind.labelKo
                            let isRecommended = decisionPresentation.recommendation?.optionId == option.optionId
                            let isSplitChoice = decisionPresentation.triangulation?.splitHighlightedOptionIds.contains(option.optionId) == true
                            if isRecommended || isSplitChoice {
                                AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                                    if isRecommended { DecisionRecommendationBadge() }
                                    if isSplitChoice { DecisionSplitBadge() }
                                }
                            }
                            if idx == 0 {
                                Button {
                                    guard !isCommitting else { return }
                                    store.send(
                                        .commitOwnerCard(
                                            cardId: card.cardId,
                                            actionKind: option.actionKind,
                                            optionId: option.optionId,
                                            params: option.params.isEmpty ? nil : option.params,
                                            now: Date()
                                        )
                                    )
                                } label: {
                                    Text(isCommitting ? "처리 중…" : canonicalLabel)
                                        .frame(maxWidth: .infinity)
                                }
                                .buttonStyle(AchromaticPrimaryButtonStyle())
                                .allowsHitTesting(!isCommitting)
                                .opacity(isCommitting ? 0.55 : 1)
                                .accessibilityIdentifier("room-owner-card-option-\(card.cardId)-\(option.optionId)")
                            } else {
                                Button {
                                    guard !isCommitting else { return }
                                    store.send(
                                        .commitOwnerCard(
                                            cardId: card.cardId,
                                            actionKind: option.actionKind,
                                            optionId: option.optionId,
                                            params: option.params.isEmpty ? nil : option.params,
                                            now: Date()
                                        )
                                    )
                                } label: {
                                    Text(isCommitting ? "처리 중…" : canonicalLabel)
                                        .frame(maxWidth: .infinity)
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .allowsHitTesting(!isCommitting)
                                .opacity(isCommitting ? 0.55 : 1)
                                .accessibilityIdentifier("room-owner-card-option-\(card.cardId)-\(option.optionId)")
                            }
                            let secondaryParts: [String] = [
                                option.label != canonicalLabel ? option.label : nil,
                                option.description
                            ].compactMap { value in
                                let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                                return trimmed.isEmpty ? nil : trimmed
                            }
                            if !secondaryParts.isEmpty {
                                Text(secondaryParts.joined(separator: " · "))
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            if let optionClaims = decisionPresentation.optionClaimsById[option.optionId] {
                                DecisionOptionClaimsView(claims: optionClaims)
                            }
                        }

                        if !decisionPresentation.isEmpty {
                            DecisionUnverifiedSectionView(
                                items: decisionPresentation.unverifiedItems,
                                overflowText: decisionPresentation.unverifiedOverflowText,
                                skippedText: decisionPresentation.groundingSkippedText
                            )
                        }

                        Button {
                            guard !isCommitting else { return }
                            store.send(
                                .commitOwnerCard(
                                    cardId: card.cardId,
                                    actionKind: .dismiss,
                                    optionId: nil,
                                    params: nil,
                                    now: Date()
                                )
                            )
                        } label: {
                            Text(isCommitting ? "처리 중…" : "닫기")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, AgentFlowSpace.u2)
                        }
                        .buttonStyle(.plain)
                        .allowsHitTesting(!isCommitting)
                        .opacity(isCommitting ? 0.55 : 1)
                        .accessibilityIdentifier("room-owner-card-dismiss-\(card.cardId)")
                    }

                case .askOwner:
                    Text("아래 입력창에 답변을 보내면 대화가 이어집니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)

                case .unknown:
                    EmptyView()
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("room-owner-card-\(card.cardId)")
    }

    @ViewBuilder
    private func readOnlyOptionClaimsView(
        card: RoomOwnerCard,
        presentation: DecisionCardPresentation
    ) -> some View {
        let entries: [DecisionReadOnlyOptionEntry] = {
            var seen: Set<String> = []
            return card.options.compactMap { option in
                guard option.actionKind != .dismiss,
                      seen.insert(option.optionId).inserted,
                      let claims = presentation.optionClaimsById[option.optionId],
                      !claims.isEmpty else { return nil }
                return DecisionReadOnlyOptionEntry(id: option.optionId, label: option.actionKind.labelKo, claims: claims)
            }
        }()
        DecisionReadOnlyOptionClaimsListView(
            entries: entries,
            recommendedOptionId: presentation.recommendation?.optionId,
            splitOptionIds: presentation.triangulation?.splitHighlightedOptionIds ?? []
        )
    }

    @ViewBuilder
    private func commitHandoffCard(
        _ execution: RoomCardCommitExecution,
        palette: AgentFlowPalette
    ) -> some View {
        let prefill = execution.prefill
        let title: String = {
            switch execution.actionKind {
            case .startCodingNewBranch: return "새 브랜치 작업 초안이 준비되었습니다"
            case .createNewProject: return "새 프로젝트 초안이 준비되었습니다"
            default: return "데스크톱 확인이 필요합니다"
            }
        }()
        let detailLines: [String] = [
            prefill?.projectName.map { "대상 프로젝트: \($0)" },
            prefill?.branchName.map { "제안 브랜치: \($0)" },
            prefill?.name.map { "프로젝트 이름: \($0)" },
            prefill?.task,
            prefill?.summary
        ].compactMap { $0?.isEmpty == false ? $0 : nil }
        let copyable = prefill?.task ?? prefill?.starterPrompt ?? prefill?.summary

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                if let copyable, !copyable.isEmpty {
                    CopyTextButton(text: copyable)
                }
            }
            Text(execution.settledFeedbackKo)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            ForEach(detailLines, id: \.self) { line in
                Text(line)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            Button {
                store.send(.dismissCommitHandoff)
            } label: {
                Text("확인")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    static func tokenBudgetLabel(used: Int, budget: Int) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .decimal
        func formatted(_ value: Int) -> String {
            formatter.string(from: NSNumber(value: max(0, value))) ?? "\(max(0, value))"
        }
        let remaining = max(0, budget) - max(0, used)
        return "토큰 \(formatted(used)) / \(formatted(budget)) · \(formatted(remaining)) 남음"
    }

    @ViewBuilder
    private func composerBar(
        room: RoomSummary?,
        candidates: [RoomMentionParser.MentionCandidate],
        palette: AgentFlowPalette
    ) -> some View {
        let activeQuery = RoomMentionParser.activeQuery(in: store.state.composerText)
        let suggestionList = activeQuery.map {
            RoomMentionParser.matchingCandidates(for: $0, candidates: candidates)
        } ?? candidates
        let canCompose = canMutate && store.state.delivery != nil && store.state.pending == nil
            && (room?.canSendMessage == true || room?.canResume == true)
        let openMaterialPicker: (() -> Void)? = canCompose && materialAccess?.canAttach == true
            ? { composerFocused = false; choosingMaterial = true }
            : nil
        let hasPendingAskOwner = room?.pendingAskOwnerCard(at: Date()) != nil
        let isRoomRunning = room?.isActive == true
        let hasSelectedQuote = composerQuotesByRoomId[roomId]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .isEmpty == false
        let canSendNow = canCompose
            && room?.canSendMessage == true
            && !store.state.isSending
            && (!store.state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !store.state.attachments.isEmpty || hasSelectedQuote)

        let isOfflineError = Self.isOfflineConnectionError(store.state.errorMessage)
        let hasDraft = !store.state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !store.state.attachments.isEmpty
        let visibilityCount = max(candidates.count, room?.memberCount ?? 0)
        let composerRoomTools: [ComposerRoomToolAction] = {
            var tools: [ComposerRoomToolAction] = []
            if canCompose {
                tools.append(
                    ComposerRoomToolAction(
                        id: "room-deep-drill-toggle",
                        title: store.state.deepDrill ? "딥 드릴 끄기" : "딥 드릴 켜기",
                        systemImage: "scope",
                        action: { store.send(.toggleDeepDrill) }
                    )
                )
            }
            if canMutate, room != nil {
                tools.append(
                    ComposerRoomToolAction(
                        id: "room-edit-members-button",
                        title: UserFacingCopy.editRoomMembersTitle,
                        systemImage: "person.2",
                        action: { presentMemberEditor() }
                    )
                )
            }
            return tools
        }()
        let disabledComposerNotice: String? = {
            guard !canCompose else { return Self.stoppedRoomNotice(for: room) }
            if estopActive { return "전체 정지 상태에서는 메시지를 보낼 수 없습니다." }
            if sessionScope == .readonly { return "보기 전용으로 연결된 기기에서는 메시지를 보낼 수 없습니다." }
            if sessionScope == nil { return "Nara 연결을 확인한 뒤 메시지를 보낼 수 있습니다." }
            if room?.isArchived == true { return "보관된 그룹 대화에는 메시지를 보낼 수 없습니다." }
            return nil
        }()
        let resolvedWorkspaceFooter: String? = {
            if let disabledComposerNotice { return disabledComposerNotice }
            guard let label = Self.resolvedFooterLabel(for: room) else { return nil }
            let roomTitle = room?.name.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return label == roomTitle ? nil : label
        }()

        VStack(spacing: 0) {
            if let record = store.state.pending {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Group {
                        if record.confirmed {
                            Text("전송됐지만 기기에서 기록을 지우지 못했어요. 기록만 지워 주세요.")
                        } else if record.damaged {
                            Text("보류 기록이 손상됐어요. 대화 내역을 확인한 뒤 기록을 지워 주세요.")
                        } else {
                            Text("전송 결과를 확인하지 못했어요. 대화 내역을 먼저 확인하세요. 기록을 지우면 같은 요청으로 다시 보낼 수 없어요.")
                        }
                    }
                    .font(.footnote)
                    HStack(spacing: AgentFlowSpace.u3) {
                        if !record.damaged && !record.confirmed && canMutate {
                            Button("같은 요청 다시 보내기") { store.send(.retryDelivery(record)) }
                                .accessibilityIdentifier("room-send-retry")
                        }
                        if isOfflineError {
                            Button(NaraCopy.reconnect, action: reconnect)
                                .foregroundStyle(palette.fg2)
                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                .accessibilityIdentifier("room-offline-reconnect")
                        }
                        Button("기록 지우기") { store.send(.discardDelivery(record)) }
                            .accessibilityIdentifier("room-send-discard")
                    }
                    .disabled(store.state.isSending)
                }
                .padding(.horizontal, AgentFlowSpace.u3_5)
                .padding(.top, AgentFlowSpace.u2)
            }
            if isRoomRunning && canCompose {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        ForEach(RoomSendMode.allCases, id: \.rawValue) { mode in
                            FilterChip(
                                title: mode.labelKo,
                                isSelected: store.state.selectedSendMode == mode
                            ) {
                                store.send(.selectSendMode(mode))
                            }
                            .accessibilityIdentifier("room-send-mode-\(mode.rawValue)")
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                }
                .padding(.top, AgentFlowSpace.u2)
            }

            if canCompose && (activeQuery != nil || store.state.deepDrill) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        if store.state.deepDrill {
                            FilterChip(
                                title: "딥 드릴 ON",
                                isSelected: true
                            ) {
                                store.send(.toggleDeepDrill)
                            }
                            .accessibilityIdentifier("room-deep-drill-active-badge")
                        }

                        if activeQuery != nil {
                            ForEach(suggestionList) { candidate in
                                Button {
                                    store.send(.insertMention(token: candidate.insertToken))
                                } label: {
                                    Text("@\(candidate.displayName)")
                                        .font(AgentFlowFont.xxxs.weight(.semibold))
                                        .foregroundStyle(palette.fg2)
                                        .padding(.horizontal, AgentFlowSpace.u2_5)
                                        .padding(.vertical, AgentFlowSpace.u1_5)
                                        .background(Capsule(style: .continuous).fill(palette.s1))
                                        .overlay(Capsule(style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                                        .frame(minWidth: AgentFlowLayout.controlMinHeight, minHeight: AgentFlowLayout.controlMinHeight)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(TactilePillButtonStyle())
                                .accessibilityIdentifier("room-mention-chip-\(candidate.botId)")
                            }
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                }
                .padding(.top, AgentFlowSpace.u2)
            }

            if let attachedMaterial = store.state.attachedMaterial {
                AttachedMaterialBar(
                    material: attachedMaterial,
                    refusal: store.state.materialSendRefusal,
                    onRefreshMaterial: openMaterialPicker,
                    onSwitchTarget: openMaterialPicker,
                    onUnlink: { store.send(.clearAttachedMaterial) }
                )
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
            }

            if isOfflineError && store.state.pending == nil {
                if linkPausedAt == nil {
                    ConversationDisconnectedNote(
                        reason: hasDraft ? "쓰던 글은 그대로 남아 있어요." : nil,
                        actionIdentifier: "room-offline-reconnect",
                        onReconnect: reconnect
                    )
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.top, AgentFlowSpace.u2)
                } else {
                    Text("글은 남겨 두고, 이어지면 보낼 수 있어요")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                }
            } else if isReconnecting && linkPausedAt == nil {
                ConversationConnectionLine(connection: .reconnecting)
                    .padding(.top, AgentFlowSpace.u2)
            }

            if let activeQuote = composerQuotesByRoomId[roomId], !activeQuote.isEmpty {
                NaraComposerQuoteChip(
                    quote: activeQuote,
                    onRemove: {
                        composerQuotesByRoomId.removeValue(forKey: roomId)
                        composerFocused = true
                    }
                )
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
            }

            let isComposerDisconnected = linkPausedAt != nil || isOfflineError
            UnifiedChatComposer(
                text: Binding(
                    get: { store.state.composerText },
                    set: { store.send(.updateComposer($0)) }
                ),
                voiceContext: [roomId, store.state.roomId, sessionScope?.rawValue],
                placeholder: Self.composerPlaceholder(
                    hasPendingAskOwner: hasPendingAskOwner,
                    isRunning: isRoomRunning,
                    isCompleted: room?.isCompleted == true,
                    sendMode: store.state.selectedSendMode
                ),
                compactPlaceholder: Self.compactComposerPlaceholder(
                    hasPendingAskOwner: hasPendingAskOwner,
                    isRunning: isRoomRunning,
                    sendMode: store.state.selectedSendMode
                ),
                isSending: store.state.isSending,
                canSend: canSendNow && !isComposerDisconnected,
                isInputDisabled: !canCompose,
                isDisconnected: isComposerDisconnected,
                isRunning: store.state.isRunning || store.state.awaitingReplySince != nil,
                isStopping: store.state.isStopping,
                onStop: (canMutate && !isComposerDisconnected && !store.state.isStopping) ? { store.send(.stopRoom) } : nil,
                isFocused: $composerFocused,
                quickActions: ComposerMaterialAccess.quickActions(for: materialAccess, canCompose: canCompose),
                onQuickAction: { _ in openMaterialPicker?() },
                attachments: Binding(
                    get: { store.state.attachments },
                    set: { store.send(.updateAttachments($0)) }
                ),
                onAttachmentError: { store.send(.reportAttachmentError($0)) },
                roomTools: composerRoomTools,
                roomUsageID: roomId,
                replyTargetConfig: UnifiedComposerReplyTargetConfig(
                    selection: store.state.replyTarget,
                    candidates: activeReplyCandidates(for: room, from: candidates),
                    visibilityMemberCount: visibilityCount > 0 ? visibilityCount : nil,
                    isDisabled: !canCompose || store.state.isSending,
                    onSelect: { store.send(.selectReplyTarget($0)) }
                ),
                footerLabel: resolvedWorkspaceFooter,
                footerStyle: disabledComposerNotice == nil ? .workspace : .status,
                textFieldIdentifier: "room-composer-field",
                sendButtonIdentifier: "room-composer-send",
                voiceButtonIdentifier: "room-composer-voice-mic",
                onSubmit: {
                    guard canSendNow else { return }
                    composerFocused = false
                    if let selectedQuote = composerQuotesByRoomId[roomId], !selectedQuote.isEmpty {
                        let originalDraft = store.state.composerText
                        let combined = NaraMessageActionPolicy.combineQuotedDraft(
                            quote: selectedQuote,
                            draft: originalDraft
                        )
                        pendingSentRoomQuotesByRoomId[roomId] = PendingSentRoomQuote(
                            id: roomId,
                            quote: selectedQuote,
                            combined: combined,
                            originalDraft: originalDraft
                        )
                        store.send(.updateComposer(combined))
                        store.send(.sendMessage(now: Date()))
                        if !store.state.sendingRoomIds.contains(roomId) {
                            pendingSentRoomQuotesByRoomId.removeValue(forKey: roomId)
                            store.send(.updateComposer(originalDraft))
                        }
                    } else {
                        store.send(.sendMessage(now: Date()))
                    }
                }
            )
            .composerMaterialPicker(isPresented: $choosingMaterial, access: materialAccess)
        }
    }

    public nonisolated static func memberSubtitle(for room: RoomSummary?, resolvedNames: [String]) -> String? {
        let cleaned = resolvedNames
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard !cleaned.isEmpty else { return nil }
        return cleaned.joined(separator: " · ")
    }

    public nonisolated static func participantIntroCopy(memberCount: Int) -> String {
        let count = max(1, memberCount)
        return "\(count)명이 함께 보는 대화입니다. 답장할 봇은 아래에서 지정하세요."
    }

    nonisolated static func stoppedRoomNotice(for room: RoomSummary?) -> String? {
        guard let room, room.isHalted, !room.isArchived, room.canResume else { return nil }
        return "멈춘 대화입니다. '다시 이어서 실행'을 누른 뒤 보낼 수 있습니다."
    }

    public nonisolated static func isOfflineConnectionError(_ errorMessage: String?) -> Bool {
        UserFacingCopy.isConnectionErrorMessage(errorMessage)
    }

    public nonisolated static func resolvedFooterLabel(for room: RoomSummary?) -> String? {
        let roomId = room?.id.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if let workspace = room?.displayWorkspaceLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !workspace.isEmpty,
           !isRawRoomIdentifier(workspace),
           !matchesMachineRoomId(workspace, roomId: roomId) {
            return workspace
        }
        if let name = room?.name.trimmingCharacters(in: .whitespacesAndNewlines),
           !name.isEmpty,
           !isRawRoomIdentifier(name),
           !matchesMachineRoomId(name, roomId: roomId) {
            return name
        }
        return nil
    }

    private nonisolated static func matchesMachineRoomId(_ value: String, roomId: String) -> Bool {
        guard !roomId.isEmpty else { return false }
        let lowerValue = value.lowercased()
        let lowerRoomId = roomId.lowercased()
        return lowerValue == lowerRoomId && (lowerRoomId.hasPrefix("room_") || lowerRoomId.hasPrefix("room-"))
    }

    public nonisolated static func isRawRoomIdentifier(_ value: String) -> Bool {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        let lower = trimmed.lowercased()
        if lower.hasPrefix("room_") || lower.hasPrefix("room-") {
            let suffix = String(lower.dropFirst(5))
            if UUID(uuidString: suffix) != nil {
                return true
            }
            if suffix.count >= 8 && suffix.allSatisfy({ $0.isHexDigit || $0 == "-" }) {
                return true
            }
            let segments = suffix.split(whereSeparator: { $0 == "-" || $0 == "_" })
            if segments.count >= 2 &&
               suffix.count >= 8 &&
               suffix.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }) {
                return true
            }
        }
        return UUID(uuidString: trimmed) != nil
    }

    private func resolvedMemberDetails(for room: RoomSummary) -> [RoomMemberDetail] {
        if !room.memberDetails.isEmpty {
            return room.memberDetails.sorted { $0.ordinal < $1.ordinal }
        }
        return room.members.enumerated().map { idx, botId in
            RoomMemberDetail(botId: botId, ordinal: idx)
        }
    }

    private func roomWorkingCardModel(
        progress: RoomProgressEvent,
        room: RoomSummary?,
        elapsedSeconds: Double,
        silenceSeconds: Double
    ) -> WorkingCardModel {
        let isLate = silenceSeconds >= WorkingElapsedFormatter.lateSilenceThresholdSeconds
        let cardState: WorkingCardState = isLate ? .late : .running
        let stage = WorkingCardMapper.stage(forProgressPhase: progress.phase)
        let botName = progress.displayName ?? botById[progress.botId]?.displayName ?? progress.botId
        let memberSeed = room?.memberDetails.first { $0.botId == progress.botId }?.avatarSeed
        let resolvedPreset = botById[progress.botId]?.resolvedAvatarPreset
            ?? BotProfilePreset.resolve(avatarSeed: memberSeed, fallbackKey: progress.botId)
        let detailText = [progress.provider.map { ComposerModelFormatters.providerDisplayName($0, providers: providers) }, progress.model]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: " · ")
        let stepLabel = progress.label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? stage.defaultStepLabelKo
            : progress.label
        return WorkingCardModel(
            id: "\(progress.roomId)-\(progress.botId)",
            isPlain: false,
            botName: botName,
            botIdentity: NaraBotFaceMapper.identity(for: progress.botId, preset: resolvedPreset),
            botPreset: resolvedPreset,
            stage: stage,
            state: cardState,
            elapsedSeconds: elapsedSeconds,
            steps: [
                WorkingStep(
                    id: "room-progress-\(progress.botId)",
                    kind: stage == .writing ? .writing : (stage == .reading ? .file : .command),
                    label: stepLabel,
                    detail: detailText.isEmpty ? nil : detailText,
                    status: .running
                )
            ],
            liveHeartbeatLabel: cardState == .running ? progress.label : nil,
            note: isLate ? .lateSilence(seconds: max(20, Int(silenceSeconds.rounded(.down)))) : nil
        )
    }

    static func compactComposerPlaceholder(hasPendingAskOwner: Bool, isRunning: Bool, sendMode: RoomSendMode) -> String {
        if hasPendingAskOwner { return "답변 입력" }
        guard isRunning else { return "메시지 입력" }
        switch sendMode {
        case .steer: return "방향 추가"
        case .stopAndSend: return "중단 후 전송"
        case .queue: return "대기열 추가"
        }
    }

    static func composerPlaceholder(
        hasPendingAskOwner: Bool,
        isRunning: Bool,
        isCompleted: Bool,
        sendMode: RoomSendMode
    ) -> String {
        if hasPendingAskOwner {
            return "확인이 필요한 질문에 답변하세요…"
        }
        if isRunning {
            switch sendMode {
            case .steer: return "진행 중인 대화에 방향 추가 또는 @봇 호출"
            case .stopAndSend: return "멈추고 새 지시 보내기 또는 @봇 호출"
            case .queue: return "현재 작업이 끝나면 보낼 메시지 입력"
            }
        }
        return isCompleted ? "후속 메시지 입력 또는 @봇 호출" : "그룹에 메시지 보내기, @로 봇 멘션"
    }

    static func botMessageBody(_ content: String, palette: AgentFlowPalette) -> MarkdownText {
        MarkdownText(
            UnicodeSafeText.preserveTranscriptBlock(content),
            font: AgentFlowFont.body,
            color: palette.fg2,
            lineSpacing: 5,
            highlightsMentions: true
        )
    }
}

enum RoomAwaitingReplyCard {
    static let label = "응답 준비 중…"

    static func model(roomId: String, elapsedSeconds: Double) -> WorkingCardModel {
        let isLate = elapsedSeconds >= WorkingElapsedFormatter.lateSilenceThresholdSeconds
        let cardState: WorkingCardState = isLate ? .late : .running
        return WorkingCardModel(
            id: "\(roomId)-awaiting-reply",
            isPlain: true,
            stage: .thinking,
            state: cardState,
            elapsedSeconds: elapsedSeconds,
            steps: [
                WorkingStep(id: "room-awaiting-reply", kind: .thinking, label: label, status: .running)
            ],
            liveHeartbeatLabel: cardState == .running ? label : nil,
            note: isLate ? .lateSilence(seconds: max(20, Int(elapsedSeconds.rounded(.down)))) : nil
        )
    }
}

private struct HeldExecutionCard: View {
    let status: HeldExecutionState?
    let enabled: Bool
    let request: (Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요.")
                .font(AgentFlowFont.body)
            if status == .unknown { Text("상태를 확인할 수 없어요. 다시 확인해 주세요.") }
            if status == .waiting { Text("접수 대기 중이에요.") }
            if case .checking = status {
                ProgressView("상태 확인 중")
            } else {
                let resume = status?.canResume == true
                Button(resume ? "다시 실행" : "상태 확인") { request(resume) }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(!enabled)
            }
        }
        .padding(AgentFlowSpace.u3)
    }
}
