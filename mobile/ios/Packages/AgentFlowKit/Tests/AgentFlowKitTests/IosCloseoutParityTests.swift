@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class IosCloseoutParityTests: XCTestCase {
    func testCompositionPinListDecodingSaveCheckAndManagedPinGating() throws {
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
              "selector": "core-stage1",
              "label": "기본 개발 흐름",
              "summary": "설계→구현→리뷰",
              "source": "builtin",
              "readOnly": true,
              "relPath": null,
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
              "selector": "parallel",
              "label": "병렬 흐름",
              "source": "builtin",
              "readOnly": true,
              "version": 1,
              "valid": true,
              "pinned": true,
              "selectable": true
            }
          ],
          "customs": [
            {
              "id": "team-flow",
              "selector": ".agent-flow/compositions/team-flow.yaml",
              "label": "team-flow",
              "source": "custom",
              "readOnly": false,
              "relPath": ".agent-flow/compositions/team-flow.yaml",
              "sha256": "deadbeef",
              "valid": true,
              "pinned": false,
              "selectable": false
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(CompositionListResponseDTO.self, from: Data(json.utf8))
        let list = dto.domain(fallbackProject: "fallback")

        XCTAssertEqual(list.builtins[0].displayTitle, "기본 개발 흐름")
        XCTAssertEqual(list.builtins[0].effectiveSelector, "core-stage1")
        XCTAssertTrue(list.builtins[0].isBuiltin)
        XCTAssertEqual(list.customs[0].relPath, ".agent-flow/compositions/team-flow.yaml")
        XCTAssertEqual(list.customs[0].effectiveSelector, ".agent-flow/compositions/team-flow.yaml")
        XCTAssertFalse(list.customs[0].isBuiltin)

        XCTAssertFalse(
            AfCompositionStartGate.evaluate(
                pin: list.pinnedComposition,
                item: list.builtins[0],
                managed: false,
                scope: .standard
            ).isAllowed
        )
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(
                pin: list.pinnedComposition,
                item: list.builtins[1],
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
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: nil, item: nil, scope: nil).isAllowed
        )
        XCTAssertFalse(
            AfCompositionStartGate.evaluate(pin: nil, item: nil, scope: .readonly).isAllowed
        )

        let checkJson = #"{"ok":true,"digest":"abc123def456","errors":[]}"#
        let checkResult = try JSONDecoder().decode(CompositionCheckResponseDTO.self, from: Data(checkJson.utf8)).domain
        XCTAssertTrue(checkResult.valid)
        XCTAssertEqual(checkResult.digest, "abc123def456")

        let saveJson = """
        {"id":"team-flow","selector":".agent-flow/compositions/team-flow.yaml","relPath":".agent-flow/compositions/team-flow.yaml","sha256":"0123abcd","check":{"ok":true,"digest":"0123abcd"}}
        """
        let saveOutcome = try JSONDecoder().decode(CompositionSaveResponseDTO.self, from: Data(saveJson.utf8)).domain(fallbackId: "x")
        XCTAssertEqual(saveOutcome.id, "team-flow")
        XCTAssertEqual(saveOutcome.sha256, "0123abcd")
        XCTAssertEqual(saveOutcome.check?.digest, "0123abcd")

        let newSaveEncoded = try JSONEncoder().encode(
            WorkflowCompositionClient.SaveBody(project: "p1", yaml: "version: 2\n", expectedSha256: nil)
        )
        let newSaveObj = try XCTUnwrap(JSONSerialization.jsonObject(with: newSaveEncoded) as? [String: Any])
        XCTAssertTrue(newSaveObj.keys.contains("expectedSha256"))
        XCTAssertTrue(newSaveObj["expectedSha256"] is NSNull)
    }

    func testStartResponseParses422Diagnostic409ConflictAnd200Refused() {
        let diag422 = Data(#"{"diagnostic":{"code":"composition_invalid","message":"rounds_max out of range"}}"#.utf8)
        XCTAssertThrowsError(try WorkflowCompositionClient.parseStartResponse(data: diag422, statusCode: 422)) { error in
            guard case DomainError.serverRefused(let code, let message) = error else {
                return XCTFail("expected serverRefused")
            }
            XCTAssertEqual(code, "composition_invalid")
            XCTAssertTrue(message.contains("rounds_max out of range"))
            let prefix = "작업 흐름 정의가 올바르지 않습니다:"
            XCTAssertEqual(message.components(separatedBy: prefix).count - 1, 1)
        }

        let pin409 = Data(#"{"error":{"code":"composition_conflicts_team_pin","message":"conflict"}}"#.utf8)
        XCTAssertThrowsError(try WorkflowCompositionClient.parseStartResponse(data: pin409, statusCode: 409)) { error in
            guard case DomainError.serverRefused(let code, let message) = error else {
                return XCTFail("expected serverRefused")
            }
            XCTAssertEqual(code, "composition_conflicts_team_pin")
            XCTAssertTrue(message.contains("팀 고정"))
        }

        let kitTooOld200 = Data(#"{"code":1,"stdout":"{\"refused\":\"kit_too_old\",\"message\":\"needs afdesk/5\"}\n","stderr":""}"#.utf8)
        XCTAssertThrowsError(try WorkflowCompositionClient.parseStartResponse(data: kitTooOld200, statusCode: 200)) { error in
            guard case DomainError.serverRefused(let code, let message) = error else {
                return XCTFail("expected serverRefused")
            }
            XCTAssertEqual(code, "kit_too_old")
            XCTAssertTrue(message.contains("kit"))
        }
    }

    func testServerToolCallSchemaRedactionMarkersAndWindowPreservation() throws {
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
                "kind": "tool_call",
                "toolKind": "command",
                "toolName": "Bash",
                "title": "Run auth check",
                "command": "curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9abc'",
                "output": { "text": "{\\"api_key\\":\\"supersecretvalue123\\"}" },
                "status": "failed",
                "exitCode": 1
              }
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 2,
              "item": {
                "id": "edit-1",
                "kind": "tool_call",
                "toolKind": "file_edit",
                "toolName": "Edit",
                "changes": [{ "path": "Sources/App.swift", "diff": "key=[REDACTED sha256:0123456789ab]" }]
              }
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 3,
              "item": {
                "id": "mcp-1",
                "kind": "tool_call",
                "toolKind": "mcp",
                "server": "afdesk_side_chat",
                "tool": "deliver_to_parent",
                "toolName": "mcp__afdesk_side_chat__deliver_to_parent",
                "status": "completed",
                "output": { "text": "{\\"deliveryStatus\\":\\"queued\\"}" }
              }
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1")
        let resolved = detail.resolvingCardState(session: detail.session, isResolved: true)

        XCTAssertTrue(detail.messages.isEmpty)
        XCTAssertEqual(resolved.activityCards.count, 3)

        let cmd = resolved.activityCards[0]
        XCTAssertEqual(cmd.kind, .command)
        XCTAssertTrue(cmd.hasRedaction)
        XCTAssertFalse(cmd.title.contains("eyJhbGciOiJIUzI1NiJ9abc"))
        XCTAssertTrue(cmd.detail?.contains("[REDACTED]") == true)
        XCTAssertFalse(cmd.detail?.contains("supersecretvalue123") == true)

        let edit = resolved.activityCards[1]
        XCTAssertEqual(edit.kind, .fileChange)
        XCTAssertEqual(edit.title, "Sources/App.swift")
        XCTAssertTrue(edit.hasRedaction)

        let mcp = resolved.activityCards[2]
        XCTAssertEqual(mcp.kind, .toolCall)
        XCTAssertEqual(mcp.title, "afdesk_side_chat.deliver_to_parent")
        XCTAssertTrue(mcp.detail?.contains("줄 섬") == true)
    }

    func testGitPrMergeGatingAndSideChatParentStateChecks() {
        let openPr = GitHubPrSummary(
            projectId: "p1",
            number: 42,
            title: "Closeout",
            state: "open",
            headBranch: "feat/a",
            baseBranch: "main",
            headSha: "abcdef123456"
        )
        let closedPr = GitHubPrSummary(
            projectId: "p1",
            number: 43,
            title: "Merged",
            state: "merged",
            headSha: "abcdef123456"
        )
        let noShaPr = GitHubPrSummary(
            projectId: "p1",
            number: 44,
            title: "No SHA",
            state: "open",
            headSha: nil
        )
        XCTAssertNil(SessionGitActionGate.mergeRefusalKo(scope: .standard, pr: openPr))
        XCTAssertNotNil(SessionGitActionGate.mergeRefusalKo(scope: .readonly, pr: openPr))
        XCTAssertNotNil(SessionGitActionGate.mergeRefusalKo(scope: .standard, pr: closedPr))
        XCTAssertNotNil(SessionGitActionGate.mergeRefusalKo(scope: .standard, pr: noShaPr))
        XCTAssertTrue(
            SessionGitActionGate.errorMessageKo(
                for: DomainError.serverRefused(code: "head_sha_mismatch", message: "stale")
            ).contains("변경")
        )

        let activeParent = ProjectSessionSummary(id: "parent-1", projectId: "p1", title: "Main", status: "idle")
        let archivedParent = ProjectSessionSummary(id: "parent-1", projectId: "p1", title: "Main", status: "archived")
        XCTAssertTrue(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-1",
                parentSession: activeParent,
                parentLookupKnown: true,
                hasInsertHandler: true,
                canCompose: true,
                isDisconnected: false,
                isArchived: false
            )
        )
        XCTAssertFalse(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-1",
                parentSession: archivedParent,
                parentLookupKnown: true,
                hasInsertHandler: true,
                canCompose: true,
                isDisconnected: false,
                isArchived: false
            )
        )
        XCTAssertFalse(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-1",
                parentSession: nil,
                parentLookupKnown: true,
                hasInsertHandler: true,
                canCompose: true,
                isDisconnected: false,
                isArchived: false
            )
        )
        XCTAssertFalse(
            SideChatComposerInsertPolicy.canInsertIntoMainChat(
                isSideChat: true,
                parentSessionId: "parent-1",
                parentSession: activeParent,
                parentLookupKnown: true,
                hasInsertHandler: false,
                canCompose: true,
                isDisconnected: false,
                isArchived: false
            )
        )
    }

    func testStartRequestIdRotationAndRedactionEdgeCases() {
        var tracker = AfStartRequestIdTracker()
        var seq = 0
        let nextId = { () -> String in
            seq += 1
            return "req-\(seq)"
        }
        let keyA = AfStartRequestKey(projectId: "p1", composition: "core-stage1", title: "T", task: "Do")
        let keyB = AfStartRequestKey(projectId: "p1", composition: "bugfix", title: "T", task: "Do")
        let keyC = AfStartRequestKey(projectId: "p2", composition: "core-stage1", title: "T", task: "Do")

        XCTAssertEqual(tracker.requestId(for: keyA, makeId: nextId), "req-1")
        XCTAssertEqual(tracker.requestId(for: keyA, makeId: nextId), "req-1")
        tracker.finishFailure(DomainError.transportFailure(.timedOut, "timeout"))
        XCTAssertEqual(tracker.requestId(for: keyA, makeId: nextId), "req-1")
        tracker.finishFailure(DomainError.serverRefused(code: "at_capacity", message: "busy"))
        XCTAssertEqual(tracker.requestId(for: keyA, makeId: nextId), "req-1")
        tracker.finishFailure(DomainError.serverRefused(code: "dirty_leader", message: "dirty"))
        XCTAssertEqual(tracker.requestId(for: keyA, makeId: nextId), "req-2")
        XCTAssertEqual(tracker.requestId(for: keyB, makeId: nextId), "req-3")
        XCTAssertEqual(tracker.requestId(for: keyC, makeId: nextId), "req-4")
        tracker.finishFailure(DomainError.serverRefused(code: "composition_invalid", message: "bad"))
        XCTAssertEqual(tracker.requestId(for: keyC, makeId: nextId), "req-5")

        let spaced = SecretRedactionMask.mask(#"password="correct horse battery""#)
        XCTAssertTrue(spaced.containsRedaction)
        XCTAssertEqual(spaced.text, #"password="[REDACTED]""#)

        let truncated = SecretRedactionMask.mask(#"api_key="supersecret_trunc"#)
        XCTAssertTrue(truncated.containsRedaction)
        XCTAssertEqual(truncated.text, #"api_key="[REDACTED]"#)

        let serverMarker = #"api_key=[REDACTED sha256:0123456789ab]"#
        let preserved = SecretRedactionMask.mask(serverMarker)
        XCTAssertTrue(preserved.containsRedaction)
        XCTAssertEqual(preserved.text, serverMarker)
    }

    func testArchiveWorktreeFailureNoticePreservesFailureToneAndDetail() throws {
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
        XCTAssertTrue(captured?.message.contains("permission denied") == true)
    }
}
