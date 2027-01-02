import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import Foundation
import Observation
import SwiftUI
#if canImport(UserNotifications)
import UserNotifications
#endif

public struct DeskRealtimeSnapshot: Sendable, Equatable {
    public var workflowRevision: UInt64 = 0
    public var workflowByBotId: [String: UInt64] = [:]
    public var scheduleRevision: UInt64 = 0
    public var scheduleByBotId: [String: UInt64] = [:]
    public var automationRevision: UInt64 = 0
    public var automationByBotId: [String: UInt64] = [:]
    public var botMemoryRevision: UInt64 = 0
    public var botMemoryByBotId: [String: UInt64] = [:]
    public var botDashboardRevision: UInt64 = 0
    public var botDashboardByBotId: [String: UInt64] = [:]
    public var connectorRevision: UInt64 = 0
    public var channelTicketRevision: UInt64 = 0
    public var personalActionRevision: UInt64 = 0
    public var providersRevision: UInt64 = 0
    public var settingsRevision: UInt64 = 0

    public init() {}

    public func workflowToken(for botId: String?) -> UInt64 {
        workflowRevision &+ (botId.flatMap { workflowByBotId[$0] } ?? 0)
    }

    public var scheduleAnyToken: UInt64 {
        scheduleRevision &+ scheduleByBotId.values.reduce(0, &+)
    }

    public func botMemoryToken(for botId: String) -> UInt64 {
        botMemoryRevision &+ (botMemoryByBotId[botId] ?? 0)
    }

    public func botDashboardToken(for botId: String) -> UInt64 {
        botDashboardRevision &+ (botDashboardByBotId[botId] ?? 0)
    }

    public mutating func bumpAll() {
        workflowRevision &+= 1
        scheduleRevision &+= 1
        automationRevision &+= 1
        botMemoryRevision &+= 1
        botDashboardRevision &+= 1
        connectorRevision &+= 1
        channelTicketRevision &+= 1
        personalActionRevision &+= 1
        providersRevision &+= 1
        settingsRevision &+= 1
    }
}

@MainActor
@Observable
public final class DeskRealtimeSignals {
    public var snapshot = DeskRealtimeSnapshot()

    public init() {}
}

private struct DeskRealtimeSignalsKey: EnvironmentKey {
    static let defaultValue: DeskRealtimeSnapshot = DeskRealtimeSnapshot()
}

public extension EnvironmentValues {
    var deskRealtimeSignals: DeskRealtimeSnapshot {
        get { self[DeskRealtimeSignalsKey.self] }
        set { self[DeskRealtimeSignalsKey.self] = newValue }
    }
}

public typealias BoardStore = MviStore<BoardState, BoardIntent, BoardEffect>
public typealias InboxStore = MviStore<InboxState, InboxIntent, InboxEffect>
public typealias BotsStore = MviStore<BotsState, BotsIntent, BotsEffect>
public typealias ProjectsStore = MviStore<ProjectsState, ProjectsIntent, ProjectsEffect>
public typealias ConnectionStore = MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>
public typealias HaltStore = MviStore<GlobalHaltState, GlobalHaltIntent, GlobalHaltEffect>
public typealias OrchestratorStore = MviStore<OrchestratorState, OrchestratorIntent, OrchestratorEffect>
public typealias NotificationsStore = MviStore<NotificationsState, NotificationsIntent, NotificationsEffect>
public typealias UsageStore = MviStore<UsageState, UsageIntent, UsageEffect>
public typealias IncidentsStore = MviStore<IncidentsState, IncidentsIntent, IncidentsEffect>
public typealias EvidenceStore = MviStore<EvidenceState, EvidenceIntent, EvidenceEffect>
public typealias HostModeStore = MviStore<HostModeState, HostModeIntent, HostModeEffect>
public typealias QaStore = MviStore<QaState, QaIntent, QaEffect>
public typealias HealthStudioStore = MviStore<HealthStudioState, HealthStudioIntent, HealthStudioEffect>
public typealias RoomDetailStore = MviStore<RoomDetailState, RoomDetailIntent, RoomDetailEffect>

struct BotConnectionScope: Equatable {
    let id: String?
    let environmentId: String?
    let baseURL: URL?
    let scope: MobileScope?
    let pairedGeneration: UInt64
    let generation: Int

    init(profile: RemoteHostProfile?, pairedGeneration: UInt64 = 0, generation: Int) {
        self.id = profile?.id
        self.environmentId = profile?.environmentId
        self.baseURL = profile?.baseURL
        self.scope = profile?.scope
        self.pairedGeneration = pairedGeneration
        self.generation = generation
    }
}

@MainActor
private final class ConnectionEpoch {
    var current = 0
}

@MainActor
final class RoomReadOrder {
    struct Ticket: Equatable {
        var detail = 0
        var usage = 0
    }

    weak var store: RoomDetailStore?
    private var current = Ticket()
    private var receivedUsage: Ticket?
    private var readOrder = 0

    func beginRead() -> RoomReadStamp? {
        readOrder += 1
        return store?.state.readStamp(order: readOrder)
    }

    func finishList(_ rooms: [RoomSummary], started: RoomReadStamp?) -> [RoomSummary] {
        guard let store else { return rooms }
        store.send(.observedRooms(rooms, stamp: started))
        return rooms.map { store.state.displayedResult($0) }
    }

    func start(_ effect: RoomDetailEffect) -> Ticket {
        switch effect {
        case .fetchRoom: current.detail += 1
        case .fetchCompletedUsage: current.usage += 1
        default: break
        }
        return current
    }

    func acceptsUsage(_ ticket: Ticket) -> Bool { current == ticket }

    func acceptsDetail(_ ticket: Ticket) -> Bool { current.detail == ticket.detail }

    func recordUsage(_ ticket: Ticket, snapshot: RoomSummary) {
        guard acceptsUsage(ticket), store?.state.acceptsCompletedUsage(snapshot) == true else { return }
        receivedUsage = ticket
    }

    func observe(
        _ incoming: RoomSummary, from effect: RoomDetailEffect, ticket: Ticket, started: RoomReadStamp? = nil
    ) {
        guard let store else { return }
        let display: Bool
        var membersOnly = false
        switch effect {
        case .fetchRoom(let id):
            display = acceptsDetail(ticket) && id == incoming.id && store.state.roomId == id
        case .fetchMembers(let id, let request):
            display = id == incoming.id && store.state.memberRead?.id == request
            membersOnly = true
        case .patchRoom:
            display = false
        case .fetchCompletedUsage:
            display = acceptsUsage(ticket) && store.state.acceptsCompletedUsage(incoming)
        default:
            display = true
        }
        store.send(.observedDetail(incoming, forDisplay: display, stamp: started, membersOnly: membersOnly))
    }

    func listAfterDetail(_ incoming: RoomSummary, atReceipt: RoomSummary?, current: RoomSummary?) -> RoomSummary? {
        if let current {
            if current.turnSeq > incoming.turnSeq { return nil }
            if current.turnSeq == incoming.turnSeq, atReceipt?.matchesMemberEdit(current) != true {
                let live = store?.state.room
                let firstList = atReceipt == nil && live?.matchesMemberEdit(incoming) == true &&
                    Set(current.editableMemberIds).isSubset(of: incoming.editableMemberIds)
                if !firstList { return incoming.preservingMembers(from: current) }
            }
        } else if atReceipt != nil {
            return nil
        }
        let projected = store?.state.displayedResult(incoming) ?? incoming
        guard projected.turnSeq == incoming.turnSeq else { return nil }
        return projected
    }

    func resolve(_ incoming: RoomSummary, for ticket: Ticket) -> RoomSummary? {
        guard acceptsDetail(ticket), store?.state.roomId == incoming.id else { return nil }
        let live = store?.state.room
        let resolved: RoomSummary
        if current.usage == ticket.usage {
            resolved = incoming
        } else {
            guard let live, let completed = incoming.preservingCompletion(
                from: live, usageReceived: receivedUsage == current
            ) else { return nil }
            resolved = completed
        }
        let projected = store?.state.displayedResult(resolved) ?? resolved
        if let live, live.turnSeq > incoming.turnSeq, live.turnSeq == projected.turnSeq {
            return store?.state.displayedResult(live.withMessages(incoming.messages))
        }
        return projected
    }
}

@MainActor
final class ApprovalAccess {
    private(set) var gate = ApprovalAccessGate()
    var onRevoke: (DomainError) -> Void = { _ in }
    var approvalsBlocked: () -> Bool = { false }
    private var decisions: [UUID: (task: Task<Void, Never>, approves: Bool)] = [:]

    func isCurrent(_ token: ApprovalReadToken) -> Bool {
        gate.isCurrent(token)
    }

    func begin() -> ApprovalReadToken {
        gate.begin()
    }

    func trackDecision(_ id: UUID, task: Task<Void, Never>, approves: Bool, token: ApprovalReadToken) {
        guard gate.isCurrent(token), !(approves && approvalsBlocked()) else { return task.cancel() }
        decisions[id] = (task, approves)
    }

    func finishDecision(_ id: UUID) {
        decisions[id] = nil
    }

    func invalidate() {
        gate.invalidate()
        decisions.values.forEach { $0.task.cancel() }
        decisions.removeAll()
    }

    func cancelApprovalsIfBlocked() {
        guard approvalsBlocked() else { return }
        for (id, entry) in decisions where entry.approves {
            entry.task.cancel()
            decisions[id] = nil
        }
    }

    func revoke(_ token: ApprovalReadToken, _ error: DomainError) {
        guard gate.isCurrent(token) else { return }
        invalidate()
        onRevoke(error)
    }
}
public typealias ProjectSessionStore = MviStore<ProjectSessionState, ProjectSessionIntent, ProjectSessionEffect>
public typealias AccountFailoverStore = MviStore<AccountFailoverState, AccountFailoverIntent, AccountFailoverEffect>
public typealias HostResourcesStore = MviStore<HostResourcesState, HostResourcesIntent, HostResourcesEffect>

@MainActor
public final class AppStores {
    public let board: BoardStore
    public let inbox: InboxStore
    public let bots: BotsStore
    public let roomDetail: RoomDetailStore
    private let roomConnection = ConnectionEpoch()
    private let checklistConnection = ConnectionEpoch()
    private let approvalAccess = ApprovalAccess()

    func resetBotConnection() {
        checklistConnection.current += 1
        bots.send(.resetForConnectionChange)
    }

    func resetRoomConnection() {
        roomConnection.current += 1
        invalidateRealtimeState()
        roomDetail.send(.resetForConnectionChange)
    }
    public let projects: ProjectsStore
    public let projectSession: ProjectSessionStore
    public let connection: ConnectionStore
    public let halt: HaltStore
    public let orchestrator: OrchestratorStore
    public let notifications: NotificationsStore
    public let usage: UsageStore
    public let incidents: IncidentsStore
    public let evidence: EvidenceStore
    public let hostMode: HostModeStore
    public let hostResources: HostResourcesStore
    public let qa: QaStore
    public let healthStudio: HealthStudioStore
    public let accountFailover: AccountFailoverStore
    public let appUpdates: AppUpdateStore
    public let networkReachability: NetworkReachabilityObserver
    public let hostLink: HostLinkMonitor

    public let notificationTaps = NotificationTapInbox()

    public let roomRealtimeClient: any RoomRealtimeClient
    public let realtimeSignals = DeskRealtimeSignals()
    private let invalidateRealtimeState: @Sendable () -> Void
    private let clearSnapshotCache: (@Sendable () -> Void)?
    private let biometrics: any BiometricAuthenticator
    private let signer: any BiometricSigner
    let composerModelRepository: any ComposerModelRepository & ComposerUsageRepository & SessionCompactionPolicyRepository
    let botRepo: any BotRepository
    let projectRepo: any ProjectRepository
    let inboxRepo: any InboxRepository
    private let evidenceRepo: any EvidenceRepository
    private let pushSync: PushRegistrationCoordinator
    private let qaRepo: any QaRepository
    private let clearRealtimeConnectionId: @Sendable () -> Void
    let searchHitSessionStore: @MainActor (@escaping SessionDetailFetch) -> ProjectSessionStore
    private var connectionBoundary = ConnectionBoundaryTracker()
    private var lastBotScope: MobileScope?
    private var inboxBoundary: InboxBoundaryTracker
    #if canImport(UserNotifications)
    private var alertDelegate: ForegroundAlertDelegate?
    #endif

    static func handleFetchCompletedUsageEffect(
        roomId: String,
        roomRepo: LiveAgentFlowRepository,
        onDetail: (@MainActor @Sendable (RoomSummary) -> Void)? = nil,
        isCurrent: @escaping @MainActor () -> Bool,
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void,
        dispatch: @escaping @MainActor (RoomDetailIntent) -> Void
    ) async {
        do {
            let snapshot = try await roomRepo.loadRoom(roomId: roomId, isCompletionRefresh: true, onDetail: onDetail).room
            guard isCurrent() else { return }
            dispatch(.completedUsageLoaded(snapshot))
        } catch {
            guard isCurrent() else { return }
            notifyIfUnauthorized(error)
        }
    }

    static func handleFetchBotMessagesEffect(
        botId: String,
        conversationId: String? = nil,
        generation: Int? = nil,
        botRepo: any BotRepository,
        isCurrent: @escaping @MainActor () -> Bool = { true },
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void,
        dispatch: @escaping @MainActor (BotsIntent) -> Void
    ) async {
        guard isCurrent() else { return }
        do {
            let thread = try await botRepo.fetchBotMessages(botId: botId, conversationId: conversationId)
            guard isCurrent() else { return }
            dispatch(
                .botMessagesLoaded(
                    botId: botId,
                    requestedConversationId: conversationId,
                    generation: generation,
                    thread: thread
                )
            )
        } catch let error as DomainError {
            guard isCurrent() else { return }
            if case .serverRefused(let code, _) = error, code == "http_404" {
                dispatch(
                    .botMessagesFailed(
                        botId: botId,
                        requestedConversationId: conversationId,
                        generation: generation,
                        message: Self.errorMessage(error),
                        isNotFound: true
                    )
                )
                return
            }
            notifyIfUnauthorized(error)
            dispatch(
                .botMessagesFailed(
                    botId: botId,
                    requestedConversationId: conversationId,
                    generation: generation,
                    message: Self.errorMessage(error),
                    isNotFound: false
                )
            )
        } catch {
            guard isCurrent() else { return }
            notifyIfUnauthorized(error)
            dispatch(
                .botMessagesFailed(
                    botId: botId,
                    requestedConversationId: conversationId,
                    generation: generation,
                    message: Self.errorMessage(error),
                    isNotFound: false
                )
            )
        }
    }

