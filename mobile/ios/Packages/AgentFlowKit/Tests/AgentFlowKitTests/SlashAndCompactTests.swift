import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

private func json(_ text: String) -> Data { Data(text.utf8) }

final class OptionalReadAuthPropagationTests: XCTestCase {
    private let reviewSnapshot = """
    {"capabilities":{"schema":1,"items":{"\(ReviewConfigContract.capabilityId)":{"state":"available"}}},"projects":[]}
    """

    private func assertUnauthorized(
        failing failedPath: String,
        _ load: (AgentFlowAPIClient, RemoteProfileStore) async throws -> Void
    ) async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        let snapshot = reviewSnapshot
        for status in [500, 401] {
            Wave3StubURLProtocol.install { request, _ in
                switch request.url?.path {
                case failedPath: (status, json("{}"))
                case "/api/snapshot": (200, json(snapshot))
                default: (200, json(#"{"accounts":[],"windows":[],"connectors":[],"requests":[],"actions":[]}"#))
                }
            }
            do {
                try await load(fixture.api, fixture.store)
                XCTAssertEqual(status, 500, "\(failedPath) swallowed 401")
            } catch DomainError.unauthorized {
                XCTAssertEqual(status, 401, failedPath)
            }
            XCTAssertTrue(Wave3StubURLProtocol.requests.contains { $0.path == failedPath }, failedPath)
        }
    }

    func testAccountLimitsReadPropagatesUnauthorized() async throws {
        try await assertUnauthorized(failing: "/api/usage/limits") { api, store in
            _ = try await LiveAccountFailoverRepository(apiClient: api, profileStore: store).load()
        }
    }

    func testReviewAccountAndLimitReadsPropagateUnauthorized() async throws {
        for path in ["/api/provider-accounts", "/api/usage/limits"] {
            try await assertUnauthorized(failing: path) { api, store in
                _ = try await LiveReviewConfigClient(api: api, profileStore: store).loadWorkspaceContext()
            }
        }
    }

    func testPersonalConnectorReadPropagatesUnauthorized() async throws {
        try await assertUnauthorized(failing: "/api/connectors") { api, store in
            _ = try await LivePersonalDeviceClient(api: api, profileStore: store).fetchOverview(webSessionId: nil)
        }
    }

    func testCancelledReadThrowsCancellationInsteadOfReturningNothing() async {
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await OptionalRead.value { () async throws -> Int in
                throw DomainError.transportFailure(.other, "cancelled")
            }
        }
        do {
            _ = try await task.value
            XCTFail("cancelled read returned a value")
        } catch {
            XCTAssertTrue(error is CancellationError, "\(error)")
        }
        XCTAssertTrue(OptionalRead.isFatal(CancellationError()))
        XCTAssertTrue(OptionalRead.isFatal(DomainError.serverRefused(code: "token_revoked", message: "")))
        XCTAssertFalse(OptionalRead.isFatal(DomainError.serverRefused(code: "mobile_readonly", message: "")))
        XCTAssertTrue(OptionalRead.isFatal(DomainError.serverRefused(code: " Session_Expired\n", message: "")))
    }

    @MainActor
    func testCancelledAccountLoadStopsTheSpinnerUnlessANewerLoadReplacedIt() async throws {
        let store = AppStores.makeAccountFailoverStore(accountFailoverRepo: CancellingFailoverRepo())
        store.send(.load)
        XCTAssertTrue(store.state.isLoading)
        for _ in 0..<400 where store.state.isLoading {
            try await Task.sleep(nanoseconds: 5_000_000)
        }
        XCTAssertFalse(store.state.isLoading)
        XCTAssertNil(store.state.errorMessage)

        let reducer = AccountFailoverReducer()
        let first = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        let second = reducer.reduce(state: first, intent: .load).state
        XCTAssertTrue(reducer.reduce(state: second, intent: .loadCancelled(generation: first.loadGeneration)).state.isLoading)
    }
}

final class SlashDirectoryTests: XCTestCase {
    private typealias Query = ComposerDirectoryQuery

    private func rows(_ text: String) throws -> [SlashDirectoryWireEntry] {
        try JSONDecoder().decode([SlashDirectoryWireEntry].self, from: json(text))
    }

