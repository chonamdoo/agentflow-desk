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
    case projectDiff(projectId: String)
    case projectPermission(projectId: String)
    case projectSession(projectId: String, sessionId: String, projectName: String, initialTitle: String)
    case newProjectSession(projectId: String, projectName: String)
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
    case permissionSettings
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
        case .permissionSettings: .permissions
        default: nil
        }
    }

    fileprivate var isSettings: Bool {
        switch self {
        case .settings, .workflowSettings, .connectionSettings, .deviceSettings, .permissionSettings: true
        default: false
        }
    }
}

public enum HostStartupRestoreState: Equatable, Sendable {
    case pending
    case completed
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
    public var projectsPath: [AppRoute] = [] {
        didSet { if selectedTab == .projects && oldValue != projectsPath { presentationID = UUID() } }
    }
    public var botsPath: [AppRoute] = [] {
        didSet { if selectedTab == .bots && oldValue != botsPath { presentationID = UUID() } }
    }

    package func startWithoutProject() {
        homePath = []
        selectedTab = .home
    }
    public var pendingScheduleRoutineId: String?
    public let sheetCoordinator = NaraSheetCoordinator()
    private var hostStartupRestoreStates: [String: HostStartupRestoreState] = [:]
    private var hostProjectsLoaded: Set<String> = []
    private var pendingColdStartSession: (hostId: String, sessionId: String)?
    private let lastSessionDefaults: UserDefaults
    private var hasEvaluatedFirstRunPairing = false
    public var isFirstRunPairingActive = false
    public var activeHostId: String?

    private static let everRegisteredKey = "pairing.hasEverRegistered"
    private static let skippedFirstRunKey = "pairing.hasSkippedFirstRun"

    private var _isPairingPresented: Bool = false
    public var isPairingPresented: Bool {
        get { _isPairingPresented }
        set {
            if newValue {
                guard !_isPairingPresented else { return }
                guard sheetCoordinator.presentSheet(id: "pairing") else { return }
                _isPairingPresented = true
            } else {
                _isPairingPresented = false
                sheetCoordinator.dismissSheet(id: "pairing")
            }
        }
    }
    private var _isUsagePresented: Bool = false
    public var isUsagePresented: Bool {
        get { _isUsagePresented }
        set {
            if newValue {
                guard !_isUsagePresented else { return }
                guard sheetCoordinator.presentSheet(id: "usage-sheet") else { return }
                _isUsagePresented = true
            } else {
                _isUsagePresented = false
                sheetCoordinator.dismissSheet(id: "usage-sheet")
            }
        }
    }
    public var linkNavigationEpoch: UInt64 = 0
    public var pendingDeepLinkURI: String?
    public private(set) var pendingAppLink: AppLink?
    public private(set) var appLinkRequests = 0
    public var linkNotice: String?
    public var generalRedirectNotice: String?

    public init(lastSessionDefaults: UserDefaults = .standard) {
        self.lastSessionDefaults = lastSessionDefaults
    }

    public var isWithinPhoneDepthLimit: Bool {
        NaraShellDepth.isAllowed(self[keyPath: selectedPath].count)
    }

    public func recordLastProjectSession(hostId: String?, projectId: String, sessionId: String) {
        guard let hostId, !hostId.isEmpty, !projectId.isEmpty, !sessionId.isEmpty else { return }
        lastSessionDefaults.set(["projectId": projectId, "sessionId": sessionId], forKey: Self.lastSessionKey(hostId: hostId))
    }

    public func lastProjectSession(hostId: String?) -> (projectId: String, sessionId: String)? {
        guard let hostId, !hostId.isEmpty,
              let stored = lastSessionDefaults.dictionary(forKey: Self.lastSessionKey(hostId: hostId)),
              let projectId = stored["projectId"] as? String, !projectId.isEmpty,
              let sessionId = stored["sessionId"] as? String, !sessionId.isEmpty else {
            return nil
        }
        return (projectId, sessionId)
    }

