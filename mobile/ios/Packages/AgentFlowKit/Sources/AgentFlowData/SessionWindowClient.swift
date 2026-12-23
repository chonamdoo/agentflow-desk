import AgentFlowAGUI
import AgentFlowDomain
import Foundation

package struct SessionWindow: Sendable {
    package enum Anchor: Sendable, Equatable {
        case message(String)
        case sameTurn(String)
        case missing

        package var messageId: String? {
            switch self {
            case .message(let id), .sameTurn(let id): id
            case .missing: nil
            }
        }
    }

    package let detail: ProjectSessionDetail
    package let anchor: Anchor
    package let resumesAtMessageId: String?
    package let hasEarlierTurns: Bool
}

private struct SessionWindowDTO: Decodable {
    struct Focused: Decodable {
        let items: [SessionItemDTO]?
    }

    let focused: Focused?
    let hasMoreTurns: Bool?
}

extension WorkspaceClient {
    static let sessionWindowTurns = 20

    package func sessionWindow(sessionId: String, itemId: String) async throws -> SessionWindow {
        guard let session = RemoteHostProfile.encodePathSegment(sessionId) else {
            throw DomainError.invalidInput("대상을 확인하세요.")
        }
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { context in
            let body = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(session)/snapshot",
                queryItems: [
                    URLQueryItem(name: "turns", value: String(Self.sessionWindowTurns)),
                    URLQueryItem(name: "item", value: itemId),
                ],
                bearerToken: context.token,
                accept: "application/json"
            ).data
            let latest = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: body) {
                try api.decode(SessionDetailResponseDTO.self, from: $0)
            }
            let extra = try api.decode(SessionWindowDTO.self, from: body)
            let older = extra.focused?.items ?? []
            let items = older + (latest.items ?? [])
            let detail = DtoMapper.mapSessionDetail(
                SessionDetailResponseDTO(session: latest.session, items: items),
                fallbackSessionId: sessionId
            )
            let recent = Set((latest.items ?? []).compactMap(Self.itemId))
            return SessionWindow(
                detail: await withLinkedCardState(detail, context: context),
                anchor: Self.anchor(itemId: itemId, items: items, messages: detail.messages),
                resumesAtMessageId: older.isEmpty ? nil : detail.messages.first { recent.contains($0.id) }?.id,
                hasEarlierTurns: extra.hasMoreTurns == true
            )
        }
    }

    private static func itemId(_ entry: SessionItemDTO) -> String? {
        entry.item?.objectValue?["id"]?.stringValue
    }

    private static func anchor(
        itemId: String,
        items: [SessionItemDTO],
        messages: [ProjectSessionMessage]
    ) -> SessionWindow.Anchor {
        if messages.contains(where: { $0.id == itemId }) { return .message(itemId) }
        if let turn = items.first(where: { Self.itemId($0) == itemId })?.turnId,
           let near = messages.first(where: { $0.turnId == turn }) {
            return .sameTurn(near.id)
        }
        return .missing
    }

    private func withLinkedCardState(
        _ detail: ProjectSessionDetail,
        context: HostRequestContext
    ) async -> ProjectSessionDetail {
        var session = detail.session
        var resolved = session.linkedCardState != nil
        if let afRun = session.afRun, !afRun.isEmpty,
           let snapshot: SnapshotResponseDTO = try? await api.get(
               baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token
           ) {
            session = session.withLinkedCardState(DtoMapper.mapAfRunStates(snapshot.af).byRun[afRun])
            resolved = true
        }
        return ProjectSessionDetail(
            session: session,
            messages: detail.messages,
            hasResolvedCardState: resolved,
            reportedTodoLists: detail.reportedTodoLists,
            observedSubagents: detail.observedSubagents
        )
    }
}
