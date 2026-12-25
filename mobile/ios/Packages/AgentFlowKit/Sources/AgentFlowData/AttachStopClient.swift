import AgentFlowDomain
import Foundation

package struct AttachStopSnapshot: Decodable, Sendable {
    struct Card: Decodable, Sendable {
        let key: String?
        let origin: String?
        let run: String?
        let title: String?
    }

    struct Project: Decodable, Sendable {
        let id: String
        let cards: [Card]?
    }

    struct Blocked: Decodable, Sendable {
        let project: String
        let card: String
        let run: String?
        let code: String
        let count: Int?
        let until: FlexibleTimestamp?
    }

    struct Attach: Decodable, Sendable {
        let blocked: [Blocked]?
    }

    struct State: Decodable, Sendable {
        let projects: [Project]?
        let attach: Attach?
    }

    let af: State?

    package func stops(projectId: String) -> [AttachStop] {
        let cards = af?.projects?.first { $0.id == projectId }?.cards ?? []
        let blocked = (af?.attach?.blocked ?? []).filter { $0.project == projectId }
        return Self.mapStops(cards: cards, blocked: blocked)
    }

    static func stopsByProject(projects: [(id: String, cards: [Card])], blocked: [Blocked]) -> [String: [AttachStop]] {
        let cardsByProject = Dictionary(uniqueKeysWithValues: projects.map { ($0.id, $0.cards) })
        let blockedByProject = Dictionary(grouping: blocked, by: \.project)
        return blockedByProject.mapValues { entries in
            guard let projectId = entries.first?.project else { return [] }
            return mapStops(cards: cardsByProject[projectId] ?? [], blocked: entries)
        }
    }

    private static func mapStops(cards: [Card], blocked: [Blocked]) -> [AttachStop] {
        blocked.map { entry in
            let card = cards.first { Self.names($0, entry.card) }
                ?? cards.first { entry.run != nil && $0.run == entry.run }
            let title = card?.title.flatMap { $0.isEmpty ? nil : $0 }
            return AttachStop(
                projectId: entry.project,
                cardKey: entry.card,
                runId: entry.run,
                title: title ?? entry.card,
                code: entry.code,
                count: entry.count,
                until: entry.until?.date
            )
        }
    }

    private static func names(_ card: Card, _ key: String) -> Bool {
        if card.key == key || card.origin == key { return true }
        guard let origin = card.origin, origin.hasPrefix("card:") else { return false }
        return String(origin.dropFirst("card:".count)) == key
    }
}

extension WorkspaceClient {
    package func attachStops(projectId: String) async throws -> [AttachStop] {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { context in
            let snapshot: AttachStopSnapshot = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token
            )
            return snapshot.stops(projectId: projectId)
        }
    }
}
