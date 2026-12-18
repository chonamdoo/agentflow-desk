@testable import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class GenUiFrameIdentityTests: XCTestCase {
    private let choice = #""kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]"#
    private let ownedByA = #""botId":"bot-a","#
    private let unreadableOwners = [
        #""botId":null"#, #""botId":17"#, #""botId":true"#, #""botId":{}"#, #""botId":["bot-a"]"#, #""botId":"""#,
        #""botId":" ""#, #""botId":"bot-a ""#, #""botId":"bot-\u212a""#, #""botId":"\ud83d""#, #""botId":bot-a"#,
        #""bot\u0049d":null"#, #""botId":17,"botId":17"#
    ]
    private let mixedOwners = [
        #""botId":"bot-a","botId":null"#, #""botId":null,"botId":"bot-a""#
    ]
    private var allUnreadableOwners: [String] { unreadableOwners + mixedOwners }

    private func header(_ owner: String = "", type: String = "ACTIVITY_SNAPSHOT") -> String {
        #""type":"\#(type)","activityType":"genui",\#(owner)"messageId":"genui:saved""#
    }

    private func frame(_ owner: String = "", content: String, tail: String = #","timestamp":1"#) -> String {
        #"{\#(header(owner)),"content":{\#(content)}\#(tail)}"#
    }

    private func decode(_ raw: String) throws -> AgUiEvent {
        try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
    }

    private func play(_ frames: String..., from state: AgUiSessionState = AgUiSessionState()) throws -> AgUiSessionState {
        try frames.reduce(state) { current, raw in AgUiStateReducer.apply(try decode(raw), to: current) }
    }

    private func openCard(_ owner: String = "") throws -> AgUiSessionState {
        let state = try play(frame(owner, content: choice))
        try assertOpen(state, "open")
        return state
    }

    private func onlyCard(_ state: AgUiSessionState, _ name: String) throws -> (item: AgUiActivityItem, block: GenUiBlock) {
        XCTAssertEqual(state.activities.count, 1, name)
        let item = try XCTUnwrap(state.activities.first, name)
        return (item, try XCTUnwrap(GenUiActivityMapper.block(from: item, agentName: "봇"), name))
    }

    private func assertOpen(_ state: AgUiSessionState, _ name: String) throws {
        let card = try onlyCard(state, name)
        XCTAssertFalse(card.item.isRejected, name)
        XCTAssertEqual(card.block.rawKind, "choice_list", name)
        XCTAssertEqual(card.block.options.map(\.id), ["a"], name)
    }

    private func assertClosed(_ state: AgUiSessionState, _ name: String) throws {
        let card = try onlyCard(state, name)
        XCTAssertTrue(card.item.isRejected, name)
        XCTAssertTrue(card.block.rawKind.hasPrefix("a2ui_rejected:"), name)
        XCTAssertTrue(card.block.options.isEmpty, name)
    }

    private func assertIgnored(_ raw: String, by state: AgUiSessionState) throws {
        let next = try play(raw, from: state)
        XCTAssertEqual(next.activities, state.activities, raw)
        XCTAssertEqual(next.patchFailureCount, state.patchFailureCount + 1, raw)
    }

    private func assertUntrusted(_ raw: String) {
        XCTAssertThrowsError(try decode(raw), raw) { error in
            XCTAssertEqual(error as? GenUiEnvelopeError, .untrustedIdentity, raw)
        }
    }

    func testTextThatLooksLikeAnIdentityKeyIsNotAnIdentity() throws {
        let cutFrames = [
            #""content":{"title":"messageId"},"timestamp":2"#, #""content":{"title":"botId"},"timestamp":2"#,
            #""content":{"title":"message\u0049d"},"timestamp":2"#,
            #""content":{"options":["messageId","botId"]},"timestamp":2"#,
            #""content":{"title":"messageId" , "note":"botId" },"timestamp":2"#,
            #""content":{"title":"say \"messageId\": x"},"timestamp":2"#,
            #""content":{"title":"messageId"}"#, #""content":{"title":"messageId""#, #""content":{"title":"botId" "#,
            #""content":{"options":["messageId""#, #""content":{"options":["messageId","botId"]"#,
            #""content":{},"meta":"messageId""#, #""content":{},"meta":"botId","timestamp":2"#,
            #""content":{"meta":{"messageId":"genui:other","botId":"bot-b"}},"timestamp":2"#,
            #""meta":[{"messageId":"genui:other","botId":17}],"content":{},"timestamp":2"#
        ]
        for tail in cutFrames {
            for owner in ["", ownedByA] {
                let raw = "{\(header(owner)),\(tail)"
                try assertClosed(play(raw, from: openCard(owner)), raw)
                XCTAssertTrue(try play(raw).activities.isEmpty, raw)
                try assertOpen(play(raw, frame(owner, content: choice), from: openCard(owner)), raw)
            }
        }
    }

    func testCompleteFramesMayUseIdentityKeysAsText() throws {
        let contents = [
            #""fallback":"messageId","note":"botId","#, #""tags":["messageId","botId"],"#,
            #""meta":{"messageId":"genui:other","botId":17},"#
        ]
        for content in contents {
            let raw = frame(ownedByA, content: content + choice)
            try assertOpen(play(raw), raw)
            try assertOpen(play(raw, from: openCard(ownedByA)), raw)
        }
    }

    func testAnIdentityAfterUnreadableTextIsNeverDispatched() throws {
        let broken = [#"a\b"#, "1 2", #""x" "y""#, #""abc"#, "{", "[", "[}", #"{"a":1]"#, ""]
        let messageIds = [
            #""messageId":"genui:other""#, #""messageId":"genui:saved""#, #""message\u0049d" : 17"#, #""messageId":"#,
            #""messageId";"genui:other""#
        ]
        let botIds = [#""botId":"bot-b""#, #""botId":"bot-a""#, #""bot\u0049d":17"#, #""botId":a\b"#]
        for value in broken {
            for owner in ["", ownedByA] {
                let start = #"{\#(header(owner)),"content":{}"#
                for identity in messageIds + botIds {
                    assertUntrusted(#"\#(start),"meta":\#(value),\#(identity),"timestamp":2}"#)
                    assertUntrusted(#"\#(start),"timestamp":2,"meta":\#(value),\#(identity)"#)
                }
                let single = #"\#(start),"meta":\#(value),"timestamp":2}"#
                try assertClosed(play(single, from: openCard(owner)), single)
                XCTAssertTrue(try play(single).activities.isEmpty, single)
            }
            assertUntrusted(#"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","meta":\#(value),"messageId":"genui:saved"}"#)
        }
        for tail in [#","messageId":"genui:other"}"#, #"{"botId":"bot-b"}"#] {
            assertUntrusted(frame(content: "") + tail)
        }
    }

    func testACutFrameKeepsTheOwnerNamedInItsContent() throws {
        let owned = try openCard(ownedByA)
        let cuts = [
            #""botId":"bot-b""#, #""botId":"bot-b","options":["#, #""note":a\b,"botId":"bot-b""#, #""botId":"bot-b"}"#,
            #""bot\u0049d":"bot-b"},"timestamp":2"#
        ]
        for cut in cuts {
            let raw = #"{\#(header()),"content":{\#(cut)"#
            try assertIgnored(raw, by: owned)
            let own = raw.replacingOccurrences(of: "bot-b", with: "bot-a")
            try assertClosed(play(own, from: owned), own)
            assertUntrusted(#"{\#(header(ownedByA)),"content":{\#(cut)"#)
        }
    }

    private func damaged(_ owner: String, _ claim: String) -> [String] {
        let content = claim + "," + choice
        return [
            frame(owner, content: content, tail: #","timestamp":null"#),
            frame(owner, content: content, tail: #","timestamp":1,"meta":01"#),
            frame(owner, content: content, tail: #","timestamp":1,"meta":a\b"#),
            frame(owner, content: content, tail: #","timestamp":1,"replace":"true""#),
            frame(owner, content: content, tail: #","timestamp":1,"replace":false"#),
            frame(owner, content: content).replacingOccurrences(of: #""ACTIVITY_SNAPSHOT""#, with: "ACTIVITY_SNAPSHOT"),
            frame(owner, content: content).replacingOccurrences(of: #""activityType":"genui","#, with: ""),
            String(frame(owner, content: content).dropLast()),
            String(frame(owner, content: content, tail: "").dropLast()),
            #"{\#(header(owner, type: "ACTIVITY_DELTA")),"content":{\#(claim)},"patch":[oops]}"#
        ]
    }

    func testAnUnreadableOwnerCannotCloseAnotherBotsCard() throws {
        let owned = try openCard(ownedByA)
        let closed = try play(frame(ownedByA, content: #""note":01"#), from: owned)
        try assertClosed(closed, "closed")
        for claim in allUnreadableOwners {
            for raw in damaged("", claim) {
                try assertIgnored(raw, by: owned)
                try assertIgnored(raw, by: closed)
                XCTAssertTrue(try play(raw).activities.isEmpty, raw)
            }
        }
        let reported = #"{\#(header()),"content":{"botId":null},"timestamp":null}"#
        try assertIgnored(reported, by: owned)
        let silent = #"{\#(header()),"content":{},"timestamp":null}"#
        try assertClosed(play(silent, from: owned), silent)
    }

    func testAFullSnapshotWithAnUnreadableOwnerCannotCloseAnotherBotsCard() throws {
        let owned = try openCard(ownedByA)
        let closed = try play(frame(ownedByA, content: #""note":01"#), from: owned)
        for claim in allUnreadableOwners {
            let isMixed = mixedOwners.contains(claim)
            for content in [claim, claim + "," + choice, claim + #","note":01"#, claim + #","messages":[]"#] {
                let raw = frame(content: content)
                try assertIgnored(raw, by: owned)
                try assertIgnored(raw, by: closed)
                try assertClosed(play(raw, from: openCard()), raw)
                let own = frame(ownedByA, content: content)
                if isMixed {
                    try assertIgnored(own, by: owned)
                    try assertIgnored(own, by: closed)
                    try assertClosed(play(own, from: openCard()), own)
                } else {
                    try assertClosed(play(own, from: owned), own)
                }
            }
        }
    }

    func testAnUnreadableOwnerStillClosesACardThatItMayName() throws {
        for claim in allUnreadableOwners {
            let isMixed = mixedOwners.contains(claim)
            for raw in damaged("", claim) {
                let closed = try play(raw, from: openCard())
                try assertClosed(closed, raw)
                XCTAssertNil(try onlyCard(closed, raw).item.boundBotId, raw)
                let reopened = try play(frame(ownedByA, content: choice), from: closed)
                try assertOpen(reopened, raw)
                XCTAssertEqual(try onlyCard(reopened, raw).item.boundBotId, "bot-a", raw)
            }
            for raw in damaged(ownedByA, claim) {
                if isMixed {
                    try assertIgnored(raw, by: openCard(ownedByA))
                    let closed = try play(raw, from: openCard())
                    try assertClosed(closed, raw)
                    XCTAssertNil(try onlyCard(closed, raw).item.boundBotId, raw)
                } else {
                    let closed = try play(raw, from: openCard(ownedByA))
                    try assertClosed(closed, raw)
                    XCTAssertEqual(try onlyCard(closed, raw).item.boundBotId, "bot-a", raw)
                }
            }
        }
    }

    func testAnUnreadableOwnerIsNeverBoundToANewCard() throws {
        for content in [#""botId":17,"# + choice, #""botId":null,"note":01"#, #""messages":[],"botId":null"#] {
            let raw = frame(content: content)
            let marker = try play(raw)
            try assertClosed(marker, raw)
            XCTAssertNil(try onlyCard(marker, raw).item.boundBotId, raw)
            try assertOpen(play(frame(ownedByA, content: choice), from: marker), raw)
        }
    }

    func testEncodedEventsKeepAnUnreadableOwner() throws {
        let complete = [
            frame(content: #""botId":null,"# + choice), frame(content: #""botId":17,"note":01"#),
            frame(content: #""botId":null,"messages":[]"#),
            frame(content: #""botId":"bot-a","botId":null"#),
            frame(content: #""botId":null,"botId":"bot-a""#),
            frame(content: #""botId":"bot-a","botId":null,"# + choice)
        ]
        let owned = try openCard(ownedByA)
        let ownedB = try openCard(#""botId":"bot-b","#)
        let unowned = try openCard()
        let mixedSamples = allUnreadableOwners.flatMap { damaged("", $0) }
            + mixedOwners.map { frame(ownedByA, content: $0) }
            + complete
        for raw in mixedSamples {
            let event = try decode(raw)
            let data = try JSONEncoder().encode(event)
            XCTAssertEqual(try JSONDecoder().decode(AgUiEvent.self, from: data), event, raw)
            let restored = String(decoding: data, as: UTF8.self)
            XCTAssertEqual(try decode(restored), event, raw)
            for state in [AgUiSessionState(), owned, ownedB, unowned] {
                let direct = try play(raw, from: state)
                let roundTripped = try play(restored, from: state)
                XCTAssertEqual(roundTripped.activities, direct.activities, raw)
            }
        }
        let mixedSnapshot = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"botId":"bot-a","botId":null},"timestamp":1}"#
        let validBotB = frame(#""botId":"bot-b","#, content: choice, tail: #","timestamp":3"#)
        let directEvent = try decode(mixedSnapshot)
        let roundTrippedRaw = String(decoding: try JSONEncoder().encode(directEvent), as: UTF8.self)
        for sample in [mixedSnapshot, roundTrippedRaw] {
            let marker = try play(sample)
            try assertClosed(marker, sample)
            XCTAssertNil(try onlyCard(marker, sample).item.boundBotId, sample)
            let openedB = try play(validBotB, from: marker)
            try assertOpen(openedB, sample)
            XCTAssertEqual(try onlyCard(openedB, sample).item.boundBotId, "bot-b", sample)
        }
        assertUntrusted(#"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","botId":"bot-a","messageId":"genui:saved","content":{"botId":"bot-b","botId":null},"timestamp":1}"#)
    }

    func testTruncatedKeysAndNestedObjectsPreserveStructureContext() throws {
        let owned = try openCard(ownedByA)
        let truncatedKeys = [
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"botId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"messageId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"bot\u0049d""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":"abc,"botId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "botId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "botId" "bot-b","timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "messageId";"genui:other"}"#
        ]
        for raw in truncatedKeys {
            assertUntrusted(raw)
        }
        let truncatedContentOwner = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"title":"hi","botId""#
        try assertIgnored(truncatedContentOwner, by: owned)
        try assertClosed(play(truncatedContentOwner, from: openCard()), truncatedContentOwner)
        let nestedTruncations = [
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"botId":"bot-b"}}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"title":"botId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":["botId""#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":{"a":1],"title":"say \"botId\": x"}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":{"a":1],"tags":["botId""#
        ]
        for raw in nestedTruncations {
            XCTAssertTrue(try play(raw).activities.isEmpty, raw)
            try assertClosed(play(raw, from: owned), raw)
            try assertClosed(play(raw, from: openCard()), raw)
        }
        let invalidEscapedEnvelope = [
            frame(content: choice, tail: #","timestamp":"\ud83d""#),
            frame(content: choice, tail: #","replace":"\q","timestamp":1"#),
            frame(content: choice, tail: #","patch":"\ud83d","timestamp":1"#)
        ]
        for raw in invalidEscapedEnvelope {
            XCTAssertTrue(try play(raw).activities.isEmpty, raw)
            try assertClosed(play(raw, from: owned), raw)
        }
        let invalidContentString = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":"\ud83d","timestamp":1}"#
        try assertClosed(play(invalidContentString), invalidContentString)
        let nestedBalancedOwned = [
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"options":[{"id":"a",}],"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"options":[,],"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"options":[1:2],"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"a":1,,"b":2},"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"title":,"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"a":\x,"botId":"bot-a"},"timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","meta":1 "x" 2,"content":{"botId":"bot-a"},"timestamp":2}"#
        ]
        for raw in nestedBalancedOwned {
            try assertClosed(play(raw, from: owned), raw)
            try assertIgnored(raw.replacingOccurrences(of: "bot-a", with: "bot-b"), by: owned)
        }
        let colonArrayEmpty = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"options":[1:2]},"timestamp":2}"#
        try assertClosed(play(colonArrayEmpty), colonArrayEmpty)
        for storedSource in [
            #"[{"blockId":"target","fenceIndex":0,"block":{"kind":"choice_list","options":[{"id":"a",}],"botId":"bot-a"}}]"#,
            #"[{"blockId":"target","fenceIndex":0,"block":{"options":[1:2,{"blockId":"x"}]}}]"#
        ] {
            let stored = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: storedSource, agentName: "봇")
            XCTAssertEqual(stored.count, 1, storedSource)
            XCTAssertEqual(stored.first?.block.id, "target", storedSource)
            XCTAssertTrue(stored.first?.block.rawKind.hasPrefix("a2ui_rejected:") == true, storedSource)
        }
    }

    func testStoredBlocksReadIdentityKeysByStructure() throws {
        func block(_ body: String) throws -> GenUiBlock {
            let source = #"[{"blockId":"target","fenceIndex":0,"block":{"kind":"choice_list",\#(body)}}]"#
            let found = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: source, agentName: "봇")
            XCTAssertEqual(found.count, 1, body)
            return try XCTUnwrap(found.first?.block, body)
        }
        let named = [
            #""title":"blockId","blockId":"target","note":1 2"#, #""tags":["botId","blockId"],"botId":"bot-a","note":1 2"#,
            #""options":[{"blockId":"x"},{"blockId":"y"}],"blockId":"target","note":1 2"#
        ]
        for body in named {
            let found = try block(body)
            XCTAssertEqual(found.id, "target", body)
            XCTAssertTrue(found.rawKind.hasPrefix("a2ui_rejected:"), body)
            XCTAssertTrue(found.options.isEmpty, body)
        }
        for body in [#""blockId":"target","note":1 2,"blockId":"y""#, #""botId":"bot-a","note":a\b,"botId":"bot-b""#] {
            let found = try block(body)
            XCTAssertTrue(found.id.hasPrefix("rejected-"), body)
            XCTAssertTrue(found.rawKind.hasPrefix("a2ui_rejected:"), body)
        }
    }
}
