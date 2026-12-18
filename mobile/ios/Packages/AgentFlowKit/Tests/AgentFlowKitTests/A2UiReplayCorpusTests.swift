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
            assertOutcome(core.block, isCard: isCard, name)

            let frame = SseFrame(
                data: #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)}"#
            )
            let event: AgUiEvent
            do {
                event = try SseLineParser.decodeAgUiEvent(from: frame)
            } catch {
                XCTAssertTrue(error is DecodingError, "\(name): \(error)")
                XCTAssertTrue(notRepresentable.contains(name), "\(name) failed to decode: \(error)")
                continue
            }
            guard case .genUiActivity(let envelope) = event,
                  case .activitySnapshot(_, _, let decoded, _, _) = envelope.wireEvent else {
                XCTFail("\(name): unexpected event")
                continue
            }
            assertOutcome(try XCTUnwrap(map(decoded), name), isCard: isCard, name)
            assertOutcome(try liveBlock(AgUiStateReducer.apply(event, to: AgUiSessionState())), isCard: isCard, name)
        }
    }

    private let notRepresentable: Set<String> = ["exponent_not_finite", "exponent_negative_not_finite"]

    private func assertOutcome(_ block: GenUiBlock, isCard: Bool, _ name: String) {
        if isCard {
            XCTAssertEqual(block.rawKind, "form", name)
            return
        }
        XCTAssertTrue(block.rawKind.hasPrefix("a2ui_rejected:"), "\(name): \(block.rawKind)")
        XCTAssertTrue(block.fields.isEmpty, name)
        XCTAssertTrue(block.options.isEmpty, name)
        guard case .fallbackToPlainText = GenUiGateEvaluator.evaluate(block) else {
            return XCTFail("\(name) stayed interactive")
        }
    }

    private func choiceEntry(_ fields: String, extra: String = "") -> String {
        #"{\#(fields)"block":{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]\#(extra)}}"#
    }

    private func nested(_ depth: Int) -> String {
        String(repeating: "[", count: depth) + String(repeating: "]", count: depth)
    }

    func testStoredChoicesRejectAnExplicitInvalidIdAndOnlyFallBackWhenItIsMissing() throws {
        func block(_ fields: String) throws -> GenUiBlock {
            let json = "[\(choiceEntry(fields))]"
            return try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇").first?.block, fields)
        }
        let longest = String(repeating: "a", count: A2UiReplayLimits.identifierBytes)
        let accepted = [
            ("", "core-fence-0"),
            (#""blockId":"saved","#, "saved"), (#""blockId":"\#(longest)","#, longest)
        ]
        for (fields, id) in accepted {
            let choice = try block(fields)
            XCTAssertEqual(choice.rawKind, "choice_list", fields)
            XCTAssertEqual(choice.id, id, fields)
            XCTAssertEqual(choice.options.map(\.id), ["a"], fields)
        }
        let multibyte = String(repeating: "가", count: A2UiReplayLimits.identifierBytes / 3 + 1)
        let invalid = [
            #""\#(longest)a""#, #""\#(multibyte)""#, #""bot-\u212a""#, #""a b""#, #"" ""#, "\"\"", "null", "1", "true", "{}", "[]", nested(130)
        ]
        for raw in invalid {
            let rejected = try block(#""blockId":\#(raw),"#)
            assertOutcome(rejected, isCard: false, raw)
            XCTAssertTrue(rejected.id.hasPrefix("rejected-"), raw)
        }
    }

    func testDeepMetadataOnlyAffectsTheBlockThatContainsIt() throws {
        let entries = [
            choiceEntry(#""blockId":"first","#),
            choiceEntry(#""blockId":"meta","metadata":\#(nested(100_000)),"#),
            choiceEntry(#""blockId":"deep","#, extra: #","metadata":\#(nested(130))"#),
            choiceEntry(#""blockId":"last","#)
        ]
        let source = "[\(entries.joined(separator: ","))]"
        let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇")
        XCTAssertEqual(core.count, 4)
        XCTAssertEqual(core.map(\.block.id).filter { !$0.hasPrefix("rejected-") }, ["first", "deep", "last"])
        XCTAssertEqual(
            core.map(\.block.rawKind),
            ["choice_list", "a2ui_rejected:invalid_surface", "a2ui_rejected:invalid_surface", "choice_list"]
        )

        let detail = #"""
        {"metadata":\#(nested(100_000)),"items":[{"metadata":\#(nested(130)),"item":{"text":"\"]}","metadata":{"a":\#(nested(130))},"genuiBlocks":\#(source)}},{"item":{"genuiBlocks":[]}}]}
        """#
        XCTAssertEqual(try A2UiLosslessJson.sessionBlockSources(in: Data(detail.utf8)), [source, "[]"])
    }

    func testOrdinaryActivitiesKeepTheDefaultDecodedValues() throws {
        let zero = "0." + String(repeating: "0", count: 63)
        let payloads = [
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"plan:1","activityType":"plan","content":{"n":\#(zero),"list":[\#(zero)]},"replace":false,"timestamp":3}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"plan:1","activityType":"plan","patch":[{"op":"add","path":"/n","value":\#(zero)}],"timestamp":4}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"plan:1","activityType":"plan","content":{"n":9007199254740991.1,"deep":\#(nested(130))},"timestamp":5}"#
        ]
        for raw in payloads {
            let expected = try JSONDecoder().decode(AgUiEvent.self, from: Data(raw.utf8))
            XCTAssertEqual(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), expected, raw)
        }
        let genui = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"GENUI","metadata":\#(nested(A2UiReplayLimits.wireDepth + 1)),"content":{"n":\#(zero)},"timestamp":6}"#
        guard case .genUiActivity(let event) = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: genui)),
              case .snapshot(let content, let replace) = event.change else { return XCTFail("unexpected event") }
        XCTAssertEqual(content["n"], .int(0))
        XCTAssertTrue(replace)
        XCTAssertEqual(event.timestamp, 6)
    }

    func testOrdinaryEventsCannotRewriteAGenUiActivity() {
        let original: [String: JsonValue] = ["kind": .string("form")]
        let saved = AgUiEvent.activitySnapshot(
            messageId: "saved", activityType: "genui", content: original, replace: true, timestamp: 1
        )
        let state = AgUiStateReducer.apply(saved, to: AgUiSessionState())
        let patch = [JsonPatchOp.add(path: "/n", value: .int(1))]
        let foreign: [AgUiEvent] = [
            .activityDelta(messageId: "saved", activityType: "plan", patch: patch, timestamp: 2),
            .activitySnapshot(messageId: "saved", activityType: "plan", content: ["n": .int(1)], replace: false, timestamp: 2),
            .activitySnapshot(messageId: "saved", activityType: "plan", content: ["n": .int(1)], replace: true, timestamp: 2)
        ]
        for event in foreign {
            let next = AgUiStateReducer.apply(event, to: state)
            XCTAssertEqual(next.activities.first?.content, original)
            XCTAssertEqual(next.patchFailureCount, state.patchFailureCount + 1)
        }
        let own = AgUiStateReducer.apply(
            .activityDelta(messageId: "saved", activityType: "GENUI", patch: patch, timestamp: 2), to: state
        )
        XCTAssertEqual(own.activities.first?.content["n"], .int(1))
    }

    private struct RawBoundaryCase: Decodable {
        let name: String
        let raw: String
        let accepted: Bool
    }

    private func rawBoundaryCases() throws -> [RawBoundaryCase] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/a2ui-replay/raw-boundary.json")
        return try JSONDecoder().decode([RawBoundaryCase].self, from: Data(contentsOf: url))
    }

    private let liveChoice = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}}"#

    private func reduce(_ raw: String, _ state: AgUiSessionState) throws -> AgUiSessionState {
        AgUiStateReducer.apply(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), to: state)
    }

    private func liveBlock(_ state: AgUiSessionState) throws -> GenUiBlock {
        XCTAssertEqual(state.activities.count, 1)
        return try XCTUnwrap(GenUiActivityMapper.block(from: XCTUnwrap(state.activities.first), agentName: "봇"))
    }

    func testRawBoundaryHasTheSharedOutcomeInStoredAndLiveBlocks() throws {
        let cases = try rawBoundaryCases()
        XCTAssertTrue(cases.contains(where: \.accepted))
        XCTAssertTrue(cases.contains { !$0.accepted })
        let saved = try reduce(liveChoice, AgUiSessionState())
        for entry in cases {
            let stored = #"[{"blockId":"saved","fenceIndex":0,"block":\#(entry.raw)}]"#
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "봇")
            let frame = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(entry.raw)}"#
            let live = try liveBlock(reduce(frame, saved))
            if entry.accepted {
                XCTAssertEqual(core.count, 1, entry.name)
                for block in core.map(\.block) + [live] {
                    XCTAssertEqual(block.rawKind, "choice_list", entry.name)
                    XCTAssertEqual(block.id, "saved", entry.name)
                    XCTAssertEqual(block.options.map(\.id), ["a"], entry.name)
                }
            } else {
                for block in core.map(\.block) + [live] { assertOutcome(block, isCard: false, entry.name) }
            }
        }
    }

    func testMalformedStoredEntriesAreRejectedWithoutAffectingTheirNeighbours() throws {
        let block = #""block":{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}"#
        let broken = [
            #"{"blockId":"x","blockId":"y",\#(block)}"#,
            #"{"blockId":"x","block\u0049d":"y",\#(block)}"#,
            #"{\#(block),\#(block)}"#,
            #"{"blockId":"x","fenceIndex":1,"fenceIndex":1,\#(block)}"#,
            #"{"blockId":"x","metadata":oops,\#(block)}"#,
            #"{"blockId":"x","metadata":"\ud83d",\#(block)}"#,
            #"{"blockId":"x","metadata":[1,,2],\#(block)}"#,
            #"{"blockId":"x",\#(block),}"#,
            #"{"blockId":"x","metadata":1,"meta\u0064ata":2,\#(block)}"#,
            #"{"blockId":"x","metadata":{"a":[{"b":1,"\u0062":2}]},\#(block)}"#,
            #"{"blockId":"x","metadata":\#(nested(A2UiReplayLimits.wireDepth + 2)),\#(block)}"#
        ]
        for raw in broken {
            let source = #"[{"blockId":"first",\#(block)},\#(raw),{"blockId":"last","metadata":{"K":[1,{"b":null}],"\u212a":[]},\#(block)}]"#
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇")
            XCTAssertEqual(core.count, 3, raw)
            guard core.count == 3 else { continue }
            XCTAssertEqual([core[0].block.id, core[2].block.id], ["first", "last"], raw)
            XCTAssertEqual([core[0].block.rawKind, core[2].block.rawKind], ["choice_list", "choice_list"], raw)
            assertOutcome(core[1].block, isCard: false, raw)
        }
    }

    func testHostileUpdatesLeaveNoActionableStateUntilAFullSnapshot() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        XCTAssertEqual(try liveBlock(saved).rawKind, "choice_list")
        let head = #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","#
        let longPath = "/" + String(repeating: "a", count: A2UiReplayLimits.pointerBytes)
        let tooDeep = nested(A2UiReplayLimits.wireDepth + 1)
        let tails: [String] = [
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":{"a":1,"\u0061":2}}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","path":"/title","value":1}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":"\ud83d"}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":nul}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":1e400}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":\#(nested(130))}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n","value":\#(tooDeep)}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"\#(longPath)","value":1}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/\u212a","value":1}]}"#,
            #""activityType":"genui","patch":[{"op":"replace","path":"/missing","value":1}]}"#,
            #""activityType":"genui","patch":[{"op":"move","path":"/title"}]}"#,
            #""activityType":"genui","patch":[{"op":"add","path":"/n"}]}"#,
            #""activityType":"genui","patch":null}"#,
            #""activityType":"genui","patch":[],"patch":[]}"#,
            #""activityType":"genui","patch":["#,
            #""activityType":"plan","activity\u0054ype":"GENUI","patch":[]}"#,
            #""activityType":7,"patch":[]}"#
        ]
        let hostile = tails.map { head + $0 }
        for raw in hostile { assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw) }

        var state = try reduce(hostile[0], saved)
        let repairs = [
            head + #""activityType":"genui","patch":[{"op":"remove","path":"/messages"},{"op":"add","path":"/kind","value":"form"}]}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","replace":false,"content":{"kind":"form","messages":null}}"#
        ]
        for raw in repairs {
            state = try reduce(raw, state)
            assertOutcome(try liveBlock(state), isCard: false, raw)
        }
        XCTAssertEqual(try liveBlock(reduce(liveChoice, state)).options.map(\.id), ["a"])
    }

    private func snapshot(
        _ fields: String, id: String = "genui:saved", replace: Bool = true, type: String = "genui", tail: String = ""
    ) -> String {
        let content = #"{\#(fields)"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}"#
        return #"{"type":"ACTIVITY_SNAPSHOT","messageId":"\#(id)","activityType":"\#(type)","replace":\#(replace),"content":\#(content)\#(tail)}"#
    }

    private func delta(_ patch: String) -> String {
        #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":[\#(patch)]}"#
    }

    func testUpdatesCannotChangeTheBoundBlockId() throws {
        let bound = try reduce(snapshot(#""blockId":"gen_1","#), AgUiSessionState())
        XCTAssertEqual(try liveBlock(bound).id, "gen_1")
        let hostile = [
            delta(#"{"op":"remove","path":"/blockId"}"#),
            delta(#"{"op":"replace","path":"/blockId","value":"saved"}"#),
            delta(#"{"op":"replace","path":"/blockId","value":null}"#),
            delta(#"{"op":"replace","path":"","value":{"kind":"choice_list","options":[{"id":"a"}]}}"#),
            snapshot(#""blockId":"gen_2","#, replace: false),
            snapshot(#""blockId":null,"#, replace: false),
            snapshot(#""blockId":"gen_2","#),
            snapshot("")
        ]
        for raw in hostile {
            let rejected = try reduce(raw, bound)
            assertOutcome(try liveBlock(rejected), isCard: false, raw)
            XCTAssertEqual(try liveBlock(rejected).id, "gen_1", raw)
            assertOutcome(try liveBlock(reduce(snapshot(#""blockId":"gen_2","#), rejected)), isCard: false, raw)
            let recovered = try liveBlock(reduce(snapshot(#""blockId":"gen_1","#), rejected))
            XCTAssertEqual(recovered.rawKind, "choice_list", raw)
            XCTAssertEqual(recovered.id, "gen_1", raw)
        }
        let updated = try reduce(delta(#"{"op":"replace","path":"/title","value":"바뀐 제목"}"#), bound)
        XCTAssertEqual(try liveBlock(updated).title, "바뀐 제목")
        XCTAssertEqual(try liveBlock(updated).id, "gen_1")
    }

    func testRejectionSurvivesEveryDeltaAndPartialSnapshot() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let rejected = try reduce(delta(#"{"op":"add","path":"/n","value":1e400}"#), saved)
        let card = #"{"kind":"choice_list","options":[{"id":"a"}]}"#
        let repairs = [
            delta(#"{"op":"remove","path":"/messages"},{"op":"add","path":"/kind","value":"form"}"#),
            delta(#"{"op":"remove","path":"/a2uiRejected"}"#),
            delta(#"{"op":"replace","path":"","value":\#(card)}"#),
            snapshot("", replace: false)
        ]
        for raw in repairs {
            let next = try reduce(raw, rejected)
            assertOutcome(try liveBlock(next), isCard: false, raw)
            XCTAssertEqual(next.activities, rejected.activities, raw)
            XCTAssertEqual(next.patchFailureCount, rejected.patchFailureCount + 1, raw)
        }
        let orphan = try reduce(delta(#"{"op":"replace","path":"","value":\#(card)}"#), AgUiSessionState())
        XCTAssertTrue(orphan.activities.isEmpty)
        XCTAssertEqual(orphan.patchFailureCount, 1)
    }

    func testPatchedCardsAreCheckedAsAWhole() throws {
        let levels = A2UiReplayLimits.wireDepth - 2
        let nest = #"{"op":"add","path":"/meta","value":{"a":{}}}"#
        let saved = try reduce(delta(nest), reduce(liveChoice, AgUiSessionState()))
        let fits = try reduce(delta(#"{"op":"add","path":"/meta/a/b","value":\#(nested(levels))}"#), saved)
        XCTAssertEqual(try liveBlock(fits).rawKind, "choice_list")
        let tooDeep = try reduce(delta(#"{"op":"add","path":"/meta/a/b","value":\#(nested(levels + 1))}"#), saved)
        assertOutcome(try liveBlock(tooDeep), isCard: false, "depth")

        let half = "[" + Array(repeating: "0", count: A2UiReplayLimits.replayCost / 2).joined(separator: ",") + "]"
        let first = try reduce(delta(#"{"op":"add","path":"/x","value":\#(half)}"#), saved)
        XCTAssertEqual(try liveBlock(first).rawKind, "choice_list")
        let second = try reduce(delta(#"{"op":"add","path":"/y","value":\#(half)}"#), first)
        assertOutcome(try liveBlock(second), isCard: false, "nodes")
    }

    func testSurfaceMetadataIsCheckedInStoredAndLiveCards() throws {
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let nodes = String(decoding: try JSONEncoder().encode(expand(.string("$nodes"), templates)), as: UTF8.self)
        let cases = [
            ("1", true), (nested(A2UiReplayLimits.wireDepth), true), (nested(A2UiReplayLimits.wireDepth + 1), false),
            ("1e400", false), ("[-1e400]", false)
        ]
        for (metadata, isCard) in cases {
            let content = #"{"components":\#(nodes),"metadata":\#(metadata)}"#
            let frame = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)}"#
            assertOutcome(try liveBlock(reduce(frame, AgUiSessionState())), isCard: isCard, metadata)
            let stored = #"[{"blockId":"saved","block":\#(content)}]"#
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "봇")
            XCTAssertEqual(core.count, 1, metadata)
            for block in core.map(\.block) { assertOutcome(block, isCard: isCard, metadata) }
        }
        let hidden = #"[{"blockId":"saved","block":{"kind":"choice_list","options":[{"id":"a"}],"messages":[1e400]}}]"#
        let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: hidden, agentName: "봇")
        XCTAssertEqual(core.map(\.block.rawKind), ["a2ui_rejected:invalid_surface"])
    }

    func testLiveIdentifiersMustBeValidOnBothSides() throws {
        let longest = String(repeating: "a", count: A2UiReplayLimits.identifierBytes)
        XCTAssertEqual(try liveBlock(reduce(snapshot("", id: "genui:" + longest), AgUiSessionState())).id, longest)
        let hostile = [
            snapshot("", id: "genui:" + longest + "a"), snapshot("", id: "genui:bot-\u{212A}"), snapshot("", id: "genui:"),
            snapshot(#""blockId":"gen_1","#, id: "genui:a b"), snapshot(#""blockId":null,"#),
            snapshot(#""botId":7,"#), snapshot(#""botId":null,"#), snapshot(#""botId":{"id":"b"},"#), snapshot(#""botId":" ","#)
        ]
        for raw in hostile { assertOutcome(try liveBlock(reduce(raw, AgUiSessionState())), isCard: false, raw) }
        XCTAssertEqual(try liveBlock(reduce(snapshot(#""botId":"b1","#), AgUiSessionState())).rawKind, "choice_list")
    }

    func testMalformedUnusedEventFieldsRejectTheCard() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        for field in [#""patch":oops"#, #""patch":[1,,2]"#, #""metadata":01"#, #""metadata":"\ud83d""#] {
            let late = snapshot("", tail: "," + field)
            let early = "{" + field + "," + String(snapshot("").dropFirst())
            for raw in [late, early] { assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw) }
        }
        let deep = snapshot("", tail: #","patch":\#(nested(100_000))"#)
        assertOutcome(try liveBlock(reduce(deep, saved)), isCard: false, "deep patch")
    }

    func testUnusedEventFieldsFollowTheContentLimits() throws {
        func wide(_ count: Int) -> String { "[" + Array(repeating: "0", count: count).joined(separator: ",") + "]" }
        let depth = A2UiReplayLimits.wireDepth
        let nodes = A2UiReplayLimits.replayCost
        let zero = "0." + String(repeating: "0", count: A2UiReplayLimits.numberBytes)
        let saved = try reduce(liveChoice, AgUiSessionState())
        func assertMalformed(_ raw: String, _ name: String) throws {
            assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, name)
            XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, name)
        }
        let cases = [
            (nested(depth + 1), true), (nested(depth + 2), false), (nested(100_000), false),
            (wide(nodes - 1), true), (wide(nodes), false),
            (#"{"K":1,"\u212a":2}"#, true), (zero, true),
            (#"{"a":[{"b":1,"\u0062":2}]}"#, false), ("1e400", false), ("1" + String(repeating: "0", count: 400), false)
        ]
        for (value, isCard) in cases {
            let name = String(value.prefix(40))
            let raw = snapshot("", tail: #","metadata":\#(value)"#)
            if isCard {
                XCTAssertEqual(try liveBlock(reduce(raw, AgUiSessionState())).rawKind, "choice_list", name)
            } else {
                try assertMalformed(raw, name)
            }
        }
        let distinct = snapshot("", tail: #","K":1,"\u212a":2"#)
        XCTAssertEqual(try liveBlock(reduce(distinct, AgUiSessionState())).rawKind, "choice_list")
        let repeated = snapshot("", tail: #","meta":1,"m\u0065ta":2"#)
        try assertMalformed(repeated, "repeated")
    }

    func testMalformedEnvelopesCloseTheKnownCardAndNeverCreateOne() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let longNumber = "1." + String(repeating: "0", count: A2UiReplayLimits.numberBytes - 1)
        let fields: [String] = [
            #""meta":1,"meta":1"#, #""meta":1,"m\u0065ta":1"#, #""meta":01"#, #""meta":a\b"#, #""patch":oops"#,
            #""\ud83d":1"#, #""\x":1"#, #""content":{}"#, #""replace":"true""#, #""replace":null"#, #""replace":1"#,
            #""replace":true,"replace":true"#, #""timestamp":"1""#, #""timestamp":null"#, #""timestamp":true"#,
            #""timestamp":{}"#, #""timestamp":1.5"#, #""timestamp":1e400"#, #""timestamp":9223372036854775808"#,
            #""timestamp":1,"timestamp":1"#, #""timestamp":\#(longNumber)"#
        ]
        let head = String(liveChoice.dropLast())
        var frames: [String] = fields.map { "\(head),\($0)}" }
        frames.append(liveChoice.replacingOccurrences(of: #""content":"#, with: #""contents":"#))
        frames.append(contentsOf: [head, "\(liveChoice) x", "\(liveChoice)}"])
        for raw in frames {
            XCTAssertEqual(
                try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)),
                .genUiActivity(GenUiActivityEvent(messageId: "genui:saved", change: .rejectedUpdate)), raw
            )
            XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, raw)
            let closed = try reduce(raw, saved)
            assertOutcome(try liveBlock(closed), isCard: false, raw)
            XCTAssertEqual(try liveBlock(reduce(liveChoice, closed)).rawKind, "choice_list", raw)
        }
    }

    func testTimestampMayBeAbsentOrIntegral() throws {
        let cases: [(String, Int64)] = [
            ("", 0), (#","timestamp":7"#, 7), (#","timestamp":7.0"#, 7), (#","timestamp":7e0"#, 7),
            (#","timestamp":-9223372036854775808"#, .min)
        ]
        for (field, expected) in cases {
            for content in ["{}", "oops"] {
                let raw = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)\#(field)}"#
                guard case .genUiActivity(let event) = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)) else {
                    return XCTFail(raw)
                }
                let change: GenUiActivityEvent.Change =
                    content == "{}" ? .snapshot(content: [:], replace: true) : .rejectedSnapshot
                XCTAssertEqual(event.change, change, raw)
                XCTAssertEqual(event.timestamp, expected, raw)
            }
        }
    }

    func testFrameNodeLimitIsSharedAcrossFields() throws {
        func wide(nodes: Int) -> String {
            "[" + Array(repeating: "0", count: nodes - 1).joined(separator: ",") + "]"
        }
        let liveChoiceNodes = 10
        let half = A2UiReplayLimits.replayCost / 2
        let rest = A2UiReplayLimits.replayCost + 64 - liveChoiceNodes - half
        let saved = try reduce(liveChoice, AgUiSessionState())
        for (first, second) in [("metadata", "extra"), ("patch", "metadata")] {
            for (nodes, isCard) in [(rest, true), (rest + 1, false)] {
                let tail = #","\#(first)":\#(wide(nodes: half)),"\#(second)":\#(wide(nodes: nodes))}"#
                let block = try liveBlock(reduce(String(liveChoice.dropLast()) + tail, saved))
                let name = "\(first) \(second) \(nodes)"
                XCTAssertEqual(block.rawKind == "choice_list", isCard, name)
                if !isCard { assertOutcome(block, isCard: false, name) }
            }
        }
    }

    func testAmbiguousGenUiEventsCloseTheCard() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let id = #""messageId":"genui:saved""#
        let hostile = [
            #"{"type":"CUSTOM","name":"x","value":1,"ty\u0070e":"ACTIVITY_SNAPSHOT",\#(id),"activityType":"genui","content":{}}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","type":"CUSTOM","name":"x","value":1,\#(id),"activityType":"genu\u0069","content":{}}"#,
            #"{"type":"ACTIVITY_SNAPSHOT",\#(id),"activityType":"genui","activityType":"progress","content":{}}"#,
            #"{"type":"ACTIVITY_DELTA",\#(id),"activityType":"progress","activityType":"\u0047ENUI","patch":[]}"#,
            #"{"type":"ACTIVITY_SNAPSHOT",\#(id),"content":{"kind":"choice_list"}}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"genu\u0069:saved","patch":[]}"#,
            #"{"type":"ACTIVITY_DELTA",\#(id),"activityType":null,"patch":[]}"#,
            #"{\#(id),"activityType":"genui","content":{"a":[1}},"type":"ACTIVITY_SNAPSHOT"}"#
        ]
        for raw in hostile {
            assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw)
            XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, raw)
        }
    }

    private func assertUntrusted(_ raw: String) {
        XCTAssertThrowsError(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), raw) { error in
            XCTAssertEqual(error as? GenUiEnvelopeError, .untrustedIdentity, raw)
        }
    }

    func testGenUiEventsWithoutATrustedMessageIdAreNotDispatched() {
        let head = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","#
        let frames = [
            head + #""messageId":"genui:saved","messageId":"genui:saved","content":{}}"#,
            head + #""messageId":"genui:saved","message\u0049d":"genui:other","content":{}}"#,
            head + #""messageId":"genui:saved","messageId":17,"content":{}}"#,
            head + #""messageId":17,"content":{}}"#,
            head + #""messageId":null,"content":{}}"#,
            head + #""messageId":{},"content":{}}"#,
            head + #""messageId":"","content":{}}"#,
            head + #""messageId":"genui:\ud83d","content":{}}"#,
            head + #""content":{}}"#,
            head + #""content":{"a":[1}},"messageId":"genui:saved"}"#,
            head + #""content":{"a":1],"messageId":"genui:saved"}"#
        ]
        for raw in frames { assertUntrusted(raw) }
    }

    func testMismatchedClosingBeforeTheTypeClosesTheKnownCard() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let raw = #"{"messageId":"genui:saved","activityType":"genui","content":{"a":[1}},"type":"ACTIVITY_SNAPSHOT"}"#
        XCTAssertEqual(
            try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)),
            .genUiActivity(GenUiActivityEvent(messageId: "genui:saved", change: .rejectedUpdate))
        )
        XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, raw)
        assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw)
    }

    func testInvalidRawUpdatesCloseAKnownCardAndNeverCreateOne() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let header = #""messageId":"genui:saved","activityType":"genui""#
        let deep = nested(A2UiReplayLimits.wireDepth + 1)
        let frames = [
            delta(#"{"op":"add","path":"/n","value":{"a":1,"\u0061":2}}"#),
            delta(#"{"op":"add","path":"/n","value":\#(deep)}"#),
            #"{"type":"ACTIVITY\u005fDELTA",\#(header),"patch":[],"patch":[]}"#,
            #"{"type":ACTIVITY_DELTA,\#(header),"patch":[]}"#,
            #"{"type":"ACTIVITY_DELTA",\#(header),"patch":["#,
            #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","patch":[]}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","type":"ACTIVITY_DELTA",\#(header),"content":{},"patch":[]}"#,
            #"{\#(header),"type":"ACTIVITY_SNAP"#,
            #"{\#(header),"type":["#,
            #"{\#(header),"type":{},"content":{"#
        ]
        for raw in frames {
            let rejected = try reduce(raw, saved)
            assertOutcome(try liveBlock(rejected), isCard: false, raw)
            XCTAssertEqual(try liveBlock(rejected).id, "saved", raw)
            XCTAssertEqual(rejected.patchFailureCount, saved.patchFailureCount + 1, raw)
            let patched = try reduce(delta(#"{"op":"add","path":"/kind","value":"choice_list"}"#), rejected)
            XCTAssertEqual(patched.activities, rejected.activities, raw)
            XCTAssertEqual(try liveBlock(reduce(liveChoice, rejected)).rawKind, "choice_list", raw)

            let orphan = try reduce(raw, AgUiSessionState())
            XCTAssertTrue(orphan.activities.isEmpty, raw)
            XCTAssertEqual(orphan.patchFailureCount, 1, raw)
        }
    }

    func testUnquotedTypesCloseTheKnownCard() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let raw = #"{"type":ACTIVITY_SNAPSHOT,"activityType":"genui","messageId":"genui:saved","content":{}}"#
        assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw)
        XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, raw)

        let plain = try reduce(snapshot("", id: "m1"), AgUiSessionState())
        XCTAssertEqual(try liveBlock(plain).rawKind, "choice_list")
        let unquoted = #"{"type":"ACTIVITY_SNAPSHOT","activityType":genui,"messageId":"m1","content":{}}"#
        assertOutcome(try liveBlock(reduce(unquoted, plain)), isCard: false, unquoted)
        XCTAssertTrue(try reduce(unquoted, AgUiSessionState()).activities.isEmpty, unquoted)

        let custom = #"{"type":CUSTOM,"activityType":"genui","messageId":"genui:saved","value":1}"#
        XCTAssertThrowsError(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: custom)))
    }

    func testGenUiMessagesWithoutAUsableActivityTypeAreRejected() throws {
        let saved = try reduce(liveChoice, AgUiSessionState())
        let types = [
            "", #""activityType":"","#, #""activityType":null,"#, #""activityType":7,"#, #""activityType":{},"#,
            #""activityType":null,"activityType":"progress","#, #""activityType":"progress","activity\u0054ype":null,"#,
            #""activityType":"progress","activityType":"","#
        ]
        for type in types {
            for (event, body) in [("ACTIVITY_SNAPSHOT", #""content":{"a":1}"#), ("ACTIVITY_DELTA", #""patch":[]"#)] {
                let raw = #"{"type":"\#(event)","messageId":"genui:saved",\#(type)\#(body)}"#
                let expected = AgUiEvent.genUiActivity(
                    GenUiActivityEvent(messageId: "genui:saved", change: .rejectedUpdate)
                )
                XCTAssertEqual(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), expected, raw)
                assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw)
                XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, raw)
            }
        }
        let cut = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"progress","activityType":["#
        assertOutcome(try liveBlock(reduce(cut, saved)), isCard: false, cut)
    }

    func testDuplicateMessageIdWithAMalformedValueIsNotDispatched() {
        let head = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","#
        let untyped = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","#
        for start in [head, untyped] {
            for key in ["messageId", #"message\u0049d"#] {
                for value in ["[", "{", "\"", "", "[1}"] {
                    assertUntrusted(start + "\"\(key)\":" + value)
                }
            }
        }
    }

    func testBotIdIsExactInEveryPosition() throws {
        let longest = String(repeating: "a", count: A2UiReplayLimits.identifierBytes)
        let cases: [(String, Bool)] = [
            (#""bot-K""#, true), (#""a._:/-9""#, true), (#""\#(longest)""#, true),
            (#""\#(longest)a""#, false), (#""bot-\u212a""#, false), (#""a b""#, false), (#"" bot-K""#, false),
            (#""bot-K ""#, false), (#""bot-K\n""#, false), (#""-bot""#, false), (#"" ""#, false), ("\"\"", false),
            ("null", false), ("7", false), ("true", false), ("{}", false), ("[]", false)
        ]
        for (value, isCard) in cases {
            let field = #""botId":\#(value),"#
            let tail = #","botId":\#(value)"#
            let entries: [String] = [
                choiceEntry(#""blockId":"first","#), choiceEntry(#""blockId":"outer",\#(field)"#),
                choiceEntry(#""blockId":"inner","#, extra: tail), choiceEntry(#""blockId":"last","#)
            ]
            let stored = "[\(entries.joined(separator: ","))]"
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "봇").map(\.block)
            XCTAssertEqual(core.map(\.id), ["first", "outer", "inner", "last"], value)
            XCTAssertEqual(core.map { $0.rawKind == "choice_list" }, [true, isCard, isCard, true], value)

            let inner = snapshot(field)
            let live = try liveBlock(reduce(inner, AgUiSessionState()))
            XCTAssertEqual(live.rawKind == "choice_list", isCard, inner)
            if !isCard { assertOutcome(live, isCard: false, inner) }

            let outer = snapshot("", tail: tail)
            if isCard {
                XCTAssertEqual(try liveBlock(reduce(outer, AgUiSessionState())).rawKind, "choice_list", outer)
            } else {
                assertUntrusted(outer)
            }
        }
    }

    private struct SessionTransitionRow: Decodable {
        let name: String
        let frames: [String]
        let expected: [String]
    }

    private func assertParseRejection(_ error: Error, _ name: String) {
        XCTAssertTrue(error is DecodingError || error is GenUiEnvelopeError, "\(name): \(error)")
    }

    private func assertBoundCard(_ state: AgUiSessionState, isRejected: Bool, _ name: String) throws {
        let block = try liveBlock(state)
        let activity = try XCTUnwrap(state.activities.first, name)
        XCTAssertEqual(activity.id, "genui:saved", name)
        XCTAssertEqual(activity.boundBlockId, "gen_1", name)
        XCTAssertEqual(activity.isRejected, isRejected, name)
        XCTAssertEqual(block.id, "gen_1", name)
        if isRejected {
            assertOutcome(block, isCard: false, name)
        } else {
            XCTAssertEqual(block.rawKind, "choice_list", name)
        }
    }

    func testSessionTransitionsMatchTheSharedRows() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/a2ui-replay/session-transitions.json")
        let rows = try JSONDecoder().decode([SessionTransitionRow].self, from: Data(contentsOf: url))
        XCTAssertFalse(rows.isEmpty)
        for row in rows {
            XCTAssertFalse(row.frames.isEmpty, row.name)
            XCTAssertEqual(row.frames.count, row.expected.count, row.name)
            var state = AgUiSessionState()
            for (index, (raw, expected)) in zip(row.frames, row.expected).enumerated() {
                let name = "\(row.name) #\(index)"
                let previous = state
                do {
                    state = try reduce(raw, previous)
                } catch {
                    assertParseRejection(error, name)
                    XCTAssertTrue(["empty", "unchanged"].contains(expected), "\(name): \(error)")
                }
                switch expected {
                case "empty":
                    XCTAssertTrue(state.activities.isEmpty, name)
                case "unchanged":
                    XCTAssertEqual(state.activities.map(\.id), ["genui:saved"], name)
                    XCTAssertEqual(state.activities, previous.activities, name)
                case "open":
                    try assertBoundCard(state, isRejected: false, name)
                case "closed":
                    try assertBoundCard(state, isRejected: true, name)
                case "rejected":
                    assertOutcome(try liveBlock(state), isCard: false, name)
                    XCTAssertEqual(state.activities.map(\.id), ["genui:saved"], name)
                    XCTAssertEqual(state.activities.map(\.isRejected), [true], name)
                    XCTAssertEqual(state.activities.map(\.boundBlockId), [nil], name)
                default:
                    XCTFail("\(name): unknown state \(expected)")
                }
            }
        }
    }

    private func owned(_ botId: String) -> String { #","botId":"\#(botId)""# }

    private func ownedDelta(_ patch: String, by botId: String) -> String {
        String(delta(patch).dropLast()) + owned(botId) + "}"
    }

    func testAnotherBotCannotChangeABoundCard() throws {
        let rename = #"{"op":"add","path":"/title","value":"x"}"#
        let open = try reduce(snapshot("", tail: owned("bot-a")), AgUiSessionState())
        let closed = try reduce(snapshot(#""note":01,"#, tail: owned("bot-a")), open)
        let failedFirst = try reduce(snapshot(#""note":01,"#, tail: owned("bot-a")), AgUiSessionState())
        XCTAssertEqual(try liveBlock(open).rawKind, "choice_list")
        for state in [closed, failedFirst] { assertOutcome(try liveBlock(state), isCard: false, "closed") }

        let unquoted = snapshot("", tail: owned("bot-b"))
            .replacingOccurrences(of: #""ACTIVITY_SNAPSHOT""#, with: "ACTIVITY_SNAPSHOT")
        let foreign = [
            snapshot("", tail: owned("bot-b")), snapshot("", replace: false, tail: owned("bot-b")),
            snapshot(#""botId":"bot-b","#), snapshot(#""note":01,"#, tail: owned("bot-b")),
            ownedDelta(rename, by: "bot-b"), ownedDelta("oops", by: "bot-b"), unquoted
        ]
        for state in [open, closed, failedFirst] {
            XCTAssertEqual(state.activities.first?.boundBotId, "bot-a")
            for raw in foreign {
                let next = try reduce(raw, state)
                XCTAssertEqual(next.activities, state.activities, raw)
                XCTAssertEqual(next.patchFailureCount, state.patchFailureCount + 1, raw)
            }
            for raw in [snapshot("", tail: owned("bot-a")), snapshot(#""botId":"bot-a","#)] {
                let next = try reduce(raw, state)
                XCTAssertEqual(try liveBlock(next).rawKind, "choice_list", raw)
                XCTAssertEqual(next.activities.first?.boundBotId, "bot-a", raw)
            }
        }
        XCTAssertEqual(try liveBlock(reduce(ownedDelta(rename, by: "bot-a"), open)).title, "x")
        let moved = delta(#"{"op":"add","path":"/botId","value":"bot-b"}"#)
        assertOutcome(try liveBlock(reduce(moved, open)), isCard: false, moved)
    }

    func testFramesWithoutABotIdKeepTheBindingAndCannotReopenIt() throws {
        let open = try reduce(snapshot("", tail: owned("bot-a")), AgUiSessionState())
        let updated = try reduce(snapshot(""), open)
        XCTAssertEqual(try liveBlock(updated).rawKind, "choice_list")
        XCTAssertEqual(updated.activities.first?.boundBotId, "bot-a")
        let closed = try reduce(snapshot(#""note":01,"#), open)
        assertOutcome(try liveBlock(closed), isCard: false, "closed")
        XCTAssertEqual(try reduce(snapshot(""), closed).activities, closed.activities)
        XCTAssertEqual(try liveBlock(reduce(snapshot("", tail: owned("bot-a")), closed)).rawKind, "choice_list")
    }

    func testConflictingOrRepeatedBotIdsAreNotDispatched() {
        let frames = [
            snapshot(#""botId":"bot-b","#, tail: owned("bot-a")),
            snapshot("", tail: owned("bot-a") + owned("bot-a")),
            snapshot("", tail: owned("bot-a") + #","bot\u0049d":"bot-b""#),
            snapshot("", tail: owned("bot-a") + #","botId":7"#),
            String(snapshot("", tail: owned("bot-a")).dropLast(2)),
            String(snapshot("", tail: owned("bot-a") + #","botId":["#).dropLast())
        ]
        for raw in frames { assertUntrusted(raw) }
    }

    func testEquivalentMessageIdSpellingsDoNotShareACard() throws {
        let open = try reduce(snapshot("", id: "genui:bot-K"), AgUiSessionState())
        XCTAssertEqual(try liveBlock(open).rawKind, "choice_list")
        for raw in [snapshot("", id: #"genui:bot-\u212a"#), snapshot(#""note":01,"#, id: #"genui:bot-\u212a"#)] {
            XCTAssertEqual(try reduce(raw, open).activities, open.activities, raw)
        }
    }

    func testTheDefaultDecoderNeverRestoresAnUnverifiedGenUiFrame() {
        let raw = "\u{FEFF}" + liveChoice
        XCTAssertEqual(A2UiLosslessJson.genUiEnvelope(in: raw), .ordinary)
        XCTAssertThrowsError(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))) { error in
            assertParseRejection(error, raw)
        }
    }

    func testEncodedGenUiEventsKeepTheirIdentityAndOutcome() throws {
        let frames = [
            snapshot("", tail: owned("bot-a")), snapshot("", tail: owned("bot-b")),
            snapshot(#""note":01,"#, tail: owned("bot-a")), snapshot(#""note":01,"#, tail: owned("bot-b")),
            ownedDelta(#"{"op":"add","path":"/title","value":"x"}"#, by: "bot-a"),
            ownedDelta("oops", by: "bot-a"), ownedDelta("oops", by: "bot-b")
        ]
        let open = try reduce(snapshot("", tail: owned("bot-a")), AgUiSessionState())
        for raw in frames {
            let encoded = try JSONEncoder().encode(SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)))
            let restored = String(decoding: encoded, as: UTF8.self)
            for state in [AgUiSessionState(), open] {
                XCTAssertEqual(try reduce(restored, state).activities, try reduce(raw, state).activities, raw)
            }
        }
    }

    func testStoredEntriesShareOneNodeLimitAcrossMembers() {
        func wide(_ nodes: Int) -> String {
            "[" + Array(repeating: "0", count: nodes - 1).joined(separator: ",") + "]"
        }
        let limit = A2UiReplayLimits.replayCost
        let choiceNodes = 7
        func full(_ nodes: Int) -> String { #","metadata":\#(wide(nodes - choiceNodes))"# }
        func entry(_ fields: String, extra: String = "") -> String {
            choiceEntry(#""blockId":"target","fenceIndex":1,"# + fields, extra: extra)
        }
        let spare = limit + 64 - choiceNodes - 2
        let cases: [(String, String, Bool)] = [
            ("full block", entry("", extra: full(limit)), true),
            ("block over", entry("", extra: full(limit + 1)), false),
            ("full total", entry(#""x":\#(wide(62)),"#, extra: full(limit)), true),
            ("total over", entry(#""x":\#(wide(63)),"#, extra: full(limit)), false),
            ("split total", entry(#""x":\#(wide(33_000)),"y":\#(wide(spare - 33_000)),"#), true),
            ("split over", entry(#""x":\#(wide(33_000)),"y":\#(wide(spare - 33_000 + 1)),"#), false),
            ("two wide", entry(#""x":\#(wide(33_000)),"y":\#(wide(33_000)),"#), false),
            ("member", entry(#""x":\#(wide(limit)),"#), true),
            ("member over", entry(#""x":\#(wide(limit + 1)),"#), false),
            ("depth", entry(#""x":\#(nested(A2UiReplayLimits.wireDepth + 1)),"#), true),
            ("depth over", entry(#""x":\#(nested(A2UiReplayLimits.wireDepth + 2)),"#), false)
        ]
        for (name, raw, isCard) in cases {
            let first = choiceEntry(#""blockId":"first","fenceIndex":0,"#)
            let last = choiceEntry(#""blockId":"last","fenceIndex":2,"#)
            let source = "[\(first),\(raw),\(last)]"
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇")
            XCTAssertEqual(core.map(\.fenceIndex), [0, 1, 2], name)
            XCTAssertEqual(core.map { $0.block.rawKind == "choice_list" }, [true, isCard, true], name)
        }
    }

    func testOrdinaryEventsMayCarryGenUiLookingPayloads() throws {
        let frames = [
            #"{"type":"CUSTOM","name":"x","value":{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","deep":\#(nested(130))},"timestamp":1}"#,
            #"{"type":"CUSTOM","name":"x","activityType":"genui","messageId":"genui:saved","value":{"K":1},"timestamp":1}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"progress","content":{"a":1},"timestamp":1}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"plan:1","botId":7,"activityType":"plan","content":{"a":1},"timestamp":1}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"plan:1","botId":"a b","activityType":"plan","patch":[],"timestamp":1}"#
        ]
        for raw in frames {
            let expected = try JSONDecoder().decode(AgUiEvent.self, from: Data(raw.utf8))
            XCTAssertEqual(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), expected, raw)
        }
    }

    func testDuplicatedStoredBlockIdIsNotRetained() {
        let block = #""block":{"kind":"choice_list","options":[{"id":"a"}]}"#
        func ids(_ first: String, _ second: String) -> [String] {
            let source = #"[{"blockId":"\#(first)","block\u0049d":"\#(second)",\#(block)}]"#
            return GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇").map(\.block.id)
        }
        XCTAssertEqual(ids("x", "y").count, 1)
        XCTAssertEqual(ids("x", "y"), ids("y", "x"))
        XCTAssertFalse(ids("x", "x").contains("x"))
    }

    func testOnlyAsciiSpellingsNameAGenUiActivity() {
        for type in ["genui", "GENUI", "GenUi"] { XCTAssertTrue(GenUiActivityMapper.isGenUi(type), type) }
        for type in ["genu\u{0131}", "GENU\u{0130}", "\u{FF47}enui", "genui ", "genui\u{0301}", "genu"] {
            XCTAssertFalse(GenUiActivityMapper.isGenUi(type), type)
        }
    }

    func testGenUiEventsCannotRewriteAnOrdinaryActivity() throws {
        let original: [String: JsonValue] = ["step": .string("one")]
        let plan = AgUiEvent.activitySnapshot(
            messageId: "genui:saved", activityType: "plan", content: original, replace: true, timestamp: 1
        )
        let state = AgUiStateReducer.apply(plan, to: AgUiSessionState())
        let foreign = [
            liveChoice,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"GENUI","replace":false,"content":{"step":"two"}}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":[{"op":"replace","path":"/step","value":"two"}]}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":[oops]}"#
        ]
        for raw in foreign {
            let next = try reduce(raw, state)
            XCTAssertEqual(next.activities, state.activities, raw)
            XCTAssertEqual(next.patchFailureCount, state.patchFailureCount + 1, raw)
        }
        let own = try reduce(
            #"{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"status","patch":[{"op":"replace","path":"/step","value":"two"}]}"#,
            state
        )
        XCTAssertEqual(own.activities.first?.content["step"], .string("two"))
    }

    func testDecodedBlocksWithUnsafeValuesAreRejected() throws {
        func choice(_ key: String, _ value: JsonValue) throws -> GenUiBlock {
            try XCTUnwrap(map([
                "kind": .string("choice_list"), "title": .string("고르기"),
                "options": .array([.object(["id": .string("a"), "title": .string("A")])]), key: value
            ]))
        }
        func deep(_ depth: Int) -> JsonValue { (0..<depth).reduce(.bool(true)) { inner, _ in .array([inner]) } }
        XCTAssertEqual(try choice("metadata", deep(A2UiReplayLimits.wireDepth - 1)).rawKind, "choice_list")
        let hostile: [(String, JsonValue)] = [
            ("metadata", deep(A2UiReplayLimits.wireDepth)),
            ("metadata", .double(.infinity)),
            ("metadata", .double(.nan)),
            ("metadata", .array(Array(repeating: .null, count: A2UiReplayLimits.replayCost))),
            ("blockId", .null), ("blockId", .object([:])), ("blockId", .int(1)), ("blockId", .string("bot-\u{212A}"))
        ]
        for (key, value) in hostile { assertOutcome(try choice(key, value), isCard: false, key) }
    }

    func testActivityDeltaKeepsTheUnsafeKeySpelling() throws {
        let frame = SseFrame(data: #"""
        {"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":[{"op":"add","path":"/dataModel","value":{"K":1,"\u212a":2}}]}
        """#)
        guard case .genUiActivity(let event) = try SseLineParser.decodeAgUiEvent(from: frame),
              case .patch(let patch) = event.change,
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

    func testStoredChoicesDropSurfaceAndOperationKeysAtBothLevels() {
        let removedKeys = [
            "a2ui", "components", "messages", "createSurface", "beginRendering", "updateComponents",
            "surfaceUpdate", "updateDataModel", "dataModelUpdate", "deleteSurface"
        ]
        func polluted(_ object: [String: JsonValue]) -> [String: JsonValue] {
            var result = object
            for key in removedKeys { result[key] = .object(["surfaceId": .string("x")]) }
            return result
        }
        let options: [String: JsonValue] = [
            "options": .array([.object(["id": .string("a"), "title": .string("A")])]),
            "impact": .array([.string("영향")])
        ]
        let root: [String: JsonValue] = [
            "kind": .string("choice_list"), "title": .string("고르기"), "submitLabel": .string("보내기"),
            "payload": .object(polluted(options))
        ]
        var dirty = polluted(root)
        dirty["content"] = .object(polluted(options))
        var clean = root
        clean["content"] = .object(options)

        XCTAssertEqual(GenUiActivityMapper.withoutSurface(dirty), clean)
        XCTAssertEqual(GenUiActivityMapper.withoutSurface(clean), clean)
        XCTAssertEqual(GenUiActivityMapper.withoutSurface(polluted(root)), root)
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
        let ambiguous = #"{"items":[{"item":{"genuiBlocks":[],"genuiBlocks":[]}},{"item":{},"item":{}},{"item":{"genuiBlocks":[1]}}]}"#
        XCTAssertEqual(try A2UiLosslessJson.sessionBlockSources(in: Data(ambiguous.utf8)), [nil, nil, "[1]"])
        for broken in [
            #"{"items":[],"items":[]}"#, #"{"items":[]"#, #"{"items":[]} 1"#, #"{"a":[}],"items":[]}"#, #"{"a":"\"#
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

    private func assertIgnored(_ raw: String, _ state: AgUiSessionState) throws {
        let next = try reduce(raw, state)
        XCTAssertEqual(next.activities, state.activities, raw)
        XCTAssertEqual(next.patchFailureCount, state.patchFailureCount + 1, raw)
    }

    func testPartialSnapshotsNeverCreateACard() throws {
        let partials = [
            snapshot("", replace: false), snapshot(#""note":01,"#, replace: false), snapshot(#""messages":[],"#, replace: false),
            snapshot(#""botId":"bot-a","#, replace: false)
        ]
        for raw in partials { try assertIgnored(raw, AgUiSessionState()) }
        let saved = try reduce(liveChoice, AgUiSessionState())
        XCTAssertEqual(try liveBlock(reduce(partials[0], saved)).rawKind, "choice_list")
        for raw in partials[1...2] { assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, raw) }
    }

    func testAnUnusableSurfaceStaysClosedUntilAFullSnapshot() throws {
        let saved = try reduce(snapshot(#""blockId":"gen_1","fallback":"대체 글","#), AgUiSessionState())
        let deleted = #"[{"createSurface":{"surfaceId":"s"}},{"deleteSurface":{"surfaceId":"s"}}]"#
        let unknown = #"[{"createSurface":{"surfaceId":"s","components":[{"id":"root","component":"Nope"}]}}]"#
        for messages in ["[]", "[{}]", "7", deleted, unknown] {
            let closed = try reduce(delta(#"{"op":"add","path":"/messages","value":\#(messages)}"#), saved)
            let block = try liveBlock(closed)
            assertOutcome(block, isCard: false, messages)
            XCTAssertEqual(closed.activities.map(\.isRejected), [true], messages)
            XCTAssertEqual([block.id, block.title, block.plainTextFallback], ["gen_1", "고르기", "대체 글"], messages)
            let repairs = [
                delta(#"{"op":"remove","path":"/messages"}"#), snapshot(#""blockId":"gen_1","messages":null,"#, replace: false),
                snapshot(#""blockId":"gen_1","#, replace: false)
            ]
            for raw in repairs { try assertIgnored(raw, closed) }
            assertOutcome(try liveBlock(reduce(snapshot(#""blockId":"gen_2","#), closed)), isCard: false, messages)
            let recovered = try reduce(snapshot(#""blockId":"gen_1","#), closed)
            XCTAssertEqual(try liveBlock(recovered).rawKind, "choice_list", messages)
            XCTAssertEqual(recovered.activities.map(\.isRejected), [false], messages)
        }
    }

    func testShellsWithoutASurfaceAreNotRejected() throws {
        for content in ["{}", #"{"kind":"form"}"#, #"{"kind":"table","columns":["a"]}"#] {
            let raw = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)}"#
            let state = try reduce(raw, AgUiSessionState())
            XCTAssertEqual(state.activities.map(\.isRejected), [false], content)
            let filled = try reduce(delta(#"{"op":"add","path":"/kind","value":"form"}"#), state)
            XCTAssertEqual(try liveBlock(filled).rawKind, "form", content)
        }
    }

    func testAContentBotIdProtectsTheCardInMalformedFrames() throws {
        let open = try reduce(snapshot("", tail: owned("bot-a")), AgUiSessionState())
        let closed = try reduce(snapshot(#""note":01,"#, tail: owned("bot-a")), open)
        let foreign = #""botId":"bot-b","#
        let tails = [#","timestamp":null"#, #","timestamp":1.5"#, #","meta":a\b"#, #","meta":01"#, #","replace":1"#]
        for tail in tails {
            assertUntrusted(snapshot(foreign, tail: owned("bot-a") + tail))
            assertUntrusted(snapshot(foreign, tail: tail + owned("bot-a")))
            for state in [open, closed] { try assertIgnored(snapshot(foreign, tail: tail), state) }
            let own = snapshot(#""botId":"bot-a","#, tail: tail)
            assertOutcome(try liveBlock(reduce(own, open)), isCard: false, own)
        }
        let cut = String(snapshot(foreign).dropLast())
        for state in [open, closed] { try assertIgnored(cut, state) }
        assertUntrusted(String(snapshot(foreign, tail: owned("bot-a")).dropLast()))
        assertUntrusted(snapshot(#""note":01,"botId":"bot-a","botId":"bot-b","#))
    }

    func testBrokenValuesDoNotHideALaterIdentity() {
        let broken = [#""meta":a\b"#, #""meta":1 2"#, #""meta":oops oops"#, #""meta""#, #""meta":"a" "b""#, #""meta":[1}"#]
        let identities = [
            #""messageId":"genui:other""#, #""messageId":"genui:saved""#, #""message\u0049d":"genui:other""#,
            #""messageId":17"#, #""botId":"bot-b""#, #""bot\u0049d":"bot-b""#, #""botId":7"#
        ]
        for field in broken {
            for identity in identities {
                assertUntrusted(snapshot("", tail: owned("bot-a") + "," + field + "," + identity))
            }
        }
        assertUntrusted(snapshot("", tail: owned("bot-a")) + #"{"messageId":"genui:other"}"#)
    }

    func testOnlyExactIntegersAreTimestamps() throws {
        let accepted: [(String, Int64)] = [
            ("0", 0), ("-0", 0), ("0e999999999", 0), ("0.000", 0), ("7.0", 7), ("7e0", 7), ("70e-1", 7), ("0.7E+1", 7),
            ("9223372036854775807", .max), ("9223372036854775807.0", .max), ("9.223372036854775807e18", .max),
            ("-9223372036854775808", .min), ("-9.223372036854775808e18", .min), ("9007199254740993", 9_007_199_254_740_993)
        ]
        for (literal, expected) in accepted {
            let raw = snapshot("", tail: #","timestamp":\#(literal)"#)
            guard case .genUiActivity(let event) = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)) else {
                return XCTFail(literal)
            }
            XCTAssertEqual(event.timestamp, expected, literal)
            XCTAssertEqual(try liveBlock(reduce(raw, AgUiSessionState())).rawKind, "choice_list", literal)
        }
        let saved = try reduce(liveChoice, AgUiSessionState())
        let refused = [
            "1.0000000000000001", "1e-400", "9007199254740992.5", "9223372036854775808", "9223372036854775807.5",
            "-9223372036854775809", "1e19", "1e400", "1e999999999", "1e-999999999", "01", "+1", "1.", ".5", "1e", "-"
        ]
        for literal in refused {
            let raw = snapshot("", tail: #","timestamp":\#(literal)"#)
            XCTAssertTrue(try reduce(raw, AgUiSessionState()).activities.isEmpty, literal)
            assertOutcome(try liveBlock(reduce(raw, saved)), isCard: false, literal)
        }
    }

    func testEquivalentSpellingsDoNotBlockAValidCard() throws {
        let marker = snapshot("", id: #"genui:bot-\u212a"#)
        let card = snapshot("", id: "genui:bot-K")
        let state = try reduce(card, reduce(marker, AgUiSessionState()))
        XCTAssertEqual(state.activities.map(\.isRejected), [true, false])
        XCTAssertEqual(Set(state.activities.map(\.exactId)).count, 2)
        let block = try XCTUnwrap(GenUiActivityMapper.block(from: XCTUnwrap(state.activities.last), agentName: "봇"))
        XCTAssertEqual([block.id, block.rawKind], ["bot-K", "choice_list"])
        try assertIgnored(snapshot(#""note":01,"#, id: #"genui:bot-\u212a"#), state)

        let plan = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:bot-\u212a","activityType":"plan","content":{"a":1}}"#
        let both = try reduce(card, reduce(plan, AgUiSessionState()))
        XCTAssertEqual(both.activities.map(\.activityType), ["plan", "genui"])
        let step = #"{"type":"ACTIVITY_DELTA","messageId":"genui:bot-\u212a","activityType":"plan","patch":[{"op":"add","path":"/a","value":2}]}"#
        let moved = try reduce(step, both)
        XCTAssertEqual(moved.activities.first?.content["a"], .int(2))
        XCTAssertEqual(moved.activities.last, both.activities.last)
    }

    func testDefaultCodingRestoresTheSameGenUiEvent() throws {
        let frames = [
            snapshot("", tail: owned("bot-a")), snapshot(#""botId":"bot-a","#, tail: #","timestamp":9"#),
            snapshot("", replace: false, type: "GENUI"), snapshot(#""note":01,"#, tail: owned("bot-a")),
            snapshot(#""note":01,"#, replace: false), snapshot("", tail: owned("bot-a") + #","meta":a\b"#),
            ownedDelta(#"{"op":"add","path":"/title","value":"x"}"#, by: "bot-a"), ownedDelta("oops", by: "bot-a"),
            delta(#"{"op":"remove","path":""}"#)
        ]
        let foreign = try reduce(snapshot("", tail: owned("bot-b")), AgUiSessionState())
        for raw in frames {
            let event = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
            let restored = try JSONDecoder().decode(AgUiEvent.self, from: JSONEncoder().encode(event))
            XCTAssertEqual(restored, event, raw)
            if raw.contains(#""bot-a""#) {
                XCTAssertEqual(AgUiStateReducer.apply(restored, to: foreign).activities, foreign.activities, raw)
            }
        }
        let refused = [
            snapshot("", tail: #","botId":null"#), snapshot("", tail: #","botId":7"#), snapshot("", tail: owned("a b")),
            snapshot(#""botId":"bot-b","#, tail: owned("bot-a")), ownedDelta("", by: " bot-a")
        ]
        for raw in refused {
            XCTAssertThrowsError(try JSONDecoder().decode(AgUiEvent.self, from: Data(raw.utf8)), raw) { error in
                XCTAssertTrue(error is DecodingError, "\(raw): \(error)")
            }
        }
    }

    func testStoredBlocksWithAnAmbiguousIdentityAreRejected() {
        let entries = [
            choiceEntry(#""blockId":"target","fenceIndex":1,"#, extra: #","blockId":"x","blockId":"y""#),
            choiceEntry(#""blockId":"target","fenceIndex":1,"#, extra: #","blockId":"x","block\u0049d":"x""#),
            choiceEntry(#""blockId":"target","fenceIndex":1,"#, extra: #","botId":"bot-a","botId":"bot-a""#),
            choiceEntry(#""blockId":"target","fenceIndex":1,"botId":"bot-a","#, extra: #","botId":"bot-b""#)
        ]
        let first = choiceEntry(#""blockId":"first","fenceIndex":0,"#)
        let honest = choiceEntry(#""blockId":"target","fenceIndex":1,"botId":"bot-a","#, extra: #","botId":"bot-a""#)
        for raw in entries {
            let alone = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: "[\(first),\(raw)]", agentName: "봇")
            XCTAssertEqual(alone.map(\.fenceIndex), [0, 1], raw)
            XCTAssertEqual(alone.first?.block.rawKind, "choice_list", raw)
            if let rejected = alone.last?.block {
                assertOutcome(rejected, isCard: false, raw)
                XCTAssertTrue(rejected.id.hasPrefix("rejected-"), raw)
            }
            for source in ["[\(raw),\(honest)]", "[\(honest),\(raw)]"] {
                let shared = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇")
                XCTAssertEqual(shared.map(\.block.id), ["target"], source)
                XCTAssertEqual(shared.map(\.block.rawKind), ["choice_list"], source)
            }
        }
    }

    func testAnOversizedStoredBlockKeepsOnlyBoundedLabels() throws {
        func block(_ extra: String) throws -> GenUiBlock {
            let source = "[\(choiceEntry(#""blockId":"saved","#, extra: extra))]"
            return try XCTUnwrap(GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇").first?.block)
        }
        let wide = "[" + Array(repeating: "0", count: A2UiReplayLimits.replayCost).joined(separator: ",") + "]"
        let kept = try block(#","fallback":"대체 글","x":\#(wide)"#)
        assertOutcome(kept, isCard: false, "wide")
        XCTAssertEqual([kept.id, kept.title, kept.plainTextFallback], ["saved", "고르기", "대체 글"])
        let longText = String(repeating: "a", count: A2UiReplayLimits.stringBytes + 1)
        let dropped = try block(#","fallback":"\#(longText)","x":\#(wide)"#)
        assertOutcome(dropped, isCard: false, "long text")
        XCTAssertLessThanOrEqual(dropped.plainTextFallback.utf8.count, A2UiReplayLimits.stringBytes)
    }

    func testLongFiniteNumbersAreOnlyRefusedInSurfaceData() throws {
        let long = "1." + String(repeating: "0", count: A2UiReplayLimits.numberBytes)
        let saved = try reduce(liveChoice, AgUiSessionState())
        let shared = try corpus()
        let templates = try XCTUnwrap(shared["templates"]?.objectValue)
        let nodes = String(decoding: try JSONEncoder().encode(expand(.string("$nodes"), templates)), as: UTF8.self)
        XCTAssertEqual(try liveBlock(reduce(snapshot(#""note":\#(long),"#), AgUiSessionState())).rawKind, "choice_list")
        let added = try reduce(delta(#"{"op":"add","path":"/note","value":\#(long)}"#), saved)
        XCTAssertEqual(try liveBlock(added).rawKind, "choice_list")
        XCTAssertEqual(added.activities.first?.content["note"], .int(1))
        let hostile = delta(#"{"op":"add","path":"/dataModel","value":{"n":\#(long)}}"#)
        assertOutcome(try liveBlock(reduce(hostile, saved)), isCard: false, "patched data")
        for (fields, isCard) in [(#""note":\#(long)"#, true), (#""dataModel":{"n":\#(long)}"#, false)] {
            let content = #"{"components":\#(nodes),\#(fields)}"#
            let frame = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":\#(content)}"#
            assertOutcome(try liveBlock(reduce(frame, AgUiSessionState())), isCard: isCard, fields)
            let stored = #"[{"blockId":"saved","block":\#(content)}]"#
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored, agentName: "봇")
            XCTAssertEqual(core.count, 1, fields)
            for block in core.map(\.block) { assertOutcome(block, isCard: isCard, fields) }
        }
    }

    func testASubmittedCardIsNeverReopenedByReplay() throws {
        let sent = snapshot(#""blockId":"gen_1","status":"submitted","#, tail: owned("bot-a"))
        let open = snapshot(#""blockId":"gen_1","status":"open","#, tail: owned("bot-a"))
        let reopen = delta(#"{"op":"replace","path":"/status","value":"open"}"#)
        let reset = #"{"type":"STATE_SNAPSHOT","snapshot":{},"timestamp":1}"#
        let first = try reduce(open, AgUiSessionState())
        XCTAssertFalse(try liveBlock(first).isSubmitted)
        let submitted = try reduce(sent, first)
        XCTAssertTrue(try liveBlock(submitted).isSubmitted)
        let unowned = snapshot(#""blockId":"gen_1","#)
        for raw in [open, reopen, unowned] { XCTAssertTrue(try liveBlock(reduce(raw, submitted)).isSubmitted, raw) }
        let cleared = try reduce(reset, submitted)
        XCTAssertTrue(cleared.activities.isEmpty)
        for raw in [open, unowned] { XCTAssertTrue(try liveBlock(reduce(raw, cleared)).isSubmitted, raw) }
        let closed = try reduce(snapshot(#""note":01,"#, tail: owned("bot-a")), submitted)
        XCTAssertTrue(try liveBlock(reduce(open, closed)).isSubmitted)
        XCTAssertTrue(try liveBlock(reduce(open, reduce(reset, closed))).isSubmitted)

        let renamed = snapshot(#""blockId":"gen_1","#, id: "genui:other", tail: owned("bot-a"))
        XCTAssertTrue(try liveBlock(reduce(renamed, cleared)).isSubmitted)

        let others = [
            snapshot(#""blockId":"gen_1","#, tail: owned("bot-b")), snapshot(#""blockId":"gen_2","#, tail: owned("bot-a"))
        ]
        for raw in others { XCTAssertFalse(try liveBlock(reduce(raw, cleared)).isSubmitted, raw) }
    }
}
