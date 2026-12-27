#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

@MainActor
final class IosCloseoutRealServerTests: XCTestCase {
    func testCompositionsConflictAndReadonlyRefusalsAndSessionDetailAgainstRealServer() async throws {
        try await LiveDesk.run { desk in
            let tempRoot = FileManager.default.temporaryDirectory
                .appendingPathComponent("af-ios-closeout-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: tempRoot) }

            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "ios-closeout",
                "path": tempRoot.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? createdProject["id"] as? String
            )

            let createdSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "title": "closeout-session"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdSession["id"] as? String
            )

            let standard = try await desk.pair(.standard)
            let readonly = try await desk.pair(.readonly)

            let standardWorkspace = WorkspaceClient(api: standard.api, profiles: standard.profiles, host: standard.profile)
            let compClient = standardWorkspace.workflowCompositionClient()

            let list = try await compClient.list(projectId: projectId)
            XCTAssertFalse(list.builtins.isEmpty)
            let firstBuiltin = try XCTUnwrap(list.builtins.first)
            XCTAssertFalse(firstBuiltin.effectiveSelector.isEmpty)
            XCTAssertTrue(firstBuiltin.isBuiltin)

            let detail = try await standard.repository().fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.session.id, sessionId)

            let archived = try await standardWorkspace.setArchivedOutcome(
                true,
                session: detail.session
            )
            XCTAssertTrue(archived.session.isArchived)

