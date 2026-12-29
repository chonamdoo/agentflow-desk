import AgentFlowAGUI
import AgentFlowDesignSystem
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import CryptoKit
import Foundation
import XCTest

#if os(macOS)
final class NaraInlineReportRealServerTests: XCTestCase {
    private func fixturesRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        return url.appendingPathComponent("design/fixtures/inline-reports/v1", isDirectory: true)
    }

    private func loadFixtureObject(_ filename: String) throws -> [String: Any] {
        let data = try Data(contentsOf: fixturesRoot().appendingPathComponent(filename))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func sqlLiteral(_ raw: String) -> String {
        "'\(raw.replacingOccurrences(of: "'", with: "''"))'"
    }

    private func compactJSONString(_ object: Any) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: object, options: [])
        return String(decoding: data, as: UTF8.self)
    }

    @MainActor
    func testRealServerRoundTripsInlineReportV1AndUnknownV2FallbackWithoutApprovals() async throws {
        try await LiveDesk.run { desk in
            let workDir = URL(fileURLWithPath: NSTemporaryDirectory())
                .appendingPathComponent("af-ios-d17-live-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: workDir) }

            let projectResp = try await desk.call(
                "POST",
                "/api/projects",
                ["name": "nara-inline-report-ios", "source": ["type": "local", "path": workDir.path]]
            )
            let project = try XCTUnwrap(projectResp["project"] as? [String: Any])
            let projectId = try XCTUnwrap(project["id"] as? String)

            let sessionResp = try await desk.call(
                "POST",
                "/api/sessions",
                [
                    "provider": "claude",
                    "role": "worker",
                    "autonomy": "supervised",
                    "cwd": workDir.path,
                    "projectId": projectId,
                    "title": "Inline report iOS live"
                ]
            )
            let sessionId = try XCTUnwrap(sessionResp["sessionId"] as? String)

            let completeFixture = try loadFixtureObject("01-complete-report.json")
            let completeWire = try XCTUnwrap(completeFixture["wire"] as? [String: Any])
            let completeJson = try compactJSONString(completeWire)

            let unknownFixture = try loadFixtureObject("09-unknown-version.json")
            let unknownCases = try XCTUnwrap(unknownFixture["cases"] as? [[String: Any]])
            let v2Wire = try XCTUnwrap(unknownCases.first?["wire"] as? [String: Any])
            let v2Json = try compactJSONString(v2Wire)

            let threadId = "th-report-ios-live"
            let turnId = "tu-report-ios-live"
            let ts = "2026-12-26T10:00:00Z"

            _ = try desk.sql(
                "INSERT INTO threads (session_id, id, created_at) VALUES (\(sqlLiteral(sessionId)), \(sqlLiteral(threadId)), \(sqlLiteral(ts))); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (\(sqlLiteral(sessionId)), \(sqlLiteral(turnId)), \(sqlLiteral(threadId)), 'completed', \(sqlLiteral(ts)), 'user'); " +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES " +
                "(\(sqlLiteral(sessionId)), 'item-rep-001', \(sqlLiteral(threadId)), \(sqlLiteral(turnId)), 0, 'assistant_message', 'completed', \(sqlLiteral(completeJson)), \(sqlLiteral(ts)), \(sqlLiteral(ts))), " +
                "(\(sqlLiteral(sessionId)), 'item-rep-009-v2', \(sqlLiteral(threadId)), \(sqlLiteral(turnId)), 1, 'assistant_message', 'completed', \(sqlLiteral(v2Json)), \(sqlLiteral(ts)), \(sqlLiteral(ts)));"
            )

            let phone = try await desk.pair(.standard)
            let repo = phone.repository()
            let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.messages.count, 2)

            let completeCores = GenUiActivityMapper.blocks(
                fromCoreGenuiBlocksJson: detail.messages[0].genuiBlocksJson,
                agentName: "어시스턴트"
            )
            let completePartition = NaraInlineReportParser.partition(completeCores)
            XCTAssertEqual(completePartition.reports.count, 4)
            XCTAssertEqual(
                completePartition.reports.compactMap { $0.block.inlineReport?.role },
                [.kpi, .comparison, .progress, .table]
            )
            XCTAssertTrue(completePartition.others.isEmpty)

            let fallbackCores = GenUiActivityMapper.blocks(
                fromCoreGenuiBlocksJson: detail.messages[1].genuiBlocksJson,
                agentName: "어시스턴트"
            )
            let fallbackPartition = NaraInlineReportParser.partition(fallbackCores)
            XCTAssertEqual(fallbackPartition.reports.count, 1)
            XCTAssertEqual(fallbackPartition.reports[0].block.presentation, "report.v2")
            XCTAssertNil(fallbackPartition.reports[0].block.inlineReport)
            XCTAssertFalse(fallbackPartition.reports[0].block.columns.isEmpty)

            let approvalsCount = try desk.sql("SELECT COUNT(*) FROM bot_approvals;").trimmingCharacters(in: .whitespacesAndNewlines)
            XCTAssertEqual(approvalsCount, "0")
        }
    }

    @MainActor
    func testRealServerAttributedHtmlTurnResultCoexistsWithReportV1RecoversAfter409AndClearsOnRevoke() async throws {
        try await LiveDesk.run { desk in
            let workDir = URL(fileURLWithPath: NSTemporaryDirectory())
                .appendingPathComponent("af-ios-html-live-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: workDir) }

            let projectResp = try await desk.call(
                "POST",
                "/api/projects",
                ["name": "session-html-ios", "source": ["type": "local", "path": workDir.path]]
            )
            let project = try XCTUnwrap(projectResp["project"] as? [String: Any])
            let projectId = try XCTUnwrap(project["id"] as? String)

            let sessionResp = try await desk.call(
                "POST",
                "/api/sessions",
                [
                    "provider": "claude",
                    "role": "worker",
                    "autonomy": "supervised",
                    "cwd": workDir.path,
                    "projectId": projectId,
                    "title": "Session HTML iOS live"
                ]
            )
            let sessionId = try XCTUnwrap(sessionResp["sessionId"] as? String)

            let completeFixture = try loadFixtureObject("01-complete-report.json")
            let completeWire = try XCTUnwrap(completeFixture["wire"] as? [String: Any])
            let completeJson = try compactJSONString(completeWire)

            let threadId = "th-html-ios-live"
            let turnId = "tu-html-ios-live"
            let itemId = "item-rep-001"
            let ts = "2026-12-30T03:00:00Z"

            _ = try desk.sql(
                "INSERT INTO threads (session_id, id, created_at) VALUES (\(sqlLiteral(sessionId)), \(sqlLiteral(threadId)), \(sqlLiteral(ts))); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (\(sqlLiteral(sessionId)), \(sqlLiteral(turnId)), \(sqlLiteral(threadId)), 'completed', \(sqlLiteral(ts)), 'user'); " +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES " +
                "(\(sqlLiteral(sessionId)), \(sqlLiteral(itemId)), \(sqlLiteral(threadId)), \(sqlLiteral(turnId)), 0, 'assistant_message', 'completed', \(sqlLiteral(completeJson)), \(sqlLiteral(ts)), \(sqlLiteral(ts)));"
            )

            let rawHtml = """
            <!doctype html><html><body><section><h2>성능 보고서</h2><p>응답 시간이 줄었어요.</p><table><thead><tr><th>항목</th><th>값</th></tr></thead><tbody><tr><td>지연</td><td>80 ms</td></tr></tbody></table><script>window.__xss=1</script><img src="https://evil.example/pixel.png"></section></body></html>
            """
            let htmlData = Data(rawHtml.utf8)
            let sha256 = SHA256.hash(data: htmlData).map { String(format: "%02x", $0) }.joined()
            let artifactId = "tres-\(sha256)"
            let relPath = "artifacts/\(sessionId)/results/summary.html"
            let fileURL = desk.homeDir.appendingPathComponent(relPath)
            try FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try htmlData.write(to: fileURL)

            _ = try desk.sql(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at) VALUES " +
                "(\(sqlLiteral(artifactId)), 'file', 'summary.html', 'text/html', \(sqlLiteral(relPath)), \(htmlData.count), \(sqlLiteral(sha256)), \(sqlLiteral(projectId)), \(sqlLiteral(sessionId)), \(sqlLiteral(threadId)), \(sqlLiteral(itemId)), \(sqlLiteral(ts)));"
            )

            let phone = try await desk.pair(.standard)
            let repo = phone.repository()
            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.messages.count, 1)
            let assistant = detail.messages[0]
            XCTAssertEqual(assistant.threadId, threadId)

            let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: assistant.genuiBlocksJson, agentName: "어시스턴트")
            let reportPartition = NaraInlineReportParser.partition(cores)
            XCTAssertEqual(reportPartition.reports.count, 4)

            let scope = SessionHtmlArtifactScope(
                sessionId: sessionId,
                hostId: phone.profile.id,
                origin: phone.profile.baseURL.absoluteString,
                hostEnvironmentId: phone.profile.environmentId,
                authContextKey: "\(phone.profile.id):1:standard:1",
                pairedGeneration: 1,
                scope: .standard
            )
            let model = SessionHtmlArtifactsModel()
            await model.loadList(scope: scope, refreshToken: 0) { reqSessionId in
                try await workspace.listSessionArtifacts(sessionId: reqSessionId)
            }
            let attached = SessionHtmlArtifactPolicy.attributedArtifacts(
                for: assistant,
                in: model.groupedByItem,
                sessionId: sessionId
            )
            XCTAssertEqual(attached.map(\.id), [artifactId])

            do {
                _ = try await workspace.fetchArtifactHtmlPreview(
                    artifactId: artifactId,
                    sessionId: sessionId,
                    itemId: "wrong-item"
                )
                XCTFail("Expected 404 for wrong itemId")
            } catch let error as SessionHtmlArtifactPreviewError {
                XCTAssertEqual(error, .notFound)
            }

            let tampered = String(repeating: "x", count: htmlData.count)
            try Data(tampered.utf8).write(to: fileURL)
            await model.loadPreview(for: attached[0], scope: scope, itemId: itemId) { reqArtifactId, reqSessionId, reqItemId in
                try await workspace.fetchArtifactHtmlPreview(
                    artifactId: reqArtifactId,
                    sessionId: reqSessionId,
                    itemId: reqItemId
                )
            }
            guard case .conflict(let conflictCode)? = model.errorsByArtifactId[artifactId] else {
                return XCTFail("Expected 409 conflict, got \(String(describing: model.errorsByArtifactId[artifactId]))")
            }
            XCTAssertEqual(conflictCode, "artifact_integrity_mismatch")

            try htmlData.write(to: fileURL)
            await model.loadList(scope: scope, refreshToken: 1) { reqSessionId in
                try await workspace.listSessionArtifacts(sessionId: reqSessionId)
            }
            XCTAssertNil(model.errorsByArtifactId[artifactId])
            await model.loadPreview(for: attached[0], scope: scope, itemId: itemId) { reqArtifactId, reqSessionId, reqItemId in
                try await workspace.fetchArtifactHtmlPreview(
                    artifactId: reqArtifactId,
                    sessionId: reqSessionId,
                    itemId: reqItemId
                )
            }
            let loaded = try XCTUnwrap(model.previewsByArtifactId[artifactId])
            XCTAssertEqual(loaded.rawSource, rawHtml)
            XCTAssertEqual(loaded.htmlPreview.schema, BotHtmlResultPreview.expectedSchema)
            XCTAssertTrue(loaded.htmlPreview.supported)
            XCTAssertGreaterThanOrEqual(loaded.htmlPreview.strippedCount, 2)
            XCTAssertTrue(loaded.htmlPreview.nodes.contains { if case .heading = $0 { return true }; return false })
            XCTAssertTrue(loaded.htmlPreview.nodes.contains { if case .paragraph = $0 { return true }; return false })
            XCTAssertTrue(loaded.htmlPreview.nodes.contains { if case .table = $0 { return true }; return false })

            model.setShowRaw(true, for: artifactId)
            model.setExpanded(true, for: artifactId)
            XCTAssertTrue(model.isExpanded(artifactId))
            XCTAssertTrue(model.isShowingRaw(artifactId))

            let devices = try await desk.call("GET", "/api/mobile/devices")
            for device in try XCTUnwrap(devices["devices"] as? [[String: Any]]) {
                try await desk.call("DELETE", "/api/mobile/devices/\(try XCTUnwrap(device["id"] as? String))")
            }
            await model.loadList(scope: scope, refreshToken: 2) { reqSessionId in
                try await workspace.listSessionArtifacts(sessionId: reqSessionId)
            }
            XCTAssertTrue(model.previewsByArtifactId.isEmpty)
            XCTAssertTrue(model.groupedByItem.isEmpty)
            XCTAssertNil(model.expandedArtifactId)
            XCTAssertTrue(model.rawModeArtifactIds.isEmpty)
        }
    }
}
#endif
