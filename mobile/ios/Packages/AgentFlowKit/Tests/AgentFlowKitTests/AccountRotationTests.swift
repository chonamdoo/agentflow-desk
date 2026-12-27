@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class AccountRotationTests: XCTestCase {
    private let aurora = ProviderId("aurora")
    private let rotationCapable = ProviderAccountCapabilities(
        officialLogin: true, identityVerification: true, isolatedMultiProfile: true
    )

    private func account(
        _ id: String,
        failure: String? = nil,
        remaining: Int? = 50,
        resetsAt: String? = nil,
        enabled: Bool = true,
        verification: String = "verified",
        isolation: String = "isolated_verified",
        authState: String? = "ready"
    ) -> ProviderAccountItem {
        ProviderAccountItem(
            id: id, provider: aurora, label: id, authMode: "subscription_cli", enabled: enabled, priority: 0,
            remainingPercent: remaining, resetsAt: resetsAt, verificationState: verification,
            isolationStatus: isolation, failureClass: failure, authState: authState
        )
    }

    private func snapshot(
        _ accounts: [ProviderAccountItem],
        policy: ProviderFailoverPolicyData? = nil,
        capabilities: ProviderAccountCapabilities? = nil
    ) -> AccountFailoverSnapshot {
        AccountFailoverSnapshot(
            policies: policy.map { [aurora: $0] } ?? [:],
            accounts: accounts,
            allowConversationAccountSwitch: true,
            providers: testProviders,
            accountCapabilitiesByProvider: [aurora: capabilities ?? rotationCapable]
        )
    }

    private func slice(
        _ accounts: [ProviderAccountItem],
        policy: ProviderFailoverPolicyData? = nil,
        capabilities: ProviderAccountCapabilities? = nil
    ) throws -> ProviderFailoverSlice {
        let slices = AccountFailoverProjection.buildSlices(
            snapshot: snapshot(accounts, policy: policy, capabilities: capabilities)
        )
        return try XCTUnwrap(slices.first { $0.provider == aurora })
    }

    private func load(
        policies: String, capabilities: String = "{}", accounts: String = "[]"
    ) async throws -> AccountFailoverSnapshot {
        let fixture = try await Wave3TestHarness.makeFixture()
        var root = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(testProviderSnapshotJSON.utf8)) as? [String: Any]
        )
        root["settings"] = ["providers": ["accountFailover": try JSONSerialization.jsonObject(with: Data(policies.utf8))]]
        let body = try JSONSerialization.data(withJSONObject: root)
        Wave3StubURLProtocol.install { request, _ in
            switch request.url?.path {
            case "/api/snapshot": return (200, body)
            case "/api/provider-accounts":
                return (200, Data("{\"accounts\":\(accounts),\"accountCapabilitiesByProvider\":\(capabilities)}".utf8))
            case "/api/usage/limits": return (200, Data("{\"windows\":[]}".utf8))
            default: return (404, Data("{}".utf8))
            }
        }
        return try await LiveAccountFailoverRepository(apiClient: fixture.api, profileStore: fixture.store).load()
    }

    func testPolicyDecodesStrictlyForAnyProviderAndNeverPromotesTheLegacySwitch() async throws {
        let loaded = try await load(policies: """
        {
          "aurora": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": 50, "backupAccountIds": ["b"]},
          "future_cli-9": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": 1},
          "claude": {"autoSwitchOnLimit": true},
          "claude-code": {"ownerAutoRotate": true},
          "codex": {"ownerAutoRotate": "true", "proactiveSwitchRemainingPct": "15"},
          "agy": {"ownerAutoRotate": 1, "proactiveSwitchRemainingPct": 51},
          "nova-local": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": 0},
          "p-fraction": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": 15.5},
          "p-bool": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": true},
          "p-null": {"ownerAutoRotate": null, "proactiveSwitchRemainingPct": null},
          "p-broken": "on"
        }
        """)

        let on = Set(loaded.policies.filter(\.value.ownerAutoRotate).keys.map(\.wire))
        XCTAssertEqual(on, ["aurora", "future_cli-9", "nova-local", "p-fraction", "p-bool"])
        let percents = loaded.policies.compactMapValues(\.proactiveSwitchRemainingPct)
        XCTAssertEqual(percents, [aurora: 50, ProviderId("future_cli-9"): 1])
        XCTAssertEqual(loaded.policies[aurora]?.backupAccountIds, ["b"])
    }

    func testRotationCardFollowsOnlyTheServerCapabilityMap() async throws {
        let full = #"{"officialLogin":true,"identityVerification":true,"isolatedMultiProfile":true}"#
        let loaded = try await load(
            policies: #"{"codex":{"ownerAutoRotate":true},"aurora":{"ownerAutoRotate":true}}"#,
            capabilities: """
            {"aurora": \(full), "agy": \(full),
             "codex": {"officialLogin":true,"identityVerification":true,"isolatedMultiProfile":false}}
            """
        )
        let reducer = AccountFailoverReducer()
        let loading = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        let slices = reducer.reduce(
            state: loading, intent: .loaded(loaded, generation: loading.loadGeneration, startEpoch: 0)
        ).state.settingsSlice.slices

        XCTAssertEqual(slices.filter { $0.rotationPolicy != nil }.map(\.provider.wire), ["agy", "aurora"])
        XCTAssertEqual(slices.filter(\.ownerAutoRotate).map(\.provider.wire), ["aurora"])
    }

    func testBillingInactiveCopyFollowsThePolicyAndTheAccountsLeftToRotateTo() throws {
        let stopped = account("a", failure: "billing_inactive")
        let on = ProviderFailoverPolicyData(ownerAutoRotate: true)

        XCTAssertEqual(
            try slice([stopped, account("b")]).billingInactiveDetail(for: stopped), "결제가 멈춰 쓸 수 없어요"
        )
        XCTAssertEqual(
            try slice([stopped, account("b")], policy: on).billingInactiveDetail(for: stopped),
            "자동 전환에서 제외됨 · 남은 계정으로 실행"
        )
        let unrotatable = [
            account("limited", remaining: 0),
            account("unverified", verification: "unverified"),
            account("shared", isolation: "host_shared"),
            account("also-stopped", failure: "billing_inactive"),
        ]
        XCTAssertEqual(
            try slice([stopped] + unrotatable, policy: on).billingInactiveDetail(for: stopped), "자동 전환에서 제외됨"
        )
        let preferred = ProviderFailoverPolicyData(backupAccountIds: ["limited"], ownerAutoRotate: true)
        XCTAssertEqual(
            try slice([stopped, account("b"), unrotatable[0]], policy: preferred).billingInactiveDetail(for: stopped),
            "자동 전환에서 제외됨"
        )
        XCTAssertNil(try slice([stopped, account("b")], policy: on).billingInactiveDetail(for: account("b")))
        XCTAssertNil(AccountRecoveryClassifier.classify(account("a", failure: "billing_inactive", verification: "needs_login")))
    }

    func testDangerBannerShowsWhenNoActiveAccountIsUsable() throws {
        let stopped = account("a", failure: "billing_inactive")
        let limited = account("b", remaining: 0, resetsAt: "2026-12-28T05:00:00Z")
        let now = try XCTUnwrap(HostResourcesFormatter.parseSampledAt("2026-12-28T03:00:00Z"))

        XCTAssertFalse(try slice([stopped, account("b")]).hasNoUsableAccount)
        XCTAssertTrue(try slice([limited]).hasNoUsableAccount)
        for state in ["unverified", "unsupported"] {
            let working = account("c", remaining: nil, verification: state, authState: "unknown")
            XCTAssertFalse(try slice([working]).hasNoUsableAccount, state)
            XCTAssertFalse(try slice([stopped, working]).hasNoUsableAccount, state)
            XCTAssertEqual(try slice([working]).rotatableSiblingCount, 0, state)
        }
        XCTAssertTrue(try slice([account("c", verification: "needs_login")]).hasNoUsableAccount)
        XCTAssertTrue(try slice([account("c", verification: "unverified", authState: "error")]).hasNoUsableAccount)
        XCTAssertFalse(try slice([]).hasNoUsableAccount)
        XCTAssertFalse(try slice([account("off", failure: "billing_inactive", enabled: false)]).hasNoUsableAccount)
        XCTAssertTrue(try slice([limited, account("off", enabled: false)]).hasNoUsableAccount)
        XCTAssertTrue(try slice([stopped]).hasNoUsableAccount)
        XCTAssertTrue(try slice([stopped, account("c", authState: "needs_login")]).hasNoUsableAccount)

        let empty = try slice([stopped, limited])
        XCTAssertTrue(empty.hasNoUsableAccount)
        XCTAssertEqual(empty.earliestReset(after: now), now.addingTimeInterval(7200))
        XCTAssertNil(empty.earliestReset(after: now.addingTimeInterval(7200)))
    }

    func testResetTimeComesFromTheLimitedWindow() async throws {
        func item(weekly: String, limiting: String) -> String {
            """
            {"id":"acc-1","account":{"id":"acc-1","providerKind":"aurora","label":"업무 계정","authMode":"subscription_cli","enabled":true},
             "status":{"accountId":"acc-1","authState":"ready","verificationState":"verified","quotaSnapshot":{
               "status":"limited","limitingResetsAt":\(limiting),
               "windows":[
                 {"provider":"aurora","windowId":"five_hour","label":"5h","status":"ok","usedPercent":20,"resetsAt":"2026-12-28T05:00:00Z"},
                 {"provider":"aurora","windowId":"weekly","label":"weekly","status":"limited","usedPercent":100,"resetsAt":\(weekly)}
               ]}}}
            """
        }
        let weekly = #""2026-12-31T00:00:00Z""#
        for (window, limiting) in [(weekly, "null"), ("null", weekly)] {
            let loaded = try await load(policies: "{}", accounts: "[\(item(weekly: window, limiting: limiting))]")
            let slice = try XCTUnwrap(AccountFailoverProjection.buildSlices(snapshot: loaded).first { $0.provider == aurora })
            let now = try XCTUnwrap(HostResourcesFormatter.parseSampledAt("2026-12-28T03:00:00Z"))
            XCTAssertTrue(slice.hasNoUsableAccount)
            XCTAssertEqual(slice.earliestReset(after: now), HostResourcesFormatter.parseSampledAt("2026-12-31T00:00:00Z"))
        }
    }

    func testStoppedAccountCannotStartANewConversation() {
        let reducer = AccountFailoverReducer()
        func loaded(_ accounts: [ProviderAccountItem], from state: AccountFailoverState) -> AccountFailoverState {
            let loading = reducer.reduce(state: state, intent: .load).state
            return reducer.reduce(
                state: loading, intent: .loaded(snapshot(accounts), generation: loading.loadGeneration, startEpoch: 0)
            ).state
        }
        let healthy = loaded([account("a"), account("b")], from: AccountFailoverState())
        let picked = reducer.reduce(state: healthy, intent: .selectConversationAccount(provider: aurora, accountId: "a")).state
        XCTAssertEqual(picked.settingsSlice.selectedNewChatAccounts, [aurora: "a"])

        let stopped = loaded([account("a", failure: "billing_inactive"), account("b")], from: picked)
        XCTAssertTrue(stopped.settingsSlice.selectedNewChatAccounts.isEmpty)
        let retried = reducer.reduce(state: stopped, intent: .selectConversationAccount(provider: aurora, accountId: "a")).state
        XCTAssertTrue(retried.settingsSlice.selectedNewChatAccounts.isEmpty)
    }

    private func frame(
        reason: String = "usage_limit_reached", scope: String = "session", target: String = "s-1", seq: Int = 1,
        from: String = #"{"provider":"aurora","accountId":"a","accountLabel":"내 계정"}"#,
        to: String = #"{"provider":"aurora","accountId":"b","accountLabel":"회사 계정"}"#,
        resetsAt: String = "null"
    ) -> Data {
        Data("""
        {"type":"events","events":[{"seq":\(seq),"type":"provider.failover","payload":{
          "scope":"\(scope)","reason":"\(reason)","from":\(from),"to":\(to),
          "resetsAt":\(resetsAt),"targetId":"\(target)","projectId":null}}]}
        """.utf8)
    }

    private func line(_ data: Data) throws -> String {
        guard case .failover(_, let event)? = DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: "s-1").first else {
            throw NoFailoverEvent()
        }
        let now = try XCTUnwrap(HostResourcesFormatter.parseSampledAt("2026-12-28T03:00:00Z"))
        let seoul = try XCTUnwrap(TimeZone(identifier: "Asia/Seoul"))
        return FailoverTimelineLine(event, providers: testProviders, now: now, timeZone: seoul).text
    }

    private struct NoFailoverEvent: Error {}

    func testEveryServerReasonReadsAsOneLine() throws {
        let expected = [
            "usage_limit_reached": "내 계정 한도 도달 → 회사 계정으로 이어서 실행",
            "usage_limit_reached_next_turn_reseed": "내 계정 한도 도달 → 회사 계정으로 이어서 실행",
            "proactive_threshold": "내 계정 한도 임박 → 회사 계정으로 이어서 실행",
            "account_unavailable_fallback": "내 계정 사용 불가 → 회사 계정으로 이어서 실행",
            "reseed_target_revalidated": "내 계정 재확인 → 회사 계정으로 이어서 실행",
            "reason_from_the_future": "내 계정 → 회사 계정으로 계정 전환",
        ]
        for (reason, text) in expected {
            XCTAssertEqual(try line(frame(reason: reason)), text, reason)
        }
        XCTAssertEqual(try line(frame(reason: "reason_from_the_future", to: "null")), "내 계정 계정 상태 바뀜")
        XCTAssertEqual(
            try line(frame(reason: "all_exhausted", to: "null", resetsAt: #""2026-12-28T05:30:00Z""#)),
            "내 계정 한도 도달 · 전환할 계정 없음 · 14:30 초기화"
        )
        XCTAssertEqual(
            try line(frame(reason: "all_exhausted", to: "null", resetsAt: #""2026-12-28T15:05:00.250Z""#)),
            "내 계정 한도 도달 · 전환할 계정 없음 · 12월 29일 00:05 초기화"
        )
        XCTAssertEqual(
            try line(frame(reason: "all_exhausted", to: "null", resetsAt: #""soon""#)),
            "내 계정 한도 도달 · 전환할 계정 없음"
        )
    }

    func testLabelFallsBackToIdThenProviderThenAPlainWord() throws {
        XCTAssertEqual(
            try line(frame(
                from: #"{"provider":"aurora","accountId":"acc-1","accountLabel":"  "}"#,
                to: #"{"provider":"aurora","accountId":null,"accountLabel":null}"#
            )),
            "acc-1 한도 도달 → 오로라로 이어서 실행"
        )
        XCTAssertEqual(try line(frame(from: "{}", to: #"{"accountLabel":"서울"}"#)), "계정 한도 도달 → 서울로 이어서 실행")
    }

    func testFailoverIsParsedOnlyForTheOpenSessionAndOnlyOnce() {
        func parse(_ data: Data) -> [DeskSessionEvent] {
            DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: "s-1")
        }
        XCTAssertEqual(parse(frame()).count, 1)
        XCTAssertTrue(parse(frame(target: "s-2")).isEmpty)
        XCTAssertTrue(parse(frame(scope: "bot")).isEmpty)

        var cursor = DeskRealtimeFrameParser.SessionCursor()
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: frame(seq: 7), sessionId: "s-1", cursor: &cursor).count, 1)
        XCTAssertTrue(DeskRealtimeFrameParser.parseSessionEvents(from: frame(seq: 7), sessionId: "s-1", cursor: &cursor).isEmpty)
    }

    func testLimitSheetSaysNothingAboutRotationUntilThePolicyIsKnown() throws {
        let reducer = AccountFailoverReducer()
        let reached = ProviderLimitReachedNotice(
            sessionId: "s-1", projectId: nil, provider: "aurora", model: nil, accountId: "a", accountLabel: nil, resetsAt: nil,
            allBackupsLimited: false, recommendedBackupAccountId: nil, recommendedBackupAccountLabel: nil, message: "", lastPrompt: nil
        )
        let shown = reducer.reduce(state: AccountFailoverState(), intent: .receivedRealtime(.limitReached(reached)))
        XCTAssertEqual(shown.effects.count, 1)
        XCTAssertNil(shown.state.ownerAutoRotate(for: "aurora"))
        let unknown = FailoverNoticeCopy.limitReachedBody(provider: "오로라", resetsAt: nil, ownerAutoRotate: nil)
        XCTAssertFalse(unknown.contains("자동"))

        let policy = ProviderFailoverPolicyData(ownerAutoRotate: true)
        let loaded = reducer.reduce(state: shown.state, intent: .loaded(
            snapshot([account("a")], policy: policy),
            generation: shown.state.loadGeneration, startEpoch: shown.state.policyEpoch
        )).state
        XCTAssertEqual(loaded.activeLimitNotice, reached)
        XCTAssertEqual(loaded.ownerAutoRotate(for: "aurora"), true)
        XCTAssertTrue(reducer.reduce(state: loaded, intent: .receivedRealtime(.limitReached(reached))).effects.isEmpty)
    }

    func testSessionFailoverStaysOutOfTheGlobalToast() {
        let reducer = AccountFailoverReducer()
        func toast(_ data: Data) -> ProviderFailoverNotification? {
            DeskRealtimeFrameParser.parseAccountFailoverEvents(from: data).reduce(AccountFailoverState()) {
                reducer.reduce(state: $0, intent: .receivedRealtime($1)).state
            }.activeFailoverToast
        }
        XCTAssertNil(toast(frame()))
        XCTAssertEqual(toast(frame(scope: "bot", target: "bot-1"))?.targetId, "bot-1")
    }

    @MainActor
    func testNoticeSurvivesOrdinaryUpdatesAndIsClearedWhenItCouldBeStale() throws {
        let event = try XCTUnwrap(DeskRealtimeFrameParser.parseSessionEvents(from: frame(), sessionId: "s-1").first)
        func openedStore() -> ProjectSessionStore {
            let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { _, _ in }
            store.send(.open(sessionId: "s-1", projectName: "desk", cachedSession: nil))
            ProjectSessionView.handleRealtimeEvent(event, store: store)
            return store
        }
        let kept = openedStore()
        XCTAssertNotNil(kept.state.failoverNotice)
        ProjectSessionView.handleRealtimeEvent(.changed(sessionId: "s-1"), store: kept)
        ProjectSessionView.handleRealtimeEvent(.terminal(sessionId: "s-1"), store: kept)
        XCTAssertNotNil(kept.state.failoverNotice)

        for ending in [DeskSessionEvent.resync(sessionId: "s-1"), .disconnected(sessionId: "s-1"), .deleted(sessionId: "s-1")] {
            let store = openedStore()
            ProjectSessionView.handleRealtimeEvent(ending, store: store)
            XCTAssertNil(store.state.failoverNotice, "\(ending)")
        }
        for intent in [ProjectSessionIntent.open(sessionId: "s-2", projectName: "desk", cachedSession: nil), .resetForConnectionChange] {
            let store = openedStore()
            store.send(intent)
            XCTAssertNil(store.state.failoverNotice, "\(intent)")
            ProjectSessionView.handleRealtimeEvent(event, store: store)
            XCTAssertNil(store.state.failoverNotice, "늦게 온 다른 대화의 이벤트: \(intent)")
        }
        let deleted = openedStore()
        ProjectSessionView.handleRealtimeEvent(.deleted(sessionId: "s-1"), store: deleted)
        ProjectSessionView.handleRealtimeEvent(event, store: deleted)
        XCTAssertNil(deleted.state.failoverNotice)
    }

    @MainActor
    func testArchivedOrUnavailableConversationKeepsNoNotice() throws {
        let event = try XCTUnwrap(DeskRealtimeFrameParser.parseSessionEvents(from: frame(), sessionId: "s-1").first)
        let archivedFrame = Data(#"{"type":"events","events":[{"seq":2,"type":"session.archived","payload":{"sessionId":"s-1"}}]}"#.utf8)
        let archivedEvents = DeskRealtimeFrameParser.parseSessionEvents(from: archivedFrame, sessionId: "s-1")
        XCTAssertEqual(archivedEvents, [.resync(sessionId: "s-1")])
        func openedStore() -> ProjectSessionStore {
            let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { _, _ in }
            store.send(.open(sessionId: "s-1", projectName: "desk", cachedSession: nil))
            ProjectSessionView.handleRealtimeEvent(event, store: store)
            XCTAssertNotNil(store.state.failoverNotice)
            return store
        }
        let archivedSession = ProjectSessionSummary(
            id: "s-1", projectId: "p-1", title: "대화", status: "archived", updatedAt: Date()
        )

        let archivedLive = openedStore()
        archivedEvents.forEach { ProjectSessionView.handleRealtimeEvent($0, store: archivedLive) }
        XCTAssertNil(archivedLive.state.failoverNotice)

        let archived = openedStore()
        archived.send(.loaded(
            ProjectSessionDetail(session: archivedSession, messages: []), generation: archived.state.loadGeneration
        ))
        let unavailable = openedStore()
        unavailable.send(.loadUnavailable(
            statusCode: 404, code: "not_found", message: "", generation: unavailable.state.loadGeneration
        ))
        for store in [archived, unavailable] {
            XCTAssertNil(store.state.failoverNotice)
            ProjectSessionView.handleRealtimeEvent(event, store: store)
            XCTAssertNil(store.state.failoverNotice)
        }
    }

    func testNoticeIsAnchoredBeforeQueuedUserMessages() throws {
        guard case .failover(_, let event)? = DeskRealtimeFrameParser.parseSessionEvents(from: frame(), sessionId: "s-1").first else {
            throw NoFailoverEvent()
        }
        func message(_ id: String, _ role: BotChatRole, _ state: SessionMessageTurnState = .sent) -> ProjectSessionMessage {
            ProjectSessionMessage(id: id, role: role, content: id, createdAt: Date(timeIntervalSince1970: 0), turnState: state)
        }
        let sent = [message("u-1", .user), message("a-1", .assistant)]
        for (messages, anchor) in [
            (sent, "a-1"), (sent + [message("q-1", .user, .queued), message("q-2", .user, .queued)], "a-1"),
            ([message("q-1", .user, .queued)], nil),
        ] as [([ProjectSessionMessage], String?)] {
            var state = ProjectSessionState(sessionId: "s-1")
            state.messages = messages
            let next = ProjectSessionReducer().reduce(state: state, intent: .realtimeFailover(sessionId: "s-1", event: event)).state
            XCTAssertEqual(next.failoverNotice, SessionFailoverNotice(event: event, anchorMessageId: anchor))
        }
    }

    #if os(macOS)
    @MainActor
    func testPhoneShowsTheRotationPolicyWithoutAControlToChangeIt() throws {
        let stopped = account("stopped", failure: "billing_inactive")
        let policy = ProviderFailoverPolicyData(ownerAutoRotate: true, proactiveSwitchRemainingPct: 15)
        func screen(_ accounts: [ProviderAccountItem], _ policy: ProviderFailoverPolicyData?) throws -> RenderedScreen {
            RenderedScreen(
                AccountFailoverSectionView(
                    state: AccountFailoverSettingsSlice(slices: [try slice(accounts, policy: policy)]),
                    onRetryLoad: {}
                ),
                width: 320
            )
        }
        let on = try screen([stopped, account("b")], policy)
        defer { on.close() }
        XCTAssertTrue(on.shows("켜짐"))
        XCTAssertTrue(on.shows("잔여 15%"))
        XCTAssertTrue(on.shows("이어 쓸 계정"))
        XCTAssertTrue(on.shows("결제 중단"))
        XCTAssertTrue(on.shows("휴대폰에서 시작한 일은 자동으로 전환하지 않아요"))
        XCTAssertNil(on.element("accounts-none-usable-aurora"))
        let row = try XCTUnwrap(on.element("owner-auto-rotate-status-aurora") as AnyObject?)
        XCTAssertNotEqual(row.accessibilityRole?(), .checkBox)
        XCTAssertNotEqual(row.accessibilityRole?(), .button)

        let off = try screen([stopped], nil)
        defer { off.close() }
        XCTAssertTrue(off.shows("꺼짐"))
        XCTAssertFalse(off.shows("미리 바꾸기"))
        XCTAssertFalse(off.shows("이어 쓸 계정"))
        XCTAssertTrue(off.shows("쓸 수 있는 오로라 계정이 없어요"))
    }
    #endif
}
