import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private final class ProjectSessionScriptedSocket: DeskWebSocketConnection, @unchecked Sendable {
    enum Step: Sendable {
        case receive(String)
        case fail(URLError.Code)
        case suspendUntilCancelled
    }

    private let lock = NSLock()
    private var steps: [Step]
    private var sentTexts: [String] = []

    init(steps: [Step]) {
        self.steps = steps
    }

    func resume() {}

    func receive() async throws -> URLSessionWebSocketTask.Message {
        let next = dequeueStep()
        switch next {
        case .receive(let text):
            return .string(text)
        case .fail(let code):
            throw URLError(code)
        case .suspendUntilCancelled, nil:
            try await Task.sleep(for: .seconds(3600))
            throw CancellationError()
        }
    }

    private func dequeueStep() -> Step? {
        lock.withLock {
            guard !steps.isEmpty else { return nil }
            return steps.removeFirst()
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        if case .string(let text) = message {
            lock.withLock {
                sentTexts.append(text)
            }
        }
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {}

    func recordedSentTexts() -> [String] {
        lock.withLock { sentTexts }
    }
}

private final class ProjectSessionTestTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        lock.withLock { _ = tokens.removeValue(forKey: key) }
    }
}

private final class ControlledProjectRepository: ProjectRepository, @unchecked Sendable {
    private let lock = NSLock()
    private var fetchCallCount = 0
    private let onFetch: @Sendable (Int, String) async throws -> ProjectSessionDetail

    init(onFetch: @escaping @Sendable (Int, String) async throws -> ProjectSessionDetail) {
        self.onFetch = onFetch
    }

    var totalFetchCalls: Int {
        lock.withLock { fetchCallCount }
    }

    func fetchProjects() async throws -> [ProjectSummary] { [] }
    func fetchIssues(projectId: String) async throws -> [IssueSummary] { [] }

    func resolveOrchestratorSession() async throws -> ProjectSessionSummary {
        ProjectSessionSummary(id: "orch", projectId: "", title: "홈", status: "idle")
    }

    func sendOrchestratorPrompt(_ prompt: String, model: ComposerModel?) async throws -> OrchestratorPromptReceipt {
        OrchestratorPromptReceipt(sessionId: "orch", turnId: nil, status: "running")
    }

    func fetchSessionDetail(sessionId: String) async throws -> ProjectSessionDetail {
        let callIndex = lock.withLock {
            fetchCallCount += 1
            return fetchCallCount
        }
        return try await onFetch(callIndex, sessionId)
    }

    func sendSessionMessage(sessionId: String, text: String, model: ComposerModel?) async throws -> String {
        "running"
    }
}

final class ProjectSessionRealtimeRecoveryTests: XCTestCase {
    private let sessionId = "ff9e4068-5639-4b2b-91d9-12c9cad17a65"
    private let threadId = "9b6e4b37-7d12-49cc-afab-f8a5046990ef"
    private let turnId = "72e5c2a4-f419-496c-8d53-ae80babd4c03"
    private let assistantItemId = "4628b85a-1c3d-417e-a422-902c72c2bdf2"

    func testRealSessionDetailPayloadWithPosition33FileEvidenceAndTimeoutErrorsDecodesCleanly() throws {
        let json = """
        {
          "session": {
            "id": "\(sessionId)",
            "projectId": "299774561c21",
            "title": "하잉",
            "purpose": "Session",
            "status": "idle",
            "role": "pm",
            "provider": "claude",
            "model": "claude-opus-5-5",
            "archivedAt": null,
            "updatedAt": "2026-12-03T11:49:41.265127+00:00",
            "createdAt": "2026-11-29T07:41:18.522903+00:00",
            "afRun": null,
            "rootThreadId": "\(threadId)"
          },
          "threads": [
            { "id": "\(threadId)", "sessionId": "\(sessionId)", "parentThreadId": null }
          ],
          "turns": [
            { "id": "\(turnId)", "sessionId": "\(sessionId)", "threadId": "\(threadId)", "status": "completed" }
          ],
          "items": [
            {
              "sessionId": "\(sessionId)",
              "threadId": "\(threadId)",
              "turnId": "26de3fd4-903c-4354-a0be-910292c0b908",
              "position": 27,
              "item": {
                "id": "6c70df41-b84b-4fdc-a365-f124e1f21892",
                "input": { "attachments": [], "text": "이전 요청" },
                "kind": "user_message",
                "status": "completed"
              },
              "createdAt": "2026-12-02T08:49:30.542455+00:00",
              "updatedAt": "2026-12-02T08:49:30.542455+00:00"
            },
            {
              "sessionId": "\(sessionId)",
              "threadId": "\(threadId)",
              "turnId": "26de3fd4-903c-4354-a0be-910292c0b908",
              "position": 29,
              "item": {
                "id": "f9ab8c5a-c2a1-44ed-81ce-2cf6e7377652",
                "kind": "error",
                "status": "failed",
                "error": { "code": "turn_timeout", "message": "Turn timed out after 600s" }
              },
              "createdAt": "2026-12-02T08:59:30.597457+00:00",
              "updatedAt": "2026-12-02T08:59:30.597457+00:00"
            },
            {
              "sessionId": "\(sessionId)",
              "threadId": "\(threadId)",
              "turnId": "\(turnId)",
              "position": 33,
              "item": {
                "fileEvidence": {
                  "files": [
                    {
                      "action": "read",
                      "patchTruncated": false,
                      "path": "/Users/namdoo/Developer/Aiproject/agentflow-desk/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/MarkdownText.swift",
                      "state": "read"
                    },
                    {
                      "action": "read",
                      "patchTruncated": false,
                      "path": "/Users/namdoo/Developer/Aiproject/agentflow-desk/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/MVI/RoomReducer.swift",
                      "state": "read"
                    }
                  ],
                  "truncated": false
                },
                "id": "\(assistantItemId)",
                "kind": "assistant_message",
                "status": "completed",
                "text": "**아니요, 아직 완료가 아니에요. 3라운드 코드 리뷰는 승인됐지만, 빌드와 테스트는 권한 거부로 한 번도 실행하지 못했어요.**\\n\\n**반영한 내용 (Android·iOS 동일)**\\n- **마크다운 표시:** 그룹 대화와 1:1 봇 답변에서 굵게, 인라인 코드, 제목, 목록, 코드 블록을 그려요.\\n- `swift test --package-path mobile/ios/Packages/AgentFlowKit`"
              },
              "createdAt": "2026-12-03T11:49:41.265127+00:00",
              "updatedAt": "2026-12-03T11:49:41.265127+00:00"
            },
            {
              "sessionId": "\(sessionId)",
              "threadId": "\(threadId)",
              "turnId": "\(turnId)",
              "position": 32,
              "item": {
                "id": "655d8bfc-167d-4bac-b6ac-bb60026b6307",
                "input": { "attachments": [], "text": "아" },
                "kind": "user_message",
                "status": "completed"
              },
              "createdAt": "2026-12-03T11:48:08.529698+00:00",
              "updatedAt": "2026-12-03T11:48:08.529698+00:00"
            }
          ],
          "queuedMessages": []
        }
        """

        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: sessionId)

