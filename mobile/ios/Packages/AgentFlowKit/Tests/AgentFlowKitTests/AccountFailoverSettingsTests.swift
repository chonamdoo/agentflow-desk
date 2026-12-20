import AgentFlowData
import AgentFlowDomain
import Foundation
import Security
import XCTest

final class AccountFailoverSettingsTests: XCTestCase {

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
            displayAlias: "노을",
            defaultDisplayNumber: 2,
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            failureClass: nil,
            lastCheckedAt: "2026-12-20T05:00:00Z"
        )
        XCTAssertEqual(aliased.displayLabel, "노을")
        XCTAssertTrue(aliased.isVerified)
        XCTAssertNil(AccountRecoveryClassifier.classify(aliased))

        let fallbackNumber = ProviderAccountItem(
            id: "cx3",
            provider: .codex,
            label: "",
            authMode: "subscription_cli",
            enabled: true,
            priority: 2,
            defaultDisplayNumber: 3,
            verificationState: "unverified"
        )
        XCTAssertEqual(fallbackNumber.displayLabel, "계정 3")
        XCTAssertFalse(fallbackNumber.isVerified)
        XCTAssertEqual(AccountRecoveryClassifier.classify(fallbackNumber)?.title, "계정 미확인")

        let expired = ProviderAccountItem(
            id: "cl2",
            provider: .claude,
            label: "계정 2",
            authMode: "subscription_cli",
            enabled: true,
            priority: 1,
            verificationState: "needs_login",
            failureClass: "cli_auth_expired"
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

    func testReducerKeepsAutoSwitchDisabledAndPropagatesMobileSwitchSetting() {
        let reducer = AccountFailoverReducer()
        let acct1 = ProviderAccountItem(id: "cx1", provider: .codex, label: "계정 1", authMode: "subscription_cli", enabled: true, priority: 0, defaultDisplayNumber: 1, verificationState: "verified")
        let acct2 = ProviderAccountItem(id: "cx2", provider: .codex, label: "계정 2", authMode: "subscription_cli", enabled: true, priority: 1, displayAlias: "새벽", defaultDisplayNumber: 2, verificationState: "verified")
        let acct3 = ProviderAccountItem(id: "cx3", provider: .codex, label: "계정 3", authMode: "subscription_cli", enabled: true, priority: 2, defaultDisplayNumber: 3, verificationState: "verified")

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

        let noOpPatch = reducer.reduce(state: loaded, intent: .setAutoSwitch(provider: .codex, enabled: true))
        XCTAssertTrue(noOpPatch.effects.isEmpty)
        XCTAssertEqual(noOpPatch.state.settingsSlice.slices.first { $0.provider == .codex }?.autoSwitchOnLimit, false)
    }

    func testKeychainStorePreservesExistingTokenOnWriteErrorAndDistinguishesLockedRead() throws {
        let store = InMemoryTokenStore()
        try store.saveToken("original-token", forKey: "host-1")
        XCTAssertEqual(store.loadTokenResult(forKey: "host-1"), .found("original-token"))

        store.simulatedWriteError = errSecInteractionNotAllowed
        XCTAssertThrowsError(try store.saveToken("replacement-token", forKey: "host-1"))
        store.simulatedWriteError = nil
        XCTAssertEqual(store.loadTokenResult(forKey: "host-1"), .found("original-token"))

        store.simulatedReadError = errSecInteractionNotAllowed
        XCTAssertEqual(
            store.loadTokenResult(forKey: "host-1"),
            .lockedOrUnavailable(errSecInteractionNotAllowed)
        )
        store.simulatedReadError = nil
        XCTAssertEqual(store.loadTokenResult(forKey: "host-1"), .found("original-token"))
        XCTAssertEqual(store.loadTokenResult(forKey: "missing"), .notFound)
    }
}
