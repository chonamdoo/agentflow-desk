@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class EvaluatedCards: @unchecked Sendable {
    private let lock = NSLock()
    private var keys: Set<String> = []

    func record(_ key: String) { lock.withLock { _ = keys.insert(key) } }
    var all: Set<String> { lock.withLock { keys } }
}

final class AnyProviderTests: XCTestCase {
    private func serve(accounts: String = "[]", windows: String = "[]", summary: String = "[]") {
        Wave3StubURLProtocol.install { request, _ in
            switch request.url?.path {
            case "/api/snapshot": return (200, Data(testProviderSnapshotJSON.utf8))
            case "/api/provider-accounts": return (200, Data("{\"accounts\":\(accounts)}".utf8))
            case "/api/usage/limits": return (200, Data("{\"windows\":\(windows)}".utf8))
            case "/api/updates": return (200, Data("{\"cliUpdateSummary\":\(summary)}".utf8))
            default: return (404, Data("{}".utf8))
            }
        }
    }

    private func account(_ id: String, _ kind: String) -> String {
        "{\"id\":\"\(id)\",\"account\":{\"id\":\"\(id)\",\"providerKind\":\"\(kind)\",\"label\":\"\(id)\",\"authMode\":\"subscription_cli\",\"enabled\":true},\"status\":{\"verificationState\":\"verified\"}}"
    }

    func testEveryAccountIsKeptWithTheServerNameAndItsOwnLimit() async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        serve(
            accounts: "[\(account("c1", "claude-code")),\(account("a1", "aurora-cli")),\(account("o1", "ollama")),\(account("blank", " "))]",
            windows: """
            [{"provider":"aurora","accountId":"a1","windowId":"5h","label":"5h","status":"ok","usedPercent":40},
             {"provider":"claude","accountId":"a1","windowId":"7d","label":"7d","status":"ok","usedPercent":90}]
            """
        )

        let loaded = try await LiveAccountFailoverRepository(apiClient: fixture.api, profileStore: fixture.store).load()

        XCTAssertEqual(loaded.accounts.map(\.provider.wire), ["claude", "aurora", "ollama"])
        XCTAssertEqual(loaded.accounts.map(\.providerName), ["Claude", "오로라", "ollama"])
        XCTAssertNil(loaded.accounts.first?.remainingPercent)
        XCTAssertEqual(loaded.accounts.dropFirst().first?.remainingPercent, 60)
        XCTAssertEqual(loaded.accounts.dropFirst().first?.quotaWindows.count, 1)