        XCTAssertEqual(detail.session.id, sessionId)
        XCTAssertEqual(detail.session.status, "idle")
        XCTAssertFalse(detail.session.isActiveTurn)
        XCTAssertEqual(detail.session.role, "pm")
        XCTAssertEqual(detail.session.model, "claude-opus-5-5")
        XCTAssertNotNil(detail.session.updatedAt)
        XCTAssertEqual(detail.messages.map(\.id), [
            "6c70df41-b84b-4fdc-a365-f124e1f21892",
            "f9ab8c5a-c2a1-44ed-81ce-2cf6e7377652",
            "655d8bfc-167d-4bac-b6ac-bb60026b6307",
            assistantItemId
        ])
        XCTAssertTrue(detail.messages[1].isError)
        XCTAssertEqual(detail.messages[2].role, .user)
        XCTAssertEqual(detail.messages[2].content, "아")
        XCTAssertNotNil(detail.messages[2].createdAt)

        let reply = detail.messages[3]
        XCTAssertEqual(reply.role, .assistant)
        XCTAssertFalse(reply.isError)
        XCTAssertTrue(reply.content.hasPrefix("**아니요, 아직 완료가 아니에요."))
        XCTAssertNotNil(reply.createdAt)

        let parsedBlocks = MarkdownBlockParser.parse(reply.content)
        XCTAssertEqual(parsedBlocks.count, 3)

