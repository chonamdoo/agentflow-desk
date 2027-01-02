import AgentFlowAGUI
import AgentFlowDomain
import Foundation

private struct ContextHandoffResponseDTO: Decodable, Sendable {
    let session: SnapshotResponseDTO.SessionDTO
    let contextHandoff: SessionContextHandoff
    let item: JsonValue?
}

extension WorkspaceClient {
    package func performSessionContextHandoff(
        sessionId: String,
        request: ContextHandoffRequest
    ) async throws -> SessionContextHandoffResult {
        try await execute(write: true) { context in
            let encodedId = try segment(sessionId)
            let dto: ContextHandoffResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/context-handoff",
                body: request,
                bearerToken: context.token
            )
            let mappedSession = DtoMapper.mapProjectSession(dto.session)
            let noticeMessage = Self.mapContextHandoffNoticeItem(
                dto.item,
                fallbackSessionId: mappedSession.id,
                fallbackHandoff: dto.contextHandoff
            )
            return SessionContextHandoffResult(
                session: mappedSession,
                contextHandoff: dto.contextHandoff,
                noticeMessage: noticeMessage
            )
        }
    }

    package func contextHandoffRepository() -> LiveContextHandoffRepository {
        LiveContextHandoffRepository(workspace: self)
    }

    private static func mapContextHandoffNoticeItem(
        _ rawItem: JsonValue?,
        fallbackSessionId: String,
        fallbackHandoff: SessionContextHandoff
    ) -> ProjectSessionMessage? {
        guard let obj = rawItem?.objectValue else {
            return nil
        }
        let inner = obj["item"]?.objectValue ?? obj
        let kind = (inner["kind"]?.stringValue ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard kind == "notice" else {
            return nil
        }
        let rawId = inner["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let id = (rawId?.isEmpty == false) ? rawId! : "context-handoff-\(fallbackSessionId)-\(fallbackHandoff.seqIndex)"
        let rawMessage = [inner["message"]?.stringValue, inner["text"]?.stringValue]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? "컨텍스트 인계"
        let rawLevel = inner["level"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rawCode = inner["code"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let code = (rawCode?.isEmpty == false) ? rawCode! : ContextHandoffContract.noticeCode
        let turnId = obj["turnId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let threadId = obj["threadId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        return ProjectSessionMessage(
            id: id,
            threadId: (threadId?.isEmpty == false) ? threadId : nil,
            turnId: (turnId?.isEmpty == false) ? turnId : nil,
            role: .system,
            content: rawMessage,
            turnState: .sent,
            isNotice: true,
            noticeLevel: (rawLevel?.isEmpty == false) ? rawLevel : "info",
            noticeCode: code,
            contextHandoff: fallbackHandoff
        )
    }
}

public struct LiveContextHandoffRepository: SessionContextHandoffRepository, Sendable {
    private let workspace: WorkspaceClient

    package init(workspace: WorkspaceClient) {
        self.workspace = workspace
    }

    public func performSessionContextHandoff(
        sessionId: String,
        request: ContextHandoffRequest
    ) async throws -> SessionContextHandoffResult {
        try await workspace.performSessionContextHandoff(sessionId: sessionId, request: request)
    }
}
