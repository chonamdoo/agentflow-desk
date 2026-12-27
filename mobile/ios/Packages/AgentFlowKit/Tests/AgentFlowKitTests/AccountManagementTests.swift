@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private actor LoginRepositoryDouble: AccountManagementRepository {
    private(set) var cancelled: [String] = []
    private let statusFailure: DomainError?

    init(statusFailure: DomainError? = nil) {
        self.statusFailure = statusFailure
    }

    nonisolated var canRelayCallback: Bool { true }

    func addAccount(provider: ProviderId, alias: String?) async throws -> String { "acc-new" }

    func startLogin(accountId: String, requestId: String) async throws -> ProviderLoginAttempt {
        ProviderLoginAttempt(attemptId: "attempt-1", accountId: accountId, state: .awaitingUser)
    }

    func loginStatus(accountId: String, attemptId: String) async throws -> ProviderLoginAttempt {
        if let statusFailure { throw statusFailure }
        return ProviderLoginAttempt(attemptId: attemptId, accountId: accountId, state: .awaitingUser)
    }

    func cancelLogin(accountId: String, attemptId: String) async throws {
        cancelled.append(attemptId)
    }

    func relayCallback(attemptId: String, pasted: String) async throws {}
    func reorder(accountIds: [String]) async throws {}
    func probe(accountId: String) async throws {}
    func removalImpact(accountId: String) async throws -> AccountRemovalImpact { AccountRemovalImpact() }
    func logOut(accountId: String) async throws {}
    func deleteAccount(accountId: String) async throws {}
}

@MainActor
private func waitUntil(_ condition: () async -> Bool) async throws {
    for _ in 0..<400 {
        if await condition() { return }
        try await Task.sleep(for: .milliseconds(5))
    }
    XCTFail("condition not met within 2s")
}

final class AccountManagementTests: XCTestCase {
    func testCallbackRelaySendsOnlyLoopbackAddressOrCode() {
        XCTAssertEqual(
            MobileOAuthCallbackRelay.request(from: " localhost:1455/cb?code=a \n")?.callbackUrl,
            "http://localhost:1455/cb?code=a"
        )
        XCTAssertEqual(MobileOAuthCallbackRelay.request(from: "code=a&state=b")?.query, "code=a&state=b")
        XCTAssertEqual(MobileOAuthCallbackRelay.request(from: "abc#def")?.code, "abc#def")
        for rejected in ["https://localhost:1455/cb?code=a", "http://example.com/cb?code=a", "a b", ""] {
            XCTAssertNil(MobileOAuthCallbackRelay.request(from: rejected), rejected)
        }
    }

    func testReorderIsRefusedWhenAHostOnlyAccountIsInTheList() {
        let first = account("a", authMode: "subscription_cli")
        let second = account("b", authMode: "subscription_cli")
        let vault = account("c", authMode: "api_key")
        XCTAssertEqual(AccountManagementPolicy.reordered([first, second], moving: "b", by: -1), ["b", "a"])
        XCTAssertNil(AccountManagementPolicy.reordered([first, second, vault], moving: "b", by: -1))
    }

    func testHeldPhoneMessageBlocksItselfAndTheOnesBehindIt() {
        let queue = [("ahead", nil), ("held", "held"), ("behind", nil)].map {
            QueuedSessionMessage(id: $0.0, sessionId: "s", text: $0.0, state: $0.1)
        }
        XCTAssertEqual(queue.map { QueuedMessageBlock.resolve($0.id, in: queue) }, [.open, .parked, .behindParked])
    }

    @MainActor
    func testClosingTheLoginSheetCancelsTheAttemptOnTheComputer() async throws {
        let repository = LoginRepositoryDouble()
        let model = AccountManagementModel(repository: repository, pollInterval: .seconds(60), onChanged: {})
        await model.logIn(accountId: "acc-1")
        XCTAssertEqual(model.attempt?.state, .awaitingUser)
        model.close()
        try await waitUntil { await repository.cancelled == ["attempt-1"] }
        XCTAssertNil(model.attempt)
    }

    @MainActor
    func testLoginStopsWaitingWhenThePhoneLosesAccess() async throws {
        var changes = 0
        let model = AccountManagementModel(
            repository: LoginRepositoryDouble(statusFailure: .unauthorized),
            pollInterval: .milliseconds(5),
            onChanged: { changes += 1 }
        )
        await model.logIn(accountId: "acc-1")
        try await waitUntil { model.attempt?.state == .failed && changes == 1 }
        XCTAssertFalse(model.isStarting)
    }

    private func account(_ id: String, authMode: String) -> ProviderAccountItem {
        ProviderAccountItem(id: id, provider: .claude, label: id, authMode: authMode, enabled: true, priority: 0)
    }

}
