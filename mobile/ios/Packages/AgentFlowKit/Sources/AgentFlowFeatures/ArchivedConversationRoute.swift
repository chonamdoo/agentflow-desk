import AgentFlowDomain

extension AppRouter {
    func openConversation(_ session: ProjectSessionSummary, in project: ProjectSummary) {
        openedFromArchive[session.id] = session.isArchived ? session : nil
        push(.projectSession(
            projectId: project.id, sessionId: session.id, projectName: project.name, initialTitle: session.title
        ))
    }

    func knownConversation(_ sessionId: String, projectId: String, projects: [ProjectSummary]) -> ProjectSessionSummary? {
        projects.lazy
            .filter { projectId.isEmpty || $0.id == projectId }
            .flatMap(\.openableSessions)
            .first { $0.id == sessionId } ?? openedFromArchive[sessionId]
    }
}
