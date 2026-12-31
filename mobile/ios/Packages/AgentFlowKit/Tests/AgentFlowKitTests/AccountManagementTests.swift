@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import Foundation
import XCTest
#if os(macOS)
import AppKit
#endif

private enum LoginStep: CaseIterable {
    case add, start, status, relay, impact, cancel
}

private actor LoginRepositoryDouble: AccountManagementRepository {
    private(set) var cancelled: [String] = []
    private let failures: [LoginStep: DomainError]
    private let holdsStart: Bool
    private let holdsLogOut: Bool
    private var startGate: CheckedContinuation<Void, Never>?
    private var logOutGate: CheckedContinuation<Void, Never>?

    init(failures: [LoginStep: DomainError] = [:], holdsStart: Bool = false, holdsLogOut: Bool = false) {
        self.failures = failures
        self.holdsStart = holdsStart
        self.holdsLogOut = holdsLogOut
    }

    var isLogOutWaiting: Bool { logOutGate != nil }

    func releaseLogOut() {
        logOutGate?.resume()
        logOutGate = nil
    }

    nonisolated var canRelayCallback: Bool { true }

    var isStartWaiting: Bool { startGate != nil }

    func releaseStart() {
        startGate?.resume()
        startGate = nil
    }

    private func fail(_ step: LoginStep) throws {
        if let error = failures[step] { throw error }
    }

    func addAccount(provider: ProviderId, alias: String?) async throws -> String {
        try fail(.add)
        return "acc-new"
    }

    func startLogin(accountId: String, requestId: String) async throws -> ProviderLoginAttempt {
        if holdsStart { await withCheckedContinuation { startGate = $0 } }
        try Task.checkCancellation()
        try fail(.start)
        return ProviderLoginAttempt(
            attemptId: "attempt-1", accountId: accountId, state: .awaitingUser,
            authorizationURL: URL(string: "https://auth.example/login")
        )
    }

    func loginStatus(accountId: String, attemptId: String) async throws -> ProviderLoginAttempt {
        try fail(.status)
        return ProviderLoginAttempt(attemptId: attemptId, accountId: accountId, state: .awaitingUser)
    }

    func cancelLogin(accountId: String, attemptId: String) async throws {
        try Task.checkCancellation()
        cancelled.append(attemptId)
        try fail(.cancel)
    }

    func relayCallback(attemptId: String, pasted: String) async throws { try fail(.relay) }
    func reorder(accountIds: [String]) async throws {}
    func probe(accountId: String) async throws {}
    func removalImpact(accountId: String) async throws -> AccountRemovalImpact {
        try fail(.impact)
        return AccountRemovalImpact()
    }
    func logOut(accountId: String) async throws {
        if holdsLogOut { await withCheckedContinuation { logOutGate = $0 } }
    }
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
        XCTAssertEqual(MobileOAuthCallbackRelay.request(from: "state=s&code=c")?.query, "state=s&code=c")
        XCTAssertEqual(
            MobileOAuthCallbackRelay.request(from: "http://127.0.0.1:1455/cb?code=a")?.callbackUrl,
            "http://127.0.0.1:1455/cb?code=a"
        )
        for rejected in [
            "https://localhost:1455/cb?code=a", "http://example.com/cb?code=a", "a b", "",
            "http://localhost:1455@evil.example/cb?code=a", "http://user@localhost:1455/cb?code=a",
            "http://localhost/cb?code=a", "http://localhost:0/cb?code=a", "http://localhost:70000/cb?code=a",
            "http://localhost:1455/cb?code=a#frag", "http://localhost.evil.example:1455/cb",
        ] {
            XCTAssertNil(MobileOAuthCallbackRelay.request(from: rejected), rejected)
        }
    }

    func testReorderMovesOnlyTheAccountsThePhoneManages() {
        let first = account("a", authMode: "subscription_cli")
        let second = account("b", authMode: "subscription_cli")
        let vault = account("c", authMode: "api_key")
        XCTAssertEqual(AccountManagementPolicy.reordered([vault, first, second], moving: "b", by: -1), ["b", "a"])
        XCTAssertNil(AccountManagementPolicy.reordered([vault, first, second], moving: "a", by: -1))
        XCTAssertNil(AccountManagementPolicy.reordered([first, vault, second], moving: "c", by: 1))
    }

    func testOnlyAPlainHttpsAddressIsOpenedForLogin() {
        XCTAssertNotNil(LiveAccountManagementRepository.externalLoginURL("https://auth.example/path?x=1"))
        for rejected in [
            "http://auth.example", "https://%20/login", "https://user:pass@auth.example/path",
            "https://user@auth.example", "https:///path", "javascript:alert(1)",
        ] {
            XCTAssertNil(LiveAccountManagementRepository.externalLoginURL(rejected), rejected)
        }
    }

    func testTurningTheRelayOffSendsNothingAndOffersOnlyCancel() async throws {
        let repository = LiveAccountManagementRepository(
            apiClient: AgentFlowAPIClient(),
            profileStore: RemoteProfileStore(),
            host: RemoteHostProfile(id: "h", label: "desk", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:1"))),
            isRelayIsolated: true
        )
        XCTAssertFalse(repository.canRelayCallback)
        do {
            try await repository.relayCallback(attemptId: "attempt-1", pasted: "code=a")
            XCTFail("relay ran while turned off")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "feature_disabled")
        }
        let attempt = ProviderLoginAttempt(
            attemptId: "attempt-1", accountId: "acc-1", state: .awaitingUser,
            authorizationURL: URL(string: "https://auth.example/login")
        )
        XCTAssertEqual(
            AccountLoginFooter.resolve(
                attempt: attempt, isStarting: false, hasError: false, canRelayCallback: repository.canRelayCallback
            ),
            .cancel
        )
    }

    func testLogOutWaitsForTheImpactSummary() {
        XCTAssertTrue(AccountRemoval.isConfirmDisabled(impact: nil, isWorking: false))
        XCTAssertTrue(AccountRemoval.isConfirmDisabled(impact: AccountRemovalImpact(runningTurns: 1), isWorking: false))
        let impact = AccountRemovalImpact(projectNames: ["Desk"])
        XCTAssertFalse(AccountRemoval.isConfirmDisabled(impact: impact, isWorking: false))
        XCTAssertTrue(AccountRemoval.logOut.lines(impact).contains("이 계정을 기본으로 쓰는 프로젝트: Desk"))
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
    func testClosingWhileTheComputerIsStillStartingCancelsTheAttempt() async throws {
        let repository = LoginRepositoryDouble(holdsStart: true)
        let model = AccountManagementModel(repository: repository, pollInterval: .seconds(60), onChanged: {})
        let sheet = Task { await model.logIn(accountId: "acc-1") }
        try await waitUntil { await repository.isStartWaiting }
        sheet.cancel()
        model.close()
        await repository.releaseStart()
        try await waitUntil { await repository.cancelled == ["attempt-1"] }
        XCTAssertNil(model.attempt)
    }

    @MainActor
    func testLosingAccessDropsTheLoginAddressOnEveryStep() async throws {
        let losses: [DomainError] = [
            .unauthorized,
            .serverRefused(code: "forbidden", message: "no"),
            .serverRefused(code: "mobile_readonly", message: "no"),
            .serverRefused(code: "owner_required", message: "no"),
        ]
        for step in LoginStep.allCases {
            for loss in losses {
                var changes = 0
                let repository = LoginRepositoryDouble(failures: [step: loss])
                let model = AccountManagementModel(
                    repository: repository,
                    pollInterval: step == .status ? .milliseconds(5) : .seconds(60),
                    onChanged: { changes += 1 }
                )
                if step == .add {
                    await model.addAccountAndLogIn(provider: .claude, alias: "업무용")
                } else {
                    await model.logIn(accountId: "acc-1")
                }
                switch step {
                case .add, .start, .status: break
                case .relay:
                    model.pasted = "code=a"
                    await model.sendPasted()
                case .impact: await model.loadImpact(accountId: "acc-1")
                case .cancel: model.close()
                }
                try await waitUntil { model.attempt == nil && changes >= 1 }
                XCTAssertNil(model.attempt, "\(step) \(loss)")
                XCTAssertTrue(model.isAccessRevoked, "\(step) \(loss)")
                XCTAssertEqual(changes, 1, "\(step) \(loss)")
                XCTAssertEqual(model.pasted, "")
                model.close()
                XCTAssertNil(model.actionError)
            }
        }
    }

    @MainActor
    func testALateLogOutAnswerDoesNotCloseTheSheetOpenedAfterIt() async throws {
        let repository = LoginRepositoryDouble(holdsLogOut: true)
        let model = AccountManagementModel(repository: repository, pollInterval: .seconds(60), onChanged: {})
        let first = Task { await model.confirm(.logOut, accountId: "acc-a") }
        try await waitUntil { await repository.isLogOutWaiting }
        model.close()
        await model.logIn(accountId: "acc-b")
        await repository.releaseLogOut()
        let closesSheet = await first.value
        XCTAssertFalse(closesSheet)
        XCTAssertEqual(model.attempt?.accountId, "acc-b")
        XCTAssertEqual(model.attempt?.state, .awaitingUser)
        let cancelled = await repository.cancelled
        XCTAssertEqual(cancelled, [])
    }

    #if os(macOS)
    @MainActor
    func testARefusalClosesTheSheetEvenWhenTheAccountListCannotBeReadAgain() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(
            "GET /api/snapshot",
            """
            {"settings":{"mobile":{}},"providers":[{"id":"claude","displayName":"Claude","loginCommand":"claude","capabilities":{"officialLogin":true,"identityVerification":true,"isolatedMultiProfile":true}}]}
            """
        )
        desk.server.reply("GET /api/provider-accounts", #"{"accounts":[],"mobileAllowAccountManagement":true}"#)
        desk.server.reply(
            "POST /api/provider-accounts", status: 403,
            #"{"error":{"code":"forbidden","message":"Mobile provider account management is not enabled."}}"#
        )
        Container.shared.manager.reset()
        Scope.singleton.reset()
        defer {
            Container.shared.manager.reset()
            Scope.singleton.reset()
        }
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        let stores = AppStores(receivesSystemNotifications: false)
        let store = stores.accountFailover
        let screen = HostedScreen(
            AccountFailoverSettingsContainer(store: store, canEditWorkspace: true, managementHost: desk.profile)
        )
        defer { screen.close() }
        screen.show()
        await waitForScreen("계정 추가 버튼") { screen.settle(); return screen.isEnabled("connected-account-add-claude") }
        XCTAssertTrue(screen.press("connected-account-add-claude"))
        await waitForScreen("계정 추가 시트") { screen.settle(); return screen.element("account-add-sheet") != nil }
        desk.server.reply("GET /api/snapshot", status: 500, #"{"error":{"code":"internal","message":"down"}}"#)
        let field = try XCTUnwrap((screen.element("account-add-alias") as? NSCell)?.controlView as? NSTextField)
        field.selectText(nil)
        let editor = try XCTUnwrap(field.currentEditor() as? NSTextView)
        editor.insertText("업무용", replacementRange: editor.selectedRange())
        screen.settle()
        XCTAssertTrue(screen.press(label: "추가하고 로그인"))
        await waitForScreen("갱신 실패") { screen.settle(); return store.state.settingsSlice.errorMessage != nil }
        await waitForScreen("시트 닫힘") {
            screen.settle()
            return screen.element("account-add-sheet") == nil && screen.element("account-login-sheet") == nil
        }
        XCTAssertTrue(store.state.settingsSlice.allowAccountManagement)
        XCTAssertNil(screen.element("connected-account-add-claude"))
        XCTAssertEqual(desk.server.requests("POST /api/provider-accounts").count, 1)
    }
    #endif

    private func account(_ id: String, authMode: String) -> ProviderAccountItem {
        ProviderAccountItem(id: id, provider: .claude, label: id, authMode: authMode, enabled: true, priority: 0)
    }

}
