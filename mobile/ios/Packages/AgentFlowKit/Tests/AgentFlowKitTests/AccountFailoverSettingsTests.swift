@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import Security
import XCTest

private final class SimulatedKeychainBackend: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String: Data] = [:]
    var readStatusOverride: OSStatus?
    var updateStatusOverride: OSStatus?
    var deleteCallCount = 0

    func makeOperations() -> KeychainOperations {
        KeychainOperations(
            copyMatching: { [self] query in
                lock.lock()
                defer { lock.unlock() }
                if let status = readStatusOverride {
                    return (status, nil)
                }
                let account = (query[kSecAttrAccount as String] as? String) ?? ""
                if let data = entries[account] {
                    return (errSecSuccess, data)
                }
                return (errSecItemNotFound, nil)
            },
            update: { [self] query, attrs in
                lock.lock()
                defer { lock.unlock() }
                if let status = updateStatusOverride {
                    return status
                }
                let account = (query[kSecAttrAccount as String] as? String) ?? ""
                guard entries[account] != nil else {
                    return errSecItemNotFound
                }
                guard let data = attrs[kSecValueData as String] as? Data else {
                    return errSecParam
                }
                entries[account] = data
                return errSecSuccess
            },
            add: { [self] attrs in
                lock.lock()
                defer { lock.unlock() }
                let account = (attrs[kSecAttrAccount as String] as? String) ?? ""
                guard entries[account] == nil else {
                    return errSecDuplicateItem
                }
                guard let data = attrs[kSecValueData as String] as? Data else {
                    return errSecParam
                }
                entries[account] = data
                return errSecSuccess
            },
            delete: { [self] query in
                lock.lock()
                defer { lock.unlock() }
                deleteCallCount += 1
                let account = (query[kSecAttrAccount as String] as? String) ?? ""
                entries.removeValue(forKey: account)
                return errSecSuccess
            }
        )
    }
}

final class AccountFailoverSettingsTests: XCTestCase {
    private let defaultsProfilesKey = "agentflow.remote.profiles.v1"
    private let defaultsActiveKey = "agentflow.remote.activeProfileId.v1"

    override func tearDown() {
        UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
        UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
        super.tearDown()
    }

    func testDisplayAliasAndRecoveryClassificationMatchContract() {
        let aliased = ProviderAccountItem(
            id: "cx2",
            provider: .codex,
            label: "계정 2",
            authMode: "subscription_cli",
            enabled: true,
            priority: 1,
            remainingPercent: 64,
            isLimited: false,
            resetsAt: "2026-12-20T09:00:00Z",
            quotaWindows: [
                AccountQuotaWindowSummary(id: "5h", label: "5시간 한도", remainingPercent: 64, isLimited: false, resetsAt: "2026-12-20T09:00:00Z"),
                AccountQuotaWindowSummary(id: "weekly", label: "주간 한도", remainingPercent: 88, isLimited: false, resetsAt: "2026-12-27T00:00:00Z")
            ],
            usageCheckedAt: "2026-12-20T05:10:00Z",
            displayAlias: "노을",
            defaultDisplayNumber: 2,
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            failureClass: nil,
            lastCheckedAt: "2026-12-20T05:00:00Z"
        )
        XCTAssertEqual(aliased.displayLabel, "노을")
        XCTAssertTrue(aliased.isVerified)
        XCTAssertEqual(aliased.quotaWindows.count, 2)
        XCTAssertEqual(aliased.usageCheckedAt, "2026-12-20T05:10:00Z")
        XCTAssertEqual(aliased.lastCheckedAt, "2026-12-20T05:00:00Z")
        XCTAssertNil(AccountRecoveryClassifier.classify(aliased))

        let fallbackNumber = ProviderAccountItem(
            id: "cx3",
            provider: .codex,
            label: "legacy-id",
            authMode: "subscription_cli",
            enabled: true,
            priority: 2,
            defaultDisplayNumber: 3,
            verificationState: nil
        )
        XCTAssertEqual(fallbackNumber.displayLabel, "계정 3")
        XCTAssertFalse(fallbackNumber.isVerified)

        let unverified = ProviderAccountItem(
            id: "cx4",
            provider: .codex,
            label: "",
            authMode: "subscription_cli",
            enabled: true,
            priority: 3,
            defaultDisplayNumber: 4,
            verificationState: "unverified"
        )
        XCTAssertEqual(unverified.displayLabel, "계정 4")
        XCTAssertFalse(unverified.isVerified)
        XCTAssertEqual(AccountRecoveryClassifier.classify(unverified)?.title, "계정 미확인")

        let expired = ProviderAccountItem(
            id: "cl2",
            provider: .claude,
            label: "계정 2",
            authMode: "subscription_cli",
            enabled: true,
            priority: 1,
            verificationState: "needs_login",
            failureClass: "cli_auth_expired",
            providerName: "Claude"
        )
        let expiredBanner = AccountRecoveryClassifier.classify(expired)
        XCTAssertEqual(expiredBanner?.title, "Claude · 계정 2에 다시 로그인하세요")

        let transient = ProviderAccountItem(
            id: "cl1",
            provider: .claude,
            label: "계정 1",
            authMode: "subscription_cli",
            enabled: true,
            priority: 0,
            failureClass: "auth_check_delayed"
        )
        XCTAssertEqual(AccountRecoveryClassifier.classify(transient)?.title, "연결을 다시 확인하고 있어요")

        let mismatch = ProviderAccountItem(
            id: "cx1",
            provider: .codex,
            label: "계정 1",
            authMode: "subscription_cli",
            enabled: true,
            priority: 0,
            failureClass: "account_org_mismatch"
        )
        XCTAssertEqual(AccountRecoveryClassifier.classify(mismatch)?.title, "이 대화와 연결된 계정이 달라요")
    }