    static func handlePostResumeRecoveryEffect(
        sessionId: String,
        scope: MobileScope? = .standard,
        botRepo: any BotRepository,
        isCurrent: @escaping @MainActor () -> Bool = { true },
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void,
        dispatch: @escaping @MainActor (BotsIntent) -> Void
    ) async {
        guard isCurrent() else { return }
        guard scope == .standard else {
            dispatch(
                .sessionRecoveryFailed(
                    sessionId: sessionId,
                    message: "보기 전용으로 연결된 기기에서는 세션을 재개할 수 없습니다."
                )
            )
            return
        }
        do {
            let outcome = try await botRepo.resumeSessionRecovery(sessionId: sessionId)
            guard isCurrent() else { return }
            guard outcome.ok, outcome.sessionId.utf8.elementsEqual(sessionId.utf8) else {
                dispatch(.sessionRecoveryFailed(sessionId: sessionId, message: "세션 재개 요청을 확인하지 못했습니다."))
                return
            }
            dispatch(.sessionRecoveryResumed(outcome))
        } catch {
            guard isCurrent() else { return }
            notifyIfUnauthorized(error)
            dispatch(.sessionRecoveryFailed(sessionId: sessionId, message: Self.errorMessage(error)))
        }
    }

    static func handlePostBotConversationStopEffect(
        key: BotStopKey,
        requestId: Int,
        scope: MobileScope?,
        botRepo: any BotRepository,
        isCurrent: @escaping @MainActor () -> Bool = { true },
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void,
        dispatch: @escaping @MainActor (BotsIntent) -> Void
    ) async {
        guard isCurrent() else { return }
        guard scope == .standard else {
            dispatch(
                .botConversationStopFailed(
                    key: key,
                    requestId: requestId,
                    message: "읽기 전용 기기에서는 대화 답변을 멈출 수 없습니다."
                )
            )
            return
        }
        do {
            try await botRepo.stopBotConversation(
                botId: key.target.botId,
                conversationId: key.target.conversationId
            )
            guard isCurrent() else { return }
            dispatch(.botConversationStopAccepted(key: key, requestId: requestId))
        } catch {
            guard isCurrent() else { return }
            notifyIfUnauthorized(error)
            dispatch(
                .botConversationStopFailed(
                    key: key,
                    requestId: requestId,
                    message: Self.errorMessage(error)
                )
            )
        }
    }

    static func startSend(
        _ approval: ApprovalRequest,
        connection: Int,
        attempt: Int,
        access: ApprovalAccess,
        host: @escaping @MainActor () -> RemoteHostProfile?,
        repository: any OutboundSendRepository,
        dispatch: @escaping @MainActor (InboxIntent) -> Void
    ) {
        let token = access.begin()
        let id = UUID()
        let task = Task {
            defer { access.finishDecision(id) }
            guard access.isCurrent(token) else { return }
            do {
                let result = try await OutboundSendEffect.run(approval, host: host(), repository: repository)
                guard access.isCurrent(token) else { return }
                dispatch(.sendSettled(approvalId: approval.id, result: result, connection: connection, attempt: attempt))
            } catch {
                access.revoke(token, .unauthorized)
            }
        }
        access.trackDecision(id, task: task, approves: false, token: token)
    }

    public convenience init() {
        self.init(receivesSystemNotifications: true)
    }

