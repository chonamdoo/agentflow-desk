@testable import AgentFlowData
@testable import AgentFlowDomain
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
                "command": "echo api_key=docs-example-value",
                "output": { "text": "{\\"label\\":\\"normal-output\\"}" },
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
            },
            {
              "sessionId": "s1",
              "turnId": "t1",
              "position": 4,
              "item": {
                "id": "notice-1",
                "kind": "notice",
                "status": "completed",
                "level": "warning",
                "code": "team_result_missing",
                "message": "팀 결과가 빠졌을 수 있어요. 사용량은 약 12,345토큰이에요."
              }
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1")
        let resolved = detail.resolvingCardState(session: detail.session, isResolved: true)

        XCTAssertEqual(detail.messages.count, 1)
        let notice = try XCTUnwrap(detail.messages.first)
        XCTAssertTrue(notice.isNotice)
        XCTAssertFalse(notice.isError)
        XCTAssertEqual(notice.role, .system)
        XCTAssertEqual(notice.noticeLevel, "warning")
        XCTAssertEqual(notice.content, "팀 결과가 빠졌을 수 있어요. 사용량은 약 12,345토큰이에요.")
        XCTAssertFalse(notice.content.contains("team_result_missing"))
        XCTAssertEqual(resolved.activityCards.count, 3)

        let cmd = resolved.activityCards[0]
        XCTAssertEqual(cmd.kind, .command)
        XCTAssertFalse(cmd.hasRedaction)
        XCTAssertEqual(cmd.title, "echo api_key=docs-example-value")
        XCTAssertEqual(cmd.detail, #"{"label":"normal-output"}"#)

        let edit = resolved.activityCards[1]
        XCTAssertEqual(edit.kind, .fileChange)
        XCTAssertEqual(edit.title, "Sources/App.swift")
        XCTAssertTrue(edit.hasRedaction)
        XCTAssertTrue(edit.detail?.contains("[REDACTED sha256:0123456789ab]") == true)

        let mcp = resolved.activityCards[2]
        XCTAssertEqual(mcp.kind, .toolCall)
        XCTAssertEqual(mcp.title, "afdesk_side_chat.deliver_to_parent")
        XCTAssertTrue(mcp.detail?.contains("줄 섬") == true)

        let unredactedSamples = [
            #"password="correct horse battery""#,
            #"api_key="docs_example_trunc"#,
            "Authorization: Bearer example_docs_token_12345",
            "sk-example_docs_token_123456"
        ]
        for sample in unredactedSamples {
            let card = SessionActivityCard(
                id: "sample-\(sample.count)",
                kind: .command,
                title: sample,
                detail: sample
            )
            XCTAssertFalse(card.hasRedaction)
            XCTAssertEqual(card.title, sample)
            XCTAssertEqual(card.detail, sample)
        }

        let serverMarker = #"api_key=[REDACTED sha256:0123456789ab]"#
        let markerCard = SessionActivityCard(
            id: "marker-1",
            kind: .fileChange,
            title: "Sources/Config.swift",
            detail: serverMarker
        )
        XCTAssertTrue(markerCard.hasRedaction)
        XCTAssertEqual(markerCard.detail, serverMarker)
        XCTAssertTrue(SecretRedactionMask.containsMarker("[REDACTED]"))
        XCTAssertTrue(SecretRedactionMask.containsMarker("<redacted>"))
        XCTAssertTrue(SecretRedactionMask.containsMarker(serverMarker))
        XCTAssertFalse(SecretRedactionMask.containsMarker("echo api_key=docs-example-value"))

        let serverFlagCard = SessionActivityCard(
            id: "flag-1",
            kind: .command,
            title: "echo normal",
            detail: "ok",
            hasRedaction: true
        )
        XCTAssertTrue(serverFlagCard.hasRedaction)
        XCTAssertEqual(serverFlagCard.title, "echo normal")
        XCTAssertEqual(serverFlagCard.detail, "ok")

        var noticeCursor = DeskRealtimeFrameParser.SessionCursor()
        let noticeStartedFrame = Data("""
        {
          "type": "events",
          "events": [
            {
              "seq": 10,
              "type": "agent.item.started",
              "payload": {
                "sessionId": "s1",
                "turnId": "t2",
                "item": {
                  "id": "notice-rt-1",
                  "kind": "notice",
                  "status": "in_progress",
                  "level": "warning",
                  "message": "실시간 경고 안내예요."
                }
              }
            }
          ]
        }
        """.utf8)
        let startedEvents = DeskRealtimeFrameParser.parseSessionEvents(
            from: noticeStartedFrame,
            sessionId: "s1",
            cursor: &noticeCursor
        )
        XCTAssertEqual(startedEvents, [.changed(sessionId: "s1")])

        let noticeUpdatedFrame = Data("""
        {
          "type": "events",
          "events": [
            {
              "seq": 11,
              "type": "agent.item.updated",
              "payload": {
                "sessionId": "s1",
                "turnId": "t2",
                "item": {
                  "id": "notice-rt-1",
                  "kind": "notice",
                  "status": "completed",
                  "level": "warning",
                  "message": "실시간 경고 안내예요."
                }
              }
            }
          ]
        }
        """.utf8)
        let updatedEvents = DeskRealtimeFrameParser.parseSessionEvents(
            from: noticeUpdatedFrame,
            sessionId: "s1",
            cursor: &noticeCursor
        )
        XCTAssertEqual(updatedEvents, [.changed(sessionId: "s1")])

        let withdrawnSkill = ComposerDirectoryWithdrawnInfo(reason: "보안 정책으로 철회됨", replacement: "safe-skill-v2")
        XCTAssertEqual(withdrawnSkill.reason, "보안 정책으로 철회됨")
        XCTAssertEqual(withdrawnSkill.replacement, "safe-skill-v2")
        let entry = ComposerDirectoryEntry(name: "old-skill", kind: .skill, withdrawn: withdrawnSkill)
        XCTAssertEqual(entry.withdrawn?.replacement, "safe-skill-v2")
    }

    func testRedactionPreventsHexSuffixAndFreeformScopeTargetBypass() throws {
        let validHex = "redacted-turn-0123456789ab"
        XCTAssertEqual(IosJourneyRedactor.redactValue(field: "turn", raw: validHex), validHex)

        let nonHexBypass = "redacted-turn-zzzzzzzzzzzz"
        let rehashedNonHex = IosJourneyRedactor.redactValue(field: "turn", raw: nonHexBypass)
        XCTAssertNotEqual(rehashedNonHex, nonHexBypass)
        XCTAssertTrue(rehashedNonHex.hasPrefix("redacted-turn-"))
        XCTAssertEqual(rehashedNonHex.count, "redacted-turn-".count + 12)

        let nonAsciiBypass = "redacted-turn-0123456789a!"
        XCTAssertNotEqual(IosJourneyRedactor.redactValue(field: "turn", raw: nonAsciiBypass), nonAsciiBypass)

        let secretScopeCmd = IosJourneyCommand.revokeAndAttemptStaleCredential(
            scope: "cds_secret_token_987654",
            attemptWrite: true
        )
        let redactedScopeCmd = IosJourneyRedactor.redactCommand(secretScopeCmd)
        let scopeJson = try String(decoding: JSONEncoder().encode(redactedScopeCmd), as: UTF8.self)
        XCTAssertFalse(scopeJson.contains("cds_secret_token_987654"))
        XCTAssertTrue(scopeJson.contains("redacted-scope-"))

        let secretTargetCmd = IosJourneyCommand.attemptReadonlyMutation(
            target: "Bearer_secret_api_key_xyz",
            provider: .claude
        )
        let redactedTargetCmd = IosJourneyRedactor.redactCommand(secretTargetCmd)
        let targetJson = try String(decoding: JSONEncoder().encode(redactedTargetCmd), as: UTF8.self)
        XCTAssertFalse(targetJson.contains("Bearer_secret_api_key_xyz"))
        XCTAssertTrue(targetJson.contains("redacted-target-"))
        XCTAssertFalse(secretTargetCmd.kindTag.contains("Bearer_secret_api_key_xyz"))

        let allowedScope = IosJourneyRedactor.redactCommand(
            .revokeAndAttemptStaleCredential(scope: "mobile:readonly", attemptWrite: false)
        )
        XCTAssertEqual(allowedScope, .revokeAndAttemptStaleCredential(scope: "mobile:readonly", attemptWrite: false))

        let allowedTarget = IosJourneyRedactor.redactCommand(
            .attemptReadonlyMutation(target: "patch_settings", provider: .codex)
        )
        XCTAssertEqual(allowedTarget, .attemptReadonlyMutation(target: "patch_settings", provider: .codex))
    }

    func testTempFileManagerIsolationPermissionsAndSweep() throws {
        let baseDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-fv-test-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let staleDir = baseDir
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: staleDir, withIntermediateDirectories: true)
        let staleFile = staleDir.appendingPathComponent("stale.pdf")
        try Data("stale".utf8).write(to: staleFile)

        let manager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: true)
        XCTAssertFalse(FileManager.default.fileExists(atPath: staleDir.path))

        let previewURL = try manager.writePreviewFile(data: Data("pdf-data".utf8), filename: "../evil/report.pdf")
        XCTAssertTrue(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertEqual(previewURL.lastPathComponent, "report.pdf")
        let resourceValues = try previewURL.resourceValues(forKeys: [.isExcludedFromBackupKey])
        XCTAssertEqual(resourceValues.isExcludedFromBackup, true)
        let attrs = try FileManager.default.attributesOfItem(atPath: previewURL.path)
        XCTAssertEqual((attrs[.posixPermissions] as? NSNumber)?.intValue, 0o600)

        let exportURL = try manager.createExportCopy(data: Data("pdf-data".utf8), filename: "report.pdf")
        XCTAssertNotEqual(exportURL.deletingLastPathComponent(), previewURL.deletingLastPathComponent())

        manager.cleanupPreview()
        XCTAssertFalse(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: exportURL.path))

        manager.cleanupExportCopy(exportURL)
        XCTAssertFalse(FileManager.default.fileExists(atPath: exportURL.path))
    }

    func testApiClientBlocksCleartextBearerToRemoteHostAndExternalHosts() async throws {
        let client = AgentFlowAPIClient()

        do {
            let _: ServerHealth = try await client.get(
                baseURL: try XCTUnwrap(URL(string: "http://192.168.1.20:4317")),
                path: "/api/health",
                bearerToken: "cds_secret"
            )
            XCTFail("Expected cleartext Bearer to non-loopback host to fail")
        } catch let error as DomainError {
            XCTAssertEqual(error, .invalidInput("HTTPS is required for authenticated remote requests."))
        }

        do {
            let _: ServerHealth = try await client.get(
                baseURL: try XCTUnwrap(URL(string: "https://attacker.example")),
                path: "/api/health",
                bearerToken: "cds_secret"
            )
            XCTFail("Expected external host to fail")
        } catch let error as DomainError {
            XCTAssertEqual(error, .invalidInput("External hosts are not permitted."))
        }
    }

    func testProjectModeCapabilitiesAndProjectDecodingFailClosed() throws {
        let availableJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "available" }
            }
          },
          "projects": [
            {
              "id": "p-gen",
              "name": "기획",
              "path": "/work/plan",
              "isGitRepo": false,
              "projectMode": "general",
              "codeScopeGlobs": null
            },
            {
              "id": "p-mix",
              "name": "혼합",
              "path": "/work/mix",
              "isGitRepo": true,
              "projectMode": "mixed",
              "codeScopeGlobs": ["src/**", "tests/**"]
            },
            {
              "id": "p-code",
              "name": "코드",
              "path": "/work/code",
              "isGitRepo": true,
              "projectMode": "coding",
              "codeScopeGlobs": null
            },
            {
              "id": "p-unknown",
              "name": "미지",
              "path": "/work/unknown",
              "isGitRepo": false,
              "projectMode": "experimental"
            },
            {
              "id": "p-missing",
              "name": "누락",
              "path": "/work/missing",
              "isGitRepo": false
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(availableJSON.utf8))
        let caps = DtoMapper.mapPhaseBCapabilities(dto.capabilities)
        XCTAssertTrue(caps.supportsProjectsModes)

        let projects = DtoMapper.mapRegisteredProjects(dto)
        XCTAssertEqual(projects.count, 5)
        XCTAssertEqual(projects[0].projectMode, .general)
        XCTAssertTrue(projects[0].isGeneralProject)
        XCTAssertNil(projects[0].codeScopeGlobs)
        XCTAssertEqual(projects[1].projectMode, .mixed)
        XCTAssertFalse(projects[1].isGeneralProject)
        XCTAssertEqual(projects[1].codeScopeGlobs, ["src/**", "tests/**"])
        XCTAssertEqual(projects[2].projectMode, .coding)
        XCTAssertFalse(projects[2].isGeneralProject)
        XCTAssertNil(projects[3].projectMode)
        XCTAssertFalse(projects[3].isGeneralProject)
        XCTAssertNil(projects[4].projectMode)
        XCTAssertFalse(projects[4].isGeneralProject)

        let uppercaseJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "AVAILABLE" }
            }
          }
        }
        """
        let uppercase = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(uppercaseJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(uppercase.capabilities).supportsProjectsModes)

        let wrongSchemaJSON = """
        {
          "capabilities": {
            "schema": 2,
            "items": {
              "projects.modes": { "state": "available" }
            }
          }
        }
        """
        let wrongSchema = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(wrongSchemaJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(wrongSchema.capabilities).supportsProjectsModes)

        let unavailableJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "unavailable", "reason": "disabled" }
            }
          }
        }
        """
        let unavailable = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(unavailableJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(unavailable.capabilities).supportsProjectsModes)
    }

    func testWritingTemplateFromServerCatalogMapsBothSkillsOnce() throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let data = try Data(contentsOf: root.appendingPathComponent("server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"))
        let source = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let entries = try XCTUnwrap(source["templates"] as? [[String: Any]])
        let listings = try entries.map { try XCTUnwrap($0["listing"] as? [String: Any]) }
        let payload = try JSONSerialization.data(withJSONObject: [
            "categories": try XCTUnwrap(source["categories"]), "templates": listings, "asOf": 0
        ])
        let dto = try JSONDecoder().decode(BotTemplatesResponseDTO.self, from: payload)
        let rows = DtoMapper.mapTemplatesCatalog(dto).templates.filter { $0.templateId == "writing-editor" }
        XCTAssertEqual(rows.count, 1)
        let writing = try XCTUnwrap(rows.first)
        XCTAssertEqual(writing.titleKo, "글쓰기")
        XCTAssertEqual(writing.galleryCategory, "planning_docs")
        XCTAssertEqual(writing.bundledSkillNamesKo, ["업무 글쓰기", "원고 쓰기와 퇴고"])
        XCTAssertFalse(writing.needsSetup)
        XCTAssertEqual(writing.executionMode, .singlePass)
    }

    func testHealthStudioDtoMapperFailsClosedOnUnknownEnumsAndForgedNotAfRunDone() throws {
        let specSha = String(repeating: "a", count: 64)
        let healthJson = """
        {
          "schemaVersion": "bot-skill-health/1",
          "generatedAt": "2026-12-03T08:00:00Z",
          "windowDays": 30,
          "bundledSkillCount": 12,
          "summary": {
            "windowDays": 30,
            "totalBots": 1,
            "healthyBots": 1,
            "degradedBots": 0,
            "failingBots": 0,
            "idleBots": 0,
            "totalPinnedSkills": 1,
            "openOrphanedMessages": 0,
            "overallCacheHitRatio": 0.75
          },
          "bots": [
            {
              "botId": "bot-coder",
              "slug": "coder",
              "displayName": "코딩 전문가",
              "state": "active",
              "pinnedSkillCount": 1,
              "totalAssistantMessages": 20,
              "doneCount": 20,
              "failedCount": 0,
              "openCount": 0,
              "successRate": 1.0,
              "usageTurns": 20,
              "inputTokens": 12000,
              "cacheReadTokens": 45000,
              "cacheWriteTokens": 3000,
              "cacheHitRatio": 0.75,
              "estimatedCostUsd": 1.25,
              "healthStatus": "mystery_state"
            }
          ],
          "skills": []
        }
        """
        let invalidHealthDto = try JSONDecoder().decode(BotSkillHealthSummaryDTO.self, from: Data(healthJson.utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapHealthSummary(invalidHealthDto))

        func reproJson(surface: String = "ios", notAfRunDone: Bool = true) -> String {
            """
            {
              "schemaVersion": "oncall-repro/1",
              "planId": "repro-abc123-deadbeef",
              "createdAt": "2026-12-03T08:01:00Z",
              "updatedAt": "2026-12-03T08:01:00Z",
              "title": "봇 대화 화면 503 오류",
              "incidentSummary": "봇 상세에서 503 응답이 반복됩니다.",
              "surface": "\(surface)",
              "severity": "high",
              "baselineRef": "HEAD~1",
              "targetRef": "main",
              "affectedRoute": "/api/bots/health-summary",
              "targetUrl": "https://example.com/bots",
              "executionMode": "read_only_sandbox",
              "approvalStatus": "awaiting_owner_approval",
              "decisionActor": null,
              "decisionReason": null,
              "decidedAt": null,
              "signals": {
                "httpStatuses": [503],
                "errorClasses": ["TimeoutError"],
                "routes": ["/api/bots/health-summary"],
                "selectors": ["ios-id:health-studio-screen"],
                "candidateRefs": ["edee263"],
                "featureMapJourneys": ["health_studio"]
              },
              "steps": [
                {
                  "stepIndex": 1,
                  "id": "step-1",
                  "title": "기준 커밋 응답 확인",
                  "tool": "http_probe",
                  "targetRef": "HEAD~1",
                  "actionSummary": "읽기 전용 상태 확인을 수행합니다.",
                  "readOnly": true,
                  "requiresApproval": true,
                  "maxDurationSec": 30
                }
              ],
              "evidenceReceipt": {
                "specSha256": "\(specSha)",
                "redactionApplied": true,
                "redactedFieldCount": 2,
                "paidLlmCalls": 0,
                "autoMutate": false,
                "notAfRunDone": \(notAfRunDone ? "true" : "false"),
                "verifiedScope": ["secret_redaction_clean", "git_refs_validated"],
                "unverifiedScope": ["live_sandbox_execution_not_run"]
              }
            }
            """
        }

        let validReproDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(reproJson().utf8))
        XCTAssertNoThrow(try HealthStudioDtoMapper.mapReproPlan(validReproDto))

        let forgedReproDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(reproJson(notAfRunDone: false).utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapReproPlan(forgedReproDto))

        let unknownSurfaceDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(reproJson(surface: "smartwatch").utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapReproPlan(unknownSurfaceDto))
    }

    func testDecodeAndEncodeRecallWirePayloadsMatchRustContract() throws {
        let sampleSha = String(repeating: "a1b2c3d4", count: 8)
        let searchJson = #"""
        {
          "query": "백업",
          "hits": [
            {
              "sessionId": "sess-1",
              "threadId": "sess-1",
              "itemId": "item-1",
              "anchorItemId": "item-1",
              "kind": "user_message",
              "speakerOrigin": "owner",
              "projectId": "proj-1",
              "visibilityScope": "private_session",
              "snippet": "배포 전에는 반드시 마이그레이션 백업을 확인하세요.",
              "createdAt": "2026-12-16T01:00:00Z"
            }
          ],
          "nextCursor": "42"
        }
        """#
        let decodedSearch = try JSONDecoder().decode(OwnerTranscriptSearchResponse.self, from: Data(searchJson.utf8))
        XCTAssertEqual(decodedSearch.query, "백업")
        XCTAssertEqual(decodedSearch.hits.count, 1)
        XCTAssertEqual(decodedSearch.hits.first?.speakerOrigin, "owner")
        XCTAssertEqual(decodedSearch.nextCursor, "42")

        let source = OwnerItemSource(
            sessionId: "sess-1",
            threadId: "sess-1",
            itemId: "item-1",
            kind: "user_message",
            speakerOrigin: "owner",
            projectId: "proj-1",
            visibilityScope: ConversationRecallContract.visibilityPrivateSession,
            contentRevision: 1,
            contentSha256: sampleSha,
            text: "배포 전에는 반드시 마이그레이션 백업을 확인하세요.",
            createdAt: "2026-12-16T01:00:00Z",
            updatedAt: "2026-12-16T01:00:00Z"
        )
        let quoteRefData = try JSONEncoder().encode(source.quoteRef)
        let quoteRefObject = try XCTUnwrap(JSONSerialization.jsonObject(with: quoteRefData) as? [String: Any])
        XCTAssertEqual(Set(quoteRefObject.keys), ["sessionId", "itemId", "contentRevision", "contentSha256"])
        XCTAssertNil(quoteRefObject["text"])

        let listJson = #"""
        {
          "items": [
            {
              "memoryId": "mem-1",
              "approvedBy": "desktop_owner:local-human",
              "sourceSessionId": "sess-1",
              "sourceItemId": "item-1",
              "contentRevision": 1,
              "contentSha256": "\#(sampleSha)",
              "projectId": "proj-1",
              "targetKind": "new_session",
              "visibilityScope": "private_session",
              "pinned": true,
              "approvedAt": "2026-12-16T02:00:00Z",
              "status": "active",
              "supersedesId": null,
              "statusReason": null,
              "updatedAt": "2026-12-16T02:00:00Z"
            }
          ],
          "nextSession": {
            "memoryIds": ["mem-1"],
            "skipped": [
              { "memoryId": "mem-2", "reasonCode": "excluded_this_request" }
            ],
            "totalBytes": 512
          }
        }
        """#
        let decodedList = try JSONDecoder().decode(RecallMemoryListResponse.self, from: Data(listJson.utf8))
        XCTAssertEqual(decodedList.items.first?.memoryId, "mem-1")
        XCTAssertEqual(decodedList.items.first?.pinned, true)
        XCTAssertEqual(decodedList.nextSession?.memoryIds, ["mem-1"])
        XCTAssertEqual(decodedList.nextSession?.skipped.first?.reasonCode, "excluded_this_request")
        XCTAssertEqual(decodedList.nextSession?.totalBytes, 512)

        let auditJson = #"""
        {
          "items": [
            {
              "auditId": "aud-1",
              "actor": "mobile:standard",
              "action": "one_shot_quote",
              "sourceSessionId": "sess-1",
              "sourceItemId": "item-1",
              "memoryId": null,
              "targetSessionId": "sess-2",
              "clientMessageId": "cmid-1",
              "at": "2026-12-16T03:00:00Z",
              "decision": "allow",
              "reasonCode": null
            }
          ]
        }
        """#
        let decodedAudit = try JSONDecoder().decode(RecallAuditListResponse.self, from: Data(auditJson.utf8))
        XCTAssertEqual(decodedAudit.items.count, 1)
        XCTAssertEqual(decodedAudit.items.first?.decision, "allow")

        let messageDto = SendSessionMessageRequestDTO(
            text: "적용해 주세요",
            quoteRefs: [source.quoteRef],
            excludeMemoryIds: ["mem-2"],
            clientMessageId: "cmid-99"
        )
        let msgData = try JSONEncoder().encode(messageDto)
        let msgObject = try XCTUnwrap(JSONSerialization.jsonObject(with: msgData) as? [String: Any])
        XCTAssertEqual(msgObject["clientMessageId"] as? String, "cmid-99")
        XCTAssertEqual((msgObject["quoteRefs"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual(msgObject["excludeMemoryIds"] as? [String], ["mem-2"])

        let plainDto = SendSessionMessageRequestDTO(text: "일반 메시지")
        let plainData = try JSONEncoder().encode(plainDto)
        let plainObject = try XCTUnwrap(JSONSerialization.jsonObject(with: plainData) as? [String: Any])
        XCTAssertNil(plainObject["quoteRefs"])
        XCTAssertNil(plainObject["excludeMemoryIds"])

        let discoveryStatus = ProviderModelDiscoveryStatus(
            status: "failed",
            failureKind: .allOmitted,
            error: nil,
            omittedModelCount: 2,
            omittedModelReasons: [
                OmittedModelReason(reason: "unsupported_model", count: 2, samples: ["legacy-1"])
            ]
        )
        XCTAssertTrue(discoveryStatus.hasNotice)
        XCTAssertTrue((discoveryStatus.noticeSummaryKo(providerName: "Codex") ?? "").contains("2개"))
        XCTAssertEqual(ModelDiscoveryFailureKind.authRequired.summaryKo, "로그인이 필요해 모델 목록을 불러오지 못했어요.")

        let replayJson = """
        {"workflowRun":{"workflowRunId":"run-1","botId":"bot-1","workflowId":"wf-1","status":"succeeded","currentStepIndex":1,"stepCount":1,"completedSteps":1,"runNumber":4,"definitionVersion":2},
         "snapshot":{"version":2,"definitionSha256":"sha-def","nodes":[{"nodeId":"n1","stepIndex":0,"stepName":"검증","kind":"shell","displayState":"succeeded"}]},
         "steps":[{"nodeId":"n1","stepIndex":0,"attempt":1,"stepName":"검증","kind":"shell","status":"done","displayState":"succeeded"}]}
        """
        let replayDto = try JSONDecoder().decode(WorkflowRunStepsResponseDTO.self, from: Data(replayJson.utf8))
        let replay = DtoMapper.mapWorkflowRunReplay(replayDto)
        XCTAssertEqual(replay.workflowRun?.runNumber, 4)
        XCTAssertEqual(replay.workflowRun?.definitionVersion, 2)
        XCTAssertEqual(replay.snapshot?.nodes.first?.displayState, .succeeded)

        let trialJson = """
        {"trial":{"trialId":"tr-1","botId":"bot-1","status":"passed","revision":3,"generation":1,"attempt":1,
          "usage":{"modelCalls":2,"tokens":500,"elapsedMs":1200},
          "steps":[{"index":0,"name":"점검","kind":"llm","state":"succeeded","displayState":"succeeded","errorCode":null}],
          "verifiedTrialReceipt":{"behaviorSha256":"sha-b","policyEpoch":2}}}
        """
        let trialDto = try JSONDecoder().decode(WorkflowTrialResponseDTO.self, from: Data(trialJson.utf8))
        let trial = DtoMapper.mapWorkflowTrial(trialDto.trial)
        XCTAssertEqual(trial.trialId, "tr-1")
        XCTAssertNil(trial.verifiedTrialReceipt?.botPolicyPins)
        XCTAssertEqual(trial.steps.first?.stepName, "점검")
        XCTAssertEqual(trial.steps.first?.displayState, .succeeded)

        let desktopTrialPinsJson = """
        {"trial":{"trialId":"tr-2","botId":"bot-1","status":"passed",
          "verifiedTrialReceipt":{"behaviorSha256":"sha-b","policyEpoch":2,"botPolicyPins":{"maxRisk":2,"allowedTools":["read"]}}}}
        """
        let desktopTrialDto = try JSONDecoder().decode(WorkflowTrialResponseDTO.self, from: Data(desktopTrialPinsJson.utf8))
        let desktopTrial = DtoMapper.mapWorkflowTrial(desktopTrialDto.trial)
        XCTAssertEqual(desktopTrial.verifiedTrialReceipt?.botPolicyPins?["maxRisk"], "2")

        let skillTrust = ProjectSkillTrustSnapshot(
            version: nil,
            limit: 20,
            saved: [ProjectSkillApprovalEntry(source: ".claude/skills", slug: "deploy", sha256: "abc")],
            candidates: [
                ProjectSkillCandidateEntry(
                    approval: ProjectSkillApprovalEntry(source: ".claude/skills", slug: "deploy", sha256: "abc"),
                    name: "Deploy",
                    approved: true
                ),
                ProjectSkillCandidateEntry(
                    approval: ProjectSkillApprovalEntry(source: ".claude/skills", slug: "untrusted", sha256: "def"),
                    name: "Untrusted",
                    approved: false
                )
            ],
            issues: []
        )
        XCTAssertNil(skillTrust.version)
        let evaluated = ProjectSkillTrustEvaluation.evaluate(trust: skillTrust, isError: false)
        XCTAssertTrue(evaluated.isSlashSkillAllowed("deploy", source: ".claude/skills"))
        XCTAssertFalse(evaluated.isSlashSkillAllowed("untrusted", source: ".claude/skills"))
        let failedTrust = ProjectSkillTrustEvaluation.evaluate(trust: nil, isError: true)
        XCTAssertTrue(failedTrust.isSlashSkillAllowed("my-user-skill", source: "user"))
        XCTAssertTrue(failedTrust.isSlashSkillAllowed("bundled-skill", source: "bundled"))
        XCTAssertFalse(failedTrust.isSlashSkillAllowed("repo-skill", source: ".claude/skills"))
    }
}
