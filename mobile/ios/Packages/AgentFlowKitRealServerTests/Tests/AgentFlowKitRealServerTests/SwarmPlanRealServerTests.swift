#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest

final class SwarmPlanRealServerTests: XCTestCase {
    private static func makeGitRepo(at dir: URL) throws -> String {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try "alpha\n".write(to: dir.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
        try "beta\n".write(to: dir.appendingPathComponent("b.txt"), atomically: true, encoding: .utf8)
        func git(_ args: [String]) throws -> String {
            let p = Process()
            let out = Pipe()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/git")
            p.currentDirectoryURL = dir
            p.arguments = args
            p.standardOutput = out
            try p.run()
            let data = out.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            XCTAssertEqual(p.terminationStatus, 0, args.joined(separator: " "))
            return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        _ = try git(["init"])
        _ = try git(["config", "user.name", "Swarm Test"])
        _ = try git(["config", "user.email", "swarm@example.com"])
        _ = try git(["add", "a.txt", "b.txt"])
        _ = try git(["commit", "-m", "init"])
        return try git(["rev-parse", "HEAD"])
    }

    @MainActor
    func testSwarmBatchRoutesEnforceCompositionShownReadonlyAndThreeStatePatch() async throws {
        try await LiveDesk.run { desk in
            let repoDir = desk.homeDir.appendingPathComponent("swarm-repo", isDirectory: true)
            let baseOid = try Self.makeGitRepo(at: repoDir)
            let created = try await desk.call("POST", "/api/projects", [
                "source": ["type": "local", "path": repoDir.path],
            ])
            let projectId = try XCTUnwrap((created["project"] as? [String: Any])?["id"] as? String)
            let batchId = "batch-\(UUID().uuidString.lowercased())"
            let bodyObject: [String: Any] = [
                "baseOid": baseOid,
                "slices": [
                    [
                        "ref": "slice-a",
                        "task": "verify ios approval flow",
                        "ownedPaths": ["a.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "effort": "high",
                        "composition": [
                            "selector": ".agent-flow/compositions/demo.yaml",
                            "label": "Demo Flow",
                            "disposition": "managed",
                            "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                        ],
                    ],
                    [
                        "ref": "slice-b",
                        "task": "verify sibling slice",
                        "ownedPaths": ["b.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "effort": "medium",
                    ],
                ],
            ]
            let rawBodyData = try JSONSerialization.data(
                withJSONObject: bodyObject,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            let planSha = SHA256.hash(data: rawBodyData)
                .map { String(format: "%02x", $0) }
                .joined()
            let bodyJSON = String(decoding: rawBodyData, as: UTF8.self)
                .replacingOccurrences(of: "'", with: "''")
            let now = "2026-12-26T00:00:00Z"
            try desk.sql(
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at) " +
                "VALUES ('note-\(batchId)', '\(projectId)', 'plan', '\(bodyJSON)', '\(batchId)', '\(planSha)', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-a-\(batchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"a.txt\"]', '\(batchId)', '\(planSha)', 0, 0, '\(batchId):attempt-0:slice-a', 'claude', 'sonnet', 'high', 'none', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-b-\(batchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"b.txt\"]', '\(batchId)', '\(planSha)', 0, 0, '\(batchId):attempt-0:slice-b', 'claude', 'sonnet', 'medium', 'none', '\(now)', '\(now)');"
            )

            let ownerPhone = try await desk.pair(.standard)
            let ownerClient = LiveSwarmBatchClient(api: ownerPhone.api, profileStore: ownerPhone.profiles, boundHost: ownerPhone.profile)

            let batches = try await ownerClient.listBatches(projectId: projectId, state: "all", limit: 20)
            let initial = try XCTUnwrap(batches.first { $0.batchId == batchId })
            XCTAssertEqual(initial.planSha, planSha)
            XCTAssertEqual(initial.slices.count, 2)
            XCTAssertEqual(initial.slices.first { $0.ref == "slice-a" }?.effort, "high")
            XCTAssertEqual(initial.slices.first { $0.ref == "slice-a" }?.composition?.filename, "demo.yaml")

            await assertRefused("missing project 404", codes: ["project_not_found"]) {
                _ = try await ownerClient.listBatches(projectId: "missing-project-3281", state: "all", limit: 20)
            }

            await assertRefused("composition_not_shown", codes: ["composition_not_shown"]) {
                _ = try await ownerClient.approveBatch(
                    projectId: projectId,
                    batchId: batchId,
                    planSha: planSha,
                    compositionsShown: false
                )
            }

            let readonlyPhone = try await desk.pair(.readonly, shownAs: .standard)
            let readonlyClient = LiveSwarmBatchClient(api: readonlyPhone.api, profileStore: readonlyPhone.profiles, boundHost: readonlyPhone.profile)
            await assertRefused("mobile readonly reject", codes: ["forbidden", "mobile_readonly"]) {
                _ = try await readonlyClient.rejectBatch(projectId: projectId, batchId: batchId, planSha: planSha)
            }

            let revised = try await ownerClient.reviseBatch(
                projectId: projectId,
                batchId: batchId,
                planSha: planSha,
                baseOid: baseOid,
                slices: [
                    SwarmPlanSliceEdit(
                        ref: "slice-a",
                        task: "updated task",
                        ownedPaths: ["a.txt"],
                        acceptanceCommand: "true",
                        provider: "claude",
                        model: "sonnet",
                        effort: .keep,
                        composition: .clear
                    ),
                    SwarmPlanSliceEdit(
                        ref: "slice-b",
                        task: "verify sibling slice",
                        ownedPaths: ["b.txt"],
                        acceptanceCommand: "true",
                        provider: "claude",
                        model: "sonnet",
                        effort: .keep,
                        composition: .keep
                    ),
                ]
            )
            XCTAssertNotEqual(revised.planSha, planSha)
            let revisedA = try XCTUnwrap(revised.slices.first { $0.ref == "slice-a" })
            XCTAssertEqual(revisedA.effort, "high")
            XCTAssertNil(revisedA.composition)

            await assertRefused("stale plan sha", codes: ["plan_sha_mismatch"]) {
                _ = try await ownerClient.approveBatch(
                    projectId: projectId,
                    batchId: batchId,
                    planSha: planSha,
                    compositionsShown: true
                )
            }

            _ = try await ownerClient.rejectBatch(projectId: projectId, batchId: batchId, planSha: revised.planSha)
            await assertRefused("already consumed", codes: ["plan_already_consumed"]) {
                _ = try await ownerClient.approveBatch(
                    projectId: projectId,
                    batchId: batchId,
                    planSha: revised.planSha,
                    compositionsShown: true
                )
            }

            let approveBatchId = "batch-approve-\(UUID().uuidString.lowercased())"
            let approveBody: [String: Any] = [
                "baseOid": baseOid,
                "slices": [
                    [
                        "ref": "slice-a",
                        "task": "approve slice a",
                        "ownedPaths": ["a.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "effort": "high",
                    ],
                    [
                        "ref": "slice-b",
                        "task": "approve slice b",
                        "ownedPaths": ["b.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "effort": "medium",
                    ],
                ],
            ]
            let approveRaw = try JSONSerialization.data(
                withJSONObject: approveBody,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            let approveSha = SHA256.hash(data: approveRaw).map { String(format: "%02x", $0) }.joined()
            let approveJSON = String(decoding: approveRaw, as: UTF8.self).replacingOccurrences(of: "'", with: "''")
            try desk.sql(
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at) " +
                "VALUES ('note-\(approveBatchId)', '\(projectId)', 'plan', '\(approveJSON)', '\(approveBatchId)', '\(approveSha)', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-a-\(approveBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"a.txt\"]', '\(approveBatchId)', '\(approveSha)', 0, 0, '\(approveBatchId):attempt-0:slice-a', 'claude', 'sonnet', 'high', 'none', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-b-\(approveBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"b.txt\"]', '\(approveBatchId)', '\(approveSha)', 0, 0, '\(approveBatchId):attempt-0:slice-b', 'claude', 'sonnet', 'medium', 'none', '\(now)', '\(now)');"
            )
            let approved = try await ownerClient.approveBatch(
                projectId: projectId,
                batchId: approveBatchId,
                planSha: approveSha,
                compositionsShown: true
            )
            XCTAssertEqual(approved.slices.count, 2)
        }
    }
}
#endif
