@testable import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowAGUI

final class A2uiComposableCardTests: XCTestCase {
    private func golden() throws -> [String: JsonValue] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/a2ui_v1_composable_golden.json")
        return try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: url))
    }

    private func wireBlocks(_ key: String) throws -> [(id: String, expected: [String: JsonValue], block: GenUiBlock?)] {
        let cards = try XCTUnwrap(golden()[key]?.arrayValue)
        XCTAssertFalse(cards.isEmpty)
        return try cards.map { card in
            let object = try XCTUnwrap(card.objectValue)
            let id = try XCTUnwrap(object["id"]?.stringValue)
            let expected = try XCTUnwrap(object["expected"]?.objectValue)
            let content = ["messages": try XCTUnwrap(object["messages"])]
            guard case .ready(let surface, _) = A2UiSurfaceReader.read(content, blockId: "wire") else {
                return (id, expected, nil)
            }
            return (id, expected, A2UiSurfaceValidator.compiledCard(surface, id: "wire", agentName: "어시스턴트"))
        }
    }

    func testButtonLabelsFollowTheTwoTiers() throws {
        let checks = try XCTUnwrap(golden()["buttonLabelChecks"]?.arrayValue)
        XCTAssertEqual(checks.count, 45)
        for check in checks {
            let label = try XCTUnwrap(check.objectValue?["label"]?.stringValue)
            XCTAssertEqual(A2UiButtonCopy.isBlocked(label), check.objectValue?["blocked"] == .bool(true), label.debugDescription)
        }
    }

    func testWireCardsNeverOfferAnActionAndKeepOnlyAllowedText() throws {
        for card in try wireBlocks("wireUnknownCards") {
            let block = try XCTUnwrap(card.block, card.id)
            XCTAssertEqual(block.rawKind, GenUiBlock.textKind, card.id)
            XCTAssertNil(block.card, card.id)
            XCTAssertTrue(block.plainTextFallback.contains(card.expected["textContains"]?.stringValue ?? "?"), block.plainTextFallback)
        }
        for card in try wireBlocks("wireRefusedCards") {
            guard let block = card.block else {
                XCTAssertTrue(card.id.hasSuffix("dangling-ref"), card.id)
                continue
            }
            XCTAssertNil(block.card, card.id)
            XCTAssertEqual(block.plainTextFallback, card.expected["text"]?.stringValue, card.id)
        }
    }

    func testStoredCompiledCardEvaluatesExpressionsAndPagesInOneReply() throws {
        let stored = #"""
        [{"fenceIndex":0,"blockId":"turn:0","block":{"version":"1.0","surfaceId":"express-0","catalogId":"agentflow.a2ui.v1","root":"root",
        "components":[{"id":"root","component":"Card","child":"col"},
        {"id":"col","component":"Column","children":["intro","env","when","send"]},
        {"id":"intro","component":"Text","text":{"@call":"formatString","args":{"value":"${/name} 작업 ${/count}건"}}},
        {"id":"env","component":"ChoicePicker","label":"환경","value":{"@path":"/env"},"options":[{"id":"a","label":"스테이징"},{"id":"b","label":"카나리"}]},
        {"id":"when","component":"ChoicePicker","label":"시각","value":{"@path":"/when"},"options":[{"id":"now","label":"지금"}]},
        {"id":"send","component":"Button","child":"sendText","enabled":{"@call":"required","args":{"value":{"@path":"/env"}}},
        "action":{"event":{"name":"card.reply","context":{}}}},
        {"id":"sendText","component":"Text","text":"보내기"}],
        "dataModel":{"name":"웹","count":4,"env":"","when":""}}}]
        """#
        let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "어시스턴트").first)
        XCTAssertEqual(core.block.rawKind, GenUiBlock.cardKind)
        XCTAssertTrue(core.canSubmitCard)
        let surface = try XCTUnwrap(core.block.card)
        let initial = A2UiCardDocument.elements(of: surface)
        XCTAssertEqual(initial.first, .text(id: "intro", value: "웹 작업 4건", variant: ""))
        XCTAssertEqual(initial.flatMap(\.buttons).map(\.isEnabled), [false])
        XCTAssertEqual(A2UiCardPaging(elements: initial).pages.map { $0.map(\.id) }, [["intro", "env"], ["when", "send"]])
        let edited = A2UiCardDocument.elements(of: surface, edits: ["/env": .string("b"), "/when": .string("now")])
        let button = try XCTUnwrap(edited.flatMap(\.buttons).first)
        XCTAssertTrue(button.isEnabled)
        XCTAssertEqual(A2UiCardDocument.reply(button: button, elements: edited), "보내기\n환경: 카나리\n시각: 지금")
    }

    func testLongIntroductionBeforeAQuestionIsFoldedWithWhatItHides() {
        let video = A2UiCardElement.media(id: "v", A2UiCardMedia(kind: .video, url: "https://example.com/v", title: ""))
        let input = A2UiCardElement.input(A2UiCardInput(
            id: "note", key: "/note", label: "메모", placeholder: "", kind: .text(multiline: false), value: nil
        ))
        let paging = A2UiCardPaging(elements: [.text(id: "title", value: "검토", variant: "h2"), video, video, video, input])
        XCTAssertEqual(paging.heading.map(\.id), ["title"])
        XCTAssertEqual(paging.folded.count, 3)
        XCTAssertEqual(paging.foldLabel, "영상 3개와 설명 보기")
        XCTAssertEqual(paging.pages.map { $0.map(\.id) }, [["note"]])
    }
}
