import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import XCTest

final class SessionDecisionCardWiringTests: XCTestCase {
    private let expressChoice = #"""
        [{"blockId":"item:0","fenceIndex":0,"block":{"catalogId":"agentflow.a2ui.v1","dataModel":{"selected":""},"root":"root","surfaceId":"express-0","version":"1.0","components":[
        {"child":"c1","component":"Card","id":"root"},
        {"children":["c2","c3","c4","c5"],"component":"Column","id":"c1"},
        {"component":"Text","id":"c2","text":"배포 전략 선택","variant":"h2"},
        {"component":"Text","id":"c3","text":"주의: 프로덕션 트래픽에 즉시 반영됩니다."},
        {"component":"ChoicePicker","id":"c4","options":[{"id":"canary","label":"카나리 배포"},{"id":"bluegreen","label":"블루그린 배포"}],"value":{"@path":"/selected"}},
        {"action":{"event":{"context":{"selected":{"@path":"/selected"}},"name":"choice.submit"}},"child":"c6","component":"Button","id":"c5"},
        {"component":"Text","id":"c6","text":"계속"}
        ]}}]
        """#

    private let expressForm = #"""
        [{"blockId":"item:0","fenceIndex":0,"block":{"catalogId":"agentflow.a2ui.v1","dataModel":{"env":""},"root":"root","surfaceId":"express-0","version":"1.0","components":[
        {"child":"c1","component":"Card","id":"root"},
        {"children":["c2","c3","c4"],"component":"Column","id":"c1"},
        {"component":"Text","id":"c2","text":"배포 정보 입력"},
        {"component":"TextField","id":"c3","label":"대상 환경","value":{"@path":"/env"}},
        {"action":{"event":{"name":"form.submit"}},"child":"c5","component":"Button","id":"c4"},
        {"component":"Text","id":"c5","text":"보내기"}
        ]}}]
        """#

    func testCompactPickerRequiresExplicitSelectionAndPreservesTheWarning() throws {
        let card = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: expressChoice, agentName: "봇").first)
        XCTAssertEqual(card.block.title, "배포 전략 선택\n주의: 프로덕션 트래픽에 즉시 반영됩니다.")
        XCTAssertEqual(card.block.submitLabel, "계속")
        XCTAssertEqual(card.selectableOption(id: "canary")?.title, "카나리 배포")
        XCTAssertNil(card.selectableOption(id: "unknown"))
    }

    func testReplayedFormRetainsSubmittedState() throws {
        let nodes = try XCTUnwrap(expressForm.components(separatedBy: #""components":"#).last?.components(separatedBy: "}}]").first)
        let source = #"[{"fenceIndex":0,"block":{"messages":[{"createSurface":{"surfaceId":"s","components":\#(nodes)}}]}}]"#
        let card = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇").first)
        XCTAssertTrue(card.isReplayed)
        XCTAssertTrue(card.block.isSubmitted)
        XCTAssertFalse(card.canSubmitForm)
    }

    func testFormSuppliesOnePlainMessageAndRejectsUnrecognizedOrStaleActions() throws {
        let card = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: expressForm, agentName: "봇").first)
        XCTAssertNil(card.formMessage(values: [:]))
        XCTAssertEqual(card.formMessage(values: ["c3": "staging-e2e"]), "배포 정보 입력\n대상 환경: staging-e2e")
        for source in [
            expressChoice.replacingOccurrences(of: "bluegreen", with: "canary"),
            expressChoice.replacingOccurrences(of: "계속", with: "승인"),
            expressForm.replacingOccurrences(of: "form.submit", with: "other"),
            expressForm.replacingOccurrences(of: "대상 환경", with: "비밀번호"),
            expressForm.replacingOccurrences(of: #""version":"1.0""#, with: #""version":"1.0","status":"submitted""#)
        ] {
            let rejected = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇").first)
            XCTAssertFalse(rejected.canSubmitForm)
            XCTAssertFalse(rejected.isSelectable)
        }
    }

    func testReopenedSessionUsesOnlyTheStoredFormAndKeepsItsText() throws {
        let text = #"앞<a2ui>root = Card(Column([TextField("안건", "전시")]))</a2ui>뒤"#
        let surface = try decode(#"""
        {"version":"1.0","surfaceId":"express-0","catalogId":"agentflow.a2ui.v1","root":"root","components":[
         {"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["topic"]},
         {"id":"topic","component":"TextField","label":"안건","value":"전시"}],"dataModel":{}}
        """#)
        let entry: JsonValue = .object([
            "blockId": .string("i3:0"), "fenceIndex": .int(0), "block": .object(surface), "a2ui": .object(surface)
        ])
        let item: JsonValue = .object([
            "id": .string("i3"), "kind": .string("assistant_message"), "text": .string(text), "genuiBlocks": .array([entry])
        ])
        let payload = JsonValue.object(["items": .array([.object(["turnId": .string("t1"), "position": .int(1), "item": item])])])
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: JSONEncoder().encode(payload))
        let message = try XCTUnwrap(DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1").messages.first)
        let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
        XCTAssertEqual(blocks.map(\.block.rawKind), [GenUiBlock.cardKind])
        XCTAssertEqual(blocks.map(\.isSelectable), [false])
        XCTAssertEqual(blocks.map(\.canSubmitCard), [false])
        XCTAssertEqual(message.content, text)
        XCTAssertEqual(MarkdownBlockParser.splitting(message.content, replacingA2UiFences: Set(blocks.map(\.fenceIndex))),
                       [.text("앞"), .fence(0), .text("뒤")])
    }

    private func fixtureURL(_ name: String) -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url.appendingPathComponent("design/fixtures/decision-cards/core-a2ui/\(name)")
    }

    private func decode(_ raw: String) throws -> [String: JsonValue] {
        try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
    }

    func testFenceExtractionFixtureCasesAllPass() throws {
        let fixture = try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: fixtureURL("02-fence-extraction.json")))
        let cases = try XCTUnwrap(fixture["cases"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        for entry in cases {
            let obj = try XCTUnwrap(entry.objectValue)
            let id = try XCTUnwrap(obj["id"]?.stringValue)
            let text = try XCTUnwrap(obj["text"]?.stringValue)
            let expected = try XCTUnwrap(obj["expected"]?.objectValue)
            let expectedFences = try XCTUnwrap(expected["fences"]?.arrayValue).map { fence -> (Int, String) in
                let f = fence.objectValue ?? [:]
                guard case .int(let index)? = f["index"] else { return (-1, "") }
                return (Int(index), f["json"]?.stringValue ?? "")
            }
            let actual = MarkdownBlockParser.targetFences(in: text).map { ($0.index, $0.json) }
            XCTAssertEqual(actual.map { $0.0 }, expectedFences.map { $0.0 }, id)
            XCTAssertEqual(actual.map { $0.1 }, expectedFences.map { $0.1 }, id)
            XCTAssertEqual(
                MarkdownBlockParser.textWithoutTargetFences(text),
                expected["textWithoutTargetFences"]?.stringValue,
                id
            )
            let replaced = Set(actual.map { $0.0 })
            let segments = MarkdownBlockParser.splitting(text, replacingA2UiFences: replaced)
            XCTAssertEqual(segments.compactMap { segment -> Int? in
                if case .fence(let index) = segment { return index }
                return nil
            }, actual.map { $0.0 }.sorted(), id)
        }
    }

    func testCoreCanonicalIdTitleIsDisplayedAndSubmittedVerbatim() throws {
        let json = #"""
        [{"blockId":"i:0","fenceIndex":0,"block":{"kind":"choice_list","title":"고르기","content":{"options":[{"title":"아이디 없음"},{"id":"   ","title":"공백"},{"id":"ab","title":"ab"}]}}}]
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first?.block)
        XCTAssertEqual(block.options.map(\.id), ["ab"])
        XCTAssertEqual(block.options.map(\.title), block.options.map(\.id))
    }

    func testOptionIdTrimMatchesRustWhiteSpaceSet() throws {
        let json = #"""
        [{"blockId":"i:0","fenceIndex":0,"block":{"kind":"choice_list","title":"고르기","content":{"options":[{"id":"\u3000\u0085a\u00a0","title":"A"},{"id":"\u200bb\u200b","title":"B"},{"id":"\u001cc","title":"C"}]}}}]
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first?.block)
        XCTAssertEqual(block.options.map(\.id), ["a", "\u{200B}b\u{200B}", "\u{1C}c"])
    }

    func testChoiceConfirmDisabledUntilSelectionAndWhileSubmittedOrSending() {
        XCTAssertTrue(GenUiFrameView.isChoiceConfirmDisabled(isSubmitted: false, isSending: false, hasSelection: false))
        XCTAssertTrue(GenUiFrameView.isChoiceConfirmDisabled(isSubmitted: true, isSending: false, hasSelection: true))
        XCTAssertTrue(GenUiFrameView.isChoiceConfirmDisabled(isSubmitted: false, isSending: true, hasSelection: true))
        XCTAssertFalse(GenUiFrameView.isChoiceConfirmDisabled(isSubmitted: false, isSending: false, hasSelection: true))
    }

    func testSubmitChoiceLeavesDraftAndAttachmentsAndMarksSuccessOnly() {
        let reducer = ProjectSessionReducer()
        let attachment = ChatAttachmentDraft(name: "a.png", mimeType: "image/png", dataBase64: "AA==", sizeBytes: 1)
        var state = ProjectSessionState(sessionId: "s1", composerText: "작성 중", attachments: [attachment])
        let sent = reducer.reduce(state: state, intent: .submitChoice("안 A"))
        state = sent.state
        XCTAssertEqual(state.composerText, "작성 중")
        XCTAssertEqual(state.attachments, [attachment])
        XCTAssertTrue(state.isSending)
        guard case .postMessage(let sessionId, let text, let token, _, let attachments, let clientMessageId)? = sent.effects.first else {
            return XCTFail("expected postMessage")
        }
        XCTAssertFalse(clientMessageId.isEmpty)
        XCTAssertEqual(sessionId, "s1")
        XCTAssertEqual(text, "안 A")
        XCTAssertTrue(attachments.isEmpty)

        let duplicate = reducer.reduce(state: state, intent: .submitChoice("안 B"))
        XCTAssertTrue(duplicate.effects.isEmpty)

        let failed = reducer.reduce(state: state, intent: .sendFailed(sessionId: "s1", message: "실패", sendToken: token))
        XCTAssertEqual(failed.state.confirmedChoiceCount, 0)
        XCTAssertFalse(failed.state.isSending)
        XCTAssertEqual(failed.state.composerText, "작성 중")

        let done = reducer.reduce(state: state, intent: .messageSent(sessionId: "s1", sentText: "안 A", sendToken: token))
        XCTAssertEqual(done.state.confirmedChoiceCount, 1)
        XCTAssertEqual(done.state.composerText, "작성 중")
        XCTAssertEqual(done.state.attachments, [attachment])
    }

    func testRegularSendStillClearsComposerAndAttachments() {
        let reducer = ProjectSessionReducer()
        let attachment = ChatAttachmentDraft(name: "a.png", mimeType: "image/png", dataBase64: "AA==", sizeBytes: 1)
        let started = reducer.reduce(state: ProjectSessionState(sessionId: "s1", composerText: "안녕", attachments: [attachment]), intent: .sendMessage)
        guard case .postMessage(_, _, let token, _, _, _)? = started.effects.first else { return XCTFail("expected postMessage") }
        let done = reducer.reduce(state: started.state, intent: .messageSent(sessionId: "s1", sentText: "안녕", sendToken: token))
        XCTAssertEqual(done.state.composerText, "")
        XCTAssertTrue(done.state.attachments.isEmpty)
        XCTAssertEqual(done.state.confirmedChoiceCount, 0)
    }

    func testOpeningAnotherSessionClearsChoiceSendFlag() {
        let reducer = ProjectSessionReducer()
        var state = ProjectSessionState(sessionId: "s1")
        state = reducer.reduce(state: state, intent: .submitChoice("안 A")).state
        XCTAssertTrue(state.activeSendIsChoice)
        state = reducer.reduce(state: state, intent: .open(sessionId: "s2", projectName: "", cachedSession: nil)).state
        XCTAssertFalse(state.activeSendIsChoice)
    }
}
