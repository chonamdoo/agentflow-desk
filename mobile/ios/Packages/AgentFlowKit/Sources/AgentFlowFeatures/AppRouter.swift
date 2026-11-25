import AgentFlowAGUI
import AgentFlowData
import AgentFlowDomain
import Factory
import Foundation
import Observation

public enum AppTab: String, CaseIterable, Hashable, Sendable {
    case home
    case inbox
    case bots
    case projects
    case settings

    public var title: String {
        switch self {
        case .home: return "Home"
        case .inbox: return "Needs You"
        case .bots: return "Bots"
        case .projects: return "Projects"
        case .settings: return "Connect"
        }
    }

    public var symbolName: String {
        switch self {
        case .home: return "sparkles"
        case .inbox: return "tray.and.arrow.down.fill"
        case .bots: return "cpu.fill"
        case .projects: return "folder.fill"
        case .settings: return "network"
        }
    }
}

public enum AppRoute: Hashable, Sendable {
    case botLiveRun(botId: String, botName: String, runId: String?)
    case runDiff(runId: String, title: String)
    case projectDetail(projectId: String, projectName: String)
}

@MainActor
@Observable
public final class AppRouter {
    public var selectedTab: AppTab = .home
    public var path: [AppRoute] = []
    public var isGlobalHaltPresented: Bool = false
    public var pendingDeepLinkURI: String?

    public init() {}

    public func push(_ route: AppRoute) {
        path.append(route)
    }

    public func popToRoot() {
        path.removeAll()
    }

    public func handleDeepLink(_ url: URL) {
        let scheme = url.scheme?.lowercased()
        guard scheme == "agentflow" || scheme == "afdesk-pair" else { return }
        pendingDeepLinkURI = url.absoluteString
        selectedTab = .settings
    }
}

@MainActor
@Observable
public final class BotLiveStreamViewModel {
    public private(set) var sessionState = AgUiSessionState()
    private let client: any AgUiStreamingClient
    private let profileStore: RemoteProfileStore
    private var streamTask: Task<Void, Never>?

    public init(
        client: any AgUiStreamingClient = Container.shared.agUiStreamClient(),
        profileStore: RemoteProfileStore = Container.shared.remoteProfileStore()
    ) {
        self.client = client
        self.profileStore = profileStore
    }

    public func connect(botId: String, runId: String?) {
        disconnect()
        streamTask = Task { [weak self] in
            guard let self else { return }
            guard let profile = await self.profileStore.activeProfile(),
                  let url = profile.agUiStreamURL(botId: botId, runId: runId) else {
                self.sessionState.connectionStatus = .failed("No connected AgentFlow Desk profile.")
                return
            }
            let rawToken = await self.profileStore.bearerToken(for: profile.id)
            let isSecureTransport = profile.transport == .loopback || profile.baseURL.scheme?.lowercased() == "https"
            let token = isSecureTransport ? rawToken : nil
            for await output in self.client.stream(url: url, bearerToken: token) {
                if Task.isCancelled { break }
                switch output {
                case .status(let status):
                    self.sessionState.connectionStatus = status
                case .event(let event):
                    self.sessionState = AgUiStateReducer.apply(event, to: self.sessionState)
                }
            }
        }
    }

    public func disconnect() {
        streamTask?.cancel()
        streamTask = nil
    }
}
