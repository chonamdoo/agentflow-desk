import Foundation

public struct RoomDeliveryContext: Sendable, Equatable {
    public let roomId: String
    public let scope: String
    public let slot: String

    public init(roomId: String, scope: String, slot: String) {
        self.roomId = roomId
        self.scope = scope
        self.slot = slot
    }
}

public struct PendingRoomDelivery: Sendable, Equatable {
    public let id: String
    public let damaged: Bool
    public let confirmed: Bool

    public init(id: String, damaged: Bool, confirmed: Bool = false) {
        self.id = id
        self.damaged = damaged
        self.confirmed = confirmed
    }
}

public enum HeldExecutionState: Equatable, Sendable {
    case checking(UUID)
    case resumable(String)
    case waiting
    case unknown
    case accepted

    public var canResume: Bool {
        if case .resumable(let token) = self { return !token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        return false
    }
}

extension RoomSummary {
    public var editableMemberIds: [String] {
        let raw = members.isEmpty ? memberDetails.map(\.botId) : members
        var seen = Set<String>()
        return raw.filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    public func matchesMemberEdit(_ original: RoomSummary) -> Bool {
        id == original.id && turnSeq == original.turnSeq && name == original.name &&
            mode == original.mode && coordinatorBotId == original.coordinatorBotId &&
            memberCount == original.memberCount && editableMemberIds == original.editableMemberIds
    }
}

public struct RoomMemberRead: Sendable, Equatable {
    public let id: UUID
    fileprivate let opening: RoomSummary
    public fileprivate(set) var source: RoomSummary?
    public fileprivate(set) var failed = false
    public fileprivate(set) var changed = false
    fileprivate var observed: RoomSummary?

    fileprivate mutating func observe(_ room: RoomSummary) {
        guard !failed, room.id == opening.id else { return }
        let known = source ?? observed ?? opening
        guard room.turnSeq >= known.turnSeq, !room.matchesMemberEdit(known) else { return }
        changed = true
        guard source == nil else { return }
        if room.turnSeq == observed?.turnSeq {
            failed = true
        } else {
            observed = room
        }
    }

    fileprivate func accepts(_ incoming: RoomSummary) -> Bool {
        guard !failed, incoming.id == opening.id, incoming.turnSeq >= opening.turnSeq else { return false }
        guard let observed else { return true }
        return incoming.turnSeq > observed.turnSeq || incoming.matchesMemberEdit(observed)
    }
}

public struct RoomReadStamp: Comparable, Sendable {
    fileprivate let revision: Int
    fileprivate let order: Int

    public static func < (lhs: Self, rhs: Self) -> Bool {
        (lhs.revision, lhs.order) < (rhs.revision, rhs.order)
    }
}

public struct RoomDetailState: Sendable, Equatable {
    public var roomId: String?
    public var delivery: RoomDeliveryContext? {
        didSet {
            if oldValue != delivery { heldExecutions.removeAll() }
        }
    }
    public fileprivate(set) var heldExecutions: [String: HeldExecutionState] = [:]
    fileprivate var draftOwners: [String: RoomDeliveryContext] = [:]
    public var pending: PendingRoomDelivery?
    public var pendingByRoomId: [String: PendingRoomDelivery] = [:]
    public var canStartDelivery: Bool { delivery != nil && pending == nil && !isSending }
    public fileprivate(set) var memberRead: RoomMemberRead?
    public fileprivate(set) var memberSaves: [String: RoomMemberRead] = [:]

    private struct Receipt: Equatable, Sendable {
        var detail: RoomSummary
        var stamp: RoomReadStamp
        var closedCards: Set<String>
        var cardStamp: RoomReadStamp?
    }

    private var revision = 0
    private var receivedRooms: [String: Receipt] = [:]

    public func readStamp(order: Int) -> RoomReadStamp {
        RoomReadStamp(revision: revision, order: order)
    }
    public var room: RoomSummary?

    public func canReplaceMembers(request: UUID, snapshot: RoomSummary) -> Bool {
        guard let save = memberSaves[snapshot.id], save.id == request, !save.changed,
              let source = save.source else { return false }
        return snapshot.matchesMemberEdit(source)
    }

    fileprivate mutating func retainPendingReceipts() {
        receivedRooms = receivedRooms.filter { id, _ in
            memberSaves[id] != nil || sendingRoomIds.contains(id) ||
            committingCardIdsByRoomId[id] != nil || stoppingRoomIds.contains(id)
        }
    }

    fileprivate mutating func observeMembers(_ incoming: RoomSummary) {
        if memberRead?.opening.id == incoming.id { memberRead?.observe(incoming) }
        if let save = memberSaves[incoming.id], !save.changed, let source = save.source,
           incoming.turnSeq >= source.turnSeq, !incoming.matchesMemberEdit(source) {
            memberSaves[incoming.id]?.changed = true
        }
    }

    fileprivate mutating func receiveDetail(
        _ incoming: RoomSummary, stamp: RoomReadStamp? = nil, membersOnly: Bool = false
    ) {
        let id = incoming.id
        guard id == roomId || memberSaves[id] != nil || sendingRoomIds.contains(id) ||
            committingCardIdsByRoomId[id] != nil || stoppingRoomIds.contains(id) else { return }
        observeMembers(incoming)
        let previous = receivedRooms[id]
        if let previous, previous.detail.turnSeq > incoming.turnSeq { return }
        let sameTurn = previous.flatMap { $0.detail.turnSeq == incoming.turnSeq ? $0 : nil }
        if stamp == nil { revision += 1 }
        let started = stamp ?? readStamp(order: 0)
        let keepMembers = sameTurn.map { started < $0.stamp } ?? false
        let keepCards = membersOnly || (sameTurn?.cardStamp.map { started < $0 } ?? false)
        if keepMembers && keepCards { return }
        let closed = previous?.closedCards ?? []
        var detail = incoming.withMessages([])
        if let sameTurn {
            if keepCards { detail = detail.preservingDetail(from: sameTurn.detail).preservingMembers(from: incoming) }
            if keepMembers { detail = detail.preservingMembers(from: sameTurn.detail) }
        }
        for card in detail.ownerCards where closed.contains(card.cardId) && !card.status.isSettled {
            detail = detail.settling(cardId: card.cardId, from: previous?.detail)
        }
        receivedRooms[id] = Receipt(
            detail: detail, stamp: keepMembers ? sameTurn?.stamp ?? started : started, closedCards: closed,
            cardStamp: keepCards ? sameTurn?.cardStamp : started
        )
    }

    fileprivate mutating func observeList(_ rooms: [RoomSummary], stamp: RoomReadStamp?) {
        for room in rooms {
            observeMembers(room)
            guard var receipt = receivedRooms[room.id], receipt.detail.turnSeq == room.turnSeq,
                  stamp.map({ $0 >= receipt.stamp }) ?? true else { continue }
            if stamp == nil { revision += 1 }
            receipt.stamp = stamp ?? readStamp(order: 0)
            receipt.detail = receipt.detail.preservingMembers(from: room)
            receivedRooms[room.id] = receipt
        }
    }

    fileprivate mutating func closeCard(_ cardId: String, in id: String, update: (RoomSummary) -> RoomSummary) {
        if receivedRooms[id] == nil, let room, room.id == id {
            receivedRooms[id] = Receipt(detail: room.withMessages([]), stamp: readStamp(order: 0), closedCards: [])
        }
        guard var receipt = receivedRooms[id] else { return }
        receipt.closedCards.insert(cardId)
        receipt.detail = update(receipt.detail)
        receivedRooms[id] = receipt
    }

