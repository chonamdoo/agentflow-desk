@testable import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowAGUI
@testable import AgentFlowDesignSystem
@testable import AgentFlowFeatures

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
    }

    func testEveryRefusedWireCardShowsOnlyTheRefusalThroughTheAppMapper() throws {
        let cards = try XCTUnwrap(golden()["wireRefusedCards"]?.arrayValue)
        XCTAssertEqual(cards.count, 5)
        for card in cards {
            let id = try XCTUnwrap(card.objectValue?["id"]?.stringValue)
            let messages = try XCTUnwrap(card.objectValue?["messages"])
            let refusal = try XCTUnwrap(card.objectValue?["expected"]?.objectValue?["text"]?.stringValue)
            let item = AgUiActivityItem(
                id: "genui:wire", activityType: GenUiActivityMapper.activityType,
                content: ["messages": messages], timestamp: 0
            )
            let live = try XCTUnwrap(GenUiActivityMapper.block(from: item, agentName: "어시스턴트"), id)
            let data = try JSONEncoder().encode(JsonValue.array([.object([
                "fenceIndex": .int(0), "blockId": .string("wire"), "block": .object(["messages": messages])
            ])]))
            let stored = GenUiActivityMapper.blocks(
                fromCoreGenuiBlocksJson: String(decoding: data, as: UTF8.self), agentName: "어시스턴트"
            )
            XCTAssertEqual(stored.count, 1, id)
            for block in [live] + stored.map(\.block) {
                XCTAssertNil(block.card, id)
                XCTAssertTrue(block.options.isEmpty, id)
                XCTAssertEqual(block.plainTextFallback, refusal, id)
            }
        }
    }

    func testARowOfTwoPickersAndASendButtonPagesAndSendsOnTheLastPage() throws {
        func picker(_ id: String) -> A2UiComponentNode {
            A2UiComponentNode(id: id, component: "ChoicePicker", props: [
                "label": .string(id), "value": .object(["@path": .string("/\(id)")]),
                "options": .array([.object(["id": .string("a"), "label": .string("가")])])
            ])
        }
        let surface = A2UiSurface(surfaceId: "row", root: "root", components: [
            A2UiComponentNode(id: "root", component: "Column", children: ["line"]),
            A2UiComponentNode(id: "line", component: "Row", children: ["send", "first", "second"]),
            A2UiComponentNode(id: "send", component: "Button", props: [
                "text": .string("보내기"), "action": .object(["event": .object(["name": .string("card.reply")])])
            ]),
            picker("first"), picker("second")
        ])
        let paging = A2UiCardPaging(elements: A2UiCardDocument.elements(of: surface))
        XCTAssertEqual(paging.pages.map { $0.flatMap(\.inputs).map(\.id) }, [["first"], ["second"]])
        XCTAssertEqual(paging.pages.map { $0.flatMap(\.buttons).map(\.id) }, [[], ["send"]])
        XCTAssertTrue(paging.folded.isEmpty)
    }

    func testAButtonWhoseTextBecomesForbiddenAfterTypingCannotBeSent() {
        let surface = A2UiSurface(surfaceId: "live", root: "root", components: [
            A2UiComponentNode(id: "root", component: "Column", children: ["field", "send"]),
            A2UiComponentNode(id: "field", component: "TextField", props: [
                "label": .string("답"), "value": .object(["@path": .string("/answer")])
            ]),
            A2UiComponentNode(id: "send", component: "Button", children: ["row"], props: [
                "action": .object(["event": .object(["name": .string("card.reply")])])
            ]),
            A2UiComponentNode(id: "row", component: "Row", children: ["label"]),
            A2UiComponentNode(id: "label", component: "Text", props: ["text": .object(["@path": .string("/answer")])])
        ], dataModel: ["answer": .string("계속")])
        XCTAssertEqual(A2UiCardDocument.reply(buttonId: "send", surface: surface, edits: [:]), "계속\n답: 계속")
        for word in ["승인", "확인", "Approve"] {
            let edits: [String: A2UiValue] = ["/answer": .string(word)]
            let button = A2UiCardDocument.elements(of: surface, edits: edits).flatMap(\.buttons).first
            XCTAssertEqual(button?.isEnabled, false, word)
            XCTAssertEqual(button?.label, A2UiCardDocument.blockedButtonLabel, word)
            XCTAssertNil(A2UiCardDocument.reply(buttonId: "send", surface: surface, edits: edits), word)
        }
    }

    func testAnInputThatAsksForASecretByNameOrHintIsRefused() {
        func verdict(_ id: String, _ props: [String: A2UiValue]) -> A2UiCardVerdict {
            A2UiCardPolicy.verdict(A2UiSurface(surfaceId: "s", root: id, components: [
                A2UiComponentNode(id: id, component: "TextField", props: props)
            ]))
        }
        XCTAssertEqual(verdict("userPassword", ["label": .string("값")]), .refused)
        XCTAssertEqual(verdict("field", ["label": .string("값"), "placeholder": .string("OTP 6자리")]), .refused)
        XCTAssertEqual(verdict("pin_code", ["label": .string("값")]), .refused)
        XCTAssertEqual(verdict("shipping_address", ["label": .string("배송 주소"), "placeholder": .string("shipping")]), .render)
    }

    func testAnUpperCaseShortSecretWordIsFoundInsideACamelCaseName() {
        for name in ["PINNumber", "SSNNumber", "OTPValue", "myPINCode", "userOTP"] {
            XCTAssertTrue(A2UiSurfaceValidator.asksSecret(name), name)
        }
        for name in ["shipping", "ShippingAddress", "PINGResult"] {
            XCTAssertFalse(A2UiSurfaceValidator.asksSecret(name), name)
        }
    }

    func testAnInputThatStartsAskingForASecretAfterAChoiceIsBlockedAndNothingIsSent() {
        let surface = A2UiSurface(surfaceId: "live", root: "root", components: [
            A2UiComponentNode(id: "root", component: "Column", children: ["kind", "field", "send"]),
            A2UiComponentNode(id: "kind", component: "ChoicePicker", props: [
                "label": .string("종류"), "value": .object(["@path": .string("/kind")]),
                "options": .array([.object(["id": .string("OTP"), "label": .string("번호")])])
            ]),
            A2UiComponentNode(id: "field", component: "TextField", props: [
                "label": .string("값"), "placeholder": .object(["@path": .string("/kind")]),
                "value": .object(["@path": .string("/value")])
            ]),
            A2UiComponentNode(id: "send", component: "Button", props: [
                "text": .string("보내기"), "action": .object(["event": .object(["name": .string("card.reply")])])
            ])
        ], dataModel: ["kind": .string("이름"), "value": .string("123456")])
        XCTAssertEqual(A2UiCardPolicy.verdict(surface), .render)
        XCTAssertNotNil(A2UiCardDocument.reply(buttonId: "send", surface: surface, edits: [:]))

        let edits: [String: A2UiValue] = ["/kind": .string("OTP")]
        let elements = A2UiCardDocument.elements(of: surface, edits: edits)
        XCTAssertEqual(elements.flatMap(\.inputs).map(\.id), ["kind"])
        XCTAssertTrue(elements.contains(.text(id: "field", value: A2UiCardPolicy.refusalText, variant: "caption")))
        XCTAssertEqual(elements.flatMap(\.buttons).first?.isEnabled, false)
        XCTAssertNil(A2UiCardDocument.reply(buttonId: "send", surface: surface, edits: edits))
    }

    func testAWholeWordRuleAppliesToTheComposedButtonTextOnly() {
        func button(_ parts: [String]) -> A2UiCardButton? {
            let children = parts.indices.map { "t\($0)" }
            let surface = A2UiSurface(surfaceId: "s", root: "send", components: [
                A2UiComponentNode(id: "send", component: "Button", children: ["row"], props: [
                    "action": .object(["event": .object(["name": .string("card.reply")])])
                ]),
                A2UiComponentNode(id: "row", component: "Row", children: children)
            ] + zip(children, parts).map { A2UiComponentNode(id: $0, component: "Text", props: ["text": .string($1)]) })
            return A2UiCardDocument.elements(of: surface).flatMap(\.buttons).first
        }
        XCTAssertEqual(button(["확인", "후 계속"])?.isEnabled, true)
        XCTAssertEqual(button(["확인", "후 계속"])?.label, "확인 후 계속")
        XCTAssertEqual(button(["Confirm", "email address"])?.isEnabled, true)
        for parts in [["확", "인"], ["확인", "."], ["승", "인"], ["설치", "승인"], ["계속", "허용"]] {
            XCTAssertEqual(button(parts)?.isEnabled, false, parts.joined(separator: "+"))
        }
    }

    func testThereIsNoFoldButtonWhenOnlyButtonsStandBeforeTheFirstInput() {
        let buttons = (0..<4).map { index in
            A2UiCardElement.button(A2UiCardButton(id: "b\(index)", label: "단추", isEnabled: true, isPrimary: false))
        }
        let field = A2UiCardElement.input(A2UiCardInput(
            id: "field", key: "/v", label: "값", placeholder: "", kind: .text(multiline: false), value: nil
        ))
        let paging = A2UiCardPaging(elements: buttons + [field])
        XCTAssertNil(paging.foldLabel)
        XCTAssertTrue(paging.folded.isEmpty)
        XCTAssertEqual(paging.pages.flatMap { $0.flatMap(\.buttons) }.count, 4)
    }

    func testRegexChecksMatchSafePatternsAndNeverRunUnsafeOnes() {
        func regex(_ pattern: String, _ value: String) -> Bool? {
            A2UiExpression.flag(.object(["@call": .string("regex"), "args": .object([
                "value": .string(value), "pattern": .string(pattern)
            ])]), model: [:])
        }
        XCTAssertEqual(regex("^[0-9]{3}-[0-9]{4}$", "010-1234"), true)
        XCTAssertEqual(regex("^[0-9]{3}-[0-9]{4}$", "0101234"), false)
        for unsafe in ["(a+)+$", "(a|b)*c", "(.)\\1", "a{1,100}", "(?=a)a", "[", "(", ""] {
            XCTAssertNil(regex(unsafe, "aaaaaaaaaaaaaaaaaaaaaaaa!"), unsafe)
        }
        XCTAssertNil(regex("a", String(repeating: "a", count: 513)))
    }

    func testAReplayedCompiledCardCannotBeSubmittedAgain() throws {
        let surface = #"{"surfaceId":"express-0","catalogId":"agentflow.a2ui.v1","root":"send","components":[{"id":"send","component":"Button","text":"보내기","action":{"event":{"name":"card.reply"}}}]}"#
        let flat = surface.dropFirst().dropLast()
        func stored(_ block: String) throws -> CoreGenUiBlock {
            try XCTUnwrap(GenUiActivityMapper.blocks(
                fromCoreGenuiBlocksJson: #"[{"fenceIndex":0,"blockId":"turn:0","block":\#(block)}]"#, agentName: "어시스턴트"
            ).first)
        }
        let open = try stored("{\(flat)}")
        XCTAssertFalse(open.isReplayed)
        XCTAssertTrue(open.canSubmitCard)
        let replayed = try stored(#"{\#(flat),"messages":[{"version":"1.0","createSurface":\#(surface)}]}"#)
        XCTAssertNotNil(replayed.block.card)
        XCTAssertTrue(replayed.isReplayed)
        XCTAssertFalse(replayed.canSubmitCard)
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

    func testALoneMultipleChoicePickerStaysACardAndSendsEverySelectedOption() throws {
        func surface(_ variant: String, _ selected: String) -> String {
            #"""
            {"version":"1.0","surfaceId":"express-0","catalogId":"agentflow.a2ui.v1","root":"root","components":[
            {"id":"root","component":"Card","child":"col"},
            {"id":"col","component":"Column","children":["title","pick","send"]},
            {"id":"title","component":"Text","text":"배포 대상"},
            {"id":"pick","component":"ChoicePicker","label":"대상"\#(variant),"value":{"@path":"/selected"},
            "options":[{"id":"web","label":"웹"},{"id":"ios","label":"iOS"},{"id":"android","label":"Android"}]},
            {"id":"send","component":"Button","child":"sendText","enabled":{"@call":"required","args":{"value":{"@path":"/selected"}}},
            "action":{"event":{"name":"choice.submit","context":{"selected":{"@path":"/selected"}}}}},
            {"id":"sendText","component":"Text","text":"계속"}],"dataModel":{"selected":\#(selected)}}
            """#
        }
        func core(_ block: String) throws -> CoreGenUiBlock {
            try XCTUnwrap(GenUiActivityMapper.blocks(
                fromCoreGenuiBlocksJson: #"[{"fenceIndex":0,"blockId":"turn:0","block":\#(block)}]"#, agentName: "어시스턴트"
            ).first)
        }
        let single = surface("", #""""#)
        for block in [single, #"{"a2ui":\#(single)}"#] {
            XCTAssertTrue(try core(block).isSelectable, block)
        }
        for multiple in [surface(#","variant":"multipleSelection""#, #""""#), surface("", "[]")] {
            for block in [multiple, #"{"a2ui":\#(multiple)}"#] {
                let core = try core(block)
                XCTAssertEqual(core.block.rawKind, GenUiBlock.cardKind, block)
                XCTAssertEqual(core.block.id, "turn:0", block)
                XCTAssertFalse(core.isSelectable, block)
                XCTAssertTrue(core.canSubmitCard, block)
                let card = try XCTUnwrap(core.block.card, block)
                let input = try XCTUnwrap(A2UiCardDocument.elements(of: card).flatMap(\.inputs).first, block)
                guard case .choice(let options, true) = input.kind else { return XCTFail(block) }
                XCTAssertEqual(options.map(\.id), ["web", "ios", "android"], block)
                XCTAssertNil(A2UiCardDocument.reply(buttonId: "send", surface: card, edits: [:]), block)
                let edits: [String: A2UiValue] = [input.key: .array([.string("web"), .string("android")])]
                XCTAssertEqual(
                    A2UiCardDocument.reply(buttonId: "send", surface: card, edits: edits), "계속\n대상: 웹, Android", block
                )
            }
        }
    }

    private func storedRows(_ picker: String, selected: String, extra: String = "") throws -> CoreGenUiBlock {
        let rows = [("web", "웹"), ("ios", "iOS")].map { id, name in
            #"{"id":"\#(id)","component":"Row","children":["\#(id)-name","\#(id)-pick"]},{"id":"\#(id)-name","component":"Text","text":"\#(name)"},{"id":"\#(id)-pick","component":"ChoicePicker","optionId":"\#(id)"\#(picker),"value":{"@path":"/selected"}}"#
        }.joined(separator: ",")
        let surface = #"{"surfaceId":"rows","root":"root","components":[{"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["title","list"]},{"id":"title","component":"Text","text":"배포 대상"},{"id":"list","component":"List","children":["web","ios"]},\#(rows)],"dataModel":{"selected":\#(selected)}}"#
        return try XCTUnwrap(GenUiActivityMapper.blocks(
            fromCoreGenuiBlocksJson: #"[{"fenceIndex":0,"blockId":"turn:0","block":{\#(extra)"a2ui":\#(surface)}}]"#, agentName: "어시스턴트"
        ).first)
    }

    func testAListOfMultipleChoiceRowsBecomesACardThatSendsEverySelectedRow() throws {
        let multiple = #","variant":"multipleSelection""#
        XCTAssertTrue(try storedRows("", selected: #""""#).isSelectable)
        XCTAssertNil(try storedRows(multiple + #","options":[{"id":"a","label":"가"}]"#, selected: "[]").block.card)
        for core in [
            try storedRows("", selected: #"["web"]"#), try storedRows(multiple, selected: #""web""#),
            try storedRows(multiple, selected: #"["web"]"#, extra: #""kind":"choice_list","#)
        ] {
            XCTAssertFalse(core.isSelectable)
            XCTAssertTrue(core.canSubmitCard)
            let card = try XCTUnwrap(core.block.card)
            let input = try XCTUnwrap(A2UiCardDocument.elements(of: card).flatMap(\.inputs).first)
            guard case .choice(_, true) = input.kind else { return XCTFail("\(input.kind)") }
            XCTAssertEqual(input.selectedIds, ["web"])
            func reply(_ ids: [String]) -> String? {
                A2UiCardDocument.reply(buttonId: "send", surface: card, edits: [input.key: .array(ids.map { .string($0) })])
            }
            XCTAssertNil(reply([]))
            XCTAssertEqual(reply(["web", "ios"]), "선택\n웹, iOS")
        }
        let closed = try storedRows(multiple, selected: "[]", extra: #""status":"submitted","#)
        XCTAssertNotNil(closed.block.card)
        XCTAssertFalse(closed.canSubmitCard)
    }

    @MainActor
    func testHomeRepliesToAComposedCardOnlyWhileItCanStillBeAnswered() throws {
        let open = try storedRows("", selected: "[]")
        let closed = try storedRows("", selected: "[]", extra: #""status":"submitted","#)
        let single = try storedRows("", selected: #""""#)
        var sent: [String] = []
        func prose(canChoose: Bool = true, submitted: Set<String> = []) -> HomeAssistantProse {
            HomeAssistantProse(text: "", canChoose: canChoose, submittedBlockIds: submitted, onCardReply: { sent += [$0.id, $1] })
        }
        try XCTUnwrap(prose().cardReply(for: open))("선택\n웹, iOS")
        XCTAssertEqual(sent, ["turn:0", "선택\n웹, iOS"])
        XCTAssertNil(prose(canChoose: false).cardReply(for: open))
        XCTAssertNil(prose(submitted: ["turn:0"]).cardReply(for: open))
        XCTAssertNil(prose().cardReply(for: closed))
        XCTAssertNil(prose().cardReply(for: single))
        XCTAssertNil(HomeAssistantProse(text: "", canChoose: true).cardReply(for: open))
    }

    @MainActor
    func testMultipleChoiceUsesSquaresAndSingleChoiceKeepsCircles() {
        XCTAssertEqual([true, false].map { A2UiCardView.choiceSymbol(multiple: true, isSelected: $0) }, ["checkmark.square.fill", "square"])
        XCTAssertEqual([true, false].map { A2UiCardView.choiceSymbol(multiple: false, isSelected: $0) }, ["checkmark.circle.fill", "circle"])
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
