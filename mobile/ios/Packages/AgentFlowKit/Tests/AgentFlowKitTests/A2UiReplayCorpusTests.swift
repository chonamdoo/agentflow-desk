@testable import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class A2UiReplayCorpusTests: XCTestCase {
    private func corpus() throws -> [String: JsonValue] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/a2ui-replay/hostile-corpus.json")
        return try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: url))
    }

    private func expand(_ value: JsonValue, _ templates: [String: JsonValue]) throws -> JsonValue {
        switch value {
        case .string(let text):
            guard text.hasPrefix("$") else { return value }
            return try expand(XCTUnwrap(templates[String(text.dropFirst())], text), templates)
        case .array(let items):
            return .array(try items.map { try expand($0, templates) })
        case .object(let object):
            guard object.count == 1, let (key, argument) = object.first, key.hasPrefix("$") else {
                return .object(try object.mapValues { try expand($0, templates) })
            }
            return try generate(key, argument, templates)
        default:
            return value
        }
    }

    private func generate(_ key: String, _ argument: JsonValue, _ templates: [String: JsonValue]) throws -> JsonValue {
        switch key {
        case "$text":
            return .string(String(repeating: "a", count: try XCTUnwrap(argument.intValue)))
        case "$nest":
            return (0..<(try XCTUnwrap(argument.intValue))).reduce(.bool(true)) { inner, _ in .object(["n": inner]) }
        case "$keys":
            let count = try XCTUnwrap(argument.intValue)
            return .object(Dictionary(uniqueKeysWithValues: (0..<count).map { ("k\($0)", .int(1)) }))
        case "$join":
            let parts = try XCTUnwrap(expand(argument, templates).arrayValue)
            return .string(parts.compactMap(\.stringValue).joined())
        case "$concat":
            let parts = try XCTUnwrap(expand(argument, templates).arrayValue)
            return .array(parts.flatMap { $0.arrayValue ?? [] })
        case "$repeat":
            let spec = try XCTUnwrap(argument.objectValue)
            let item = try expand(XCTUnwrap(spec["item"]), templates)
            return .array((0..<(try XCTUnwrap(spec["count"]?.intValue))).map { number(item, $0) })
        default:
            throw CorpusError.unknownDirective(key)
        }
    }

    private enum CorpusError: Error {
        case unknownDirective(String)
    }

    private func number(_ value: JsonValue, _ index: Int) -> JsonValue {
        switch value {
        case .string(let text):
            return .string(text.replacingOccurrences(of: "#+", with: "\(index + 1)").replacingOccurrences(of: "#", with: "\(index)"))
        case .array(let items):
            return .array(items.map { number($0, index) })
        case .object(let object):
            return .object(object.mapValues { number($0, index) })
        default:
            return value
        }
    }

    private func map(_ content: [String: JsonValue]) -> GenUiBlock? {
        let item = AgUiActivityItem(id: "genui:saved", activityType: "genui", content: content, timestamp: 1)
        return GenUiActivityMapper.block(from: item, agentName: "봇")
    }

    func testLimitsMatchTheSharedCorpus() throws {
        let limits = try XCTUnwrap(corpus()["limits"]?.objectValue).compactMapValues(\.intValue)
        XCTAssertEqual(limits, [
            "messages": A2UiReplayLimits.messages,
            "components": A2UiReplayLimits.components,
            "children": A2UiReplayLimits.children,
            "dataEntries": A2UiReplayLimits.dataEntries,
            "dataDepth": A2UiReplayLimits.dataDepth,
            "wireDepth": A2UiReplayLimits.wireDepth,
            "graphDepth": A2UiReplayLimits.graphDepth,
            "graphVisits": A2UiReplayLimits.graphVisits,
            "identifierBytes": A2UiReplayLimits.identifierBytes,
            "pointerBytes": A2UiReplayLimits.pointerBytes,
            "stringBytes": A2UiReplayLimits.stringBytes,
            "replayCost": A2UiReplayLimits.replayCost,
            "numberBytes": A2UiReplayLimits.numberBytes
        ])
    }

    func testIdentitiesAreClassifiedLikeTheSharedCorpus() throws {
        let cases = try XCTUnwrap(corpus()["identities"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        for entry in cases {
            let spec = try XCTUnwrap(entry.objectValue)
            let name = try XCTUnwrap(spec["name"]?.stringValue)
            let identity = A2UiIdentity(try spec["raw"].map { try expand($0, [:]) })
            let actual: String
            switch identity {
            case .absent: actual = "absent"
            case .null: actual = "null"
            case .blank: actual = "blank"
            case .malformed: actual = "malformed"
            case .exact: actual = "exact"
            }
            XCTAssertEqual(actual, spec["expect"]?.stringValue, name)
            let expected = try spec["value"].map { try expand($0, [:]) }?.stringValue
            XCTAssertEqual(identity.value.map { Array($0.utf8) }, expected.map { Array($0.utf8) }, name)
        }
    }

    func testEveryCaseHasTheSharedOutcome() throws {
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let cases = try XCTUnwrap(shared["cases"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        for entry in cases {
            let spec = try XCTUnwrap(entry.objectValue)
            let name = try XCTUnwrap(spec["name"]?.stringValue)
            let content = try XCTUnwrap(expand(XCTUnwrap(spec["content"]), templates).objectValue, name)
            let expected = try XCTUnwrap(expand(XCTUnwrap(spec["expect"]), templates).objectValue, name)
            let block = try XCTUnwrap(map(content), name)
            if expected["outcome"] == .string("card") {
                XCTAssertEqual(block.rawKind, "form", name)
                XCTAssertEqual(block.id, expected["blockId"]?.stringValue, name)
                XCTAssertEqual(block.title, expected["title"]?.stringValue, name)
                XCTAssertEqual(block.fields.first?.value, expected["value"]?.stringValue, name)
                if let submitLabel = expected["submitLabel"]?.stringValue {
                    XCTAssertEqual(block.submitLabel, submitLabel, name)
                }
            } else {
                XCTAssertTrue(block.rawKind.hasPrefix("a2ui_rejected:"), "\(name): \(block.rawKind)")
                XCTAssertTrue(block.fields.isEmpty, name)
                guard case .fallbackToPlainText = GenUiGateEvaluator.evaluate(block) else {
                    XCTFail("\(name) stayed interactive")
                    continue
                }
            }
        }
    }

    func testDefaultDecoderCollapsesCanonicallyEquivalentKeys() throws {
        for raw in [#"{"K":1,"\u212a":2}"#, #"{"\u212a":2,"K":1}"#] {
            let decoded = try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
            XCTAssertEqual(decoded.count, 1, raw)
            let restored = try XCTUnwrap(A2UiLosslessJson.parse(raw).objectValue)
            XCTAssertEqual(restored.keys.map { Array($0.utf8) }, [Array("\u{212A}".utf8)], raw)
        }
    }

    func testLosslessParserMatchesTheDefaultDecoder() throws {
        let raw = #" {"a":[1,-2.5,1.0,1e2,true,false,null],"b":"\"\\\/\b\f\n\r\t\uac00\ud83d\ude00","c":{},"d":[ ]} "#
        XCTAssertEqual(try A2UiLosslessJson.parse(raw), try JSONDecoder().decode(JsonValue.self, from: Data(raw.utf8)))
        for broken in ["", "{", #"{"a":}"#, "[1,]", "01", "1 2", #""\ud800""#, "nul", "-"] {
            XCTAssertThrowsError(try A2UiLosslessJson.parse(broken), broken)
        }
    }

    func testRawValuesHaveTheSharedOutcome() throws {
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let cases = try XCTUnwrap(shared["rawValues"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        let bundled = String(decoding: try JSONEncoder().encode(expand(.string("$bundled"), templates)), as: UTF8.self)
        for entry in cases {
            let spec = try XCTUnwrap(entry.objectValue)
            let name = try XCTUnwrap(spec["name"]?.stringValue)
            let raw = try XCTUnwrap(expand(XCTUnwrap(spec["raw"]), templates).stringValue, name)
            let isCard = spec["outcome"]?.stringValue == "card"
            let content = #"{"messages":[\#(bundled),{"updateDataModel":{"surfaceId":"bot-form","value":\#(raw)}}]}"#

            let stored = #"[{"blockId":"saved","fenceIndex":0,"block":\#(content)}]"#
            let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "봇").first, name)
            XCTAssertEqual(core.block.rawKind == "form", isCard, name)

            let frame = SseFrame(
                data: #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)}"#
            )
            var live: GenUiBlock?
            if case .activitySnapshot(_, _, let decoded, _, _)? = try? SseLineParser.decodeAgUiEvent(from: frame) {
                live = map(decoded)
            }
            XCTAssertEqual(live?.rawKind == "form", isCard, name)
        }
    }

    func testActivityDeltaKeepsTheUnsafeKeySpelling() throws {
        let frame = SseFrame(data: #"""
        {"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":[{"op":"add","path":"/dataModel","value":{"K":1,"\u212a":2}}]}
        """#)
        guard case .activityDelta(_, _, let patch, _) = try SseLineParser.decodeAgUiEvent(from: frame),
              case .add(_, let value)? = patch.first else { return XCTFail("unexpected event") }
        XCTAssertEqual(value.objectValue?.keys.map { Array($0.utf8) }, [Array("\u{212A}".utf8)])
    }

    func testStoredChoicesSurviveNestedSurfaceKeys() throws {
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let cases = try XCTUnwrap(shared["storedChoices"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        for entry in cases {
            let spec = try XCTUnwrap(entry.objectValue)
            let name = try XCTUnwrap(spec["name"]?.stringValue)
            let block = try expand(XCTUnwrap(spec["block"]), templates)
            let stored = JsonValue.array([.object(["blockId": .string("i:0"), "fenceIndex": .int(0), "block": block])])
            let json = String(decoding: try JSONEncoder().encode(stored), as: UTF8.self)
            let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first, name)
            XCTAssertEqual(core.block.rawKind, "choice_list", name)
            XCTAssertEqual(core.block.title, "고르기", name)
            XCTAssertEqual(core.block.options.map(\.id), ["a"], name)
        }
    }

    func testStoredSurfacesReplayEvenWhenTheyDeclareAChoice() throws {
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let cases = try XCTUnwrap(shared["storedSurfaces"]?.arrayValue)
        XCTAssertFalse(cases.isEmpty)
        for entry in cases {
            let spec = try XCTUnwrap(entry.objectValue)
            let name = try XCTUnwrap(spec["name"]?.stringValue)
            let block = try expand(XCTUnwrap(spec["block"]), templates)
            let stored = JsonValue.array([.object(["blockId": .string("i:0"), "fenceIndex": .int(0), "block": block])])
            let json = String(decoding: try JSONEncoder().encode(stored), as: UTF8.self)
            let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first, name)
            XCTAssertEqual(core.block.id, "i:0", name)
            if spec["outcome"]?.stringValue == "card" {
                XCTAssertEqual(core.block.rawKind, "choice_list", name)
                XCTAssertEqual(core.block.title, "고르기", name)
                XCTAssertEqual(core.block.options.map(\.id), ["a"], name)
            } else {
                XCTAssertTrue(core.block.rawKind.hasPrefix("a2ui_rejected:"), "\(name): \(core.block.rawKind)")
                XCTAssertTrue(core.block.options.isEmpty, name)
            }
        }
    }

    func testSessionBlockSourcesKeepTheResponseText() throws {
        let raw = #"""
        {"session":null,"items":[{"item":{"id":"m1","genuiBlocks": [ {"K":1,"\u212a":2} ] }},{"position":2,"item":null},{"item":{"genuiBlocks":[1e400]}}]}
        """#
        XCTAssertEqual(
            try A2UiLosslessJson.sessionBlockSources(in: Data(raw.utf8)),
            [#"[ {"K":1,"\u212a":2} ]"#, nil, "[1e400]"]
        )
        XCTAssertEqual(try A2UiLosslessJson.sessionBlockSources(in: Data(#"{"items":null}"#.utf8)), [])
        for broken in [
            #"{"items":[{"item":{"genuiBlocks":[],"genuiBlocks":[]}}]}"#, #"{"items":[{"item":{},"item":{}}]}"#,
            #"{"items":[],"items":[]}"#, #"{"items":[]"#, #"{"items":[]} 1"#
        ] {
            XCTAssertThrowsError(try A2UiLosslessJson.sessionBlockSources(in: Data(broken.utf8)), broken)
        }
    }

    func testRejectedIdentityIsNotReused() throws {
        let templates = try XCTUnwrap(corpus()["templates"]?.objectValue)
        let messages = JsonValue.array([try expand(.string("$bundled"), templates)])
        let kelvin = try XCTUnwrap(map(["blockId": .string("bot-\u{212A}"), "messages": messages]))
        let fullwidth = try XCTUnwrap(map(["blockId": .string("bot-\u{FF2B}"), "messages": messages]))
        XCTAssertTrue(kelvin.rawKind.hasPrefix("a2ui_rejected:"))
        XCTAssertNotEqual(kelvin.id, "bot-K")
        XCTAssertNotEqual(kelvin.id, fullwidth.id)
        XCTAssertTrue(kelvin.id.utf8.allSatisfy { $0 < 0x80 })
    }

    func testOversizedIdentityOrKindIsNeverInteractive() throws {
        let padding = String(repeating: " ", count: A2UiReplayLimits.identifierBytes)
        func block(_ id: String, _ kind: String) throws -> GenUiBlock {
            try XCTUnwrap(map([
                "blockId": .string(id), "kind": .string(kind),
                "options": .array([.object(["id": .string("a"), "title": .string("A")])])
            ]))
        }
        XCTAssertEqual(try block("saved", "choice_list").rawKind, "choice_list")
        XCTAssertEqual(try block("saved" + padding, "choice_list").rawKind, "unsupported")
        XCTAssertEqual(try block("saved", "choice_list" + padding).rawKind, "unsupported")
        XCTAssertLessThanOrEqual(try block("saved" + padding, "choice_list").id.utf8.count, A2UiReplayLimits.identifierBytes)
    }

    func testCoreReplayKeepsTheStoredIdAndStaysSubmitted() throws {
        let templates = try XCTUnwrap(corpus()["templates"]?.objectValue)
        let message = try expand(.string("$bundled"), templates)
        let entries = JsonValue.array([.object([
            "blockId": .string("item-1:0"), "fenceIndex": .int(0), "block": .object(["messages": .array([message])])
        ])])
        let json = String(decoding: try JSONEncoder().encode(entries), as: UTF8.self)
        let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first)
        XCTAssertEqual(core.block.id, "item-1:0")
        XCTAssertEqual(core.block.rawKind, "form")
        XCTAssertTrue(core.block.isSubmitted)
    }

    func testCoreChoiceListIgnoresModelSurfaceKeysAndUnrepresentableFenceIndex() throws {
        let json = #"""
        [{"blockId":"i:0","fenceIndex":1e30,"block":{"kind":"choice_list","title":"고르기","content":{"options":[{"id":"a","title":"A"}]},
          "components":[1],"messages":[2],"a2ui":{"components":[3]}}}]
        """#
        let core = try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first)
        XCTAssertEqual(core.fenceIndex, 0)
        XCTAssertEqual(core.block.rawKind, "choice_list")
        XCTAssertEqual(core.block.options.map(\.id), ["a"])
    }
}
