import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import Foundation
import Observation

public enum AppRoute: Hashable, Sendable {
    case approval(approvalId: String)
    case runEvidence(cardId: String)
    case projectWork(projectId: String)
    case projectSession(projectId: String, sessionId: String, projectName: String, initialTitle: String)
    case workTask(projectId: String, sessionId: String, projectName: String, title: String)
    case newProjectSession(projectId: String, projectName: String)
    case thinkSession(sessionId: String)
    case botThread(botId: String, botName: String, runId: String?)
    case roomDetail(roomId: String, roomName: String)
    case botCatalog
    case schedules
    case healthStudio
    case qaList
    case qaDetail(afRun: String, requestId: String, platform: QaPlatform?, attempt: Int?)
    case hostModeResume
    case notifications
    case settings
    case workflowSettings
    case connectionSettings
    case deviceSettings
    case personalDevice
    case appUpdates
    case usage
    case incidents
    case halt
    case capabilities
    case resultCodes
    case designReference(DesignReference)

    var initialPreference: DeskPreference? {
        switch self {
        case .workflowSettings: .flow
        case .connectionSettings: .connectors
        case .deviceSettings: .device
        default: nil
        }
    }

    fileprivate var isSettings: Bool {
        switch self {
        case .settings, .workflowSettings, .connectionSettings, .deviceSettings: true
        default: false
        }
    }
}

@MainActor
@Observable
public final class AppRouter {
    private var botsOrigin: AppTab = .home
    private var presentationID = UUID()
    public var selectedTab: AppTab = .home {
        didSet {
            guard selectedTab != oldValue else { return }
            presentationID = UUID()
            if selectedTab == .bots { botsOrigin = oldValue }
        }
    }
    public var homePath: [AppRoute] = [] {
        didSet { if selectedTab == .home && oldValue != homePath { presentationID = UUID() } }
    }
    public var confirmationsPath: [AppRoute] = [] {
        didSet { if selectedTab == .confirmations && oldValue != confirmationsPath { presentationID = UUID() } }
    }
    var projectDetailId: String?
    var openedFromArchive: [String: ProjectSessionSummary] = [:]
    var chat: ChatRoot = .unopened
    public var projectsPath: [AppRoute] = [] {
        didSet { if selectedTab == .projects && oldValue != projectsPath { presentationID = UUID() } }
    }
    public var botsPath: [AppRoute] = [] {
        didSet { if selectedTab == .bots && oldValue != botsPath { presentationID = UUID() } }
    }
    public var isPairingPresented: Bool = false
    public var linkNavigationEpoch: UInt64 = 0
    public var pendingDeepLinkURI: String?
    public private(set) var pendingAppLink: AppLink?
    public var linkNotice: String?

    public init() {}

    private var selectedPath: ReferenceWritableKeyPath<AppRouter, [AppRoute]> {
        switch selectedTab {
        case .home: \.homePath
        case .confirmations: \.confirmationsPath
        case .projects: \.projectsPath
        case .bots: \.botsPath
        }
    }

    var isShowingSettings: Bool {
        self[keyPath: selectedPath].last?.isSettings == true
    }

    func closeSettings() {
        guard isShowingSettings else { return }
        var path = self[keyPath: selectedPath]
        while path.last?.isSettings == true { path.removeLast() }
        self[keyPath: selectedPath] = path
    }

    var shellDepth: AgentFlowMobileDepth {
        if !self[keyPath: selectedPath].isEmpty { return .task }
        if selectedTab == .bots { return .botDirectory }
        if selectedTab == .projects, projectDetailId != nil { return .projectDetail }
        return .root
    }

    func shellVisibility(layout: AgentFlowTabLayout, keyboardVisible: Bool) -> RootShellVisibility {
        let depth = shellDepth
        let wide = (depth == .botDirectory && layout.destinations.contains(.bots))
            || (depth == .projectDetail && layout.projectListWidth != nil)
        if !depth.showsTabs(wide: wide) { return depth == .botDirectory ? .botsBack : .hidden }
        return keyboardVisible ? .hidden : .tabs
    }