        let slices = AccountFailoverProjection.buildSlices(snapshot: loaded)
        XCTAssertEqual(slices.map(\.providerName), ["Claude", "Codex", "Antigravity", "오로라", "노바 로컬", "ollama"])
        XCTAssertEqual(slices.filter { !$0.usesLogin }.map(\.providerName), ["노바 로컬"])
        XCTAssertEqual(loaded.providers.name(for: nil as String?), "정해지지 않음")
    }

    func testProviderIdCaseDoesNotSplitAccountsOrDropLimits() async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        serve(
            accounts: "[\(account("o1", "Ollama")),\(account("o2", "ollama"))]",
            windows: """
            [{"provider":"ollama","accountId":"o1","windowId":"5h","label":"5h","status":"ok","usedPercent":30}]
            """
        )

        let loaded = try await LiveAccountFailoverRepository(apiClient: fixture.api, profileStore: fixture.store).load()
        let slices = AccountFailoverProjection.buildSlices(snapshot: loaded)
            .filter { $0.providerName.lowercased() == "ollama" }

        XCTAssertEqual(loaded.accounts.map(\.provider.wire), ["Ollama", "ollama"])
        XCTAssertEqual(loaded.accounts.first?.remainingPercent, 70)
        XCTAssertEqual(slices.count, 1)
        XCTAssertEqual(slices.first?.availableAccounts.map(\.id), ["o1", "o2"])
    }

    #if os(macOS)
    @MainActor
    func testAccountListShowsNewProvidersAndTheOneWithoutLogin() {
        var state = AccountFailoverState()
        state = AccountFailoverReducer().reduce(state: state, intent: .load).state
        state = AccountFailoverReducer().reduce(
            state: state,
            intent: .loaded(
                AccountFailoverSnapshot(providers: testProviders),
                generation: state.loadGeneration,
                startEpoch: 0
            )
        ).state
        XCTAssertFalse(state.settingsSlice.isProviderListMissing)

        let cards = EvaluatedCards()
        let store = AccountFailoverStore(initialState: state, reducer: AccountFailoverReducer()) { _, _ in }
        let host = NSHostingView(
            rootView: AccountFailoverSettingsContainer(store: store)
                .environment(\.accountFailoverBodyObserver, AccountFailoverBodyObserver { cards.record($0) })
                .frame(width: 360, height: 1600)
        )
        host.frame = CGRect(x: 0, y: 0, width: 360, height: 1600)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
        host.layoutSubtreeIfNeeded()

        XCTAssertTrue(cards.all.contains("provider:aurora"))
        XCTAssertTrue(cards.all.contains("provider:nova-local"))
    }
    #endif

    func testAccountListSaysWhenTheProviderListIsMissing() {
        let reducer = AccountFailoverReducer()
        let loading = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        XCTAssertFalse(loading.settingsSlice.isProviderListMissing)

        let loaded = reducer.reduce(
            state: loading,
            intent: .loaded(AccountFailoverSnapshot(), generation: loading.loadGeneration, startEpoch: 0)
        ).state

        XCTAssertTrue(loaded.settingsSlice.isProviderListMissing)
        XCTAssertTrue(loaded.settingsSlice.slices.isEmpty)
    }

    func testNewChatUsesTheAccountPickedForANewProvider() {
        let reducer = AccountFailoverReducer()
        let picked = ProviderAccountItem(
            id: "a1", provider: ProviderId("aurora"), label: "계정 1", authMode: "subscription_cli",
            enabled: true, priority: 0, verificationState: "verified"
        )
        let loading = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        let loaded = reducer.reduce(
            state: loading,
            intent: .loaded(
                AccountFailoverSnapshot(accounts: [picked], allowConversationAccountSwitch: true, providers: testProviders),
                generation: loading.loadGeneration,
                startEpoch: 0
            )
        ).state
        let selected = reducer.reduce(
            state: loaded,
            intent: .selectConversationAccount(provider: ProviderId("aurora"), accountId: "a1")
        ).state.settingsSlice.selectedNewChatAccounts

        XCTAssertEqual(
            NewChatAccountOverride.resolve(defaultProvider: "aurora-cli", selected: selected, providers: testProviders),
            NewChatAccountOverride(provider: "aurora-cli", accountId: "a1")
        )
        XCTAssertEqual(
            NewChatAccountOverride.resolve(defaultProvider: nil, selected: selected, providers: testProviders),
            NewChatAccountOverride(provider: "aurora", accountId: "a1")
        )
        XCTAssertEqual(
            NewChatAccountOverride.resolve(defaultProvider: "nova-local", selected: selected, providers: testProviders),
            NewChatAccountOverride()
        )
    }

    func testCliRowsUseTheServerProviderNames() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        serve(summary: """
        [{"provider":"claude","currentVersion":"1.0.0","displayState":"unavailable"},
         {"provider":"aurora-cli","currentVersion":"3.2.1","displayState":"unavailable"},
         {"provider":"ollama","currentVersion":"0.9.0","displayState":"unavailable"}]
        """)
        let client = WorkspaceClient(api: fixture.api, profiles: fixture.store, host: fixture.host)

        let providers = try await client.providerDirectory()
        let result = await client.cachedCliUpdateSummary(providers: providers)

        XCTAssertEqual(providers, testProviders)
        guard case .available(let items) = result else { return XCTFail("\(result)") }
        XCTAssertEqual(items.map(\.provider), ["claude", "aurora-cli", "ollama", "codex", "agy", "nova-local"])
        XCTAssertEqual(
            items.map(\.displayName),
            ["Claude CLI", "오로라 CLI", "ollama CLI", "Codex CLI", "Antigravity CLI", "노바 로컬 CLI"]
        )
        let missing: String? = ProviderCliUpdateCopy.missingFromHostKo
        XCTAssertEqual(items.map(\.loadError), [nil, nil, nil, missing, missing, missing])
    }

    func testEmptyCliSummaryStillListsProvidersAndOnlyAMissingSummaryMeansUnsupported() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        let client = WorkspaceClient(api: fixture.api, profiles: fixture.store, host: fixture.host)

        serve(summary: "[]")
        let empty = await client.cachedCliUpdateSummary(providers: testProviders)
        let emptyWithoutList = await client.cachedCliUpdateSummary()
        serve(summary: "null")
        let absent = await client.cachedCliUpdateSummary(providers: testProviders)

        guard case .available(let items) = empty else { return XCTFail("\(empty)") }
        XCTAssertEqual(items.map(\.provider), testProviders.entries.map(\.id.wire))
        XCTAssertEqual(Set(items.map(\.loadError)), [ProviderCliUpdateCopy.missingFromHostKo])
        XCTAssertEqual(emptyWithoutList, .available([]))
        XCTAssertEqual(absent, .unsupportedCheckOnHost)
    }

    func testReviewSettingsAddTheNewProvider() {
        let status = ReviewStatus(
            projectId: "p1",
            units: [ReviewUnit(provider: "aurora", usable: true, accountIds: ["a1"])]
        )

        let draft = ReviewPolicyLogic.draft(from: status, providers: testProviders)

        XCTAssertEqual(draft.slots.map(\.primary.provider), ["aurora"])
        XCTAssertEqual(testProviders.name(for: draft.slots.first?.primary.provider), "오로라")
        XCTAssertEqual(ReviewPolicyLogic.addReviewerSlot(to: draft, status: status, accounts: [], providers: testProviders).slots.count, 2)
    }

    func testReviewSettingsCannotAddAReviewerWithoutServerProviders() {
        let status = ReviewStatus(projectId: "p1", supportsPolicyConfig: true, stackConflict: true)

        let draft = ReviewPolicyLogic.draft(from: status, providers: ProviderDirectory())

        XCTAssertTrue(draft.slots.isEmpty)
        XCTAssertEqual(ReviewPolicyLogic.addReviewerSlot(to: draft, status: status, accounts: [], providers: ProviderDirectory()), draft)
        XCTAssertFalse(
            ReviewPolicyLogic.canSaveDraft(
                status: status, draft: draft, baseline: draft, canEditWorkspace: true, isSaving: false, providers: ProviderDirectory()
            )
        )
    }
}
