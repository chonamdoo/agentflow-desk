import AgentFlowDomain
import Foundation

private struct CompletionCheckUsageResponse: Decodable, Sendable {
    struct AutomaticTurns: Decodable, Sendable {
        let turns: Int?
        let usageStatus: String?
        let totals: Totals?
    }

    struct Totals: Decodable, Sendable {
        let totalTokens: Int?
        let costUsd: Double?
        let unpricedTurns: Int?
    }

    let sessionId: String
    let completionChecks: AutomaticTurns?
}

extension ProjectSessionDetail {
    func withCompletionCheckUsage(
        api: AgentFlowAPIClient,
        baseURL: URL,
        token: String?,
        sessionId: String
    ) async throws -> ProjectSessionDetail {
        let owners = completionChecks.indices.filter { !completionChecks[$0].autoTurnIds.isEmpty }
        guard owners.count == 1, let owner = owners.first,
              let key = RemoteHostProfile.encodePathSegment(sessionId)?.replacingOccurrences(of: "%3A", with: ":") else {
            return self
        }
        let response: CompletionCheckUsageResponse
        do {
            response = try await api.get(baseURL: baseURL, path: "/api/usage/sessions/\(key)", bearerToken: token)
        } catch {
            try Task.checkCancellation()
            return self
        }
        guard response.sessionId == sessionId, let automatic = response.completionChecks,
              automatic.turns == Set(completionChecks[owner].autoTurnIds).count else {
            return self
        }
        var next = self
        next.completionChecks[owner].usage = Self.knownUsage(automatic)
        return next
    }

    private static func knownUsage(_ automatic: CompletionCheckUsageResponse.AutomaticTurns) -> CompletionCheckUsage {
        guard automatic.usageStatus == "observed", let totals = automatic.totals else { return CompletionCheckUsage() }
        return CompletionCheckUsage(
            totalTokens: totals.totalTokens.flatMap { $0 >= 0 ? $0 : nil },
            costUsd: totals.costUsd.flatMap { $0.isFinite && $0 >= 0 && totals.unpricedTurns == 0 ? $0 : nil }
        )
    }
}
