#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private actor SessionAgentsRealtimeCollector {
    private var events: [SessionAgentsStreamEvent] = []
    private var connected = false

    func record(_ event: SessionAgentsStreamEvent) {
        if case .resync = event {
            connected = true
        }
        events.append(event)
    }

    func isConnected() -> Bool {
        connected
    }

    func updatedEvents() -> [SessionAgentsRealtimeEvent] {
        events.compactMap { event in
            if case .updated(let payload) = event {
                return payload
            }
            return nil
        }
    }

    func clearUpdated() {
        events.removeAll { event in
            if case .updated = event { return true }
            return false
        }
    }
}

@MainActor
final class SessionWorkItemsRealServerTests: XCTestCase {
    func testWorkItemsLifecycleIdempotencyReopenConflictAndReadonlyRefusal() async throws {
        try await LiveDesk.run { desk in
            let projectDir = desk.homeDir.appendingPathComponent("work-items-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "work-items-proj",
                "path": projectDir.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? (createdProject["registration"] as? [String: Any])?["projectId"] as? String
                    ?? createdProject["id"] as? String
            )
            let createdSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "provider": "claude",
                "title": "할 일 실서버 시험"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdSession["sessionId"] as? String
                    ?? createdSession["id"] as? String
            )

            let standard = try await desk.pair(.standard)
            let readonly = try await desk.pair(.readonly)
            let standardRepo = LiveSessionWorkItemsRepository(
                api: standard.api,
                profileStore: standard.profiles,
                boundHost: standard.profile
            )
            let readonlyRepo = LiveSessionWorkItemsRepository(
                api: readonly.api,
                profileStore: readonly.profiles,
                boundHost: readonly.profile
            )

            let createKey = "ios-create-real-e2e-1"
            let created = try await standardRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "실서버 할 일 항목",
                    assignee: "담당자",
                    verbatimConstraint: "기존 동작 유지",
                    idempotencyKey: createKey
                )
            )
            XCTAssertEqual(created.workItems.count, 1)
            let item1 = created.workItem
            XCTAssertEqual(item1.status, .open)
            XCTAssertEqual(item1.revision, 1)

            let retried = try await standardRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "실서버 할 일 항목",
                    assignee: "담당자",
                    verbatimConstraint: "기존 동작 유지",
                    idempotencyKey: createKey
                )
            )
            XCTAssertEqual(retried.workItems.count, 1)
            XCTAssertEqual(retried.workItem.id, item1.id)

            let done = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .verifiedDone,
                    evidenceRef: "commit-abc-log",
                    expectedRevision: item1.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: item1.revision,
                        status: .verifiedDone,
                        evidenceRef: "commit-abc-log"
                    )
                )
            )
            XCTAssertEqual(done.workItem.status, .verifiedDone)
            XCTAssertEqual(done.workItem.evidenceRef, "commit-abc-log")

            let reopenedFromDone = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .open,
                    evidenceRef: nil,
                    expectedRevision: done.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: done.workItem.revision,
                        status: .open,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(reopenedFromDone.workItem.status, .open)
            XCTAssertNil(reopenedFromDone.workItem.evidenceRef)

            let dropped = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .droppedByUser,
                    evidenceRef: nil,
                    expectedRevision: reopenedFromDone.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: reopenedFromDone.workItem.revision,
                        status: .droppedByUser,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(dropped.workItem.status, .droppedByUser)

            let reopenedFromDrop = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .open,
                    evidenceRef: nil,
                    expectedRevision: dropped.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: dropped.workItem.revision,
                        status: .open,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(reopenedFromDrop.workItem.status, .open)

            do {
                _ = try await standardRepo.transitionWorkItem(
                    sessionId: sessionId,
                    workItemId: item1.id,
                    input: SessionWorkItemTransitionInput(
                        status: .inProgress,
                        evidenceRef: nil,
                        expectedRevision: 1,
                        idempotencyKey: "ios-stale-rev-e2e-1"
                    )
                )
                XCTFail("Expected stale revision conflict")
            } catch {
                XCTAssertTrue(SessionWorkItemsPolicy.isStaleRevisionConflict(error), "Unexpected error: \(error)")
            }

            do {
                _ = try await readonlyRepo.createWorkItem(
                    sessionId: sessionId,
                    input: SessionWorkItemCreateInput(
                        title: "읽기 전용 거부 확인",
                        assignee: nil,
                        verbatimConstraint: nil,
                        idempotencyKey: "ios-ro-e2e-1"
                    )
                )
                XCTFail("Expected readonly refusal")
            } catch {
                XCTAssertTrue(
                    SessionWorkItemsPolicy.userFacingError(error).contains("읽기 전용")
                        || SessionWorkItemsPolicy.userFacingError(error).contains("권한"),
                    "Unexpected error: \(error)"
                )
            }

            let standardWorkspace = WorkspaceClient(
                api: standard.api,
                profiles: standard.profiles,
                host: standard.profile
            )
            let caps = try await standardWorkspace.sessionCapabilities()
            XCTAssertTrue(caps.supportsSessionAgents)
            XCTAssertTrue(caps.supportsSessionHandoff)

            let agentsThreadId = "b5-thread-\(sessionId)"
            let agentsTurnId = "b5-turn-\(sessionId)"
            let baseTs = "2027-01-02T05:00:00Z"
            var sqlBatch = [
                "INSERT INTO threads(session_id,id,parent_thread_id,title,created_at) VALUES ('\(sessionId)','\(agentsThreadId)',NULL,'root','\(baseTs)');",
                "INSERT INTO turns(session_id,id,thread_id,status,started_at,completed_at) VALUES ('\(sessionId)','\(agentsTurnId)','\(agentsThreadId)','completed','\(baseTs)','\(baseTs)');"
            ]
            for idx in 1...51 {
                let sec = String(format: "%02d", idx % 60)
                let min = String(format: "%02d", idx / 60)
                let ts = "2027-01-02T05:\(min):\(sec)Z"
                let rawJson = #"{"id":"b5-sub-\#(idx)","kind":"subagent","childThreadId":"b5-child-\#(idx)","description":"팀원 \#(idx)","agentType":"worker","model":"claude-sonnet-4-5","status":"completed"}"#
                sqlBatch.append(
                    "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES ('\(sessionId)','b5-sub-\(idx)','\(agentsThreadId)','\(agentsTurnId)',\(idx),'subagent','completed','\(rawJson)','\(ts)','\(ts)');"
                )
            }
            try desk.sql("BEGIN IMMEDIATE; " + sqlBatch.joined(separator: " ") + " COMMIT;")

            let agentsVm = SessionAgentsViewModel()
            await agentsVm.loadInitial(
                sessionId: sessionId,
                hostId: standard.profile.id,
                authContextKey: "b5-auth",
                scope: .past,
                isAvailableNow: { true },
                workspace: standardWorkspace
            )
            XCTAssertEqual(agentsVm.items.count, 50)
            XCTAssertNotNil(agentsVm.currentNextCursor)
            XCTAssertEqual(agentsVm.matchingPage?.scopeCountBadge(for: .past, loadedItemsCount: agentsVm.items.count), "51")
            let firstPageCursor = try XCTUnwrap(agentsVm.currentNextCursor)
            let revBefore52 = try XCTUnwrap(agentsVm.lastRevision)

            await agentsVm.loadMore(
                sessionId: sessionId,
                hostId: standard.profile.id,
                authContextKey: "b5-auth",
                isAvailableNow: { true },
                workspace: standardWorkspace
            )
            XCTAssertEqual(agentsVm.items.count, 51)
            XCTAssertNil(agentsVm.currentNextCursor)

            let agentsRealtime = LiveDeskRoomRealtimeClient(profileStore: standard.profiles)
            let wsCollector = SessionAgentsRealtimeCollector()
            let wsTask = Task {
                for await event in agentsRealtime.streamSessionAgentsEvents(sessionId: sessionId) {
                    await wsCollector.record(event)
                    if case .updated = event {
                        await agentsVm.handleRealtimeEvent(
                            event,
                            sessionId: sessionId,
                            hostId: standard.profile.id,
                            authContextKey: "b5-auth",
                            isAvailableNow: { true },
                            workspace: standardWorkspace
                        )
                    }
                }
            }
            defer { wsTask.cancel() }

            try await desk.wait("session_agents WS 연결 완료") {
                await wsCollector.isConnected()
            }
            try await desk.call("PATCH", "/api/sessions/\(sessionId)", ["title": "Batch5 Baseline"])
            try await Task.sleep(for: .milliseconds(250))
            await wsCollector.clearUpdated()

            let ts52 = "2027-01-02T05:09:52Z"
            let rawJson52 = #"{"id":"b5-sub-52","kind":"subagent","childThreadId":"b5-child-52","description":"팀원 52","agentType":"worker","model":"claude-sonnet-4-5","status":"completed"}"#
            try desk.sql(
                "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES ('\(sessionId)','b5-sub-52','\(agentsThreadId)','\(agentsTurnId)',52,'subagent','completed','\(rawJson52)','\(ts52)','\(ts52)');"
            )

            await assertRefused("오래된 커서 409 거절", codes: ["agents_cursor_stale"]) {
                _ = try await standardWorkspace.fetchSessionAgents(
                    sessionId: sessionId,
                    scope: .past,
                    limit: 50,
                    cursor: firstPageCursor
                )
            }

            try await desk.call("PATCH", "/api/sessions/\(sessionId)", ["title": "Batch5 Realtime"])
            try await desk.wait("실소켓 WS session_agents 프레임 수신 및 ViewModel 갱신") {
                let updates = await wsCollector.updatedEvents()
                let hasNewRev = updates.contains { $0.sessionId == sessionId && $0.revision != revBefore52 }
                return hasNewRev && agentsVm.lastRevision != revBefore52 && agentsVm.matchingPage?.counts?.past == 52
            }

            let readonlySpoofed = try await desk.pair(.readonly, shownAs: .standard)
            let readonlySpoofedWorkspace = WorkspaceClient(
                api: readonlySpoofed.api,
                profiles: readonlySpoofed.profiles,
                host: readonlySpoofed.profile
            )
            await assertRefused("mobile:readonly 컨텍스트 인계 403 거절", codes: ["readonly_forbidden", "forbidden"]) {
                _ = try await readonlySpoofedWorkspace.performSessionContextHandoff(
                    sessionId: sessionId,
                    request: ContextHandoffRequest(provider: "claude", model: "model-b")
                )
            }

            do {
                let badApi = AgentFlowAPIClient()
                let _: SnapshotResponseDTO = try await badApi.post(
                    baseURL: desk.baseURL,
                    path: "/api/sessions/\(sessionId)/context-handoff",
                    body: ContextHandoffRequest(provider: "claude", model: "model-b"),
                    bearerToken: "invalid-token-b5"
                )
                XCTFail("Expected 401 unauthorized")
            } catch DomainError.unauthorized {
            } catch {
                XCTFail("Expected DomainError.unauthorized, got \(error)")
            }

            let syntheticSecret = ["sk", "ant", "api03", "TestSecretValue1234567890abcdefghij"].joined(separator: "-")
            await assertRefused("비밀 포함 인계 메모 400 secret_detected", codes: ["secret_detected"]) {
                _ = try await standardWorkspace.performSessionContextHandoff(
                    sessionId: sessionId,
                    request: ContextHandoffRequest(
                        provider: "claude",
                        model: "model-b",
                        note: "token=\(syntheticSecret)"
                    )
                )
            }

            try desk.sql("UPDATE sessions SET status='running' WHERE id='\(sessionId)';")
            await assertRefused("진행 중 턴 409 turn_running", codes: ["turn_running"]) {
                _ = try await standardWorkspace.performSessionContextHandoff(
                    sessionId: sessionId,
                    request: ContextHandoffRequest(provider: "claude", model: "model-b")
                )
            }
            try desk.sql("UPDATE sessions SET status='idle' WHERE id='\(sessionId)';")

            await assertRefused("모바일 프로바이더 전환 비허용 403", codes: ["mobile_account_switch_forbidden"]) {
                _ = try await standardWorkspace.performSessionContextHandoff(
                    sessionId: sessionId,
                    request: ContextHandoffRequest(provider: "codex", model: "gpt-5.4")
                )
            }

            try await desk.call(
                "PATCH",
                "/api/settings",
                [
                    "providers": [
                        "allowlist": [
                            ["provider": "claude", "account": "default", "model": "model-a"],
                            ["provider": "claude", "account": "default", "model": "model-b"],
                            ["provider": "claude", "account": "default", "model": "model-c"],
                            ["provider": "claude", "account": "default", "model": "model-d"]
                        ]
                    ]
                ]
            )
            let hop1 = try await standardWorkspace.performSessionContextHandoff(
                sessionId: sessionId,
                request: ContextHandoffRequest(provider: "claude", model: "model-b", note: "1차 인계")
            )
            XCTAssertEqual(hop1.contextHandoff.seqIndex, 1)
            XCTAssertEqual(hop1.contextHandoff.sources.count, 1)
            XCTAssertEqual(hop1.contextHandoff.target.model, "model-b")

            await assertRefused("동일 모델 재요청 400 handoff_no_change", codes: ["handoff_no_change"]) {
                _ = try await standardWorkspace.performSessionContextHandoff(
                    sessionId: sessionId,
                    request: ContextHandoffRequest(provider: "claude", model: "model-b")
                )
            }

            let hop2 = try await standardWorkspace.performSessionContextHandoff(
                sessionId: sessionId,
                request: ContextHandoffRequest(provider: "claude", model: "model-c")
            )
            XCTAssertEqual(hop2.contextHandoff.seqIndex, 2)
            XCTAssertEqual(hop2.contextHandoff.sources.count, 2)

            let hop3 = try await standardWorkspace.performSessionContextHandoff(
                sessionId: sessionId,
                request: ContextHandoffRequest(provider: "claude", model: "model-d")
            )
            XCTAssertEqual(hop3.contextHandoff.seqIndex, 3)
            XCTAssertEqual(hop3.contextHandoff.sources.count, 3)
            XCTAssertEqual(hop3.contextHandoff.allHops.count, 4)
            XCTAssertEqual(hop3.contextHandoff.target.model, "model-d")
            XCTAssertEqual(hop3.noticeMessage?.noticeCode, ContextHandoffContract.noticeCode)
            XCTAssertTrue(hop3.contextHandoff.allHops.allSatisfy { $0.accountDisplayName == nil })

            let detailAfterHandoff = try await standard.repository().fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detailAfterHandoff.session.contextHandoff?.seqIndex, 3)
            XCTAssertTrue(detailAfterHandoff.messages.contains { $0.isNotice && $0.noticeCode == ContextHandoffContract.noticeCode })

            let explicitNullResult = try await standardWorkspace.performSessionContextHandoff(
                sessionId: sessionId,
                request: ContextHandoffRequest(provider: "claude", model: "model-a", accountPatch: .explicitNull)
            )
            XCTAssertEqual(explicitNullResult.contextHandoff.seqIndex, 4)
            XCTAssertNil(explicitNullResult.session.accountId)

            let forkRepoDir = desk.homeDir.appendingPathComponent("fork-git-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: forkRepoDir, withIntermediateDirectories: true)
            try "readme\n".write(to: forkRepoDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            for gitArgs in [
                ["init"],
                ["config", "user.name", "Test"],
                ["config", "user.email", "test@example.com"],
                ["add", "README.md"],
                ["commit", "-m", "init"]
            ] {
                let proc = Process()
                proc.executableURL = URL(fileURLWithPath: "/usr/bin/git")
                proc.currentDirectoryURL = forkRepoDir
                proc.arguments = gitArgs
                try proc.run()
                proc.waitUntilExit()
                XCTAssertEqual(proc.terminationStatus, 0)
            }
            let createdForkProject = try await desk.call("POST", "/api/projects", [
                "name": "fork-git-proj",
                "path": forkRepoDir.path
            ])
            let forkProjectId = try XCTUnwrap(
                (createdForkProject["project"] as? [String: Any])?["id"] as? String
                    ?? createdForkProject["id"] as? String
            )
            let agentForkSource = try await desk.call("POST", "/api/sessions", [
                "projectId": forkProjectId,
                "provider": "claude",
                "role": "agent",
                "title": "포크 호환 시험"
            ])
            let forkSourceId = try XCTUnwrap(
                (agentForkSource["session"] as? [String: Any])?["id"] as? String
                    ?? agentForkSource["sessionId"] as? String
                    ?? agentForkSource["id"] as? String
            )
            let forkThreadId = "b5-fork-thread-\(forkSourceId)"
            let forkTurnId = "b5-fork-turn-\(forkSourceId)"
            let forkMsgJson = #"{"id":"b5-fork-msg-1","kind":"user_message","text":"이전 작업 요약"}"#
            try desk.sql(
                "BEGIN IMMEDIATE; " +
                "INSERT INTO threads(session_id,id,parent_thread_id,title,created_at) VALUES ('\(forkSourceId)','\(forkThreadId)',NULL,'root','\(baseTs)'); " +
                "INSERT INTO turns(session_id,id,thread_id,status,started_at,completed_at) VALUES ('\(forkSourceId)','\(forkTurnId)','\(forkThreadId)','completed','\(baseTs)','\(baseTs)'); " +
                "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES ('\(forkSourceId)','b5-fork-msg-1','\(forkThreadId)','\(forkTurnId)',1,'user_message','completed','\(forkMsgJson)','\(baseTs)','\(baseTs)'); " +
                "COMMIT;"
            )
            let forkReply = try await desk.call("POST", "/api/sessions/\(forkSourceId)/handoff", ["provider": "claude", "model": "model-d"])
            let forkedSessionId = try XCTUnwrap(forkReply["sessionId"] as? String)
            XCTAssertFalse(forkedSessionId.isEmpty)
            XCTAssertNotEqual(forkedSessionId, forkSourceId)

            _ = try await desk.call("POST", "/api/sessions/\(forkSourceId)/archive")
            await assertRefused("보관 세션 409 session_archived", codes: ["session_archived"]) {
                _ = try await standardWorkspace.performSessionContextHandoff(
                    sessionId: forkSourceId,
                    request: ContextHandoffRequest(provider: "claude", model: "model-b")
                )
            }

            let pagedCreated = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "provider": "claude",
                "title": "R2 Earlier Turns Pagination"
            ])
            let pagedSessionId = try XCTUnwrap(
                (pagedCreated["session"] as? [String: Any])?["id"] as? String
                    ?? pagedCreated["sessionId"] as? String
                    ?? pagedCreated["id"] as? String
            )
            let pagedThreadId = "r2-page-thread-\(pagedSessionId)"
            var pageSql = [
                "INSERT INTO threads(session_id,id,parent_thread_id,title,created_at) VALUES ('\(pagedSessionId)','\(pagedThreadId)',NULL,'root','2027-01-02T04:00:00Z');",
                "UPDATE sessions SET root_thread_id='\(pagedThreadId)' WHERE id='\(pagedSessionId)';"
            ]
            for turnNum in 1...25 {
                let sec = String(format: "%02d", turnNum)
                let ts = "2027-01-02T04:00:\(sec)Z"
                let turnId = String(format: "r2-turn-%02d", turnNum)
                let msgId = String(format: "r2-msg-%02d", turnNum)
                let msgJson = #"{"id":"\#(msgId)","kind":"user_message","text":"턴 \#(turnNum)"}"#
                pageSql.append(
                    "INSERT INTO turns(session_id,id,thread_id,status,started_at,completed_at) VALUES ('\(pagedSessionId)','\(turnId)','\(pagedThreadId)','completed','\(ts)','\(ts)');"
                )
                pageSql.append(
                    "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES ('\(pagedSessionId)','\(msgId)','\(pagedThreadId)','\(turnId)',\(turnNum),'user_message','completed','\(msgJson)','\(ts)','\(ts)');"
                )
            }
            try desk.sql("BEGIN IMMEDIATE; " + pageSql.joined(separator: " ") + " COMMIT;")

            let stdRepo = standard.repository()
            let initialPage = try await stdRepo.fetchSessionDetail(sessionId: pagedSessionId)
            XCTAssertTrue(initialPage.hasMoreTurns)
            XCTAssertGreaterThanOrEqual(initialPage.earlierTurns, 5)
            let oldestTurnId = try XCTUnwrap(initialPage.oldestTurnId)
            let earlierPage = try await stdRepo.fetchEarlierTurns(sessionId: pagedSessionId, beforeTurnId: oldestTurnId)
            XCTAssertFalse(earlierPage.messages.isEmpty)
            XCTAssertFalse(earlierPage.hasMoreTurns)

            let reducer = ProjectSessionReducer()
            var pagedState = ProjectSessionState(sessionId: pagedSessionId, projectName: "work-items-proj")
            pagedState = reducer.reduce(state: pagedState, intent: .loaded(initialPage, generation: pagedState.loadGeneration)).state
            XCTAssertTrue(pagedState.earlierTurnsState.hasMore)
            let reqEarlier = reducer.reduce(state: pagedState, intent: .loadEarlierTurns)
            pagedState = reqEarlier.state
            XCTAssertTrue(pagedState.earlierTurnsState.isLoading)
            pagedState = reducer.reduce(
                state: pagedState,
                intent: .earlierTurnsLoaded(
                    sessionId: pagedSessionId,
                    cursor: oldestTurnId,
                    olderMessages: earlierPage.messages,
                    hasMoreTurns: earlierPage.hasMoreTurns,
                    earlierTurns: earlierPage.earlierTurns,
                    nextOldestTurnId: earlierPage.oldestTurnId
                )
            ).state
            XCTAssertEqual(pagedState.earlierTurnsState, .end)
            XCTAssertEqual(pagedState.messages.count, 25)
            let afterRefresh = reducer.reduce(state: pagedState, intent: .loaded(initialPage, generation: pagedState.loadGeneration)).state
            XCTAssertEqual(afterRefresh.messages.count, 25)
            XCTAssertEqual(afterRefresh.earlierTurnsState, .end)
        }
    }
}
#endif