    func changeWorkProject(from id: String, to next: String?) {
        guard self[keyPath: selectedPath].last == .projectWork(projectId: id) else { return }
        if let next {
            replace(.projectWork(projectId: id), with: .projectWork(projectId: next))
        } else {
            pop()
        }
    }

    var openedSession: LastChat? {
        guard case .projectSession(let projectId, let sessionId, _, _) = self[keyPath: selectedPath].last,
              !projectId.isEmpty else { return nil }
        return LastChat(projectId: projectId, sessionId: sessionId)
    }

    var openedWorkTask: LastChat? {
        guard case .workTask(let projectId, let sessionId, _, _) = self[keyPath: selectedPath].last,
              !projectId.isEmpty else { return nil }
        return LastChat(projectId: projectId, sessionId: sessionId)
    }

    func showChat(_ next: ChatRoot) {
        chat = next
        homePath = []
        selectedTab = .home
    }

    func openCreatedSession(_ sessionId: String, title: String, projectId: String, projectName: String) {
        let form = AppRoute.newProjectSession(projectId: projectId, projectName: projectName)
        let created = ChatRoot.session(projectId: projectId, sessionId: sessionId, projectName: projectName, title: title)
        if homePath.last == form, selectedTab == .home {
            showChat(created)
            return
        }
        replace(form, with: .projectSession(
            projectId: projectId, sessionId: sessionId, projectName: projectName, initialTitle: title
        ))
        if openedSession?.sessionId == sessionId {
            chat = created
        }
    }

    func leavePreviousComputer() {
        projectDetailId = nil
        chat = .unopened
        homePath.removeAll { !$0.isSettings }
        confirmationsPath.removeAll { !$0.isSettings }
        projectsPath.removeAll { !$0.isSettings }
        botsPath.removeAll { !$0.isSettings }
    }

    func reconcileProjects(_ ids: Set<String>) {
        if let projectDetailId, !ids.contains(projectDetailId) {
            self.projectDetailId = nil
        }
        if case .session(let projectId, _, _, _) = chat, !ids.contains(projectId) {
            chat = .unopened
        }
        homePath = reconciled(homePath, available: ids)
        projectsPath = reconciled(projectsPath, available: ids)
    }

    private func reconciled(_ path: [AppRoute], available ids: Set<String>) -> [AppRoute] {
        var include = true
        return path.filter { route in
            switch route {
            case .projectWork(let id), .newProjectSession(let id, _):
                include = ids.contains(id)
            case .projectSession(let id, _, _, _), .workTask(let id, _, _, _):
                include = id.isEmpty || ids.contains(id)
            case .thinkSession:
                include = !ids.isEmpty
            default:
                break
            }
            return include
        }
    }

    public func push(_ route: AppRoute) {
        self[keyPath: selectedPath].append(route)
    }

    func replace(_ expected: AppRoute, with route: AppRoute) {
        guard self[keyPath: selectedPath].last == expected else { return }
        let index = self[keyPath: selectedPath].count - 1
        self[keyPath: selectedPath][index] = route
    }

    func follow(from expected: AppRoute, to route: AppRoute) {
        guard self[keyPath: selectedPath].last == expected else { return }
        push(route)
    }

    func followFromChat(_ sessionId: String, to route: AppRoute) {
        guard selectedTab == .home, homePath.isEmpty,
              case .session(_, let opened, _, _) = chat, opened == sessionId else { return }
        push(route)
    }

    func openWorkTask(_ route: AppRoute) {
        if case .workTask = self[keyPath: selectedPath].last { pop() }
        push(route)
    }

    func returnToPm(_ pm: ChatRoot) {
        guard case .session(let projectId, let pmSessionId, let projectName, let title) = pm else { return }
        let path = self[keyPath: selectedPath]
        let opened = path.lastIndex { route in
            if case .projectSession(_, pmSessionId, _, _) = route { return true }
            return false
        }
        if let opened {
            self[keyPath: selectedPath] = Array(path[...opened])
        } else if selectedTab == .home, case .session(_, pmSessionId, _, _) = chat {
            homePath = []
        } else {
            self[keyPath: selectedPath] = path.dropLast() + [
                .projectSession(projectId: projectId, sessionId: pmSessionId, projectName: projectName, initialTitle: title)
            ]
        }
    }

