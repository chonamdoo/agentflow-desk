@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class IosCloseoutParityTests: XCTestCase {
    func testCompositionPinListDecodingAndManagedPinGating() throws {
        let json = """
        {
          "project": "proj-1",
          "hasLiveRuns": false,
          "activeRunCount": 0,
          "pinnedComposition": {
            "kind": "id",
            "id": "parallel",
            "version": 1,
            "selector": "parallel",
            "label": "parallel@1",
            "routable": false,
            "reason": "requires a managed run (--managed, Linux)",
            "source": ".agent-flow/team.yaml"
          },
          "builtins": [
            {
              "id": "core-stage1",
              "name": "Core Stage 1",
              "source": "builtin",
              "version": 1,
              "valid": true,
              "pinned": false,
              "selectable": false,
              "blockedReason": "conflicts with team pin parallel@1",
              "teamPinConflict": {
                "code": "composition_conflicts_team_pin",
                "message": "conflicts with team pin parallel@1",
                "pinnedLabel": "parallel@1",
                "routable": false
              }
            },
            {
              "id": "parallel",
              "name": "Parallel",
              "source": "builtin",
              "version": 1,
              "valid": true,
              "pinned": true,
              "selectable": true
            }
          ],
          "customs": []
        }
        """
        let dto = try JSONDecoder().decode(CompositionListResponseDTO.self, from: Data(json.utf8))
        let list = dto.domain(fallbackProject: "fallback")

        XCTAssertEqual(list.project, "proj-1")
        XCTAssertEqual(list.pinnedComposition?.label, "parallel@1")
        XCTAssertEqual(list.pinnedComposition?.isRoutable, false)
        XCTAssertEqual(list.pinnedComposition?.isManagedOnly, true)

        let core = list.builtins[0]
        XCTAssertTrue(core.isBlockedByTeamPin)
        XCTAssertFalse(core.isSelectable)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(
                pin: list.pinnedComposition,
                item: core,
                managed: false,
                scope: .standard
            ).isAllowed
        )

        let parallel = list.builtins[1]
        XCTAssertTrue(parallel.pinned)
        XCTAssertTrue(parallel.requiresManagedRun)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(
                pin: list.pinnedComposition,
                item: parallel,
                managed: false,
                scope: .standard
            ).isAllowed
        )
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(
                pin: list.pinnedComposition,
                item: nil,
                managed: false,
                scope: .standard
            ).isAllowed
        )
    }

    func testCompositionPinPathInvalidAndUnknownFailClosedAndReadonlyBlocked() throws {
        let pathJson = """
        {"kind":"path","path":"flows/team.yaml","blobDigest":"abc","label":"the graph at flows/team.yaml","routable":false,"reason":"path pin unsupported","source":".agent-flow/team.yaml"}
        """
        let pathPin = try JSONDecoder().decode(TeamCompositionPinDTO.self, from: Data(pathJson.utf8)).domain
        XCTAssertFalse(pathPin.isRoutable)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: pathPin, item: nil, scope: .standard).isAllowed
        )

        let invalidJson = """
        {"kind":"invalid","label":".agent-flow/team.yaml","routable":false,"reason":"corrupt yaml","source":".agent-flow/team.yaml"}
        """
        let invalidPin = try JSONDecoder().decode(TeamCompositionPinDTO.self, from: Data(invalidJson.utf8)).domain
        XCTAssertFalse(invalidPin.isRoutable)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: invalidPin, item: nil, scope: .standard).isAllowed
        )

        let unknownJson = """
        {"kind":"future_pin_mode","routable":true}
        """
        let unknownPin = try JSONDecoder().decode(TeamCompositionPinDTO.self, from: Data(unknownJson.utf8)).domain
        XCTAssertEqual(unknownPin, .unknown)
        XCTAssertFalse(unknownPin.isRoutable)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: unknownPin, item: nil, scope: .standard).isAllowed
        )

        let routablePin = TeamCompositionPin.id(
            id: "core-stage1",
            version: 1,
            selector: "core-stage1",
            label: "core-stage1@1",
            routable: true,
            reason: nil,
            source: ".agent-flow/team.yaml"
        )
        let coreItem = AfCompositionItem(id: "core-stage1", version: 1, valid: true, pinned: true, selectable: true)
        XCTAssertTrue(
            AfCompositionStartGate.evaluate(pin: routablePin, item: coreItem, scope: .standard).isAllowed
        )
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: routablePin, item: coreItem, scope: .readonly).isAllowed
        )
        XCTAssertEqual(
            AfCompositionStartGate.refusalMessageKo(code: "composition_conflicts_team_pin", fallback: ""),
            "팀 고정 흐름(.agent-flow/team.yaml)과 충돌하여 시작할 수 없습니다."
        )

        let optInPin = TeamCompositionPin.id(
            id: "doc-stage1",
            version: 1,
            selector: "doc-stage1",
            label: "doc-stage1@1",
            routable: false,
            reason: "opt-in",
            source: ".agent-flow/team.yaml"
        )
        let docItem = AfCompositionItem(id: "doc-stage1", version: 1, valid: true, pinned: true, selectable: true)
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: optInPin, item: nil, scope: .standard).isAllowed
        )
        XCTAssertTrue(
            AfCompositionStartGate.evaluate(pin: optInPin, item: docItem, scope: .standard).isAllowed
        )
    }

    func testGitReadonlyGatingAndKoreanRefusalMessages() {
        XCTAssertTrue(SessionGitActionGate.canMutate(scope: .standard))
        XCTAssertFalse(SessionGitActionGate.canMutate(scope: .readonly))
        XCTAssertFalse(SessionGitActionGate.canMutate(scope: nil))

        XCTAssertNotNil(SessionGitActionGate.commitRefusalKo(scope: .readonly, message: "feat: ok"))
        XCTAssertNotNil(SessionGitActionGate.commitRefusalKo(scope: .standard, message: "   "))
        XCTAssertNil(SessionGitActionGate.commitRefusalKo(scope: .standard, message: "feat: ok"))
        XCTAssertNotNil(SessionGitActionGate.pushRefusalKo(scope: .readonly, branch: "main"))
        XCTAssertNil(SessionGitActionGate.pushRefusalKo(scope: .standard, branch: "main"))

        XCTAssertTrue(
            SessionGitActionGate.errorMessageKo(
                for: DomainError.serverRefused(code: "forbidden", message: "denied")
            ).contains("보기 전용")
        )
        XCTAssertTrue(
            SessionGitActionGate.errorMessageKo(
                for: DomainError.serverRefused(code: "detached_head", message: "detached")
            ).contains("분리된 상태")
        )
        XCTAssertTrue(
            SessionGitActionGate.errorMessageKo(
                for: DomainError.serverRefused(code: "unregistered_remote", message: "nope")
            ).contains("원격")
        )
        XCTAssertTrue(
            SessionGitActionGate.errorMessageKo(
                for: DomainError.serverRefused(code: "worktree_retiring", message: "busy")
            ).contains("정리")
        )
    }

    func testActivityCardsMaskSecretsAndPreserveRedactedBadges() throws {
        let json = """
        {
          "session": { "id": "s1", "projectId": "p1", "title": "main", "status": "idle" },
          "items": [
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 1,
              "item": {
                "id": "cmd-1",
                "kind": "command_execution",
                "command": "curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9abc'",
                "output": "api_key=supersecretvalue123",
                "status": "failed",
                "exitCode": 1
              }
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 2,
              "item": {
                "id": "file-1",
                "kind": "file_change",
                "changes": [{ "path": "Sources/App.swift" }],
                "diff": "token: [REDACTED]"
              }
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 3,
              "item": {
                "id": "tool-1",
                "kind": "tool_call",
                "name": "deliver_to_parent",
                "status": "completed",
                "result": { "structuredContent": { "data": { "deliveryStatus": "queued" } } }
              }
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 4,
              "item": {
                "id": "cmd-clean",
                "kind": "command_execution",
                "command": "swift test",
                "status": "completed",
                "exitCode": 0
              }
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1")

        XCTAssertTrue(detail.messages.isEmpty)
        XCTAssertEqual(detail.activityCards.count, 4)

        let cmd = detail.activityCards[0]
        XCTAssertEqual(cmd.kind, .command)
        XCTAssertTrue(cmd.hasRedaction)
        XCTAssertTrue(cmd.title.contains("[REDACTED]"))
        XCTAssertFalse(cmd.title.contains("eyJhbGciOiJIUzI1NiJ9abc"))
        XCTAssertEqual(cmd.detail, "api_key=[REDACTED]")
        XCTAssertEqual(cmd.statusLabelKo, "실패 (1)")

        let file = detail.activityCards[1]
        XCTAssertEqual(file.kind, .fileChange)
        XCTAssertEqual(file.title, "Sources/App.swift")
        XCTAssertTrue(file.hasRedaction)

        let tool = detail.activityCards[2]
        XCTAssertEqual(tool.kind, .toolCall)
        XCTAssertEqual(tool.title, "deliver_to_parent")
        XCTAssertEqual(tool.detail, "전달 상태: 줄 섬")

        let clean = detail.activityCards[3]
        XCTAssertFalse(clean.hasRedaction)
        XCTAssertEqual(clean.statusLabelKo, "완료")
    }

    func testSideChatDeliveryOriginStatusAndComposerInsertPolicy() throws {
        let json = """
        {
          "session": {
            "id": "side-12345678",
            "projectId": "p1",
            "title": "곁가지 질문",
            "status": "idle",
            "forkedFrom": { "sessionId": "parent-99", "kind": "side_chat" }
          },
          "items": [
            {
              "sessionId": "side-12345678",
              "turnId": "t1",
              "position": 1,
              "item": {
                "id": "u1",
                "kind": "user_message",
                "input": { "text": "[From side chat abcd1234]\\n\\n요약 전달" },
                "sideChatDelivery": { "sessionId": "abcd1234efgh", "title": "설계 검토", "turnId": "st-1" }
              }
            },
            {
              "sessionId": "side-12345678",
              "turnId": "t1",
              "position": 2,
              "item": {
                "id": "a1",
                "kind": "assistant_message",
                "text": "검토 결과입니다.",
                "deliveryStatus": "started"
              }
            },
            {
              "sessionId": "side-12345678",
              "turnId": "t2",
              "position": 3,
              "item": {
                "id": "u2",
                "kind": "user_message",
                "input": { "text": "[From side chat zzzz9999]\\n\\n보조 질문" }
              }
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "side-12345678")

        XCTAssertTrue(detail.session.isSideChat)
        XCTAssertEqual(detail.session.sideChatParentSessionId, "parent-99")

        XCTAssertEqual(detail.messages[0].sideChatDelivery?.sessionId, "abcd1234efgh")
        XCTAssertEqual(detail.messages[0].sideChatDelivery?.title, "설계 검토")
        XCTAssertEqual(detail.messages[0].sideChatDelivery?.displayLabelKo, "곁가지 대화에서 전달 · 설계 검토 (abcd1234)")

        XCTAssertEqual(detail.messages[1].sideChatDeliveryStatus?.labelKo, "새로 시작함")
        XCTAssertEqual(SideChatDeliveryStatus.delivered.labelKo, "바로 들어감")
        XCTAssertEqual(SideChatDeliveryStatus.completed.labelKo, "바로 들어감")
        XCTAssertEqual(SideChatDeliveryStatus.queued.labelKo, "줄 섬")

        XCTAssertEqual(detail.messages[2].sideChatDelivery?.sessionId, "zzzz9999")

        XCTAssertTrue(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-99",
                canCompose: true,
                isDisconnected: false,
                isArchived: false
            )
        )
        XCTAssertFalse(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-99",
                canCompose: false,
                isDisconnected: false,
                isArchived: false
            )
        )
        XCTAssertEqual(
            SideChatComposerInsertPolicy.appendReply("새 요약", into: "기존 메모"),
            "기존 메모\n\n새 요약"
        )
    }

    func testArchiveWorktreeCleanupFailureNoticeNeverSwallowed() throws {
        let failedJson = """
        {
          "session": { "id": "s1", "projectId": "p1", "title": "work", "status": "archived", "archivedAt": "2026-12-27T12:00:00Z" },
          "worktree": { "status": "failed", "reason": null, "message": "Worktree cleanup task stopped: permission denied" },
          "seq": 42
        }
        """
        let failedReceipt = try JSONDecoder().decode(ArchiveReceiptDTO.self, from: Data(failedJson.utf8))
        let failedOutcome = Wave3ParityMapper.mapArchiveReceipt(failedReceipt)
        var captured: SessionArchiveNotice?
        var reloaded = false
        SessionArchiveOutcomeHandler.handle(
            failedOutcome,
            onArchiveNotice: { captured = $0 },
            reload: { reloaded = true }
        )
        XCTAssertTrue(reloaded)
        XCTAssertEqual(captured?.isFailure, true)
        XCTAssertEqual(captured?.titleKo, "작업 폴더 정리 실패")
        XCTAssertTrue(captured?.message.contains("작업 폴더 정리 실패") == true)
        XCTAssertTrue(captured?.message.contains("permission denied") == true)

        let keptOutcome = SessionArchiveOutcome(
            session: failedOutcome.session,
            worktree: SessionWorktreeOutcome(
                status: .keptChanges,
                rawStatus: "kept_changes",
                reason: "dirty_files",
                message: "dirty"
            ),
            seq: 43
        )
        captured = nil
        SessionArchiveOutcomeHandler.handle(keptOutcome, onArchiveNotice: { captured = $0 }, reload: {})
        XCTAssertEqual(captured?.isFailure, false)
        XCTAssertTrue(captured?.message.contains("커밋되지 않은 변경") == true)

        let removedOutcome = SessionArchiveOutcome(
            session: failedOutcome.session,
            worktree: SessionWorktreeOutcome(status: .removed, rawStatus: "removed", reason: nil, message: nil),
            seq: 44
        )
        captured = nil
        SessionArchiveOutcomeHandler.handle(removedOutcome, onArchiveNotice: { captured = $0 }, reload: {})
        XCTAssertNil(captured)
    }
}
