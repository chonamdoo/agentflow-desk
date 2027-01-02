@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SubagentStopRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    static func pairMobileToken(
        baseURL: URL,
        ownerToken: String,
        scope: String,
        deviceName: String
    ) async throws -> String {
        let (pairStatus, pairBody) = try await requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: ownerToken,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200)
        let pairCode = try XCTUnwrap(pairBody["code"] as? String)
        let (exStatus, exBody) = try await requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": pairCode,
                "scope": scope,
                "deviceName": deviceName,
                "platform": "ios"
            ]
        )
        XCTAssertEqual(exStatus, 200)
        let mobileToken = try XCTUnwrap(exBody["sessionToken"] as? String)
        XCTAssertTrue(mobileToken.hasPrefix("cds_"))
        return mobileToken
    }

    private static func fakeClaudeSubagentScript(releaseFilePath: String, logFilePath: String) -> String {
        """
        #!/usr/bin/env python3
        import json, os, select, sys, time

        if "--version" in sys.argv[1:]:
            print("2.1.353 (Claude Code)")
            sys.exit(0)
        if len(sys.argv) >= 3 and sys.argv[1] == "auth" and sys.argv[2] == "status":
            print(json.dumps({"loggedIn": True, "authMethod": "oauth"}))
            sys.exit(0)

        release_path = \(String(reflecting: releaseFilePath))
        log_path = \(String(reflecting: logFilePath))

        def emit(obj):
            sys.stdout.write(json.dumps(obj) + "\\n")
            sys.stdout.flush()

        if "--input-format" in sys.argv[1:]:
            _ = sys.stdin.readline()

        for cid in ["child1", "child2"]:
            emit({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": cid, "name": "Agent", "input": {"description": f"Worker {cid}"}}]}})
        for cid in ["child1", "child2"]:
            emit({"type": "system", "subtype": "task_started", "task_id": f"task-{cid}", "tool_use_id": cid, "task_type": "local_agent", "description": f"Worker {cid}"})

        stopped = set()
        if "--input-format" in sys.argv[1:]:
            deadline = time.time() + 25.0
            while time.time() < deadline:
                if os.path.exists(release_path):
                    break
                rlist, _, _ = select.select([sys.stdin], [], [], 0.05)
                if not rlist:
                    continue
                line = sys.stdin.readline()
                if not line:
                    break
                try:
                    msg = json.loads(line)
                except Exception:
                    continue
                if msg.get("type") == "control_request":
                    req = msg.get("request", {})
                    if req.get("subtype") == "stop_task":
                        req_id = msg.get("request_id", "")
                        tid = req.get("task_id", "")
                        with open(log_path, "a", encoding="utf-8") as f:
                            f.write(json.dumps({"request_id": req_id, "task_id": tid}) + "\\n")
                        emit({"type": "control_response", "response": {"subtype": "success", "request_id": req_id, "response": {}}})
                        if tid.startswith("task-"):
                            cid = tid[len("task-"):]
                            stopped.add(cid)
                            emit({"type": "system", "subtype": "task_notification", "task_id": tid, "tool_use_id": cid, "status": "stopped", "summary": "Stopped by operator"})

        for cid in ["child1", "child2"]:
            if cid not in stopped:
                emit({"type": "system", "subtype": "task_notification", "task_id": f"task-{cid}", "tool_use_id": cid, "status": "completed", "summary": f"Completed {cid}"})
        emit({"type": "assistant", "message": {"content": [{"type": "text", "text": "Parent finished cleanly"}]}})
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "Parent finished cleanly", "session_id": "claude-ios-real"})
        """
    }

    @MainActor
    func testLiveSubagentStopEndToEndStopsOnlyTargetChildAndPreservesSiblingAndParent() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-subagent-e2e-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.removeItem(at: workDir)
        }
        let releasePath = workDir.appendingPathComponent("release").path
        let logPath = workDir.appendingPathComponent("stop_requests.jsonl").path
        let script = Self.fakeClaudeSubagentScript(releaseFilePath: releasePath, logFilePath: logPath)

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir,
            providerScriptOverride: script
        )

        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)

            let (projStatus, projBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: [
                    "name": "iOS Subagent E2E Project",
                    "path": workDir.path
                ]
            )
            XCTAssertLessThan(projStatus, 300)
            let projectId = try XCTUnwrap(
                ((projBody["project"] as? [String: Any])?["id"] as? String)
                    ?? (projBody["id"] as? String)
            )

            let (sessStatus, sessBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "cwd": workDir.path,
                    "title": "Subagent Parent E2E",
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "supervised"
                ]
            )
            XCTAssertLessThan(sessStatus, 300)
            let sessionId = try XCTUnwrap(
                ((sessBody["session"] as? [String: Any])?["id"] as? String)
                    ?? (sessBody["id"] as? String)
            )

            let standardToken = try await Self.pairMobileToken(
                baseURL: server.baseURL,
                ownerToken: server.token,
                scope: "mobile:standard",
                deviceName: "iOS Standard E2E"
            )
            let readonlyToken = try await Self.pairMobileToken(
                baseURL: server.baseURL,
                ownerToken: server.token,
                scope: "mobile:readonly",
                deviceName: "iOS Readonly E2E"
            )

            let roTokenStore = RealServerTokenStore()
            let roConnectionIdStore = RealtimeConnectionIdStore()
            let roApiClient = AgentFlowAPIClient(connectionIdStore: roConnectionIdStore)
            let roProfileStore = RemoteProfileStore(tokenStore: roTokenStore, apiClient: roApiClient)
            let roProfile = RemoteHostProfile(
                id: "ro-\(server.baseURL.absoluteString)",
                label: "ReadOnly",
                baseURL: server.baseURL,
                scope: .readonly
            )
            try await roProfileStore.saveProfile(roProfile, bearerToken: readonlyToken)
            _ = try await roProfileStore.selectProfile(id: roProfile.id)
            let roRepo = LiveAgentFlowRepository(
                apiClient: roApiClient,
                profileStore: roProfileStore,
                signer: RealServerStubSigner()
            )

            let stdTokenStore = RealServerTokenStore()
            let stdConnectionIdStore = RealtimeConnectionIdStore()
            let stdApiClient = AgentFlowAPIClient(connectionIdStore: stdConnectionIdStore)
            let stdProfileStore = RemoteProfileStore(tokenStore: stdTokenStore, apiClient: stdApiClient)
            let stdProfile = RemoteHostProfile(
                id: "std-\(server.baseURL.absoluteString)",
                label: "Standard",
                baseURL: server.baseURL,
                scope: .standard
            )
            try await stdProfileStore.saveProfile(stdProfile, bearerToken: standardToken)
            _ = try await stdProfileStore.selectProfile(id: stdProfile.id)
            let stdRepo = LiveAgentFlowRepository(
                apiClient: stdApiClient,
                profileStore: stdProfileStore,
                signer: RealServerStubSigner()
            )
            let stdRealtimeClient = LiveDeskRoomRealtimeClient(
                profileStore: stdProfileStore,
                connectionIdStore: stdConnectionIdStore
            )
            let realtimeTask = Task {
                for await _ in stdRealtimeClient.streamSessionEvents(sessionId: sessionId) {
                    if Task.isCancelled { break }
                }
            }
            defer {
                realtimeTask.cancel()
            }

            _ = try await stdRepo.sendSessionMessage(sessionId: sessionId, text: "Run two parallel children", model: nil)

            var controllablePair: (SessionObservedSubagent, SessionObservedSubagent)?
            var lastDetail: ProjectSessionDetail?
            let waitDeadline = Date().addingTimeInterval(15.0)
            while Date() < waitDeadline {
                let detail = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
                lastDetail = detail
                let running = detail.observedSubagents.filter { $0.status == .running && $0.effectiveControlId != nil }
                if let c1 = running.first(where: { $0.childThreadId == "child1" }),
                   let c2 = running.first(where: { $0.childThreadId == "child2" }) {
                    controllablePair = (c1, c2)
                    break
                }
                try await Task.sleep(for: .milliseconds(100))
            }

            let (child1, child2) = try XCTUnwrap(
                controllablePair,
                "Expected two controllable running subagents; lastStatus=\(lastDetail?.session.status ?? "nil"), count=\(lastDetail?.observedSubagents.count ?? 0)"
            )
            let child1ControlId = try XCTUnwrap(child1.effectiveControlId)
            let child2ControlId = try XCTUnwrap(child2.effectiveControlId)
            XCTAssertNotEqual(child1ControlId, child2ControlId)

            let stdWorkspace = WorkspaceClient(api: stdApiClient, profiles: stdProfileStore, host: stdProfile)
            let liveAgentsPage = try await stdWorkspace.fetchSessionAgents(sessionId: sessionId, scope: .active)
            let child1Agent = try XCTUnwrap(liveAgentsPage.items.first { item in
                if case .teammate(_, let threadId, _, let itemId) = item.target {
                    return threadId == "child1" || itemId == child1.id
                }
                return false
            })
            var liveSessionState = ProjectSessionState(sessionId: sessionId, projectName: "iOS Subagent E2E Project")
            liveSessionState.observedSubagents = [child1, child2]
            let enabledProviders = ProviderDirectory([
                ProviderEntry(id: ProviderId("claude"), displayName: "Claude", subagentStop: true)
            ], isReceived: true)
            let disabledProviders = ProviderDirectory([
                ProviderEntry(id: ProviderId("claude"), displayName: "Claude", subagentStop: false)
            ], isReceived: true)
            let unknownProviders = ProviderDirectory([
                ProviderEntry(id: ProviderId("claude"), displayName: "Claude", subagentStop: nil)
            ], isReceived: true)
            XCTAssertEqual(
                OverviewAgentsSheet.resolveStoppableControlItemId(
                    for: child1Agent,
                    activeSessionId: sessionId,
                    sessionState: liveSessionState,
                    fallbackProvider: "claude",
                    providers: enabledProviders,
                    sessionScope: .standard,
                    estopActive: false,
                    hostMode: .normal,
                    connectionAllowsControl: true,
                    parentTurnActive: true
                ),
                child1.id
            )
            XCTAssertNil(
                OverviewAgentsSheet.resolveStoppableControlItemId(
                    for: child1Agent,
                    activeSessionId: sessionId,
                    sessionState: liveSessionState,
                    fallbackProvider: "claude",
                    providers: disabledProviders,
                    sessionScope: .standard,
                    estopActive: false,
                    hostMode: .normal,
                    connectionAllowsControl: true,
                    parentTurnActive: true
                )
            )
            XCTAssertNil(
                OverviewAgentsSheet.resolveStoppableControlItemId(
                    for: child1Agent,
                    activeSessionId: sessionId,
                    sessionState: liveSessionState,
                    fallbackProvider: "claude",
                    providers: unknownProviders,
                    sessionScope: .standard,
                    estopActive: false,
                    hostMode: .normal,
                    connectionAllowsControl: true,
                    parentTurnActive: true
                )
            )
            XCTAssertNil(
                OverviewAgentsSheet.resolveStoppableControlItemId(
                    for: child1Agent,
                    activeSessionId: sessionId,
                    sessionState: liveSessionState,
                    fallbackProvider: "claude",
                    providers: enabledProviders,
                    sessionScope: .readonly,
                    estopActive: false,
                    hostMode: .normal,
                    connectionAllowsControl: false,
                    parentTurnActive: true
                )
            )

            let roDetail = try await roRepo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(roDetail.observedSubagents.count, 2)
            for child in roDetail.observedSubagents {
                XCTAssertFalse(child.controllable)
                XCTAssertNil(child.effectiveControlId)
            }

            do {
                _ = try await roRepo.stopSubagent(sessionId: sessionId, itemId: child1.id, controlId: child1ControlId)
                XCTFail("Expected readonly profile to fail closed locally")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }

            let (roHttpStatus, roHttpBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/subagents/stop"),
                token: readonlyToken,
                body: ["itemId": child1.id, "controlId": child1ControlId]
            )
            XCTAssertEqual(roHttpStatus, 403)
            XCTAssertEqual((roHttpBody["error"] as? [String: Any])?["code"] as? String, "forbidden")

            let stopOutcome = try await stdRepo.stopSubagent(
                sessionId: sessionId,
                itemId: child1.id,
                controlId: child1ControlId
            )
            XCTAssertEqual(stopOutcome, .requested)

            var child1Stopped = false
            let stopDeadline = Date().addingTimeInterval(10.0)
            while Date() < stopDeadline {
                let detail = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
                if detail.observedSubagents.first(where: { $0.id == child1.id })?.status == .stopped {
                    child1Stopped = true
                    break
                }
                try await Task.sleep(for: .milliseconds(100))
            }
            XCTAssertTrue(child1Stopped, "Expected child1 to transition to stopped")

            try "go\n".write(toFile: releasePath, atomically: true, encoding: .utf8)

            var finalDetail: ProjectSessionDetail?
            let doneDeadline = Date().addingTimeInterval(15.0)
            while Date() < doneDeadline {
                let detail = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
                let c1 = detail.observedSubagents.first(where: { $0.id == child1.id })
                let c2 = detail.observedSubagents.first(where: { $0.id == child2.id })
                if c1?.status == .stopped,
                   c2?.status == .completed,
                   !detail.session.isActiveTurn {
                    finalDetail = detail
                    break
                }
                try await Task.sleep(for: .milliseconds(100))
            }

            let settled = try XCTUnwrap(finalDetail, "Expected child1 stopped, child2 completed, and parent finished cleanly")
            XCTAssertNil(settled.observedSubagents.first(where: { $0.id == child1.id })?.effectiveControlId)
            XCTAssertNil(settled.observedSubagents.first(where: { $0.id == child2.id })?.effectiveControlId)

            do {
                _ = try await stdRepo.stopSubagent(sessionId: sessionId, itemId: child1.id, controlId: child1ControlId)
                XCTFail("Expected 409 subagent_stale after child1 terminated")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, "subagent_stale")
            }

            let logText = try String(contentsOfFile: logPath, encoding: .utf8)
            let logLines = logText.split(whereSeparator: \.isNewline)
            XCTAssertEqual(logLines.count, 1, "Expected exactly 1 stop_task dispatch for child1")
            XCTAssertTrue(logText.contains("task-child1"))
            XCTAssertFalse(logText.contains("task-child2"))

            await server.stop()
        } catch {
            try? "go\n".write(toFile: releasePath, atomically: true, encoding: .utf8)
            await server.stop()
            throw error
        }
    }
}
#endif
