#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private struct NoBiometrics: BiometricAuthenticator {
    func authenticate(reason: String) async -> Result<Void, DomainError> { .failure(.biometricRequired) }
}

@MainActor
final class RunApprovalRealServerTests: XCTestCase {
    private let run = "run-2637"

    private var approveArgv: [String] { ["continue", "--run", run, "--approve", "tok-1"] }
    private var choiceArgv: [String] {
        ["decision", "answer", "--worktree", "int-\(run)", "--run", run, "--option", "1", "--if-unanswered", "--", "dec-1"]
    }
    private var textArgv: [String] {
        ["decision", "answer", "--worktree", "int-\(run)", "--run", run, "--id", "dec-2", "--text-stdin"]
    }
    private var expectedActs: [String] {
        [
            "1|" + approveArgv.joined(separator: "|"),
            "1|" + choiceArgv.joined(separator: "|"),
            "1|" + textArgv.joined(separator: "|") + "|stdin=새 이름"
        ]
    }

    private func startBoard(_ desk: LiveDesk) throws {
        let root = desk.homeDir.deletingLastPathComponent()
        let state = root.appendingPathComponent("af-state").path
        let repo = root.appendingPathComponent("repo", isDirectory: true)
        try FileManager.default.createDirectory(at: repo, withIntermediateDirectories: true)
        let actions: [[String: Any]] = [
            ["op": "approve", "label": "Approve", "approval_id": "tok-1", "argv": approveArgv],
            [
                "op": "decide", "label": "Choose", "decision": "dec-1", "question": "어느 쪽으로 할까요?",
                "choices": [["label": "안전한 길 / \"A\"", "argv": choiceArgv]]
            ],
            ["op": "decide", "label": "Write", "decision": "dec-2", "question": "이름은?", "input": "text", "argv": textArgv]
        ]
        let card: [String: Any] = [
            "key": "c1", "origin": "card:c1", "title": "승인할 작업", "provider": "never-seen-provider",
            "host": "h1", "request_id": "q1", "run": run, "card_state": "NEEDS_YOU"
        ]
        let board: [String: Any] = [
            "schema": "af-board/1", "requests": [Any](), "prs": [Any](), "roles": [Any](), "scope": NSNull(),
            "control": ["hold": NSNull()], "project": ["id": "proj-2637"], "capacity": ["max_live_runs": 2, "counted": 1],
            "runs": [["run": run, "origin": "card:c1", "desired": "live", "card_state": "NEEDS_YOU", "actions": actions] as [String: Any]],
            "cards": [card]
        ]
        let snapshot: [String: Any] = [
            "schema": "af-board/1", "state_root": state, "global": ["hold": NSNull(), "roles": [Any]()] as [String: Any],
            "self": ["version": "0.1.0"],
            "projects": [["id": "proj-2637", "path": repo.path, "kit": ["version": "2.0.0-alpha.2"], "board": board] as [String: Any]]
        ]
        try JSONSerialization.data(withJSONObject: snapshot).write(to: root.appendingPathComponent("board.json"))
        let af = root.appendingPathComponent("af")
        try """
        #!/bin/sh
        case "$1" in
          host) echo 11111111-1111-4111-8111-111111111111 ;;
          state-root) echo '{"resolved":"\(state)"}' ;;
          status) /bin/cat "\(root.path)/board.json" ;;
          continue|decision)
            line="${AF_HUMAN_SURFACE:-unset}"
            for arg in "$@"; do line="$line|$arg"; done
            case "$*" in *--text-stdin) line="$line|stdin=$(/bin/cat)" ;; esac
            printf '%s\\n' "$line" >> "\(root.path)/acts.log"
            echo '{"ok":true}' ;;
          *) echo '{"ok":true}' ;;
        esac

        """.write(to: af, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: af.path)
        try JSONSerialization.data(withJSONObject: ["schema": 1, "af": ["path": af.path]] as [String: Any])
            .write(to: desk.homeDir.appendingPathComponent("tools.lock.json"))
    }