        let tieBreakJson = """
        {
          "session": { "id": "\(sessionId)", "status": "idle" },
          "items": [
            {
              "sessionId": "\(sessionId)",
              "turnId": "t-same",
              "position": 5,
              "item": { "id": "b-same-ts", "kind": "assistant_message", "output": { "text": "output fallback" } },
              "createdAt": "2026-12-03T11:49:41.000000+00:00"
            },
            {
              "sessionId": "\(sessionId)",
              "turnId": "t-same",
              "position": 5,
              "item": { "id": "a-same-ts", "kind": "assistant_message", "text": "same ts earlier id" },
              "createdAt": "2026-12-03T11:49:41.000000+00:00"
            },
            {
              "sessionId": "\(sessionId)",
              "turnId": "t-same",
              "position": 5,
              "item": { "id": "c-earlier-ts", "kind": "user_message", "input": { "text": "earlier ts" } },
              "createdAt": "2026-12-03T11:49:40.000000+00:00"
            }
          ]
        }
        """
        let tieDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(tieBreakJson.utf8))
        let tieDetail = DtoMapper.mapSessionDetail(tieDto, fallbackSessionId: sessionId)
        XCTAssertEqual(tieDetail.messages.map(\.id), ["c-earlier-ts", "a-same-ts", "b-same-ts"])
        XCTAssertEqual(tieDetail.messages[2].content, "output fallback")
    }

    func testProgressSequenceRejectsStaleAndDuplicateEnvelopesButAllowsNextTurn() {
        let frame = """
        {"type":"events","events":[
          {"seq":89,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"2/4"}},
          {"seq":88,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"1/4"}},
          {"seq":89,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"2/4"}},
          {"seq":90,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"3/4"}},
          {"seq":91,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"b","label":"1/4"}}
        ]}
        """
        let data = Data(frame.utf8)
        let expected: [DeskSessionEvent] = [
            .progress(sessionId: sessionId, turnId: "a", label: "2/4"),
            .progress(sessionId: sessionId, turnId: "a", label: "3/4"),
            .progress(sessionId: sessionId, turnId: "b", label: "1/4")
        ]
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: sessionId), expected)
        var cursor = DeskRealtimeFrameParser.SessionCursor(sequence: 89)
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: sessionId, cursor: &cursor), expected)
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: sessionId, cursor: &cursor), [])
        let heartbeat = """
        {"type":"events","events":[
          {"seq":91,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"b","label":"2/4"},"ts":500},
          {"seq":91,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"b","label":"1/4"},"ts":400}
        ]}
        """
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: Data(heartbeat.utf8), sessionId: sessionId, cursor: &cursor), [
            .progress(sessionId: sessionId, turnId: "b", label: "2/4")
        ])
    }

    func testServerFractionalTimestampPreservesProgressAndDurableCompletionInSameFrame() {
        let frame = """
        {"type":"events","events":[
          {"seq":7,"ts":"2026-12-12T15:05:36.570878+00:00","type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"t","label":"2/4"}},
          {"seq":7,"ts":100,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"t","label":"1/4"}},
          {"seq":8,"ts":"2026-12-12T15:05:38+00:00","type":"agent.turn.completed","payload":{"sessionId":"\(sessionId)","turnId":"t"}}
        ]}
        """
        var cursor = DeskRealtimeFrameParser.SessionCursor()
        XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: sessionId, cursor: &cursor), [
            .progress(sessionId: sessionId, turnId: "t", label: "2/4"),
            .terminal(sessionId: sessionId, turnId: "t")
        ])
        XCTAssertEqual(cursor.lastActivity, 1_797_087_936_570)
    }

    func testSameTurnStepCannotRegressWhenCursorOrClockAdvances() {
        for (sequence, time) in [(89, 110), (90, 90)] {
            let frame = """
            {"type":"events","events":[
              {"seq":89,"ts":100,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"2/4"}},
              {"seq":88,"ts":90,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"1/4"}},
              {"seq":\(sequence),"ts":\(time),"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"1/4"}},
              {"seq":90,"ts":120,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"a","label":"3/4"}}
            ]}
            """
            XCTAssertEqual(DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: sessionId), [
                .progress(sessionId: sessionId, turnId: "a", label: "2/4"),
                .progress(sessionId: sessionId, turnId: "a", label: "3/4")
            ])
        }
    }

    func testPartialClocksDoNotReviveATerminatedTurnOrRegressTheCurrentStep() {
        var cursor = DeskRealtimeFrameParser.SessionCursor()
        func feed(_ turn: String, _ label: String, _ seq: Int?, _ ts: Int?, terminal: Bool = false) -> [DeskSessionEvent] {
            let frame = """
            {"seq":\(seq.map(String.init) ?? "null"),"ts":\(ts.map(String.init) ?? "null"),
             "type":"agent.turn.\(terminal ? "completed" : "progress")",
             "payload":{"sessionId":"\(sessionId)","turnId":"\(turn)","label":"\(label)"}}
            """
            return DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: sessionId, cursor: &cursor)
        }
        func step(_ turn: String, _ label: String) -> [DeskSessionEvent] {
            [.progress(sessionId: sessionId, turnId: turn, label: label)]
        }
        XCTAssertEqual(feed("a", "1/4", nil, nil), step("a", "1/4"))
        XCTAssertEqual(feed("a", "1/4", nil, nil), [])
        XCTAssertEqual(feed("a", "2/4", 89, nil), step("a", "2/4"))
        XCTAssertEqual(feed("a", "실행 중", 89, 100), step("a", "실행 중"))
        XCTAssertEqual(feed("a", "실행 중", 89, 110), [])
        XCTAssertEqual(cursor.lastActivity, 110)
        cursor.resume(from: 80, subscribingFrom: 80, previous: 89)
        XCTAssertEqual(feed("a", "1/4", 81, 120), [])
        XCTAssertEqual(feed("", "4/4", 95, 130), [])
        XCTAssertEqual(feed("a", "1/4", 89, 100), [])
        XCTAssertEqual(feed("a", "3/4", 89, nil), step("a", "3/4"))
        XCTAssertEqual(feed("a", "", 89, 150, terminal: true), [.terminal(sessionId: sessionId, turnId: "a")])
        XCTAssertEqual(feed("b", "1/4", 90, 200), step("b", "1/4"))
        XCTAssertEqual(feed("a", "4/4", 90, 300), [])
        XCTAssertEqual(feed("a", "4/4", nil, nil), [])
        XCTAssertEqual(feed("b", "1/4", 90, 230), [])
        XCTAssertEqual(cursor.lastActivity, 230)
        XCTAssertEqual(feed("b", "2/4", 90, 200), step("b", "2/4"))
        XCTAssertEqual(feed("b", "3/4", 90, 210), step("b", "3/4"))
        XCTAssertEqual(cursor.lastActivity, 230)
        XCTAssertEqual(feed("b", "1/4", 91, 210), [])
        XCTAssertEqual(feed("b", "1/5", 91, 300), step("b", "1/5"))
        cursor.resume(from: 100, subscribingFrom: 95, previous: 95)
        XCTAssertEqual(feed("b", "2/4", 96, 400), [])
        XCTAssertEqual(feed("b", "4/4", 96, 200), step("b", "4/4"))
        XCTAssertEqual(feed("c", "1/4", 96, nil), step("c", "1/4"))
        XCTAssertEqual(feed("b", "4/4", 97, 420), [])
        cursor.resume(from: 104, subscribingFrom: 100, previous: 100)
        XCTAssertEqual(feed("c", "", 100, 500, terminal: true), [.terminal(sessionId: sessionId, turnId: "c")])
        cursor.resume(from: 104, subscribingFrom: 100, previous: 100)
        XCTAssertEqual(feed("c", "", 100, 500, terminal: true), [])
    }

    func testSameCursorRejectsAmbiguousReplayWithoutConsumingDurableEvents() {
        var cursor = DeskRealtimeFrameParser.SessionCursor()
        func parse(_ seq: Int, _ turn: String, _ label: String, session: String, type: String = "agent.turn.progress") -> [DeskSessionEvent] {
            let frame = """
            {"seq":\(seq),"type":"\(type)","payload":{"sessionId":"\(session)","turnId":"\(turn)","label":"\(label)"}}
            """
            return DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: sessionId, cursor: &cursor)
        }
        XCTAssertEqual(parse(99, "x", "1/4", session: "other"), [])
        XCTAssertEqual(parse(89, "a", "2/4", session: sessionId), [.progress(sessionId: sessionId, turnId: "a", label: "2/4")])
        XCTAssertEqual(parse(89, "a", "1/4", session: sessionId), [])
        XCTAssertEqual(parse(89, "a", "2/4", session: sessionId), [])
        XCTAssertEqual(parse(89, "b", "1/4", session: sessionId), [.progress(sessionId: sessionId, turnId: "b", label: "1/4")])
        XCTAssertEqual(parse(89, "a", "3/4", session: sessionId), [])
        XCTAssertEqual(parse(89, "a", "", session: sessionId, type: "agent.turn.completed"), [.terminal(sessionId: sessionId, turnId: "a")])
        XCTAssertEqual(parse(89, "a", "", session: sessionId, type: "agent.turn.completed"), [])
        XCTAssertEqual(parse(89, "a", "4/4", session: sessionId), [])
    }

    func testParseSessionEventsPreservesEnvelopeOrderWhenTerminalPrecedesNextTurnProgress() {
        let frame = """
        {"type":"events","events":[
          {"seq":930,"type":"agent.turn.completed","payload":{"sessionId":"\(sessionId)","turnId":"turn-A","turn":{"id":"turn-A","sessionId":"\(sessionId)","status":"completed"}},"ts":3000},
          {"seq":931,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"turn-B","label":"새 턴 실행 중...","phase":"executing"},"ts":3001}
        ]}
        """
        let events = DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: sessionId)
        XCTAssertEqual(events, [
            .terminal(sessionId: sessionId, turnId: "turn-A"),
            .progress(sessionId: sessionId, turnId: "turn-B", label: "새 턴 실행 중...")
        ])

        let reducer = ProjectSessionReducer()
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "desk", cachedSession: nil)
        ).state
        for event in events {
            switch event {
            case .terminal(_, let tid):
                state = reducer.reduce(state: state, intent: .realtimeTerminal(turnId: tid)).state
            case .progress(_, let tid, let label):
                state = reducer.reduce(state: state, intent: .realtimeProgress(turnId: tid, label: label)).state
            case .resync:
                state = reducer.reduce(state: state, intent: .realtimeResync).state
            case .changed:
                state = reducer.reduce(state: state, intent: .realtimeChanged).state
            case .failover(let sid, let event):
                state = reducer.reduce(state: state, intent: .realtimeFailover(sessionId: sid, event: event)).state
            case .deleted(let sid):
                state = reducer.reduce(state: state, intent: .realtimeDeleted(sessionId: sid)).state
            case .subagentUpdated(let sid, let subagent):
                state = reducer.reduce(state: state, intent: .realtimeSubagentUpdated(sessionId: sid, subagent: subagent)).state
            case .followupsUpdated(let sid, let followups):
                state = reducer.reduce(state: state, intent: .realtimeFollowupsUpdated(sessionId: sid, followups: followups)).state
            case .disconnected(let sid):
                state = reducer.reduce(state: state, intent: .realtimeDisconnected(sessionId: sid)).state
            case .autonomyUpdated(let sid, let autonomy):
                state = reducer.reduce(state: state, intent: .realtimeAutonomyUpdated(sessionId: sid, autonomy: autonomy)).state
            case .pinnedUpdated(let sid, let pinnedAt):
                state = reducer.reduce(state: state, intent: .realtimePinnedUpdated(sessionId: sid, pinnedAt: pinnedAt)).state
            case .secretRequestUpdated:
                break
            }
        }
        XCTAssertTrue(state.livenessGuard.isTurnTerminal("turn-A"))
        XCTAssertEqual(state.liveProgressLabel, "새 턴 실행 중...")
        XCTAssertTrue(state.isTurnInFlight)
    }

    func testStreamSessionEventsYieldsResyncOnReconnectRetentionGapAndParsesTurnEvents() async throws {
        let tokenStore = ProjectSessionTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_pm_tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let socket1 = ProjectSessionScriptedSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":920}"#),
            .receive("""
            {"type":"events","events":[
              {"seq":921,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"\(turnId)","label":"명령 실행 중...","phase":"executing","heartbeat":true,"hasOutput":false},"ts":1000},
              {"seq":921,"type":"agent.turn.progress","payload":{"sessionId":"other-session","turnId":"other-turn","label":"무시","phase":"executing"},"ts":1001}
            ]}
            """),
            .fail(.networkConnectionLost)
        ])
        let socket2 = ProjectSessionScriptedSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":924}"#),
            .receive("""
            {"type":"events","events":[
              {"seq":920,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"\(turnId)","label":"과거"}},
              {"seq":921,"type":"agent.turn.progress","payload":{"sessionId":"\(sessionId)","turnId":"\(turnId)","label":"명령 실행 중...","phase":"executing","heartbeat":true,"hasOutput":false},"ts":1000}
            ]}
            """),
            .receive(#"{"type":"resync_required","reason":"retention_gap","requestedFromSeq":921,"minAvailableSeq":923,"headSeq":924}"#),
            .receive("""
            {"type":"events","events":[
              {"seq":922,"type":"agent.item.completed","payload":{"sessionId":"\(sessionId)","threadId":"\(threadId)","turnId":"\(turnId)","item":{"id":"\(assistantItemId)","kind":"assistant_message","status":"completed","text":"완료"}},"ts":2000},
              {"seq":923,"type":"agent.turn.completed","payload":{"sessionId":"\(sessionId)","threadId":"\(threadId)","turnId":"\(turnId)","turn":{"id":"\(turnId)","sessionId":"\(sessionId)","status":"completed"}},"ts":2001},
              {"seq":924,"type":"session.updated","payload":{"session":{"id":"\(sessionId)","status":"idle"}},"ts":2002}
            ]}
            """),
            .receive("""
            {"type":"events","events":[
              {"seq":925,"type":"session.updated","payload":{"session":{"id":"\(sessionId)","status":"idle"}},"ts":2003}
            ]}
            """),
            .receive("""
            {"type":"events","events":[
              {"seq":926,"type":"agent.item.completed","payload":{"sessionId":"\(sessionId)","threadId":"\(threadId)","turnId":"next-turn","item":{"id":"u-next","kind":"user_message","status":"completed"}},"ts":2004}
            ]}
            """),
            .suspendUntilCancelled
        ])

        final class Queue: @unchecked Sendable {
            private let lock = NSLock()
            private var sockets: [ProjectSessionScriptedSocket]

            init(_ sockets: [ProjectSessionScriptedSocket]) {
                self.sockets = sockets
            }

            func next() -> ProjectSessionScriptedSocket {
                lock.withLock {
                    if !sockets.isEmpty {
                        return sockets.removeFirst()
                    }
                    return ProjectSessionScriptedSocket(steps: [.suspendUntilCancelled])
                }
            }
        }

        let queue = Queue([socket1, socket2])
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in queue.next() },
            retrySleep: { _ in }
        )

        var received: [DeskSessionEvent] = []
        for await event in client.streamSessionEvents(sessionId: sessionId) {
            received.append(event)
            if received.count == 7 {
                break
            }
        }

        XCTAssertEqual(socket1.recordedSentTexts(), [#"{"type":"subscribe","fromSeq":920}"#])
        XCTAssertEqual(socket2.recordedSentTexts(), [#"{"type":"subscribe","fromSeq":921}"#])
        XCTAssertEqual(received, [
            .progress(sessionId: sessionId, turnId: turnId, label: "명령 실행 중..."),
            .disconnected(sessionId: sessionId),
            .resync(sessionId: sessionId),
            .resync(sessionId: sessionId),
            .terminal(sessionId: sessionId, turnId: turnId),
            .terminal(sessionId: sessionId, turnId: nil),
            .changed(sessionId: sessionId)
        ])
    }

    func testProjectSessionReducerRejectsLateProgressAfterTerminalAndClearsStaleSpinner() {
        let reducer = ProjectSessionReducer()
        let runningSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "running",
            role: "pm",
            provider: "claude",
            model: "claude-opus-5-5"
        )
        let idleSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "idle",
            role: "pm",
            provider: "claude",
            model: "claude-opus-5-5"
        )

        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: runningSession)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(
                ProjectSessionDetail(
                    session: runningSession,
                    messages: [ProjectSessionMessage(id: "u-32", role: .user, content: "아", createdAt: Date())]
                ),
                generation: 1
            )
        ).state

        state = reducer.reduce(
            state: state,
            intent: .realtimeProgress(turnId: turnId, label: "명령 실행 중...")
        ).state
        XCTAssertEqual(state.liveProgressLabel, "명령 실행 중...")
        XCTAssertTrue(state.isTurnInFlight)
        XCTAssertNotNil(state.turnStartedAt)

        let terminal = reducer.reduce(
            state: state,
            intent: .realtimeTerminal(turnId: turnId)
        )
        state = terminal.state
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertFalse(state.isAwaitingReply)
        XCTAssertNil(state.turnStartedAt)
        XCTAssertTrue(state.isFetching)
        XCTAssertEqual(terminal.effects, [.fetchSession(sessionId: sessionId, generation: 2)])

        state = reducer.reduce(
            state: state,
            intent: .loaded(
                ProjectSessionDetail(
                    session: idleSession,
                    messages: [
                        ProjectSessionMessage(id: "u-32", role: .user, content: "아"),
                        ProjectSessionMessage(id: assistantItemId, role: .assistant, content: "완료 응답")
                    ]
                ),
                generation: 2
            )
        ).state
        XCTAssertFalse(state.isTurnInFlight)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(state.messages.last?.id, assistantItemId)

        state = reducer.reduce(
            state: state,
            intent: .realtimeProgress(turnId: turnId, label: "명령 실행 중...")
        ).state
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertFalse(state.isTurnInFlight)

        state = reducer.reduce(
            state: state,
            intent: .realtimeProgress(turnId: "next-turn-2", label: "응답 생성 중…")
        ).state
        XCTAssertEqual(state.liveProgressLabel, "응답 생성 중…")
        XCTAssertTrue(state.isTurnInFlight)
    }

    private actor SignalGate {
        private var signalled = false
        private var waiters: [CheckedContinuation<Void, Never>] = []
        func signal() {
            guard !signalled else { return }
            signalled = true
            let pending = waiters
            waiters.removeAll()
            for waiter in pending {
                waiter.resume()
            }
        }
        func wait() async {
            if signalled { return }
            await withCheckedContinuation { continuation in
                if signalled {
                    continuation.resume()
                } else {
                    waiters.append(continuation)
                }
            }
        }
    }

    @MainActor
    func testForceRefreshSupersedesHungFetchAndPreventsStaleCachedSessionOverwrite() async throws {
        let runningSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "running",
            role: "pm"
        )
        let idleDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: sessionId,
                projectId: "299774561c21",
                title: "하잉",
                status: "idle",
                role: "pm"
            ),
            messages: [
                ProjectSessionMessage(id: "u-32", role: .user, content: "아"),
                ProjectSessionMessage(id: assistantItemId, role: .assistant, content: "완료 응답")
            ]
        )

        actor CancellationCounter {
            private var value = 0
            func increment() { value += 1 }
            func count() -> Int { value }
        }
        let firstFetchEntered = SignalGate()
        let firstFetchCancelled = SignalGate()
        let cancellations = CancellationCounter()
        let repo = ControlledProjectRepository { callIndex, _ in
            if callIndex == 1 {
                await firstFetchEntered.signal()
                do {
                    try await Task.sleep(for: .seconds(60))
                } catch {
                    await cancellations.increment()
                    await firstFetchCancelled.signal()
                    throw error
                }
            }
            return idleDetail
        }

        let store = AppStores.makeProjectSessionStore(projectRepo: repo)
        store.send(.open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: runningSession))
        XCTAssertTrue(store.state.isFetching)
        XCTAssertEqual(store.state.loadGeneration, 1)

        await firstFetchEntered.wait()

        store.send(.refresh)
        XCTAssertEqual(store.state.loadGeneration, 1)

        ProjectSessionView.handleScenePhaseChange(from: .active, to: .active, store: store)
        XCTAssertEqual(store.state.loadGeneration, 1)

        ProjectSessionView.handleScenePhaseChange(from: .background, to: .active, store: store)
        XCTAssertEqual(store.state.loadGeneration, 2)

        func waitUntilIdle() async throws {
            let deadline = Date().addingTimeInterval(2.0)
            while store.state.isFetching && Date() < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }
        }

        await firstFetchCancelled.wait()
        try await waitUntilIdle()

        XCTAssertFalse(store.state.isFetching)
        XCTAssertNil(store.state.errorMessage)
        XCTAssertEqual(store.state.session?.status, "idle")
        XCTAssertEqual(store.state.messages.last?.id, assistantItemId)
        let cancelCount = await cancellations.count()
        XCTAssertEqual(cancelCount, 1)

        ProjectSessionView.handleScenePhaseChange(from: .inactive, to: .active, store: store)
        XCTAssertEqual(store.state.loadGeneration, 3)
        try await waitUntilIdle()

        store.send(.open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: runningSession))
        XCTAssertEqual(store.state.session?.status, "idle")
        XCTAssertFalse(store.state.isTurnInFlight)
        try await waitUntilIdle()

        ProjectSessionView.handleRealtimeEvent(.resync(sessionId: sessionId), store: store)
        XCTAssertEqual(store.state.loadGeneration, 5)
        try await waitUntilIdle()
        XCTAssertFalse(store.state.isFetching)
    }

    @MainActor
    func testPreStartCancelledFetchSkipsNetworkCallAndIsolatesSessionSwitch() async throws {
        actor RequestRecorder {
            private var ids: [String] = []
            func record(_ id: String) { ids.append(id) }
            func snapshot() -> [String] { ids }
        }
        let runningSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "running",
            role: "pm"
        )
        let idleDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: sessionId,
                projectId: "299774561c21",
                title: "하잉",
                status: "idle",
                role: "pm"
            ),
            messages: [
                ProjectSessionMessage(id: "u-32", role: .user, content: "아"),
                ProjectSessionMessage(id: assistantItemId, role: .assistant, content: "완료 응답")
            ]
        )

        let refreshDone = SignalGate()
        let refreshRecorder = RequestRecorder()
        let refreshRepo = ControlledProjectRepository { _, requestedId in
            await refreshRecorder.record(requestedId)
            await refreshDone.signal()
            return idleDetail
        }
        let refreshStore = AppStores.makeProjectSessionStore(projectRepo: refreshRepo)
        refreshStore.send(.open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: runningSession))
        ProjectSessionView.handleScenePhaseChange(from: .background, to: .active, store: refreshStore)
        XCTAssertEqual(refreshStore.state.loadGeneration, 2)

        await refreshDone.wait()
        while refreshStore.state.isFetching {
            await Task.yield()
        }
        await Task.yield()

        XCTAssertEqual(refreshRepo.totalFetchCalls, 1)
        let recordedRefreshIds = await refreshRecorder.snapshot()
        XCTAssertEqual(recordedRefreshIds, [sessionId])
        XCTAssertFalse(refreshStore.state.isFetching)
        XCTAssertNil(refreshStore.state.errorMessage)
        XCTAssertEqual(refreshStore.state.session?.status, "idle")
        XCTAssertEqual(refreshStore.state.messages.last?.id, assistantItemId)

        let sessionAId = "session-prestart-a"
        let sessionBId = "session-prestart-b"
        let runningA = ProjectSessionSummary(
            id: sessionAId,
            projectId: "299774561c21",
            title: "세션 A",
            status: "running",
            role: "pm"
        )
        let runningB = ProjectSessionSummary(
            id: sessionBId,
            projectId: "299774561c21",
            title: "세션 B",
            status: "running",
            role: "pm"
        )
        let idleDetailB = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: sessionBId,
                projectId: "299774561c21",
                title: "세션 B",
                status: "idle",
                role: "pm"
            ),
            messages: [
                ProjectSessionMessage(id: "u-b", role: .user, content: "질문 B"),
                ProjectSessionMessage(id: "assistant-b", role: .assistant, content: "응답 B")
            ]
        )

        let switchDone = SignalGate()
        let switchRecorder = RequestRecorder()
        let switchRepo = ControlledProjectRepository { _, requestedId in
            await switchRecorder.record(requestedId)
            await switchDone.signal()
            return idleDetailB
        }
        let switchStore = AppStores.makeProjectSessionStore(projectRepo: switchRepo)
        switchStore.send(.open(sessionId: sessionAId, projectName: "agentflow-desk", cachedSession: runningA))
        switchStore.send(.open(sessionId: sessionBId, projectName: "agentflow-desk", cachedSession: runningB))

        await switchDone.wait()
        while switchStore.state.isFetching {
            await Task.yield()
        }
        await Task.yield()

        XCTAssertEqual(switchRepo.totalFetchCalls, 1)
        let recordedSwitchIds = await switchRecorder.snapshot()
        XCTAssertEqual(recordedSwitchIds, [sessionBId])
        XCTAssertEqual(switchStore.state.sessionId, sessionBId)
        XCTAssertFalse(switchStore.state.isFetching)
        XCTAssertNil(switchStore.state.errorMessage)
        XCTAssertEqual(switchStore.state.session?.status, "idle")
        XCTAssertEqual(switchStore.state.messages.last?.id, "assistant-b")
    }

    func testOpenRunningCachedSessionPreservesServerUserTimestampForElapsedClock() {
        let reducer = ProjectSessionReducer()
        let runningSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "running",
            role: "pm"
        )
        let opened = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: runningSession)
        )
        XCTAssertNil(opened.state.turnStartedAt)

        let threeMinutesAgo = Date().addingTimeInterval(-180)
        let loaded = reducer.reduce(
            state: opened.state,
            intent: .loaded(
                ProjectSessionDetail(
                    session: runningSession,
                    messages: [ProjectSessionMessage(id: "u-32", role: .user, content: "아", createdAt: threeMinutesAgo)]
                ),
                generation: 1
            )
        )
        XCTAssertEqual(loaded.state.turnStartedAt, threeMinutesAgo)
    }

    func testRealtimeResyncCoalescesWhileFetchingAndDispatchesOneFollowUp() {
        let reducer = ProjectSessionReducer()
        let idleSession = ProjectSessionSummary(id: sessionId, projectId: "p", title: "하잉", status: "idle")
        let opened = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "desk", cachedSession: idleSession)
        )
        XCTAssertTrue(opened.state.isFetching)
        XCTAssertEqual(opened.state.loadGeneration, 1)

        let resync1 = reducer.reduce(state: opened.state, intent: .realtimeResync)
        XCTAssertTrue(resync1.effects.isEmpty)
        XCTAssertTrue(resync1.state.hasPendingResync)
        XCTAssertEqual(resync1.state.loadGeneration, 1)

        let resync2 = reducer.reduce(state: resync1.state, intent: .realtimeResync)
        XCTAssertTrue(resync2.effects.isEmpty)
        XCTAssertTrue(resync2.state.hasPendingResync)
        XCTAssertEqual(resync2.state.loadGeneration, 1)

        let loaded1 = reducer.reduce(
            state: resync2.state,
            intent: .loaded(ProjectSessionDetail(session: idleSession, messages: []), generation: 1)
        )
        XCTAssertFalse(loaded1.state.hasPendingResync)
        XCTAssertTrue(loaded1.state.isFetching)
        XCTAssertEqual(loaded1.state.loadGeneration, 2)
        XCTAssertEqual(loaded1.effects, [.fetchSession(sessionId: sessionId, generation: 2)])

        let loaded2 = reducer.reduce(
            state: loaded1.state,
            intent: .loaded(ProjectSessionDetail(session: idleSession, messages: []), generation: 2)
        )
        XCTAssertFalse(loaded2.state.isFetching)
        XCTAssertTrue(loaded2.effects.isEmpty)
    }

    @MainActor
    func testPostSendAwaitingReplyPollsAtActiveIntervalAndStopsOnceCompleted() async {
        let idleSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "299774561c21",
            title: "하잉",
            status: "idle",
            role: "pm"
        )

        final class Probe: @unchecked Sendable {
            var sleeps: [TimeInterval] = []
            var fetchCount = 0
        }
        let probe = Probe()

        let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { effect, dispatch in
            switch effect {
            case .fetchSession(_, let generation):
                probe.fetchCount += 1
                if probe.fetchCount == 1 {
                    dispatch(.loaded(ProjectSessionDetail(session: idleSession, messages: []), generation: generation))
                } else if probe.fetchCount == 2 {
                    dispatch(
                        .loaded(
                            ProjectSessionDetail(
                                session: idleSession,
                                messages: [ProjectSessionMessage(id: "u-32", role: .user, content: "아")]
                            ),
                            generation: generation
                        )
                    )
                } else {
                    dispatch(
                        .loaded(
                            ProjectSessionDetail(
                                session: idleSession,
                                messages: [
                                    ProjectSessionMessage(id: "u-32", role: .user, content: "아"),
                                    ProjectSessionMessage(id: self.assistantItemId, role: .assistant, content: "완료")
                                ]
                            ),
                            generation: generation
                        )
                    )
                }
            case .postMessage(let sid, let text, let token, _, _, _),
                 .postMessageWithMaterial(let sid, let text, let token, _, _, _, _),
                 .postMessageWithRecall(let sid, let text, let token, _, _, _, _, _):
                dispatch(.messageSent(sessionId: sid, sentText: text, sendToken: token))
            case .compactSession(let sid, _, let token):
                dispatch(.compactSucceeded(sessionId: sid, sendToken: token))
            case .postInterruptSession(let sid):
                dispatch(.sessionInterrupted(sessionId: sid))
            case .postSendQueuedNow(let sid, let messageId):
                dispatch(.queuedMessageSentNow(sessionId: sid, messageId: messageId, remaining: []))
            case .deleteQueuedMessage(let sid, let messageId, let restoredText, let attachmentCount):
                dispatch(.queuedMessageCancelled(sessionId: sid, messageId: messageId, restoredText: restoredText, attachmentCount: attachmentCount, remaining: []))
            case .postStopSubagent(let sid, let itemId, let controlId):
                dispatch(.subagentStopAccepted(sessionId: sid, itemId: itemId, controlId: controlId, status: .requested))
            case .postQuestionResponse(let sid, let requestId, _):
                dispatch(.questionSettled(sessionId: sid, requestId: requestId))
            case .clearRealtimeConnectionId, .cancelPendingStopSubagents:
                break
            }
        }

        store.send(.open(sessionId: sessionId, projectName: "agentflow-desk", cachedSession: idleSession))
        store.send(.updateComposer("아"))
        store.send(.sendMessage)
        XCTAssertEqual(probe.fetchCount, 2)
        XCTAssertTrue(store.state.isAwaitingReply)
        XCTAssertTrue(store.state.isTurnInFlight)
        XCTAssertNotNil(store.state.turnStartedAt)

        let task = Task { @MainActor in
            await ProjectSessionView.runSyncLoop(
                sessionId: sessionId,
                store: store,
                cachedSession: idleSession,
                sleep: { seconds in
                    probe.sleeps.append(seconds)
                    try await Task.sleep(for: .milliseconds(5))
                    if probe.sleeps.count >= 2 {
                        throw CancellationError()
                    }
                }
            )
        }
        await task.value

        XCTAssertEqual(probe.sleeps, [2, 5])
        XCTAssertFalse(store.state.isAwaitingReply)
        XCTAssertFalse(store.state.isTurnInFlight)
        XCTAssertNil(store.state.liveProgressLabel)
        XCTAssertNil(store.state.turnStartedAt)
        XCTAssertEqual(store.state.messages.last?.id, assistantItemId)

        let reducer = ProjectSessionReducer()
        var graceState = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "desk", cachedSession: idleSession)
        ).state
        graceState = reducer.reduce(
            state: graceState,
            intent: .loaded(ProjectSessionDetail(session: idleSession, messages: []), generation: 1)
        ).state
        graceState = reducer.reduce(state: graceState, intent: .updateComposer("ping")).state
        graceState = reducer.reduce(state: graceState, intent: .sendMessage).state
        graceState = reducer.reduce(
            state: graceState,
            intent: .messageSent(sessionId: sessionId, sentText: "ping", sendToken: 1)
        ).state
        let idleWithoutReply = ProjectSessionDetail(
            session: idleSession,
            messages: [ProjectSessionMessage(id: "u-only", role: .user, content: "ping")]
        )
        for pollIndex in 1...ProjectSessionState.maxAwaitingReplyIdlePolls {
            if !graceState.isFetching {
                graceState = reducer.reduce(state: graceState, intent: .refresh).state
            }
            graceState = reducer.reduce(
                state: graceState,
                intent: .loaded(idleWithoutReply, generation: graceState.loadGeneration)
            ).state
            if pollIndex < ProjectSessionState.maxAwaitingReplyIdlePolls {
                XCTAssertTrue(graceState.isAwaitingReply)
            } else {
                XCTAssertFalse(graceState.isAwaitingReply)
                XCTAssertFalse(graceState.isTurnInFlight)
                XCTAssertNil(graceState.turnStartedAt)
            }
        }
    }

    func testChatScrollFollowSnapToLatestReengagesAfterScrollingUp() {
        var follow = ChatScrollFollow()
        follow.userScrolled(distanceFromBottom: 120)
        XCTAssertFalse(follow.shouldFollow(isInteracting: false))
        follow.snapToLatest()
        XCTAssertTrue(follow.shouldFollow(isInteracting: false))
        XCTAssertFalse(follow.shouldFollow(isInteracting: true))
    }

    func testRealtimeWorkspaceParsingAndDeletedArchivedDraftProtection() {
        let frame = """
        {"type":"events","events":[
          {"seq":1,"type":"workflow.run.created","payload":{"botId":"bot-1","workflowRunId":"wf-1"}},
          {"seq":2,"type":"schedule.updated","payload":{"botId":"bot-1","routineId":"r-1"}},
          {"seq":3,"type":"bot.routine.updated","payload":{"botId":"bot-2","routineId":"r-2"}},
          {"seq":4,"type":"automation.run.completed","payload":{"botId":"bot-1"}},
          {"seq":5,"type":"bot.memory.changed","payload":{"botId":"bot-1"}},
          {"seq":6,"type":"bot.dashboard.confirmed","payload":{"botId":"bot-1"}},
          {"seq":7,"type":"connector.updated","payload":{"id":"conn-1"}},
          {"seq":8,"type":"channel_ticket.created","payload":{"actionId":"t-1"}},
          {"seq":9,"type":"personal_action.updated","payload":{"botId":"bot-1"}},
          {"seq":10,"type":"session.tool_approval.requested","payload":{"sessionId":"s-1"}},
          {"seq":11,"type":"session.tool_approval.resolved","payload":{"sessionId":"s-1"}},
          {"seq":12,"type":"session.deleted","payload":{"sessionId":"s-1","projectId":"p-1"}},
          {"seq":13,"type":"project.updated","payload":{"projectId":"p-1"}},
          {"seq":14,"type":"settings.updated","payload":{}},
          {"seq":15,"type":"providers.updated","payload":{"provider":"custom-provider-x","status":"ok"}}
        ]}
        """
        let parsed = DeskRealtimeFrameParser.parseWorkspaceEvents(from: Data(frame.utf8))
        XCTAssertEqual(parsed, [
            .workflow(botId: "bot-1"),
            .schedule(botId: "bot-1"),
            .schedule(botId: "bot-2"),
            .automation(botId: "bot-1"),
            .botMemory(botId: "bot-1"),
            .botDashboard(botId: "bot-1"),
            .connector,
            .channelTicket,
            .personalAction,
            .toolApproval(sessionId: "s-1"),
            .toolApproval(sessionId: "s-1"),
            .sessionLifecycle(projectId: "p-1", sessionId: "s-1", deleted: true),
            .projectUpdated(projectId: "p-1"),
            .settingsUpdated,
            .providersUpdated
        ])

        let deletedFrame = """
        {"seq":20,"type":"session.deleted","payload":{"sessionId":"\(sessionId)","projectId":"p-1"}}
        """
        XCTAssertEqual(
            DeskRealtimeFrameParser.parseSessionEvents(from: Data(deletedFrame.utf8), sessionId: sessionId),
            [.deleted(sessionId: sessionId)]
        )

        let reducer = ProjectSessionReducer()
        let archivedSession = ProjectSessionSummary(
            id: sessionId,
            projectId: "p-1",
            title: "보관됨",
            status: "archived",
            archivedAt: "2026-12-25T00:00:00Z"
        )
        var archivedState = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "P1", cachedSession: archivedSession)
        ).state
        archivedState = reducer.reduce(state: archivedState, intent: .updateComposer("초안 유지")).state
        let blockedArchived = reducer.reduce(state: archivedState, intent: .sendMessage)
        XCTAssertTrue(blockedArchived.effects.isEmpty)
        XCTAssertEqual(blockedArchived.state.composerText, "초안 유지")
        XCTAssertNotNil(blockedArchived.state.errorMessage)

        var deletedState = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: sessionId, projectName: "P1", cachedSession: nil)
        ).state
        deletedState = reducer.reduce(state: deletedState, intent: .updateComposer("삭제 전 초안")).state
        deletedState = reducer.reduce(
            state: deletedState,
            intent: .realtimeFollowupsUpdated(
                sessionId: sessionId,
                followups: SessionFollowups(
                    itemId: "f-1",
                    suggestions: [FollowupSuggestion(prompt: "이어서 점검해 줘")]
                )
            )
        ).state
        XCTAssertNotNil(deletedState.followups)
        deletedState = reducer.reduce(state: deletedState, intent: .realtimeDeleted(sessionId: sessionId)).state
        XCTAssertTrue(deletedState.isDeleted)
        XCTAssertNil(deletedState.followups)
        XCTAssertEqual(deletedState.followupIndex, 0)
        deletedState = reducer.reduce(
            state: deletedState,
            intent: .realtimeFollowupsUpdated(
                sessionId: sessionId,
                followups: SessionFollowups(
                    itemId: "f-2",
                    suggestions: [FollowupSuggestion(prompt: "늦게 온 추천")]
                )
            )
        ).state
        XCTAssertNil(deletedState.followups)
        let blockedDeleted = reducer.reduce(state: deletedState, intent: .sendMessage)
        XCTAssertTrue(blockedDeleted.effects.isEmpty)
        XCTAssertEqual(blockedDeleted.state.composerText, "삭제 전 초안")
        XCTAssertNotNil(blockedDeleted.state.errorMessage)
    }

    func testSideChatBannerPrioritizesUnavailableMessageOverStaleError() {
        let prioritized = ProjectSessionView.sideChatBanner(
            unavailableMessage: "지금 연결 상태나 권한에서는 곁가지 질문을 시작할 수 없어요.",
            sideChatError: "이전 전송 오류"
        )
        XCTAssertEqual(prioritized?.title, "곁가지 질문을 시작할 수 없어요")
        XCTAssertEqual(prioritized?.detail, "지금 연결 상태나 권한에서는 곁가지 질문을 시작할 수 없어요.")
        XCTAssertEqual(prioritized?.identifier, "session-side-chat-unavailable")

        let errorOnly = ProjectSessionView.sideChatBanner(
            unavailableMessage: nil,
            sideChatError: "이전 전송 오류"
        )
        XCTAssertEqual(errorOnly?.title, "곁가지 질문을 보내지 못했어요")
        XCTAssertEqual(errorOnly?.detail, "이전 전송 오류")
        XCTAssertNil(errorOnly?.identifier)
    }
}
