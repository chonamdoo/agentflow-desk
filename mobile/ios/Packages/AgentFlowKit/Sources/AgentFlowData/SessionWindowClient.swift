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
        let turns: [SessionTurnDTO]?
        let items: [SessionItemDTO]?
    }

    let focused: Focused?
    let hasMoreTurns: Bool?
    let earlierTurns: Int?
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
                accept: "application/json",
                classifySessionRead: true
            ).data
            let stored = GenUiActivityMapper.storedBlocks(inSessionDetail: body)
            let envelope = stored?.envelope ?? body
            let latest = try api.decode(SessionDetailResponseDTO.self, from: envelope)
                .keepingGenuiSources(stored?.sources ?? [])
            let extra = try api.decode(SessionWindowDTO.self, from: envelope)
            let older = SessionDetailResponseDTO(session: nil, items: extra.focused?.items, queuedMessages: nil)
                .keepingGenuiSources(stored?.focusedSources ?? [])
                .items ?? []
            let items = older + (latest.items ?? [])
            let mergedTurns = (extra.focused?.turns ?? []) + (latest.turns ?? [])
            let detail = DtoMapper.mapSessionDetail(
                SessionDetailResponseDTO(
                    session: latest.session,
                    items: items,
                    turns: mergedTurns,
                    queuedMessages: latest.queuedMessages,
                    turnTiming: latest.turnTiming
                ),
                fallbackSessionId: sessionId
            )
            let recent = Set((latest.items ?? []).compactMap(Self.itemId))
            let showsOlder = detail.messages.contains { !recent.contains($0.id) }
            let onlyOlderTurnIsShown = !older.isEmpty && extra.earlierTurns == 1
            let isAdjacent = onlyOlderTurnIsShown || Self.touches(older, latest.items ?? [])
            return SessionWindow(
                detail: try await withLinkedCardState(detail, context: context),
                anchor: Self.anchor(itemId: itemId, older: older, latest: latest.items ?? [], messages: detail.messages),
                resumesAtMessageId: showsOlder && !isAdjacent
                    ? detail.messages.first { recent.contains($0.id) }?.id
                    : nil,
                hasEarlierTurns: extra.hasMoreTurns == true && !onlyOlderTurnIsShown
            )
        }
    }

    private static func itemId(_ entry: SessionItemDTO) -> String? {
        entry.item?.objectValue?["id"]?.stringValue
    }

    private static func touches(_ older: [SessionItemDTO], _ latest: [SessionItemDTO]) -> Bool {
        guard let end = older.compactMap(\.position).max(), let start = latest.compactMap(\.position).min() else {
            return false
        }
        return start == end + 1
    }

    private static func anchor(
        itemId: String,
        older: [SessionItemDTO],
        latest: [SessionItemDTO],
        messages: [ProjectSessionMessage]
    ) -> SessionWindow.Anchor {
        if messages.contains(where: { $0.id == itemId }) { return .message(itemId) }
        let shown = Set(messages.map(\.id))
        for (isOlder, page) in [(true, older), (false, latest)] {
            guard let hit = page.first(where: { Self.itemId($0) == itemId }) else { continue }
            if let turn = hit.turnId {
                if let near = messages.first(where: { $0.turnId == turn }) {
                    return .sameTurn(near.id)
                }
                let sameTurn = page
                    .filter { $0.turnId == turn }
                    .sorted { ($0.position ?? 0) < ($1.position ?? 0) }
                    .lazy
                    .compactMap(Self.itemId)
                    .first { shown.contains($0) }
                if let sameTurn { return .sameTurn(sameTurn) }
            }
            let before = page
                .filter { ($0.position ?? 0) < (hit.position ?? 0) }
                .sorted { ($0.position ?? 0) > ($1.position ?? 0) }
                .lazy
                .compactMap(Self.itemId)
                .first { shown.contains($0) }
            if let before { return .sameTurn(before) }
            if isOlder {
                let pageIds = Set(page.compactMap(Self.itemId))
                if let owner = messages.first(where: { pageIds.contains($0.id) }) {
                    return .sameTurn(owner.id)
                }
            }
        }
        return .missing
    }

    private func withLinkedCardState(
        _ detail: ProjectSessionDetail,
        context: HostRequestContext
    ) async throws -> ProjectSessionDetail {
        var session = detail.session
        var resolved = session.linkedCardState != nil
        if let afRun = session.afRun, !afRun.isEmpty {
            do {
                let snapshot: SnapshotResponseDTO = try await api.get(
                    baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token
                )
                session = session.withLinkedCardState(DtoMapper.mapAfRunStates(snapshot.af).byRun[afRun])
                resolved = true
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                try Task.checkCancellation()
                resolved = session.linkedCardState != nil
            }
        }
        return ProjectSessionDetail(
            session: session,
            messages: detail.messages,
            hasResolvedCardState: resolved,
            reportedTodoLists: detail.reportedTodoLists,
            activeTodoPlan: detail.activeTodoPlan,
            observedSubagents: detail.observedSubagents,
            userQuestions: detail.userQuestions,
            followups: detail.followups,
            queuedMessages: detail.queuedMessages,
            completionChecks: detail.completionChecks,
            automaticReturns: detail.automaticReturns,
            activeTurnStartedAt: detail.activeTurnStartedAt,
            activeTurnId: detail.activeTurnId,
            supplements: detail.supplements,
            activityCards: detail.activityCards,
            workTasks: detail.workTasks
        )
    }
}
