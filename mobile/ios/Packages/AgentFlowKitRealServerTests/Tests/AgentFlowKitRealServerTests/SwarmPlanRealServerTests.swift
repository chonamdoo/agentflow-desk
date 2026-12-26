#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import AgentFlowFeatures
import CryptoKit
import Foundation
import XCTest

final class SwarmPlanRealServerTests: XCTestCase {
    private static let workflowSelector = ".agent-flow/compositions/demo.yaml"
    private static let originalWorkflowYaml = """
    id: demo
    version: 1
    kind: graph
    description: custom demo workflow
    entry: spec
    nodes:
      spec:       {kind: spec, phase: spec_pending}
      plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
      work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
      verify:     {kind: verify, phase: verifying, scope: run}
      review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
      spec_check: {kind: spec_check, phase: verifying}
      done:       {kind: done, disposition: pr}
    routes:
      spec:       {baselined: plan}
      plan:       {validated: work}
      work:       {exited: verify}
      verify:     {green: review, fail: work, error: '@blocked'}
      review:     {approve: spec_check, request-changes: work}
      spec_check: {met: done, unmet: plan}
    """

    private static let modifiedWorkflowYaml = originalWorkflowYaml.replacingOccurrences(
        of: "custom demo workflow",
        with: "modified demo workflow"
    )

