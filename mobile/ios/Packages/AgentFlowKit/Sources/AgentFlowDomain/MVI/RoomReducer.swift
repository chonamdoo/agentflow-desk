import Foundation

public struct RoomDetailState: Sendable, Equatable {
    public var roomId: String?
    public var room: RoomSummary?
    public var composerText: String
    public var attachments: [ChatAttachmentDraft]
    public var isLoading: Bool
    public var isSending: Bool
    public var sendingAttachmentCount: Int
    public var isStopping: Bool
    public var isUpdatingMembers: Bool
    public var selectedSendMode: RoomSendMode
    public var deepDrill: Bool
    public var committingCardIds: Set<String>
    public var pendingBotHandoff: RoomBotHandoff?
    public var pendingCommitHandoff: RoomCardCommitExecution?
    public var commitStatusBanner: String?
    public var liveProgress: RoomProgressEvent?
    public var progressStartedAt: Date?
    public var lastProgressAt: Date?
    public var heartbeatSequence: Int
    public var progressGuard: ProgressLivenessGuard
    public var errorMessage: String?
    public var awaitingReplySince: Date?

    public static let awaitingReplyTimeoutSeconds: TimeInterval = 600

    public init(
        roomId: String? = nil,
        room: RoomSummary? = nil,
        composerText: String = "",
        attachments: [ChatAttachmentDraft] = [],
        isLoading: Bool = false,
        isSending: Bool = false,
        sendingAttachmentCount: Int = 0,
        isStopping: Bool = false,
        isUpdatingMembers: Bool = false,
        selectedSendMode: RoomSendMode = .steer,
        deepDrill: Bool = false,
        committingCardIds: Set<String> = [],
        pendingBotHandoff: RoomBotHandoff? = nil,
        pendingCommitHandoff: RoomCardCommitExecution? = nil,
        commitStatusBanner: String? = nil,
        liveProgress: RoomProgressEvent? = nil,
        progressStartedAt: Date? = nil,
        lastProgressAt: Date? = nil,
        heartbeatSequence: Int = 0,
        progressGuard: ProgressLivenessGuard = ProgressLivenessGuard(),
        errorMessage: String? = nil,
        awaitingReplySince: Date? = nil
    ) {
        self.roomId = roomId
        self.room = room
        self.composerText = composerText
        self.attachments = attachments
        self.isLoading = isLoading
        self.isSending = isSending
        self.sendingAttachmentCount = sendingAttachmentCount
        self.isStopping = isStopping
        self.isUpdatingMembers = isUpdatingMembers
        self.selectedSendMode = selectedSendMode
        self.deepDrill = deepDrill
        self.committingCardIds = committingCardIds
        self.pendingBotHandoff = pendingBotHandoff
        self.pendingCommitHandoff = pendingCommitHandoff
        self.commitStatusBanner = commitStatusBanner
        self.liveProgress = liveProgress
        self.progressStartedAt = progressStartedAt
        self.lastProgressAt = lastProgressAt
        self.heartbeatSequence = heartbeatSequence
        self.progressGuard = progressGuard
        self.errorMessage = errorMessage
        self.awaitingReplySince = awaitingReplySince
    }

    public var isRunning: Bool {
        (room?.isActive ?? false) || liveProgress != nil
    }

    public var isAwaitingReply: Bool {
        awaitingReplySince != nil
    }

    public func showsAwaitingReply(at now: Date) -> Bool {
        guard liveProgress == nil, let since = awaitingReplySince else { return false }
        return now.timeIntervalSince(since) < Self.awaitingReplyTimeoutSeconds
    }
}

