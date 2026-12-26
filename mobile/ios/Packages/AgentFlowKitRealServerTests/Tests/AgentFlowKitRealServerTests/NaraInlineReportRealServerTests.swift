import AgentFlowAGUI
import AgentFlowDesignSystem
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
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
}
#endif