    func pop() {
        guard !self[keyPath: selectedPath].isEmpty else { return }
        self[keyPath: selectedPath].removeLast()
    }

    func dismissal(for route: AppRoute) -> () -> Void {
        let presentation = presentationID
        return { [weak self] in
            guard let self, self.presentationID == presentation,
                  self[keyPath: self.selectedPath].last == route else { return }
            self.pop()
        }
    }

    func leaveCompactBots() {
        guard selectedTab == .bots, botsPath.isEmpty else { return }
        selectedTab = botsOrigin
    }

    public func handleQaPushPayload(_ payload: QaPushNotificationPayload) {
        openQaAnchor(payload.resumeAnchor)
    }

    public func openQaAnchor(_ anchor: QaResumeAnchor) {
        isPairingPresented = false
        linkNavigationEpoch &+= 1
        selectedTab = .projects
        let target = AppRoute.qaDetail(
            afRun: anchor.afRun,
            requestId: anchor.requestId,
            platform: anchor.platform,
            attempt: anchor.attempt
        )
        if projectsPath.last != target {
            projectsPath.append(target)
        }
    }

    public func handleDeepLink(_ url: URL) {
        if let anchor = QaPushNotificationPayload.parseDeepLink(url) {
            openQaAnchor(anchor)
            return
        }
        let scheme = url.scheme?.lowercased()
        guard scheme == "agentflow" || scheme == "afdesk-pair" else { return }
        if AppLink.isPairing(url) {
            pendingDeepLinkURI = url.absoluteString
            isPairingPresented = true
        } else if let link = AppLink.parse(url) {
            receive(link)
        } else {
            linkNotice = "링크 주소가 올바르지 않아 화면을 열지 않았습니다."
        }
    }

    func handleNotificationTap(_ tap: NotificationTap) {
        switch tap {
        case .qa(let payload): handleQaPushPayload(payload)
        case .approval(let link), .workRequest(let link): receive(link)
        }
    }

    func receive(_ link: AppLink) {
        linkNotice = nil
        pendingAppLink = link
    }

    func openPendingAppLink(connection: ConnectionState, bots: [BotSummary], projects: [ProjectSummary]) {
        guard let link = pendingAppLink else { return }
        guard let profile = connection.activeProfile else {
            if connection.hasLoadedProfiles {
                linkNotice = "연결된 컴퓨터가 없습니다. 컴퓨터를 연결하면 이 링크를 엽니다."
            }
            return
        }
        let currentDeviceId = connection.devices.first(where: \.isCurrent)?.id
        let needsDevice = link.deviceId != nil && currentDeviceId == nil
            && link.isAddressed(to: profile, deviceId: link.deviceId)
        if needsDevice, !connection.hasCheckedDevices { return }
        pendingAppLink = nil
        linkNotice = nil
        if needsDevice {
            linkNotice = "이 휴대폰에서 열 링크인지 확인하지 못했습니다. 연결 상태를 확인한 뒤 다시 열어 주세요."
            return
        }
        guard link.isAddressed(to: profile, deviceId: currentDeviceId) else {
            linkNotice = "지금 연결된 컴퓨터의 링크가 아닙니다. 설정에서 해당 컴퓨터로 전환한 뒤 다시 열어 주세요."
            return
        }
        isPairingPresented = false
        linkNavigationEpoch &+= 1
        switch link.target {
        case .approval(let id):
            open(.approval(approvalId: id))
        case .bot(let id):
            open(Self.botRoute(id: id, bots: bots))
        case .session(let id, let projectName):
            open(Self.sessionRoute(id: id, projectName: projectName, projects: projects))
        case .workTask(let projectId, let sessionId):
            if case .workTask(_, sessionId, _, _) = self[keyPath: selectedPath].last { return }
            open(Self.workTaskRoute(sessionId: sessionId, projectId: projectId, title: "나눈 작업", projects: projects))
        case .room(let id):
            open(.roomDetail(roomId: id, roomName: "그룹 대화"))
        case .notifications:
            open(.notifications)
        }
    }