public enum RoomDetailIntent: Sendable, Equatable {
    case open(roomId: String)
    case refresh
    case loaded(RoomSummary)
    case loadFailed(String)
    case updateComposer(String)
    case updateAttachments([ChatAttachmentDraft])
    case reportAttachmentError(String)
    case insertMention(token: String)
    case selectSendMode(RoomSendMode)
    case toggleDeepDrill
    case sendMessage(candidates: [RoomMentionParser.MentionCandidate], now: Date)
    case resumeRoom(prompt: String?, now: Date)
    case messageSent(RoomSummary)
    case sendFailed(String)
    case stopRoom
    case stopBot(botId: String)
    case roomStopped(RoomSummary)
    case stopFailed(String)
    case commitOwnerCard(
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?,
        now: Date
    )
    case ownerCardCommitted(cardId: String, result: RoomCardCommitResult)
    case ownerCardCommitSettledRemotely(cardId: String, status: RoomOwnerCardStatus, message: String)
    case ownerCardCommitFailed(cardId: String, message: String)
    case consumeBotHandoff
    case dismissCommitHandoff
    case dismissCommitStatusBanner
    case updateMembers(name: String?, botIds: [String], mode: String?)
    case roomUpdated(RoomSummary)
    case updateFailed(String)
    case realtimeEvent(DeskRoomEvent, receivedAt: Date)
    case awaitingReplyTimedOut(since: Date)
    case dismissError
}

public enum RoomDetailEffect: Sendable, Equatable {
    case fetchRoom(roomId: String)
    case postMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft] = [],
        sendMode: RoomSendMode? = nil,
        resume: Bool = false,
        deepDrill: Bool? = nil
    )
    case postStop(roomId: String)
    case postStopBot(roomId: String, botId: String)
    case postCommitCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?
    )
    case patchRoom(roomId: String, name: String?, botIds: [String], mode: String?)
}

public struct RoomDetailReducer: MviReducer {
    public init() {}

    public func reduce(
        state: RoomDetailState,
        intent: RoomDetailIntent
    ) -> ReduceResult<RoomDetailState, RoomDetailEffect> {
        var next = state
        switch intent {
        case .open(let roomId):
            let switchingRoom = next.roomId != roomId
            next.roomId = roomId
            if switchingRoom {
                next.room = nil
                next.composerText = ""
                next.attachments = []
                next.committingCardIds = []
                next.pendingBotHandoff = nil
                next.pendingCommitHandoff = nil
                next.commitStatusBanner = nil
                next.liveProgress = nil
                next.progressStartedAt = nil
                next.lastProgressAt = nil
                next.awaitingReplySince = nil
            }
            next.isLoading = true
            next.deepDrill = false
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])

