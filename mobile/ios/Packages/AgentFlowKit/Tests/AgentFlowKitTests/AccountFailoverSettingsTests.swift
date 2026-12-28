@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import Security
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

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
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: 0, isLimited: true), "0% 남음")
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: nil, isLimited: false), "정보 미제공")
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: 42, isLimited: false), "42% 남음")
        XCTAssertFalse(FailoverNoticeCopy.manualRetryNotice.contains("다음에 묻지 않기"))
        for ownerAutoRotate in [false, true] {
            let body = FailoverNoticeCopy.limitReachedBody(provider: "Codex", resetsAt: "16:20", ownerAutoRotate: ownerAutoRotate)
            XCTAssertTrue(body.contains("16:20"))
            XCTAssertEqual(body.contains("다른 계정으로 자동 전환하지 않습니다"), !ownerAutoRotate)
        }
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

    func testSaveProfileDoesNotPersistWhenTokenSaveFailsAndKeychainErrorsAreLocalized() async throws {
        let profilesKey = "agentflow.remote.profiles.v1"
        let activeKey = "agentflow.remote.activeProfileId.v1"
        let previousProfiles = UserDefaults.standard.data(forKey: profilesKey)
        let previousActive = UserDefaults.standard.string(forKey: activeKey)
        UserDefaults.standard.removeObject(forKey: profilesKey)
        UserDefaults.standard.removeObject(forKey: activeKey)
        defer {
            if let previousProfiles {
                UserDefaults.standard.set(previousProfiles, forKey: profilesKey)
            } else {
                UserDefaults.standard.removeObject(forKey: profilesKey)
            }
            if let previousActive {
                UserDefaults.standard.set(previousActive, forKey: activeKey)
            } else {
                UserDefaults.standard.removeObject(forKey: activeKey)
            }
        }

        let tokenStore = InMemoryTokenStore()
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: .ephemeral))
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let ghostURL = try XCTUnwrap(URL(string: "https://ghost.tail.ts.net"))
        let ghostProfile = RemoteHostProfile(
            id: "ghost-host",
            label: "Ghost Host",
            baseURL: ghostURL,
            environmentId: "env-ghost",
            scope: .standard,
            transport: nil
        )

        tokenStore.simulatedWriteError = errSecMissingEntitlement
        do {
            try await profileStore.saveProfile(ghostProfile, bearerToken: "ghost-token")
            XCTFail("Expected KeychainStoreError.unhandledStatus")
        } catch let error as KeychainStoreError {
            XCTAssertEqual(error, .unhandledStatus(errSecMissingEntitlement))
            XCTAssertEqual(error.localizedDescription, "보안 저장소(Keychain)에 접근하지 못했습니다. 앱 서명 또는 기기 설정을 확인해 주세요.")
            XCTAssertFalse(error.localizedDescription.contains("KeychainStoreError"))
        }

        let inMemoryProfiles = await profileStore.loadProfiles()
        let inMemoryActive = await profileStore.activeProfile()
        XCTAssertTrue(inMemoryProfiles.isEmpty)
        XCTAssertNil(inMemoryActive)

        let reloadedStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let reloadedProfiles = await reloadedStore.loadProfiles()
        XCTAssertTrue(reloadedProfiles.isEmpty)

        XCTAssertEqual(DomainError.keychainInteractionNotAllowedStatus, errSecInteractionNotAllowed)
        XCTAssertEqual(
            KeychainStoreError.unhandledStatus(errSecInteractionNotAllowed).errorDescription,
            "기기 잠금을 해제한 뒤 다시 시도해 주세요."
        )
        XCTAssertEqual(
            DomainError.keychainLocked(errSecInteractionNotAllowed).userFacingMessageKo,
            "기기 잠금을 해제한 뒤 다시 시도해 주세요."
        )
        XCTAssertEqual(
            DomainError.keychainLocked(errSecMissingEntitlement).userFacingMessageKo,
            "보안 저장소(Keychain)에 접근하지 못했습니다. 앱 서명 또는 기기 설정을 확인해 주세요."
        )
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

    func testOpenProviderWrapperKeepsUnknownAndDirectApiAccounts() {
        let directory = ProviderDirectory()
        let directApi = directory.id(for: "anthropic-messages")
        let customFourth = directory.id(for: "custom-llm")
        XCTAssertEqual(directApi?.wire, "anthropic-messages")
        XCTAssertEqual(directory.name(for: customFourth!), "custom-llm")
        XCTAssertNil(directory.id(for: "   "))

        let snapshot = AccountFailoverSnapshot(
            accounts: [
                ProviderAccountItem(id: "a1", provider: directApi!, label: "API", authMode: "api_key", enabled: true, priority: 0),
                ProviderAccountItem(id: "c1", provider: customFourth!, label: "Custom", authMode: "subscription_cli", enabled: true, priority: 0)
            ]
        )
        let slices = AccountFailoverProjection.buildSlices(snapshot: snapshot)
        XCTAssertTrue(slices.contains { $0.provider == directApi && $0.allAccounts.map(\.id) == ["a1"] })
        XCTAssertTrue(slices.contains { $0.provider == customFourth && $0.allAccounts.map(\.id) == ["c1"] })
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

    private func fixtureURL(_ name: String) throws -> URL {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let roots = ["design", "docs", "contracts", "app/packages/contracts", "server-rs/crates", "mobile"]
        let skipNames: Set<String> = [".git", "node_modules", "target", ".build", "DerivedData", "build"]
        let fm = FileManager.default
        for rel in roots {
            let rootURL = repoRoot.appendingPathComponent(rel)
            guard let enumerator = fm.enumerator(
                at: rootURL,
                includingPropertiesForKeys: [.isDirectoryKey],
                options: [.skipsHiddenFiles]
            ) else { continue }
            for case let fileURL as URL in enumerator {
                if skipNames.contains(fileURL.lastPathComponent) {
                    enumerator.skipDescendants()
                    continue
                }
                if fileURL.lastPathComponent == name {
                    return fileURL
                }
            }
        }
        throw NSError(
            domain: "AccountFailoverSettingsTests",
            code: 404,
            userInfo: [NSLocalizedDescriptionKey: "Fixture not found: \(name)"]
        )
    }

    func testD20CapabilitiesFixturesAndFailClosedDefaults() throws {
        let emptyDecoded = try JSONDecoder().decode(ProviderAccountCapabilities.self, from: Data("{}".utf8))
        XCTAssertEqual(emptyDecoded, .allDisabled)
        XCTAssertFalse(emptyDecoded.supportsMultiAccount)
        XCTAssertFalse(emptyDecoded.supportsConcurrentMultiAccount)
        XCTAssertFalse(emptyDecoded.supportsIndividualLogout)

        struct ProfileFixture: Decodable {
            struct SampleAccount: Decodable {
                let accountId: String
                let isolationStatus: String
                let verificationState: String
            }
            struct Profile: Decodable {
                let name: String
                let providerId: String
                let expectedMultiAccountUnlocked: Bool
                let capabilities: ProviderAccountCapabilities
                let sampleAccounts: [SampleAccount]
            }
            let schema: Int
            let profiles: [Profile]
        }

        let data = try Data(contentsOf: fixtureURL("05-capabilities-n-account.json"))
        let fixture = try JSONDecoder().decode(ProfileFixture.self, from: data)
        XCTAssertEqual(fixture.schema, 1)
        XCTAssertEqual(fixture.profiles.count, 4)

        for profile in fixture.profiles {
            XCTAssertEqual(
                profile.capabilities.supportsMultiAccount,
                profile.expectedMultiAccountUnlocked,
                profile.name
            )
            let provider = ProviderId(profile.providerId)
            let accounts = profile.sampleAccounts.enumerated().map { idx, acct in
                ProviderAccountItem(
                    id: acct.accountId,
                    provider: provider,
                    label: acct.accountId,
                    authMode: "subscription_cli",
                    enabled: true,
                    priority: idx,
                    defaultDisplayNumber: idx + 1,
                    verificationState: acct.verificationState,
                    isolationStatus: acct.isolationStatus,
                    providerName: profile.providerId
                )
            }
            let slices = AccountFailoverProjection.buildSlices(
                snapshot: AccountFailoverSnapshot(
                    accounts: accounts,
                    providerCapabilities: [provider: profile.capabilities],
                    providers: ProviderDirectory([ProviderEntry(id: provider, displayName: profile.providerId)], isReceived: true)
                )
            )
            XCTAssertEqual(slices.count, 1)
            XCTAssertEqual(slices[0].allAccounts.count, profile.sampleAccounts.count)
            XCTAssertTrue(slices[0].hasReportedCapabilities)
            XCTAssertEqual(slices[0].autoSwitchOnLimit, false)
        }

        XCTAssertTrue(AccountFailoverProjection.buildSlices(snapshot: AccountFailoverSnapshot()).isEmpty)
    }

    func testD20VirtualFourthProviderThreeAccountsFlowThroughReducer() throws {
        let nextProvider = ProviderId("provider-next")
        let nextCaps = ProviderAccountCapabilities(
            officialLogin: true,
            identityVerification: true,
            isolatedMultiProfile: true,
            individualLogout: false,
            concurrentMultiAccount: true,
            perAccountUsageSource: false,
            latestVersionCheck: false,
            optInAutoUpdate: false
        )
        let accounts = (1...3).map { idx in
            ProviderAccountItem(
                id: "provider-next-0\(idx)",
                provider: nextProvider,
                label: "Next \(idx)",
                authMode: "subscription_cli",
                enabled: true,
                priority: idx - 1,
                defaultDisplayNumber: idx,
                verificationState: "verified",
                isolationStatus: "isolated_verified",
                providerName: "Provider Next"
            )
        }
        let reducer = AccountFailoverReducer()
        let load = reducer.reduce(state: AccountFailoverState(), intent: .load)
        let loaded = reducer.reduce(
            state: load.state,
            intent: .loaded(
                AccountFailoverSnapshot(
                    policies: [nextProvider: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["provider-next-02"])],
                    accounts: accounts,
                    allowConversationAccountSwitch: true,
                    multiAccountLoginAvailable: true,
                    providerCapabilities: [nextProvider: nextCaps],
                    providers: ProviderDirectory([ProviderEntry(id: nextProvider, displayName: "Provider Next")], isReceived: true)
                ),
                generation: load.state.loadGeneration,
                startEpoch: 0
            )
        ).state

        XCTAssertEqual(loaded.settingsSlice.slices.count, 1)
        let slice = try XCTUnwrap(loaded.settingsSlice.slices.first)
        XCTAssertEqual(slice.provider, nextProvider)
        XCTAssertEqual(slice.providerName, "Provider Next")
        XCTAssertEqual(slice.allAccounts.map(\.id), ["provider-next-01", "provider-next-02", "provider-next-03"])
        XCTAssertTrue(slice.capabilities.supportsMultiAccount)
        XCTAssertFalse(slice.capabilities.supportsIndividualLogout)
        XCTAssertFalse(slice.autoSwitchOnLimit)

        let picked = reducer.reduce(
            state: loaded,
            intent: .selectConversationAccount(provider: nextProvider, accountId: "provider-next-03")
        ).state
        XCTAssertEqual(picked.settingsSlice.selectedNewChatAccounts[nextProvider], "provider-next-03")

        let reset = reducer.reduce(state: picked, intent: .resetForConnectionChange).state
        XCTAssertTrue(reset.settingsSlice.slices.isEmpty)
        XCTAssertTrue(reset.settingsSlice.selectedNewChatAccounts.isEmpty)
    }

    func testD20AccessControlAndErrorCodesFromFixture() throws {
        struct AccessFixture: Decodable {
            struct CallerEntry: Decodable {
                let caller: String
                let loginCopyCommand: String
                let loginStart: String
                let loginStatus: String
                let loginCancel: String
                let accountManage: String
                let mirrorAuthUrlOrCode: Bool
            }
            struct ForbiddenBody: Decodable {
                struct Err: Decodable {
                    let code: String
                    let message: String
                }
                let error: Err
            }
            struct ForbiddenResponse: Decodable {
                let status: Int
                let body: ForbiddenBody
            }
            struct ErrorEntry: Decodable {
                let status: Int
                let code: String
            }
            let callerMatrix: [CallerEntry]
            let mobileLoginForbiddenResponse: ForbiddenResponse
            let accountErrorCodes: [ErrorEntry]
        }

        let data = try Data(contentsOf: fixtureURL("04-access-control-errors.json"))
        let fixture = try JSONDecoder().decode(AccessFixture.self, from: data)

        let forbiddenMsg = ProviderAccountErrorClassifier.messageKo(
            statusCode: fixture.mobileLoginForbiddenResponse.status,
            code: fixture.mobileLoginForbiddenResponse.body.error.code
        )
        XCTAssertNotNil(forbiddenMsg)

        XCTAssertEqual(fixture.accountErrorCodes.count, 13)
        for entry in fixture.accountErrorCodes {
            let sentinel = "raw-fallback-\(entry.code)"
            let mapped = DomainError.serverRefused(code: entry.code, message: sentinel).userFacingMessageKo
            XCTAssertNotEqual(mapped, sentinel, "Unmapped error code: \(entry.code)")
            XCTAssertFalse(mapped.isEmpty, entry.code)
        }
    }

    func testD20MobileDtosDecodeCleanlyWithoutHostSecretsOrCodes() throws {
        let legacyData = try Data(contentsOf: fixtureURL("01-legacy-copy-command.json"))
        let legacyObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: legacyData) as? [String: Any])
        let cases = try XCTUnwrap(legacyObj["cases"] as? [[String: Any]])
        let firstResp = try XCTUnwrap(cases.first?["response"] as? [String: Any])
        let respBytes = try JSONSerialization.data(withJSONObject: firstResp)
        let detail = try JSONDecoder().decode(ProviderAccountDetailDTO.self, from: respBytes)
        XCTAssertNil(detail.capabilities)

        let statesData = try Data(contentsOf: fixtureURL("03-login-session-states.json"))
        let statesObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: statesData) as? [String: Any])
        let states = try XCTUnwrap(statesObj["states"] as? [[String: Any]])
        let deviceCase = try XCTUnwrap(states.first { ($0["name"] as? String) == "awaiting_user_device_code" })
        let deviceResp = try XCTUnwrap(deviceCase["response"] as? [String: Any])
        let deviceBytes = try JSONSerialization.data(withJSONObject: deviceResp)
        let statusDto = try JSONDecoder().decode(ProviderAccountStatusDTO.self, from: deviceBytes)
        XCTAssertEqual(statusDto.accountId, "acc-03")
        XCTAssertEqual(statusDto.verificationState, "needs_login")
    }

    @MainActor
    func testD20AccountSectionRendersDynamicProvidersAt320And375() throws {
        let nextProvider = ProviderId("provider-next")
        let singleProvider = ProviderId("provider-single")
        let snapshot = AccountFailoverSnapshot(
            accounts: [
                ProviderAccountItem(id: "provider-next-01", provider: nextProvider, label: "Next 1", authMode: "subscription_cli", enabled: true, priority: 0, remainingPercent: 80, defaultDisplayNumber: 1, verificationState: "verified", providerName: "Provider Next"),
                ProviderAccountItem(id: "provider-next-02", provider: nextProvider, label: "Next 2", authMode: "subscription_cli", enabled: true, priority: 1, remainingPercent: 45, defaultDisplayNumber: 2, verificationState: "verified", providerName: "Provider Next"),
                ProviderAccountItem(id: "provider-next-03", provider: nextProvider, label: "Next 3", authMode: "subscription_cli", enabled: true, priority: 2, remainingPercent: 10, isLimited: true, defaultDisplayNumber: 3, verificationState: "verified", providerName: "Provider Next"),
                ProviderAccountItem(id: "default:provider-single", provider: singleProvider, label: "Single", authMode: "subscription_cli", enabled: true, priority: 0, defaultDisplayNumber: 1, verificationState: "unverified", providerName: "Provider Single")
            ],
            allowConversationAccountSwitch: true,
            multiAccountLoginAvailable: true,
            providerCapabilities: [
                nextProvider: ProviderAccountCapabilities(officialLogin: true, identityVerification: true, isolatedMultiProfile: true, concurrentMultiAccount: true),
                singleProvider: ProviderAccountCapabilities(officialLogin: true)
            ],
            providers: ProviderDirectory([
                ProviderEntry(id: nextProvider, displayName: "Provider Next"),
                ProviderEntry(id: singleProvider, displayName: "Provider Single")
            ], isReceived: true)
        )
        let state = AccountFailoverSettingsSlice(
            slices: AccountFailoverProjection.buildSlices(snapshot: snapshot),
            allowConversationAccountSwitch: true,
            multiAccountLoginAvailable: true,
            selectedNewChatAccounts: [nextProvider: "provider-next-03"]
        )
        let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_D20_DIR"]
        if let outDir {
            try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
        }
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let bg = AgentFlowPalette.resolved(for: scheme).bg
            for width in [320, 375] {
                let view = AccountFailoverSectionView(
                    state: state,
                    hostName: "Mac Studio",
                    canSwitchConversationAccount: true,
                    onSelectConversationAccount: { _ in },
                    onRetryLoad: {}
                )
                .padding(AgentFlowSpace.u3)
                .frame(width: CGFloat(width), alignment: .leading)
                .background(bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: view)
                renderer.scale = 2.0
                renderer.proposedSize = ProposedViewSize(width: CGFloat(width), height: nil)
                let image = try XCTUnwrap(renderer.cgImage)
                XCTAssertEqual(image.width, width * 2)
                XCTAssertGreaterThan(image.height, 400)
                if let outDir {
                    let themeName = scheme == .dark ? "dark" : "light"
                    let url = URL(fileURLWithPath: outDir).appendingPathComponent("d20-accounts-\(themeName)-\(width).png")
                    #if os(macOS)
                    let rep = NSBitmapImageRep(cgImage: image)
                    let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                    try png.write(to: url)
                    #endif
                }
            }
        }
    }

    func testLoadRoundtripDecodesSnapshotProvidersAliasesCapabilitiesAndMatchesUsage() async throws {
        final class RoundtripURLProtocol: URLProtocol, @unchecked Sendable {
            nonisolated(unsafe) static var handler: (@Sendable (URLRequest) -> (Int, String))?
            override class func canInit(with request: URLRequest) -> Bool { true }
            override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
            override func stopLoading() {}
            override func startLoading() {
                guard let handler = Self.handler, let url = request.url else {
                    client?.urlProtocol(self, didFailWithError: URLError(.badURL))
                    return
                }
                let (status, body) = handler(request)
                let response = HTTPURLResponse(
                    url: url,
                    statusCode: status,
                    httpVersion: "HTTP/1.1",
                    headerFields: ["Content-Type": "application/json"]
                )!
                client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: Data(body.utf8))
                client?.urlProtocolDidFinishLoading(self)
            }
        }
        RoundtripURLProtocol.handler = { req in
            switch req.url?.path {
            case "/api/snapshot":
                return (200, """
                {
                  "capabilities": {
                    "schema": 1,
                    "items": {
                      "providers.multi_account_login": { "state": "available" }
                    }
                  },
                  "settings": {
                    "mobile": { "allowConversationAccountSwitch": true }
                  },
                  "providers": [
                    {
                      "id": "claude",
                      "displayName": "Claude",
                      "aliases": ["claude-code"],
                      "capabilities": {
                        "officialLogin": true,
                        "identityVerification": true,
                        "isolatedMultiProfile": true,
                        "individualLogout": true,
                        "concurrentMultiAccount": true
                      }
                    },
                    {
                      "id": "agy",
                      "displayName": "Antigravity",
                      "aliases": ["antigravity"],
                      "capabilities": {
                        "officialLogin": true
                      }
                    }
                  ]
                }
                """)
            case "/api/provider-accounts":
                return (200, """
                {
                  "accounts": [
                    {
                      "id": "cc-1",
                      "account": {
                        "id": "cc-1",
                        "providerKind": "claude-code",
                        "label": "Work",
                        "authMode": "subscription_cli",
                        "enabled": true,
                        "priority": 0,
                        "defaultDisplayNumber": 1
                      },
                      "status": {
                        "accountId": "cc-1",
                        "verificationState": "verified",
                        "isolationStatus": "isolated_verified"
                      }
                    },
                    {
                      "id": "ag-1",
                      "account": {
                        "id": "ag-1",
                        "providerKind": "antigravity",
                        "label": "Main",
                        "authMode": "subscription_cli",
                        "enabled": true,
                        "priority": 0,
                        "defaultDisplayNumber": 1
                      },
                      "status": {
                        "accountId": "ag-1",
                        "verificationState": "verified"
                      }
                    }
                  ]
                }
                """)
            case "/api/usage/limits":
                return (200, """
                {
                  "windows": [
                    {
                      "windowId": "5h",
                      "provider": "claude-code",
                      "accountId": "cc-1",
                      "label": "5h",
                      "usedPercent": 35.0,
                      "status": "ok"
                    },
                    {
                      "windowId": "week",
                      "provider": "antigravity",
                      "accountId": "ag-1",
                      "label": "weekly",
                      "usedPercent": 100.0,
                      "status": "limited"
                    }
                  ]
                }
                """)
            default:
                return (404, "{}")
            }
        }
        defer { RoundtripURLProtocol.handler = nil }

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [RoundtripURLProtocol.self]
        let backend = SimulatedKeychainBackend()
        let tokenStore = KeychainTokenStore(service: "app.agentflow.ios.roundtrip", ops: backend.makeOperations())
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "host-rt",
            label: "Roundtrip Desk",
            baseURL: try XCTUnwrap(URL(string: "https://roundtrip.tail.ts.net")),
            environmentId: "env-rt",
            scope: .standard,
            transport: nil
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok-rt")
        let repo = LiveAccountFailoverRepository(apiClient: apiClient, profileStore: profileStore)
        let snapshot = try await repo.load()

        let agyId = ProviderId("agy")
        XCTAssertEqual(snapshot.providers.id(for: "claude-code"), .claude)
        XCTAssertEqual(snapshot.providers.id(for: "antigravity"), agyId)
        XCTAssertEqual(snapshot.providers.name(for: .claude), "Claude")
        XCTAssertEqual(snapshot.providers.name(for: agyId), "Antigravity")
        XCTAssertTrue(snapshot.providerCapabilities[.claude]?.supportsMultiAccount == true)
        XCTAssertFalse(snapshot.providerCapabilities[agyId]?.supportsMultiAccount == true)

        let claudeAccount = try XCTUnwrap(snapshot.accounts.first { $0.id == "cc-1" })
        XCTAssertEqual(claudeAccount.provider, .claude)
        XCTAssertEqual(claudeAccount.providerName, "Claude")
        XCTAssertEqual(claudeAccount.remainingPercent, 65)
        XCTAssertFalse(claudeAccount.isLimited)

        let agyAccount = try XCTUnwrap(snapshot.accounts.first { $0.id == "ag-1" })
        XCTAssertEqual(agyAccount.provider, agyId)
        XCTAssertEqual(agyAccount.providerName, "Antigravity")
        XCTAssertEqual(agyAccount.remainingPercent, 0)
        XCTAssertTrue(agyAccount.isLimited)

        let reducer = AccountFailoverReducer()
        let load = reducer.reduce(state: AccountFailoverState(), intent: .load)
        let loaded = reducer.reduce(state: load.state, intent: .loaded(snapshot, generation: load.state.loadGeneration, startEpoch: 0)).state
        XCTAssertEqual(loaded.snapshot.providers.id(for: "claude-code"), .claude)
        XCTAssertEqual(loaded.settingsSlice.slices.first { $0.provider == agyId }?.providerName, "Antigravity")

        let reset = reducer.reduce(state: loaded, intent: .resetForConnectionChange).state
        XCTAssertTrue(reset.snapshot.providers.entries.isEmpty)
        XCTAssertTrue(reset.settingsSlice.slices.isEmpty)

        XCTAssertEqual(snapshot.providers.id(for: "claude-code"), .claude)
        XCTAssertEqual(snapshot.providers.id(for: "custom-provider")?.wire, "custom-provider")
    }

    func testStarterIssuesClassifiesAccountConflict409ViaProviderAccountErrorClassifier() {
        let codes = [
            "account_identity_unverified",
            "account_unavailable",
            "account_login_required",
            "account_switch_blocked",
            "account_switch_new_session_required"
        ]
        for code in codes {
            let reason = StarterIssuesDraftPolicy.classifyError(
                .serverRefused(code: code, message: "raw-\(code)"),
                forSend: true
            )
            XCTAssertEqual(reason, .hostModeBlocked(code: code))
            let expected = ProviderAccountErrorClassifier.messageKo(statusCode: nil, code: code)
            XCTAssertNotNil(expected)
            XCTAssertEqual(reason.userFacingMessageKo, expected)
            XCTAssertFalse(reason.userFacingMessageKo.contains("raw-\(code)"))
        }
    }

    @MainActor
    func testEmptyAccountsSectionDisplaysNoRegisteredAccountsMessage() {
        #if os(macOS)
        let emptySlice = AccountFailoverSettingsSlice(
            isLoading: false,
            errorMessage: nil,
            slices: [],
            allowConversationAccountSwitch: false,
            multiAccountLoginAvailable: false,
            selectedNewChatAccounts: [:]
        )
        let screen = HostedScreen(
            AccountFailoverSectionView(
                state: emptySlice,
                hostName: "Mac Studio",
                canSwitchConversationAccount: false,
                onRetryLoad: {}
            ),
            colorScheme: .light,
            width: 375,
            height: 600
        )
        defer { screen.close() }
        XCTAssertTrue(screen.texts().contains { $0.contains("등록된 계정이 없습니다") })
        #endif
    }

    func testAccountFailoverStateInitPreservesMultiAccountLoginAvailable() {
        let state = AccountFailoverState(
            snapshot: AccountFailoverSnapshot(
                allowConversationAccountSwitch: true,
                multiAccountLoginAvailable: true
            )
        )
        XCTAssertTrue(state.settingsSlice.multiAccountLoginAvailable)
        XCTAssertTrue(state.settingsSlice.allowConversationAccountSwitch)
    }

    @MainActor
    func testAccountFailoverSectionRendersAt320InLightAndDark() throws {
        #if os(macOS)
        guard let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_ACCOUNT_FAILOVER_DIR"],
              !outDir.isEmpty else {
            return
        }
        try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
        let multiId = ProviderId("provider-multi")
        let singleId = ProviderId("provider-single")
        let directory = ProviderDirectory([
            ProviderEntry(id: multiId, displayName: "Provider Multi", usesLogin: true),
            ProviderEntry(id: singleId, displayName: "Provider Single", usesLogin: true)
        ], isReceived: true)
        let snapshot = AccountFailoverSnapshot(
            accounts: [
                ProviderAccountItem(
                    id: "acc-1",
                    provider: multiId,
                    label: "계정 1",
                    authMode: "subscription_cli",
                    enabled: true,
                    priority: 0,
                    remainingPercent: 64,
                    displayAlias: "업무용",
                    defaultDisplayNumber: 1,
                    verificationState: "verified",
                    providerName: "Provider Multi"
                )
            ],
            allowConversationAccountSwitch: true,
            multiAccountLoginAvailable: true,
            providerCapabilities: [
                multiId: ProviderAccountCapabilities(
                    officialLogin: true,
                    identityVerification: true,
                    isolatedMultiProfile: true,
                    individualLogout: true
                ),
                singleId: .allDisabled
            ],
            providers: directory
        )
        let state = AccountFailoverState(
            snapshot: snapshot,
            selectedNewChatAccounts: [multiId: "acc-1"]
        )
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let root = AccountFailoverSectionView(
                state: state.settingsSlice,
                hostName: "Mac Studio",
                canSwitchConversationAccount: true,
                onSelectConversationAccount: { _ in },
                onRetryLoad: {}
            )
            .padding(AgentFlowSpace.u3)
            .frame(width: 320, alignment: .leading)
            .background(palette.bg)
            .environment(\.colorScheme, scheme)

            let hosting = NSHostingView(rootView: root)
            let fitting = hosting.fittingSize
            let frame = NSRect(x: 0, y: 0, width: 320, height: max(480, fitting.height))
            hosting.frame = frame
            let window = NSWindow(
                contentRect: frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFrontRegardless()
            hosting.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.15))
            guard let rep = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
                window.orderOut(nil)
                XCTFail("Failed to allocate bitmap rep")
                continue
            }
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            window.orderOut(nil)
            let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
            let theme = scheme == .dark ? "dark" : "light"
            try png.write(to: URL(fileURLWithPath: outDir).appendingPathComponent("account-failover-\(theme)-320.png"))
            XCTAssertGreaterThan(png.count, 1000)
        }
        #endif
    }
}
