@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDomain
import Foundation
import XCTest

final class SessionHtmlArtifactsTests: XCTestCase {
    private let sha = String(repeating: "a", count: 64)
    private let art1 = "tres-\(String(repeating: "1", count: 64))"
    private let art2 = "tres-\(String(repeating: "2", count: 64))"
    private let rawHtml = "<section><h2>검색 결과</h2><p>안전 본문</p><script>alert(1)</script><img src=\"https://evil.example/x.png\"></section>"

    private func makeArtifact(
        id: String? = nil,
        kind: String = "file",
        name: String = "summary.html",
        mediaType: String = "text/html",
        sizeBytes: Int64? = nil,
        sha256: String? = nil,
        sessionId: String? = "s1",
        threadId: String? = "t1",
        itemId: String? = "m1",
        isExecutable: Bool = false
    ) -> SessionArtifact {
        SessionArtifact(
            id: id ?? art1,
            kind: kind,
            name: name,
            mediaType: mediaType,
            path: "artifacts/s1/results/\(name)",
            sizeBytes: sizeBytes ?? Int64(rawHtml.utf8.count),
            sha256: sha256 ?? sha,
            projectId: "p1",
            sessionId: sessionId,
            threadId: threadId,
            itemId: itemId,
            createdAt: "2026-12-29T10:00:00.000Z",
            isExecutable: isExecutable
        )
    }

    private func makePreviewJSON(
        artifactId: String? = nil,
        sessionId: String = "s1",
        itemId: String = "m1",
        schema: String = "afdesk.html-preview/1",
        strippedCount: Any = 2,
        extraTopKey: String? = nil
    ) throws -> Data {
        var obj: [String: Any] = [
            "artifactId": artifactId ?? art1,
            "sessionId": sessionId,
            "itemId": itemId,
            "title": "summary.html",
            "rawSource": rawHtml,
            "htmlPreview": [
                "schema": schema,
                "supported": true,
                "strippedCount": strippedCount,
                "truncated": false,
                "nodes": [
                    ["kind": "heading", "level": 2, "text": "검색 결과"],
                    ["kind": "paragraph", "text": "안전 본문"]
                ]
            ]
        ]
        if let extraTopKey {
            obj[extraTopKey] = "unexpected"
        }
        return try JSONSerialization.data(withJSONObject: obj, options: [])
    }

    func testStrictAttributionAcceptsOnlyServerAttributedHtmlTurnResults() {
        let valid = makeArtifact(mediaType: "text/html; charset=utf-8")
        XCTAssertTrue(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(id: "art-1"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(id: "tres-\(String(repeating: "A", count: 64))"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(kind: "image"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(sessionId: "s2"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: "t2"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: ""), sessionId: "s1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(itemId: " "), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(mediaType: "text/markdown"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(sha256: "short"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(isExecutable: true), sessionId: "s1", threadId: "t1"))

        let grouped = SessionHtmlArtifactPolicy.groupByItem(
            [valid, makeArtifact(id: art2, threadId: "t2", itemId: "m1")],
            sessionId: "s1"
        )
        let assistant = ProjectSessionMessage(id: "m1", threadId: "t1", turnId: "turn-1", role: .assistant, content: "완료")
        XCTAssertEqual(
            SessionHtmlArtifactPolicy.attributedArtifacts(for: assistant, in: grouped, sessionId: "s1").map(\.id),
            [art1]
        )
        XCTAssertTrue(
            SessionHtmlArtifactPolicy.attributedArtifacts(for: assistant, in: grouped, sessionId: "s1", activeTurnId: "turn-1").isEmpty
        )
        let userMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .user, content: "질문")
        let errorMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .assistant, content: "오류", isError: true)
        let queuedMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .assistant, content: "대기", turnState: .queued)
        let missingThreadMsg = ProjectSessionMessage(id: "m1", threadId: nil, role: .assistant, content: "스레드 없음")
        let blankThreadMsg = ProjectSessionMessage(id: "m1", threadId: "   ", role: .assistant, content: "빈 스레드")
        let paddedThreadMsg = ProjectSessionMessage(id: "m1", threadId: " t1 ", role: .assistant, content: "공백 스레드")
        let nulThreadMsg = ProjectSessionMessage(id: "m1", threadId: "t1\0", role: .assistant, content: "널 스레드")
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: userMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: errorMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: queuedMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: missingThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: blankThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: paddedThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: nulThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: nil, requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: "", requireThreadId: false))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: " s1 ", threadId: "t1", requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: " t1"), sessionId: "s1", threadId: "t1", requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(itemId: "m1\0"), sessionId: "s1", threadId: "t1", requireThreadId: true))
    }

    func testCoexistsWithInlineReportV1OnSameAssistantMessage() throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            root.deleteLastPathComponent()
        }
        let fixtureURL = root.appendingPathComponent("design/fixtures/inline-reports/v1/01-complete-report.json")
        let fixtureData = try Data(contentsOf: fixtureURL)
        let fixture = try XCTUnwrap(JSONSerialization.jsonObject(with: fixtureData) as? [String: Any])
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let blocks = try XCTUnwrap(wire["genuiBlocks"])
        let genuiData = try JSONSerialization.data(withJSONObject: blocks, options: [])
        let genuiJson = String(decoding: genuiData, as: UTF8.self)
        let message = ProjectSessionMessage(
            id: "m1",
            threadId: "t1",
            turnId: "turn-1",
            role: .assistant,
            content: "요약입니다.",
            genuiBlocksJson: genuiJson
        )
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
        let partitioned = NaraInlineReportParser.partition(cores)
        let grouped = SessionHtmlArtifactPolicy.groupByItem([makeArtifact()], sessionId: "s1")
        let attached = SessionHtmlArtifactPolicy.attributedArtifacts(for: message, in: grouped, sessionId: "s1")
        XCTAssertEqual(partitioned.reports.count, 4)
        XCTAssertEqual(attached.map(\.id), [art1])
    }

    func testStrictDecodeRejectsBadSchemaExtraKeysAndIdentityMismatch() throws {
        let validData = try makePreviewJSON()
        let decoded = try SessionHtmlArtifactPreview.decodeStrict(
            from: validData,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )
        XCTAssertEqual(decoded.rawSource, rawHtml)
        XCTAssertEqual(decoded.htmlPreview.strippedCount, 2)
        XCTAssertEqual(decoded.htmlPreview.nodes.count, 2)

        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(schema: "afdesk.inline-report/1"),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(extraTopKey: "script"),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(strippedCount: -1),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: validData,
            expectedArtifactId: art2,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )) { error in
            XCTAssertEqual(error as? SessionHtmlArtifactPreviewError, .identityMismatch)
        }

        let badHeadingData = Data("""
        {
          "artifactId": "\(art1)",
          "sessionId": "s1",
          "itemId": "m1",
          "title": "summary.html",
          "rawSource": "<p>ok</p>",
          "htmlPreview": {
            "schema": "afdesk.html-preview/1",
            "supported": true,
            "strippedCount": 0,
            "truncated": false,
            "nodes": [{ "kind": "heading", "level": 7, "text": "invalid" }]
          }
        }
        """.utf8)
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: badHeadingData,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
    }
}
