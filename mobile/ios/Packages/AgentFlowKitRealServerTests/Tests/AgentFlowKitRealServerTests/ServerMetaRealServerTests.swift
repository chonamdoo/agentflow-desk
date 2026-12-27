#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import CryptoKit
import Foundation
import XCTest

@MainActor
final class ServerMetaRealServerTests: XCTestCase {
    private static let script: String = {
        let reset = ISO8601DateFormatter().string(from: Date().addingTimeInterval(3600))
        return """
        #!/bin/sh
        set -eu
        case "${1:-}" in --version|-v) echo '9.9.9'; exit 0 ;; esac
        INPUT=$(cat 2>/dev/null || true)
        case "$* $INPUT" in
          *AFLIMITZ*) printf 'HTTP 429 quota exceeded · resets \(reset)\\n' >&2; exit 1 ;;
        esac
        case "$*" in
          *exec*)
            printf '%s\\n' '{"type":"thread.started","thread_id":"meta-th"}'
            printf '%s\\n' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"done"}}'
            printf '%s\\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}' ;;
          *) printf '%s\\n' '{"type":"result","subtype":"success","session_id":"meta-c","result":"done"}' ;;
        esac
        """
    }()

    func makeProject(_ desk: LiveDesk) async throws -> (id: String, directory: URL) {
        let directory = desk.homeDir.appendingPathComponent("meta-repo", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try "first\n".write(to: directory.appendingPathComponent("shared.txt"), atomically: true, encoding: .utf8)
        try git(directory, ["init", "-q", "-b", "main"])
        try git(directory, ["add", "."])
        try git(directory, ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "first"])
        let project = try await desk.call("POST", "/api/projects", ["source": ["type": "local", "path": directory.path]])
        return (try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String), directory)
    }

    private func git(_ directory: URL, _ arguments: [String]) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = arguments
        process.currentDirectoryURL = directory
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, arguments.joined(separator: " "))
    }

    func makeSession(_ desk: LiveDesk, project: (id: String, directory: URL), text: String) async throws -> String {
        let started = try await desk.call("POST", "/api/sessions", [
            "projectId": project.id, "provider": "codex", "purpose": text, "autonomy": "full",
            "role": "agent", "input": ["text": text]
        ])
        return try XCTUnwrap(started["sessionId"] as? String)
    }

    func testTheSessionScreenGetsAppliedAutonomyAndLimitFromTheServer() async throws {
        try await LiveDesk.run(providerScript: Self.script) { desk in
            try await desk.call("PATCH", "/api/settings", [
                "sessions": ["autoRetry": true], "providers": ["autoSwitchOnLimit": false]
            ])
            let project = try await makeProject(desk)
            let repository = try await desk.pair(.standard).repository()

            let limited = try await makeSession(desk, project: project, text: "AFLIMITZ 한도")
            try await desk.wait("limit state") {
                try await repository.fetchSessionDetail(sessionId: limited).supplements?.limitResume != nil
            }
            let detail = try await repository.fetchSessionDetail(sessionId: limited)
            let raw = try await desk.call("GET", "/api/sessions/\(limited)")
            let rawSession = try XCTUnwrap(raw["session"] as? [String: Any])
            XCTAssertEqual(detail.session.autonomy?.effective, rawSession["effectiveAutonomy"] as? String)
            XCTAssertNotNil(detail.session.autonomy?.effective)
            let limit = try XCTUnwrap(detail.supplements?.limitResume)
            XCTAssertTrue(limit.isScheduled, "\(limit)")
            XCTAssertNotNil(limit.resetsAt)
            XCTAssertNotNil(limit.resumeAt)
            XCTAssertTrue(limit.detail(now: Date()).contains("초기화까지"))
        }
    }

    func testStreamSupportConflictsRiskBriefingAndCalendarStateComeFromTheServer() async throws {
        try await LiveDesk.run(providerScript: Self.script) { desk in
            let project = try await makeProject(desk)
            let phone = try await desk.pair(.standard)
            let workspace = phone.repository().workspace(for: phone.profile)

            let providers = try await workspace.providerDirectory()
            XCTAssertEqual(providers.entry("agy")?.liveSubagentStream, false)
            XCTAssertEqual(providers.entry("agy")?.liveTodoStream, true)
            XCTAssertEqual(providers.entry("codex")?.liveSubagentStream, true)

            let first = try await makeSession(desk, project: project, text: "첫 대화")
            let second = try await makeSession(desk, project: project, text: "둘째 대화")
            try "changed\n".write(to: project.directory.appendingPathComponent("shared.txt"), atomically: true, encoding: .utf8)
            var conflicts: [WorktreeConflict] = []
            try await desk.wait("conflict") {
                let pairs = try await workspace.worktreeConflicts(projectId: project.id)
                conflicts = WorktreeConflictPair.conflicts(of: first, in: pairs ?? [])
                return !conflicts.isEmpty
            }
            XCTAssertEqual(conflicts.map(\.id), [second])
            XCTAssertEqual(conflicts.first?.paths, ["shared.txt"])
            let unknown = try await workspace.worktreeConflicts(projectId: "no-such-project")
            XCTAssertNil(unknown)

            try await desk.wait("first turn settles") {
                try desk.sql("SELECT count(*) FROM turns WHERE session_id = '\(first)' AND status = 'completed'") == "1"
            }
            let item = #"{"kind":"assistant_message","text":"migrated","fileEvidence":{"truncated":false,"files":[{"state":"applied","action":"add","path":"migrations/001_init.sql","patch":"@@ -0,0 +1 @@\n+CREATE TABLE t (id INT);\n"}]}}"#
            try desk.sql("""
            UPDATE sessions SET af_run = 'run-meta' WHERE id = '\(first)';
            INSERT INTO items (id, session_id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
            SELECT 'item-meta', session_id, thread_id, id, 99, 'assistant_message', 'completed', '\(item)', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'
            FROM turns WHERE session_id = '\(first)' LIMIT 1;
            """)
            let surface = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository())
            let evidence = try await surface.fetchEvidence(
                project: project.id, run: "run-meta", state: .needsYou, title: "위험 안내", pullRequests: []
            )
            XCTAssertNil(evidence.diffUnavailableReason)
            XCTAssertEqual(evidence.diffFiles.map(\.path), ["migrations/001_init.sql"])
            let briefing = try XCTUnwrap(evidence.riskBriefing)
            XCTAssertEqual(briefing.tier, .humanRequired)
            XCTAssertEqual(briefing.hardestPaths, ["migrations/001_init.sql"])

            let botId = try await desk.makeBot("calendar-needs")
            let routine = try await phone.repository().createBotRoutine(botId: botId, spec: RoutineWriteSpec(
                title: "확인 대기", promptMd: "점검", scheduleMode: "daily", timeOfDay: "09:00", timezone: "Asia/Seoul"
            ))
            let now = Int64(Date().timeIntervalSince1970 * 1000)
            try desk.sql("""
            INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
            VALUES ('run-needs-you', '\(botId)', 'custom', 'chain-needs-you', '\(routine.routineId)', 'owner', 0, 1, 1, 'NEEDS_YOU', 1000, \(now - 60_000), \(now - 60_000));
            """)
            let calendar = try await phone.repository().fetchScheduleCalendar(
                tzOffsetMinutes: 540, startMs: now - 3_600_000, endMs: now + 3_600_000
            )
            let waiting = try XCTUnwrap(calendar.occurrences.first { $0.runId == "run-needs-you" })
            XCTAssertEqual(waiting.statusLabel, "확인 필요")
        }
    }

    func testAFailedDiffStillShowsTheQaEvidenceAndSaysWhy() async throws {
        try await LiveDesk.run(providerScript: Self.script) { desk in
            let project = try await makeProject(desk)
            let phone = try await desk.pair(.standard)
            let session = try await makeSession(desk, project: project, text: "깨진 기록")
            try await desk.wait("turn settles") {
                try desk.sql("SELECT count(*) FROM turns WHERE session_id = '\(session)' AND status = 'completed'") == "1"
            }
            let image = try XCTUnwrap(Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="))
            let folder = desk.homeDir.appendingPathComponent("qa-evidence/meta", isDirectory: true)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try image.write(to: folder.appendingPathComponent("shot.png"))
            try await desk.call("POST", "/api/qa-evidence", [
                "projectId": project.id, "runId": "run-broken", "layer": "release_build", "hostCli": "codex",
                "build": [
                    "platform": "android", "packageName": "com.example.meta",
                    "sourceCommitSha": String(repeating: "a", count: 40), "artifactSha256": String(repeating: "b", count: 64),
                    "versionCode": 1, "versionName": "1.0.0", "buildVariant": "release", "producer": "ci"
                ],
                "artifacts": [[
                    "artifactId": "shot-1", "kind": "moru_screenshot_jpeg", "relativePath": "meta/shot.png",
                    "mimeType": "image/png", "sha256": SHA256.hash(data: image).map { String(format: "%02x", $0) }.joined(),
                    "sizeBytes": image.count, "capturedAt": "2026-12-27T00:00:00.000Z", "humanExportApproved": false
                ]]
            ])
            let item = #"{"kind":"assistant_message","text":"broken","fileEvidence":{"files":1e999}}"#
            try desk.sql("""
            UPDATE sessions SET af_run = 'run-broken' WHERE id = '\(session)';
            INSERT INTO items (id, session_id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
            SELECT 'item-broken', session_id, thread_id, id, 99, 'assistant_message', 'completed', '\(item)', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'
            FROM turns WHERE session_id = '\(session)' LIMIT 1;
            """)
            let surface = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository())
            let evidence = try await surface.fetchEvidence(
                project: project.id, run: "run-broken", state: .readyToMerge, title: "깨진 기록", pullRequests: []
            )
            XCTAssertNotNil(evidence.diffUnavailableReason)
            XCTAssertTrue(evidence.diffFiles.isEmpty)
            XCTAssertEqual(evidence.visualItems.map(\.id), ["shot-1"])
        }
    }
}
#endif
