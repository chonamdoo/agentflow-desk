import AgentFlowDomain
import Foundation

enum ChatRoot: Equatable {
    case unopened
    case newChat
    case overall
    case session(projectId: String, sessionId: String, projectName: String, title: String)
}

struct LastChat: Codable, Equatable {
    let projectId: String
    let sessionId: String?
}

struct LastChatStore {
    static let key = "desk.lastChats"
    var defaults: UserDefaults = .standard

    private var chats: [String: LastChat] {
        defaults.data(forKey: Self.key).flatMap { try? JSONDecoder().decode([String: LastChat].self, from: $0) } ?? [:]
    }

    func chat(on profileId: String) -> LastChat? {
        chats[profileId]
    }

    func remember(_ chat: LastChat, on profileId: String) {
        var next = chats
        next[profileId] = chat
        guard let data = try? JSONEncoder().encode(next) else { return }
        defaults.set(data, forKey: Self.key)
    }
}

struct ChatStart {
    let project: ProjectSummary
    let session: ProjectSessionSummary?

    static func resolve(_ projects: [ProjectSummary], last: LastChat?) -> ChatStart? {
        let lastProject = projects.first { $0.id == last?.projectId }
        if let lastProject, let session = lastProject.openableSessions.first(where: { $0.id == last?.sessionId && !$0.isArchived }) {
            return ChatStart(project: lastProject, session: session)
        }
        if let latest = HomeRecentSessionResolver.latestNonArchived(
            in: projects, selectedProjectId: lastProject?.id, skippingWorkTasks: true
        ) ?? HomeRecentSessionResolver.latestNonArchived(in: projects, selectedProjectId: nil, skippingWorkTasks: true) {
            return ChatStart(project: latest.project, session: latest.session)
        }
        return (lastProject ?? projects.first).map { ChatStart(project: $0, session: nil) }
    }

    static func waitsForSend(_ project: ProjectSummary?, _ state: OrchestratorState) -> Bool {
        guard state.isSending, project?.id != state.selectedProjectId else { return false }
        return project.flatMap { resolve([$0], last: nil)?.session } == nil
    }
}