    func testAutoSwitchNoticeCopyRemovedAndQuotaDistinguishesZeroFromUnavailable() {
        XCTAssertEqual(FailoverNoticeCopy.sectionTitle, "연결 계정")
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: 0, isLimited: true), "한도 도달 (0%)")
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: nil, isLimited: false), "정보 미제공")
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: 42, isLimited: false), "잔여 42%")
        XCTAssertFalse(FailoverNoticeCopy.manualRetryNotice.contains("다음에 묻지 않기"))
        XCTAssertTrue(FailoverNoticeCopy.limitReachedBody(provider: "Codex", resetsAt: "16:20").contains("16:20"))
    }

    func testReducerPropagatesMobileSwitchSettingAndTracksSelectedAccount() {
        let reducer = AccountFailoverReducer()
        let acct1 = ProviderAccountItem(id: "cx1", provider: .codex, label: "계정 1", authMode: "subscription_cli", enabled: true, priority: 0, defaultDisplayNumber: 1, verificationState: "verified")
        let acct2 = ProviderAccountItem(id: "cx2", provider: .codex, label: "계정 2", authMode: "subscription_cli", enabled: true, priority: 1, displayAlias: "새벽", defaultDisplayNumber: 2, verificationState: "verified")
        let acct3 = ProviderAccountItem(id: "cx3", provider: .codex, label: "계정 3", authMode: "subscription_cli", enabled: true, priority: 2, defaultDisplayNumber: 3, verificationState: "unverified")

        let loadResult = reducer.reduce(state: AccountFailoverState(), intent: .load)
        let loaded = reducer.reduce(
            state: loadResult.state,
            intent: .loaded(
                AccountFailoverSnapshot(
                    policies: [.codex: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["cx2"])],
                    accounts: [acct1, acct2, acct3],
                    allowConversationAccountSwitch: true
                ),
                generation: loadResult.state.loadGeneration,
                startEpoch: 0
            )
        ).state

        XCTAssertTrue(loaded.settingsSlice.allowConversationAccountSwitch)
        let codexSlice = loaded.settingsSlice.slices.first { $0.provider == .codex }
        XCTAssertEqual(codexSlice?.autoSwitchOnLimit, false)
        XCTAssertEqual(codexSlice?.allAccounts.map(\.displayLabel), ["계정 1", "새벽", "계정 3"])

        let picked = reducer.reduce(state: loaded, intent: .selectConversationAccount(provider: .codex, accountId: "cx2")).state
        XCTAssertEqual(picked.settingsSlice.selectedNewChatAccounts[.codex], "cx2")

        let unverifiedPick = reducer.reduce(state: picked, intent: .selectConversationAccount(provider: .codex, accountId: "cx3")).state
        XCTAssertEqual(unverifiedPick.settingsSlice.selectedNewChatAccounts[.codex], "cx2")

        let reset = reducer.reduce(state: picked, intent: .resetForConnectionChange).state
        XCTAssertTrue(reset.settingsSlice.selectedNewChatAccounts.isEmpty)
    }

    func testKeychainTokenStorePreservesTokenOnWriteErrorAndHostGuardThrowsKeychainLocked() async throws {
        let backend = SimulatedKeychainBackend()
        let store = KeychainTokenStore(service: "app.agentflow.ios.test", ops: backend.makeOperations())
        try store.saveToken("original-token", forKey: "token.host-1")
        XCTAssertEqual(store.loadTokenResult(forKey: "token.host-1"), .found("original-token"))

        backend.updateStatusOverride = errSecInteractionNotAllowed
        XCTAssertThrowsError(try store.saveToken("replacement-token", forKey: "token.host-1"))
        XCTAssertEqual(backend.deleteCallCount, 0)
        backend.updateStatusOverride = nil
        XCTAssertEqual(store.loadTokenResult(forKey: "token.host-1"), .found("original-token"))

        let profileStore = RemoteProfileStore(
            tokenStore: store,
            apiClient: AgentFlowAPIClient(session: URLSession(configuration: .ephemeral))
        )
        let url = try XCTUnwrap(URL(string: "https://host-1.tail.ts.net"))
        let profile = RemoteHostProfile(
            id: "host-1",
            label: "Host 1",
            baseURL: url,
            environmentId: "env-1",
            scope: .standard,
            transport: nil
        )
        try await profileStore.saveProfile(profile, bearerToken: "original-token")

        backend.readStatusOverride = errSecInteractionNotAllowed
        do {
            _ = try await profileStore.activeRequestContext()
            XCTFail("Expected DomainError.keychainLocked")
        } catch let error as DomainError {
            XCTAssertEqual(error, .keychainLocked(errSecInteractionNotAllowed))
        }

        do {
            _ = try await profileStore.boundRequestContext(for: profile, requireWrite: false)
            XCTFail("Expected DomainError.keychainLocked")
        } catch let error as DomainError {
            XCTAssertEqual(error, .keychainLocked(errSecInteractionNotAllowed))
        }

        backend.readStatusOverride = nil
        let context = try await profileStore.boundRequestContext(for: profile, requireWrite: false)
        XCTAssertEqual(context.token, "original-token")
        XCTAssertEqual(store.loadTokenResult(forKey: "token.missing"), .notFound)
    }

    func testCreateGeneralSessionRequestEncodesSelectedAccountIdAndProvider() throws {
        let built = try WorkspaceClient.buildCreateGeneralSessionRequest(
            projectId: "proj-1",
            prompt: "새 계정으로 시작",
            attachments: [],
            requestId: "req-1",
            provider: "codex",
            accountId: "cx2"
        )
        let encoded = try JSONEncoder().encode(built.body)
        let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        XCTAssertEqual(json["projectId"] as? String, "proj-1")
        XCTAssertEqual(json["provider"] as? String, "codex")
        XCTAssertEqual(json["accountId"] as? String, "cx2")
    }

    func testProviderAccountCapabilitiesAndMultiAccountSliceProjection() throws {
        let raw = Data("""
        {
          "officialLogin": true,
          "identityVerification": true,
          "isolatedMultiProfile": true,
          "individualLogout": true,
          "concurrentMultiAccount": false
        }
        """.utf8)
        let caps = try JSONDecoder().decode(ProviderAccountCapabilities.self, from: raw)
        XCTAssertTrue(caps.supportsMultiAccount)
        XCTAssertTrue(caps.supportsIndividualLogout)
        XCTAssertFalse(caps.supportsConcurrentMultiAccount)

        let nextId = ProviderId("provider-next")
        let singleId = ProviderId("provider-single")
        let directory = ProviderDirectory([
            ProviderEntry(id: nextId, displayName: "Provider Next", aliases: ["pnext"], usesLogin: true),
            ProviderEntry(id: singleId, displayName: "Provider Single", usesLogin: true)
        ], isReceived: true)
        let snapshot = AccountFailoverSnapshot(
            policies: [:],
            accounts: [
                ProviderAccountItem(id: "acc-1", provider: nextId, label: "Next 1", authMode: "subscription_cli", enabled: true, priority: 0, verificationState: "verified", providerName: "Provider Next")
            ],
            allowConversationAccountSwitch: true,
            multiAccountLoginAvailable: true,
            providerCapabilities: [nextId: caps],
            providers: directory
        )
        let slices = AccountFailoverProjection.buildSlices(snapshot: snapshot)
        XCTAssertEqual(slices.count, 2)
        let nextSlice = try XCTUnwrap(slices.first { $0.provider == nextId })
        XCTAssertTrue(nextSlice.hasReportedCapabilities)
        XCTAssertTrue(nextSlice.capabilities.supportsMultiAccount)
        let singleSlice = try XCTUnwrap(slices.first { $0.provider == singleId })
        XCTAssertFalse(singleSlice.hasReportedCapabilities)
        XCTAssertFalse(singleSlice.capabilities.supportsMultiAccount)
        XCTAssertEqual(directory.id(for: "pnext"), nextId)
    }

    func testProviderAccountErrorClassifierMaps409And403() {
        XCTAssertEqual(
            ProviderAccountErrorClassifier.messageKo(statusCode: 409, code: "account_switch_blocked"),
            "진행 중인 작업이나 대기 요청이 있어 계정을 바꿀 수 없습니다."
        )
        XCTAssertEqual(
            ProviderAccountErrorClassifier.messageKo(statusCode: 403, code: "forbidden"),
            "로그인과 계정 관리는 연결된 컴퓨터에서만 수행할 수 있습니다."
        )
        XCTAssertNil(ProviderAccountErrorClassifier.messageKo(statusCode: 500, code: "internal_error"))
        XCTAssertEqual(
            DomainError.serverRefused(code: "account_multi_login_unsupported", message: "raw").userFacingMessageKo,
            "이 제공자는 아직 다중 계정 로그인을 지원하지 않습니다."
        )
    }
}
