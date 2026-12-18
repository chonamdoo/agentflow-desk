@testable import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class GenUiMessageReplayTests: XCTestCase {
    private let components = """
    [{"id":"root","component":"Card","child":"col"},
     {"id":"col","component":"Column","children":["title","topic","send"]},
     {"id":"title","component":"Text","text":"회의 준비"},
     {"id":"topic","component":"TextField","label":"안건","value":{"@path":"/topic"}},
     {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"form.submit"}}}]
    """
    private var flat: String {
        #""surfaceId":"bot-form","components":\#(components),"dataModel":{"topic":"전시 일정"}"#
    }
    private var bundled: String { #"{"version":"1.0","createSurface":{\#(flat)}}"# }
    private var split: String {
        """
        {"version":"0.9.1","createSurface":{"surfaceId":"bot-form"}},
        {"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":\(components)}},
        {"version":"0.9.1","updateDataModel":{"surfaceId":"bot-form","value":{"topic":"전시 일정"}}}
        """
    }

    private func map(_ raw: String) throws -> GenUiBlock? {
        let content = try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
        let item = AgUiActivityItem(id: "genui:bot-form", activityType: "genui", content: content, timestamp: 1)
        return GenUiActivityMapper.block(from: item, agentName: "봇")
    }

    func testBundledAndSplitMatchTheFlatFormAndReplayIsSubmitted() throws {
        let expected = try XCTUnwrap(map("{\(flat)}"))
        XCTAssertEqual(expected.rawKind, "form")
        XCTAssertEqual(expected.title, "회의 준비")
        XCTAssertEqual(expected.fields.first?.value, "전시 일정")
        for history in [bundled, split] {
            let body = #"{"messages":[\#(history)]}"#
            XCTAssertEqual(try map(body), expected)
            XCTAssertEqual(try map(#"{"a2ui":[\#(history)]}"#), expected)
            XCTAssertEqual(try map(#"{"a2ui":\#(body)}"#), expected)
            let replay = #"[{"blockId":"saved","block":\#(body)}]"#
            let block = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: replay, agentName: "봇").first?.block)
            XCTAssertEqual(block.id, "saved")
            XCTAssertTrue(block.isSubmitted)
            XCTAssertEqual(block.fields, expected.fields)
        }
    }

    func testUpdatesReplaceOneNodeAndOneBoundValueWithoutUsingStaleFlatFields() throws {
        let raw = """
        {"kind":"form","title":"이전",\(flat),"messages":[\(bundled),
          {"updateComponents":{"surfaceId":"bot-form","components":[{"id":"title","component":"Text","text":"회의 결과"}]}},
          {"updateDataModel":{"surfaceId":"bot-form","path":"/topic","value":"수정한 안건","components":[{"id":"topic","component":"Map"}]}}]}
        """
        let block = try XCTUnwrap(map(raw))
        XCTAssertEqual(block.title, "회의 결과")
        XCTAssertEqual(block.fields.first?.value, "수정한 안건")
    }

    func testDeletionAndUnsupportedVersionRequireFreshCreation() throws {
        let update = #"{"updateComponents":{"surfaceId":"bot-form","components":\#(components)}}"#
        for event in [#"{"deleteSurface":{"surfaceId":"bot-form"}}"#, #"{"version":"2.0","createSurface":{\#(flat)}}"#] {
            let history = "\(bundled),\(event),\(update)"
            XCTAssertNil(try map(#"{\#(flat),"messages":[\#(history)]}"#))
            XCTAssertNil(try map(#"{"kind":"form","a2ui":{\#(flat),"messages":[\#(history)]}}"#))
            XCTAssertEqual(try map(#"{"messages":[\#(history),\#(bundled)]}"#)?.fields.first?.value, "전시 일정")
        }
    }

    func testMalformedMessagesCannotRestoreFlatOrPartialForms() throws {
        let duplicate = #"{"id":"title","component":"Text","text":"중복"}"#
        for malformed in [
            bundled.replacingOccurrences(of: "[{", with: "[null,{"),
            bundled.replacingOccurrences(of: "[{", with: "[\(duplicate),{"),
            bundled.replacingOccurrences(of: #"{"topic":"전시 일정"}"#, with: "[]"),
            #"{"createSurface":{\#(flat)},"deleteSurface":{"surfaceId":"bot-form"}}"#,
            #"\#(bundled),{"updateDataModel":{"surfaceId":"other","value":{}}}"#
        ] {
            XCTAssertNil(try map(#"{\#(flat),"messages":[\#(malformed)]}"#))
        }
        XCTAssertNil(try map(#"{\#(flat),"messages":null}"#))
        let malformedUpdate = #"{"updateComponents":{"surfaceId":"bot-form","components":[null]}}"#
        XCTAssertNil(try map(#"{\#(flat),"messages":[\#(bundled),\#(malformedUpdate)]}"#))
    }

    func testLegacyComponentUpdatesKeepTheLastValidNode() throws {
        let update = """
        {"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":[
          {"id":"title","component":"Text","text":"이전"},null,{"id":"title","component":"Text","text":"마지막"}]}}
        """
        let malformed = #"{"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":[null]}}"#
        XCTAssertEqual(try map(#"{"messages":[\#(split),\#(malformed)]}"#)?.title, "회의 준비")
        XCTAssertEqual(try map(#"{"messages":[\#(split),\#(update)]}"#)?.title, "마지막")
    }

    func testNestedPointerUpdatesAreLocalToOneReplay() throws {
        let nested = bundled.replacingOccurrences(of: "/topic", with: "/form/topic")
            .replacingOccurrences(of: #"{"topic":"전시 일정"}"#, with: #"{"form":{"topic":"전시 일정"}}"#)
        let edit = #"{"updateDataModel":{"surfaceId":"bot-form","path":"/form/topic","value":"발표 순서"}}"#
        XCTAssertEqual(try map(#"{"messages":[\#(nested),\#(edit)]}"#)?.fields.first?.value, "발표 순서")
        XCTAssertEqual(try map(#"{"messages":[\#(nested)]}"#)?.fields.first?.value, "전시 일정")
        for invalid in ["/constructor/", "/~2/"] {
            let unsafe = edit.replacingOccurrences(of: "/form/", with: invalid)
            XCTAssertNil(try map(#"{\#(flat),"messages":[\#(nested),\#(unsafe)]}"#))
        }
    }

    func testWireNodeRejectionsReachTheSameValidatorAsFlatCards() throws {
        let bad = bundled.replacingOccurrences(of: "TextField", with: "Map")
        let block = try XCTUnwrap(map(#"{"kind":"form","a2ui":{"messages":[\#(bad)]}}"#))
        XCTAssertEqual(block.rawKind, "a2ui_rejected:rejected_catalog_component")
        XCTAssertTrue(block.fields.isEmpty)
        XCTAssertNil(try map(#"{"messages":[\#(bundled)],"a2ui":{"messages":[\#(split)]}}"#))
    }

    func testNestedHistoryWinsOverFlatDataAndDuplicateSourcesAreRejected() throws {
        let removed = #"{"deleteSurface":{"surfaceId":"bot-form"}}"#
        let expected = try XCTUnwrap(map("{\(flat)}"))
        for wrapper in [
            #"{"messages":HISTORY}"#, "HISTORY", #"{"a2ui":{"messages":HISTORY}}"#, #"{"a2ui":HISTORY}"#
        ] {
            let active = wrapper.replacingOccurrences(of: "HISTORY", with: "[\(bundled)]")
            let deleted = wrapper.replacingOccurrences(of: "HISTORY", with: "[\(bundled),\(removed)]")
            XCTAssertEqual(try map(#"{"content":\#(active)}"#), expected)
            XCTAssertNil(try map(#"{\#(flat),"content":\#(deleted)}"#))
            XCTAssertNil(try map(#"{"messages":[\#(bundled)],"content":\#(deleted)}"#))
        }
        XCTAssertNil(try map(#"{\#(flat),"content":{"messages":null}}"#))
        XCTAssertNil(try map(#"{"messages":[\#(bundled)],"kind":"table"}"#))
        XCTAssertNil(try map(#"{"messages":[\#(bundled)],"componentType":"table"}"#))
    }

    func testLegacyAliasesPreserveEscapedValuesAndSiblings() throws {
        let aliases = split.replacingOccurrences(of: "createSurface", with: "beginRendering")
            .replacingOccurrences(of: "updateComponents", with: "surfaceUpdate")
            .replacingOccurrences(of: "updateDataModel", with: "dataModelUpdate")
            .replacingOccurrences(of: "/topic", with: "/form/to~1pic~0")
        let raw = """
        {"messages":[\(aliases),
          {"dataModelUpdate":{"surfaceId":"bot-form","path":"/form/to~1pic~0","value":"새 안건"}},
          {"dataModelUpdate":{"surfaceId":"bot-form","path":"/form/other","value":"다른 값"}}]}
        """
        XCTAssertEqual(try map(raw)?.fields.first?.value, "새 안건")
    }

    func testInitialUpdatesFailAndRecreationDoesNotInheritNodesOrValues() throws {
        let update = #"{"updateComponents":{"surfaceId":"bot-form","components":\#(components)}}"#
        let model = #"{"updateDataModel":{"surfaceId":"bot-form","value":{"topic":"이전"}}}"#
        let removed = #"{"deleteSurface":{"surfaceId":"bot-form"}}"#
        let unknown = #"{"version":"2.0","unknown":{"surfaceId":"bot-form"}}"#
        for first in [update, model, "\(removed),\(model)", unknown] {
            XCTAssertNil(try map(#"{"messages":[\#(first),\#(bundled)]}"#))
        }
        let fresh = #"{"createSurface":{"surfaceId":"bot-form"}}"#
        XCTAssertNotEqual(try map(#"{"messages":[\#(bundled),\#(fresh)]}"#)?.rawKind, "form")
        XCTAssertEqual(try map(#"{"messages":[\#(bundled),\#(fresh),\#(update)]}"#)?.fields.first?.value, "")
    }

    func testMalformedOperationsIdsAndPathsFailClosed() throws {
        for event in [
            "null", #"{"unknown":{"surfaceId":"bot-form"}}"#, #"{"updateComponents":{}}"#,
            #"{"deleteSurface":{"surfaceId":" "}}"#, #"{"updateDataModel":{"surfaceId":"bot-form","path":[],"value":{}}}"#,
            #"{"updateDataModel":{"surfaceId":"bot-form","path":"topic","value":"무효"}}"#,
            #"{"updateDataModel":{"surfaceId":"bot-form","path":"/topic"}}"#,
            #"{"updateComponents":{"surfaceId":"bot-form","components":[{"id":"title","component":"Text"},{"id":"title","component":"Text"}]}}"#
        ] {
            XCTAssertNil(try map(#"{\#(flat),"messages":[\#(bundled),\#(event)]}"#))
        }
    }

    func testDeclaredKindsAndTrimmedRootAreCheckedAgainstTheRebuiltCard() throws {
        let history = bundled.replacingOccurrences(of: #""surfaceId":"#, with: #""root":" ","rootId":" root ","surfaceId":"#)
        let block = try XCTUnwrap(map(#"{"blockId":"saved","kind":" form ","messages":[\#(history)]}"#))
        XCTAssertEqual(block.rawKind, "form")
        XCTAssertEqual(block.id, "saved")
        for fields in [#""kind":"table","componentType":"form""#, #""kind":0"#, #""componentType":{}"#] {
            XCTAssertNil(try map(#"{\#(fields),"messages":[\#(bundled)]}"#))
        }
    }

    func testSurfaceIdentityAndTrimmedHintAreIndependentOfTheSubmitId() throws {
        let history = bundled.replacingOccurrences(
            of: #""surfaceId":"#, with: #""kindHint":"  ","kind":" form ","surfaceId":"#
        )
        let messages = try JSONDecoder().decode(JsonValue.self, from: Data("[\(history)]".utf8))
        let surface = try XCTUnwrap(A2UiMessageReducer.reduce(messages))
        XCTAssertEqual(surface.surfaceId, "bot-form")
        XCTAssertEqual(surface.kindHint, "form")
        XCTAssertEqual(try map(#"{"blockId":"saved","messages":[\#(history)]}"#)?.id, "saved")
    }

    func testWrappedLegacyComponentsHaveTheSameIdentityAndChildOrder() throws {
        let wrapped = split.replacingOccurrences(
            of: #""id":"col","component":"Column","children":["title","topic","send"]"#,
            with: #""id":" col ","component":{"Column":{"children":{"explicitList":["title","topic","send"]}}}"#
        )
        XCTAssertEqual(try map(#"{"messages":[\#(wrapped)]}"#), try XCTUnwrap(map("{\(flat)}")))
    }

    func testKindConflictsAtEveryWrapperAndInsideCreationAreRejected() throws {
        for key in ["kind", "kindHint", "componentType"] {
            let conflict = #""\#(key)":"table""#
            let bad = bundled.replacingOccurrences(of: #""surfaceId":"#, with: #"\#(conflict),"surfaceId":"#)
            for raw in [
                #"{\#(conflict),"messages":[\#(bundled)]}"#,
                #"{"content":{\#(conflict),"messages":[\#(bundled)]}}"#,
                #"{"a2ui":{\#(conflict),"messages":[\#(bundled)]}}"#,
                #"{"content":{"a2ui":{\#(conflict),"messages":[\#(bundled)]}}}"#,
                #"{"content":{\#(conflict),"a2ui":[\#(bundled)]}}"#,
                #"{"messages":[\#(bad)]}"#
            ] {
                XCTAssertNil(try map(raw))
            }
        }
    }

    func testFlatCardHasExactlyOneSourceAndNestedHistoryHasPriority() throws {
        let expected = try XCTUnwrap(map("{\(flat)}"))
        XCTAssertEqual(try map(#"{"content":{\#(flat)}}"#), expected)
        XCTAssertEqual(try map(#"{"content":{"a2ui":{\#(flat)}}}"#), expected)
        XCTAssertNil(try map(#"{\#(flat),"content":{\#(flat)}}"#))
        XCTAssertNil(try map(#"{"a2ui":{\#(flat)},"content":{"a2ui":{\#(flat)}}}"#))
        let deleted = #"{"deleteSurface":{"surfaceId":"bot-form"}}"#
        XCTAssertNil(try map(#"{"content":{\#(flat)},"messages":[\#(bundled),\#(deleted)]}"#))
    }

    func testInvalidChildListsAndAmbiguousPropsCannotBecomeValidNodes() throws {
        let list = #"["title","topic","send"]"#
        for replacement in [
            #""children":["title",null,"topic","send"]"#,
            #""children":{"explicitList":["title",3,"topic","send"]}"#,
            #""props":{"children":["title"," ","topic","send"]}"#,
            #""children":\#(list),"child":"topic""#,
            #""children":\#(list),"props":{"children":\#(list)}"#,
            #""children":\#(list),"props":false"#
        ] {
            let history = bundled.replacingOccurrences(of: #""children":\#(list)"#, with: replacement)
            XCTAssertNil(try map(#"{"messages":[\#(history)]}"#))
        }
        let wrapped = bundled.replacingOccurrences(of: #""component":"Column","children":\#(list)"#,
            with: #""component":{"Column":{"children":[false,"title","topic","send"]}}"#)
        XCTAssertNil(try map(#"{"messages":[\#(wrapped)]}"#))
    }

    func testValueAndContentsCannotCompeteForEitherRootOrPathUpdates() throws {
        for fields in [#""value":[],"contents":{}"#, #""value":{},"contents":{}"#, #""path":"/topic","value":"일정","contents":{}"#] {
            let update = #"{"updateDataModel":{"surfaceId":"bot-form",\#(fields)}}"#
            XCTAssertNil(try map(#"{\#(flat),"messages":[\#(bundled),\#(update)]}"#))
        }
        let update = #"{"dataModelUpdate":{"surfaceId":"bot-form","contents":{"topic":"구버전"}}}"#
        XCTAssertEqual(try map(#"{"messages":[\#(split),\#(update)]}"#)?.fields.first?.value, "구버전")
    }

    func testEmptyLegacyNameIsIgnoredOnlyInLegacyUpdates() throws {
        let update = #""surfaceUpdate":{"surfaceId":"bot-form","components":[{"id":"title","component":{" ":{}}}]}"#
        XCTAssertEqual(try map(#"{"messages":[\#(split),{"version":"0.9.1",\#(update)}]}"#)?.title, "회의 준비")
        XCTAssertNil(try map(#"{"messages":[\#(split),{\#(update)}]}"#))
    }

    func testMalformedNestedSourcesCannotFallThroughToOuterKinds() throws {
        for source in ["null", "3", "{}", #"{"kind":"form"}"#] {
            XCTAssertNil(try map(#"{"kind":"form","a2ui":\#(source)}"#))
            XCTAssertNil(try map(#"{"kind":"form","content":{"a2ui":\#(source)}}"#))
        }
        let raw = #"{"kind":"form","title":"이전","submitLabel":"이전","content":{\#(flat)}}"#
        XCTAssertEqual(try map(raw), try XCTUnwrap(map("{\(flat)}")))
    }

    func testFlatAndMessageCardsRejectDanglingIdsAndConflictingProperties() throws {
        for replacement in [
            #""child":"missing""#, #""child":42"#, #""child":"col","type":"Card""#,
            #""child":"col","props":{"component":"Card"}"#,
            #""child":"col","props":{"title":"안"},"title":"밖""#,
            #""children":["col","col"]"#,
            #""children":{"explicitList":["col"],"extra":true}"#
        ] {
            let body = flat.replacingOccurrences(of: #""child":"col""#, with: replacement)
            XCTAssertNil(try map(#"{"content":{"a2ui":{\#(body)}}}"#))
            XCTAssertNil(try map(#"{"messages":[{"createSurface":{\#(body)}}]}"#))
        }
        let ambiguous = flat.replacingOccurrences(of: #""component":"Card""#, with: #""component":{"Card":{}},"props":{}"#)
        XCTAssertNil(try map("{\(ambiguous)}"))
    }

    func testConflictingRootAndKindDeclarationsAreNotResolvedByOrder() throws {
        for fields in [#""root":"root","rootId":"other""#, #""rootId":false"#, #""kindHint":"form","kind":"table""#] {
            let body = "\(fields),\(flat)"
            XCTAssertNil(try map("{\(body)}"))
            XCTAssertNil(try map(#"{"messages":[{"createSurface":{\#(body)}}]}"#))
        }
        let fields = #""kind":"form","root":"root","rootId":" root ","kindHint":"FORM""#
        XCTAssertEqual(try map(#"{\#(fields),\#(flat)}"#), try XCTUnwrap(map("{\(flat)}")))
    }

    func testNullHintsAreAbsentAndOtherNonStringHintsAreInvalid() throws {
        let hints = #""kind":null,"kindHint":null,"componentType":null"#
        let expected = try XCTUnwrap(map("{\(flat)}"))
        let history = #"{"createSurface":{\#(hints),\#(flat)}}"#
        XCTAssertEqual(try map(#"{\#(hints),"content":{\#(hints),"a2ui":{\#(hints),"messages":[\#(history)]}}}"#), expected)
        XCTAssertEqual(try map(#"{"content":{"a2ui":{\#(hints),\#(flat)}}}"#), expected)
        for value in ["0", "true", "[]", "{}"] {
            XCTAssertNil(try map(#"{"content":{"kindHint":\#(value),"messages":[\#(history)]}}"#))
        }
    }

    func testWrappedKeysAreTrimmedForFlatAndBundledFormsAndCannotReviveAfterInvalidUpdate() throws {
        let wrapped = flat.replacingOccurrences(
            of: #""component":"Column","children":["title","topic","send"]"#,
            with: #""component":{" Column ":{"children":{"explicitList":["title","topic","send"]}}}"#
        )
        let expected = try XCTUnwrap(map("{\(flat)}"))
        XCTAssertEqual(try map(#"{"content":{"a2ui":{\#(wrapped)}}}"#), expected)
        XCTAssertEqual(try map(#"{"messages":[{"createSurface":{\#(wrapped)}}]}"#), expected)
        let invalid = #"{"version":"1.0","updateComponents":{"surfaceId":"bot-form","components":[{"id":"title","component":{"":{}}}]}}"#
        let update = #"{"updateComponents":{"surfaceId":"bot-form","components":\#(components)}}"#
        XCTAssertNil(try map(#"{"messages":[\#(bundled),\#(invalid),\#(update)]}"#))
    }
}
