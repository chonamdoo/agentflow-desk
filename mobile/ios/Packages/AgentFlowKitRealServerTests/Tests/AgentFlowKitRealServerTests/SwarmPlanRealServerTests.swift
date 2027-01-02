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
        try "gamma\n".write(to: dir.appendingPathComponent("c.txt"), atomically: true, encoding: .utf8)
        try "delta\n".write(to: dir.appendingPathComponent("d.txt"), atomically: true, encoding: .utf8)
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
        _ = try git(["add", "a.txt", "b.txt", "c.txt", "d.txt", workflowSelector])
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
            let binDir = desk.homeDir.appendingPathComponent("bin", isDirectory: true)
            try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)
            let afBin = binDir.appendingPathComponent("af")
            let boardFile = desk.homeDir.appendingPathComponent("af-board.json")
            let counterFile = desk.homeDir.appendingPathComponent("af-start-count.txt")
            let afStateDir = desk.homeDir.deletingLastPathComponent().appendingPathComponent("af-state", isDirectory: true)
            try FileManager.default.createDirectory(at: afStateDir, withIntermediateDirectories: true)
            let afScript = """
            #!/bin/sh
            case "$*" in
              *"host id"*)
                printf '11111111-1111-4111-8111-111111111111\\n'
                exit 0
                ;;
              *"state-root"*)
                printf '{"resolved":"\(afStateDir.path)"}\\n'
                exit 0
                ;;
              *"decl check"*)
                printf '{"ok":true,"expanded":{"nodes":[{"name":"work","kind":"agent_step"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}\\n'
                exit 0
                ;;
              *"--project"*)
                if [ -f "\(desk.homeDir.path)/af-project-board.json" ]; then
                  cat "\(desk.homeDir.path)/af-project-board.json"
                else
                  printf '{"schema":"af-board/1","project":{"id":"","path":""},"cards":[],"runs":[],"requests":[],"prs":[]}\\n'
                fi
                exit 0
                ;;
              *"board"*|*"status"*)
                if [ -f "\(boardFile.path)" ]; then
                  cat "\(boardFile.path)"
                else
                  printf '{"schema":"af-board/1","host":"11111111-1111-4111-8111-111111111111","projects":[]}\\n'
                fi
                exit 0
                ;;
              *"start"*)
                COUNT=0
                if [ -f "\(counterFile.path)" ]; then
                  COUNT=$(cat "\(counterFile.path)")
                fi
                COUNT=$((COUNT + 1))
                printf '%s' "$COUNT" > "\(counterFile.path)"
                RUN_ID=$(printf '0190a1b2-c3d4-7e5f-8a9b-%012d' "$COUNT")
                printf '{"ok":true,"run":"%s"}\\n' "$RUN_ID"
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
            try toolsLock.write(to: afStateDir.appendingPathComponent("tools.lock.json"))
            let repoDir = desk.homeDir.appendingPathComponent("swarm-repo", isDirectory: true)
            let baseOid = try Self.makeGitRepo(at: repoDir)
            let created = try await desk.call("POST", "/api/projects", [
                "source": ["type": "local", "path": repoDir.path],
            ])
            let projectId = try XCTUnwrap((created["project"] as? [String: Any])?["id"] as? String)
            let initialBoard: [String: Any] = [
                "schema": "af-board/1",
                "host": "11111111-1111-4111-8111-111111111111",
                "projects": [
                    [
                        "id": projectId,
                        "path": repoDir.path,
                        "board": [
                            "cards": [[String: Any]](),
                            "runs": [[String: Any]](),
                            "requests": [[String: Any]](),
                        ],
                    ],
                ],
            ]
            try JSONSerialization.data(withJSONObject: initialBoard).write(to: boardFile)
            let projectBoard: [String: Any] = [
                "schema": "af-board/1",
                "project": ["id": projectId, "path": repoDir.path],
                "cards": [[String: Any]](),
                "runs": [[String: Any]](),
                "requests": [[String: Any]](),
                "prs": [[String: Any]](),
            ]
            try JSONSerialization.data(withJSONObject: projectBoard).write(
                to: desk.homeDir.appendingPathComponent("af-project-board.json")
            )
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

            let teamPinFile = repoDir.appendingPathComponent(".agent-flow/team.yaml")
            try "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n".write(
                to: teamPinFile,
                atomically: true,
                encoding: .utf8
            )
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

            func sliceRunId(_ sliceId: String) async throws -> String {
                try await desk.sql("SELECT COALESCE(af_run_id, '') FROM pm_swarm_slices WHERE slice_id = '\(sliceId)';")
            }
            func writeBoards(_ entries: [(sliceId: String, runId: String, cardState: String, desired: String)]) throws {
                let cards: [[String: Any]] = entries.map { entry in
                    [
                        "key": "card:\(entry.sliceId)",
                        "origin": "card:\(entry.sliceId)",
                        "card_state": entry.cardState,
                        "run": entry.runId,
                    ]
                }
                let runs: [[String: Any]] = entries.map { entry in
                    [
                        "run": entry.runId,
                        "origin": "card:\(entry.sliceId)",
                        "card_state": entry.cardState,
                        "desired": entry.desired,
                        "waiting": ["kind": "none"],
                        "provider": "claude",
                        "worktree": repoDir.path,
                    ]
                }
                let allPayload: [String: Any] = [
                    "schema": "af-board/1",
                    "host": "11111111-1111-4111-8111-111111111111",
                    "projects": [
                        [
                            "id": projectId,
                            "path": repoDir.path,
                            "board": [
                                "cards": cards,
                                "runs": runs,
                                "requests": [[String: Any]](),
                            ],
                        ],
                    ],
                ]
                try JSONSerialization.data(withJSONObject: allPayload).write(to: boardFile)
                let singlePayload: [String: Any] = [
                    "schema": "af-board/1",
                    "project": ["id": projectId, "path": repoDir.path],
                    "cards": cards,
                    "runs": runs,
                    "requests": [[String: Any]](),
                    "prs": [[String: Any]](),
                ]
                try JSONSerialization.data(withJSONObject: singlePayload).write(
                    to: desk.homeDir.appendingPathComponent("af-project-board.json")
                )
            }
            let failedSliceId = "slice-a-\(approveBatchId)"
            let doneSliceId = "slice-b-\(approveBatchId)"
            let failedRunId = try await sliceRunId(failedSliceId)
            let doneRunId = try await sliceRunId(doneSliceId)
            XCTAssertFalse(failedRunId.isEmpty)
            XCTAssertFalse(doneRunId.isEmpty)
            try writeBoards([
                (failedSliceId, failedRunId, "running", "live"),
                (doneSliceId, doneRunId, "running", "live"),
            ])

            try? FileManager.default.removeItem(at: teamPinFile)
            let flowBatchId = "batch-flow-\(UUID().uuidString.lowercased())"
            let flowBody: [String: Any] = [
                "baseOid": baseOid,
                "slices": [
                    [
                        "ref": "slice-a",
                        "task": "workflow slice a",
                        "ownedPaths": ["c.txt"],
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
                        "ownedPaths": ["d.txt"],
                        "acceptanceCommand": "true",
                        "provider": "claude",
                        "model": "sonnet",
                        "composition": [
                            "selector": Self.workflowSelector,
                            "label": "Demo Flow",
                            "disposition": "pr",
                            "sha256": workflowSha,
                        ],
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
                "VALUES ('slice-a-\(flowBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"c.txt\"]', '\(flowBatchId)', '\(flowSha)', 0, 0, '\(flowBatchId):attempt-0:slice-a', 'claude', 'sonnet', 'high', 'none', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at) " +
                "VALUES ('slice-b-\(flowBatchId)', '\(projectId)', 'plan', 'scoped', 'user', '[\"d.txt\"]', '\(flowBatchId)', '\(flowSha)', 0, 0, '\(flowBatchId):attempt-0:slice-b', 'claude', 'sonnet', NULL, 'none', '\(now)', '\(now)');"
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
            let flowSliceAId = "slice-a-\(flowBatchId)"
            let flowSliceBId = "slice-b-\(flowBatchId)"
            let flowRunAId = try await sliceRunId(flowSliceAId)
            let flowRunBId = try await sliceRunId(flowSliceBId)
            XCTAssertFalse(flowRunAId.isEmpty)
            XCTAssertFalse(flowRunBId.isEmpty)
            try writeBoards([
                (failedSliceId, failedRunId, "failed", "live"),
                (doneSliceId, doneRunId, "merged", "done"),
                (flowSliceAId, flowRunAId, "merged", "done"),
                (flowSliceBId, flowRunBId, "merged", "done"),
            ])

            let retryBatchList = try await ownerClient.listBatches(projectId: projectId, state: "all", limit: 20)
            let approvedDetail = try XCTUnwrap(retryBatchList.first { $0.batchId == approveBatchId })
            let failedSlice = try XCTUnwrap(approvedDetail.slices.first { $0.ref == "slice-a" })
            XCTAssertEqual(failedSlice.status, "failed")
            XCTAssertEqual(failedSlice.stateLabelKo, "실패")
            XCTAssertEqual(failedSlice.statusTone, .failed)
            XCTAssertTrue(failedSlice.retryable)

            try "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n".write(
                to: teamPinFile,
                atomically: true,
                encoding: .utf8
            )
            let retryResult = try await ownerClient.retryBatch(
                projectId: projectId,
                batchId: approveBatchId,
                planSha: approveSha,
                sliceRefs: ["slice-a"]
            )
            XCTAssertEqual(retryResult.slices.count, 1)

            let pmCreated = try await desk.call("POST", "/api/orchestration/projects/\(projectId)/pm", [:])
            let pmSessionId = try XCTUnwrap((pmCreated["session"] as? [String: Any])?["id"] as? String)
            let ownerPmClient = LivePmWorkTasksClient(
                api: ownerPhone.api,
                profileStore: ownerPhone.profiles,
                boundHost: ownerPhone.profile
            )

            let workPlanId = "plan-work-\(UUID().uuidString.lowercased())"
            let workSessDoneId = "wsess-done-\(UUID().uuidString.lowercased())"
            let workSessNoResId = "wsess-nr-\(UUID().uuidString.lowercased())"
            let workTaskDoneId = "slice-done-\(workPlanId)"
            let workTaskNoResId = "slice-nr-\(workPlanId)"
            let workPlanBody: [String: Any] = [
                "baseOid": baseOid,
                "slices": [
                    [
                        "ref": "doc-done",
                        "task": "결재 문서 확인",
                        "ownedPaths": [],
                        "acceptanceCommand": "",
                        "provider": "claude",
                        "model": "sonnet",
                    ],
                    [
                        "ref": "doc-nr",
                        "task": "결과 미제출 작업",
                        "ownedPaths": [],
                        "acceptanceCommand": "",
                        "provider": "claude",
                        "model": "sonnet",
                    ],
                ],
            ]
            let workPlanRaw = try JSONSerialization.data(
                withJSONObject: workPlanBody,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            let workPlanSha = SHA256.hash(data: workPlanRaw).map { String(format: "%02x", $0) }.joined()
            let workPlanJSON = String(decoding: workPlanRaw, as: UTF8.self).replacingOccurrences(of: "'", with: "''")
            let subagentCardJSON = #"{"id":"sub-pm-1","kind":"subagent","childThreadId":"child-pm-1","status":"in_progress","title":"조사 담당","model":"claude-sonnet-4-6"}"#
                .replacingOccurrences(of: "'", with: "''")
            let telemetryPayload: [String: Any] = [
                "scope": "session",
                "sessionId": workSessDoneId,
                "projectId": projectId,
                "turnId": "turn-wdone-1",
                "skillObservation": [
                    "schema": 1,
                    "latestAttemptSeq": 1,
                    "attempts": [[
                        "attemptSeq": 1,
                        "attemptOutcome": "completed",
                        "provider": "claude",
                        "skillTransport": "host",
                        "promptDispatched": true,
                        "catalogAttached": true,
                        "catalogStatus": "delivered",
                        "catalog": [
                            "status": "delivered",
                            "bodyDeliveredAllowedCount": 1,
                            "skills": [[
                                "skillId": "alpha-skill",
                                "status": "delivered",
                                "bodyStatus": "delivered",
                                "source": "local_project",
                                "version": "1.0.0",
                                "approvalVersion": 1,
                                "bodyBytes": 42,
                            ]],
                        ],
                        "skills": [[
                            "slug": "alpha-skill",
                            "status": "delivered",
                            "deliveryChannel": "mcp",
                        ]],
                    ]],
                ],
            ]
            let telemetryJSON = String(
                decoding: try JSONSerialization.data(withJSONObject: telemetryPayload),
                as: UTF8.self
            ).replacingOccurrences(of: "'", with: "''")
            let limitErrJSON = #"{"code":"turn_timeout","message":"timeout limit reached"}"#
                .replacingOccurrences(of: "'", with: "''")
            try desk.sql(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('\(pmSessionId)', 'thread-pm', '\(now)'); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error, kind) " +
                "VALUES ('\(pmSessionId)', 'turn-pm-budget', 'thread-pm', 'failed', '\(now)', '\(now)', '\(limitErrJSON)', 'user'); " +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) " +
                "VALUES ('\(pmSessionId)', 'sub-pm-1', 'thread-pm', 'turn-pm-budget', 1, 'subagent', 'in_progress', '\(subagentCardJSON)', '\(now)', '\(now)'); " +
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, parent_session_id, created_at, updated_at) " +
                "VALUES ('\(workSessDoneId)', '\(projectId)', 'worker', 'owner', 'work_task', '결재 문서 확인', 'wk-done-\(workPlanId)', 'project', 'claude', 'supervised', 'idle', '\(repoDir.path)', '\(pmSessionId)', '\(now)', '\(now)'); " +
                "INSERT INTO threads (session_id, id, created_at) VALUES ('\(workSessDoneId)', 'thread-wdone', '\(now)'); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) " +
                "VALUES ('\(workSessDoneId)', 'turn-wdone-1', 'thread-wdone', 'completed', '\(now)', '\(now)', 'user'); " +
                "INSERT INTO events (session_id, type, payload, ts) " +
                "VALUES ('\(workSessDoneId)', 'provider.model_telemetry', '\(telemetryJSON)', '\(now)'); " +
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, parent_session_id, created_at, updated_at) " +
                "VALUES ('\(workSessNoResId)', '\(projectId)', 'worker', 'owner', 'work_task', '결과 미제출 작업', 'wk-nr-\(workPlanId)', 'project', 'claude', 'supervised', 'idle', '\(repoDir.path)', '\(pmSessionId)', '\(now)', '\(now)'); " +
                "INSERT INTO threads (session_id, id, created_at) VALUES ('\(workSessNoResId)', 'thread-wnr', '\(now)'); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) " +
                "VALUES ('\(workSessNoResId)', 'turn-wnr-1', 'thread-wnr', 'completed', '\(now)', '\(now)', 'user'); " +
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at, consumed_at, created_at, updated_at) " +
                "VALUES ('note-\(workPlanId)', '\(projectId)', 'plan', '\(workPlanJSON)', '\(workPlanId)', '\(workPlanSha)', '\(now)', '\(now)', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, model_observation_status, executor, completion_kind, title, parent_session_id, session_id, accepted_at, started_at, created_at, updated_at) " +
                "VALUES ('\(workTaskDoneId)', '\(projectId)', 'plan', 'submitted', 'user', '[]', '\(workPlanId)', '\(workPlanSha)', 0, 1, '\(workPlanId):attempt-0:doc-done', 'claude', 'sonnet', 'none', 'desk_session', 'human_approval', '결재 문서 확인', '\(pmSessionId)', '\(workSessDoneId)', '\(now)', '\(now)', '\(now)', '\(now)'); " +
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, model_observation_status, executor, completion_kind, title, parent_session_id, session_id, started_at, created_at, updated_at) " +
                "VALUES ('\(workTaskNoResId)', '\(projectId)', 'plan', 'submitted', 'user', '[]', '\(workPlanId)', '\(workPlanSha)', 0, 1, '\(workPlanId):attempt-0:doc-nr', 'claude', 'sonnet', 'none', 'desk_session', 'human_approval', '결과 미제출 작업', '\(pmSessionId)', '\(workSessNoResId)', '\(now)', '\(now)', '\(now)');"
            )

            let initialWorkTasks = try await ownerPmClient.fetchWorkTasks(sessionId: pmSessionId)
            XCTAssertEqual(initialWorkTasks.schema, PmWorkTasksContract.schema)
            XCTAssertEqual(initialWorkTasks.sessionId, pmSessionId)
            XCTAssertEqual(initialWorkTasks.projectId, projectId)
            XCTAssertEqual(initialWorkTasks.pm?.team?.state, .stopped)
            XCTAssertEqual(initialWorkTasks.pm?.team?.stopReason, .timeout)
            XCTAssertTrue(initialWorkTasks.pm?.team?.isLimitStopped == true)
            XCTAssertEqual(initialWorkTasks.pm?.children?.unconfirmed, 1)

            let doneWorkTask = try XCTUnwrap(initialWorkTasks.tasks.first { $0.id == workTaskDoneId })
            XCTAssertEqual(doneWorkTask.status, .done)
            XCTAssertEqual(doneWorkTask.completion, .humanApproval)
            let doneWorkDetail = try await ownerPmClient.fetchWorkTaskDetail(sessionId: pmSessionId, taskId: workTaskDoneId)
            XCTAssertTrue(doneWorkDetail.isResultMissing(for: doneWorkTask))
            XCTAssertEqual(doneWorkDetail.task.skillEvidence?.status, .delivered)
            XCTAssertEqual(doneWorkDetail.task.skillEvidence?.skills.first?.skillId, "alpha-skill")

            let pmViewModel = PmWorkTasksViewModel()
            await pmViewModel.load(
                hostId: ownerPhone.profile.id,
                authContextKey: ownerPhone.profile.id,
                expectedProjectId: projectId,
                pmSessionId: pmSessionId,
                currentSessionId: pmSessionId,
                isWorkTaskSession: false,
                repository: ownerPmClient,
                allowLoad: true
            )
            for _ in 0..<40 where pmViewModel.taskResultVerification(for: doneWorkTask) == .pending {
                try await Task.sleep(for: .milliseconds(25))
            }
            XCTAssertEqual(pmViewModel.taskResultVerification(for: doneWorkTask), .missing)
            XCTAssertFalse(pmViewModel.resultsSummary.allComplete)
            XCTAssertEqual(pmViewModel.taskSkillEvidence(for: doneWorkTask)?.status, .delivered)

            let noResWorkTask = try XCTUnwrap(initialWorkTasks.tasks.first { $0.id == workTaskNoResId })
            XCTAssertEqual(noResWorkTask.status, .needsReview)
            XCTAssertEqual(noResWorkTask.reason, "no_result")
            XCTAssertTrue(noResWorkTask.canResume)

            let resumableBefore = try await desk.call("GET", "/api/sessions/resumable")
            let resumableList = (resumableBefore["sessions"] as? [[String: Any]]) ?? []
            XCTAssertFalse(resumableList.contains { ($0["id"] as? String) == pmSessionId })

            let ownerWorkspace = WorkspaceClient(
                api: ownerPhone.api,
                profiles: ownerPhone.profiles,
                host: ownerPhone.profile
            )
            let defaultLimits = try await ownerWorkspace.fetchPermissionLimitsSettings()
            XCTAssertEqual(defaultLimits.ownerCap, "full")
            XCTAssertEqual(defaultLimits.unattendedCap, "full")

            _ = try await desk.call("PATCH", "/api/settings", [
                "autonomy": [
                    "ownerCap": "full",
                    "unattendedCap": "supervised",
                    "default": "supervised"
                ]
            ])
            let fetchedLimits = try await ownerWorkspace.fetchPermissionLimitsSettings()
            XCTAssertEqual(fetchedLimits.ownerCap, "full")
            XCTAssertEqual(fetchedLimits.unattendedCap, "supervised")
            XCTAssertEqual(fetchedLimits.defaultAutonomy, "supervised")

            let botId = try await desk.makeBot("b4-withdrawn-bot")
            let dummyCommit = String(repeating: "b", count: 40)
            let grillingSha = "c430f457b15fd1ae711eaebc7a11aed3d0ae4e961562b6ef7b1d3def7f0bc6ef"
            try desk.sql(
                "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) " +
                "VALUES ('\(botId)', 'grilling', '\(dummyCommit)', '\(grillingSha)', 'owner', 1798800000); " +
                "INSERT INTO bot_skill_catalog (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) " +
                "VALUES ('\(botId)', 'grilling', '\(dummyCommit)', '\(grillingSha)', 'grilling', 'withdrawn test', '[]', '[]', '1.0.0', '{}', 16, 'owner', 'owner', 1798800000);"
            )
            let botSkills = try await ownerWorkspace.composerEntries(for: .bot(botId), slash: true, provider: nil)
            let withdrawnEntry = try XCTUnwrap(botSkills.first { $0.name == "grilling" })
            XCTAssertNotNil(withdrawnEntry.withdrawn)
            XCTAssertFalse(withdrawnEntry.withdrawn?.reason.isEmpty ?? true)
            XCTAssertFalse(withdrawnEntry.withdrawn?.replacement?.isEmpty ?? true)

            let ownerRepo = ownerPhone.repository()
            let sessionStore = ProjectSessionStore(
                initialState: ProjectSessionState(),
                reducer: ProjectSessionReducer()
            ) { effect, send in
                if case .fetchSession(let sid, let generation) = effect {
                    Task {
                        if let detail = try? await ownerRepo.fetchSessionDetail(sessionId: sid) {
                            await MainActor.run {
                                send(.loaded(detail, generation: generation))
                            }
                        }
                    }
                }
            }
            sessionStore.send(.open(sessionId: pmSessionId, projectName: "Swarm Real Server Project", cachedSession: nil))
            try await desk.wait("PM 세션 초기 로드") {
                sessionStore.state.session?.id == pmSessionId
            }
            XCTAssertFalse(sessionStore.state.messages.contains(where: { $0.isNotice }))

            actor SessionNoticeCollector {
                var events: [DeskSessionEvent] = []
                func append(_ event: DeskSessionEvent) { events.append(event) }
                func clear() { events.removeAll() }
                func hasChanged(_ sid: String) -> Bool {
                    events.contains {
                        if case .changed(let id) = $0 { return id == sid }
                        return false
                    }
                }
            }
            let wsCollector = SessionNoticeCollector()
            let sessionRealtime = LiveDeskRoomRealtimeClient(profileStore: ownerPhone.profiles)
            let wsTask = Task { @MainActor in
                for await ev in sessionRealtime.streamSessionEvents(sessionId: pmSessionId) {
                    await wsCollector.append(ev)
                    ProjectSessionView.handleRealtimeEvent(ev, store: sessionStore)
                }
            }
            defer { wsTask.cancel() }
            try await Task.sleep(for: .milliseconds(500))
            await wsCollector.clear()

            let noticeItemJson = #"{"id":"notice-real-1","kind":"notice","status":"completed","level":"warning","code":"team_result_missing","message":"팀 결과가 빠졌을 수 있어요."}"#
                .replacingOccurrences(of: "'", with: "''")
            let noticeWsEventJson = #"{"type":"item.started","sessionId":"\#(pmSessionId)","threadId":"thread-pm","turnId":"turn-pm-budget","item":{"id":"notice-real-1","kind":"notice","status":"in_progress","level":"warning","code":"team_result_missing","message":"팀 결과가 빠졌을 수 있어요."}}"#
                .replacingOccurrences(of: "'", with: "''")
            try desk.sql(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) " +
                "VALUES ('\(pmSessionId)', 'notice-real-1', 'thread-pm', 'turn-pm-budget', 2, 'notice', 'completed', '\(noticeItemJson)', '\(now)', '\(now)'); " +
                "INSERT INTO events (session_id, type, payload, ts) " +
                "VALUES ('\(pmSessionId)', 'agent.item.started', '\(noticeWsEventJson)', '\(now)');"
            )
            var receivedNoticeInStore = false
            for _ in 0..<40 {
                if await wsCollector.hasChanged(pmSessionId),
                   sessionStore.state.messages.contains(where: { $0.isNotice }) {
                    receivedNoticeInStore = true
                    break
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            XCTAssertTrue(receivedNoticeInStore, "실서버 WS notice 수신 후 ProjectSessionStore 갱신 실패")
            let noticeMsg = try XCTUnwrap(sessionStore.state.messages.first(where: { $0.isNotice }))
            XCTAssertEqual(noticeMsg.noticeLevel, "warning")
            XCTAssertEqual(noticeMsg.content, "팀 결과가 빠졌을 수 있어요.")

            let localReadonlyPhone = try await desk.pair(.readonly)
            let localReadonlyPm = LivePmWorkTasksClient(
                api: localReadonlyPhone.api,
                profileStore: localReadonlyPhone.profiles,
                boundHost: localReadonlyPhone.profile
            )
            let localReadonlySwarm = LiveSwarmBatchClient(
                api: localReadonlyPhone.api,
                profileStore: localReadonlyPhone.profiles,
                boundHost: localReadonlyPhone.profile
            )
            await assertRefused("local readonly continue", codes: ["mobile_readonly", "forbidden"]) {
                _ = try await localReadonlyPm.continuePmTeam(sessionId: pmSessionId)
            }
            await assertRefused("local readonly resume", codes: ["mobile_readonly", "forbidden"]) {
                _ = try await localReadonlyPm.resumeWorkTask(sessionId: pmSessionId, taskId: failedSliceId)
            }
            await assertRefused("local readonly retry", codes: ["mobile_readonly", "forbidden"]) {
                _ = try await localReadonlySwarm.retryBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, sliceRefs: ["slice-a"])
            }
            await assertRefused("local readonly approve", codes: ["mobile_readonly", "forbidden"]) {
                _ = try await localReadonlySwarm.approveBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, compositionsShown: true)
            }

            let spoofedPm = LivePmWorkTasksClient(
                api: readonlyPhone.api,
                profileStore: readonlyPhone.profiles,
                boundHost: readonlyPhone.profile
            )
            await assertRefused("spoofed readonly continue 403", codes: ["forbidden", "mobile_readonly", "owner_required"]) {
                _ = try await spoofedPm.continuePmTeam(sessionId: pmSessionId)
            }
            await assertRefused("spoofed readonly resume 403", codes: ["forbidden", "mobile_readonly", "owner_required"]) {
                _ = try await spoofedPm.resumeWorkTask(sessionId: pmSessionId, taskId: failedSliceId)
            }
            await assertRefused("spoofed readonly retry 403", codes: ["forbidden", "mobile_readonly", "owner_required"]) {
                _ = try await readonlyClient.retryBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, sliceRefs: ["slice-a"])
            }
            await assertRefused("spoofed readonly approve 403", codes: ["forbidden", "mobile_readonly", "owner_required"]) {
                _ = try await readonlyClient.approveBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, compositionsShown: true)
            }

            let revokedPhone = try await desk.pair(.standard, projectIds: [projectId])
            let revokedCtx = try await revokedPhone.profiles.boundRequestContext(for: revokedPhone.profile, requireWrite: false)
            let revokedToken = try XCTUnwrap(revokedCtx.token)
            var revokeReq = URLRequest(url: desk.baseURL.appendingPathComponent("/api/mobile/devices/current"))
            revokeReq.httpMethod = "DELETE"
            revokeReq.setValue("Bearer \(revokedToken)", forHTTPHeaderField: "Authorization")
            let (_, revokeResp) = try await URLSession.shared.data(for: revokeReq)
            let revokeStatus = (revokeResp as? HTTPURLResponse)?.statusCode ?? 0
            XCTAssertTrue((200..<300).contains(revokeStatus), "revokeStatus=\(revokeStatus)")

            let revokedPm = LivePmWorkTasksClient(
                api: revokedPhone.api,
                profileStore: revokedPhone.profiles,
                boundHost: revokedPhone.profile
            )
            let revokedSwarm = LiveSwarmBatchClient(
                api: revokedPhone.api,
                profileStore: revokedPhone.profiles,
                boundHost: revokedPhone.profile
            )
            func assertUnauthorized(_ label: String, _ op: @MainActor () async throws -> Void) async {
                do {
                    try await op()
                    XCTFail("expected 401 unauthorized for \(label)")
                } catch DomainError.unauthorized {
                    return
                } catch {
                    XCTFail("expected DomainError.unauthorized for \(label), got \(error)")
                }
            }
            await assertUnauthorized("revoked continue 401") {
                _ = try await revokedPm.continuePmTeam(sessionId: pmSessionId)
            }
            await assertUnauthorized("revoked resume 401") {
                _ = try await revokedPm.resumeWorkTask(sessionId: pmSessionId, taskId: failedSliceId)
            }
            await assertUnauthorized("revoked retry 401") {
                _ = try await revokedSwarm.retryBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, sliceRefs: ["slice-a"])
            }
            await assertUnauthorized("revoked approve 401") {
                _ = try await revokedSwarm.approveBatch(projectId: projectId, batchId: approveBatchId, planSha: approveSha, compositionsShown: true)
            }

            let resumedTask = try await ownerPmClient.resumeWorkTask(sessionId: pmSessionId, taskId: workTaskNoResId)
            XCTAssertEqual(resumedTask.id, workTaskNoResId)

            let turnCountBefore = Int(try desk.sql("SELECT COUNT(*) FROM turns WHERE session_id = '\(pmSessionId)';")) ?? -1
            let resumedOutcome = try await ownerPmClient.continuePmTeam(sessionId: pmSessionId)
            XCTAssertTrue(resumedOutcome.ok)
            XCTAssertEqual(resumedOutcome.sessionId, pmSessionId)
            let turnCountAfter = Int(try desk.sql("SELECT COUNT(*) FROM turns WHERE session_id = '\(pmSessionId)';")) ?? -1
            XCTAssertEqual(turnCountAfter, turnCountBefore + 1)
        }
    }
}
#endif