    func testNameRulesMatchTheServer() {
        let segment = String(repeating: "a", count: 64)
        for name in ["review", "ops:project-check", "a_b-C9", segment, segment + ":" + String(repeating: "b", count: 63)] {
            XCTAssertTrue(SlashDirectoryCompat.isSafeCommandName(name), name)
        }
        let refused = [
            "compact", "Restore", "btw", "side", "side-chat", "skill", "dry-run", "compact:now",
            "", "ops:", ":ops", "a::b", "a b", "a/b", "검토", "a.b", segment + "a", segment + ":" + segment
        ]
        for name in refused {
            XCTAssertFalse(SlashDirectoryCompat.isSafeCommandName(name), name)
        }
        for name in ["review", "compact", "side", "A_b-9", segment] {
            XCTAssertTrue(SlashDirectoryCompat.isSafeSkillSlug(name), name)
        }
        for name in ["", "ops:project-check", "a b", "a.b", segment + "a"] {
            XCTAssertFalse(SlashDirectoryCompat.isSafeSkillSlug(name), name)
        }
    }

    func testIsolationSwitchPassesServerRowsThrough() throws {
        let wire = try rows(#"[{"name":"a.b","kind":"skill"},{"name":"compact","kind":"command","provider":"other-model"}]"#)
        XCTAssertEqual(SlashDirectoryCompat.entries(from: wire, provider: "next-model", isolated: false), [])
        XCTAssertEqual(SlashDirectoryCompat.entries(from: wire, provider: "next-model", isolated: true), [
            ComposerDirectoryEntry(name: "a.b", kind: .skill),
            ComposerDirectoryEntry(name: "compact", kind: .command)
        ])
    }

    func testSkillPrefixIgnoresCaseAndTheSlugKeepsIt() {
        XCTAssertEqual(Query.active(in: "/Skill:Re", choosingSkill: false), .skill("Re"))
        XCTAssertEqual(Query.skill("Re").inserting("Review", in: "/SKILL:Re", kind: .skill), "/skill:Review ")
        XCTAssertEqual(Query.skill("").inserting("Skill:Review", in: "/", kind: .skill), "/skill:Review ")
    }

    @MainActor
    func testProviderSwitchWithoutAnOverrideDropsThePreviousList() throws {
        let providers = ProviderDirectory([
            ProviderEntry(id: ProviderId("first"), displayName: "First", aliases: ["first-cli"]),
            ProviderEntry(id: ProviderId("future"), displayName: "Future", aliases: ["future-cli"])
        ])
        let host = RemoteHostProfile(id: "h", label: "h", baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: .standard)
        let scope = ComposerDirectorySuggestions.CacheScope(profile: host, generation: 1)
        func request(current: String) -> ComposerDirectorySuggestions.Request {
            .init(
                target: .session("s"), profile: host, generation: 1, skills: true,
                provider: UnifiedChatComposer.slashProvider(
                    target: .session("s"), selected: nil, explicit: nil, current: current, providers: providers
                ),
                activeProvider: UnifiedChatComposer.activeProvider(
                    selected: nil, explicit: nil, current: current, providers: providers
                ),
                retry: 0
            )
        }
        XCTAssertEqual(request(current: "first-cli"), request(current: "first"))
        XCTAssertNotEqual(request(current: "first"), request(current: "future"))
        var state = ComposerDirectorySuggestions.DirectoryState()
        XCTAssertTrue(state.begin(request(current: "first"), scope: scope))
        state.finish([ComposerDirectoryEntry(name: "old", kind: .skill)], for: request(current: "first"))
        XCTAssertTrue(state.begin(request(current: "future"), scope: scope))
        XCTAssertTrue(state.entries.isEmpty)
        XCTAssertNil(state.loaded)
    }

    func testResponseKeepsKindsAndDropsOtherProvidersFromAnOlderServer() throws {
        let wire = try rows(#"""
        [{"name":"skill:review","kind":"skill"},{"name":"ops:project-check","kind":"command","provider":"next-model"},
         {"name":"only-other","kind":"skill","provider":"other-model"},{"name":"compact","kind":"command"},
         {"name":"later","kind":"unknown"},{"name":"review","kind":"skill"}]
        """#)
        XCTAssertEqual(SlashDirectoryCompat.entries(from: wire, provider: "Next-Model"), [
            ComposerDirectoryEntry(name: "review", kind: .skill),
            ComposerDirectoryEntry(name: "ops:project-check", kind: .command)
        ])
        XCTAssertEqual(SlashDirectoryCompat.entries(from: wire, provider: nil).map(\.name), ["review", "ops:project-check", "only-other"])
    }

    func testPrefixFilterAndInsertionFollowTheEntryKind() {
        let load = ComposerDirectoryEntry(name: "load", kind: .skill)
        let lint = ComposerDirectoryEntry(name: "lint", kind: .command)
        let small = ComposerDirectoryEntry(name: "small", kind: .skill)
        XCTAssertEqual(Query.active(in: "/l", choosingSkill: false), .command("l"))
        XCTAssertEqual(Query.active(in: "/skill:l", choosingSkill: false), .skill("l"))
        XCTAssertEqual([load, lint, small].filter(Query.command("l").matches), [load, lint])
        XCTAssertEqual([load, lint, small].filter(Query.skill("l").matches), [load])
        XCTAssertEqual(Query.command("l").inserting("load", in: "/l", kind: .skill), "/skill:load ")
        XCTAssertEqual(Query.command("o").inserting("ops:project-check", in: "/o", kind: .command), "/ops:project-check ")
    }

    func testSessionOverrideIsSentOnlyForAnotherProvider() {
        let providers = ProviderDirectory([
            ProviderEntry(id: ProviderId("first"), displayName: "First", aliases: ["first-cli"]),
            ProviderEntry(id: ProviderId("future"), displayName: "Future", aliases: ["future-cli"])
        ])
        func provider(_ target: WorkspaceClient.ComposerDestination, _ selected: String?, _ current: String?) -> String? {
            UnifiedChatComposer.slashProvider(target: target, selected: selected, explicit: nil, current: current, providers: providers)
        }
        XCTAssertNil(provider(.session("s"), "first-cli", "first"))
        XCTAssertNil(provider(.session("s"), nil, "first"))
        XCTAssertEqual(provider(.session("s"), "future-cli", "first"), "future")
        XCTAssertEqual(provider(.home, nil, "first-cli"), "first")
        XCTAssertNil(provider(.project("p"), nil, nil))
    }

    @MainActor
    func testLateAnswerForThePreviousProviderDoesNotReplaceTheNewList() throws {
        let host = RemoteHostProfile(id: "h", label: "h", baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: .standard)
        let scope = ComposerDirectorySuggestions.CacheScope(profile: host, generation: 1)
        func request(_ provider: String) -> ComposerDirectorySuggestions.Request {
            .init(target: .session("s"), profile: host, generation: 1, skills: true, provider: provider, retry: 0)
        }
        let old = [ComposerDirectoryEntry(name: "old", kind: .skill)]
        var state = ComposerDirectorySuggestions.DirectoryState()
        XCTAssertTrue(state.begin(request("first"), scope: scope))
        XCTAssertTrue(state.begin(request("future"), scope: scope))
        state.finish(old, for: request("first"))
        XCTAssertTrue(state.entries.isEmpty)
        XCTAssertNil(state.loaded)
        XCTAssertTrue(state.begin(request("first"), scope: scope))
        XCTAssertEqual(state.entries, old)
    }

    func testAllThreeDestinationsSendTheProviderQuery() async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        Wave3StubURLProtocol.install { _, _ in (200, json(#"[{"name":"review","kind":"skill"}]"#)) }
        let workspace = WorkspaceClient(api: fixture.api, profiles: fixture.store, host: fixture.host)
        for target in [WorkspaceClient.ComposerDestination.home, .project("p1"), .session("s1")] {
            let entries = try await workspace.composerEntries(for: target, slash: true, provider: "future")
            XCTAssertEqual(entries, [ComposerDirectoryEntry(name: "review", kind: .skill)])
        }
        XCTAssertEqual(Wave3StubURLProtocol.requests.map(\.path), ["/api/commands", "/api/projects/p1/commands", "/api/sessions/s1/commands"])
        XCTAssertEqual(Wave3StubURLProtocol.requests.map(\.query), Array(repeating: "provider=future", count: 3))
    }
}

final class SessionCompactTests: XCTestCase {
    private func state(_ text: String) -> ProjectSessionState {
        var state = ProjectSessionState()
        state.sessionId = "s1"
        state.composerText = text
        return state
    }

    private func send(_ state: ProjectSessionState) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        ProjectSessionReducer().reduce(state: state, intent: .sendMessage)
    }

    func testCommandParsingAndByteLimit() {
        XCTAssertNil(SessionCompactCommand("/compaction"))
        XCTAssertNil(SessionCompactCommand("please /compact"))
        XCTAssertNotNil(SessionCompactCommand(" /Compact "))
        XCTAssertNil(SessionCompactCommand("/compact")?.focus)
        XCTAssertEqual(SessionCompactCommand("/compact\n결정만  남겨")?.focus, "결정만  남겨")
        XCTAssertEqual(SessionCompactCommand("/compact " + String(repeating: "a", count: 512))?.exceedsFocusLimit, false)
        XCTAssertEqual(SessionCompactCommand("/compact " + String(repeating: "가", count: 171))?.exceedsFocusLimit, true)
    }

    func testByteLimitCountsLikeTheServerSanitizer() {
        func exceeds(_ focus: String) -> Bool? { SessionCompactCommand("/compact " + focus)?.exceedsFocusLimit }
        let most = String(repeating: "a", count: 510)
        XCTAssertEqual(exceeds(most + "   \u{0}  b"), false)
        XCTAssertEqual(exceeds(most + "a a"), true)
        XCTAssertEqual(exceeds(most + "aa" + String(repeating: "\u{200D}", count: 10)), false)
        XCTAssertEqual(exceeds(most + "a\u{200D}\u{2028}b"), true)
        XCTAssertEqual(exceeds(most + " \u{301}"), true)
    }

    func testOpeningAnotherChatForgetsTheCompactNotice() {
        var compacted = state("")
        compacted.compactedSessionId = "s1"
        let opened = ProjectSessionReducer().reduce(
            state: compacted, intent: .open(sessionId: "s2", projectName: "p", cachedSession: nil)
        )
        XCTAssertNil(opened.state.compactedSessionId)
    }

    func testCompactionDoneAnchorTracksRequestSessionAndClearsAfterNewReplyOnReturn() {
        let reducer = ProjectSessionReducer()
        let msg = { (id: String, role: BotChatRole, turnState: SessionMessageTurnState) in
            ProjectSessionMessage(id: id, role: role, content: id, turnState: turnState)
        }
        let detail = { (sessionId: String, messages: [ProjectSessionMessage]) in
            ProjectSessionDetail(
                session: ProjectSessionSummary(id: sessionId, projectId: "p", title: sessionId, status: "idle"),
                messages: messages
            )
        }
        let completeWhileViewingOther = { (start: ProjectSessionState) -> ProjectSessionState in
            let started = reducer.reduce(state: start, intent: .sendMessage)
            let switched = reducer.reduce(state: started.state, intent: .open(sessionId: "s2", projectName: "p", cachedSession: nil))
            let s2Loaded = reducer.reduce(
                state: switched.state,
                intent: .loaded(detail("s2", [msg("s2-m1", .assistant, .sent)]), generation: switched.state.loadGeneration)
            )
            let stale = reducer.reduce(state: s2Loaded.state, intent: .compactSucceeded(sessionId: "s1", sendToken: 99))
            XCTAssertEqual(stale.state.compactionStatusBySessionId["s1"]?.phase, .busy(sendToken: 1))
            let done = reducer.reduce(state: s2Loaded.state, intent: .compactSucceeded(sessionId: "s1", sendToken: 1))
            XCTAssertEqual(done.state.compactionStatusBySessionId["s1"]?.phase, .done)
            XCTAssertNil(done.state.compactionStatusBySessionId["s2"])
            XCTAssertNil(done.state.compactedSessionId)
            XCTAssertTrue(done.effects.isEmpty)
            return done.state
        }
        let loadS1 = { (current: ProjectSessionState, messages: [ProjectSessionMessage]) -> ProjectSessionState in
            let opened = reducer.reduce(state: current, intent: .open(sessionId: "s1", projectName: "p", cachedSession: nil))
            return reducer.reduce(
                state: opened.state,
                intent: .loaded(detail("s1", messages), generation: opened.state.loadGeneration)
            ).state
        }

        let s1Messages = [msg("s1-m1", .user, .sent), msg("s1-m2", .assistant, .sent)]
        var initial = state("/compact")
        initial.messages = s1Messages + [msg("s1-q1", .user, .queued)]
        let doneAway = completeWhileViewingOther(initial)
        XCTAssertEqual(doneAway.compactionStatusBySessionId["s1"]?.anchorMessageId, "s1-m2")
        XCTAssertEqual(doneAway.compactionStatusBySessionId["s1"]?.anchorCaptured, true)
        let returnedLoading = reducer.reduce(state: doneAway, intent: .open(sessionId: "s1", projectName: "p", cachedSession: nil)).state
        XCTAssertNil(ProjectSessionView.mappedCompactionPhase(for: returnedLoading, isTurnInFlight: false, disconnected: false))
        let sameQueued = loadS1(doneAway, s1Messages + [msg("s1-q1", .user, .queued)])
        XCTAssertEqual(sameQueued.compactionStatusBySessionId["s1"]?.phase, .done)
        XCTAssertEqual(ProjectSessionView.mappedCompactionPhase(for: sameQueued, isTurnInFlight: false, disconnected: false), .done)
        let sameCancelled = loadS1(doneAway, s1Messages + [msg("s1-c1", .user, .cancelled)])
        XCTAssertEqual(ProjectSessionView.mappedCompactionPhase(for: sameCancelled, isTurnInFlight: false, disconnected: false), .done)
        let replied = loadS1(doneAway, s1Messages + [msg("s1-m3", .assistant, .sent)])
        XCTAssertNil(replied.compactionStatusBySessionId["s1"])
        XCTAssertNil(replied.compactedSessionId)
        XCTAssertNil(ProjectSessionView.mappedCompactionPhase(for: replied, isTurnInFlight: false, disconnected: false))

        let emptyDoneAway = completeWhileViewingOther(state("/compact"))
        XCTAssertNil(emptyDoneAway.compactionStatusBySessionId["s1"]?.anchorMessageId)
        XCTAssertEqual(emptyDoneAway.compactionStatusBySessionId["s1"]?.anchorCaptured, true)
        XCTAssertEqual(loadS1(emptyDoneAway, []).compactionStatusBySessionId["s1"]?.phase, .done)
        XCTAssertNil(loadS1(emptyDoneAway, [msg("s1-first", .assistant, .sent)]).compactionStatusBySessionId["s1"])

        var loadingState = state("/compact")
        loadingState.isFetching = true
        let loadingDoneAway = completeWhileViewingOther(loadingState)
        XCTAssertNil(loadingDoneAway.compactionStatusBySessionId["s1"]?.anchorMessageId)
        XCTAssertEqual(loadingDoneAway.compactionStatusBySessionId["s1"]?.anchorCaptured, false)
        let loadingReturned = loadS1(loadingDoneAway, [msg("s1-after", .assistant, .sent)])
        XCTAssertNil(loadingReturned.compactionStatusBySessionId["s1"])
        XCTAssertNil(ProjectSessionView.mappedCompactionPhase(for: loadingReturned, isTurnInFlight: false, disconnected: false))

        let failStarted = reducer.reduce(state: initial, intent: .sendMessage)
        let failed = reducer.reduce(state: failStarted.state, intent: .compactFailed(sessionId: "s1", message: "boom", sendToken: 1))
        XCTAssertEqual(failed.state.compactionStatusBySessionId["s1"]?.phase, .failed(message: "boom"))
        var beforeRetry = failed.state
        beforeRetry.messages.append(msg("s1-m3", .assistant, .sent))
        let retried = reducer.reduce(state: beforeRetry, intent: .retryCompaction)
        XCTAssertEqual(retried.state.compactionStatusBySessionId["s1"]?.anchorMessageId, "s1-m3")
        XCTAssertEqual(retried.state.compactionStatusBySessionId["s1"]?.anchorCaptured, true)
    }

    func testLockedKeychainStopsCompactBeforeTheRequest() async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        let tokens = LockableTokenStore()
        let profiles = RemoteProfileStore(tokenStore: tokens, apiClient: fixture.api)
        try await profiles.saveProfile(fixture.host, bearerToken: "tok_locked")
        _ = try await profiles.selectProfile(id: fixture.host.id)
        tokens.lock()
        Wave3StubURLProtocol.install { _, _ in (200, json(#"{"ok":true}"#)) }
        let repository = LiveAgentFlowRepository(apiClient: fixture.api, profileStore: profiles, signer: CompactNoopSigner())
        do {
            try await repository.compactSession(sessionId: "s1", focus: "keep")
            XCTFail("locked phone sent compact")
        } catch DomainError.keychainLocked {
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }

    func testSuccessClearsTheDraftWithoutWaitingForAReply() {
        let sent = send(state("/compact 결정 유지"))
        XCTAssertEqual(sent.effects, [.compactSession(sessionId: "s1", focus: "결정 유지", sendToken: 1)])
        XCTAssertEqual(sent.state.composerText, "/compact 결정 유지")
        let done = ProjectSessionReducer().reduce(state: sent.state, intent: .compactSucceeded(sessionId: "s1", sendToken: 1))
        XCTAssertEqual(done.state.composerText, "")
        XCTAssertFalse(done.state.isSending)
        XCTAssertFalse(done.state.isAwaitingReply)
        XCTAssertEqual(done.state.compactedSessionId, "s1")
    }

    func testRefusalsKeepTheDraft() {
        var busy = state("/compact")
        busy.isAwaitingReply = true
        var attached = state("/compact")
        attached.attachments = [ChatAttachmentDraft(name: "a.txt", mimeType: "text/plain", dataBase64: "AQ==", sizeBytes: 1)]
        for start in [busy, attached, state("/compact " + String(repeating: "a", count: 513))] {
            let result = send(start)
            XCTAssertTrue(result.effects.isEmpty)
            XCTAssertNotNil(result.state.errorMessage)
            XCTAssertEqual(result.state.composerText, start.composerText)
        }
        let sent = send(state("/compact"))
        let failed = ProjectSessionReducer().reduce(
            state: sent.state, intent: .sendFailed(sessionId: "s1", message: "거절", sendToken: 1)
        )
        XCTAssertEqual(failed.state.composerText, "/compact")
        XCTAssertEqual(failed.state.errorMessage, "거절")
    }

    func testFocusIsPostedAndViewOnlyIsRefusedBeforeTheRequest() async throws {
        let fixture = try await Wave3TestHarness.makeFixture()
        Wave3StubURLProtocol.install { _, _ in (200, json(#"{"ok":true}"#)) }
        let repository = LiveAgentFlowRepository(apiClient: fixture.api, profileStore: fixture.store, signer: CompactNoopSigner())
        try await repository.compactSession(sessionId: "s1", focus: "keep")
        XCTAssertEqual(Wave3StubURLProtocol.requests.map(\.path), ["/api/sessions/s1/compact"])
        XCTAssertEqual(Wave3StubURLProtocol.requests.map(\.body), [#"{"focus":"keep"}"#])

        let readOnly = try await Wave3TestHarness.makeFixture(scope: .readonly)
        Wave3StubURLProtocol.install { _, _ in (200, json(#"{"ok":true}"#)) }
        let refused = LiveAgentFlowRepository(apiClient: readOnly.api, profileStore: readOnly.store, signer: CompactNoopSigner())
        do {
            try await refused.compactSession(sessionId: "s1", focus: "keep")
            XCTFail("view-only phone sent compact")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }
}

private struct CompactNoopSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { false }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("") }
}

private struct CancellingFailoverRepo: AccountFailoverRepository {
    func load() async throws -> AccountFailoverSnapshot { throw CancellationError() }
    func patchPolicy(
        provider: ProviderId, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?
    ) async throws -> [ProviderId: ProviderFailoverPolicyData] { [:] }
}

private final class LockableTokenStore: SecureTokenStore, @unchecked Sendable {
    private let guardLock = NSLock()
    private var token: String?
    private var locked = false

    func lock() { guardLock.withLock { locked = true } }
    func saveToken(_ next: String, forKey key: String) throws { guardLock.withLock { token = next } }
    func loadToken(forKey key: String) -> String? { guardLock.withLock { locked ? nil : token } }
    func deleteToken(forKey key: String) { guardLock.withLock { token = nil } }
    func loadTokenResult(forKey key: String) -> KeychainLoadResult {
        guardLock.withLock {
            if locked { return .lockedOrUnavailable(-25308) }
            return token.map { .found($0) } ?? .notFound
        }
    }
}