    func openNotification(_ item: NotificationItem, bots: [BotSummary], projects: [ProjectSummary]) {
        if item.isWorkRequest, let sessionId = item.sessionId {
            open(Self.workTaskRoute(sessionId: sessionId, projectId: item.projectId ?? "", title: item.title, projects: projects))
        } else if item.isApproval {
            open(.approval(approvalId: item.id))
        } else if let sessionId = item.sessionId {
            if let bot = bots.first(where: { $0.id == sessionId || $0.activeRunId == sessionId }) {
                open(Self.botRoute(id: bot.id, bots: bots))
            } else {
                open(Self.sessionRoute(id: sessionId, projectId: item.projectId, title: item.title, projects: projects))
            }
        } else {
            selectedTab = .confirmations
            confirmationsPath = []
        }
    }

    private func open(_ route: AppRoute) {
        guard self[keyPath: selectedPath].last != route else { return }
        push(route)
    }

    static func workTaskRoute(sessionId: String, projectId: String, title: String, projects: [ProjectSummary]) -> AppRoute {
        .workTask(
            projectId: projectId, sessionId: sessionId,
            projectName: projects.first { $0.id == projectId }?.name ?? "", title: title
        )
    }

    private static func botRoute(id: String, bots: [BotSummary]) -> AppRoute {
        let bot = bots.first { $0.id == id }
        return .botThread(botId: id, botName: bot?.displayName ?? "봇 대화", runId: bot?.activeRunId)
    }

    private static func sessionRoute(
        id: String,
        projectId: String? = nil,
        projectName: String = "",
        title: String = "대화",
        projects: [ProjectSummary]
    ) -> AppRoute {
        let project = projects.first { project in project.openableSessions.contains { $0.id == id } }
            ?? projects.first { $0.id == projectId }
        let session = project?.openableSessions.first { $0.id == id }
        return .projectSession(
            projectId: project?.id ?? "",
            sessionId: id,
            projectName: project?.name ?? projectName,
            initialTitle: session?.title ?? title
        )
    }
}

@MainActor
@Observable
public final class BotLiveStreamViewModel {
    public private(set) var sessionState = AgUiSessionState()
    private let client: any AgUiStreamingClient
    private let progressClient: any DeskProgressStreamingClient
    private let profileStore: RemoteProfileStore
    private var streamTask: Task<Void, Never>?
    private var progressStreamTask: Task<Void, Never>?
    private var currentBotId: String?
    private var currentRunId: String?
    private let cardClient: any GenUiCardClient
    private let cardAuthority: GenUiSubmissionAuthority
    private let recoveryPolicy: AgUiReconnectPolicy
    private var cardSource: CardSource?
    private var recoveryTask: Task<Void, Never>?
    private var savedCards: [AgUiActivityItem] = []
    private var savedConversation: [UInt8]?
    private var cardRefresh = 0
    private var savedCardsUnavailable = true
    @ObservationIgnored private var cardRead = 0

    struct CardQuery: Equatable {
        let thread: GenUiThread
        let conversation: String?
        let revision: Int
        let refresh: Int

