@testable import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class GenUiSubmissionStateTests: XCTestCase {
    private let submitted = #""status":"submitted","#
    private let opened = #""status":"open","#
    private let emptySurface = #""messages":[],"#
    private let reset = #"{"type":"STATE_SNAPSHOT","snapshot":{},"timestamp":1}"#
    private let rename = #"{"op":"replace","path":"/title","value":"새 제목"}"#
    private let submit = #"{"op":"add","path":"/status","value":"submitted"}"#

    private func botField(_ bot: String?) -> String {
        bot.map { #","botId":"\#($0)""# } ?? ""
    }

    private func card(
        _ id: String, bot: String? = nil, block: String = "gen_1", fields: String = "", replace: Bool = true
    ) -> String {
        let options = #""options":[{"id":"a","title":"A"}]"#
        let content = #"{\#(fields)"blockId":"\#(block)","kind":"choice_list","title":"고르기",\#(options)}"#
        let head = #""type":"ACTIVITY_SNAPSHOT","messageId":"genui:\#(id)","activityType":"genui""#
        return #"{\#(head),"replace":\#(replace),"content":\#(content)\#(botField(bot))}"#
    }

    private func partial(_ id: String, bot: String? = nil, content: String) -> String {
        let head = #""type":"ACTIVITY_SNAPSHOT","messageId":"genui:\#(id)","activityType":"genui""#
        return #"{\#(head),"replace":false,"content":\#(content)\#(botField(bot))}"#
    }

    private func patch(_ id: String, bot: String? = nil, _ operations: String...) -> String {
        let head = #""type":"ACTIVITY_DELTA","messageId":"genui:\#(id)","activityType":"genui""#
        return #"{\#(head),"patch":[\#(operations.joined(separator: ","))]\#(botField(bot))}"#
    }

    private func play(_ frames: [String], from state: AgUiSessionState = AgUiSessionState()) throws -> AgUiSessionState {
        try frames.reduce(state) { current, raw in
            AgUiStateReducer.apply(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw)), to: current)
        }
    }

    private func block(_ id: String, in state: AgUiSessionState) throws -> GenUiBlock {
        let activity = try XCTUnwrap(state.activities.first { $0.id == "genui:\(id)" }, id)
        return try XCTUnwrap(GenUiActivityMapper.block(from: activity, agentName: "봇"), id)
    }

    private func assertCard(
        _ id: String, isSubmitted: Bool, in state: AgUiSessionState, _ name: String = "", line: UInt = #line
    ) throws {
        let found = try block(id, in: state)
        XCTAssertEqual(found.rawKind, "choice_list", "\(id) \(name)", line: line)
        XCTAssertEqual(found.isSubmitted, isSubmitted, "\(id) \(name)", line: line)
    }

    private func assertRejected(
        _ id: String, in state: AgUiSessionState, _ name: String = "", line: UInt = #line
    ) throws {
        let found = try block(id, in: state)
        XCTAssertTrue(found.rawKind.hasPrefix("a2ui_rejected:"), "\(id) \(name)", line: line)
        XCTAssertTrue(found.options.isEmpty, "\(id) \(name)", line: line)
    }

    func testARejectedSnapshotDoesNotRecordASubmission() throws {
        let rejected = card("first", bot: "bot-a", fields: submitted + emptySurface)
        let valid = card("first", bot: "bot-a", fields: opened)
        for start in [[], [valid]] {
            let closed = try play(start + [rejected])
            try assertRejected("first", in: closed)
            try assertCard("first", isSubmitted: false, in: play([valid], from: closed))
            try assertCard("first", isSubmitted: false, in: play([reset, valid], from: closed))
            let alias = try play([card("second", bot: "bot-a")], from: closed)
            try assertCard("second", isSubmitted: false, in: alias)
        }
    }

    func testARejectedUpdateDoesNotRecordASubmission() throws {
        let valid = card("first", bot: "bot-a", fields: opened)
        let other = card("second", bot: "bot-a")
        let hostile = [
            patch("first", bot: "bot-a", submit, #"{"op":"add","path":"/messages","value":[]}"#),
            patch("first", bot: "bot-a", submit, #"{"op":"remove","path":"/missing"}"#),
            patch("first", bot: "bot-a", submit, #"{"op":"replace","path":"/blockId","value":"gen_2"}"#),
            partial("first", bot: "bot-a", content: #"{"status":"submitted","messages":[]}"#),
            card("first", bot: "bot-a", block: "gen_2", fields: submitted)
        ]
        for raw in hostile {
            let closed = try play([valid, other, raw])
            try assertRejected("first", in: closed, raw)
            try assertCard("second", isSubmitted: false, in: closed, raw)
            try assertCard("first", isSubmitted: false, in: play([valid], from: closed), raw)
            let moved = try play([reset, valid, card("third", bot: "bot-a", block: "gen_2")], from: closed)
            try assertCard("first", isSubmitted: false, in: moved, raw)
            try assertCard("third", isSubmitted: false, in: moved, raw)
        }
    }

    func testAnIgnoredFrameFromAnotherBotDoesNotRecordASubmission() throws {
        let open = try play([card("first", bot: "bot-a", fields: opened), card("second", bot: "bot-b")])
        let foreign = [card("first", bot: "bot-b", fields: submitted), patch("first", bot: "bot-b", submit)]
        for raw in foreign {
            let next = try play([raw], from: open)
            XCTAssertEqual(next.activities, open.activities, raw)
            let replayed = try play([reset, card("first", bot: "bot-a"), card("second", bot: "bot-b")], from: next)
            try assertCard("first", isSubmitted: false, in: replayed, raw)
            try assertCard("second", isSubmitted: false, in: replayed, raw)
        }
    }

    func testASubmissionClosesVisibleCardsOfTheSameBlockAtOnce() throws {
        let open = try play([
            card("first", bot: "bot-a"), card("unowned"),
            card("foreign", bot: "bot-b"), card("separate", bot: "bot-a", block: "gen_2")
        ])
        let submissions = [
            card("second", bot: "bot-a", fields: submitted),
            card("first", bot: "bot-a", fields: submitted),
            partial("first", bot: "bot-a", content: #"{"status":"submitted"}"#),
            patch("first", bot: "bot-a", submit),
            patch("first", submit)
        ]
        for raw in submissions {
            let sent = try play([raw], from: open)
            for id in ["first", "unowned"] { try assertCard(id, isSubmitted: true, in: sent, raw) }
            for id in ["foreign", "separate"] { try assertCard(id, isSubmitted: false, in: sent, raw) }
            XCTAssertEqual(sent.patchFailureCount, open.patchFailureCount, raw)
        }
    }

    func testAClosedAliasStaysClosedThroughLaterFrames() throws {
        let sent = try play([card("first", bot: "bot-a"), card("second", bot: "bot-a", fields: submitted)])
        let later = [
            patch("first", bot: "bot-a", rename),
            patch("first", rename),
            patch("first", #"{"op":"add","path":"/status","value":"open"}"#),
            partial("first", content: #"{"title":"새 제목"}"#),
            card("first", bot: "bot-a", fields: opened),
            card("second", bot: "bot-a", fields: opened)
        ]
        for raw in later {
            let next = try play([raw], from: sent)
            for id in ["first", "second"] { try assertCard(id, isSubmitted: true, in: next, raw) }
            XCTAssertEqual(next.patchFailureCount, sent.patchFailureCount, raw)
        }
        XCTAssertEqual(try block("first", in: play([patch("first", rename)], from: sent)).title, "새 제목")
    }

    func testAnInferredSubmissionNeverClosesAnotherBotsCard() throws {
        let inferred = try play([card("first", bot: "bot-a", fields: submitted), reset, card("first", fields: opened)])
        try assertCard("first", isSubmitted: true, in: inferred)
        let touches = [
            patch("first", rename), partial("first", content: #"{"title":"새 제목"}"#), card("first", fields: opened),
            patch("first", #"{"op":"add","path":"/status","value":"open"}"#)
        ]
        for raw in touches {
            let touched = try play([raw], from: inferred)
            try assertCard("first", isSubmitted: true, in: touched, raw)
            let visible = try play([card("foreign", bot: "bot-b", fields: opened)], from: touched)
            try assertCard("foreign", isSubmitted: false, in: visible, raw)
            let replayed = try play([reset, card("first", bot: "bot-b", fields: opened)], from: touched)
            try assertCard("first", isSubmitted: false, in: replayed, raw)
            let own = try play([reset, card("first", bot: "bot-a", fields: opened)], from: touched)
            try assertCard("first", isSubmitted: true, in: own, raw)
        }
    }

    func testAnInferredSubmissionFollowsTheOwnerOnceItIsKnown() throws {
        let inferred = try play([card("first", bot: "bot-a", fields: submitted), card("second")])
        try assertCard("second", isSubmitted: true, in: inferred)
        for (bot, isSubmitted) in [("bot-a", true), ("bot-b", false)] {
            let frames = [
                patch("second", bot: bot, rename), partial("second", bot: bot, content: #"{"title":"새 제목"}"#),
                card("second", bot: bot)
            ]
            for raw in frames {
                let owned = try play([raw], from: inferred)
                try assertCard("second", isSubmitted: isSubmitted, in: owned, raw)
                let later = try play([patch("second", rename)], from: owned)
                try assertCard("second", isSubmitted: isSubmitted, in: later, raw)
            }
        }
    }

    func testAnExplicitSubmissionWithoutAnOwnerClosesEveryCardOfTheBlock() throws {
        let open = try play([card("first", bot: "bot-a"), card("second"), card("separate", block: "gen_2")])
        for raw in [card("second", fields: submitted), patch("second", submit)] {
            let sent = try play([raw], from: open)
            for id in ["first", "second"] { try assertCard(id, isSubmitted: true, in: sent, raw) }
            try assertCard("separate", isSubmitted: false, in: sent, raw)
            let replayed = try play([reset, card("first", bot: "bot-a", fields: opened)], from: sent)
            try assertCard("first", isSubmitted: true, in: replayed, raw)
        }
    }

    func testARejectedAliasStaysRejectedAndRecoversAsSubmitted() throws {
        let closed = try play([card("first", bot: "bot-a"), card("first", bot: "bot-a", fields: emptySurface)])
        let sent = try play([card("second", bot: "bot-a", fields: submitted)], from: closed)
        XCTAssertEqual(sent.activities.first, closed.activities.first)
        let ignored = try play([patch("first", bot: "bot-a", rename)], from: sent)
        XCTAssertEqual(ignored.activities, sent.activities)
        let recovered = try play([card("first", bot: "bot-a", fields: opened)], from: sent)
        try assertCard("first", isSubmitted: true, in: recovered)
    }

    private let unusableSurfaces = [
        #""messages":[],"#, #""messages":[{}],"#,
        #""messages":[{"createSurface":{"surfaceId":"s","components":[{"id":"root","component":"Nope"}]}}],"#
    ]

    private func assertBinding(
        _ id: String, block: String?, bot: String?, in state: AgUiSessionState, _ name: String = "", line: UInt = #line
    ) throws {
        let activity = try XCTUnwrap(state.activities.first { $0.id == "genui:\(id)" }, id)
        XCTAssertEqual(activity.boundBlockId, block, "\(id) \(name)", line: line)
        XCTAssertEqual(activity.boundBotId, bot, "\(id) \(name)", line: line)
    }

    func testARejectedFirstFrameDoesNotClaimItsBlockId() throws {
        for bot in [nil, "bot-a"] {
            for surface in unusableSurfaces {
                let first = card("first", bot: bot, block: "gen_2", fields: surface)
                let again = card("first", bot: bot, block: "gen_3", fields: surface)
                for frames in [[first], [first, again]] {
                    let marker = try play(frames)
                    try assertRejected("first", in: marker, surface)
                    try assertBinding("first", block: nil, bot: bot, in: marker, surface)
                    XCTAssertNotEqual(try block("first", in: marker).id, "gen_2", surface)
                    let updates = [
                        patch("first", bot: bot, rename), partial("first", bot: bot, content: #"{"messages":null}"#)
                    ]
                    for raw in updates {
                        XCTAssertEqual(try play([raw], from: marker).activities, marker.activities, raw)
                    }
                    for blockId in ["gen_1", "gen_2"] {
                        let opened = try play([card("first", bot: bot, block: blockId)], from: marker)
                        try assertCard("first", isSubmitted: false, in: opened, surface)
                        try assertBinding("first", block: blockId, bot: bot, in: opened, surface)
                        XCTAssertEqual(try block("first", in: opened).id, blockId, surface)
                    }
                }
            }
        }
    }

    func testARejectedFrameKeepsTheLastValidBinding() throws {
        for bot in [nil, "bot-a"] {
            let valid = card("first", bot: bot)
            let open = try play([valid])
            var hostile = [
                patch("first", bot: bot, #"{"op":"add","path":"/messages","value":[]}"#),
                partial("first", bot: bot, content: #"{"messages":[]}"#)
            ]
            for surface in unusableSurfaces {
                hostile.append(card("first", bot: bot, fields: surface))
                hostile.append(card("first", bot: bot, block: "gen_2", fields: surface))
            }
            for raw in hostile {
                let closed = try play([raw], from: open)
                try assertRejected("first", in: closed, raw)
                try assertBinding("first", block: "gen_1", bot: bot, in: closed, raw)
                XCTAssertEqual(try block("first", in: closed).id, "gen_1", raw)
                let moved = try play([card("first", bot: bot, block: "gen_2")], from: closed)
                try assertRejected("first", in: moved, raw)
                try assertBinding("first", block: "gen_1", bot: bot, in: moved, raw)
                let recovered = try play([valid], from: moved)
                try assertCard("first", isSubmitted: false, in: recovered, raw)
                try assertBinding("first", block: "gen_1", bot: bot, in: recovered, raw)
            }
        }
    }

    func testARejectedFrameDoesNotGiveAnOwnerlessCardToItsBot() throws {
        let open = try play([card("first")])
        let hostile = [
            card("first", bot: "bot-a", fields: emptySurface),
            partial("first", bot: "bot-a", content: #"{"messages":[]}"#),
            patch("first", bot: "bot-a", #"{"op":"add","path":"/messages","value":[]}"#),
            patch(
                "first", #"{"op":"add","path":"/botId","value":"bot-a"}"#, #"{"op":"add","path":"/messages","value":[]}"#
            )
        ]
        for raw in hostile {
            let closed = try play([raw], from: open)
            try assertRejected("first", in: closed, raw)
            try assertBinding("first", block: "gen_1", bot: nil, in: closed, raw)
            for bot in [nil, "bot-a", "bot-b"] {
                let recovered = try play([card("first", bot: bot)], from: closed)
                try assertCard("first", isSubmitted: false, in: recovered, raw)
                try assertBinding("first", block: "gen_1", bot: bot, in: recovered, raw)
            }
        }
    }

    func testCompetingBotsCannotTakeARejectedFirstFrame() throws {
        let marker = try play([card("first", bot: "bot-a", block: "gen_2", fields: submitted + emptySurface)])
        let foreign = [
            card("first", bot: "bot-b"), card("first", bot: "bot-b", block: "gen_2"),
            card("first"), card("first", block: "gen_2"),
            card("first", bot: "bot-b", fields: emptySurface)
        ]
        for raw in foreign {
            let next = try play([raw], from: marker)
            XCTAssertEqual(next.activities, marker.activities, raw)
            XCTAssertEqual(next.patchFailureCount, marker.patchFailureCount + 1, raw)
            let opened = try play([card("first", bot: "bot-a")], from: next)
            try assertCard("first", isSubmitted: false, in: opened, raw)
            try assertBinding("first", block: "gen_1", bot: "bot-a", in: opened, raw)
        }

        let unowned = try play([card("first", block: "gen_2", fields: emptySurface)])
        let taken = try play([card("first", bot: "bot-b")], from: unowned)
        try assertBinding("first", block: "gen_1", bot: "bot-b", in: taken)
        let late = try play([card("first", bot: "bot-a", block: "gen_2")], from: taken)
        XCTAssertEqual(late.activities, taken.activities)
    }

    func testARejectedFirstFrameNeitherClosesNorInheritsItsDeclaredBlock() throws {
        let marker = card("first", bot: "bot-a", block: "gen_2", fields: submitted + emptySurface)
        let others = [card("second", bot: "bot-a", block: "gen_2"), card("third", bot: "bot-b", block: "gen_2")]
        for frames in [[marker] + others, others + [marker]] {
            let state = try play(frames)
            for id in ["second", "third"] { try assertCard(id, isSubmitted: false, in: state) }
            let sent = try play([card("second", bot: "bot-a", block: "gen_2", fields: submitted)], from: state)
            try assertRejected("first", in: sent)
            try assertBinding("first", block: nil, bot: "bot-a", in: sent)
            try assertCard("third", isSubmitted: false, in: sent)
            for (blockId, isSubmitted) in [("gen_1", false), ("gen_2", true)] {
                let recovered = try play([card("first", bot: "bot-a", block: blockId, fields: opened)], from: sent)
                try assertCard("first", isSubmitted: isSubmitted, in: recovered, blockId)
            }
        }
    }
}