    public func resolveStartupSession(hostId: String?, projects: [ProjectSummary]) -> AppRoute? {
        let activeSessionsByProject: [(ProjectSummary, ProjectSessionSummary)] = projects
            .flatMap { project in
                project.sessions
                    .filter { !$0.isArchived && ($0.projectId.isEmpty || $0.projectId == project.id) }
                    .map { (project, $0) }
            }
            .sorted {
                ($0.1.updatedAt ?? .distantPast) > ($1.1.updatedAt ?? .distantPast)
            }
        if let saved = lastProjectSession(hostId: hostId) {
            if let match = activeSessionsByProject.first(where: { $0.0.id == saved.projectId && $0.1.id == saved.sessionId }) {
                return .projectSession(
                    projectId: match.0.id,
                    sessionId: match.1.id,
                    projectName: match.0.name,
                    initialTitle: match.1.title
                )
            }
            if let latestInProject = activeSessionsByProject.first(where: { $0.0.id == saved.projectId }) {
                return .projectSession(
                    projectId: latestInProject.0.id,
                    sessionId: latestInProject.1.id,
                    projectName: latestInProject.0.name,
                    initialTitle: latestInProject.1.title
                )
            }
        }
        if let latest = activeSessionsByProject.first {
            return .projectSession(
                projectId: latest.0.id,
                sessionId: latest.1.id,
                projectName: latest.0.name,
                initialTitle: latest.1.title
            )
        }
        return nil
    }

    public func startupRestoreState(for hostId: String?) -> HostStartupRestoreState {
        guard let hostId, !hostId.isEmpty else { return .completed }
        return hostStartupRestoreStates[hostId, default: .pending]
    }

    @discardableResult
    public func markHostProjectsLoaded(hostId: String?, projects: [ProjectSummary]) -> Bool {
        guard let hostId, !hostId.isEmpty else { return false }
        hostProjectsLoaded.insert(hostId)
        if let pending = pendingColdStartSession, pending.hostId == hostId {
            for project in projects {
                if let session = project.sessions.first(where: { $0.id == pending.sessionId && !$0.isArchived && $0.projectId == project.id }) {
                    recordLastProjectSession(hostId: hostId, projectId: project.id, sessionId: session.id)
                    pendingColdStartSession = nil
                    break
                }
            }
        }
        return openLastProjectSessionIfNeeded(hostId: hostId, projects: projects, didFinishInitialLoad: true)
    }

    @discardableResult
    public func openLastProjectSessionIfNeeded(
        hostId: String?,
        projects: [ProjectSummary],
        didFinishInitialLoad: Bool = false
    ) -> Bool {
        guard let hostId, !hostId.isEmpty,
              hostStartupRestoreStates[hostId, default: .pending] == .pending else {
            return false
        }
        if didFinishInitialLoad {
            hostProjectsLoaded.insert(hostId)
        }
        guard selectedTab == .home,
              homePath.isEmpty,
              pendingAppLink == nil,
              !isPairingPresented else {
            return false
        }
        guard hostProjectsLoaded.contains(hostId) else {
            return false
        }
        hostStartupRestoreStates[hostId] = .completed
        guard let route = resolveStartupSession(hostId: hostId, projects: projects) else {
            return false
        }
        homePath.append(route)
        return true
    }

    public func markStartupRestoreHandled(for hostId: String?) {
        guard let hostId, !hostId.isEmpty else { return }
        hostStartupRestoreStates[hostId] = .completed
    }

    public func resetStartupRestore(for hostId: String?) {
        guard let hostId, !hostId.isEmpty else { return }
        hostStartupRestoreStates[hostId] = .pending
        hostProjectsLoaded.remove(hostId)
        if pendingColdStartSession?.hostId != hostId {
            pendingColdStartSession = nil
        }
    }

    private static func lastSessionKey(hostId: String) -> String {
        "nara.lastSession.\(hostId)"
    }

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

