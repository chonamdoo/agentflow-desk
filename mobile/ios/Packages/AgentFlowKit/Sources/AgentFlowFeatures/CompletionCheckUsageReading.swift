import AgentFlowDomain
import Observation

struct CompletionCheckUsageRequest: Equatable, Sendable {
    let scope: ComposerUsageScope?
    let generation: UInt64?
    let returned: [CompletionCheck]
    let attempt: Int

    init(source: ComposerUsageSource?, sessionId: String, checks: [CompletionCheck], attempt: Int = 0) {
        scope = source.map { ComposerUsageScope(profile: $0.profile, sessionID: sessionId) }
        generation = source?.generation
        returned = checks.filter { !$0.autoTurnIds.isEmpty }
        self.attempt = attempt
    }

    var asks: Bool { scope != nil && returned.count == 1 }

    func isSameConversation(as other: Self) -> Bool {
        scope == other.scope && generation == other.generation
    }
}

@MainActor
@Observable
final class CompletionCheckUsageReading {
    private(set) var attempt = 0
    private var request: CompletionCheckUsageRequest?
    private var usage: CompletionCheckUsage?
    private var reason: String?

    func current(for next: CompletionCheckUsageRequest) -> CompletionCheckUsage? {
        request?.isSameConversation(as: next) == true ? usage : nil
    }

    func isReading(_ next: CompletionCheckUsageRequest) -> Bool {
        next.asks && request != next
    }

    func applied(to checks: [CompletionCheck], for next: CompletionCheckUsageRequest) -> [CompletionCheck] {
        let isSame = request?.isSameConversation(as: next) == true
        return checks.withUsage(current(for: next), isLoading: isReading(next), failure: isSame ? reason : nil)
    }

    func retryIfFailed() {
        guard reason != nil else { return }
        attempt += 1
    }

    func read(_ next: CompletionCheckUsageRequest, from source: ComposerUsageSource?) async {
        guard let source, let scope = next.scope, next.asks else { return }
        var amount: CompletionCheckUsage?
        var refusal: String?
        do {
            amount = try await source.repository.fetchCompletionCheckUsage(for: scope)
        } catch {
            refusal = CompletionCheckUsageFailure.words(error)
        }
        guard !Task.isCancelled else { return }
        request = next
        usage = amount
        reason = refusal
    }
}
