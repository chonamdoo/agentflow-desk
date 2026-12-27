import AgentFlowData
import AgentFlowDomain
import Foundation
import Observation

@MainActor
@Observable
final class AccountManagementModel {
    private(set) var attempt: ProviderLoginAttempt?
    private(set) var isStarting = false
    private(set) var isSending = false
    private(set) var isWorking = false
    private(set) var loginError: String?
    private(set) var pollError: String?
    private(set) var didSendCallback = false
    private(set) var actionError: String?
    private(set) var impact: AccountRemovalImpact?
    var pasted = ""

    private let repository: any AccountManagementRepository
    private let pollInterval: Duration
    private let now: () -> Date
    private let onChanged: () -> Void
    private var generation = 0
    private var pollTask: Task<Void, Never>?
    private var createdAccountId: String?

    init(
        repository: any AccountManagementRepository,
        pollInterval: Duration = .milliseconds(1500),
        now: @escaping () -> Date = Date.init,
        onChanged: @escaping () -> Void
    ) {
        self.repository = repository
        self.pollInterval = pollInterval
        self.now = now
        self.onChanged = onChanged
    }

    var canRelayCallback: Bool { repository.canRelayCallback }

    func addAccountAndLogIn(provider: ProviderId, alias: String) async {
        guard !isStarting else { return }
        let current = beginFlow()
        do {
            let accountId: String
            if let createdAccountId {
                accountId = createdAccountId
            } else {
                accountId = try await repository.addAccount(provider: provider, alias: alias)
                onChanged()
                guard current == generation else { return }
                createdAccountId = accountId
            }
            await start(accountId: accountId, generation: current)
        } catch is CancellationError {
            finishStarting(current)
        } catch {
            guard current == generation else { return }
            isStarting = false
            loginError = message(for: error)
        }
    }

    func logIn(accountId: String) async {
        guard !isStarting else { return }
        await start(accountId: accountId, generation: beginFlow())
    }

    private func beginFlow() -> Int {
        generation += 1
        pollTask?.cancel()
        pollTask = nil
        attempt = nil
        loginError = nil
        pollError = nil
        didSendCallback = false
        pasted = ""
        isStarting = true
        return generation
    }

    private func finishStarting(_ current: Int) {
        if current == generation { isStarting = false }
    }

    private func start(accountId: String, generation current: Int) async {
        do {
            let started = try await repository.startLogin(accountId: accountId, requestId: UUID().uuidString)
            guard current == generation else {
                await cancelOnComputer(started)
                return
            }
            attempt = started
            isStarting = false
            if started.state.isTerminal {
                onChanged()
            } else {
                pollTask = Task { [weak self] in await self?.poll(generation: current) }
            }
        } catch is CancellationError {
            finishStarting(current)
        } catch {
            guard current == generation else { return }
            isStarting = false
            loginError = message(for: error)
            if Self.isAuthLoss(error) { onChanged() }
        }
    }

    private func poll(generation current: Int) async {
        while current == generation, let running = attempt, !running.state.isTerminal {
            do {
                try await Task.sleep(for: pollInterval)
                guard current == generation else { return }
                let next = try await repository.loginStatus(accountId: running.accountId, attemptId: running.attemptId)
                guard current == generation else { return }
                attempt = next
                pollError = nil
            } catch is CancellationError {
                return
            } catch {
                guard current == generation else { return }
                pollError = message(for: error)
                if Self.endsAttempt(error) {
                    attempt = running.replacingState(.failed)
                } else if let expiresAt = running.expiresAt, now() > expiresAt {
                    attempt = running.replacingState(.expired)
                }
            }
        }
        if current == generation, attempt?.state.isTerminal == true { onChanged() }
    }

    func sendPasted() async {
        let current = generation
        guard !isSending, let running = attempt, running.state == .awaitingUser,
              !pasted.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        isSending = true
        defer { isSending = false }
        loginError = nil
        do {
            try await repository.relayCallback(attemptId: running.attemptId, pasted: pasted)
            guard current == generation else { return }
            pasted = ""
            didSendCallback = true
        } catch is CancellationError {
            return
        } catch {
            guard current == generation else { return }
            loginError = message(for: error)
            if Self.isAuthLoss(error) { onChanged() }
        }
    }

    func close() {
        generation += 1
        pollTask?.cancel()
        pollTask = nil
        let running = attempt
        attempt = nil
        createdAccountId = nil
        isStarting = false
        loginError = nil
        pollError = nil
        didSendCallback = false
        pasted = ""
        impact = nil
        if let running, !running.state.isTerminal {
            Task { await cancelOnComputer(running) }
        }
    }

    private func cancelOnComputer(_ running: ProviderLoginAttempt) async {
        do {
            try await repository.cancelLogin(accountId: running.accountId, attemptId: running.attemptId)
        } catch {
            if Self.isAuthLoss(error) { onChanged() }
        }
    }

    func move(_ accounts: [ProviderAccountItem], accountId: String, by offset: Int) async {
        guard let ids = AccountManagementPolicy.reordered(accounts, moving: accountId, by: offset) else { return }
        await perform { try await self.repository.reorder(accountIds: ids) }
    }

    func probe(accountId: String) async {
        await perform { try await self.repository.probe(accountId: accountId) }
    }

    func logOut(accountId: String) async {
        await perform { try await self.repository.logOut(accountId: accountId) }
    }

    func loadImpact(accountId: String) async {
        impact = nil
        actionError = nil
        let current = generation
        do {
            let loaded = try await repository.removalImpact(accountId: accountId)
            guard current == generation else { return }
            impact = loaded
        } catch is CancellationError {
            return
        } catch {
            guard current == generation else { return }
            actionError = message(for: error)
            if Self.isAuthLoss(error) { onChanged() }
        }
    }

    @discardableResult
    func delete(accountId: String) async -> Bool {
        await perform { try await self.repository.deleteAccount(accountId: accountId) }
    }

    @discardableResult
    private func perform(_ operation: () async throws -> Void) async -> Bool {
        guard !isWorking else { return false }
        isWorking = true
        defer { isWorking = false }
        actionError = nil
        do {
            try await operation()
            onChanged()
            return true
        } catch is CancellationError {
            return false
        } catch {
            actionError = message(for: error)
            onChanged()
            return false
        }
    }

    private func message(for error: Error) -> String {
        UserFacingCopy.errorMessageKo(error)
    }

    private static func isAuthLoss(_ error: Error) -> Bool {
        switch error {
        case DomainError.unauthorized: return true
        case DomainError.serverRefused(let code, _): return OptionalRead.isAuthFailure(code: code)
        default: return false
        }
    }

    private static func endsAttempt(_ error: Error) -> Bool {
        if isAuthLoss(error) { return true }
        switch error {
        case DomainError.noActiveProfile: return true
        case DomainError.serverRefused(let code, _):
            return ["forbidden", "mobile_readonly", "owner_required", "login_attempt_not_found", "login_attempt_stale"]
                .contains(code)
        default: return false
        }
    }
}
