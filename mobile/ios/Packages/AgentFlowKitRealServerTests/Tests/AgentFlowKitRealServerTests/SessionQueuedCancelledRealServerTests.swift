#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class SessionQueuedCancelledRealServerTests: XCTestCase {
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

    private func resolveServerBin() -> String? {
        let env = ProcessInfo.processInfo.environment
        let raw = (env["AFDESK_SERVER_BIN"] ?? env["AF_DESK_SERVER_BIN"])?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard let raw, !raw.isEmpty, FileManager.default.isExecutableFile(atPath: raw) else {
            return nil
        }
        return raw
    }

    private static func requestJSON(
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

    private static func sql(_ dbURL: URL, _ statement: String) throws -> String {
        let process = Process()
        let output = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-bail", "-cmd", ".timeout 10000", dbURL.path, statement]
        process.standardOutput = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, statement)
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func wait(_ message: String, timeoutSeconds: TimeInterval = 20, _ condition: () async throws -> Bool) async throws {
        let limit = Date().addingTimeInterval(timeoutSeconds)
        while Date() < limit {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private func pairPhone(
        baseURL: URL,
        serverToken: String,
        scope: MobileScope
    ) async throws -> (RemoteProfileStore, RemoteHostProfile, LiveAgentFlowRepository, String) {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: serverToken,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        XCTAssertEqual(pairStatus, 200)
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let (exchangeStatus, exchangeBody) = try await Self.requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": code, "scope": scope.rawValue, "deviceName": "iOS \(scope.rawValue)", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        let token = try XCTUnwrap(exchangeBody["sessionToken"] as? String)
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: "\(scope.rawValue)-\(UUID().uuidString)",
            label: "LiveDesk \(scope.rawValue)",
            baseURL: baseURL,
            scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        let repository = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(),
            profileStore: profiles,
            signer: RealServerStubSigner()
        )
        return (profiles, profile, repository, token)
    }

    func testRealServerQueuedTransitionsToSentAndInterruptMapsCancelledWithReadonlyGuard() async throws {
        guard let serverBin = resolveServerBin() else {
            return XCTFail("AFDESK_SERVER_BIN or AF_DESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: serverBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let dbURL = server.homeDir.appendingPathComponent("agentflow.db")
        var cleanupProfiles: [(RemoteProfileStore, String)] = []
        var caught: Error?

        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)

            let (stdProfiles, stdProfile, stdRepo, _) = try await pairPhone(
                baseURL: server.baseURL,
                serverToken: server.token,
                scope: .standard
            )
            cleanupProfiles.append((stdProfiles, stdProfile.id))
            let (roProfiles, roProfile, roRepo, roToken) = try await pairPhone(
                baseURL: server.baseURL,
                serverToken: server.token,
                scope: .readonly
            )
            cleanupProfiles.append((roProfiles, roProfile.id))

            let projectDir = server.rootDir.appendingPathComponent("queued-cancelled-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# queued cancelled\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let (_, projectBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["name": "queued-cancelled", "source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((projectBody["project"] as? [String: Any])?["id"] as? String)

            let (_, created1) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "provider": "codex",
                    "role": "worker",
                    "autonomy": "supervised",
                    "cwd": projectDir.path,
                    "projectId": projectId,
                    "title": "Queued Transition"
                ]
            )
            let sessionId1 = try XCTUnwrap(created1["sessionId"] as? String)

            let (holdStatus1, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId1)/messages"),
                token: server.token,
                body: ["input": ["text": "HOLD_TURN_MARKER"]]
            )
            XCTAssertLessThan(holdStatus1, 300)
            try await wait("첫 턴 실행 진입") {
                FileManager.default.fileExists(atPath: server.holdingFile.path)
            }

            let (queueStatus1, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId1)/messages"),
                token: server.token,
                body: ["input": ["text": "순서 기다리는 질문"]]
            )
            XCTAssertLessThan(queueStatus1, 300)
            try await wait("줄 선 턴 저장") {
                try Self.sql(dbURL, "SELECT COUNT(*) FROM turns WHERE session_id = '\(sessionId1)' AND status = 'queued';") != "0"
            }

            let freshRepo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: stdProfiles,
                signer: RealServerStubSigner()
            )
            let queuedDetail = try await freshRepo.fetchSessionDetail(sessionId: sessionId1)
            let runningStart = try Self.sql(dbURL, "SELECT started_at FROM turns WHERE session_id = '\(sessionId1)' AND status = 'running';")
            XCTAssertEqual(
                try XCTUnwrap(queuedDetail.activeTurnStartedAt).timeIntervalSince1970,
                try XCTUnwrap(HostResourcesFormatter.parseSampledAt(runningStart)).timeIntervalSince1970,
                accuracy: 1
            )
            let queuedMsg = try XCTUnwrap(queuedDetail.messages.first(where: { $0.rawText == "순서 기다리는 질문" }))
            XCTAssertEqual(queuedMsg.turnState, .queued)
            XCTAssertEqual(queuedDetail.messages.last?.id, queuedMsg.id)
            XCTAssertEqual(
                ProjectSessionView.turnStateCaption(for: queuedMsg, isSessionActive: true),
                "답변이 끝나면 이어서 볼게요"
            )

            try Data().write(to: server.releaseFile)
            try await wait("줄 선 턴 완료 전이") {
                let loaded = try await stdRepo.fetchSessionDetail(sessionId: sessionId1)
                return loaded.messages.first(where: { $0.rawText == "순서 기다리는 질문" })?.turnState == .sent
            }
            let sentDetail = try await stdRepo.fetchSessionDetail(sessionId: sessionId1)
            let sentMsg = try XCTUnwrap(sentDetail.messages.first(where: { $0.rawText == "순서 기다리는 질문" }))
            XCTAssertEqual(sentMsg.turnState, .sent)
            XCTAssertNil(ProjectSessionView.turnStateCaption(for: sentMsg, isSessionActive: false))

            try? FileManager.default.removeItem(at: server.holdingFile)
            try? FileManager.default.removeItem(at: server.releaseFile)

            let (_, created2) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "provider": "codex",
                    "role": "worker",
                    "autonomy": "supervised",
                    "cwd": projectDir.path,
                    "projectId": projectId,
                    "title": "Queued Interrupt"
                ]
            )
            let sessionId2 = try XCTUnwrap(created2["sessionId"] as? String)

            let (holdStatus2, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId2)/messages"),
                token: server.token,
                body: ["input": ["text": "HOLD_TURN_MARKER"]]
            )
            XCTAssertLessThan(holdStatus2, 300)
            try await wait("둘째 세션 턴 실행 진입") {
                FileManager.default.fileExists(atPath: server.holdingFile.path)
            }

            let (queueStatus2, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId2)/messages"),
                token: server.token,
                body: ["input": ["text": "취소될 대기 질문"]]
            )
            XCTAssertLessThan(queueStatus2, 300)
            try await wait("둘째 세션 줄 선 턴 저장") {
                try Self.sql(dbURL, "SELECT COUNT(*) FROM turns WHERE session_id = '\(sessionId2)' AND status = 'queued';") != "0"
            }

            let beforeInterrupt = try await stdRepo.fetchSessionDetail(sessionId: sessionId2)
            XCTAssertTrue(beforeInterrupt.messages.contains(where: { $0.rawText == "취소될 대기 질문" && $0.turnState == .queued }))

            _ = try await stdRepo.interruptSession(sessionId: sessionId2)
            try await wait("멈추기 뒤 cancelled 전이") {
                let loaded = try await stdRepo.fetchSessionDetail(sessionId: sessionId2)
                return loaded.messages.contains(where: { $0.rawText == "취소될 대기 질문" && $0.turnState == .cancelled })
            }

            let afterInterruptStd = try await stdRepo.fetchSessionDetail(sessionId: sessionId2)
            let cancelledStd = try XCTUnwrap(afterInterruptStd.messages.first(where: { $0.rawText == "취소될 대기 질문" }))
            XCTAssertEqual(cancelledStd.turnState, .cancelled)
            XCTAssertFalse(cancelledStd.hasAttachments)
            XCTAssertEqual(
                ProjectSessionView.turnStateCaption(for: cancelledStd, isSessionActive: false),
                "보내지 않은 말이에요."
            )

            let reducer = ProjectSessionReducer()
            var uiState = reducer.reduce(
                state: ProjectSessionState(),
                intent: .open(sessionId: sessionId2, projectName: "queued-cancelled", cachedSession: afterInterruptStd.session)
            ).state
            uiState = reducer.reduce(
                state: uiState,
                intent: .loaded(afterInterruptStd, generation: uiState.loadGeneration)
            ).state
            uiState = reducer.reduce(state: uiState, intent: .updateComposer("기존 초안")).state
            XCTAssertTrue(
                ProjectSessionView.canRestoreUnsent(
                    canCompose: true,
                    sessionScope: .standard,
                    disconnected: false,
                    state: uiState,
                    session: afterInterruptStd.session
                )
            )
            let restoreText = try XCTUnwrap(cancelledStd.restorableUnsentText)
            let nextDraft = SessionUnsentDraftPolicy.appendUnsentText(restoreText, to: uiState.composerText)
            let restored = reducer.reduce(state: uiState, intent: .updateComposer(nextDraft))
            XCTAssertEqual(restored.state.composerText, "기존 초안\n취소될 대기 질문")
            XCTAssertTrue(restored.effects.isEmpty)

            let serverAfterRestore = try await stdRepo.fetchSessionDetail(sessionId: sessionId2)
            XCTAssertEqual(serverAfterRestore.messages.map(\.id), afterInterruptStd.messages.map(\.id))
            XCTAssertEqual(serverAfterRestore.messages.map(\.turnState), afterInterruptStd.messages.map(\.turnState))

            let afterInterruptRo = try await roRepo.fetchSessionDetail(sessionId: sessionId2)
            let cancelledRo = try XCTUnwrap(afterInterruptRo.messages.first(where: { $0.rawText == "취소될 대기 질문" }))
            XCTAssertEqual(cancelledRo.turnState, .cancelled)
            XCTAssertEqual(
                ProjectSessionView.turnStateCaption(for: cancelledRo, isSessionActive: false),
                "보내지 않은 말이에요."
            )
            XCTAssertFalse(
                ProjectSessionView.canRestoreUnsent(
                    canCompose: false,
                    sessionScope: .readonly,
                    disconnected: false,
                    state: uiState,
                    session: afterInterruptRo.session
                )
            )
            let (roSendStatus, roSendBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId2)/messages"),
                token: roToken,
                body: ["input": ["text": "서버에서 직접 차단돼야 함"]]
            )
            XCTAssertEqual(roSendStatus, 403)
            XCTAssertEqual((roSendBody["error"] as? [String: Any])?["code"] as? String, "forbidden")

            let (roInterruptStatus, roInterruptBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId2)/interrupt"),
                token: roToken,
                body: [:]
            )
            XCTAssertEqual(roInterruptStatus, 403)
            XCTAssertEqual((roInterruptBody["error"] as? [String: Any])?["code"] as? String, "forbidden")

            await assertRefused("readonly 전송 거절") {
                _ = try await roRepo.sendSessionMessage(sessionId: sessionId2, text: "차단돼야 함")
            }
            await assertRefused("readonly 멈추기 거절") {
                _ = try await roRepo.interruptSession(sessionId: sessionId2)
            }
        } catch {
            caught = error
        }

        try? Data().write(to: server.releaseFile)
        for (profiles, profileId) in cleanupProfiles.reversed() {
            try? await profiles.deleteProfile(id: profileId)
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