    init(receivesSystemNotifications: Bool) {
        let container = Container.shared
        let selfRoomConnection = roomConnection
        let projectRepo = container.projectRepository()
        let inboxRepo = container.inboxRepository()
        let sendRepo = container.outboundSendRepository()
        let botRepo = container.botRepository()
        let connectionRepo = container.connectionRepository()
        let estopRepo = container.estopRepository()
        let boardRepo = container.boardRepository()
        let notificationRepo = container.notificationRepository()
        let usageRepo = container.usageRepository()
        let incidentRepo = container.incidentRepository()
        let evidenceRepo = container.evidenceRepository()
        let deviceRepo = container.deviceRepository()
        let biometrics = container.biometricAuthenticator()
        let pushRepo = container.pushRegistrationRepository()
        let hostModeRepo = container.hostModeRepository()
        let qaRepo = container.qaRepository()
        let healthStudioRepo = container.healthStudioRepository()
        let accountFailoverRepo = container.accountFailoverRepository()
        let signer = container.biometricSigner()
        let roomRealtimeClient = container.roomRealtimeClient()
        let apiClient = container.apiClient()
        let clearRealtimeConnectionId: @Sendable () -> Void = {
            apiClient.connectionIdStore.clearAll()
        }
        let invalidateRealtimeState: @Sendable () -> Void = {
            apiClient.connectionIdStore.clearAll()
            apiClient.clearSnapshotCache()
            if let liveRealtime = roomRealtimeClient as? LiveDeskRoomRealtimeClient {
                liveRealtime.invalidateHub()
            }
        }
        self.roomRealtimeClient = roomRealtimeClient
        self.clearRealtimeConnectionId = clearRealtimeConnectionId
        self.invalidateRealtimeState = invalidateRealtimeState
        self.clearSnapshotCache = { apiClient.clearSnapshotCache() }
        self.biometrics = biometrics
        self.signer = signer
        self.composerModelRepository = container.liveRepository()
        self.botRepo = botRepo
        self.projectRepo = projectRepo
        self.inboxRepo = inboxRepo
        self.evidenceRepo = evidenceRepo
        let pushSync = PushRegistrationCoordinator(pushRepo: pushRepo)
        self.pushSync = pushSync
        self.qaRepo = qaRepo
        self.appUpdates = AppUpdateStoreFactory.make()
        self.networkReachability = NetworkReachabilityObserver()
        let readStore = ReadNotificationStore()
        let qaAnchorStore = QaResumeAnchorStore()
        let approvalAlerts = ApprovalAlertService()

        let loadApprovals = LoadPendingApprovalsUseCase(repository: inboxRepo)
        let resolveApproval = ResolveApprovalUseCase(repository: inboxRepo, biometrics: biometrics)
        let pairRemoteHost = PairRemoteHostUseCase(repository: connectionRepo)
        let haltUseCase = GlobalHaltUseCase(repository: estopRepo, signer: signer)
        let createRoomUseCase = CreateRoomUseCase(repository: botRepo)
        let deleteBotUseCase = DeleteBotUseCase(repository: botRepo)

        let connection = Self.makeConnectionStore(
            connectionRepo: connectionRepo,
            deviceRepo: deviceRepo,
            pushRepo: pushRepo,
            signer: signer,
            pairRemoteHost: pairRemoteHost,
            pushSync: pushSync
        )
        self.connection = connection
        self.inboxBoundary = InboxBoundaryTracker(connection.state)

        let notifyIfUnauthorized: @MainActor (Error) -> Void = { error in
            if case DomainError.unauthorized = error {
                clearRealtimeConnectionId()
                TurnJumpBookmarkStore.shared.handleAuthRevocation()
                connection.send(.sessionUnauthorized)
            } else if case DomainError.serverRefused(let code, _) = error,
                      code == "mobile_readonly" || code == "readonly_forbidden" || code == "forbidden_origin" || code == "token_revoked" {
                clearRealtimeConnectionId()
                if code == "forbidden_origin" || code == "token_revoked" {
                    TurnJumpBookmarkStore.shared.handleAuthRevocation()
                }
            }
        }
        if let liveRealtime = roomRealtimeClient as? LiveDeskRoomRealtimeClient {
            liveRealtime.setUnauthorizedHandler { [weak connection] profileId in
                Task { @MainActor in
                    guard let connection, connection.state.activeProfile?.id == profileId else { return }
                    invalidateRealtimeState()
                    connection.send(.sessionUnauthorized)
                }
            }
        }

        let currentHost: @MainActor () -> String? = { connection.state.computerKey }

        let access = approvalAccess
        let inbox = InboxStore(initialState: InboxState(), reducer: InboxReducer()) { effect, dispatch in
            if case .executeSend(let approval, let generation, let attempt) = effect {
                return Self.startSend(
                    approval, connection: generation, attempt: attempt, access: access,
                    host: { connection.state.activeProfile }, repository: sendRepo, dispatch: dispatch
                )
            }
            let token = access.begin()
            let decisionId = UUID()
            let task = Task {
                switch effect {
                case .fetchApprovals(let generation):
                    guard access.isCurrent(token) else { return }
                    do {
                        let result = try await loadApprovals.executeWithWarning()
                        guard access.isCurrent(token) else { return }
                        dispatch(.loadedWithWarning(result.approvals, toolApprovalsWarning: result.toolApprovalsWarning, generation: generation))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        access.revoke(token, error)
                    } catch {
                        guard access.isCurrent(token) else { return }
                        dispatch(.loadFailed(Self.errorMessage(error), generation: generation, unauthorized: false))
                    }
                case .observeApprovals(let approvals):
                    guard access.isCurrent(token) else { return }
                    await approvalAlerts.observe(approvals, isCurrent: { access.isCurrent(token) })
                case .sessionUnauthorized:
                    connection.send(.sessionUnauthorized)
                case .executeDecision(let approval, let decision, let reason, let connection, let attempt):
                    defer { access.finishDecision(decisionId) }
                    guard access.isCurrent(token) else { return }
                    let key = ApprovalDraftKey(approval: approval)
                    guard decision == .deny || (!access.approvalsBlocked() && !Task.isCancelled) else {
                        return dispatch(.decisionFailed(key: key, message: Self.approvalStoppedMessage, connection: connection, attempt: attempt))
                    }
                    do {
                        let outcome = try await resolveApproval.execute(approval: approval, decision: decision, denialReason: reason)
                        guard access.isCurrent(token) else { return }
                        if let code = outcome.refusalCode, DomainError.approvalAccessCodes.contains(code) {
                            return access.revoke(token, .serverRefused(code: code, message: outcome.message))
                        }
                        dispatch(.decisionSubmitted(outcome, key: key, connection: connection, attempt: attempt))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        access.revoke(token, error)
                    } catch {
                        guard access.isCurrent(token) else { return }
                        let interrupted = error is CancellationError || Task.isCancelled
                        if approval.source == .sessionTool || interrupted { dispatch(.load) }
                        let message = interrupted ? Self.approvalUnconfirmedMessage : Self.errorMessage(error)
                        dispatch(.decisionFailed(key: key, message: message, connection: connection, attempt: attempt))
                    }
                case .executeSend:
                    break
                }
            }
            if case .executeDecision(_, let decision, _, _, _) = effect {
                access.trackDecision(decisionId, task: task, approves: decision != .deny, token: token)
            }
        }
        self.inbox = inbox

        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { effect, dispatch in
            let token = access.begin()
            Task {
                switch effect {
                case .fetchBoard(let generation):
                    guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                    do {
                        let snapshot = try await boardRepo.fetchBoard()
                        guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                        dispatch(.loaded(snapshot, generation: generation))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        access.revoke(token, error)
                        dispatch(.loadDiscarded(generation: generation))
                    } catch {
                        guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                        dispatch(.loadFailed(Self.errorMessage(error), generation: generation))
                    }
                }
            }
        }
        self.board = board
        access.onRevoke = { [weak inbox, weak board] error in
            if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            let message = Self.errorMessage(error)
            inbox?.send(.accessLost(message))
            board?.send(.approvalAccessLost(message))
        }

        let roomReads = RoomReadOrder()
        let checklistEpoch = checklistConnection
        self.bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            let requested = BotConnectionScope(
                profile: connection.state.activeProfile,
                pairedGeneration: connection.state.pairedGeneration,
                generation: checklistEpoch.current
            )
            Task {
                @MainActor func botConnectionIsCurrent() -> Bool {
                    !Task.isCancelled && requested == BotConnectionScope(
                        profile: connection.state.activeProfile,
                        pairedGeneration: connection.state.pairedGeneration,
                        generation: checklistEpoch.current
                    )
                }
                guard scope.isCurrent else { return }
                switch effect {
                case .fetchBots:
                    guard botConnectionIsCurrent() else { return }
                    do {
                        let bots = try await botRepo.fetchBots()
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.loaded(bots))
                    } catch DomainError.noActiveProfile {
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.resetForConnectionChange)
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error)))
                    }
                case .fetchRooms:
                    do {
                        let started = roomReads.beginRead()
                        let rooms = try await botRepo.fetchRooms()
                        guard scope.isCurrent, botConnectionIsCurrent() else { return }
                        dispatch(.roomsLoaded(roomReads.finishList(rooms, started: started)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.detailFailed("룸을 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .fetchDeliverables(let botId):
                    do {
                        dispatch(.deliverablesLoaded(try await botRepo.fetchDeliverables(botId: botId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.detailFailed("산출물을 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .fetchBotDetail(let botId):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        let value = try await botRepo.fetchBotDetail(botId: botId)
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.botDetailLoaded(botId: botId, detail: value))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.detailFailed("봇 상세 정보를 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .dispatchPrompt(let botId, let prompt, let conversationId, let model, let attachments, let deepDrill):
                    do {
                        let result = try await botRepo.sendBotChatMessage(
                            botId: botId,
                            prompt: prompt,
                            conversationId: conversationId,
                            model: model,
                            attachments: attachments,
                            deepDrill: deepDrill,
                            materialRef: nil
                        )
                        dispatch(.promptAccepted(botId: botId, result: result))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.promptFailed(botId: botId, message: Self.errorMessage(error), refusal: MaterialSendRefusalKind.parse(error: error)))
                    }
                case .dispatchPromptWithMaterial(let botId, let prompt, let conversationId, let model, let attachments, let deepDrill, let materialRef):
                    do {
                        let result = try await botRepo.sendBotChatMessage(
                            botId: botId,
                            prompt: prompt,
                            conversationId: conversationId,
                            model: model,
                            attachments: attachments,
                            deepDrill: deepDrill,
                            materialRef: materialRef
                        )
                        dispatch(.promptAccepted(botId: botId, result: result))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.promptFailed(botId: botId, message: Self.errorMessage(error), refusal: MaterialSendRefusalKind.parse(error: error)))
                    }
                case .submitGenUi(let botId, let blockId, let values):
                    do {
                        dispatch(.genUiSubmitted(try await botRepo.submitGenUi(botId: botId, blockId: blockId, values: values)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.genUiFailed(blockId: blockId, message: Self.errorMessage(error)))
                    }
                case .submitGenUiOnHost(let host, let botId, let blockId, let values):
                    let key = GenUiSubmission.storageKey(hostId: host.id, botId: botId, blockId: blockId)
                    do {
                        let submission = try await botRepo.submitGenUi(
                            host: host, botId: botId, blockId: blockId, values: values
                        )
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.genUiSubmitted(submission, key: key))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.genUiFailed(blockId: blockId, message: Self.errorMessage(error), key: key))
                    }
                case .fetchResultChecklist(let botId, let blockId):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        let snapshot = try await botRepo.fetchBotResultChecklist(botId: botId, blockId: blockId)
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.resultChecklistLoaded(snapshot))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.resultChecklistFailed(botId: botId, blockId: blockId, message: Self.errorMessage(error)))
                    }
                case .patchResultChecklistItem(let botId, let blockId, let itemId, let checked, let conversationId):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        let snapshot = try await botRepo.toggleBotResultChecklistItem(
                            botId: botId,
                            blockId: blockId,
                            itemId: itemId,
                            checked: checked,
                            conversationId: conversationId
                        )
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.resultChecklistLoaded(snapshot))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.resultChecklistFailed(botId: botId, blockId: blockId, message: Self.errorMessage(error)))
                    }
                case .fetchMcpInstalls:
                    do {
                        dispatch(.mcpInstallsLoaded(try await botRepo.fetchMcpInstalls()))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.mcpLoadFailed("MCP 연결 목록을 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .patchMcpInstall(let installId, let botId, let enabled):
                    do {
                        let updated = try await botRepo.toggleBotMcpInstall(installId: installId, botId: botId, enabled: enabled)
                        dispatch(.mcpToggled(updated))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.mcpToggleFailed(Self.errorMessage(error)))
                    }
                case .patchBotState(let botId, let active):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        let value = try await botRepo.toggleBotState(botId: botId, active: active)
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.botStateUpdated(value))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.botToggleFailed(Self.errorMessage(error)))
                    }
                case .patchBotRoutine(let botId, let routineId, let paused):
                    do {
                        dispatch(.routineToggled(botId: botId, routine: try await botRepo.toggleBotRoutine(botId: botId, routineId: routineId, paused: paused)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.routineFailed(Self.errorMessage(error)))
                    }
                case .fetchWorkflowRuns(let botId):
                    do {
                        dispatch(.workflowsLoaded(try await botRepo.fetchWorkflowRuns(botId: botId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.workflowFailed("워크플로우 목록을 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .fetchWorkflowHandoffs(let runId):
                    do {
                        dispatch(.handoffsLoaded(runId: runId, handoffs: try await botRepo.fetchWorkflowHandoffs(runId: runId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.workflowFailed("확인 단계 정보를 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .submitWorkflowHandoff(let runId, let handoffId, let decision, let reason):
                    do {
                        let updated = try await botRepo.completeWorkflowHandoff(
                            runId: runId,
                            handoffId: handoffId,
                            decision: decision,
                            reason: reason
                        )
                        dispatch(.workflowHandoffCompleted(updated))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.workflowFailed(Self.errorMessage(error)))
                    }
                case .fetchTemplates(let botId):
                    do {
                        dispatch(.templatesLoaded(try await botRepo.fetchBotTemplates(botId: botId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.templatesFailed(Self.errorMessage(error)))
                    }
                case .fetchConnectors:
                    do {
                        dispatch(.connectorsLoaded(try await botRepo.fetchConnectors()))
                    } catch DomainError.serverRefused(let code, let message) {
                        dispatch(.connectorsFailed(UserFacingCopy.refusalMessageKo(code: code, fallback: message)))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.connectorsFailed("연결 상태를 불러오지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .postBrowserWallResolve(let botId, let action, let runId, let wallAt):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        try await botRepo.resolveBrowserWall(botId: botId, action: action, runId: runId)
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.browserWallResolved(botId: botId, runId: runId, wallAt: wallAt))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.browserWallFailed(botId: botId, runId: runId, wallAt: wallAt, message: Self.errorMessage(error)))
                    }
                case .fetchResumableSessions:
                    do {
                        dispatch(.resumableSessionsLoaded(try await botRepo.fetchResumableSessions()))
                    } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                        dispatch(.resumableSessionsLoaded([]))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.resumableLoadFailed(Self.errorMessage(error)))
                    }
                case .postResumeRecovery(let sessionId):
                    await Self.handlePostResumeRecoveryEffect(
                        sessionId: sessionId,
                        scope: connection.state.activeProfile?.scope,
                        botRepo: botRepo,
                        isCurrent: botConnectionIsCurrent,
                        notifyIfUnauthorized: notifyIfUnauthorized,
                        dispatch: dispatch
                    )
                case .fetchMcpPreview(let projectId, let botId):
                    do {
                        dispatch(.mcpPreviewLoaded(botId: botId, servers: try await botRepo.fetchMcpPreview(projectId: projectId, botId: botId)))
                    } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                        dispatch(.mcpPreviewLoaded(botId: botId, servers: []))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.mcpPreviewFailed(Self.errorMessage(error)))
                    }
                case .fetchBotIntegrations(let botId):
                    do {
                        dispatch(.botIntegrationsLoaded(botId: botId, items: try await botRepo.fetchBotIntegrations(botId: botId)))
                    } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                        dispatch(.botIntegrationsLoaded(botId: botId, items: []))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.botIntegrationsFailed(Self.errorMessage(error)))
                    }
                case .fetchBotAutomations(let botId):
                    do {
                        dispatch(.botAutomationsLoaded(botId: botId, items: try await botRepo.fetchBotAutomations(botId: botId, limit: nil)))
                    } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                        dispatch(.botAutomationsLoaded(botId: botId, items: []))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.botAutomationsFailed(Self.errorMessage(error)))
                    }
                case .fetchBotMessages(let botId, let conversationId, let generation):
                    await Self.handleFetchBotMessagesEffect(
                        botId: botId,
                        conversationId: conversationId,
                        generation: generation,
                        botRepo: botRepo,
                        isCurrent: botConnectionIsCurrent,
                        notifyIfUnauthorized: notifyIfUnauthorized,
                        dispatch: dispatch
                    )
                case .postBotConversationStop(let key, let requestId):
                    await Self.handlePostBotConversationStopEffect(
                        key: key,
                        requestId: requestId,
                        scope: connection.state.activeProfile?.scope,
                        botRepo: botRepo,
                        isCurrent: botConnectionIsCurrent,
                        notifyIfUnauthorized: notifyIfUnauthorized,
                        dispatch: dispatch
                    )
                case .deleteBot(let botId):
                    guard botConnectionIsCurrent() else { return }
                    do {
                        try await deleteBotUseCase.execute(botId: botId)
                        guard botConnectionIsCurrent() else { return }
                        dispatch(.botDeleted(botId: botId))
                    } catch {
                        guard botConnectionIsCurrent() else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.botDeleteFailed(botId: botId, message: Self.errorMessage(error)))
                    }
                case .createRoom(let name, let mode, let botIds, let maxHops, let coordinatorBotId, let starterPrompt):
                    do {
                        let room = try await createRoomUseCase.execute(
                            name: name,
                            mode: mode,
                            botIds: botIds,
                            maxHops: maxHops,
                            coordinatorBotId: coordinatorBotId,
                            starterPrompt: starterPrompt
                        )
                        guard scope.isCurrent, botConnectionIsCurrent() else { return }
                        roomReads.store?.send(.observedDetail(room))
                        dispatch(.roomCreated(room))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.roomCreationFailed(Self.errorMessage(error)))
                    }
                }
            }
        }

        let botsStore = self.bots
        let roomRepo = container.liveRepository()
        var deliveryChanges: [String: Int] = [:]
        self.roomDetail = RoomDetailStore(initialState: RoomDetailState(), reducer: RoomDetailReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            let connection = selfRoomConnection.current
            let updateRoomList = scope.limit { (room: RoomSummary) in
                guard connection == selfRoomConnection.current else { return }
                if let latest = botsStore.state.rooms.first(where: { $0.id == room.id }), latest.turnSeq > room.turnSeq { return }
                botsStore.send(.roomUpserted(room))
            }
            let read = roomReads.start(effect)
            let started = roomReads.beginRead()
            var receivedDetail: RoomSummary?
            var listedAtReceipt: RoomSummary?
            let observeDetail: @MainActor @Sendable (RoomSummary) -> Void = { incoming in
                guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                receivedDetail = incoming
                listedAtReceipt = botsStore.state.rooms.first { $0.id == incoming.id }
                roomReads.observe(incoming, from: effect, ticket: read, started: started)
            }
            @MainActor func updateActionRoom(_ room: RoomSummary) {
                guard receivedDetail?.id == room.id else {
                    updateRoomList(room)
                    return
                }
                let current = botsStore.state.rooms.first { $0.id == room.id }
                if let listed = roomReads.listAfterDetail(room, atReceipt: listedAtReceipt, current: current) {
                    updateRoomList(listed)
                }
            }
            Task {
                guard scope.isCurrent, connection == selfRoomConnection.current else {
                    if case let .requestExecution(context, id, request, _) = effect {
                        send(.executionChecked(context, id, request, .unknown))
                    }
                    return
                }
                @MainActor func current(_ context: RoomDeliveryContext) async -> Bool {
                    let matches = await roomRepo.isCurrentDelivery(context)
                    guard connection == selfRoomConnection.current else { return false }
                    if !matches { dispatch(.deliveryInvalidated(context)) }
                    return matches
                }
                @MainActor func finish(
                    _ context: RoomDeliveryContext,
                    request: SendRoomMessageRequestDTO? = nil,
                    retry: PendingRoomDelivery? = nil
                ) async {
                    let id = context.roomId
                    defer {
                        if connection == selfRoomConnection.current { deliveryChanges[id, default: 0] += 1 }
                    }
                    do {
                        let room = try await roomRepo.deliverRoomMessage(
                            context, request: request, retry: retry, onDetail: observeDetail
                        )
                        guard await current(context) else { return }
                        dispatch(.messageSent(room, roomId: id, detailObserved: receivedDetail?.matchesMemberEdit(room) == true))
                        updateActionRoom(room)
                    } catch {
                        guard await current(context) else { return }
                        if let confirmed = error as? RoomDeliveryConfirmed {
                            dispatch(.deliveryConfirmed(
                            context, confirmed.room, confirmed.record,
                            detailObserved: receivedDetail?.matchesMemberEdit(confirmed.room) == true
                        ))
                            updateActionRoom(confirmed.room)
                        } else if let rejected = error as? RoomRetryRejected, let retry {
                            dispatch(.retryRejected(
                                context, retry, rejected.draft,
                                message: Self.roomErrorMessage(rejected.cause), hadMaterial: rejected.hadMaterial
                            ))
                        } else if let deferred = error as? RoomDeliveryDeferred {
                            notifyIfUnauthorized(deferred.cause)
                            dispatch(.deliveryDeferred(context, deferred.record, message: Self.roomErrorMessage(deferred.cause)))
                        } else {
                            notifyIfUnauthorized(error)
                            dispatch(Self.roomPostFailure(error, roomId: id))
                            if retry != nil { dispatch(.refresh) }
                        }
                    }
                }
                switch effect {
                case .fetchCompletedUsage(let roomId):
                    await Self.handleFetchCompletedUsageEffect(
                        roomId: roomId,
                        roomRepo: roomRepo,
                        onDetail: observeDetail,
                        isCurrent: { connection == selfRoomConnection.current && roomReads.acceptsUsage(read) },
                        notifyIfUnauthorized: notifyIfUnauthorized,
                        dispatch: {
                            if case .completedUsageLoaded(let snapshot) = $0 {
                                roomReads.recordUsage(read, snapshot: snapshot)
                            }
                            dispatch($0)
                        }
                    )
                case .fetchMembers(let roomId, let request):
                    do {
                        let incoming = try await roomRepo.loadRoom(roomId: roomId, onDetail: observeDetail).room
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        guard roomReads.store?.state.memberRead?.id == request else { return }
                        dispatch(.receivedMembers(
                            request: request, room: incoming,
                            detailObserved: receivedDetail?.matchesMemberEdit(incoming) == true
                        ))
                        if roomReads.store?.state.memberRead?.source != nil { updateActionRoom(incoming) }
                    } catch {
                        guard scope.isCurrent, connection == selfRoomConnection.current,
                              roomReads.store?.state.memberRead?.id == request else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.receivedMembers(request: request, room: nil))
                    }
                case .fetchRoom(let roomId):
                    let revision = deliveryChanges[roomId, default: 0]
                    do {
                        func fetchFirstPage() async -> RoomMessagesPage? {
                            try? await botRepo.fetchRoomMessagesPage(
                                roomId: roomId,
                                beforeSeq: nil,
                                limit: RoomDetailState.defaultMessagePageSize
                            )
                        }
                        async let roomTask = roomRepo.loadRoom(roomId: roomId, onDetail: observeDetail)
                        async let pageTask = fetchFirstPage()
                        let (incoming, context) = try await roomTask
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        let page = await pageTask
                        var pending: PendingRoomDelivery?
                        if let context { pending = try await roomRepo.pendingRoomMessage(context) }
                        guard connection == selfRoomConnection.current else { return }
                        guard let room = roomReads.resolve(incoming, for: read) else { return }
                        guard revision == deliveryChanges[roomId, default: 0] else {
                            dispatch(.refresh)
                            return
                        }
                        if let page {
                            dispatch(.loadedPage(room: room, page: page, detailObserved: receivedDetail != nil))
                            updateActionRoom(room.withMessages(page.messages))
                        } else {
                            dispatch(.loaded(room, detailObserved: receivedDetail != nil))
                            updateActionRoom(room)
                        }
                        dispatch(.deliveryLoaded(roomId: roomId, context: context, pending: pending))
                    } catch {
                        guard connection == selfRoomConnection.current else { return }
                        guard roomReads.acceptsDetail(read) else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error), roomId: roomId))
                    }
                case .fetchOlderMessages(let roomId, let beforeSeq, let limit, let requestToken):
                    do {
                        if let page = try await botRepo.fetchRoomMessagesPage(
                            roomId: roomId,
                            beforeSeq: beforeSeq,
                            limit: limit
                        ) {
                            dispatch(.olderMessagesLoaded(roomId: roomId, page: page, requestToken: requestToken))
                        } else {
                            dispatch(
                                .olderMessagesLoaded(
                                    roomId: roomId,
                                    page: RoomMessagesPage(roomId: roomId, messages: [], hasMore: false, nextBeforeSeq: nil),
                                    requestToken: requestToken
                                )
                            )
                        }
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.olderMessagesLoadFailed(roomId: roomId, message: Self.roomErrorMessage(error), requestToken: requestToken))
                    }
                case .postMessage(let roomId, let content, let turnSeq, let targetBotId, let attachments, let sendMode, let resume, let deepDrill, let replyTarget, let delivery):
                    guard let delivery, roomId == delivery.roomId else {
                        dispatch(.sendFailed("전송 정보를 먼저 불러와 주세요.", roomId: roomId))
                        return
                    }
                    let request = SendRoomMessageRequestDTO(
                        content: content,
                        roomSendScope: delivery.scope,
                        turnSeq: turnSeq,
                        toBotId: targetBotId,
                        attachments: attachments,
                        sendMode: sendMode?.rawValue,
                        resume: resume ? true : nil,
                        deepDrill: deepDrill,
                        replyTarget: replyTarget
                    )
                    await finish(delivery, request: request)
                case .postMessageWithMaterial(let roomId, let content, let turnSeq, let targetBotId, let attachments, let sendMode, let resume, let deepDrill, let replyTarget, let materialRef, let delivery):
                    guard let delivery, roomId == delivery.roomId else {
                        dispatch(.sendFailed("전송 정보를 먼저 불러와 주세요.", roomId: roomId))
                        return
                    }
                    let request = SendRoomMessageRequestDTO(
                        content: content,
                        roomSendScope: delivery.scope,
                        turnSeq: turnSeq,
                        toBotId: targetBotId,
                        attachments: attachments,
                        sendMode: sendMode?.rawValue,
                        resume: resume ? true : nil,
                        deepDrill: deepDrill,
                        replyTarget: replyTarget,
                        materialRef: materialRef
                    )
                    await finish(delivery, request: request)
                case .requestExecution(let context, let id, let request, let token):
                    let unavailable = RoomDetailIntent.executionChecked(context, id, request, .unknown)
                    guard await current(context) else {
                        send(unavailable)
                        return
                    }
                    let result: HeldExecutionState
                    do {
                        result = try await roomRepo.checkHeldExecution(context, id: id, resumeToken: token)
                    } catch {
                        result = .unknown
                    }
                    guard await current(context) else {
                        send(unavailable)
                        return
                    }
                    if result == .accepted { deliveryChanges[context.roomId, default: 0] += 1 }
                    dispatch(.executionChecked(context, id, request, result))
                case .retryDelivery(let context, let record):
                    await finish(context, retry: record)
                case .discardDelivery(let context, let record):
                    do {
                        try await roomRepo.discardRoomMessage(context, record: record)
                        guard await current(context) else { return }
                        deliveryChanges[context.roomId, default: 0] += 1
                        dispatch(.deliveryDiscarded(context, record))
                    } catch {
                        guard await current(context) else { return }
                        dispatch(.sendFailed(Self.errorMessage(error), roomId: context.roomId))
                        dispatch(.refresh)
                    }
                case .postStop(let roomId):
                    do {
                        let room = try await botRepo.stopRoom(roomId: roomId)
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        dispatch(.roomStopped(room, roomId: roomId, stamp: started))
                        updateRoomList(roomReads.store?.state.displayedResult(room) ?? room)
                    } catch {
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.stopFailed(Self.roomErrorMessage(error), roomId: roomId))
                    }
                case .postStopBot(let roomId, let botId):
                    do {
                        let room = try await botRepo.stopRoom(roomId: roomId, botId: botId)
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        dispatch(.roomStopped(room, roomId: roomId, stamp: started))
                        updateRoomList(roomReads.store?.state.displayedResult(room) ?? room)
                    } catch {
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.stopFailed(Self.roomErrorMessage(error), roomId: roomId))
                    }
                case .postCommitCard(let roomId, let cardId, let actionKind, let optionId, let params):
                    do {
                        let result = try await botRepo.commitRoomCard(
                            roomId: roomId,
                            cardId: cardId,
                            actionKind: actionKind,
                            optionId: optionId,
                            params: params,
                            onDetail: observeDetail
                        )
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        dispatch(.ownerCardCommitted(
                        cardId: cardId, result: result, roomId: roomId,
                        detailObserved: receivedDetail?.matchesMemberEdit(result.room) == true
                    ))
                        updateActionRoom(result.room)
                    } catch {
                        guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                        notifyIfUnauthorized(error)
                        if case DomainError.serverRefused(let code, _) = error {
                            if code == "card_already_settled" || code == "http_409" {
                                dispatch(.ownerCardAlreadySettled(cardId: cardId, roomId: roomId))
                                return
                            }
                            if code == "card_expired" || code == "http_410" {
                                dispatch(.ownerCardCommitSettledRemotely(cardId: cardId, status: .expired, message: "만료된 카드입니다.", roomId: roomId))
                                return
                            }
                        }
                        if case DomainError.networkFailure(let message) = error {
                            if message == "HTTP 409" {
                                dispatch(.ownerCardAlreadySettled(cardId: cardId, roomId: roomId))
                                return
                            }
                            if message == "HTTP 410" {
                                dispatch(.ownerCardCommitSettledRemotely(cardId: cardId, status: .expired, message: "만료된 카드입니다.", roomId: roomId))
                                return
                            }
                        }
                        dispatch(.ownerCardCommitFailed(cardId: cardId, message: Self.roomErrorMessage(error), roomId: roomId))
                    }
                case .patchRoom(let request, let source, let name, let botIds, let mode, let coordinatorBotId):
                    let roomId = source.id
                    guard roomReads.store?.state.memberSaves[roomId]?.id == request else { return }
                    do {
                        if botIds != nil {
                            let snapshot = try await roomRepo.loadRoom(roomId: roomId, onDetail: observeDetail).room
                            guard scope.isCurrent, connection == selfRoomConnection.current,
                                  let current = roomReads.store?.state, current.memberSaves[roomId]?.id == request else { return }
                            guard current.canReplaceMembers(request: request, snapshot: snapshot) else {
                                dispatch(.updateFailed("편집 중 그룹 대화가 바뀌었어요.", request: request, conflict: true))
                                return
                            }
                        }
                        let room = try await botRepo.updateRoom(
                            roomId: roomId,
                            name: name,
                            botIds: botIds,
                            mode: mode,
                            maxHops: nil,
                            coordinatorBotId: coordinatorBotId,
                            turnSeq: source.turnSeq
                        )
                        guard scope.isCurrent, connection == selfRoomConnection.current,
                              let pending = roomReads.store?.state.memberSaves[roomId], pending.id == request else { return }
                        deliveryChanges[roomId, default: 0] += 1
                        dispatch(.roomUpdated(room, request: request))
                        let previous = botsStore.state.rooms.first { $0.id == roomId }
                        let detail = roomReads.store?.state
                        if pending.changed || room.turnSeq < source.turnSeq || (detail?.roomId == roomId && detail?.needsMemberRefresh == true) {
                            do {
                                let started = roomReads.beginRead()
                                let listed = try await botRepo.fetchRooms()
                                guard scope.isCurrent, connection == selfRoomConnection.current else { return }
                                let rooms = roomReads.finishList(listed, started: started)
                                guard let refreshed = rooms.first(where: { $0.id == roomId }),
                                      refreshed.turnSeq >= room.turnSeq, refreshed.turnSeq >= source.turnSeq else { return }
                                let latest = botsStore.state.rooms.first { $0.id == roomId }
                                if latest == previous || (latest?.turnSeq ?? -1) < refreshed.turnSeq {
                                    updateRoomList(refreshed)
                                }
                            } catch {
                                if connection == selfRoomConnection.current { notifyIfUnauthorized(error) }
                            }
                        } else if let latest = detail?.room, latest.id == roomId {
                            updateRoomList(latest)
                        } else if previous.map({ $0.turnSeq < room.turnSeq }) ?? true {
                            updateRoomList(room)
                        }
                    } catch {
                        guard scope.isCurrent, connection == selfRoomConnection.current,
                              roomReads.store?.state.memberSaves[roomId]?.id == request else { return }
                        notifyIfUnauthorized(error)
                        let conflict = Self.refusal(error).code == "turn_seq_conflict"
                        dispatch(.updateFailed(Self.roomErrorMessage(error), request: request, conflict: conflict))
                    }
                }
            }
        }

        roomReads.store = self.roomDetail

        @MainActor final class ProjectRequests {
            var directory: Task<Void, Never>?
            var issues: Task<Void, Never>?
            var materials: Task<Void, Never>?
            var materialPreview: Task<Void, Never>?
        }
        let requests = ProjectRequests()
        let hostLink = HostLinkMonitor()
        self.hostLink = hostLink
        let projectsStore = ProjectsStore(initialState: ProjectsState(), reducer: ProjectsReducer()) { effect, dispatch in
            let scope = HostScope(currentHost)
            switch effect {
            case .fetchProjects:
                requests.directory?.cancel()
                requests.directory = Task {
                    do {
                        let loaded = try await projectRepo.fetchProjectsSnapshot()
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        hostLink.confirm()
                        dispatch(.loadedSnapshot(loaded.projects, loaded.capabilities, loaded.projectlessSessions))
                    } catch {
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        notifyIfUnauthorized(error)
                        hostLink.loadFailed(error)
                        dispatch(.loadFailed(Self.errorMessage(error)))
                    }
                }
            case .fetchIssues(let projectId):
                requests.issues?.cancel()
                requests.issues = Task {
                    do {
                        let rows = try await projectRepo.fetchIssues(projectId: projectId)
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        dispatch(.issuesLoaded(rows))
                    } catch {
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.issuesLoaded([]))
                    }
                }
            case .fetchMaterials(let projectId, let query):
                requests.materials?.cancel()
                requests.materials = Task {
                    do {
                        let result = try await projectRepo.fetchProjectMaterials(
                            projectId: projectId,
                            limit: 20,
                            query: query
                        )
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        dispatch(.materialsLoaded(projectId: projectId, result: result))
                    } catch {
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.materialsFailed(projectId: projectId, message: Self.errorMessage(error)))
                    }
                }
            case .fetchMaterialPreview(let projectId, let materialId, let forSend):
                requests.materialPreview?.cancel()
                requests.materialPreview = Task {
                    do {
                        let preview = try await projectRepo.fetchProjectMaterialPreview(
                            projectId: projectId,
                            materialId: materialId,
                            forSend: forSend
                        )
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        dispatch(.materialPreviewLoaded(preview))
                    } catch {
                        guard !Task.isCancelled, scope.isCurrent else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.materialPreviewFailed(Self.errorMessage(error)))
                    }
                }
            }
        }
        self.projects = projectsStore

        let sharedSession = Self.makeProjectSessionStore(
            projectRepo: projectRepo,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized,
            onClearRealtimeConnectionId: clearRealtimeConnectionId
        )
        self.projectSession = sharedSession
        self.searchHitSessionStore = Self.searchHitStores(sharingDraftsWith: sharedSession) { fetchDetail in
            Self.makeProjectSessionStore(
                projectRepo: projectRepo,
                currentHost: currentHost,
                notifyIfUnauthorized: notifyIfUnauthorized,
                onClearRealtimeConnectionId: clearRealtimeConnectionId,
                fetchDetail: fetchDetail
            )
        }

        let haltStore = Self.makeHaltStore(
            estopRepo: estopRepo,
            haltUseCase: haltUseCase,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized,
            onStatusChange: { access.cancelApprovalsIfBlocked() }
        )
        self.halt = haltStore

        self.orchestrator = OrchestratorStore(initialState: OrchestratorState(), reducer: OrchestratorReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            Task {
                guard scope.isCurrent else { return }
                switch effect {
                case .fetchSession(let knownSessionId, let resolveSession, let generation):
                    do {
                        let targetSessionId: String
                        if resolveSession || knownSessionId?.isEmpty != false {
                            targetSessionId = try await projectRepo.resolveOrchestratorSession().id
                        } else if let knownSessionId {
                            targetSessionId = knownSessionId
                        } else {
                            return
                        }
                        do {
                            guard scope.isCurrent else { return }
                            let detail = try await projectRepo.fetchSessionDetail(sessionId: targetSessionId)
                            dispatch(.sessionLoaded(detail, generation: generation))
                        } catch DomainError.serverRefused(let code, _) where code == "http_404" && !resolveSession {
                            guard scope.isCurrent else { return }
                            let fallbackId = try await projectRepo.resolveOrchestratorSession().id
                            guard scope.isCurrent else { return }
                            let detail = try await projectRepo.fetchSessionDetail(sessionId: fallbackId)
                            dispatch(.sessionLoaded(detail, generation: generation))
                        }
                    } catch DomainError.noActiveProfile {
                        dispatch(.resetForConnectionChange)
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error), generation: generation))
                    }
                case .sendPrompt(let text, let attachments, let model, let sendToken, let materialRef):
                    do {
                        let receipt: OrchestratorPromptReceipt
                        if let materialRef {
                            receipt = try await projectRepo.sendOrchestratorPrompt(
                                text,
                                model: model,
                                attachments: attachments,
                                materialRef: materialRef
                            )
                        } else {
                            receipt = try await projectRepo.sendOrchestratorPrompt(
                                text,
                                model: model,
                                attachments: attachments
                            )
                        }
                        dispatch(
                            .promptAccepted(
                                sessionId: receipt.sessionId,
                                status: receipt.status,
                                sentText: text,
                                sendToken: sendToken,
                                turnId: receipt.turnId,
                                itemId: receipt.itemId,
                                clientMessageId: receipt.clientMessageId
                            )
                        )
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.sendFailed(message: Self.errorMessage(error), sentText: text, sendToken: sendToken, refusal: MaterialSendRefusalKind.parse(error: error)))
                    }
                case .sendHomeProjectRequest(let input, let rawInput, let fallbackTargetName, let sendToken):
                    do {
                        let requestInput = HomeProjectRequestInput(
                            content: input.content,
                            targetProjectId: input.targetProjectId,
                            projectName: input.projectName,
                            targetEpoch: input.targetEpoch,
                            homeMessageId: input.homeMessageId,
                            requestId: input.requestId ?? UUID().uuidString,
                            whenBusy: input.whenBusy,
                            materialRef: input.materialRef
                        )
                        let result = try await projectRepo.sendHomeProjectRequest(requestInput)
                        let resolvedName: String = switch result {
                        case .delivered(_, _, let projectId, _):
                            projectsStore.state.projects.first(where: { $0.id == projectId })?.name ?? fallbackTargetName
                        case .ambiguous:
                            fallbackTargetName
                        }
                        dispatch(
                            .projectRequestResolved(
                                result,
                                content: input.content,
                                fallbackTargetName: resolvedName,
                                sendToken: sendToken
                            )
                        )
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(
                            .projectRequestFailed(
                                targetLabel: fallbackTargetName,
                                rawInput: rawInput,
                                content: input.content,
                                message: Self.homeProjectRequestErrorMessage(error),
                                sendToken: sendToken,
                                refusal: MaterialSendRefusalKind.parse(error: error)
                            )
                        )
                    }
                case .confirmHomeProjectRequest(let bindingId, let input, let chosenProjectName):
                    do {
                        let result = try await projectRepo.confirmHomeProjectRequest(bindingId: bindingId, input: input)
                        dispatch(
                            .projectCandidateConfirmed(
                                result,
                                chosenProjectName: chosenProjectName,
                                bindingId: bindingId
                            )
                        )
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(
                            .projectCandidateConfirmFailed(
                                bindingId: bindingId,
                                message: Self.homeProjectRequestErrorMessage(error)
                            )
                        )
                    }
                }
            }
        }

        self.notifications = NotificationsStore(initialState: NotificationsState(), reducer: NotificationsReducer()) { effect, dispatch in
            let token = access.begin()
            let hostId = currentHost()
            Task {
                switch effect {
                case .restoreReadIds:
                    guard access.isCurrent(token) else { return }
                    dispatch(.readIdsRestored(readStore.load()))
                    dispatch(.lastReadRestored(readStore.loadLastRead(hostId: hostId)))
                case .fetchNotifications(let generation):
                    guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                    do {
                        let items = try await notificationRepo.fetchNotifications()
                        guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                        dispatch(.loaded(items))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                        access.revoke(token, error)
                        dispatch(.loadFailed(Self.errorMessage(error)))
                    } catch {
                        guard access.isCurrent(token) else { return dispatch(.loadDiscarded(generation: generation)) }
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error)))
                    }
                case .persistReadIds(let ids):
                    readStore.save(ids)
                case .persistLastRead(let date):
                    readStore.saveLastRead(date, hostId: hostId)
                case .dismissNotification(let id):
                    guard access.isCurrent(token) else { return }
                    do {
                        let result = try await notificationRepo.dismissNotifications(ids: [id])
                        guard access.isCurrent(token) else { return }
                        dispatch(.dismissed(id: id, result: result))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        guard access.isCurrent(token) else { return }
                        access.revoke(token, error)
                        dispatch(.dismissFailed(id: id, message: Self.errorMessage(error)))
                    } catch {
                        guard access.isCurrent(token) else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.dismissFailed(id: id, message: Self.errorMessage(error)))
                    }
                case .resolveNotification(let id):
                    guard access.isCurrent(token) else { return }
                    do {
                        try await notificationRepo.resolveNotification(id: id)
                        guard access.isCurrent(token) else { return }
                        dispatch(.actionSucceeded(id: id))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        guard access.isCurrent(token) else { return }
                        access.revoke(token, error)
                        dispatch(.actionFailed(id: id, message: Self.errorMessage(error)))
                    } catch {
                        guard access.isCurrent(token) else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.actionFailed(id: id, message: Self.errorMessage(error)))
                    }
                case .retryNotification(let id):
                    guard access.isCurrent(token) else { return }
                    do {
                        try await notificationRepo.retryNotification(id: id)
                        guard access.isCurrent(token) else { return }
                        dispatch(.actionSucceeded(id: id))
                    } catch let error as DomainError where error.revokesApprovalAccess {
                        guard access.isCurrent(token) else { return }
                        access.revoke(token, error)
                        dispatch(.actionFailed(id: id, message: Self.errorMessage(error)))
                    } catch {
                        guard access.isCurrent(token) else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.actionFailed(id: id, message: Self.errorMessage(error)))
                    }
                }
            }
        }

        @MainActor final class UsageFetchBox { var activeFetch: Task<Void, Never>? }
        let usageFetchBox = UsageFetchBox()
        self.usage = UsageStore(initialState: UsageState(), reducer: UsageReducer()) { effect, send in
            let dispatch = HostScope(currentHost).limit(send)
            switch effect {
            case .fetchUsage:
                usageFetchBox.activeFetch?.cancel()
                usageFetchBox.activeFetch = Task {
                    do {
                        let overview = try await usageRepo.fetchUsage(now: Date())
                        guard !Task.isCancelled else { return }
                        dispatch(.loaded(overview))
                    } catch {
                        guard !Task.isCancelled else { return }
                        dispatch(.loadFailed(Self.errorMessage(error)))
                    }
                }
            }
        }

        self.incidents = IncidentsStore(initialState: IncidentsState(), reducer: IncidentsReducer()) { effect, send in
            let dispatch = HostScope(currentHost).limit(send)
            Task {
                switch effect {
                case .fetchIncidents:
                    do { dispatch(.loaded(try await incidentRepo.fetchIncidents())) } catch { dispatch(.loadFailed(Self.errorMessage(error))) }
                }
            }
        }

        self.evidence = makeEvidenceStore(
            repository: evidenceRepo,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized
        ) { board.state.pullRequests }

        let hostResources = Self.makeHostResourcesStore(
            hostModeRepo: hostModeRepo,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized
        )
        self.hostResources = hostResources
        let hostMode = Self.makeHostModeStore(
            hostModeRepo: hostModeRepo,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized,
            onStatusLoaded: { [weak hostResources] status in
                hostResources?.send(
                    .statusLoaded(
                        hostId: currentHost(),
                        resources: status.hostResources,
                        servers: status.servers
                    )
                )
            },
            onStatusChange: { access.cancelApprovalsIfBlocked() }
        )
        self.hostMode = hostMode
        access.approvalsBlocked = { [weak haltStore, weak hostMode] in
            (haltStore?.state.estop.active ?? false) || MobileBotActionGate.isHostBlocked(hostMode?.state.status?.mode)
        }

        let qa = QaStore(initialState: QaState(), reducer: QaReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            Task {
                switch effect {
                case .restoreResumeAnchor:
                    dispatch(.resumeAnchorRestored(qaAnchorStore.load()))
                case .persistResumeAnchor(let anchor):
                    qaAnchorStore.save(anchor)
                case .clearResumeAnchor:
                    qaAnchorStore.clear()
                case .fetchQaNodes:
                    do {
                        dispatch(.nodesLoaded(try await qaRepo.fetchQaNodes()))
                    } catch {
                        notifyIfUnauthorized(error)
                    }
                case .fetchQaRequests(let projectId, let afRun):
                    do {
                        dispatch(.requestsLoaded(try await qaRepo.fetchQaRequests(projectId: projectId, afRun: afRun)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.loadFailed(code: code, message: message))
                    }
                case .fetchQaRequest(let requestId):
                    do {
                        dispatch(.requestLoaded(try await qaRepo.fetchQaRequest(requestId: requestId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.loadFailed(code: code, message: message, requestId: requestId))
                    }
                case .approveQaRequest(let requestId, let expectedPayloadSha256):
                    do {
                        dispatch(.requestLoaded(try await qaRepo.approveQaRequest(requestId: requestId, expectedPayloadSha256: expectedPayloadSha256)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.mutationFailed(code: code, message: message, requestId: requestId))
                    }
                case .discardQaRequest(let requestId):
                    do {
                        dispatch(.requestLoaded(try await qaRepo.discardQaRequest(requestId: requestId)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.mutationFailed(code: code, message: message, requestId: requestId))
                    }
                case .cancelQaAttempt(let requestId, let platform, let attempt):
                    do {
                        dispatch(.attemptUpdated(try await qaRepo.cancelQaAttempt(requestId: requestId, platform: platform, attempt: attempt)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.mutationFailed(code: code, message: message, requestId: requestId))
                    }
                case .rerunQaPlatform(let requestId, let platform):
                    do {
                        dispatch(.attemptUpdated(try await qaRepo.rerunQaPlatform(requestId: requestId, platform: platform)))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = Self.refusal(error)
                        dispatch(.mutationFailed(code: code, message: message, requestId: requestId))
                    }
                }
            }
        }
        self.qa = qa

        let extractHealthRefusal: @Sendable (Error) -> (code: String?, message: String) = { error in
            if case DomainError.serverRefused(let code, let message) = error {
                return (code, message)
            }
            if case DomainError.networkFailure(let message) = error {
                if message == "HTTP 403" {
                    return ("http_403", message)
                }
                if message == "HTTP 401" {
                    return ("http_401", message)
                }
                if message == "HTTP 503" {
                    return ("http_503", message)
                }
                if message.hasPrefix("HTTP 5") {
                    return ("http_500", message)
                }
                return (nil, message)
            }
            return (nil, UserFacingCopy.errorMessageKo(error))
        }

        self.healthStudio = HealthStudioStore(
            initialState: HealthStudioState(),
            reducer: HealthStudioReducer()
        ) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            Task {
                switch effect {
                case .fetchHealthSummary(let days, let generation):
                    do {
                        let summary = try await healthStudioRepo.fetchBotSkillHealthSummary(days: days)
                        dispatch(.healthLoaded(summary, generation: generation))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = extractHealthRefusal(error)
                        dispatch(.healthFailed(code: code, message: message, generation: generation))
                    }
                case .fetchReproRuns(let limit, let generation):
                    do {
                        let runs = try await healthStudioRepo.fetchOncallReproRuns(limit: limit)
                        dispatch(.reproRunsLoaded(runs, generation: generation))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = extractHealthRefusal(error)
                        dispatch(.reproRunsFailed(code: code, message: message, generation: generation))
                    }
                case .createReproPlan(let input, let generation):
                    do {
                        let created = try await healthStudioRepo.createOncallReproPlan(input)
                        dispatch(.reproPlanCreated(created, generation: generation))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = extractHealthRefusal(error)
                        dispatch(.reproPlanCreateFailed(code: code, message: message, generation: generation))
                    }
                case .fetchHillClimbRuns(let limit, let generation):
                    do {
                        let runs = try await healthStudioRepo.fetchHillClimbRuns(limit: limit)
                        dispatch(.hillClimbLoaded(runs, generation: generation))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = extractHealthRefusal(error)
                        dispatch(.hillClimbFailed(code: code, message: message, generation: generation))
                    }
                }
            }
        }

        self.accountFailover = Self.makeAccountFailoverStore(
            accountFailoverRepo: accountFailoverRepo,
            currentHost: currentHost,
            notifyIfUnauthorized: notifyIfUnauthorized
        )

        qa.send(.restoreResumeAnchor)

        PushTokenCenter.shared.observe { [weak self] result in
            Task { @MainActor in self?.pushTokenArrived(result) }
        }
        guard receivesSystemNotifications else { return }

        #if canImport(UserNotifications)
        let delegate = ForegroundAlertDelegate { [weak self] identifier, userInfo in
            guard let tap = NotificationTap.parse(identifier: identifier, userInfo: userInfo) else { return }
            Task { @MainActor in
                if case .qa(let payload) = tap { self?.qa.send(.handlePushPayload(payload)) }
                self?.notificationTaps.receive(tap)
            }
        }
        self.alertDelegate = delegate
        UNUserNotificationCenter.current().delegate = delegate
        #endif

        Task { @MainActor in
            if await NotificationPermission.isAuthorized() { PushTokenCenter.requestRemoteRegistration() }
        }
    }

    private static var deviceLabel: String {
        #if canImport(UIKit)
        return "iPhone · Nara"
        #else
        return "Nara"
        #endif
    }

    public func syncConnectionBoundary() {
        let previous = connectionBoundary
        let shouldReset = connectionBoundary.observe(
            profileId: connection.state.activeProfile?.id,
            environmentId: connection.state.activeProfile?.environmentId,
            requiresRepair: connection.state.requiresRepair
        )
        if shouldReset {
            invalidateRealtimeState()
            checklistConnection.current += 1
            pushSync.reset()
            Self.resetStoresForConnectionBoundary(
                bots: bots,
                orchestrator: orchestrator,
                projects: projects,
                projectSession: projectSession,
                roomDetail: roomDetail,
                healthStudio: healthStudio,
                accountFailover: accountFailover
            )
        }
        Self.syncBookmarksForConnectionBoundary(
            from: previous,
            to: connectionBoundary
        )
        Self.changeComputer(
            from: previous,
            to: connectionBoundary,
            halt: halt,
            hostMode: hostMode,
            qa: qa,
            board: board,
            notifications: notifications,
            usage: usage,
            incidents: incidents,
            evidence: evidence,
            hostResources: hostResources
        )
        syncInboxBoundary()
    }

    static func changeComputer(
        from previous: ConnectionBoundaryTracker,
        to current: ConnectionBoundaryTracker,
        halt: HaltStore,
        hostMode: HostModeStore,
        qa: QaStore,
        board: BoardStore,
        notifications: NotificationsStore,
        usage: UsageStore,
        incidents: IncidentsStore,
        evidence: EvidenceStore,
        hostResources: HostResourcesStore? = nil
    ) {
        guard previous.lastProfileId != current.lastProfileId
            || previous.lastEnvironmentId != current.lastEnvironmentId else { return }
        if previous.lastProfileId != nil {
            halt.send(.resetForConnectionChange)
            hostMode.send(.resetForConnectionChange)
            hostResources?.send(.resetForConnectionChange)
            qa.send(.resetForConnectionChange)
            board.send(.resetForConnectionChange)
            notifications.send(.resetForConnectionChange)
        }
        usage.send(.resetForConnectionChange)
        incidents.send(.resetForConnectionChange)
        evidence.send(.resetForConnectionChange)
        hostResources?.send(.syncActiveHost(hostId: current.lastProfileId))
        guard current.lastProfileId != nil else { return }
        halt.send(.refresh)
        hostMode.send(.load)
        qa.send(.resumeFromBackgroundOrReconnect)
        qa.send(.loadNodes)
    }

    private func syncInboxBoundary() {
        let state = connection.state
        let profile = state.activeProfile
        guard inboxBoundary.observe(state) else { return }
        approvalAccess.invalidate()
        if state.requiresRepair {
            TurnJumpBookmarkStore.shared.handleAuthRevocation()
            let message = DomainError.unauthorized.userFacingMessageKo
            inbox.send(.accessLost(message))
            board.send(.approvalAccessLost(message))
            return
        }
        inbox.send(.resetForConnectionChange)
        board.send(.approvalAccessLost(nil))
        if profile != nil {
            inbox.send(.load)
            board.send(.load)
            notifications.send(.load)
        }
    }

    public static func syncBookmarksForConnectionBoundary(
        from previous: ConnectionBoundaryTracker,
        to current: ConnectionBoundaryTracker,
        bookmarkStore: TurnJumpBookmarkStore = .shared
    ) {
        if current.lastRequiresRepair {
            bookmarkStore.handleAuthRevocation()
            return
        }
        let changedFromKnownHost = previous.lastProfileId != nil
            && (previous.lastProfileId != current.lastProfileId
                || previous.lastEnvironmentId != current.lastEnvironmentId)
        if changedFromKnownHost {
            bookmarkStore.clearAll()
        }
        if let profileId = current.lastProfileId {
            bookmarkStore.syncHost(profileId: profileId, environmentId: current.lastEnvironmentId)
        }
    }

    public static func resetStoresForConnectionBoundary(
        bots: BotsStore,
        orchestrator: OrchestratorStore,
        projects: ProjectsStore,
        projectSession: ProjectSessionStore,
        roomDetail: RoomDetailStore,
        healthStudio: HealthStudioStore,
        accountFailover: AccountFailoverStore
    ) {
        bots.send(.resetForConnectionChange)
        orchestrator.send(.resetForConnectionChange)
        projects.send(.resetForConnectionChange)
        projectSession.send(.resetForConnectionChange)
        roomDetail.send(.resetForConnectionChange)
        healthStudio.send(.resetForConnectionChange)
        accountFailover.send(.resetForConnectionChange)
    }

    public func syncSessionScope() {
        syncInboxBoundary()
        let scope = connection.state.activeProfile?.scope
        let scopeChanged = lastBotScope != scope
        if lastBotScope == .standard && scope != .standard {
            checklistConnection.current += 1
        }
        lastBotScope = scope
        if scopeChanged {
            invalidateRealtimeState()
        }
        if scope != .standard {
            clearRealtimeConnectionId()
            projectSession.send(.clearSubagentControls)
        }
        hostMode.send(.updateScope(scope))
        qa.send(.updateScope(scope))
        healthStudio.send(.updateScope(scope))
    }

    public func refreshAll() {
        connection.send(.load)
        syncConnectionBoundary()
        syncSessionScope()
        syncPushRegistration()
        board.send(.load)
        inbox.send(.load)
        bots.send(.load)
        projects.send(.load)
        orchestrator.send(.load)
        notifications.send(.load)
        halt.send(.refresh)
        hostMode.send(.load)
        qa.send(.load(projectId: nil, afRun: nil))
        qa.send(.loadNodes)
        bots.send(.loadResumableSessions)
        if !accountFailover.state.isLoading {
            accountFailover.send(.load)
        }
        if usage.state.errorMessage != nil {
            usage.send(.load)
        }
    }

    public func handleWorkspaceRealtimeEvent(_ event: DeskWorkspaceRealtimeEvent) {
        syncConnectionBoundary()
        guard !connection.state.requiresRepair, connection.state.activeProfile != nil else { return }
        switch event {
        case .workflow(let botId):
            if let botId, !botId.isEmpty {
                realtimeSignals.snapshot.workflowByBotId[botId, default: 0] &+= 1
            } else {
                realtimeSignals.snapshot.workflowRevision &+= 1
            }
            bots.send(.loadWorkflows(botId: nil))
        case .schedule(let botId):
            if let botId, !botId.isEmpty {
                realtimeSignals.snapshot.scheduleByBotId[botId, default: 0] &+= 1
            } else {
                realtimeSignals.snapshot.scheduleRevision &+= 1
            }
        case .automation(let botId):
            if let botId, !botId.isEmpty {
                realtimeSignals.snapshot.automationByBotId[botId, default: 0] &+= 1
                if bots.state.selectedBotId == botId {
                    bots.send(.loadBotAutomations(botId: botId))
                }
            } else {
                realtimeSignals.snapshot.automationRevision &+= 1
                if let selectedBotId = bots.state.selectedBotId {
                    bots.send(.loadBotAutomations(botId: selectedBotId))
                }
            }
        case .botMemory(let botId):
            if let botId, !botId.isEmpty {
                realtimeSignals.snapshot.botMemoryByBotId[botId, default: 0] &+= 1
            } else {
                realtimeSignals.snapshot.botMemoryRevision &+= 1
            }
        case .botDashboard(let botId):
            if let botId, !botId.isEmpty {
                realtimeSignals.snapshot.botDashboardByBotId[botId, default: 0] &+= 1
            } else {
                realtimeSignals.snapshot.botDashboardRevision &+= 1
            }
        case .connector:
            realtimeSignals.snapshot.connectorRevision &+= 1
            bots.send(.loadConnectors)
        case .channelTicket:
            realtimeSignals.snapshot.channelTicketRevision &+= 1
        case .personalAction:
            realtimeSignals.snapshot.personalActionRevision &+= 1
        case .toolApproval:
            invalidateRealtimeStateCacheOnly()
            inbox.send(.load)
            board.send(.load)
        case .sessionLifecycle, .projectUpdated:
            invalidateRealtimeStateCacheOnly()
            projects.send(.load)
        case .settingsUpdated:
            invalidateRealtimeStateCacheOnly()
            realtimeSignals.snapshot.settingsRevision &+= 1
            projects.send(.load)
            accountFailover.send(.load)
        case .providersUpdated:
            invalidateRealtimeStateCacheOnly()
            realtimeSignals.snapshot.providersRevision &+= 1
            projects.send(.load)
            accountFailover.send(.load)
        case .estopUpdated:
            halt.send(.refresh)
            bots.send(.load)
        case .resync:
            invalidateRealtimeStateCacheOnly()
            realtimeSignals.snapshot.bumpAll()
            refreshData()
            if let selectedBotId = bots.state.selectedBotId {
                bots.send(.loadBotAutomations(botId: selectedBotId))
            }
        }
    }

    public func probeRealtimeConnection() {
        if let liveRealtime = roomRealtimeClient as? LiveDeskRoomRealtimeClient {
            liveRealtime.probeOrReconnect()
        }
    }

    public func invalidateRealtimeStateCacheOnly() {
        clearSnapshotCache?()
    }

    private static func errorMessage(_ error: Error) -> String {
        UserFacingCopy.errorMessageKo(error)
    }

    private static func homeProjectRequestErrorMessage(_ error: Error) -> String {
        if let domainError = error as? DomainError {
            switch domainError {
            case .serverRefused(let code, let message):
                return UserFacingCopy.homeProjectRequestErrorKo(code: code, fallback: message)
            default:
                return domainError.userFacingMessageKo
            }
        }
        return UserFacingCopy.errorMessageKo(error)
    }

    static func roomPostFailure(_ error: Error, roomId: String) -> RoomDetailIntent {
        let message = roomErrorMessage(error)
        if case DomainError.serverRefused(let code, _) = error {
            return .sendFailed(message, roomId: roomId, code: code)
        }
        return .sendFailed(message, roomId: roomId)
    }

    private static func roomErrorMessage(_ error: Error) -> String {
        if case DomainError.serverRefused(let code, _) = error {
            switch code {
            case "card_already_settled":
                return "이미 처리된 카드입니다."
            case "card_expired":
                return "만료된 카드입니다."
            case "card_not_found":
                return "해당 카드를 찾을 수 없습니다."
            case "bot_not_turn_owner":
                return "현재 응답 중인 봇이 아니어서 멈출 수 없습니다."
            case "mobile_forbidden":
                return "보기 전용 기기에서는 실행할 수 없습니다."
            default:
                break
            }
        }
        return errorMessage(error)
    }

    public var isHardwareSecureEnclaveAvailable: Bool {
        signer.isHardwareSecureEnclaveAvailable
    }

    public func authenticate(reason: String) async -> Bool {
        if case .success = await biometrics.authenticate(reason: reason) { return true }
        return false
    }

    /// Step 4 of pairing: creates the hardware-bound biometric key and proves it works with one
    /// signing prompt. The key reaches the Desk with the pairing exchange (or right after it).
    public func registerBiometrics() {
        Task { [signer, connection] in await Self.registerBiometrics(signer: signer, connection: connection) }
    }

    static func registerBiometrics(signer: any BiometricSigner, connection: ConnectionStore) async {
        do {
            _ = try signer.createKeyIfNeeded()
            switch await signer.sign(payload: "agentflow-bio-v1\nregistration-check", reason: "Face ID를 이 기기의 승인 인증으로 등록합니다") {
            case .success:
                connection.send(.biometricRegistration(true))
            case .failure(let error):
                connection.send(.biometricRegistrationFailed(Self.errorMessage(error)))
            }
        } catch {
            connection.send(.biometricRegistrationFailed(Self.errorMessage(error)))
        }
    }

    public func requestNotificationPermission() {
        Task { [connection] in
            let granted = await NotificationPermission.request()
            connection.send(.notificationsResolved(granted))
            if granted { PushTokenCenter.requestRemoteRegistration() }
        }
    }

    /// Image bytes for a visual evidence artifact, loaded through the authenticated route.
    public func loadEvidenceImage(_ item: VisualEvidenceItem) async throws -> Data {
        try await evidenceRepo.fetchEvidenceImage(item)
    }

    /// Authenticated artifact bytes for a specific `(requestId, platform, attempt)` QA artifact.
    public func loadQaArtifact(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        artifact: QaArtifact
    ) async throws -> Data {
        try await qaRepo.fetchQaArtifactData(requestId: requestId, platform: platform, attempt: attempt, artifact: artifact)
    }

    /// Authenticated PNG bytes for a bot browser screenshot artifact (`BB-6`).
    public func loadBrowserScreenshot(botId: String, artifactId: String) async throws -> Data {
        try await botRepo.fetchBrowserScreenshot(botId: botId, artifactId: artifactId)
    }

    private func pushTokenArrived(_ result: Result<String, DomainError>) {
        switch result {
        case .success: syncPushRegistration()
        case .failure(let error): connection.send(.pushRegistration(.failed(Self.errorMessage(error))))
        }
    }

    public func syncPushRegistration() {
        let scope = HostScope { [connection] in connection.state.computerKey }
        let dispatchForHost = scope.limit { [connection] intent in connection.send(intent) }
        pushSync.sync(
            connectionState: connection.state,
            onRegistered: { dispatchForHost(.pushRegistration(.registered)) },
            onUnauthorized: { dispatchForHost(.sessionUnauthorized) },
            onFailed: { message in dispatchForHost(.pushRegistration(.failed(message))) }
        )
    }

    public static func shouldAutoRegisterBiometricKey(
        scope: MobileScope?,
        existingPublicKey: String?,
        directory: DeviceDirectory
    ) -> Bool {
        guard scope != .readonly,
              let key = existingPublicKey,
              !key.isEmpty else {
            return false
        }
        return directory.devices.first(where: \.isCurrent)?.biometricKeyRegistered == false
    }

    private static func refusal(_ error: Error) -> (code: String?, message: String) {
        if case DomainError.serverRefused(let code, let message) = error {
            return (code, UserFacingCopy.refusalMessageKo(code: code, fallback: message))
        }
        return (nil, Self.errorMessage(error))
    }

    static func makeHaltStore(
        estopRepo: any EstopRepository,
        haltUseCase: GlobalHaltUseCase,
        currentHost: @escaping @MainActor () -> String?,
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void = { _ in },
        onStatusChange: @escaping @MainActor () -> Void = {}
    ) -> HaltStore {
        HaltStore(initialState: GlobalHaltState(), reducer: GlobalHaltReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            Task {
                switch effect {
                case .fetchEstop:
                    do {
                        dispatch(.statusLoaded(try await estopRepo.fetchEstopState()))
                        if scope.isCurrent { onStatusChange() }
                    } catch DomainError.noActiveProfile {
                        return
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.statusFailed(Self.errorMessage(error)))
                    }
                case .engageEstop(let reason):
                    do {
                        dispatch(.updated(try await haltUseCase.engage(reason: reason)))
                        if scope.isCurrent { onStatusChange() }
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.failed(Self.errorMessage(error)))
                    }
                case .releaseEstop:
                    do {
                        dispatch(.updated(try await haltUseCase.release()))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.failed(Self.errorMessage(error)))
                    }
                }
            }
        }
    }

    static func makeHostResourcesStore(
        hostModeRepo: any HostModeRepository,
        currentHost: @escaping @MainActor () -> String?,
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void = { _ in },
        snoozeStore: HostPressureSnoozeStore = HostPressureSnoozeStore()
    ) -> HostResourcesStore {
        HostResourcesStore(initialState: HostResourcesState(), reducer: HostResourcesReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            switch effect {
            case .restoreSnooze(let hostId):
                send(.snoozeRestored(hostId: hostId, snooze: snoozeStore.load(hostId: hostId)))
            case .saveSnooze(let hostId, let snooze):
                snoozeStore.save(snooze, hostId: hostId)
            case .fetchStatus:
                Task {
                    let requestedHost = currentHost()
                    do {
                        let status = try await hostModeRepo.fetchHostStatus()
                        dispatch(
                            .statusLoaded(
                                hostId: requestedHost,
                                resources: status.hostResources,
                                servers: status.servers
                            )
                        )
                    } catch {
                        if case DomainError.unauthorized = error {
                            dispatch(.unauthorized)
                        } else {
                            let (_, message) = refusal(error)
                            dispatch(.loadFailed(message))
                        }
                        notifyIfUnauthorized(error)
                    }
                }
            }
        }
    }

    static func makeHostModeStore(
        hostModeRepo: any HostModeRepository,
        currentHost: @escaping @MainActor () -> String?,
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void = { _ in },
        onStatusLoaded: @escaping @MainActor (HostStatus) -> Void = { _ in },
        onStatusChange: @escaping @MainActor () -> Void = {}
    ) -> HostModeStore {
        HostModeStore(initialState: HostModeState(), reducer: HostModeReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            Task {
                switch effect {
                case .fetchHostStatus:
                    do {
                        let status = try await hostModeRepo.fetchHostStatus()
                        dispatch(.statusLoaded(status))
                        if scope.isCurrent {
                            onStatusLoaded(status)
                            onStatusChange()
                        }
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = refusal(error)
                        dispatch(.loadFailed(code: code, message: message))
                    }
                case .resumeHost:
                    do {
                        dispatch(.resumeSucceeded(try await hostModeRepo.resumeHost()))
                    } catch {
                        notifyIfUnauthorized(error)
                        let (code, message) = refusal(error)
                        dispatch(.resumeFailed(code: code, message: message))
                    }
                }
            }
        }
    }

    public static func makeProjectSessionStore(
        projectRepo: any ProjectRepository,
        currentHost: @escaping @MainActor () -> String? = { "default" },
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void = { _ in },
        onClearRealtimeConnectionId: @escaping @Sendable () -> Void = {},
        fetchDetail: (@Sendable (String) async throws -> ProjectSessionDetail)? = nil
    ) -> ProjectSessionStore {
        let loadDetail = fetchDetail ?? { try await projectRepo.fetchSessionDetail(sessionId: $0) }
        @MainActor final class FetchTaskBox {
            var activeFetch: Task<Void, Never>?
            var activeStopTasks: [UUID: Task<Void, Never>] = [:]
        }
        let fetchBox = FetchTaskBox()
        return ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            switch effect {
            case .fetchSession(let sessionId, let generation):
                fetchBox.activeFetch?.cancel()
                fetchBox.activeFetch = Task {
                    guard !Task.isCancelled else { return }
                    do {
                        let detail = try await loadDetail(sessionId)
                        guard !Task.isCancelled else { return }
                        dispatch(.loaded(detail, generation: generation))
                    } catch is CancellationError {
                        return
                    } catch {
                        guard !Task.isCancelled else { return }
                        if let denied = error as? SessionAccessDeniedError {
                            dispatch(.loadUnavailable(statusCode: denied.statusCode, code: denied.code, message: denied.message, generation: generation))
                            return
                        }
                        if case DomainError.unauthorized = error {
                            dispatch(.clearSubagentControls)
                        } else if case DomainError.serverRefused(let code, let message) = error {
                            if ["mobile_readonly", "readonly_forbidden", "forbidden_origin", "token_revoked", "unauthorized", "sign_in_required"].contains(code) {
                                dispatch(.clearSubagentControls)
                            } else if let unavailable = SessionAccessDeniedError.classify(statusCode: nil, code: code),
                                      case .unavailable(let statusCode, let normalizedCode) = unavailable {
                                dispatch(.loadUnavailable(statusCode: statusCode, code: normalizedCode, message: message, generation: generation))
                                return
                            }
                        }
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error), generation: generation))
                    }
                }
            case .compactSession(let sessionId, let focus, let sendToken):
                Task {
                    do {
                        try await projectRepo.compactSession(sessionId: sessionId, focus: focus)
                        dispatch(.compactSucceeded(sessionId: sessionId, sendToken: sendToken))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.compactFailed(sessionId: sessionId, message: Self.errorMessage(error), sendToken: sendToken))
                    }
                }
            case .postMessage(let sessionId, let text, let sendToken, let model, let attachments, let clientMessageId):
                Task {
                    do {
                        let sent = try await SentSessionCapture.send(to: sessionId) {
                            try await projectRepo.sendSessionMessage(
                                sessionId: sessionId,
                                text: text,
                                model: model,
                                attachments: attachments,
                                materialRef: nil,
                                quoteRefs: [],
                                excludeMemoryIds: [],
                                clientMessageId: clientMessageId
                            )
                        }
                        dispatch(.delivered(sessionId: sessionId, sentText: text, sendToken: sendToken, movedTo: sent.movedTo))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(
                            .sendFailed(
                                sessionId: sessionId,
                                message: Self.errorMessage(error),
                                sendToken: sendToken,
                                refusal: MaterialSendRefusalKind.parse(error: error),
                                preserveClientMessageId: SessionClientMessageIdPolicy.shouldPreserve(after: error),
                                isUncertainOutcome: SessionQuestionPhase.isUncertainOutcome(error)
                            )
                        )
                    }
                }
            case .postMessageWithMaterial(let sessionId, let text, let sendToken, let model, let attachments, let materialRef, let clientMessageId):
                Task {
                    do {
                        let sent = try await SentSessionCapture.send(to: sessionId) {
                            try await projectRepo.sendSessionMessage(
                                sessionId: sessionId,
                                text: text,
                                model: model,
                                attachments: attachments,
                                materialRef: materialRef,
                                quoteRefs: [],
                                excludeMemoryIds: [],
                                clientMessageId: clientMessageId
                            )
                        }
                        dispatch(.delivered(sessionId: sessionId, sentText: text, sendToken: sendToken, movedTo: sent.movedTo))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(
                            .sendFailed(
                                sessionId: sessionId,
                                message: Self.errorMessage(error),
                                sendToken: sendToken,
                                refusal: MaterialSendRefusalKind.parse(error: error),
                                preserveClientMessageId: SessionClientMessageIdPolicy.shouldPreserve(after: error),
                                isUncertainOutcome: SessionQuestionPhase.isUncertainOutcome(error)
                            )
                        )
                    }
                }
            case .postMessageWithRecall(
                let sessionId,
                let text,
                let sendToken,
                let model,
                let attachments,
                let materialRef,
                let quoteRefs,
                let clientMessageId
            ):
                Task {
                    do {
                        let sent = try await SentSessionCapture.send(to: sessionId) {
                            try await projectRepo.sendSessionMessage(
                                sessionId: sessionId,
                                text: text,
                                model: model,
                                attachments: attachments,
                                materialRef: materialRef,
                                quoteRefs: quoteRefs,
                                excludeMemoryIds: [],
                                clientMessageId: clientMessageId
                            )
                        }
                        dispatch(.delivered(sessionId: sessionId, sentText: text, sendToken: sendToken, movedTo: sent.movedTo))
                    } catch {
                        notifyIfUnauthorized(error)
                        let recallRefusal: ConversationRecallBlockReason? =
                            ConversationRecallPolicy.isRecallSendError(
                                error,
                                sentQuotes: !quoteRefs.isEmpty,
                                sentExcludes: false
                            )
                            ? ConversationRecallPolicy.classifyError(error)
                            : nil
                        let displayMessage = recallRefusal?.userFacingMessageKo ?? Self.errorMessage(error)
                        dispatch(
                            .sendFailed(
                                sessionId: sessionId,
                                message: displayMessage,
                                sendToken: sendToken,
                                refusal: MaterialSendRefusalKind.parse(error: error),
                                recallRefusal: recallRefusal,
                                preserveClientMessageId: SessionClientMessageIdPolicy.shouldPreserve(after: error),
                                isUncertainOutcome: SessionQuestionPhase.isUncertainOutcome(error)
                            )
                        )
                    }
                }
            case .postInterruptSession(let sessionId):
                Task {
                    do {
                        _ = try await projectRepo.interruptSession(sessionId: sessionId)
                        dispatch(.sessionInterrupted(sessionId: sessionId))
                    } catch {
                        notifyIfUnauthorized(error)
                        dispatch(.interruptFailed(sessionId: sessionId, message: Self.errorMessage(error)))
                    }
                }
            case .postSendQueuedNow(let sessionId, let messageId):
                Task {
                    do {
                        let remaining = try await projectRepo.sendQueuedMessageNow(sessionId: sessionId, messageId: messageId)
                        dispatch(.queuedMessageSentNow(sessionId: sessionId, messageId: messageId, remaining: remaining))
                    } catch {
                        notifyIfUnauthorized(error)
                        let code: String?
                        if case DomainError.serverRefused(let refusedCode, _) = error {
                            code = refusedCode
                        } else {
                            code = nil
                        }
                        dispatch(
                            .queuedMessageActionFailed(
                                sessionId: sessionId,
                                messageId: messageId,
                                code: code,
                                message: Self.errorMessage(error)
                            )
                        )
                    }
                }
            case .deleteQueuedMessage(let sessionId, let messageId, let restoredText, let attachmentCount):
                Task {
                    do {
                        let remaining = try await projectRepo.deleteQueuedMessage(sessionId: sessionId, messageId: messageId)
                        dispatch(
                            .queuedMessageCancelled(
                                sessionId: sessionId,
                                messageId: messageId,
                                restoredText: restoredText,
                                attachmentCount: attachmentCount,
                                remaining: remaining
                            )
                        )
                    } catch {
                        notifyIfUnauthorized(error)
                        let code: String?
                        if case DomainError.serverRefused(let refusedCode, _) = error {
                            code = refusedCode
                        } else {
                            code = nil
                        }
                        dispatch(
                            .queuedMessageActionFailed(
                                sessionId: sessionId,
                                messageId: messageId,
                                code: code,
                                message: Self.errorMessage(error)
                            )
                        )
                    }
                }
            case .postQuestionResponse(let sessionId, let requestId, let response):
                Task {
                    do {
                        try await projectRepo.respondToSessionQuestion(
                            sessionId: sessionId,
                            requestId: requestId,
                            response: response
                        )
                        dispatch(.questionSettled(
                            sessionId: sessionId,
                            requestId: requestId,
                            cancelled: response == .cancel
                        ))
                    } catch {
                        notifyIfUnauthorized(error)
                        let code: String? = if case DomainError.serverRefused(let refusedCode, _) = error {
                            refusedCode
                        } else {
                            nil
                        }
                        dispatch(.questionFailed(
                            sessionId: sessionId,
                            requestId: requestId,
                            code: code,
                            message: Self.errorMessage(error),
                            isUncertainOutcome: SessionQuestionPhase.isUncertainOutcome(error)
                        ))
                    }
                }
            case .postStopSubagent(let sessionId, let itemId, let controlId):
                let taskKey = UUID()
                fetchBox.activeStopTasks[taskKey] = Task {
                    defer { fetchBox.activeStopTasks.removeValue(forKey: taskKey) }
                    do {
                        let status = try await projectRepo.stopSubagent(
                            sessionId: sessionId,
                            itemId: itemId,
                            controlId: controlId
                        )
                        guard !Task.isCancelled else { return }
                        dispatch(.subagentStopAccepted(
                            sessionId: sessionId,
                            itemId: itemId,
                            controlId: controlId,
                            status: status
                        ))
                    } catch is CancellationError {
                        return
                    } catch {
                        guard !Task.isCancelled else { return }
                        notifyIfUnauthorized(error)
                        let code: String?
                        if case DomainError.serverRefused(let refusedCode, _) = error {
                            code = refusedCode
                        } else if case DomainError.unauthorized = error {
                            code = "unauthorized"
                        } else {
                            code = nil
                        }
                        dispatch(.subagentStopFailed(
                            sessionId: sessionId,
                            itemId: itemId,
                            controlId: controlId,
                            code: code,
                            message: Self.errorMessage(error)
                        ))
                    }
                }
            case .cancelPendingStopSubagents:
                for task in fetchBox.activeStopTasks.values {
                    task.cancel()
                }
                fetchBox.activeStopTasks.removeAll()
            case .clearRealtimeConnectionId:
                onClearRealtimeConnectionId()
            }
        }
    }

    public static func makeConnectionStore(
        connectionRepo: any ConnectionRepository,
        deviceRepo: any DeviceRepository,
        pushRepo: any PushRegistrationRepository,
        signer: any BiometricSigner,
        pairRemoteHost: PairRemoteHostUseCase
    ) -> ConnectionStore {
        makeConnectionStore(
            connectionRepo: connectionRepo,
            deviceRepo: deviceRepo,
            pushRepo: pushRepo,
            signer: signer,
            pairRemoteHost: pairRemoteHost,
            pushSync: nil
        )
    }

    static func makeConnectionStore(
        connectionRepo: any ConnectionRepository,
        deviceRepo: any DeviceRepository,
        pushRepo: any PushRegistrationRepository,
        signer: any BiometricSigner,
        pairRemoteHost: PairRemoteHostUseCase,
        pushSync: PushRegistrationCoordinator?
    ) -> ConnectionStore {
        @MainActor final class ConnectionRef {
            weak var store: ConnectionStore?
        }
        let connectionRef = ConnectionRef()
        let resolvedPushSync = pushSync ?? PushRegistrationCoordinator(pushRepo: pushRepo)
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { effect, dispatch in
            let scope = HostScope { connectionRef.store?.state.computerKey }
            let dispatchForHost = scope.limit(dispatch)
            Task {
                switch effect {
                case .loadConnectionState:
                    let profiles = await connectionRepo.loadProfiles()
                    let active = await connectionRepo.activeProfile()
                    let vpn = await connectionRepo.currentVpnStatus()
                    dispatch(.loaded(profiles: profiles, activeId: active?.id, vpn: vpn))
                case .pairURI(let uri, let attemptId):
                    do {
                        let profile = try await pairRemoteHost.execute(
                            rawURI: uri,
                            deviceLabel: Self.deviceLabel,
                            biometricPublicKey: signer.existingPublicKey(),
                            shouldCommit: { @MainActor in
                                guard let currentState = connectionRef.store?.state else { return false }
                                return ConnectionReducer.shouldCommitPairing(state: currentState, attemptId: attemptId)
                            }
                        )
                        resolvedPushSync.reset()
                        dispatch(.pairingSucceeded(profile, attemptId: attemptId))
                    } catch is CancellationError {
                        break
                    } catch {
                        dispatch(.pairingFailed(PairingError.classify(error, phase: .exchange), attemptId: attemptId))
                    }
                case .activateProfile(let id):
                    do {
                        _ = try await connectionRepo.selectProfile(id: id)
                        resolvedPushSync.reset()
                        dispatch(.profileSelected(id))
                    } catch {
                        dispatch(.profileActionFailed("컴퓨터를 전환하지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .removeProfile(let id):
                    do {
                        let previousActiveId = await connectionRepo.activeProfile()?.id
                        try await connectionRepo.deleteProfile(id: id)
                        let nextActiveId = await connectionRepo.activeProfile()?.id
                        if id == previousActiveId || nextActiveId != previousActiveId {
                            resolvedPushSync.reset()
                        }
                        dispatch(.profileDeleted(id, activeId: nextActiveId))
                    } catch {
                        dispatch(.profileActionFailed("컴퓨터를 삭제하지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .probeHealth(let profile):
                    do {
                        dispatchForHost(.healthChecked(try await connectionRepo.checkHealth(profile: profile)))
                    } catch DomainError.unauthorized {
                        dispatchForHost(.sessionUnauthorized)
                    } catch {
                        dispatchForHost(.healthFailed(Self.errorMessage(error)))
                    }
                case .fetchDevices:
                    do {
                        var directory = try await deviceRepo.fetchDevices()
                        let activeScope = await connectionRepo.activeProfile()?.scope
                        if Self.shouldAutoRegisterBiometricKey(
                            scope: activeScope,
                            existingPublicKey: signer.existingPublicKey(),
                            directory: directory
                        ), scope.isCurrent, let key = signer.existingPublicKey() {
                            try await deviceRepo.registerBiometricKey(publicKey: key)
                            directory = try await deviceRepo.fetchDevices()
                        }
                        dispatchForHost(.devicesLoaded(directory))
                    } catch DomainError.unauthorized {
                        dispatchForHost(.sessionUnauthorized)
                    } catch {
                        dispatchForHost(.devicesFailed(Self.errorMessage(error)))
                    }
                case .fetchHostEnvironment(let url, let attemptId):
                    do {
                        dispatch(.hostEnvironmentLoaded(try await connectionRepo.fetchHostEnvironment(baseURL: url), attemptId: attemptId))
                    } catch {
                        dispatch(.hostEnvironmentFailed(PairingError.classify(error, phase: .environmentProbe), attemptId: attemptId))
                    }
                case .registerPendingPush:
                    if let state = connectionRef.store?.state, PushTokenCenter.shared.currentToken != nil {
                        resolvedPushSync.sync(
                            connectionState: state,
                            onRegistered: { dispatchForHost(.pushRegistration(.registered)) },
                            onUnauthorized: { dispatchForHost(.sessionUnauthorized) },
                            onFailed: { message in dispatchForHost(.pushRegistration(.failed(message))) }
                        )
                    } else if PushTokenCenter.shared.currentToken == nil, await NotificationPermission.isAuthorized() {
                        await MainActor.run {
                            PushTokenCenter.requestRemoteRegistration()
                        }
                    }
                case .disconnectCurrent(let profileId):
                    do {
                        do {
                            try await deviceRepo.revokeCurrentDevice()
                        } catch DomainError.unauthorized {
                        }
                        try await connectionRepo.deleteProfile(id: profileId)
                        resolvedPushSync.reset()
                        dispatch(.disconnected(profileId))
                    } catch {
                        dispatch(.disconnectFailed("연결을 해제하지 못했습니다: \(Self.errorMessage(error))"))
                    }
                case .signOutCurrent(let profileId):
                    do {
                        let (client, isAlreadyUnauthorized) = await MainActor.run {
                            let state = connectionRef.store?.state
                            return (state?.workspace?.wave3ParityClient(), state?.requiresRepair == true)
                        }
                        if let client {
                            do {
                                let outcome = try await client.signOut()
                                guard outcome.ok, outcome.hostId == profileId else {
                                    throw DomainError.serverRefused(
                                        code: "sign_out_unconfirmed",
                                        message: "서버에서 로그아웃 완료를 확인하지 못했습니다."
                                    )
                                }
                            } catch DomainError.unauthorized {
                            }
                        } else if !isAlreadyUnauthorized {
                            throw DomainError.noActiveProfile
                        }
                        try await connectionRepo.deleteProfile(id: profileId)
                        resolvedPushSync.reset()
                        dispatch(.disconnected(profileId))
                    } catch {
                        dispatch(.signOutFailed("로그아웃하지 못했습니다: \(Self.errorMessage(error))"))
                    }
                }
            }
        }
        connectionRef.store = connection
        return connection
    }

    public static func makeAccountFailoverStore(
        accountFailoverRepo: any AccountFailoverRepository,
        currentHost: @escaping @MainActor () -> String? = { "default" },
        notifyIfUnauthorized: @escaping @MainActor (Error) -> Void = { _ in }
    ) -> AccountFailoverStore {
        @MainActor final class FetchBox { var activeFetch: Task<Void, Never>? }
        let fetchBox = FetchBox()
        return AccountFailoverStore(initialState: AccountFailoverState(), reducer: AccountFailoverReducer()) { effect, send in
            let scope = HostScope(currentHost)
            let dispatch = scope.limit(send)
            let notifyIfUnauthorized = scope.limit(notifyIfUnauthorized)
            switch effect {
            case .fetchAll(let generation, let startEpoch):
                fetchBox.activeFetch?.cancel()
                fetchBox.activeFetch = Task {
                    do {
                        let snapshot = try await accountFailoverRepo.load()
                        guard !Task.isCancelled else { return }
                        dispatch(.loaded(snapshot, generation: generation, startEpoch: startEpoch))
                    } catch is CancellationError {
                        dispatch(.loadCancelled(generation: generation))
                    } catch {
                        guard !Task.isCancelled else { return }
                        notifyIfUnauthorized(error)
                        dispatch(.loadFailed(Self.errorMessage(error), generation: generation))
                    }
                }
            }
        }
    }
}

struct PushSyncKey: Sendable, Equatable {
    let profileId: String
    let environmentId: String?
    let pairedGeneration: UInt64
    let token: String
    let quietHours: QuietHoursSchedule
}

@MainActor
final class PushRegistrationCoordinator {
    private let pushRepo: any PushRegistrationRepository
    private let defaults: UserDefaults
    private let tokenProvider: () -> String?
    private let timeZoneProvider: () -> String
    private var epoch: UInt64 = 0
    private var lastSyncedKey: PushSyncKey?
    private var inFlightKey: PushSyncKey?
    private var pendingKey: PushSyncKey?
    private var activeTask: Task<Void, Never>?

    init(
        pushRepo: any PushRegistrationRepository,
        defaults: UserDefaults = .standard,
        tokenProvider: @escaping () -> String? = { PushTokenCenter.shared.currentToken },
        timeZoneProvider: @escaping () -> String = { TimeZone.autoupdatingCurrent.identifier }
    ) {
        self.pushRepo = pushRepo
        self.defaults = defaults
        self.tokenProvider = tokenProvider
        self.timeZoneProvider = timeZoneProvider
    }

    var lastSentKey: PushSyncKey? { lastSyncedKey }

    func reset() {
        epoch &+= 1
        activeTask?.cancel()
        activeTask = nil
        lastSyncedKey = nil
        inFlightKey = nil
        pendingKey = nil
    }

    func sync(
        connectionState: ConnectionState,
        onRegistered: @escaping @MainActor () -> Void,
        onUnauthorized: @escaping @MainActor () -> Void,
        onFailed: @escaping @MainActor (String) -> Void
    ) {
        guard !connectionState.requiresRepair,
              let profile = connectionState.activeProfile,
              let token = tokenProvider() else {
            return
        }
        let key = PushSyncKey(
            profileId: profile.id,
            environmentId: profile.environmentId,
            pairedGeneration: connectionState.pairedGeneration,
            token: token,
            quietHours: DevicePreferences.quietHoursSchedule(defaults, timeZoneIdentifier: timeZoneProvider())
        )
        let existingSession = inFlightKey ?? lastSyncedKey
        if let existingSession,
           (existingSession.profileId != key.profileId
               || existingSession.environmentId != key.environmentId
               || existingSession.pairedGeneration != key.pairedGeneration) {
            reset()
        }
        if inFlightKey != nil {
            pendingKey = (inFlightKey == key) ? nil : key
            return
        }
        if lastSyncedKey == key {
            return
        }
        start(
            key: key,
            onRegistered: onRegistered,
            onUnauthorized: onUnauthorized,
            onFailed: onFailed
        )
    }

    private func start(
        key: PushSyncKey,
        onRegistered: @escaping @MainActor () -> Void,
        onUnauthorized: @escaping @MainActor () -> Void,
        onFailed: @escaping @MainActor (String) -> Void
    ) {
        let requestEpoch = epoch
        inFlightKey = key
        activeTask = Task { @MainActor [weak self, pushRepo] in
            guard let self else { return }
            var currentKey = key
            while true {
                guard self.epoch == requestEpoch, !Task.isCancelled else { return }
                self.inFlightKey = currentKey
                do {
                    try await pushRepo.registerApnsToken(currentKey.token, quietHours: currentKey.quietHours)
                    guard self.epoch == requestEpoch, !Task.isCancelled else { return }
                    self.lastSyncedKey = currentKey
                    self.inFlightKey = nil
                    if let next = self.pendingKey {
                        self.pendingKey = nil
                        if next != self.lastSyncedKey {
                            currentKey = next
                            continue
                        }
                    }
                    self.activeTask = nil
                    onRegistered()
                    return
                } catch is CancellationError {
                    return
                } catch DomainError.noActiveProfile {
                    guard self.epoch == requestEpoch else { return }
                    self.inFlightKey = nil
                    self.pendingKey = nil
                    self.activeTask = nil
                    return
                } catch DomainError.unauthorized {
                    guard self.epoch == requestEpoch else { return }
                    self.reset()
                    onUnauthorized()
                    return
                } catch {
                    guard self.epoch == requestEpoch, !Task.isCancelled else { return }
                    self.inFlightKey = nil
                    self.lastSyncedKey = nil
                    if let next = self.pendingKey, next != currentKey {
                        self.pendingKey = nil
                        currentKey = next
                        continue
                    }
                    self.pendingKey = nil
                    self.activeTask = nil
                    onFailed(UserFacingCopy.errorMessageKo(error))
                    return
                }
            }
        }
    }
}

extension AppStores {
    public var shouldPoll: Bool {
        connection.state.shouldPollInForeground
    }

    public func cancelApprovalDecisionsIfBlocked() {
        approvalAccess.cancelApprovalsIfBlocked()
    }

    static let approvalStoppedMessage = "정지 또는 호스트 대기 상태라 승인을 보내지 않았습니다. 상태를 확인한 뒤 다시 시도하세요."
    static let approvalUnconfirmedMessage = "정지되어 승인 전송 결과를 확인하지 못했습니다. 목록에서 처리 상태를 확인하세요."


    public func refreshData() {
        syncConnectionBoundary()
        guard !connection.state.requiresRepair else { return }
        syncSessionScope()
        board.send(.load)
        if !inbox.state.isLoading { inbox.send(.load) }
        bots.send(.load)
        projects.send(.load)
        orchestrator.send(.load)
        notifications.send(.load)
        halt.send(.refresh)
        hostMode.send(.load)
        hostResources.send(.checkStaleness())
        qa.send(.resumeFromBackgroundOrReconnect)
        qa.send(.loadNodes)
        bots.send(.loadResumableSessions)
        if !accountFailover.state.isLoading {
            accountFailover.send(.load)
        }
        if usage.state.errorMessage != nil {
            usage.send(.load)
        }
    }
}