        case .refresh:
            guard let roomId = next.roomId else { return ReduceResult(state: next) }
            next.isLoading = true
            next.deepDrill = false
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])

        case .loaded(let room):
            next.isLoading = false
            next.roomId = room.id
            let mergedRoom = (next.room?.id == room.id)
                ? room.mergingMessages(from: next.room?.messages ?? [])
                : room
            next.room = mergedRoom
            if Self.blocksAwaitingReply(mergedRoom) || Self.hasBotReplyAfterLastUserMessage(mergedRoom) {
                next.awaitingReplySince = nil
            }
            if !mergedRoom.isActive {
                next.liveProgress = nil
                next.progressStartedAt = nil
                if mergedRoom.isCompleted || mergedRoom.isHalted {
                    next.progressGuard.markRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
                }
            }
            return ReduceResult(state: next)

        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .updateComposer(let text):
            next.composerText = text
            return ReduceResult(state: next)

        case .updateAttachments(let items):
            next.attachments = items
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .reportAttachmentError(let message):
            next.errorMessage = message
            return ReduceResult(state: next)

        case .insertMention(let token):
            next.composerText = RoomMentionParser.applyMention(token: token, to: next.composerText)
            return ReduceResult(state: next)

        case .selectSendMode(let mode):
            next.selectedSendMode = mode
            return ReduceResult(state: next)

        case .toggleDeepDrill:
            next.deepDrill.toggle()
            return ReduceResult(state: next)

        case .sendMessage(let candidates, let now):
            guard let roomId = next.roomId, !next.isSending else {
                return ReduceResult(state: next)
            }
            if let room = next.room, !room.canSendMessage {
                next.errorMessage = "보관되었거나 정지된 그룹 대화에는 메시지를 보낼 수 없습니다."
                return ReduceResult(state: next)
            }
            let trimmed = next.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
            let pendingAttachments = next.attachments
            guard !trimmed.isEmpty || !pendingAttachments.isEmpty else { return ReduceResult(state: next) }
            let targetBotId = RoomMentionParser.firstMentionedBotId(in: trimmed, candidates: candidates)
            let turnSeq = next.room?.turnSeq
            let activeSendMode: RoomSendMode? = (next.room?.isActive == true) ? next.selectedSendMode : nil
            next.composerText = ""
            next.attachments = []
            next.isSending = true
            next.sendingAttachmentCount = pendingAttachments.count
            next.errorMessage = nil
            next.progressStartedAt = now
            next.lastProgressAt = now
            return ReduceResult(
                state: next,
                effects: [
                    .postMessage(
                        roomId: roomId,
                        content: trimmed,
                        turnSeq: turnSeq,
                        targetBotId: targetBotId,
                        attachments: pendingAttachments,
                        sendMode: activeSendMode,
                        resume: false,
                        deepDrill: next.deepDrill ? true : nil
                    )
                ]
            )

        case .resumeRoom(let prompt, let now):
            guard let roomId = next.roomId, !next.isSending else {
                return ReduceResult(state: next)
            }
            if let room = next.room, !room.canResume {
                next.errorMessage = "현재 상태에서는 그룹 대화를 재개할 수 없습니다."
                return ReduceResult(state: next)
            }
            let cleanPrompt = prompt?.trimmingCharacters(in: .whitespacesAndNewlines)
            let composerPrompt = next.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
            let effectivePrompt = (cleanPrompt?.isEmpty == false ? cleanPrompt! : nil)
                ?? (composerPrompt.isEmpty ? "계속 진행해 주세요." : composerPrompt)
            next.composerText = ""
            next.isSending = true
            next.sendingAttachmentCount = 0
            next.errorMessage = nil
            next.progressStartedAt = now
            next.lastProgressAt = now
            return ReduceResult(
                state: next,
                effects: [
                    .postMessage(
                        roomId: roomId,
                        content: effectivePrompt,
                        turnSeq: nil,
                        targetBotId: nil,
                        attachments: [],
                        sendMode: nil,
                        resume: true
                    )
                ]
            )

        case .messageSent(let updatedRoom):
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.room = updatedRoom
            next.awaitingReplySince = Self.blocksAwaitingReply(updatedRoom) ? nil : next.lastProgressAt
            if updatedRoom.isActive {
                next.progressGuard.clearRoomChainTerminal(roomId: updatedRoom.id, chainId: updatedRoom.activeChainId)
            } else if updatedRoom.isCompleted || updatedRoom.isHalted {
                next.liveProgress = nil
                next.progressGuard.markRoomChainTerminal(roomId: updatedRoom.id, chainId: updatedRoom.activeChainId)
            }
            return ReduceResult(state: next)

        case .sendFailed(let message):
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.awaitingReplySince = nil
            next.errorMessage = message
            return ReduceResult(state: next)

        case .stopRoom:
            guard let roomId = next.roomId, !next.isStopping else {
                return ReduceResult(state: next)
            }
            next.isStopping = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.postStop(roomId: roomId)])

        case .stopBot(let botId):
            guard let roomId = next.roomId, !next.isStopping else {
                return ReduceResult(state: next)
            }
            let cleanBotId = botId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cleanBotId.isEmpty else { return ReduceResult(state: next) }
            next.isStopping = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.postStopBot(roomId: roomId, botId: cleanBotId)])

        case .roomStopped(let updatedRoom):
            next.isStopping = false
            next.room = updatedRoom
            next.liveProgress = nil
            next.progressStartedAt = nil
            next.awaitingReplySince = nil
            next.progressGuard.markRoomChainTerminal(roomId: updatedRoom.id, chainId: updatedRoom.activeChainId)
            return ReduceResult(state: next)

        case .stopFailed(let message):
            next.isStopping = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .commitOwnerCard(let cardId, let actionKind, let optionId, let params, let now):
            guard let roomId = next.roomId, !next.committingCardIds.contains(cardId) else {
                return ReduceResult(state: next)
            }
            if let existingCard = next.room?.ownerCards.first(where: { $0.cardId == cardId }),
               !existingCard.isActionable(at: now)
            {
                return ReduceResult(state: next)
            }
            next.committingCardIds.insert(cardId)
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [
                    .postCommitCard(
                        roomId: roomId,
                        cardId: cardId,
                        actionKind: actionKind,
                        optionId: optionId,
                        params: params
                    )
                ]
            )

        case .ownerCardCommitted(let cardId, let result):
            let priorCard = next.room?.ownerCards.first { $0.cardId == cardId }
            next.committingCardIds.remove(cardId)
            next.room = result.room
            next.errorMessage = nil
            if let execution = result.execution {
                if execution.actionKind == .continueWithBot,
                   let targetBotId = execution.resolvedBotId(fallbackBotId: priorCard?.botId)
                {
                    next.pendingBotHandoff = RoomBotHandoff(
                        botId: targetBotId,
                        displayName: execution.prefill?.displayName,
                        prompt: execution.prefill?.prompt
                    )
                }
                if execution.requiresHumanConfirmation {
                    next.pendingCommitHandoff = execution
                }
                next.commitStatusBanner = execution.settledFeedbackKo
            }
            return ReduceResult(state: next)

        case .ownerCardCommitSettledRemotely(let cardId, let settledStatus, let message):
            next.committingCardIds.remove(cardId)
            next.errorMessage = message
            if let existing = next.room {
                let updatedCards = existing.ownerCards.map { card in
                    guard card.cardId == cardId else { return card }
                    return RoomOwnerCard(
                        cardId: card.cardId,
                        kind: card.kind,
                        roomId: card.roomId,
                        chainId: card.chainId,
                        reason: card.reason,
                        botId: card.botId,
                        prompt: card.prompt,
                        status: settledStatus,
                        optionsJson: card.optionsJson,
                        options: card.options,
                        expiresAt: card.expiresAt,
                        committedAction: card.committedAction,
                        committedRef: card.committedRef,
                        createdAt: card.createdAt,
                        seqOrder: card.seqOrder
                    )
                }
                next.room = RoomSummary(
                    id: existing.id,
                    name: existing.name,
                    mode: existing.mode,
                    state: existing.state,
                    memberCount: existing.memberCount,
                    maxHops: existing.maxHops,
                    coordinatorBotId: existing.coordinatorBotId,
                    turnOwner: existing.turnOwner,
                    turnSeq: existing.turnSeq,
                    hopCount: existing.hopCount,
                    standupNextIndex: existing.standupNextIndex,
                    policyEpoch: existing.policyEpoch,
                    taint: existing.taint,
                    starterPrompt: existing.starterPrompt,
                    haltReason: existing.haltReason,
                    activeChainId: existing.activeChainId,
                    interruptRequested: existing.interruptRequested,
                    inRoomHandoff: existing.inRoomHandoff,
                    members: existing.members,
                    memberDetails: existing.memberDetails,
                    messages: existing.messages,
                    activeChainTokensUsed: existing.activeChainTokensUsed,
                    activeChainTokenBudget: existing.activeChainTokenBudget,
                    ownerCards: updatedCards
                )
            }
            let effects: [RoomDetailEffect] = next.roomId.map { [.fetchRoom(roomId: $0)] } ?? []
            return ReduceResult(state: next, effects: effects)

        case .ownerCardCommitFailed(let cardId, let message):
            next.committingCardIds.remove(cardId)
            next.errorMessage = message
            return ReduceResult(state: next)

        case .consumeBotHandoff:
            next.pendingBotHandoff = nil
            return ReduceResult(state: next)

        case .dismissCommitHandoff:
            next.pendingCommitHandoff = nil
            return ReduceResult(state: next)

        case .dismissCommitStatusBanner:
            next.commitStatusBanner = nil
            return ReduceResult(state: next)

        case .updateMembers(let name, let botIds, let mode):
            guard let roomId = next.roomId, !next.isUpdatingMembers else {
                return ReduceResult(state: next)
            }
            var seen = Set<String>()
            let uniqueBots = botIds
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty && seen.insert($0).inserted }
            guard uniqueBots.count >= 2 else {
                next.errorMessage = "그룹 대화에는 봇을 2명 이상 선택해야 합니다."
                return ReduceResult(state: next)
            }
            next.isUpdatingMembers = true
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.patchRoom(roomId: roomId, name: name, botIds: uniqueBots, mode: mode)]
            )

        case .roomUpdated(let updatedRoom):
            next.isUpdatingMembers = false
            next.room = updatedRoom
            return ReduceResult(state: next)

        case .updateFailed(let message):
            next.isUpdatingMembers = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .realtimeEvent(let event, let receivedAt):
            guard let currentRoomId = next.roomId, event.roomId == currentRoomId else {
                return ReduceResult(state: next)
            }
            applyRealtimeEvent(event, receivedAt: receivedAt, to: &next)
            return ReduceResult(state: next)

        case .awaitingReplyTimedOut(let since):
            if next.awaitingReplySince == since {
                next.awaitingReplySince = nil
            }
            return ReduceResult(state: next)

        case .dismissError:
            next.errorMessage = nil
            return ReduceResult(state: next)
        }
    }

    private func applyRealtimeEvent(
        _ event: DeskRoomEvent,
        receivedAt: Date,
        to state: inout RoomDetailState
    ) {
        switch event {
        case .roomMessage(_, let chainId, let nextState, let turnSeq, let message):
            if let existing = state.room {
                state.room = existing.appendingMessage(
                    message,
                    state: nextState,
                    turnSeq: turnSeq,
                    chainId: chainId
                )
            }
            if message.senderRole == .assistant {
                state.awaitingReplySince = nil
                if state.liveProgress?.botId == message.senderBotId {
                    state.liveProgress = nil
                }
                state.progressGuard.markMessageTerminal(message.messageId)
            }
            state.lastProgressAt = receivedAt
            state.heartbeatSequence += 1

        case .roomUpdated(let patch):
            if let existing = state.room {
                let updated = existing.applying(patch)
                state.room = updated
                if Self.blocksAwaitingReply(updated) || updated.normalizedState == "AWAITING_OWNER" {
                    state.awaitingReplySince = nil
                }
                if updated.isActive {
                    state.progressGuard.clearRoomChainTerminal(roomId: updated.id, chainId: updated.activeChainId)
                } else {
                    state.liveProgress = nil
                    state.progressStartedAt = nil
                    if updated.isCompleted || updated.isHalted {
                        state.progressGuard.markRoomChainTerminal(roomId: updated.id, chainId: updated.activeChainId)
                    }
                }
            }

        case .roomCompleted(let roomId, let chainId, let completedState, let turnSeq, let hopCount):
            if let existing = state.room {
                let patch = RoomSummaryPatch(
                    roomId: roomId,
                    state: completedState,
                    turnSeq: turnSeq,
                    hopCount: hopCount,
                    activeChainId: chainId
                )
                state.room = existing.applying(patch)
            }
            state.progressGuard.markRoomChainTerminal(
                roomId: roomId,
                chainId: chainId ?? state.room?.activeChainId
            )
            state.liveProgress = nil
            state.progressStartedAt = nil
            state.awaitingReplySince = nil

        case .roomHalted(let roomId, let haltedState, let chainId, let reason):
            if let existing = state.room {
                let patch = RoomSummaryPatch(
                    roomId: roomId,
                    state: haltedState ?? "HALTED",
                    activeChainId: chainId,
                    haltReason: reason
                )
                state.room = existing.applying(patch)
            }
            state.progressGuard.markRoomChainTerminal(
                roomId: roomId,
                chainId: chainId ?? state.room?.activeChainId
            )
            state.liveProgress = nil
            state.progressStartedAt = nil
            state.awaitingReplySince = nil

        case .roomProgress(let progress):
            let currentState = state.room?.state ?? "ACTIVE"
            guard state.progressGuard.canAccept(roomProgress: progress, roomState: currentState) else {
                return
            }
            if state.progressStartedAt == nil {
                state.progressStartedAt = receivedAt
            }
            state.liveProgress = progress
            state.awaitingReplySince = nil
            state.lastProgressAt = receivedAt
            state.heartbeatSequence += 1
        }
    }

    private static func blocksAwaitingReply(_ room: RoomSummary) -> Bool {
        room.isHalted || room.isArchived
    }

    private static func hasBotReplyAfterLastUserMessage(_ room: RoomSummary) -> Bool {
        guard let lastUser = room.messages.lastIndex(where: { $0.senderRole == .user }) else { return false }
        return room.messages[(lastUser + 1)...].contains { $0.senderRole == .assistant }
    }
}