            let roWorkspace = WorkspaceClient(api: readonly.api, profiles: readonly.profiles, host: readonly.profile)
            do {
                _ = try await roWorkspace.commitSessionGit(
                    sessionId: sessionId,
                    request: SessionGitCommitRequest(message: "should fail")
                )
                XCTFail("readonly commit must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let roCompClient = roWorkspace.workflowCompositionClient()
            do {
                _ = try await roCompClient.save(
                    projectId: projectId,
                    id: "ro-flow",
                    yaml: "version: 2\n",
                    expectedSha256: nil
                )
                XCTFail("readonly save must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let compDir = tempRoot
                .appendingPathComponent(".agent-flow", isDirectory: true)
                .appendingPathComponent("compositions", isDirectory: true)
            try FileManager.default.createDirectory(at: compDir, withIntermediateDirectories: true)
            try Data("version: 2\n".utf8).write(to: compDir.appendingPathComponent("existing-flow.yaml"))

            var conflictStatus = 0
            var conflictCode = ""
            var putReq = URLRequest(url: desk.baseURL.appendingPathComponent("/api/af/compositions/existing-flow"))
            putReq.httpMethod = "PUT"
            putReq.setValue("Bearer \(desk.token)", forHTTPHeaderField: "Authorization")
            putReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
            putReq.httpBody = try JSONSerialization.data(withJSONObject: [
                "project": projectId,
                "yaml": "version: 2\n",
                "expectedSha256": NSNull()
            ])
            let (putData, resp) = try await URLSession.shared.data(for: putReq)
            conflictStatus = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if let obj = try? JSONSerialization.jsonObject(with: putData) as? [String: Any],
               let err = obj["error"] as? [String: Any],
               let code = err["code"] as? String {
                conflictCode = code
            }
            XCTAssertEqual(conflictStatus, 409)
            XCTAssertEqual(conflictCode, "composition_conflict")

            do {
                _ = try await compClient.save(
                    projectId: projectId,
                    id: "existing-flow",
                    yaml: "version: 2\n",
                    expectedSha256: nil
                )
                XCTFail("creating over existing file with expectedSha256: null must fail with 409")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "composition_conflict")
            }

            let ghLinks = try await standardWorkspace.fetchSessionGitHubLinks(sessionId: sessionId, projectId: projectId)
            XCTAssertNil(ghLinks.linkedPr)
            let projectPrs = try await standardWorkspace.fetchProjectGitHubPrs(projectId: projectId)
            XCTAssertTrue(projectPrs.isEmpty)
        }
    }

    func testPromoteCheckpointsRestoreAndUnarchiveQueueCloseoutAgainstRealServer() async throws {
        try await LiveDesk.run { desk in
            let tempRoot = FileManager.default.temporaryDirectory
                .appendingPathComponent("af-ios-2878-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: tempRoot) }

            let standard = try await desk.pair(.standard)
            let readonly = try await desk.pair(.readonly)
            let stdWorkspace = WorkspaceClient(api: standard.api, profiles: standard.profiles, host: standard.profile)
            let roWorkspace = WorkspaceClient(api: readonly.api, profiles: readonly.profiles, host: readonly.profile)

            let caps = try await stdWorkspace.sessionCapabilities()
            XCTAssertTrue(caps.supportsPromote)
            XCTAssertTrue(caps.supportsCheckpoints)

            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "ios-2878-proj",
                "path": tempRoot.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? createdProject["id"] as? String
            )
            let createdProjectSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "role": "agent",
                "autonomy": "supervised",
                "cwd": tempRoot.path,
                "title": "coding-session"
            ])
            let projectSessionId = try XCTUnwrap(
                (createdProjectSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdProjectSession["id"] as? String
            )

            let createdEveryday = try await desk.call("POST", "/api/sessions", [
                "role": "agent",
                "sessionMode": "ideation",
                "title": "think-note-ios"
            ])
            let everydaySessionId = try XCTUnwrap(
                (createdEveryday["session"] as? [String: Any])?["id"] as? String
                    ?? createdEveryday["id"] as? String
            )

            let promoteCtx = try await stdWorkspace.sessionPromoteContext()
            XCTAssertTrue(promoteCtx.everydaySessions.contains(where: { $0.id == everydaySessionId }))
            XCTAssertFalse(promoteCtx.everydaySessions.contains(where: { $0.id == projectSessionId }))

            let noteOutcome = try await stdWorkspace.promoteSession(
                sessionId: everydaySessionId,
                request: SessionPromoteRequest(target: .note, title: "iOS Think Note")
            )
            XCTAssertEqual(noteOutcome.target, .note)
            XCTAssertFalse((noteOutcome.fileName ?? "").isEmpty)
            XCTAssertFalse((noteOutcome.path ?? "").isEmpty)

            let prdOutcome = try await stdWorkspace.promoteSession(
                sessionId: everydaySessionId,
                request: SessionPromoteRequest(target: .prd, title: "iOS Think PRD")
            )
            XCTAssertEqual(prdOutcome.target, .prd)
            XCTAssertFalse((prdOutcome.fileName ?? "").isEmpty)
            XCTAssertFalse((prdOutcome.path ?? "").isEmpty)

            do {
                _ = try await stdWorkspace.promoteSession(
                    sessionId: projectSessionId,
                    request: SessionPromoteRequest(target: .note)
                )
                XCTFail("promoting a non-everyday project session must fail")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "invalid_session_mode")
            }

            do {
                _ = try await roWorkspace.promoteSession(
                    sessionId: everydaySessionId,
                    request: SessionPromoteRequest(target: .note)
                )
                XCTFail("readonly promote must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let checkpoints = try await stdWorkspace.fetchSessionCheckpoints(sessionId: projectSessionId)
            XCTAssertTrue(checkpoints.isEmpty)

            do {
                _ = try await stdWorkspace.restoreSessionFiles(
                    sessionId: projectSessionId,
                    request: SessionRestoreRequest(index: 0)
                )
                XCTFail("restore without checkpoints must fail with checkpoint_not_found")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "checkpoint_not_found")
            }

            do {
                _ = try await roWorkspace.restoreSessionFiles(
                    sessionId: projectSessionId,
                    request: SessionRestoreRequest(index: 0)
                )
                XCTFail("readonly restore must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let projectDetail = try await standard.repository().fetchSessionDetail(sessionId: projectSessionId)
            let archived = try await stdWorkspace.setArchivedOutcome(true, session: projectDetail.session)
            XCTAssertTrue(archived.session.isArchived)
            let unarchived = try await stdWorkspace.setArchivedOutcome(false, session: archived.session)
            XCTAssertFalse(unarchived.session.isArchived)
            let reloaded = try await standard.repository().fetchSessionDetail(sessionId: projectSessionId)
            XCTAssertFalse(reloaded.session.isArchived)
            XCTAssertTrue(reloaded.queuedMessages.isEmpty)
        }
    }

    private func wait(_ message: String, timeoutSeconds: TimeInterval = 20, _ condition: () async throws -> Bool) async throws {
        let limit = Date().addingTimeInterval(timeoutSeconds)
        while Date() < limit {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private static func runGit(_ args: [String], cwd: URL) throws {
        let process = Process()
        let err = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = args
        process.currentDirectoryURL = cwd
        process.standardError = err
        try process.run()
        process.waitUntilExit()
        if process.terminationStatus != 0 {
            let text = String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            XCTFail("git \(args.joined(separator: " ")) failed: \(text)")
        }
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

    func testUnarchiveQueuedMessageStaysWaitingUntilExplicitActionAgainstRealServer() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let repoRoot = (0..<7).reduce(URL(fileURLWithPath: #filePath)) { url, _ in url.deletingLastPathComponent() }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let dbURL = server.homeDir.appendingPathComponent("agentflow.db")
        var cleanupProfiles: [(RemoteProfileStore, String)] = []
        var caught: Error?
        do {
            let desk = LiveDesk(baseURL: server.baseURL, token: server.token, homeDir: server.homeDir)
            try await desk.call("POST", "/api/setup/complete")
            let standard = try await desk.pair(.standard)
            cleanupProfiles.append((standard.profiles, standard.profile.id))
            let stdWorkspace = WorkspaceClient(api: standard.api, profiles: standard.profiles, host: standard.profile)
            let stdRepo = standard.repository()

            let projDir = server.rootDir.appendingPathComponent("unarchive-queue-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: projDir, withIntermediateDirectories: true)
            try "# queue\n".write(to: projDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let proj = try await desk.call("POST", "/api/projects", [
                "name": "unarchive-queue",
                "source": ["type": "local", "path": projDir.path]
            ])
            let projectId = try XCTUnwrap((proj["project"] as? [String: Any])?["id"] as? String)
            let created = try await desk.call("POST", "/api/sessions", [
                "provider": "codex",
                "role": "agent",
                "autonomy": "supervised",
                "cwd": projDir.path,
                "projectId": projectId,
                "title": "Queue Archive"
            ])
            let sessionId = try XCTUnwrap(created["sessionId"] as? String ?? (created["session"] as? [String: Any])?["id"] as? String)

            try await desk.call("POST", "/api/sessions/\(sessionId)/messages", ["input": ["text": "HOLD_TURN_MARKER"]])
            try await wait("첫 턴 실행 진입") {
                FileManager.default.fileExists(atPath: server.holdingFile.path)
            }
            try await desk.call("POST", "/api/sessions/\(sessionId)/messages", ["input": ["text": "보관 뒤 남을 말"]])
            try await wait("대기 턴 저장") {
                try Self.sql(dbURL, "SELECT COUNT(*) FROM turns WHERE session_id = '\(sessionId)' AND status = 'queued';") != "0"
            }

            let beforeArchive = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertFalse(beforeArchive.queuedMessages.isEmpty)
            let archived = try await stdWorkspace.setArchivedOutcome(true, session: beforeArchive.session)
            XCTAssertTrue(archived.session.isArchived)
            try Data().write(to: server.releaseFile)

            let unarchived = try await stdWorkspace.setArchivedOutcome(false, session: archived.session)
            XCTAssertFalse(unarchived.session.isArchived)
            try await Task.sleep(for: .milliseconds(400))

            let queuedAfter = try await stdWorkspace.fetchSessionQueuedMessages(sessionId: sessionId)
            XCTAssertFalse(queuedAfter.isEmpty)
            XCTAssertTrue(queuedAfter.contains(where: { $0.text == "보관 뒤 남을 말" }))
            let banner = QueuedMessageUnarchiveNotice.archiveBannerKo(sessionTitle: "Queue Archive", messages: queuedAfter)
            XCTAssertEqual(
                banner,
                "Queue Archive 대화의 보관을 해제했어요. 기다리는 말 \(queuedAfter.count)개는 자동으로 보내지 않아요. 하나씩 보내거나 지울 수 있어요."
            )

            let detailAfter = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertFalse(detailAfter.messages.contains(where: { $0.role == .assistant && $0.content.contains("보관 뒤 남을 말") }))
            let kept = try XCTUnwrap(queuedAfter.first(where: { $0.text == "보관 뒤 남을 말" }))
            let remaining = try await stdRepo.sendQueuedMessageNow(sessionId: sessionId, messageId: kept.id)
            XCTAssertTrue((remaining ?? []).allSatisfy { $0.id != kept.id })
            try await wait("명시적 전송 후 대기열 비워짐") {
                let current = try await stdWorkspace.fetchSessionQueuedMessages(sessionId: sessionId)
                return current.allSatisfy { $0.id != kept.id }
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

    func testGitCheckpointRestoreRestoresModifiedFileContentAgainstRealServer() async throws {
        let editScript = """
        #!/bin/sh
        set -eu
        CLI_ARGS="$*"
        INPUT=$(cat 2>/dev/null || true)
        ALL="$CLI_ARGS $INPUT"
        case "$CLI_ARGS" in
          *exec*) printf '{"type":"thread.started","thread_id":"ios-g059-thread"}\\n' ;;
        esac
        case "$ALL" in
          *EDIT_CHECKPOINT_FILE*)
            printf 'v2\\n' > README.md
            TEXT="EDITED_V2"
            ;;
          *)
            TEXT="SEED_V1"
            ;;
        esac
        case "$CLI_ARGS" in
          *exec*)
            printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"%s"}}\\n' "$TEXT"
            printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\\n'
            ;;
          *)
            printf '{"type":"result","subtype":"success","session_id":"ios-g059-session","result":"%s"}\\n' "$TEXT"
            ;;
        esac
        """
        try await LiveDesk.run(providerScript: editScript) { desk in
            let repoDir = FileManager.default.temporaryDirectory
                .appendingPathComponent("af-ios-g059-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: repoDir) }
            let readmeURL = repoDir.appendingPathComponent("README.md")
            try "v1\n".write(to: readmeURL, atomically: true, encoding: .utf8)
            try Self.runGit(["init", "-b", "main"], cwd: repoDir)
            try Self.runGit(["config", "user.email", "ios-test@example.com"], cwd: repoDir)
            try Self.runGit(["config", "user.name", "iOS Test"], cwd: repoDir)
            try Self.runGit(["add", "README.md"], cwd: repoDir)
            try Self.runGit(["commit", "-m", "init"], cwd: repoDir)

            let standard = try await desk.pair(.standard)
            let stdWorkspace = WorkspaceClient(api: standard.api, profiles: standard.profiles, host: standard.profile)
            let proj = try await desk.call("POST", "/api/projects", [
                "name": "ios-g059-git",
                "source": ["type": "local", "path": repoDir.path]
            ])
            let projectId = try XCTUnwrap((proj["project"] as? [String: Any])?["id"] as? String)
            let created = try await desk.call("POST", "/api/sessions", [
                "provider": "codex",
                "role": "agent",
                "autonomy": "supervised",
                "cwd": repoDir.path,
                "projectId": projectId,
                "title": "Checkpoint Restore"
            ])
            let sessionId = try XCTUnwrap(created["sessionId"] as? String ?? (created["session"] as? [String: Any])?["id"] as? String)

            try await desk.call("POST", "/api/sessions/\(sessionId)/messages", ["input": ["text": "EDIT_CHECKPOINT_FILE"]])
            try await wait("파일 수정 및 체크포인트 생성") {
                let current = (try? String(contentsOf: readmeURL, encoding: .utf8)) ?? ""
                let cps = (try? await stdWorkspace.fetchSessionCheckpoints(sessionId: sessionId)) ?? []
                return current == "v2\n" && cps.count >= 2
            }
            try await wait("세션 유휴 복귀") {
                let detail = try await standard.repository().fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn
            }

            let checkpoints = try await stdWorkspace.fetchSessionCheckpoints(sessionId: sessionId)
            let baseline = try XCTUnwrap(checkpoints.min(by: { $0.index < $1.index }))
            let outcome = try await stdWorkspace.restoreSessionFiles(
                sessionId: sessionId,
                request: SessionRestoreRequest(index: baseline.index)
            )
            XCTAssertEqual(outcome.index, baseline.index)
            XCTAssertGreaterThanOrEqual(outcome.changedCount, 1)
            let restoredContent = try String(contentsOf: readmeURL, encoding: .utf8)
            XCTAssertEqual(restoredContent, "v1\n")
        }
    }
}
#endif
