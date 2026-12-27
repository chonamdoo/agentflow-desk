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
            XCTAssertTrue(SlashDirectoryCompat.isSafeName(name), name)
        }
        let refused = [
            "compact", "Restore", "btw", "side", "side-chat", "skill", "dry-run", "compact:now",
            "", "ops:", ":ops", "a::b", "a b", "a/b", "검토", "a.b", segment + "a", segment + ":" + segment
        ]
        for name in refused {
            XCTAssertFalse(SlashDirectoryCompat.isSafeName(name), name)
        }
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
