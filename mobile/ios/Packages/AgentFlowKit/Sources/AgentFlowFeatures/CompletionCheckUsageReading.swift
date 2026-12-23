import AgentFlowDomain
import Observation

struct CompletionCheckUsageRequest: Equatable, Sendable {
    let scope: ComposerUsageScope?
    let generation: UInt64?
    let returned: [CompletionCheck]

    init(source: ComposerUsageSource?, sessionId: String, checks: [CompletionCheck]) {
        scope = source.map { ComposerUsageScope(profile: $0.profile, sessionID: sessionId) }
        generation = source?.generation
        returned = checks.filter { !$0.autoTurnIds.isEmpty }
    }

    func isSameConversation(as other: Self) -> Bool {
        scope == other.scope && generation == other.generation
    }
}

@MainActor
@Observable
final class CompletionCheckUsageReading {
    private var request: CompletionCheckUsageRequest?
    private var usage: CompletionCheckUsage?

    func current(for next: CompletionCheckUsageRequest) -> CompletionCheckUsage? {
        request?.isSameConversation(as: next) == true ? usage : nil
    }

    func read(_ next: CompletionCheckUsageRequest, from source: ComposerUsageSource?) async {
        guard let source, let scope = next.scope, next.returned.count == 1 else { return }
        let read = try? await source.repository.fetchCompletionCheckUsage(for: scope)
        guard !Task.isCancelled else { return }
        request = next
        usage = read
    }
}