    private static func sha256Hex(_ text: String) -> String {
        SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    private static func makeGitRepo(at dir: URL) throws -> String {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try "alpha\n".write(to: dir.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
        try "beta\n".write(to: dir.appendingPathComponent("b.txt"), atomically: true, encoding: .utf8)
        let compDir = dir.appendingPathComponent(".agent-flow/compositions", isDirectory: true)
        try FileManager.default.createDirectory(at: compDir, withIntermediateDirectories: true)
        try originalWorkflowYaml.write(
            to: dir.appendingPathComponent(workflowSelector),
            atomically: true,
            encoding: .utf8
        )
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
        _ = try git(["add", "a.txt", "b.txt", workflowSelector])
        _ = try git(["commit", "-m", "init"])
        let kitDir = dir.appendingPathComponent(".git/agent-flow/kit", isDirectory: true)
        try FileManager.default.createDirectory(at: kitDir, withIntermediateDirectories: true)
        let kitManifest = #"{"kit":{"version":"0.2.0","capabilities":["run","afdesk/5"]}}"#
        try kitManifest.write(to: kitDir.appendingPathComponent("kit.json"), atomically: true, encoding: .utf8)
        return try git(["rev-parse", "HEAD"])
    }

    @MainActor
    func testSwarmBatchRoutesEnforceCompositionShownReadonlyAndThreeStatePatch() async throws {
        try await LiveDesk.run { desk in
            let afBin = desk.homeDir.appendingPathComponent("af-stub.sh")
            let afScript = """
            #!/bin/sh
            case "$*" in
              *"decl check"*)
                printf '{"ok":true,"disposition":"pr","nodes":[],"edges":[],"errors":[]}\\n'
                exit 0
                ;;
              *"board"*)
                printf '{"schema":"af-board/1","host":"e2e-host-id","projects":[]}\\n'
                exit 0
                ;;
              *)
                printf '{"ok":true}\\n'
                exit 0
                ;;
            esac
            """
            try afScript.write(to: afBin, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: afBin.path)
            let toolsLock = try JSONSerialization.data(withJSONObject: [
                "schema": 1,
                "af": ["path": afBin.path, "version": "0.1.0"],
            ])
            try toolsLock.write(to: desk.homeDir.appendingPathComponent("tools.lock.json"))
            let repoDir = desk.homeDir.appendingPathComponent("swarm-repo", isDirectory: true)
            let baseOid = try Self.makeGitRepo(at: repoDir)
            let created = try await desk.call("POST", "/api/projects", [
                "source": ["type": "local", "path": repoDir.path],
            ])
            let projectId = try XCTUnwrap((created["project"] as? [String: Any])?["id"] as? String)
            let batchId = "batch-\(UUID().uuidString.lowercased())"
            let workflowSha = Self.sha256Hex(Self.originalWorkflowYaml)
            let workflowFile = repoDir.appendingPathComponent(Self.workflowSelector)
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
                            "selector": Self.workflowSelector,
                            "label": "Demo Flow",
                            "disposition": "managed",
                            "sha256": workflowSha,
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
            let initialA = try XCTUnwrap(initial.slices.first { $0.ref == "slice-a" })
            XCTAssertEqual(initialA.state, "scoped")
            XCTAssertEqual(initialA.status, "proposed")
            XCTAssertEqual(initialA.stateLabelKo, "승인 대기")
            XCTAssertEqual(initialA.statusTone, .needs)
            XCTAssertEqual(initialA.effort, "high")
            XCTAssertEqual(initialA.composition?.filename, "demo.yaml")
            XCTAssertEqual(initialA.composition?.sha256, workflowSha)

            let viewModel = SwarmPlanViewModel()
            await viewModel.load(projectId: projectId, authContextKey: ownerPhone.profile.id, repository: ownerClient)
            let loadedInVm = try XCTUnwrap(viewModel.batches.first { $0.batchId == batchId })
            viewModel.markCompositionsShown(for: loadedInVm)
            XCTAssertTrue(viewModel.hasShownCompositions(for: loadedInVm))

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

            let flowBatchId = "batch-flow-\(UUID().uuidString.lowercased())"
            let flowBody: [String: Any] = [
                "baseOid": baseOid,
                "slices": [
                    [
                        "ref": "slice-a",
                        "task": "workflow slice a",
                        "ownedPaths": ["a.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "effort": "high",
                        "composition": [
                            "selector": Self.workflowSelector,
                            "label": "Demo Flow",
                            "disposition": "pr",
                            "sha256": workflowSha,
                        ],
                    ],
                    [
                        "ref": "slice-b",
                        "task": "workflow slice b",
                        "ownedPaths": ["b.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                    ],
                ],
            ]
            let flowRaw = try JSONSerialization.data(
                withJSONObject: flowBody,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            let flowSha = SHA256.hash(data: flowRaw).map { String(format: "%02x", $0) }.joined()
            let flowJSON = String(decoding: flowRaw, as: UTF8.self).replacingOccurrences(of: "'", with: "''")
            try desk.sql(
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at) " +
                "VALUES ('note-\(flowBatchId)', '\(projectId)', 'plan', '\(flowJSON)', '\(flowBatchId)', '\(flowSha)', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-a-\(flowBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"a.txt\"]', '\(flowBatchId)', '\(flowSha)', 0, 0, '\(flowBatchId):attempt-0:slice-a', 'claude', 'sonnet', 'high', 'none', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-b-\(flowBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"b.txt\"]', '\(flowBatchId)', '\(flowSha)', 0, 0, '\(flowBatchId):attempt-0:slice-b', 'claude', 'sonnet', NULL, 'none', '\(now)', '\(now)');"
            )
            await viewModel.load(projectId: projectId, authContextKey: ownerPhone.profile.id, repository: ownerClient)
            let flowBatch = try XCTUnwrap(viewModel.batches.first { $0.batchId == flowBatchId })
            viewModel.markCompositionsShown(for: flowBatch)

            try Self.modifiedWorkflowYaml.write(to: workflowFile, atomically: true, encoding: .utf8)
            let blocked = await viewModel.approve(
                batch: flowBatch,
                projectId: projectId,
                authContextKey: ownerPhone.profile.id,
                repository: ownerClient,
                canMutate: true
            )
            XCTAssertFalse(blocked)
            XCTAssertEqual(viewModel.lastActionErrorCode, "composition_changed")
            XCTAssertEqual(viewModel.reloadCountForConflict, 1)

            try Self.originalWorkflowYaml.write(to: workflowFile, atomically: true, encoding: .utf8)
            await viewModel.load(projectId: projectId, authContextKey: ownerPhone.profile.id, repository: ownerClient)
            let restoredBatch = try XCTUnwrap(viewModel.batches.first { $0.batchId == flowBatchId })
            viewModel.markCompositionsShown(for: restoredBatch)
            let approvedFlow = await viewModel.approve(
                batch: restoredBatch,
                projectId: projectId,
                authContextKey: ownerPhone.profile.id,
                repository: ownerClient,
                canMutate: true
            )
            XCTAssertTrue(
                approvedFlow,
                "error=\(viewModel.lastActionErrorCode ?? "nil")"
            )

            await assertRefused("retry rejected batch", codes: ["batch_rejected"]) {
                _ = try await ownerClient.retryBatch(
                    projectId: projectId,
                    batchId: batchId,
                    planSha: revised.planSha,
                    sliceRefs: ["slice-a"]
                )
            }
            let retryBatchList = try await ownerClient.listBatches(projectId: projectId, state: "all", limit: 20)
            let approvedDetail = try XCTUnwrap(retryBatchList.first { $0.batchId == approveBatchId })
            if let failedSlice = approvedDetail.slices.first(where: { $0.status == "failed" }) {
                XCTAssertEqual(failedSlice.stateLabelKo, "실패")
                XCTAssertEqual(failedSlice.statusTone, .failed)
            }
            do {
                let retryResult = try await ownerClient.retryBatch(
                    projectId: projectId,
                    batchId: approveBatchId,
                    planSha: approveSha,
                    sliceRefs: ["slice-a"]
                )
                XCTAssertEqual(retryResult.slices.count, 1)
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertTrue(
                    ["af_board_unavailable", "slice_already_succeeded", "slice_status_unknown"].contains(code),
                    "unexpected retry refusal code: \(code)"
                )
            }
        }
    }
}
#endif