    public func displayedResult(_ incoming: RoomSummary) -> RoomSummary {
        let live = room.flatMap { $0.id == incoming.id ? $0 : nil }
        let latest = receivedRooms[incoming.id]?.detail
        if let live, live.turnSeq > incoming.turnSeq, live.turnSeq >= (latest?.turnSeq ?? live.turnSeq) {
            return live.withMessages(incoming.messages)
        }
        guard let latest else { return incoming }
        if latest.turnSeq > incoming.turnSeq { return latest.withMessages(incoming.messages) }
        return incoming.preservingDetail(from: latest)
    }

    public var composerText: String
    public var attachments: [ChatAttachmentDraft]
    public var attachedMaterial: AttachedMaterialDraft?
    public var attachedMaterialByRoomId: [String: AttachedMaterialDraft]
    public var inFlightMaterialRefByRoomId: [String: MaterialRef]
    public var materialSendRefusal: MaterialSendRefusalKind?
    public var isLoading: Bool
    public var isSending: Bool
    public var sendingAttachmentCount: Int
    public var isStopping: Bool
    public var isUpdatingMembers: Bool
    public var memberSaveRevision = 0
    public var memberSaveError: String?
    public var needsMemberRefresh = false
    public var selectedSendMode: RoomSendMode
    public var replyTarget: RoomReplyTarget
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
    public var hasMoreMessages: Bool
    public var nextBeforeSeq: String?
    public var isLoadingOlderMessages: Bool
    public var olderMessagesLoadFailed = false
    public var draftsByRoomId: [String: RoomComposerDraft]
    public var sendingRoomIds: Set<String>
    public var stoppingRoomIds: Set<String>
    public var committingCardIdsByRoomId: [String: Set<String>]
    public var settledElsewhereCardIds: Set<String> = []
    public var inFlightSendDraftsByRoomId: [String: RoomComposerDraft]
    public var loadOlderRequestToken: Int
    public var activeLoadOlderRequestToken: Int?

    public static let awaitingReplyTimeoutSeconds: TimeInterval = 600
    public static let defaultMessagePageSize = 40

    public init(
        roomId: String? = nil,
        room: RoomSummary? = nil,
        composerText: String = "",
        attachments: [ChatAttachmentDraft] = [],
        attachedMaterial: AttachedMaterialDraft? = nil,
        attachedMaterialByRoomId: [String: AttachedMaterialDraft] = [:],
        inFlightMaterialRefByRoomId: [String: MaterialRef] = [:],
        materialSendRefusal: MaterialSendRefusalKind? = nil,
        isLoading: Bool = false,
        isSending: Bool = false,
        sendingAttachmentCount: Int = 0,
        isStopping: Bool = false,
        isUpdatingMembers: Bool = false,
        selectedSendMode: RoomSendMode = .steer,
        replyTarget: RoomReplyTarget = .auto,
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
        awaitingReplySince: Date? = nil,
        hasMoreMessages: Bool = false,
        nextBeforeSeq: String? = nil,
        isLoadingOlderMessages: Bool = false,
        draftsByRoomId: [String: RoomComposerDraft] = [:],
        sendingRoomIds: Set<String> = [],
        stoppingRoomIds: Set<String> = [],
        committingCardIdsByRoomId: [String: Set<String>] = [:],
        inFlightSendDraftsByRoomId: [String: RoomComposerDraft] = [:],
        loadOlderRequestToken: Int = 0,
        activeLoadOlderRequestToken: Int? = nil
    ) {
        self.roomId = roomId
        self.room = room
        self.composerText = composerText
        self.attachments = attachments
        self.attachedMaterial = attachedMaterial
        self.attachedMaterialByRoomId = attachedMaterialByRoomId
        self.inFlightMaterialRefByRoomId = inFlightMaterialRefByRoomId
        self.materialSendRefusal = materialSendRefusal
        self.isLoading = isLoading
        self.isSending = isSending
        self.sendingAttachmentCount = sendingAttachmentCount
        self.isStopping = isStopping
        self.isUpdatingMembers = isUpdatingMembers
        self.selectedSendMode = selectedSendMode
        self.replyTarget = replyTarget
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
        self.hasMoreMessages = hasMoreMessages
        self.nextBeforeSeq = nextBeforeSeq
        self.isLoadingOlderMessages = isLoadingOlderMessages
        self.draftsByRoomId = draftsByRoomId
        self.sendingRoomIds = sendingRoomIds
        self.stoppingRoomIds = stoppingRoomIds
        self.committingCardIdsByRoomId = committingCardIdsByRoomId
        self.inFlightSendDraftsByRoomId = inFlightSendDraftsByRoomId
        self.loadOlderRequestToken = loadOlderRequestToken
        self.activeLoadOlderRequestToken = activeLoadOlderRequestToken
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
    case resetForConnectionChange
    case open(roomId: String)
    case refresh
    case completedUsageLoaded(RoomSummary)
    case loaded(RoomSummary, detailObserved: Bool = false)
    case loadedPage(room: RoomSummary, page: RoomMessagesPage, detailObserved: Bool = false)
    case loadFailed(String, roomId: String? = nil)
    case loadOlderMessages
    case olderMessagesLoaded(roomId: String, page: RoomMessagesPage, requestToken: Int = 0)
    case olderMessagesLoadFailed(roomId: String, message: String, requestToken: Int = 0)
    case updateComposer(String)
    case updateAttachments([ChatAttachmentDraft])
    case attachMaterial(AttachedMaterialDraft)
    case clearAttachedMaterial
    case dismissMaterialRefusal
    case reportAttachmentError(String)
    case insertMention(token: String)
    case selectSendMode(RoomSendMode)
    case selectReplyTarget(RoomReplyTarget)
    case toggleDeepDrill
    case deliveryLoaded(roomId: String, context: RoomDeliveryContext?, pending: PendingRoomDelivery?)
    case deliveryConfirmed(RoomDeliveryContext, RoomSummary, PendingRoomDelivery, detailObserved: Bool = false)
    case deliveryDeferred(RoomDeliveryContext, PendingRoomDelivery, message: String)
    case deliveryInvalidated(RoomDeliveryContext)
    case retryRejected(RoomDeliveryContext, PendingRoomDelivery, RoomComposerDraft, message: String, hadMaterial: Bool = false)
    case checkExecution(RoomDeliveryContext, String, resume: Bool)
    case executionChecked(RoomDeliveryContext, String, UUID, HeldExecutionState)
    case retryDelivery(PendingRoomDelivery)
    case discardDelivery(PendingRoomDelivery)
    case deliveryDiscarded(RoomDeliveryContext, PendingRoomDelivery)
    case sendMessage(now: Date)
    case resumeRoom(prompt: String?, now: Date)
    case messageSent(RoomSummary, roomId: String? = nil, detailObserved: Bool = false)
    case sendFailed(String, roomId: String? = nil, code: String? = nil)
    case stopRoom
    case stopBot(botId: String)
    case roomStopped(RoomSummary, roomId: String? = nil, stamp: RoomReadStamp? = nil)
    case stopFailed(String, roomId: String? = nil)
    case commitOwnerCard(
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?,
        now: Date
    )
    case ownerCardCommitted(cardId: String, result: RoomCardCommitResult, roomId: String? = nil, detailObserved: Bool = false)
    case ownerCardCommitSettledRemotely(cardId: String, status: RoomOwnerCardStatus, message: String, roomId: String? = nil)
    case ownerCardAlreadySettled(cardId: String, roomId: String)
    case ownerCardCommitFailed(cardId: String, message: String, roomId: String? = nil)
    case consumeBotHandoff
    case dismissCommitHandoff
    case dismissCommitStatusBanner
    case observedRooms([RoomSummary], stamp: RoomReadStamp? = nil)
    case observedDetail(RoomSummary, forDisplay: Bool = true, stamp: RoomReadStamp? = nil, membersOnly: Bool = false)
    case readMembers(roomId: String, request: UUID)
    case receivedMembers(request: UUID, room: RoomSummary?, detailObserved: Bool = false)
    case closeMembers(request: UUID)
    case updateMembers(name: String?, botIds: [String], mode: String?, request: UUID)
    case roomUpdated(RoomSummary, request: UUID? = nil)
    case updateFailed(String, request: UUID, conflict: Bool = false)
    case realtimeEvent(DeskRoomEvent, receivedAt: Date)
    case awaitingReplyTimedOut(since: Date)
    case dismissError
}

public enum RoomDetailEffect: Sendable, Equatable {
    case fetchCompletedUsage(roomId: String)
    case fetchRoom(roomId: String)
    case fetchMembers(roomId: String, request: UUID)
    case fetchOlderMessages(roomId: String, beforeSeq: String, limit: Int, requestToken: Int = 0)
    case postMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft] = [],
        sendMode: RoomSendMode? = nil,
        resume: Bool = false,
        deepDrill: Bool? = nil,
        replyTarget: RoomReplyTarget? = nil,
        delivery: RoomDeliveryContext? = nil
    )
    case postMessageWithMaterial(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft] = [],
        sendMode: RoomSendMode? = nil,
        resume: Bool = false,
        deepDrill: Bool? = nil,
        replyTarget: RoomReplyTarget? = nil,
        materialRef: MaterialRef,
        delivery: RoomDeliveryContext? = nil
    )
    case requestExecution(RoomDeliveryContext, String, UUID, String?)
    case retryDelivery(RoomDeliveryContext, PendingRoomDelivery)
    case discardDelivery(RoomDeliveryContext, PendingRoomDelivery)
    case postStop(roomId: String)
    case postStopBot(roomId: String, botId: String)
    case postCommitCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?
    )
    case patchRoom(
        request: UUID,
        source: RoomSummary,
        name: String?,
        botIds: [String]?,
        mode: String?,
        coordinatorBotId: String?
    )
}

