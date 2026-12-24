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

    private func stored(_ blocks: [String]) -> [GenUiBlock] {
        let entries = blocks.enumerated().map { #"{"blockId":"i:\#($0.offset)","fenceIndex":\#($0.offset),"block":\#($0.element)}"# }
        let json = "[" + entries.joined(separator: ",") + "]"
        return GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").map(\.block)
    }

    private let topic = #""fields":[{"id":"topic","label":"안건","value":"전시"}]"#
    private let other = #""fields":[{"id":"place","label":"장소","value":"서울"}]"#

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