    private func acts(_ desk: LiveDesk) -> [String] {
        let log = desk.homeDir.deletingLastPathComponent().appendingPathComponent("acts.log")
        return ((try? String(contentsOf: log, encoding: .utf8)) ?? "").split(separator: "\n").map(String.init)
    }

    private func surfaces(_ phone: PairedPhone) -> LiveSurfaceRepository {
        LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository())
    }

    private func waitForEvidence(_ repository: LiveSurfaceRepository) async throws -> RunEvidence {
        for _ in 0..<150 {
            let evidence = try await repository.fetchEvidence(
                project: "proj-2637", run: run, state: .needsYou, title: "승인할 작업", pullRequests: []
            )
            if evidence.actions.count == 3 { return evidence }
            try await Task.sleep(for: .milliseconds(200))
        }
        throw DomainError.networkFailure("board never reached the phone")
    }

    private func answer(_ action: RunAction) -> RunActionAnswer {
        action.takesText ? RunActionAnswer(text: "새 이름") : RunActionAnswer(choice: action.choices.first)
    }

    func testTheKeysThePhoneBuildsAreTheOnesTheServerExpects() async throws {
        try await LiveDesk.run { desk in
            try startBoard(desk)
            let phone = try await desk.pair(.standard)
            let evidence = try await waitForEvidence(surfaces(phone))
            let approvals = try await phone.repository().fetchPendingApprovals()
            let approval = try XCTUnwrap(approvals.first { $0.runAction != nil })
            XCTAssertEqual(approval.runAction?.run, run)
            XCTAssertEqual(approval.runAction?.action.actionKey, evidence.actions.first?.actionKey)

            for action in evidence.actions {
                let request = AfActRequestDTO(project: evidence.projectId, run: evidence.runId, action: action, answer: answer(action))
                let body = try JSONSerialization.jsonObject(with: JSONEncoder().encode(request)) as? [String: Any]
                try await desk.call("POST", "/api/af/act", try XCTUnwrap(body))
            }
            XCTAssertEqual(acts(desk), expectedActs)
        }
    }

    func testAPhoneApprovesDecidesAndAnswersAndAReadonlyPhoneCannot() async throws {
        try await LiveDesk.run { desk in
            try startBoard(desk)
            let phone = try await desk.pair(.standard)
            let repository = phone.repository()
            let screen = surfaces(phone)
            let evidence = try await waitForEvidence(screen)
            let first = try XCTUnwrap(evidence.actions.first)

            let readonly = try await desk.pair(.readonly, shownAs: .standard)
            await assertRefused("보기만 할 수 있는 기기의 승인") {
                _ = try await surfaces(readonly).performAction(
                    project: evidence.projectId, run: evidence.runId, action: first, answer: RunActionAnswer()
                )
            }
            _ = try await phone.profiles.selectProfile(id: phone.profile.id)
            await assertRefused("이미 바뀐 작업의 승인", codes: ["action_unavailable"]) {
                _ = try await screen.performAction(
                    project: evidence.projectId, run: evidence.runId,
                    action: RunAction(index: 0, op: "approve", label: "", actionKey: "stale"), answer: RunActionAnswer()
                )
            }
            XCTAssertEqual(acts(desk), [])

            let approvals = try await repository.fetchPendingApprovals()
            let approval = try XCTUnwrap(approvals.first { $0.runAction != nil })
            let outcome = try await ResolveApprovalUseCase(repository: repository, biometrics: NoBiometrics())
                .execute(approval: approval, decision: .approve)
            XCTAssertTrue(outcome.acceptedByServer, outcome.message)
            for action in evidence.actions.dropFirst() {
                let result = try await screen.performAction(
                    project: evidence.projectId, run: evidence.runId, action: action, answer: answer(action)
                )
                XCTAssertEqual(result.afExit, .completed)
            }
            XCTAssertEqual(acts(desk), expectedActs)
        }
    }
}
#endif