extension RoomDetailState {
    public func acceptsCompletedUsage(_ snapshot: RoomSummary) -> Bool {
        guard roomId == snapshot.id, let room, room.id == snapshot.id, room.isCompleted,
              snapshot.isCompleted, room.turnSeq == snapshot.turnSeq else { return false }
        if let current = room.replyChainId, let incoming = snapshot.replyChainId, current != incoming {
            return false
        }
        return snapshot.activeChainId == nil || snapshot.activeChainId == room.replyChainId
    }
}

public struct RoomDetailReducer: MviReducer {
    public init() {}

    public func reduce(
        state: RoomDetailState,
        intent: RoomDetailIntent
    ) -> ReduceResult<RoomDetailState, RoomDetailEffect> {
        var next = state
        switch intent {
        case .resetForConnectionChange:
            return ReduceResult(state: RoomDetailState())
        case .open(let roomId):
            next.room?.replyProgress = nil
            let previousRoomId = next.roomId
            let switchingRoom = previousRoomId != roomId
            if switchingRoom {
                if let previousRoomId {
                    Self.syncDraft(
                        for: previousRoomId,
                        text: next.composerText,
                        replyTarget: next.replyTarget,
                        attachments: next.attachments,
                        in: &next.draftsByRoomId
                    )
                    if let currentMaterial = next.attachedMaterial {
                        next.attachedMaterialByRoomId[previousRoomId] = currentMaterial
                    } else {
                        next.attachedMaterialByRoomId.removeValue(forKey: previousRoomId)
                    }
                }
                let restored = next.draftsByRoomId[roomId] ?? RoomComposerDraft()
                next.retainPendingReceipts()
                next.room = nil
                next.delivery = nil
                next.pending = nil
                next.composerText = restored.composerText
                next.attachments = restored.attachments
                next.attachedMaterial = next.attachedMaterialByRoomId[roomId]
                next.materialSendRefusal = nil
                next.replyTarget = restored.replyTarget
                next.isSending = next.sendingRoomIds.contains(roomId)
                next.sendingAttachmentCount = next.inFlightSendDraftsByRoomId[roomId]?.attachments.count ?? 0
                next.isStopping = next.stoppingRoomIds.contains(roomId)
                next.isUpdatingMembers = next.memberSaves[roomId] != nil
                next.memberRead = nil
                next.memberSaveError = nil
                next.needsMemberRefresh = false
                next.committingCardIds = next.committingCardIdsByRoomId[roomId] ?? []
                next.hasMoreMessages = false
                next.nextBeforeSeq = nil
                next.isLoadingOlderMessages = false
                next.olderMessagesLoadFailed = false
                next.loadOlderRequestToken += 1
                next.activeLoadOlderRequestToken = nil
                next.pendingBotHandoff = nil
                next.pendingCommitHandoff = nil
                next.commitStatusBanner = nil
                next.liveProgress = nil
                next.progressStartedAt = nil
                next.lastProgressAt = nil
                next.awaitingReplySince = nil
            }
            next.roomId = roomId
            next.isLoading = true
            next.deepDrill = false
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])

