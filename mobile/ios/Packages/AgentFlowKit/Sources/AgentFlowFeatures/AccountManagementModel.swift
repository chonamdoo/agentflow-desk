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
    private(set) var isAccessRevoked = false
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
    var hasCreatedAccount: Bool { createdAccountId != nil }

    func clearLoginError() {
        if !isAccessRevoked && createdAccountId == nil && attempt == nil && !isStarting {
            loginError = nil
        }
    }

    func addAccountAndLogIn(provider: ProviderId, alias: String, existingNames: [String] = []) async {
        guard !isStarting, !isAccessRevoked else { return }
        let normalizedAlias: String?
        if createdAccountId == nil {
            let validation = AccountNameRules.validate(alias, existingNames: existingNames)
            guard case .valid(let validName) = validation else {
                loginError = validation.message ?? AccountNameRules.emptyMessage
                return
            }
            normalizedAlias = validName
        } else {
            normalizedAlias = nil
        }
        let current = beginFlow()
        do {
            let accountId: String
            if let createdAccountId {
                accountId = createdAccountId
            } else {
                guard let normalizedAlias else { return }
                accountId = try await repository.addAccount(provider: provider, alias: normalizedAlias)
                onChanged()
                guard current == generation else { return }
                createdAccountId = accountId
            }
            await start(accountId: accountId, generation: current)
        } catch is CancellationError {
            finishStarting(current)
        } catch {
            failStarting(current, with: error)
        }
    }

    func logIn(accountId: String) async {
        guard !isStarting, !isAccessRevoked else { return }
        let current = beginFlow()
        await Task { await start(accountId: accountId, generation: current) }.value
    }

    private func beginFlow() -> Int {
        reset()
        isStarting = true
        return generation
    }

    private func reset() {
        generation += 1
        pollTask?.cancel()
        pollTask = nil
        attempt = nil
        isStarting = false
        loginError = nil
        pollError = nil
        didSendCallback = false
        pasted = ""
    }

    private func failStarting(_ current: Int, with error: Error) {
        let isCurrent = current == generation
        dropIfAccessLost(error)
        guard isCurrent else { return }
        isStarting = false
        loginError = message(for: error)
    }

    @discardableResult
    private func dropIfAccessLost(_ error: Error) -> Bool {
        guard Self.isAccessLost(error) else { return false }
        isAccessRevoked = true
        reset()
        createdAccountId = nil
        impact = nil
        onChanged()
        return true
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
            failStarting(current, with: error)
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
                if dropIfAccessLost(error) {
                    loginError = message(for: error)
                    return
                }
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
            let isCurrent = current == generation
            dropIfAccessLost(error)
            guard isCurrent else { return }
            loginError = message(for: error)
        }
    }

    func close() {
        let running = attempt
        reset()
        createdAccountId = nil
        impact = nil
        actionError = nil
        if let running, !running.state.isTerminal {
            Task { await cancelOnComputer(running) }
        }
    }

    private func cancelOnComputer(_ running: ProviderLoginAttempt) async {
        do {
            try await repository.cancelLogin(accountId: running.accountId, attemptId: running.attemptId)
        } catch {
            dropIfAccessLost(error)
        }
    }

    func move(_ accounts: [ProviderAccountItem], accountId: String, by offset: Int) async {
        guard let ids = AccountManagementPolicy.reordered(accounts, moving: accountId, by: offset) else { return }
        await perform { try await self.repository.reorder(accountIds: ids) }
    }

    func probe(accountId: String) async {
        await perform { try await self.repository.probe(accountId: accountId) }
    }

    @discardableResult
    func logOut(accountId: String) async -> Bool {
        await perform { try await self.repository.logOut(accountId: accountId) }
    }

    func loadImpact(accountId: String) async {
        guard !isAccessRevoked else { return }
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
            let isCurrent = current == generation
            dropIfAccessLost(error)
            guard isCurrent else { return }
            actionError = message(for: error)
        }
    }

    @discardableResult
    func delete(accountId: String) async -> Bool {
        await perform { try await self.repository.deleteAccount(accountId: accountId) }
    }

    func confirm(_ removal: AccountRemoval, accountId: String) async -> Bool {
        let requestedFrom = generation
        let isDone = removal == .logOut
            ? await logOut(accountId: accountId)
            : await delete(accountId: accountId)
        return isDone && requestedFrom == generation
    }

    @discardableResult
    private func perform(_ operation: () async throws -> Void) async -> Bool {
        guard !isWorking, !isAccessRevoked else { return false }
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
            if !dropIfAccessLost(error) { onChanged() }
            return false
        }
    }

    private func message(for error: Error) -> String {
        UserFacingCopy.errorMessageKo(error)
    }

    private static func isAccessLost(_ error: Error) -> Bool {
        switch error {
        case DomainError.unauthorized: return true
        case DomainError.serverRefused(let code, _):
            return OptionalRead.isAuthFailure(code: code)
                || ["forbidden", "mobile_readonly", "owner_required"].contains(code)
        default: return false
        }
    }

    private static func endsAttempt(_ error: Error) -> Bool {
        switch error {
        case DomainError.noActiveProfile: return true
        case DomainError.serverRefused(let code, _):
            return ["login_attempt_not_found", "login_attempt_stale"].contains(code)
        default: return false
        }
    }
}
