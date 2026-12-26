#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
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

    private func startBoard(_ desk: LiveDesk, firstAnswerConsumesTheApproval: Bool = false) throws {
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
        try write(actions, named: "board.json", state: state, repo: repo, in: root)
        if firstAnswerConsumesTheApproval {
            try write(Array(actions.dropFirst()), named: "board-next.json", state: state, repo: repo, in: root)
        }
        try writeTool(state: state, in: root)
        try JSONSerialization.data(
            withJSONObject: ["schema": 1, "af": ["path": root.appendingPathComponent("af").path]] as [String: Any]
        ).write(to: desk.homeDir.appendingPathComponent("tools.lock.json"))
    }

    private func write(_ actions: [[String: Any]], named name: String, state: String, repo: URL, in root: URL) throws {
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
        try JSONSerialization.data(withJSONObject: snapshot).write(to: root.appendingPathComponent(name))
    }

    private func writeTool(state: String, in root: URL) throws {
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
            if [ -f "\(root.path)/board-next.json" ]; then /bin/mv "\(root.path)/board-next.json" "\(root.path)/board.json"; fi
            echo '{"ok":true}' ;;
          *) echo '{"ok":true}' ;;
        esac

        """.write(to: af, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: af.path)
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

    func testASentApprovalStaysOffUntilTheServerReadsTheRunAgain() async throws {
        try await LiveDesk.run { desk in
            try startBoard(desk, firstAnswerConsumesTheApproval: true)
            let phone = try await desk.pair(.standard)
            let screen = surfaces(phone)
            let before = try await waitForEvidence(screen)
            let approve = try XCTUnwrap(before.actions.first)
            let store = makeEvidenceStore(repository: screen) { [] }
            store.send(.open(BoardCard(
                id: "run:\(run)", title: "승인할 작업", cardState: .needsYou, waitingKind: .human,
                origin: .afRun(project: before.projectId, run: run), characterSeed: run
            )))
            try await waitUntil { store.state.evidence?.actions.count == 3 }
            store.send(.perform(approve))
            try await waitUntil {
                let shown = store.state.evidence?.actions.contains { $0.actionKey == approve.actionKey } == true
                XCTAssertTrue(!shown || store.state.attempt?.isWaiting == true, "the sent approval can be pressed again")
                return store.state.attempt?.isWaiting == false && !store.state.isLoading
            }
            XCTAssertNil(store.state.actionError)
            let left = try XCTUnwrap(store.state.evidence?.actions)
            XCTAssertEqual(left.map(\.index), [0, 1])
            XCTAssertEqual(left.map(\.actionKey), before.actions.dropFirst().map(\.actionKey))

            store.send(.perform(left[0], answer: answer(left[0])))
            try await waitUntil { store.state.attempt?.phase != .sending }
            XCTAssertEqual(store.state.lastResult?.afExit, .completed)
            XCTAssertEqual(acts(desk), Array(expectedActs.prefix(2)))
        }
    }

    private func waitUntil(_ condition: () -> Bool) async throws {
        for _ in 0..<600 {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        throw DomainError.networkFailure("the screen never reached the expected state")
    }
}
#endif