        case .refresh:
            next.room?.replyProgress = nil
            guard let roomId = next.roomId else { return ReduceResult(state: next) }
            next.isLoading = true
            next.deepDrill = false
            next.olderMessagesLoadFailed = false
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])

        case .completedUsageLoaded(let snapshot):
            guard next.acceptsCompletedUsage(snapshot) else { return ReduceResult(state: next) }
            let chain = next.room?.replyChainId
            next.room?.replyProgress = snapshot.replyProgress.flatMap { $0.matches(chain) ? $0 : nil }
            next.room?.refreshCompletedUsage(from: snapshot)
            return ReduceResult(state: next)

        case .loaded(let room, let detailObserved):
            if !detailObserved { next.receiveDetail(room) }
            if let currentRoomId = next.roomId, currentRoomId != room.id {
                return ReduceResult(state: next)
            }
            next.needsMemberRefresh = false
            next.isLoading = false
            next.olderMessagesLoadFailed = false
            next.settledElsewhereCardIds = []
            next.roomId = room.id
            let mergedRoom = Self.mergeIncomingRoom(
                next.displayedResult(room),
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            next.room = mergedRoom
            next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: mergedRoom)
            Self.syncDraft(
                for: mergedRoom.id,
                text: next.composerText,
                replyTarget: next.replyTarget,
                attachments: next.attachments,
                in: &next.draftsByRoomId
            )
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

        case .loadedPage(let room, let page, let detailObserved):
            if !detailObserved { next.receiveDetail(room) }
            if let currentRoomId = next.roomId, currentRoomId != room.id {
                return ReduceResult(state: next)
            }
            next.needsMemberRefresh = false
            next.isLoading = false
            next.settledElsewhereCardIds = []
            next.roomId = room.id
            let pagedRoom = next.displayedResult(room).withMessages(page.messages)
            let resolvedRoom: RoomSummary
            if let existing = next.room, existing.id == room.id, !existing.messages.isEmpty {
                if Self.pagesOverlapOrContiguous(existing: existing.messages, incoming: page.messages) {
                    resolvedRoom = pagedRoom.mergingMessages(from: existing.messages)
                    if existing.messages.count <= page.messages.count {
                        next.hasMoreMessages = page.hasMore
                        next.nextBeforeSeq = page.nextBeforeSeq
                    }
                } else {
                    resolvedRoom = pagedRoom
                    next.hasMoreMessages = page.hasMore
                    next.nextBeforeSeq = page.nextBeforeSeq
                    next.loadOlderRequestToken += 1
                    next.activeLoadOlderRequestToken = nil
                    next.isLoadingOlderMessages = false
                    next.olderMessagesLoadFailed = false
                }
            } else {
                resolvedRoom = pagedRoom
                next.hasMoreMessages = page.hasMore
                next.nextBeforeSeq = page.nextBeforeSeq
                next.olderMessagesLoadFailed = false
            }
            next.room = resolvedRoom
            next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: resolvedRoom)
            Self.syncDraft(
                for: resolvedRoom.id,
                text: next.composerText,
                replyTarget: next.replyTarget,
                attachments: next.attachments,
                in: &next.draftsByRoomId
            )
            if Self.blocksAwaitingReply(resolvedRoom) || Self.hasBotReplyAfterLastUserMessage(resolvedRoom) {
                next.awaitingReplySince = nil
            }
            if !resolvedRoom.isActive {
                next.liveProgress = nil
                next.progressStartedAt = nil
                if resolvedRoom.isCompleted || resolvedRoom.isHalted {
                    next.progressGuard.markRoomChainTerminal(roomId: resolvedRoom.id, chainId: resolvedRoom.activeChainId)
                }
            }
            return ReduceResult(state: next)

        case .loadFailed(let message, let explicitRoomId):
            if let explicitRoomId, next.roomId != explicitRoomId {
                return ReduceResult(state: next)
            }
            next.isLoading = false
            next.room?.replyProgress = nil
            next.errorMessage = message
            return ReduceResult(state: next)

        case .loadOlderMessages:
            guard let roomId = next.roomId,
                  next.hasMoreMessages,
                  !next.isLoadingOlderMessages,
                  let beforeSeq = next.nextBeforeSeq,
                  !beforeSeq.isEmpty else {
                return ReduceResult(state: next)
            }
            next.loadOlderRequestToken += 1
            let token = next.loadOlderRequestToken
            next.activeLoadOlderRequestToken = token
            next.isLoadingOlderMessages = true
            next.olderMessagesLoadFailed = false
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [
                    .fetchOlderMessages(
                        roomId: roomId,
                        beforeSeq: beforeSeq,
                        limit: RoomDetailState.defaultMessagePageSize,
                        requestToken: token
                    )
                ]
            )

        case .olderMessagesLoaded(let roomId, let page, let requestToken):
            guard next.roomId == roomId else {
                return ReduceResult(state: next)
            }
            if requestToken != 0, next.activeLoadOlderRequestToken != requestToken {
                return ReduceResult(state: next)
            }
            next.activeLoadOlderRequestToken = nil
            next.isLoadingOlderMessages = false
            next.olderMessagesLoadFailed = false
            if let existing = next.room, existing.id == roomId {
                next.room = existing.prependingOlderMessages(page.messages)
            }
            next.hasMoreMessages = page.hasMore
            next.nextBeforeSeq = page.nextBeforeSeq
            return ReduceResult(state: next)

        case .olderMessagesLoadFailed(let roomId, let message, let requestToken):
            guard next.roomId == roomId else {
                return ReduceResult(state: next)
            }
            if requestToken != 0, next.activeLoadOlderRequestToken != requestToken {
                return ReduceResult(state: next)
            }
            next.activeLoadOlderRequestToken = nil
            next.isLoadingOlderMessages = false
            next.olderMessagesLoadFailed = true
            if UserFacingCopy.isConnectionErrorMessage(message) { next.errorMessage = message }
            return ReduceResult(state: next)

        case .updateComposer(let text):
            next.composerText = text
            if let roomId = next.roomId {
                Self.syncDraft(
                    for: roomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            return ReduceResult(state: next)

        case .updateAttachments(let items):
            next.attachments = items
            next.errorMessage = nil
            if let roomId = next.roomId {
                Self.syncDraft(
                    for: roomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            return ReduceResult(state: next)

        case .reportAttachmentError(let message):
            next.errorMessage = message
            return ReduceResult(state: next)

        case .attachMaterial(let material):
            next.attachedMaterial = material
            next.materialSendRefusal = nil
            next.errorMessage = nil
            if let roomId = next.roomId {
                next.attachedMaterialByRoomId[roomId] = material
            }
            return ReduceResult(state: next)

        case .clearAttachedMaterial:
            next.attachedMaterial = nil
            next.materialSendRefusal = nil
            if let roomId = next.roomId {
                next.attachedMaterialByRoomId.removeValue(forKey: roomId)
            }
            return ReduceResult(state: next)

        case .dismissMaterialRefusal:
            next.materialSendRefusal = nil
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .insertMention(let token):
            next.composerText = RoomMentionParser.applyMention(token: token, to: next.composerText)
            if let roomId = next.roomId {
                Self.syncDraft(
                    for: roomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            return ReduceResult(state: next)

        case .selectSendMode(let mode):
            next.selectedSendMode = mode
            return ReduceResult(state: next)

        case .selectReplyTarget(let target):
            if let room = next.room, case .bot(let botId, _) = target, !room.isActiveMemberBot(botId) {
                next.replyTarget = .auto
            } else {
                next.replyTarget = target
            }
            if let roomId = next.roomId {
                Self.syncDraft(
                    for: roomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            return ReduceResult(state: next)

        case .toggleDeepDrill:
            next.deepDrill.toggle()
            return ReduceResult(state: next)

        case .deliveryLoaded(let roomId, let context, let pending):
            guard roomId == next.roomId else { return ReduceResult(state: next) }
            if let context, let previous = next.draftOwners[roomId], previous != context {
                next.sendingRoomIds.remove(roomId)
                next.inFlightSendDraftsByRoomId.removeValue(forKey: roomId)
                next.pendingByRoomId.removeValue(forKey: roomId)
                next.isSending = false
                next.sendingAttachmentCount = 0
                next.composerText = ""
                next.attachments = []
                next.replyTarget = .auto
                next.draftsByRoomId.removeValue(forKey: roomId)
            }
            if let context { next.draftOwners[roomId] = context }
            next.delivery = context
            if !next.isSending {
                next.pending = pending
                next.pendingByRoomId[roomId] = pending
            }
            if context == nil {
                next.errorMessage = "전송 정보를 확인할 수 없어요. 서버 버전과 연결을 확인해 주세요."
            }
            return ReduceResult(state: next)

        case .deliveryConfirmed(let context, let received, let record, let detailObserved):
            guard received.id == context.roomId else { return ReduceResult(state: next) }
            if !detailObserved { next.receiveDetail(received) }
            let updatedRoom = next.displayedResult(received)
            guard next.draftOwners[context.roomId] == context else { return ReduceResult(state: next) }
            let targetRoomId = context.roomId
            next.sendingRoomIds.remove(targetRoomId)
            next.inFlightSendDraftsByRoomId.removeValue(forKey: targetRoomId)
            Self.clearSentMaterial(in: &next, roomId: targetRoomId)
            next.pendingByRoomId[targetRoomId] = record
            guard next.roomId == targetRoomId else { return ReduceResult(state: next) }
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.delivery = context
            next.pending = record
            let mergedRoom = Self.mergeIncomingRoom(
                updatedRoom,
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            next.room = mergedRoom
            next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: mergedRoom)
            if next.composerText.isEmpty && next.attachments.isEmpty {
                next.draftsByRoomId.removeValue(forKey: targetRoomId)
            } else {
                Self.syncDraft(
                    for: targetRoomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            next.awaitingReplySince = Self.blocksAwaitingReply(mergedRoom) ? nil : next.lastProgressAt
            if mergedRoom.isActive {
                next.progressGuard.clearRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
            } else if mergedRoom.isCompleted || mergedRoom.isHalted {
                next.liveProgress = nil
                next.progressGuard.markRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
            }
            return ReduceResult(state: next)

        case .checkExecution(let context, let id, let resume):
            guard next.delivery == context, context.roomId == next.roomId, !next.isLoading,
                  next.canStartDelivery, next.room?.messages.contains(where: {
                      $0.roomId == context.roomId && $0.heldClientMessageId == id
                  }) == true else { return ReduceResult(state: next) }
            let token: String?
            switch next.heldExecutions[id] {
            case .checking, .accepted: return ReduceResult(state: next)
            case .resumable(let value):
                guard resume, next.heldExecutions[id]?.canResume == true else { return ReduceResult(state: next) }
                token = value
            default:
                guard !resume else { return ReduceResult(state: next) }
                token = nil
            }
            let request = UUID()
            next.heldExecutions[id] = .checking(request)
            return ReduceResult(state: next, effects: [.requestExecution(context, id, request, token)])
        case .executionChecked(let context, let id, let request, let result):
            guard next.delivery == context, next.heldExecutions[id] == .checking(request) else {
                return ReduceResult(state: next)
            }
            next.heldExecutions[id] = result
            let effects: [RoomDetailEffect] = result == .accepted ? [.fetchRoom(roomId: context.roomId)] : []
            return ReduceResult(state: next, effects: effects)
        case .retryDelivery(let record), .discardDelivery(let record):
            guard let context = next.delivery, context.roomId == next.roomId,
                  next.pending == record, !next.isSending else { return ReduceResult(state: next) }
            let effect: RoomDetailEffect
            if case .retryDelivery = intent {
                guard !record.damaged, !record.confirmed else { return ReduceResult(state: next) }
                effect = .retryDelivery(context, record)
            } else {
                effect = .discardDelivery(context, record)
            }
            next.isSending = true
            next.errorMessage = nil
            next.sendingRoomIds.insert(context.roomId)
            return ReduceResult(state: next, effects: [effect])

        case .deliveryDeferred(let context, let record, let message):
            guard next.draftOwners[context.roomId] == context else { return ReduceResult(state: next) }
            next.sendingRoomIds.remove(context.roomId)
            next.inFlightSendDraftsByRoomId.removeValue(forKey: context.roomId)
            next.pendingByRoomId[context.roomId] = record
            guard next.roomId == context.roomId else { return ReduceResult(state: next) }
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.delivery = context
            next.pending = record
            next.errorMessage = message
            next.awaitingReplySince = nil
            return ReduceResult(state: next)

        case .deliveryInvalidated(let context):
            guard next.draftOwners[context.roomId] == context else { return ReduceResult(state: next) }
            next.sendingRoomIds.remove(context.roomId)
            next.inFlightSendDraftsByRoomId.removeValue(forKey: context.roomId)
            next.pendingByRoomId.removeValue(forKey: context.roomId)
            guard next.roomId == context.roomId else { return ReduceResult(state: next) }
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.delivery = nil
            next.pending = nil
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: context.roomId)])

        case .retryRejected(let context, let record, let draft, let message, let hadMaterial):
            guard next.draftOwners[context.roomId] == context else { return ReduceResult(state: next) }
            let targetRoomId = context.roomId
            let previousPending = next.pendingByRoomId[targetRoomId]
            next.sendingRoomIds.remove(targetRoomId)
            next.inFlightSendDraftsByRoomId.removeValue(forKey: targetRoomId)
            next.pendingByRoomId[targetRoomId] = record
            guard next.roomId == targetRoomId else {
                let existingDraft = next.draftsByRoomId[targetRoomId] ?? RoomComposerDraft()
                if existingDraft.composerText.isEmpty && existingDraft.attachments.isEmpty {
                    next.draftsByRoomId[targetRoomId] = draft
                }
                return ReduceResult(state: next)
            }
            var explanation = message
            let matchesPending = next.pending == record || (next.pending == nil && previousPending == record)
            if matchesPending, next.composerText.isEmpty, next.attachments.isEmpty {
                next.composerText = draft.composerText
                next.attachments = draft.attachments
                next.replyTarget = draft.replyTarget
                next.draftsByRoomId[targetRoomId] = draft
                explanation += " 원문을 초안으로 복원했어요. 기존 요청을 지우면 수정할 수 있어요."
                if hadMaterial, next.attachedMaterial == nil {
                    explanation += " 붙였던 자료는 다시 골라 주세요."
                }
            }
            let deferred = reduce(state: next, intent: .deliveryDeferred(context, record, message: explanation))
            return ReduceResult(state: deferred.state, effects: [.fetchRoom(roomId: targetRoomId)])

        case .deliveryDiscarded(let context, let record):
            guard next.draftOwners[context.roomId] == context else { return ReduceResult(state: next) }
            next.sendingRoomIds.remove(context.roomId)
            if next.pendingByRoomId[context.roomId] == record {
                next.pendingByRoomId.removeValue(forKey: context.roomId)
            }
            guard next.roomId == context.roomId else { return ReduceResult(state: next) }
            next.isSending = false
            if next.pending == record { next.pending = nil }
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: context.roomId)])

        case .sendMessage(let now), .resumeRoom(_, let now):
            guard next.pending == nil, let roomId = next.roomId, let room = next.room, room.id == roomId,
                  !next.isSending, !next.sendingRoomIds.contains(roomId) else {
                return ReduceResult(state: next)
            }
            let resume: Bool
            let explicitPrompt: String
            if case .resumeRoom(let prompt, _) = intent {
                guard room.canResume, !next.isLoading else { return ReduceResult(state: next) }
                resume = true
                explicitPrompt = prompt?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            } else {
                guard room.canSendMessage else { return ReduceResult(state: next) }
                resume = false
                explicitPrompt = ""
            }
            let useDraft = explicitPrompt.isEmpty
            let rawText = useDraft ? next.composerText : explicitPrompt
            let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasText = !trimmed.isEmpty
            let attachments = useDraft ? next.attachments : []
            let attachedMaterialRef = useDraft ? next.attachedMaterial?.ref : nil
            guard resume || hasText || !attachments.isEmpty else { return ReduceResult(state: next) }
            if useDraft {
                next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: room)
                next.inFlightSendDraftsByRoomId[roomId] = RoomComposerDraft(
                    composerText: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: attachments
                )
                if let attachedMaterialRef {
                    next.inFlightMaterialRefByRoomId[roomId] = attachedMaterialRef
                } else {
                    next.inFlightMaterialRefByRoomId.removeValue(forKey: roomId)
                }
                next.composerText = ""
                next.attachments = []
                Self.syncDraft(
                    for: roomId,
                    text: "",
                    replyTarget: next.replyTarget,
                    attachments: [],
                    in: &next.draftsByRoomId
                )
            }
            next.sendingRoomIds.insert(roomId)
            next.isSending = true
            next.sendingAttachmentCount = attachments.count
            next.materialSendRefusal = nil
            next.errorMessage = nil
            next.progressStartedAt = now
            next.lastProgressAt = now
            let effect: RoomDetailEffect
            if let attachedMaterialRef {
                let resolvedContent = resume && !hasText ? "계속 진행해 주세요." : rawText
                effect = .postMessageWithMaterial(
                    roomId: roomId,
                    content: resolvedContent,
                    turnSeq: room.turnSeq,
                    targetBotId: nil,
                    attachments: attachments,
                    sendMode: room.isActive ? next.selectedSendMode : nil,
                    resume: resume,
                    deepDrill: useDraft && next.deepDrill ? true : nil,
                    replyTarget: useDraft && next.replyTarget != .auto ? next.replyTarget : nil,
                    materialRef: attachedMaterialRef,
                    delivery: next.delivery
                )
            } else {
                let resolvedContent = resume && !hasText ? "계속 진행해 주세요." : trimmed
                effect = .postMessage(
                    roomId: roomId,
                    content: resolvedContent,
                    turnSeq: room.turnSeq,
                    targetBotId: nil,
                    attachments: attachments,
                    sendMode: room.isActive ? next.selectedSendMode : nil,
                    resume: resume,
                    deepDrill: useDraft && next.deepDrill ? true : nil,
                    replyTarget: useDraft && next.replyTarget != .auto ? next.replyTarget : nil,
                    delivery: next.delivery
                )
            }
            return ReduceResult(state: next, effects: [effect])

        case .messageSent(let received, let explicitRoomId, let detailObserved):
            if !detailObserved { next.receiveDetail(received) }
            let updatedRoom = next.displayedResult(received)
            let targetRoomId = explicitRoomId ?? updatedRoom.id
            next.sendingRoomIds.remove(targetRoomId)
            next.inFlightSendDraftsByRoomId.removeValue(forKey: targetRoomId)
            Self.clearSentMaterial(in: &next, roomId: targetRoomId)
            next.pendingByRoomId.removeValue(forKey: targetRoomId)
            guard next.roomId == targetRoomId else {
                return ReduceResult(state: next)
            }
            next.isSending = false
            next.pending = nil
            next.sendingAttachmentCount = 0
            let mergedRoom = Self.mergeIncomingRoom(
                updatedRoom,
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            next.room = mergedRoom
            next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: mergedRoom)
            if next.composerText.isEmpty && next.attachments.isEmpty {
                next.draftsByRoomId.removeValue(forKey: targetRoomId)
            } else {
                Self.syncDraft(
                    for: targetRoomId,
                    text: next.composerText,
                    replyTarget: next.replyTarget,
                    attachments: next.attachments,
                    in: &next.draftsByRoomId
                )
            }
            next.awaitingReplySince = Self.blocksAwaitingReply(mergedRoom) ? nil : next.lastProgressAt
            if mergedRoom.isActive {
                next.progressGuard.clearRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
            } else if mergedRoom.isCompleted || mergedRoom.isHalted {
                next.liveProgress = nil
                next.progressGuard.markRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
            }
            return ReduceResult(state: next)

        case .sendFailed(let message, let explicitRoomId, let code):
            let targetRoomId = explicitRoomId ?? next.roomId
            if let targetRoomId {
                next.sendingRoomIds.remove(targetRoomId)
                next.inFlightMaterialRefByRoomId.removeValue(forKey: targetRoomId)
                let failedDraft = next.inFlightSendDraftsByRoomId.removeValue(forKey: targetRoomId)
                if next.roomId != targetRoomId {
                    if let failedDraft, !failedDraft.isEmpty {
                        let existingDraft = next.draftsByRoomId[targetRoomId] ?? RoomComposerDraft()
                        next.draftsByRoomId[targetRoomId] = Self.mergeFailedDraft(failedDraft, into: existingDraft)
                    }
                    return ReduceResult(state: next)
                }
                if let failedDraft {
                    let merged = Self.mergeFailedDraft(
                        failedDraft,
                        into: RoomComposerDraft(
                            composerText: next.composerText,
                            replyTarget: next.replyTarget,
                            attachments: next.attachments
                        )
                    )
                    next.composerText = merged.composerText
                    next.attachments = merged.attachments
                    Self.syncDraft(
                        for: targetRoomId,
                        text: next.composerText,
                        replyTarget: next.replyTarget,
                        attachments: next.attachments,
                        in: &next.draftsByRoomId
                    )
                }
            }
            next.isSending = false
            next.sendingAttachmentCount = 0
            next.awaitingReplySince = nil
            next.materialSendRefusal = MaterialSendRefusalKind.parse(code: code)
            next.errorMessage = message
            if let targetRoomId,
               code == "room_not_active" || code == "turn_seq_conflict" || code == "room_sender_changed" {
                next.isLoading = true
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: targetRoomId)])
            }
            return ReduceResult(state: next)

        case .stopRoom:
            guard let roomId = next.roomId, !next.isStopping, !next.stoppingRoomIds.contains(roomId) else {
                return ReduceResult(state: next)
            }
            next.stoppingRoomIds.insert(roomId)
            next.isStopping = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.postStop(roomId: roomId)])

        case .stopBot(let botId):
            guard let roomId = next.roomId, !next.isStopping, !next.stoppingRoomIds.contains(roomId) else {
                return ReduceResult(state: next)
            }
            let cleanBotId = botId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cleanBotId.isEmpty else { return ReduceResult(state: next) }
            next.stoppingRoomIds.insert(roomId)
            next.isStopping = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.postStopBot(roomId: roomId, botId: cleanBotId)])

        case .roomStopped(let updatedRoom, let explicitRoomId, let stamp):
            let targetRoomId = explicitRoomId ?? updatedRoom.id
            if updatedRoom.id == targetRoomId { next.receiveDetail(updatedRoom, stamp: stamp) }
            next.stoppingRoomIds.remove(targetRoomId)
            guard next.roomId == targetRoomId else {
                return ReduceResult(state: next)
            }
            next.isStopping = false
            guard updatedRoom.id == targetRoomId else { return ReduceResult(state: next) }
            if let live = next.room, live.id == updatedRoom.id, live.turnSeq > updatedRoom.turnSeq {
                return ReduceResult(state: next)
            }
            let mergedRoom = Self.mergeIncomingRoom(
                next.displayedResult(updatedRoom),
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            next.room = mergedRoom
            Self.reconcileDraft(in: &next)
            next.liveProgress = nil
            next.progressStartedAt = nil
            next.awaitingReplySince = nil
            next.progressGuard.markRoomChainTerminal(roomId: mergedRoom.id, chainId: mergedRoom.activeChainId)
            return ReduceResult(state: next)

        case .stopFailed(let message, let explicitRoomId):
            let targetRoomId = explicitRoomId ?? next.roomId
            if let targetRoomId {
                next.stoppingRoomIds.remove(targetRoomId)
                if next.roomId != targetRoomId {
                    return ReduceResult(state: next)
                }
            }
            next.isStopping = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .commitOwnerCard(let cardId, let actionKind, let optionId, let params, let now):
            guard let roomId = next.roomId else {
                return ReduceResult(state: next)
            }
            let roomCommitting = next.committingCardIdsByRoomId[roomId] ?? []
            guard !next.committingCardIds.contains(cardId), !roomCommitting.contains(cardId),
                  !next.settledElsewhereCardIds.contains(cardId) else {
                return ReduceResult(state: next)
            }
            if let existingCard = next.room?.ownerCards.first(where: { $0.cardId == cardId }),
               !existingCard.isActionable(at: now)
            {
                return ReduceResult(state: next)
            }
            next.committingCardIds.insert(cardId)
            var updatedSet = roomCommitting
            updatedSet.insert(cardId)
            next.committingCardIdsByRoomId[roomId] = updatedSet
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

        case .ownerCardCommitted(let cardId, let result, let explicitRoomId, let detailObserved):
            let targetRoomId = explicitRoomId ?? result.room.id
            if !detailObserved, result.room.id == targetRoomId { next.receiveDetail(result.room) }
            next.closeCard(cardId, in: targetRoomId) { $0.settling(cardId: cardId, from: result.room) }
            Self.clearCommittingCard(cardId, for: targetRoomId, in: &next.committingCardIdsByRoomId)
            guard next.roomId == targetRoomId else {
                return ReduceResult(state: next)
            }
            let priorCard = next.room?.ownerCards.first { $0.cardId == cardId }
            next.committingCardIds.remove(cardId)
            next.room = Self.mergeIncomingRoom(
                next.displayedResult(result.room).settling(cardId: cardId, from: result.room),
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            Self.reconcileDraft(in: &next)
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
                if execution.requiresHumanConfirmation && !execution.isAfDelegated {
                    next.pendingCommitHandoff = execution
                }
                next.commitStatusBanner = execution.settledFeedbackKo
            }
            return ReduceResult(state: next)

        case .ownerCardCommitSettledRemotely(let cardId, let settledStatus, let message, let explicitRoomId):
            let targetRoomId = explicitRoomId ?? next.roomId
            if let targetRoomId {
                next.closeCard(cardId, in: targetRoomId) { $0.settling(cardId: cardId, status: settledStatus) }
                Self.clearCommittingCard(cardId, for: targetRoomId, in: &next.committingCardIdsByRoomId)
                if next.roomId != targetRoomId {
                    return ReduceResult(state: next)
                }
            }
            next.committingCardIds.remove(cardId)
            next.errorMessage = message
            next.room = next.room?.settling(cardId: cardId, status: settledStatus)
            let effects: [RoomDetailEffect] = next.roomId.map { [.fetchRoom(roomId: $0)] } ?? []
            return ReduceResult(state: next, effects: effects)

        case .ownerCardAlreadySettled(let cardId, let targetRoomId):
            next.closeCard(cardId, in: targetRoomId) { $0.settling(cardId: cardId) }
            Self.clearCommittingCard(cardId, for: targetRoomId, in: &next.committingCardIdsByRoomId)
            guard next.roomId == targetRoomId else {
                return ReduceResult(state: next)
            }
            next.committingCardIds.remove(cardId)
            next.settledElsewhereCardIds.insert(cardId)
            next.errorMessage = "이미 처리된 카드입니다."
            return ReduceResult(state: next, effects: [.fetchRoom(roomId: targetRoomId)])

        case .ownerCardCommitFailed(let cardId, let message, let explicitRoomId):
            let targetRoomId = explicitRoomId ?? next.roomId
            if let targetRoomId {
                Self.clearCommittingCard(cardId, for: targetRoomId, in: &next.committingCardIdsByRoomId)
                if next.roomId != targetRoomId {
                    return ReduceResult(state: next)
                }
            }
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

        case .observedDetail(let room, let forDisplay, let stamp, let membersOnly):
            if forDisplay {
                next.receiveDetail(room, stamp: stamp, membersOnly: membersOnly)
            } else {
                next.observeMembers(room)
            }
            return ReduceResult(state: next)

        case .observedRooms(let rooms, let stamp):
            next.observeList(rooms, stamp: stamp)
            return ReduceResult(state: next)

        case .readMembers(let roomId, let request):
            guard let room = next.room, next.roomId == roomId, room.id == roomId else {
                return ReduceResult(state: next)
            }
            next.memberRead = RoomMemberRead(id: request, opening: room)
            next.memberSaveError = nil
            return ReduceResult(state: next, effects: [.fetchMembers(roomId: roomId, request: request)])

        case .closeMembers(let request):
            if next.memberRead?.id == request { next.memberRead = nil }
            return ReduceResult(state: next)

        case .receivedMembers(let request, let incoming, let detailObserved):
            guard var read = next.memberRead, read.id == request, !read.failed, read.source == nil,
                  let live = next.room, live.id == read.opening.id, next.roomId == live.id else {
                return ReduceResult(state: next)
            }
            guard let incoming, read.accepts(incoming), incoming.turnSeq >= live.turnSeq else {
                next.memberRead?.failed = true
                return ReduceResult(state: next)
            }
            if !detailObserved { next.receiveDetail(incoming, membersOnly: true) }
            let displayed = next.displayedResult(incoming)
            guard displayed.matchesMemberEdit(incoming) else {
                next.memberRead?.failed = true
                return ReduceResult(state: next)
            }
            if !live.matchesMemberEdit(incoming) {
                next.room = Self.mergeIncomingRoom(
                    displayed, into: live, hasMoreMessages: next.hasMoreMessages, nextBeforeSeq: next.nextBeforeSeq
                )
                next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: displayed)
                Self.syncDraft(
                    for: live.id, text: next.composerText, replyTarget: next.replyTarget,
                    attachments: next.attachments, in: &next.draftsByRoomId
                )
            }
            read.source = incoming
            read.observed = nil
            read.changed = false
            next.memberRead = read
            next.needsMemberRefresh = false
            return ReduceResult(state: next)

        case .updateMembers(let name, let botIds, let mode, let request):
            guard let read = next.memberRead, request == read.id, let source = read.source,
                  let roomId = next.roomId, roomId == source.id, !next.isUpdatingMembers else {
                return ReduceResult(state: next)
            }
            guard !read.changed, !next.needsMemberRefresh, next.room?.matchesMemberEdit(source) == true else {
                next.memberSaveError = "편집 중 그룹 대화가 바뀌었어요. 입력한 내용은 이 창에 남아 있어요."
                next.memberSaveRevision += 1
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])
            }
            var seen = Set<String>()
            let uniqueBots = botIds
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty && seen.insert($0).inserted }
            guard uniqueBots.count >= 2 else {
                next.errorMessage = "그룹 대화에는 봇을 2명 이상 선택해야 합니다."
                return ReduceResult(state: next)
            }
            let nextCoordinator: String?
            if let existing = next.room?.coordinatorBotId, uniqueBots.contains(existing) {
                nextCoordinator = existing
            } else {
                nextCoordinator = uniqueBots.first
            }
            let membersChanged = uniqueBots != source.editableMemberIds
            next.isUpdatingMembers = true
            next.memberSaves[roomId] = read
            next.memberSaveError = nil
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [
                    .patchRoom(
                        request: request,
                        source: source,
                        name: name == source.name ? nil : name,
                        botIds: membersChanged ? uniqueBots : nil,
                        mode: mode == source.mode ? nil : mode,
                        coordinatorBotId: membersChanged || mode != source.mode ? nextCoordinator : nil
                    )
                ]
            )

        case .roomUpdated(let updatedRoom, let request):
            let targetRoomId = updatedRoom.id
            guard next.memberSaves[targetRoomId]?.id == request else { return ReduceResult(state: next) }
            let save = next.memberSaves.removeValue(forKey: targetRoomId)
            guard next.roomId == targetRoomId else {
                if let save, !save.changed, updatedRoom.turnSeq >= (save.source ?? save.opening).turnSeq {
                    next.receiveDetail(updatedRoom)
                }
                return ReduceResult(state: next)
            }
            next.isUpdatingMembers = false
            let ownsEditor = request == nil || next.memberRead?.id == request
            if ownsEditor {
                next.memberSaveRevision += 1
                next.memberSaveError = nil
            }
            if let save {
                if !ownsEditor, let fresh = next.memberRead?.source,
                   fresh.turnSeq > max(updatedRoom.turnSeq, (save.source ?? save.opening).turnSeq) {
                    return ReduceResult(state: next, effects: [.fetchRoom(roomId: targetRoomId)])
                }
                let live = next.room
                let stale = live.map { $0.turnSeq > updatedRoom.turnSeq } ?? false
                let tied = live.map { $0.turnSeq == updatedRoom.turnSeq && (!$0.matchesMemberEdit(updatedRoom) || !ownsEditor) } ?? false
                if save.changed || stale || tied || live == nil || updatedRoom.turnSeq < (save.source ?? save.opening).turnSeq {
                    next.needsMemberRefresh = true
                    return ReduceResult(state: next, effects: [.fetchRoom(roomId: targetRoomId)])
                }
            }
            next.receiveDetail(updatedRoom)
            let mergedRoom = Self.mergeIncomingRoom(
                updatedRoom,
                into: next.room,
                hasMoreMessages: next.hasMoreMessages,
                nextBeforeSeq: next.nextBeforeSeq
            )
            next.room = mergedRoom
            next.replyTarget = Self.reconcileReplyTarget(next.replyTarget, against: mergedRoom)
            Self.syncDraft(
                for: targetRoomId,
                text: next.composerText,
                replyTarget: next.replyTarget,
                attachments: next.attachments,
                in: &next.draftsByRoomId
            )
            return ReduceResult(state: next)

        case .updateFailed(let message, let request, let conflict):
            guard let roomId = next.memberSaves.first(where: { $0.value.id == request })?.key else {
                return ReduceResult(state: next)
            }
            let submitted = next.memberSaves.removeValue(forKey: roomId)
            guard roomId == next.roomId else { return ReduceResult(state: next) }
            next.isUpdatingMembers = false
            guard next.memberRead?.id == request else {
                if next.memberRead == nil { next.errorMessage = message }
                if conflict {
                    if let submitted, let fresh = next.memberRead?.source,
                       fresh.turnSeq > (submitted.source ?? submitted.opening).turnSeq {
                        return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])
                    }
                    next.needsMemberRefresh = true
                    return ReduceResult(state: next, effects: [.fetchRoom(roomId: roomId)])
                }
                return ReduceResult(state: next)
            }
            if conflict { next.memberRead?.changed = true }
            next.memberSaveRevision += 1
            next.memberSaveError = message
            next.errorMessage = message
            if conflict, let id = next.roomId {
                next.needsMemberRefresh = true
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: id)])
            }
            return ReduceResult(state: next)

        case .realtimeEvent(let event, let receivedAt):
            if case .roomUpdated(let patch) = event, let save = next.memberSaves[patch.roomId],
               let source = save.source, !save.changed, (patch.turnSeq ?? source.turnSeq) >= source.turnSeq {
                next.observeMembers(source.applying(patch))
            }
            guard let currentRoomId = next.roomId, event.roomId == currentRoomId else {
                return ReduceResult(state: next)
            }
            let projected: RoomSummary?
            switch event {
            case .roomUpdated, .roomMessage, .roomCompleted, .roomHalted:
                projected = next.room.map { next.displayedResult($0) }
            case .roomProgress, .resync: projected = next.room
            }
            if case .roomCompleted(_, let chainId, _, let sequence, _) = event, let room = projected {
                if let sequence, sequence < room.turnSeq {
                    return ReduceResult(state: next)
                }
                if let chainId, let current = room.replyChainId, chainId != current,
                   (sequence ?? room.turnSeq) <= room.turnSeq {
                    return ReduceResult(state: next)
                }
            }
            next.room = projected
            applyRealtimeEvent(event, receivedAt: receivedAt, to: &next)
            Self.reconcileDraft(in: &next)
            let memberPatch: Bool
            if case .roomUpdated(let patch) = event {
                memberPatch = (patch.turnSeq ?? projected?.turnSeq ?? 0) >= (projected?.turnSeq ?? 0) &&
                    (patch.members != nil || patch.name != nil || patch.mode != nil)
            } else {
                memberPatch = false
            }
            if let room = next.room {
                if memberPatch {
                    next.receiveDetail(room, membersOnly: true)
                } else if projected?.turnSeq != room.turnSeq {
                    next.observeMembers(room)
                }
            }
            switch event {
            case .roomMessage, .roomUpdated:
                next.room?.replyProgress = nil
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: currentRoomId)])
            case .roomCompleted:
                next.room?.replyProgress = nil
                if next.isLoading || next.room?.isCompleted != true {
                    return ReduceResult(state: next, effects: [.fetchRoom(roomId: currentRoomId)])
                }
                return ReduceResult(state: next, effects: [.fetchCompletedUsage(roomId: currentRoomId)])
            default: break
            }
            if case .resync = event {
                next.isLoading = true
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: currentRoomId)])
            }
            if case .roomHalted = event {
                next.isLoading = true
                return ReduceResult(state: next, effects: [.fetchRoom(roomId: currentRoomId)])
            }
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
        case .resync:
            state.room?.replyProgress = nil
        case .roomMessage(_, let chainId, let nextState, let turnSeq, let message):
            if let existing = state.room {
                if let turnSeq, turnSeq < existing.turnSeq {
                    state.room = existing.withMessages(existing.appendingMessage(message).messages)
                } else {
                    state.room = existing.appendingMessage(message, state: nextState, turnSeq: turnSeq, chainId: chainId)
                }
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
                if let sequence = patch.turnSeq, sequence < existing.turnSeq { return }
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

    private static func reconcileDraft(in state: inout RoomDetailState) {
        guard let room = state.room, case .bot = state.replyTarget else { return }
        let target = reconcileReplyTarget(state.replyTarget, against: room)
        guard target != state.replyTarget else { return }
        state.replyTarget = target
        syncDraft(
            for: room.id, text: state.composerText, replyTarget: target,
            attachments: state.attachments, in: &state.draftsByRoomId
        )
    }

    private static func reconcileReplyTarget(
        _ target: RoomReplyTarget,
        against room: RoomSummary
    ) -> RoomReplyTarget {
        guard case .bot(let botId, _) = target else { return target }
        guard room.isActiveMemberBot(botId) else { return .auto }
        return target
    }

    private static func syncDraft(
        for roomId: String,
        text: String,
        replyTarget: RoomReplyTarget,
        attachments: [ChatAttachmentDraft],
        in drafts: inout [String: RoomComposerDraft]
    ) {
        let draft = RoomComposerDraft(composerText: text, replyTarget: replyTarget, attachments: attachments)
        if draft.isEmpty {
            drafts.removeValue(forKey: roomId)
        } else {
            drafts[roomId] = draft
        }
    }

    private static func clearSentMaterial(in state: inout RoomDetailState, roomId: String) {
        guard let sentRef = state.inFlightMaterialRefByRoomId.removeValue(forKey: roomId) else { return }
        if state.attachedMaterialByRoomId[roomId]?.ref == sentRef {
            state.attachedMaterialByRoomId.removeValue(forKey: roomId)
        }
        if state.roomId == roomId && state.attachedMaterial?.ref == sentRef {
            state.attachedMaterial = nil
            state.materialSendRefusal = nil
        }
    }

    private static func mergeFailedDraft(
        _ failed: RoomComposerDraft,
        into current: RoomComposerDraft
    ) -> RoomComposerDraft {
        let mergedText: String
        if failed.composerText.isEmpty {
            mergedText = current.composerText
        } else if current.composerText.isEmpty {
            mergedText = failed.composerText
        } else if current.composerText.contains(failed.composerText) {
            mergedText = current.composerText
        } else {
            mergedText = "\(failed.composerText)\n\(current.composerText)"
        }
        let existingIds = Set(current.attachments.map(\.id))
        let missingAttachments = failed.attachments.filter { !existingIds.contains($0.id) }
        let mergedAttachments = missingAttachments + current.attachments
        return RoomComposerDraft(
            composerText: mergedText,
            replyTarget: current.replyTarget,
            attachments: mergedAttachments
        )
    }

    private static func clearCommittingCard(
        _ cardId: String,
        for roomId: String,
        in map: inout [String: Set<String>]
    ) {
        guard var current = map[roomId] else { return }
        current.remove(cardId)
        if current.isEmpty {
            map.removeValue(forKey: roomId)
        } else {
            map[roomId] = current
        }
    }

    private static func mergeIncomingRoom(
        _ incoming: RoomSummary,
        into existing: RoomSummary?,
        hasMoreMessages: Bool,
        nextBeforeSeq: String?
    ) -> RoomSummary {
        guard let existing, existing.id == incoming.id else {
            return incoming
        }
        guard hasMoreMessages,
              let rawCursor = nextBeforeSeq?.trimmingCharacters(in: .whitespacesAndNewlines),
              let cursorSeq = Int(rawCursor) else {
            return incoming.mergingMessages(from: existing.messages)
        }
        let existingIds = Set(existing.messages.map(\.messageId))
        let minLoadedSeq = existing.messages.map(\.turnSeq).min().map { min($0, cursorSeq) } ?? cursorSeq
        let windowedIncoming = incoming.messages.filter { msg in
            msg.turnSeq >= minLoadedSeq || existingIds.contains(msg.messageId)
        }
        return incoming.withMessages(windowedIncoming).mergingMessages(from: existing.messages)
    }

    private static func pagesOverlapOrContiguous(
        existing: [RoomMessage],
        incoming: [RoomMessage]
    ) -> Bool {
        guard !existing.isEmpty, !incoming.isEmpty else { return true }
        let existingIds = Set(existing.map(\.messageId))
        if incoming.contains(where: { existingIds.contains($0.messageId) }) {
            return true
        }
        guard let existingMaxSeq = existing.map(\.turnSeq).max(),
              let incomingMinSeq = incoming.map(\.turnSeq).min() else {
            return true
        }
        return incomingMinSeq <= existingMaxSeq + 1
    }
}