    var isViewingSettingsOrUpdates: Bool {
        guard let last = self[keyPath: selectedPath].last else { return false }
        return last.isSettings || last == .appUpdates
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

    func leavePreviousComputer() {
        isUsagePresented = false
        projectDetailId = nil
        homePath.removeAll { !$0.isSettings }
        confirmationsPath.removeAll { !$0.isSettings }
        projectsPath.removeAll { !$0.isSettings }
        botsPath.removeAll { !$0.isSettings }
    }

    func reconcileProjects(_ ids: Set<String>) {
        if let projectDetailId, !ids.contains(projectDetailId) {
            self.projectDetailId = nil
        }
        homePath = reconciled(homePath, available: ids)
        confirmationsPath = reconciled(confirmationsPath, available: ids)
        projectsPath = reconciled(projectsPath, available: ids)
        botsPath = reconciled(botsPath, available: ids)
    }

    private func reconciled(_ path: [AppRoute], available ids: Set<String>) -> [AppRoute] {
        var include = true
        return path.filter { route in
            switch route {
            case .projectWork(let id), .projectDiff(let id), .projectPermission(let id), .newProjectSession(let id, _):
                include = ids.contains(id)
            case .projectSession(let id, _, _, _):
                include = id.isEmpty || ids.contains(id)
            default:
                break
            }
            return include
        }
    }

    public func push(_ route: AppRoute) {
        if selectedTab == .home, !isPairingPresented {
            markStartupRestoreHandled(for: activeHostId)
        }
        if case .projectSession(let projectId, let sessionId, _, _) = route {
            if !projectId.isEmpty {
                recordLastProjectSession(hostId: activeHostId, projectId: projectId, sessionId: sessionId)
                pendingColdStartSession = nil
            } else if let activeHostId, !activeHostId.isEmpty {
                pendingColdStartSession = (hostId: activeHostId, sessionId: sessionId)
            }
        }
        self[keyPath: selectedPath].append(route)
    }

    func replace(_ expected: AppRoute, with route: AppRoute) {
        guard self[keyPath: selectedPath].last == expected else { return }
        if case .projectSession(let projectId, let sessionId, _, _) = route {
            if !projectId.isEmpty {
                recordLastProjectSession(hostId: activeHostId, projectId: projectId, sessionId: sessionId)
                pendingColdStartSession = nil
            }
        }
        let index = self[keyPath: selectedPath].count - 1
        self[keyPath: selectedPath][index] = route
    }

    func follow(from expected: AppRoute, to route: AppRoute) {
        guard self[keyPath: selectedPath].last == expected else { return }
        push(route)
    }

    func pop() {
        guard !self[keyPath: selectedPath].isEmpty else { return }
        self[keyPath: selectedPath].removeLast()
    }

    func openWorkTaskSession(
        projectId: String,
        projectName: String,
        sessionId: String,
        title: String,
        parentSessionId: String
    ) {
        let route = AppRoute.projectSession(
            projectId: projectId,
            sessionId: sessionId,
            projectName: projectName,
            initialTitle: title
        )
        let path = self[keyPath: selectedPath]
        if case .projectSession(_, let currentId, _, _) = path.last {
            if currentId == sessionId {
                return
            }
            if currentId != parentSessionId {
                replace(path.last!, with: route)
                return
            }
        }
        push(route)
    }

    func returnToParentPm(projectId: String, projectName: String, parentSessionId: String, parentTitle: String) {
        let path = self[keyPath: selectedPath]
        if path.count >= 2,
           case .projectSession(_, let previousId, _, _) = path[path.count - 2],
           previousId == parentSessionId {
            pop()
            return
        }
        let target = AppRoute.projectSession(
            projectId: projectId,
            sessionId: parentSessionId,
            projectName: projectName,
            initialTitle: parentTitle
        )
        if let last = path.last {
            replace(last, with: target)
        } else {
            push(target)
        }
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
        hasEvaluatedFirstRunPairing = true
        isFirstRunPairingActive = false
        isPairingPresented = false
        sheetCoordinator.reset()
        markStartupRestoreHandled(for: activeHostId)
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

    public var hasEverRegisteredMac: Bool {
        get { lastSessionDefaults.bool(forKey: Self.everRegisteredKey) }
        set { lastSessionDefaults.set(newValue, forKey: Self.everRegisteredKey) }
    }

    public var hasSkippedFirstRunPairing: Bool {
        get { lastSessionDefaults.bool(forKey: Self.skippedFirstRunKey) }
        set { lastSessionDefaults.set(newValue, forKey: Self.skippedFirstRunKey) }
    }

    @discardableResult
    public func evaluateFirstRunPairing(connection: ConnectionState) -> Bool {
        if !connection.profiles.isEmpty || connection.activeProfile != nil {
            hasEverRegisteredMac = true
            isFirstRunPairingActive = false
            hasEvaluatedFirstRunPairing = true
            return false
        }
        let hasPendingLink = pendingAppLink != nil || pendingDeepLinkURI != nil || linkNotice != nil
        if hasPendingLink {
            hasEvaluatedFirstRunPairing = true
            return false
        }
        guard FirstRunPairingPolicy.shouldAutoPresent(
            hasLoadedProfiles: connection.hasLoadedProfiles,
            profilesIsEmpty: connection.profiles.isEmpty,
            hasActiveProfile: connection.activeProfile != nil,
            hasEverRegistered: hasEverRegisteredMac,
            hasSkippedFirstRun: hasSkippedFirstRunPairing,
            hasEvaluatedThisLaunch: hasEvaluatedFirstRunPairing,
            hasPendingDeepLink: hasPendingLink,
            isPairingPresented: isPairingPresented
        ) else {
            return false
        }
        isPairingPresented = true
        guard isPairingPresented else {
            return false
        }
        hasEvaluatedFirstRunPairing = true
        isFirstRunPairingActive = true
        return true
    }

    public func skipFirstRunPairing() {
        hasEvaluatedFirstRunPairing = true
        hasSkippedFirstRunPairing = true
        isFirstRunPairingActive = false
        isPairingPresented = false
    }

    public func markDeviceRegistered() {
        hasEverRegisteredMac = true
        hasEvaluatedFirstRunPairing = true
        isFirstRunPairingActive = false
    }

    public func handleDeepLink(_ url: URL, currentPairingStage: PairingStage = .idle) {
        if let anchor = QaPushNotificationPayload.parseDeepLink(url) {
            openQaAnchor(anchor)
            return
        }
        let scheme = url.scheme?.lowercased()
        guard scheme == "agentflow" || scheme == "afdesk-pair" else { return }
        hasEvaluatedFirstRunPairing = true
        if AppLink.isPairing(url) {
            if !isPairingPresented {
                isUsagePresented = false
                sheetCoordinator.reset()
                linkNavigationEpoch &+= 1
                isPairingPresented = true
            }
            if isPairingPresented {
                pendingDeepLinkURI = url.absoluteString
            }
        } else if let link = AppLink.parse(url) {
            receive(link)
        } else {
            if currentPairingStage == .idle {
                if isFirstRunPairingActive {
                    skipFirstRunPairing()
                } else {
                    isPairingPresented = false
                }
            }
            linkNotice = "링크 주소가 올바르지 않아 화면을 열지 않았습니다."
        }
    }

    func handleNotificationTap(_ tap: NotificationTap) {
        switch tap {
        case .qa(let payload): handleQaPushPayload(payload)
        case .approval(let link): receive(link)
        }
    }

    func receive(_ link: AppLink) {
        hasEvaluatedFirstRunPairing = true
        linkNotice = nil
        pendingAppLink = link
        appLinkRequests += 1
    }

    func openPendingAppLink(connection: ConnectionState, bots: [BotSummary], projects: [ProjectSummary]) {
        guard let link = pendingAppLink else { return }
        guard !isPairingPresented || !connection.stage.isActive else { return }
        guard let profile = connection.activeProfile else {
            if connection.hasLoadedProfiles {
                if isFirstRunPairingActive {
                    skipFirstRunPairing()
                }
                linkNotice = "연결된 컴퓨터가 없습니다. 컴퓨터를 연결하면 이 링크를 엽니다."
            }
            return
        }
        isFirstRunPairingActive = false
        let currentDeviceId = connection.devices.first(where: \.isCurrent)?.id
        let needsDevice = link.deviceId != nil && currentDeviceId == nil
            && link.isAddressed(to: profile, deviceId: link.deviceId)
        if needsDevice, !connection.hasCheckedDevices { return }
        pendingAppLink = nil
        linkNotice = nil
        if needsDevice {
            linkNotice = "이 휴대폰에서 열 링크인지 확인하지 못했습니다. 연결 상태를 확인한 뒤 다시 열어 주세요."
            markStartupRestoreHandled(for: profile.id)
            return
        }
        guard link.isAddressed(to: profile, deviceId: currentDeviceId) else {
            linkNotice = "지금 연결된 컴퓨터의 링크가 아닙니다. 설정에서 해당 컴퓨터로 전환한 뒤 다시 열어 주세요."
            markStartupRestoreHandled(for: profile.id)
            return
        }
        isPairingPresented = false
        sheetCoordinator.reset()
        activeHostId = profile.id
        markStartupRestoreHandled(for: profile.id)
        linkNavigationEpoch &+= 1
        switch link.target {
        case .approval(let id):
            open(.approval(approvalId: id))
        case .bot(let id):
            open(Self.botRoute(id: id, bots: bots))
        case .session(let id, let projectName):
            open(Self.sessionRoute(id: id, projectName: projectName, projects: projects))
        case .room(let id):
            open(.roomDetail(roomId: id, roomName: "그룹 대화"))
        case .notifications:
            open(.notifications)
        }
    }

    func openNotification(_ item: NotificationItem, bots: [BotSummary], projects: [ProjectSummary]) {
        if item.isApproval {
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
        let project = projects.first { project in project.sessions.contains { $0.id == id } }
            ?? projects.first { $0.id == projectId }
        let session = project?.sessions.first { $0.id == id }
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
    public private(set) var hasAttemptedConnect = false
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
        hasAttemptedConnect = true
        sessionState.connectionStatus = .connecting
        streamTask = Task { [weak self] in
            guard let self else { return }
            guard let profile = await self.profileStore.activeProfile(),
                  let url = profile.agUiStreamURL(botId: botId, runId: runId) else {
                self.sessionState.connectionStatus = .failed("연결된 Nara 호스트가 없습니다.")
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
            sessionState = AgUiSessionState(
                connectionStatus: sessionState.connectionStatus,
                activeConversationId: sessionState.activeConversationId
            )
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
