import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class ConflictURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var replies: [(Int, String)] = []

    static func configure(_ next: [(Int, String)]) {
        lock.lock()
        replies = next
        lock.unlock()
    }

    private static func take() -> (Int, String) {
        lock.lock()
        defer { lock.unlock() }
        return replies.isEmpty ? (500, "{}") : replies.removeFirst()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let (status, body) = Self.take()
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private final class ConflictTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

final class ServerMetaParityTests: XCTestCase {
    private func detail(_ json: String) throws -> ProjectSessionDetail {
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        return DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-1")
    }

    private func loaded(_ detail: ProjectSessionDetail) -> ProjectSessionState {
        let state = ProjectSessionState(sessionId: "s-1")
        return ProjectSessionReducer().reduce(state: state, intent: .loaded(detail, generation: state.loadGeneration)).state
    }

    func testTheAppliedAutonomyComesFromTheServerOnLoadAndOnEveryLiveUpdate() throws {
        let state = loaded(try detail("""
        {"session":{"id":"s-1","status":"idle","autonomy":"full","effectiveAutonomy":"supervised"}}
        """))
        let shown = ComposerPermissionDisplay.resolve(autonomy: state.session?.autonomy, scope: .standard)
        XCTAssertEqual(shown.value, "승인 후 수정")
        XCTAssertTrue(shown.detail.contains("설정한 권한은 전체 허용이지만 상한이 적용됐어요."))

        let frame = """
        {"type":"events","events":[{"seq":1,"type":"session.updated","payload":{"session":{"id":"s-1","status":"idle","autonomy":"full","effectiveAutonomy":"read_only"}}}]}
        """
        let events = DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: "s-1")
        let updates = events.compactMap { event -> SessionAutonomy? in
            if case .autonomyUpdated("s-1", let autonomy) = event { return autonomy }
            return nil
        }
        XCTAssertEqual(updates.map { ComposerPermissionDisplay.resolve(autonomy: $0, scope: .standard).value }, ["읽기 전용"])
        let updated = ProjectSessionReducer().reduce(
            state: state, intent: .realtimeAutonomyUpdated(sessionId: "s-1", autonomy: try XCTUnwrap(updates.first))
        ).state
        XCTAssertEqual(updated.session?.autonomy?.effective, "read_only")

        XCTAssertEqual(ComposerPermissionDisplay.resolve(autonomy: SessionAutonomy(requested: "auto"), scope: .readonly).value, "자동 수정")
        XCTAssertNil(loaded(try detail(#"{"session":{"id":"s-1","status":"idle"}}"#)).session?.autonomy)
    }

    func testALimitStopSaysWhenItResetsAndWhetherItContinuesByItself() throws {
        let body = """
        {"session":{"id":"s-1","status":"idle","limitResume":{"state":"scheduled","failedTurnId":"t-1","resumeAt":"2026-12-27T03:05:00Z"}},
         "turns":[{"id":"t-1","status":"failed","error":{"message":"limit","resetsAt":"2026-12-27T03:00:00Z"}}],
         "turnTiming":{"turnId":"t-2","startedAtMs":1000,"budgetMs":600000}}
        """
        let supplements = try XCTUnwrap(loaded(try detail(body)).supplements)
        let limit = try XCTUnwrap(supplements.limitResume)
        let zone = try XCTUnwrap(TimeZone(identifier: "Asia/Seoul"))
        let now = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-12-27T01:30:00Z"))

        XCTAssertEqual(limit.title, "한도 대기 중")
        XCTAssertEqual(
            limit.detail(now: now, timeZone: zone),
            "초기화까지 1시간 30분 남음 · 12월 27일 오후 12:00\n12월 27일 오후 12:05에 저절로 이어서 해요."
        )
        XCTAssertNotNil(supplements.turnTimingJson)
        XCTAssertNil(try detail(#"{"session":{"id":"s-1","status":"idle"},"turnTiming":null}"#).supplements)
    }

    func testOnlyAnExplicitFalseFromTheServerCountsAsAMissingLiveStream() throws {
        let dto = try JSONDecoder().decode([ProviderDescriptorDTO].self, from: Data("""
        [{"id":"no-sub"},{"id":"silent"}]
        """.utf8))
        let runner = try JSONDecoder().decode(RunnerSnapshotDTO.self, from: Data("""
        {"providers":[{"id":"no-sub","capabilities":{"liveTodoStream":true,"liveSubagentStream":false}}]}
        """.utf8))
        let directory = ProviderDirectory(descriptors: dto, runner: runner)

        XCTAssertNil(ProviderStreamNotes.todo(directory.entry("no-sub")?.liveTodoStream))
        XCTAssertEqual(
            ProviderStreamNotes.subagent(directory.entry("no-sub")?.liveSubagentStream),
            "이 AI는 하위 작업을 실시간으로 알려 주지 않아요."
        )
        XCTAssertNil(ProviderStreamNotes.todo(directory.entry("silent")?.liveTodoStream))
        XCTAssertNil(ProviderStreamNotes.subagent(directory.entry("silent")?.liveSubagentStream))
    }

    @MainActor
    func testConflictChecksKeepTheLastAnswerWhenOneReadFailsAndShowNothingOnAnOldServer() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ConflictURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: ConflictTokenStore(), apiClient: api)
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let profile = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profiles.selectProfile(id: profile.id)
        let workspace = WorkspaceClient(api: api, profiles: profiles, host: profile)
        ConflictURLProtocol.configure([
            (200, """
            {"conflicts":[{"sessionA":{"id":"s-2","title":"결제 정리"},"sessionB":{"id":"s-1","title":"나"},"sameWorktree":false,"overlappingPaths":["a.swift"],"overlappingCount":4}]}
            """),
            (500, #"{"error":{"code":"conflict_scan_failed","message":"git"}}"#),
            (404, "{}"),
            (200, #"{"conflicts":[]}"#)
        ])
        let key = WorktreeConflictKey(
            scope: ProviderDirectoryScope(ConnectionState()), projectId: "p-1", sessionId: "s-1"
        )
        var applied: [WorktreeConflictSnapshot] = []
        var pauses = 0

        await WorktreeConflictPolling.run(
            key: key,
            fetch: { try await workspace.worktreeConflicts(projectId: $0) },
            pause: {
                pauses += 1
                if pauses == 3 { throw CancellationError() }
            },
            apply: { applied.append($0) }
        )

        XCTAssertEqual(applied.map { $0.conflicts.map(\.summary) }, [["‘결제 정리’ · 파일 4개"], []])
        XCTAssertEqual(pauses, 2)
        XCTAssertEqual(
            WorktreeConflictNote.detail(applied[0].conflicts),
            "‘결제 정리’ · 파일 4개\n  a.swift\n  외 3개"
        )

        ConflictURLProtocol.configure([
            (200, #"{"conflicts":[{"sessionA":{"id":"s-1"},"sessionB":{"id":"s-2"},"overlappingPaths":["a"]}]}"#),
            (401, #"{"error":{"code":"token_revoked","message":"revoked"}}"#),
            (200, #"{"conflicts":[]}"#)
        ])
        applied = []
        pauses = 0
        await WorktreeConflictPolling.run(
            key: key,
            fetch: { try await workspace.worktreeConflicts(projectId: $0) },
            pause: {
                pauses += 1
                if pauses == 3 { throw CancellationError() }
            },
            apply: { applied.append($0) }
        )
        XCTAssertEqual(applied.map { $0.conflicts.count }, [1, 0])
        XCTAssertEqual(pauses, 1)
    }

    func testAFailedCheckIsCountedFromTheUnverifiedScopeOnce() throws {
        let value = try JSONDecoder().decode(JsonValue.self, from: Data("""
        {"schema":1,"riskTier":"standard","hardestToUndoPaths":[],
         "verifiedScope":[{"status":"passed"}],
         "unverifiedScope":[{"status":"failed","reason":"check_failed"},{"status":"failed","reason":"superseded_by_retry"},{"status":"not_run"}]}
        """.utf8))
        let briefing = try XCTUnwrap(ServerMetaMapper.riskBriefing(value))
        XCTAssertEqual(briefing.lines, ["실패한 검사 1건", "통과한 검사 1건 · 확인 안 된 검사 2건"])
        XCTAssertEqual(SessionLimitResume.span(minutes: 60), "1시간")
        XCTAssertEqual(SessionLimitResume.span(minutes: 90), "1시간 30분")
    }

    func testAMissingStreamInEitherServerListIsReported() throws {
        let descriptors = try JSONDecoder().decode([ProviderDescriptorDTO].self, from: Data("""
        [{"id":"Listed","capabilities":{"liveTodoStream":false}},{"id":"Running","capabilities":{"liveSubagentStream":true}}]
        """.utf8))
        let runner = try JSONDecoder().decode(RunnerSnapshotDTO.self, from: Data("""
        {"providers":[{"id":"listed","capabilities":{"liveTodoStream":true}},{"id":"running","capabilities":{"liveSubagentStream":false}}]}
        """.utf8))
        let directory = ProviderDirectory(descriptors: descriptors, runner: runner)
        XCTAssertEqual(directory.entry("listed")?.liveTodoStream, false)
        XCTAssertEqual(directory.entry("running")?.liveSubagentStream, false)
    }
}
