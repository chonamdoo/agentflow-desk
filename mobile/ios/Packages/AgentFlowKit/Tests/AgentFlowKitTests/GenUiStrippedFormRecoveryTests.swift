import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class GenUiStrippedFormRecoveryTests: XCTestCase {
    private let model = #""dataModel":{"form":{"topic":"전시 일정"}}"#
    private let nodes = #"""
    [{"id":"root","component":"Card","child":"col"},
    {"id":"col","component":"Column","children":["title","topic","send"]},
    {"id":"title","component":"Text","text":"회의 준비"},
    {"id":"topic","component":"TextField","label":"안건","value":{"@path":"/form/topic"}},
    {"id":"send","component":"Button","label":"보내기"}]
    """#

    private var blocks: [String] {
        [
            #"{"kind":"form","title":"회의 준비",\#(model),"components":\#(nodes)}"#,
            #"{"kind":"form","title":"회의 준비",\#(model)}"#,
            #"{"kind":"form","title":"회의 준비","fields":[]}"#,
            #"{"kind":"form","title":"회의 준비","fields":[{"id":"topic","label":"안건"}]}"#
        ]
    }

    private let expected: [GenUiRenderDecision] = [
        .allowed(.form),
        .fallbackToPlainText(reason: "form_without_fields", text: "회의 준비"),
        .fallbackToPlainText(reason: "form_without_fields", text: "회의 준비"),
        .allowed(.form)
    ]

    func testALiveFormLeftWithoutInputsIsPlainTextWhileItsNeighboursStayForms() throws {
        let live = try blocks.enumerated().map { index, raw in
            let content = try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
            let item = AgUiActivityItem(id: "genui:card-\(index)", activityType: "genui", content: content, timestamp: 0)
            return try XCTUnwrap(GenUiActivityMapper.block(from: item, agentName: "봇"))
        }
        XCTAssertEqual(live.map(GenUiGateEvaluator.evaluate), expected)
        XCTAssertEqual(live.map { $0.fields.first?.value }, ["전시 일정", nil, nil, ""])
    }

    private func stored(_ blocks: [String]) -> [GenUiBlock] {
        let entries = blocks.enumerated().map { #"{"blockId":"i:\#($0.offset)","fenceIndex":\#($0.offset),"block":\#($0.element)}"# }
        let json = "[" + entries.joined(separator: ",") + "]"
        return GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").map(\.block)
    }

    func testAStoredFormLeftWithoutInputsIsRejectedWhileItsNeighboursStayForms() {
        let cards = stored(blocks)
        let rejected = "a2ui_rejected:invalid_form_fields"
        let prose = GenUiRenderDecision.fallbackToPlainText(reason: "unknown_kind:\(rejected)", text: "회의 준비")
        XCTAssertEqual(cards.map(\.rawKind), ["form", rejected, rejected, "form"])
        XCTAssertEqual(cards.map(GenUiGateEvaluator.evaluate), [.allowed(.form), prose, prose, .allowed(.form)])
        XCTAssertEqual(cards.map { $0.fields.first?.value }, ["전시 일정", nil, nil, ""])
        XCTAssertTrue(cards.allSatisfy(\.isSubmitted))
    }

    private let topic = #""fields":[{"id":"topic","label":"안건","value":"전시"}]"#
    private let other = #""fields":[{"id":"place","label":"장소","value":"서울"}]"#

    func testAStoredFormKeepsItsInputsFromAnyLayoutThatAgrees() {
        let layouts = [
            topic,
            #""payload":{\#(topic)}"#,
            #""content":{\#(topic)}"#,
            #""content":{"payload":{\#(topic)}}"#,
            #"\#(topic),"content":{"note":"c"}"#,
            #"\#(topic),"payload":{"note":"p"}"#,
            #""payload":{\#(topic)},"content":{"note":"c","payload":{"note":"cp"}}"#,
            #"\#(topic),"payload":{\#(topic)},"content":{"fields":[],"payload":{"fields":null}}"#
        ]
        let cards = stored(layouts.map { #"{"kind":"form","title":"회의 준비",\#($0)}"# })
        XCTAssertEqual(cards.count, layouts.count)
        for (layout, card) in zip(layouts, cards) {
            XCTAssertEqual(GenUiGateEvaluator.evaluate(card), .allowed(.form), layout)
            XCTAssertEqual(card.fields.map(\.id), ["topic"], layout)
            XCTAssertEqual(card.fields.map(\.value), ["전시"], layout)
        }
    }

    func testAStoredFormWithConflictingOrUnreadableInputsIsRejected() {
        let layouts = [
            #"\#(topic),"payload":{\#(other)}"#,
            #"\#(topic),"content":{\#(other)}"#,
            #""payload":{\#(topic)},"content":{"payload":{\#(other)}}"#,
            #""content":{\#(topic),"payload":{\#(other)}}"#,
            #"\#(topic),"payload":{"fields":"x"}"#,
            #""fields":{"id":"topic","label":"안건"}"#,
            #""fields":[{"id":"topic","label":"안건"},{"id":"place"}]"#
        ]
        let cards = stored(layouts.map { #"{"kind":"form","title":"회의 준비",\#($0)}"# })
        XCTAssertEqual(cards.count, layouts.count)
        for (layout, card) in zip(layouts, cards) {
            XCTAssertEqual(card.rawKind, "a2ui_rejected:invalid_form_fields", layout)
            XCTAssertTrue(card.fields.isEmpty, layout)
            XCTAssertEqual(card.plainTextFallback, "회의 준비", layout)
        }
    }
}