        static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.thread.hostId.utf8.elementsEqual(rhs.thread.hostId.utf8)
                && lhs.thread.botId.utf8.elementsEqual(rhs.thread.botId.utf8)
                && lhs.conversation.map { Array($0.utf8) } == rhs.conversation.map { Array($0.utf8) }
                && lhs.revision == rhs.revision && lhs.refresh == rhs.refresh
        }
    }

    func requestCardRefresh() {
        cardRefresh += 1
    }

    var cardQuery: CardQuery? {
        guard sessionState.connectionStatus == .connected, let cardSource else { return nil }
        return CardQuery(
            thread: cardSource.thread, conversation: sessionState.activeConversationId, revision: sessionState.botChatRevision,
            refresh: cardRefresh
        )
    }

    func refreshSavedCards() async {
        guard let source = cardSource, let query = cardQuery else { return }
        cardRead += 1
        let request = cardRead
        do {
            let list = try await cardClient.fetchGenUiCards(host: source.host, botId: source.thread.botId)
            guard !Task.isCancelled, cardRead == request, query == cardQuery, cardSource?.matches(source) == true else { return }
            savedCards = list.activities(for: query.thread.botId, conversationId: query.conversation)
            savedConversation = query.conversation.map { Array($0.utf8) }
            savedCardsUnavailable = false
        } catch {
            guard !Task.isCancelled, cardRead == request, query == cardQuery, cardSource?.matches(source) == true else { return }
            savedCardsUnavailable = true
            switch error {
            case DomainError.networkFailure, DomainError.transportFailure: break
            default: savedCards = []
            }
        }
    }

    func visibleActivities(hostId: String?, botId: String, conversationId: String?) -> [AgUiActivityItem] {
        let current = sessionState.activities
        let conversation = conversationId.map { Array($0.utf8) }
        guard let source = cardSource, let hostId, source.thread.hostId.utf8.elementsEqual(hostId.utf8),
              source.thread.botId.utf8.elementsEqual(botId.utf8), savedConversation == conversation,
              sessionState.activeConversationId.map({ Array($0.utf8) }) == conversation else { return current }
        let known = Set(current.map(\.exactId))
        return current + savedCards.filter { !known.contains($0.exactId) }
    }

    private struct CardSource {
        let host: RemoteHostProfile
        let thread: GenUiThread

        func matches(_ other: CardSource) -> Bool {
            let isSameEnvironment = host.environmentId == nil || other.host.environmentId == nil
                || host.environmentId == other.host.environmentId
            return thread.hostId.utf8.elementsEqual(other.thread.hostId.utf8)
                && thread.botId.utf8.elementsEqual(other.thread.botId.utf8)
                && host.baseURL == other.host.baseURL && isSameEnvironment
        }
    }

    public init(
        client: any AgUiStreamingClient = Container.shared.agUiStreamClient(),
        progressClient: any DeskProgressStreamingClient = Container.shared.deskProgressStreamClient(),
        profileStore: RemoteProfileStore = Container.shared.remoteProfileStore(),
        cardClient: any GenUiCardClient = Container.shared.genUiCardClient(),
        cardAuthority: GenUiSubmissionAuthority = Container.shared.genUiSubmissionAuthority(),
        recoveryPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy()
    ) {
        self.cardClient = cardClient
        self.cardAuthority = cardAuthority
        self.recoveryPolicy = recoveryPolicy
        self.client = client
        self.progressClient = progressClient
        self.profileStore = profileStore
    }

    public func connect(botId: String, runId: String?) {
        currentBotId = botId
        currentRunId = runId
        disconnect()
        streamTask = Task { [weak self] in
            guard let self else { return }
            guard let profile = await self.profileStore.activeProfile(),
                  let url = profile.agUiStreamURL(botId: botId, runId: runId) else {
                self.sessionState.connectionStatus = .failed("연결된 Desk 호스트가 없습니다.")
                return
            }
            let thread = GenUiThread(hostId: profile.id, botId: botId)
            let rawToken = await self.profileStore.bearerToken(for: profile.id)
            guard !Task.isCancelled else { return }
            self.openCards(from: CardSource(host: profile, thread: thread))
            let isSecureTransport = profile.transport == .loopback || profile.baseURL.scheme?.lowercased() == "https"
            let token = isSecureTransport ? rawToken : nil
            var hasConnectedBefore = false
            for await output in self.client.stream(url: url, bearerToken: token) {
                if Task.isCancelled { break }
                switch output {
                case .status(let status):
                    let isReconnect = status == .connected && hasConnectedBefore
                    if status == .connected {
                        hasConnectedBefore = true
                    }
                    self.sessionState.connectionStatus = status
                    if isReconnect {
                        self.sessionState.requestBotResync()
                    }
                    if status == .connected { self.recoverCards() }
                case .event(let event):
                    self.sessionState = self.cardAuthority.receive(event, in: thread, state: self.sessionState)
                    if case .genUiActivity = event { self.recoverCardsIfIdle() }
                case .unverifiedGenUi:
                    self.cardAuthority.holdThread(thread)
                    self.recoverCardsIfIdle()
                }
            }
        }
        progressStreamTask = Task { [weak self] in
            guard let self else { return }
            for await event in self.progressClient.streamProgressEvents(botId: botId, runId: runId) {
                if Task.isCancelled { break }
                self.sessionState = AgUiStateReducer.apply(event, to: self.sessionState)
            }
        }
    }

    private func openCards(from source: CardSource) {
        if let cardSource, !cardSource.matches(source) {
            sessionState = AgUiSessionState(activeConversationId: sessionState.activeConversationId)
        }
        cardSource = source
    }

    public func isSubmissionHeld(_ activity: AgUiActivityItem, onHost hostId: String? = nil) -> Bool {
        guard let cardSource, hostId.map({ $0.utf8.elementsEqual(cardSource.thread.hostId.utf8) }) ?? true else { return true }
        if let live = sessionState.activities.first(where: { $0.exactId == activity.exactId }) {
            guard live == activity else { return true }
        } else {
            guard !savedCardsUnavailable, cardQuery != nil,
                  savedConversation == sessionState.activeConversationId.map({ Array($0.utf8) }),
                  savedConversation == activity.content["conversationId"]?.stringValue.map({ Array($0.utf8) }),
                  savedCards.contains(where: { $0.exactId == activity.exactId && $0 == activity }) else { return true }
        }
        return cardAuthority.isHeld(activity, in: cardSource.thread)
    }

    public func recoverCards() {
        recoveryTask?.cancel()
        recoveryTask = nil
        guard let cardSource else { return }
        recoveryTask = Task { [weak self] in
            await self?.recoverCards(in: cardSource.thread, host: cardSource.host)
        }
    }

    private func recoverCardsIfIdle() {
        if recoveryTask == nil { recoverCards() }
    }

    private func recoverCards(in thread: GenUiThread, host: RemoteHostProfile) async {
        var failures = 0
        while !Task.isCancelled, let ticket = cardAuthority.beginRecovery(thread) {
            do {
                let list = try await cardClient.fetchGenUiCards(host: host, botId: thread.botId)
                guard !Task.isCancelled else { return }
                if let fresh = cardAuthority.freshCards(in: list, for: ticket) {
                    let isComplete = cardAuthority.finishRecovery(ticket, with: list)
                    sessionState = AgUiStateReducer.replaceCards(with: fresh, in: sessionState)
                    if isComplete { break }
                }
                failures = 0
            } catch {
                failures += 1
            }
            guard failures < recoveryPolicy.maxAttempts else { break }
            try? await Task.sleep(for: .seconds(recoveryPolicy.delaySeconds(forAttempt: failures)))
        }
        if !Task.isCancelled { recoveryTask = nil }
    }

    public func updateActiveConversationId(_ conversationId: String?) {
        let nextConversationId = BotMessageMergePolicy.normalizedId(conversationId)
        let previousConversationId = BotMessageMergePolicy.normalizedId(sessionState.activeConversationId)
        let changed: Bool
        switch (previousConversationId, nextConversationId) {
        case (nil, nil):
            changed = false
        case (let lhs?, let rhs?):
            changed = !lhs.utf8.elementsEqual(rhs.utf8)
        default:
            changed = true
        }
        sessionState.activeConversationId = nextConversationId
        guard changed else { return }
        sessionState.activeStreamMessageId = nil
        sessionState.activeStreamConversationId = nil
        sessionState.liveProgressLabel = nil
        sessionState.liveProgressPhase = nil
        sessionState.activeChatMessageIds = []
        sessionState.lastTerminalBotChatMessage = nil
    }

    public func reconcileStream(with messages: [BotChatMessage], conversationId: String?) {
        sessionState = AgUiStateReducer.reconcileStream(
            with: messages,
            conversationId: conversationId,
            in: sessionState
        )
    }

    public func reconnect() {
        guard let currentBotId else { return }
        connect(botId: currentBotId, runId: currentRunId)
    }

    public func disconnect() {
        cardRead += 1
        cardRefresh += 1
        sessionState.connectionStatus = .disconnected
        savedConversation = nil
        savedCards = []
        savedCardsUnavailable = true
        streamTask?.cancel()
        streamTask = nil
        progressStreamTask?.cancel()
        progressStreamTask = nil
        recoveryTask?.cancel()
        recoveryTask = nil
    }
}
