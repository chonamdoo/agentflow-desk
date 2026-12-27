#if os(macOS)
@testable import AgentFlowData
import AgentFlowAGUI
import AgentFlowDomain
import AgentFlowFeatures
import Foundation
import XCTest

private struct GoldenCard {
    let id: String
    let express: String
    let textContains: String?
}

@MainActor
final class A2uiComposableCardRealServerTests: XCTestCase {
    private static func golden() throws -> [String: Any] {
        let repoRoot = (0..<7).reduce(URL(fileURLWithPath: #filePath)) { url, _ in url.deletingLastPathComponent() }
        let data = try Data(contentsOf: repoRoot.appendingPathComponent("design/fixtures/a2ui_v1_composable_golden.json"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private static func cards(_ golden: [String: Any], _ key: String) throws -> [GoldenCard] {
        try XCTUnwrap(golden[key] as? [[String: Any]]).map {
            GoldenCard(
                id: $0["id"] as? String ?? "", express: $0["express"] as? String ?? "",
                textContains: ($0["expected"] as? [String: Any])?["textContains"] as? String
            )
        }
    }

    private static func script(replies: [String]) throws -> String {
        func line(_ object: [String: Any]) throws -> String {
            String(decoding: try JSONSerialization.data(withJSONObject: object), as: UTF8.self)
        }
        var script = "#!/bin/sh\nset -eu\nCLI_ARGS=\"$*\"\nINPUT=$(cat 2>/dev/null || true)\nALL=\"$CLI_ARGS $INPUT\"\nREPLY_KEY=none\n"
        for index in replies.indices { script += "case \"$ALL\" in *AFBATCH\(index)Z*) REPLY_KEY=\(index) ;; esac\n" }
        script += "case \"$REPLY_KEY\" in\n"
        for (index, reply) in replies.enumerated() {
            script += "\(index))\ncase \"$CLI_ARGS\" in\n*exec*)\ncat <<'AFEOF'\n"
            script += try line(["type": "thread.started", "thread_id": "ios-card-\(index)"]) + "\n"
            script += try line(["type": "item.completed", "item": ["id": "m1", "type": "agent_message", "text": reply]]) + "\n"
            script += try line(["type": "turn.completed", "usage": ["input_tokens": 1, "output_tokens": 1]]) + "\n"
            script += "AFEOF\n;;\n*)\ncat <<'AFEOF'\n"
            script += try line(["type": "result", "subtype": "success", "session_id": "ios-card-\(index)", "result": reply]) + "\n"
            script += "AFEOF\n;;\nesac\n;;\n"
        }
        script += "*) printf '{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"x\",\"result\":\"ok\"}\\n' ;;\nesac\n"
        return script
    }

    private func withCards(
        _ batches: [[GoldenCard]],
        body: @MainActor (LiveAgentFlowRepository, [(sessionId: String, blocks: [CoreGenUiBlock])]) async throws -> Void
    ) async throws {
        let script = try Self.script(replies: batches.map { $0.map(\.express).joined(separator: "\n\n") })
        try await LiveDesk.run(providerScript: script) { desk in
            let projectDir = desk.homeDir.appendingPathComponent("cards", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let project = try await desk.call("POST", "/api/projects", ["source": ["type": "local", "path": projectDir.path]])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String)
            let repository = try await desk.pair(.standard).repository()
            var results: [(sessionId: String, blocks: [CoreGenUiBlock])] = []
            for index in batches.indices {
                let started = try await desk.call("POST", "/api/sessions", [
                    "projectId": projectId, "provider": "codex", "purpose": "cards \(index)",
                    "input": ["text": "AFBATCH\(index)Z 카드 보여 주세요"]
                ])
                let sessionId = try XCTUnwrap(started["sessionId"] as? String)
                var json: String?
                try await desk.wait("card batch \(index)") {
                    let detail = try await repository.fetchSessionDetail(sessionId: sessionId)
                    json = detail.messages.last { $0.role == .assistant }?.genuiBlocksJson
                    return json != nil
                }
                let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "어시스턴트")
                XCTAssertEqual(blocks.count, batches[index].count, batches[index].map(\.id).joined(separator: ","))
                results.append((sessionId, blocks))
            }
            try await body(repository, results)
        }
    }

    private static func chunks(_ cards: [GoldenCard], _ size: Int) -> [[GoldenCard]] {
        stride(from: 0, to: cards.count, by: size).map { Array(cards[$0..<min($0 + size, cards.count)]) }
    }

    private static func isRendered(_ core: CoreGenUiBlock) -> Bool {
        core.block.card != nil
            || core.block.rawKind == GenUiAllowedKind.form.rawValue
            || core.block.rawKind == GenUiAllowedKind.choiceList.rawValue
    }

    func testEveryComposableCardRendersAndSendsOneReply() async throws {
        let cards = try Self.cards(Self.golden(), "composableCards")
        let batches = Self.chunks(cards, 8)
        try await withCards(batches) { repository, results in
            for (batch, result) in zip(batches, results) {
                for (card, core) in zip(batch, result.blocks) {
                    XCTAssertTrue(Self.isRendered(core), "\(card.id): \(core.block.rawKind) \(core.block.plainTextFallback)")
                    if let surface = core.block.card {
                        XCTAssertFalse(A2UiCardDocument.elements(of: surface).isEmpty, card.id)
                        XCTAssertEqual(GenUiButtonLabels.blocked(surface), [], card.id)
                    }
                }
            }
            let index = try XCTUnwrap(cards.firstIndex { $0.id == "comp-29-all-input-controls" })
            let result = results[index / 8]
            let core = result.blocks[index % 8]
            XCTAssertTrue(core.canSubmitCard, core.block.rawKind)
            let surface = try XCTUnwrap(core.block.card)
            let initial = A2UiCardDocument.elements(of: surface)
            XCTAssertGreaterThan(A2UiCardPaging(elements: initial).pages.count, 1)
            let edited = A2UiCardDocument.elements(of: surface, edits: ["/title": .string("가을 전시"), "/flag": .bool(true)])
            let button = try XCTUnwrap(edited.flatMap(\.buttons).first)
            let reply = A2UiCardDocument.reply(button: button, elements: edited)
            XCTAssertTrue(reply.hasPrefix("답변 보내기\n"), reply)
            XCTAssertTrue(reply.contains("제목: 가을 전시"), reply)
            XCTAssertTrue(reply.contains("공개 여부: 예"), reply)
            XCTAssertTrue(reply.contains("점수: 5"), reply)

            let store = AppStores.makeProjectSessionStore(projectRepo: repository)
            store.send(.open(sessionId: result.sessionId, projectName: "cards", cachedSession: nil))
            try await Self.waitUntil { !store.state.isFetching && store.state.messages.contains { $0.genuiBlocksJson != nil } }
            store.send(.submitChoice(reply))
            try await Self.waitUntil { store.state.confirmedChoiceCount == 1 }
            let detail = try await repository.fetchSessionDetail(sessionId: result.sessionId)
            XCTAssertEqual(detail.messages.filter { $0.role == .user }.last?.content, reply)
        }
    }

    func testFallbackCardsKeepTextInThreeSteps() async throws {
        let golden = try Self.golden()
        let refusal = try XCTUnwrap(golden["refusalMessage"] as? String)
        let unknown = try Self.cards(golden, "unknownComponentCards")
        let malformed = try Self.cards(golden, "malformedCards")
        let refused = try Self.cards(golden, "refusedCards")
        let batches = Self.chunks(unknown, 8) + Self.chunks(malformed, 1) + Self.chunks(refused, 8)
        try await withCards(batches) { _, results in
            let refusedIds = Set(refused.map(\.id))
            for (card, core) in zip(batches.flatMap { $0 }, results.flatMap(\.blocks)) {
                XCTAssertEqual(core.block.rawKind, GenUiBlock.textKind, card.id)
                XCTAssertFalse(core.canSubmitCard || core.canSubmitForm || core.isSelectable, card.id)
                if refusedIds.contains(card.id) {
                    XCTAssertEqual(core.block.plainTextFallback, refusal, card.id)
                } else {
                    let expected = try XCTUnwrap(card.textContains, card.id)
                    XCTAssertTrue(core.block.plainTextFallback.contains(expected), "\(card.id): \(core.block.plainTextFallback)")
                }
            }
        }
    }

    private static func waitUntil(_ condition: @MainActor () -> Bool) async throws {
        for _ in 0..<400 {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다")
    }
}

private enum GenUiButtonLabels {
    static func blocked(_ surface: A2UiSurface) -> [String] {
        A2UiCardDocument.elements(of: surface).flatMap(\.buttons).map(\.label).filter(A2UiButtonCopy.isBlocked)
    }
}
#endif
