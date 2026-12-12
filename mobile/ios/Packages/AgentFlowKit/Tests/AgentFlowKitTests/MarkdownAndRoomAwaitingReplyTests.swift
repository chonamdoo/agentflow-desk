@testable import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class MarkdownAndRoomAwaitingReplyTests: XCTestCase {
    func testInlineParsesBoldCodeAndLinks() {
        XCTAssertEqual(MarkdownInlineParser.spans("앞 **굵게** 그리고 `code()` 끝"), [
            MarkdownInlineSpan(text: "앞 "),
            MarkdownInlineSpan(text: "굵게", isBold: true),
            MarkdownInlineSpan(text: " 그리고 "),
            MarkdownInlineSpan(text: "code()", isCode: true),
            MarkdownInlineSpan(text: " 끝")
        ])
        XCTAssertEqual(
            MarkdownInlineParser.spans("*기울임* [링크](https://x.y) ~~취소~~ \\*"),
            [
                MarkdownInlineSpan(text: "*기울임* "),
                MarkdownInlineSpan(text: "링크", linkURL: URL(string: "https://x.y")),
                MarkdownInlineSpan(text: " ~~취소~~ \\*")
            ]
        )
        XCTAssertEqual(
            MarkdownInlineParser.spans(
                "참고 **[위키](https://en.wikipedia.org/wiki/Swift_(language))** 및 [파일](Sources/App.swift) [main.rs](main.rs:42) [app.ts](app.ts:10:4) `[코드](https://a.b)` [위험](javascript:alert(1))"
            ),
            [
                MarkdownInlineSpan(text: "참고 "),
                MarkdownInlineSpan(
                    text: "위키",
                    isBold: true,
                    linkURL: URL(string: "https://en.wikipedia.org/wiki/Swift_(language)")
                ),
                MarkdownInlineSpan(text: " 및 파일 main.rs app.ts "),
                MarkdownInlineSpan(text: "[코드](https://a.b)", isCode: true),
                MarkdownInlineSpan(text: " [위험](javascript:alert(1))")
            ]
        )
    }

    func testInlineUnclosedMarkersStayLiteral() {
        XCTAssertEqual(MarkdownInlineParser.spans("**닫히지 않은 굵게"), [MarkdownInlineSpan(text: "**닫히지 않은 굵게")])
        XCTAssertEqual(MarkdownInlineParser.spans("`열린 코드"), [MarkdownInlineSpan(text: "`열린 코드")])
        XCTAssertEqual(MarkdownInlineParser.spans("[닫히지 않은](https://x.y"), [MarkdownInlineSpan(text: "[닫히지 않은](https://x.y")])
        XCTAssertEqual(MarkdownInlineParser.spans("[](https://x.y) [빈대상]()"), [MarkdownInlineSpan(text: "[](https://x.y) [빈대상]()")])
        XCTAssertEqual(MarkdownInlineParser.spans("첫 줄\n  둘째 줄"), [MarkdownInlineSpan(text: "첫 줄\n  둘째 줄")])
    }

    func testMentionsHighlightedOutsideCodeOnly() {
        let text = "@리서처 확인 후 `@coder` 와 **@writer** 에게"
        XCTAssertEqual(MarkdownInlineParser.spans(text, highlightsMentions: true), [
            MarkdownInlineSpan(text: "@리서처", isMention: true),
            MarkdownInlineSpan(text: " 확인 후 "),
            MarkdownInlineSpan(text: "@coder", isCode: true),
            MarkdownInlineSpan(text: " 와 "),
            MarkdownInlineSpan(text: "@writer", isBold: true, isMention: true),
            MarkdownInlineSpan(text: " 에게")
        ])
        XCTAssertFalse(MarkdownInlineParser.spans(text).contains { $0.isMention })
    }

    func testAttributedStringCarriesBoldCodeAndMentionStyles() {
        let palette = AgentFlowPalette.dark
        let attributed = MarkdownInlineParser.attributed(
            MarkdownInlineParser.spans("**굵게** `코드` @봇 [문서](https://example.com/docs)", highlightsMentions: true),
            palette: palette
        )
        XCTAssertEqual(String(attributed.characters), "굵게 코드 @봇 문서")
        let runs = attributed.runs.map { (String(attributed[$0.range].characters), $0) }
        let bold = runs.first { $0.0 == "굵게" }?.1
        let code = runs.first { $0.0 == "코드" }?.1
        let mention = runs.first { $0.0 == "@봇" }?.1
        let link = runs.first { $0.0 == "문서" }?.1
        XCTAssertEqual(bold?.inlinePresentationIntent, .stronglyEmphasized)
        XCTAssertEqual(code?.inlinePresentationIntent, .code)
        XCTAssertEqual(code?[AttributeScopes.SwiftUIAttributes.BackgroundColorAttribute.self], palette.s2)
        XCTAssertEqual(mention?[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self], palette.running)
        XCTAssertEqual(link?.link, URL(string: "https://example.com/docs"))
        XCTAssertEqual(link?[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self], palette.running)
    }

    func testBlocksHeadingsIncludingIndentedAndListsWithAllMarkers() {
        let source = """
        # 요약
          ## 들여쓴 제목
        ### 세부

        첫 문단 첫 줄
        첫 문단 둘째 줄

        - 하나
        * 둘
          - 하위
        1. 첫째
        2) 둘째

        #### 네 단계는 문단
        #붙은샵
        """
        XCTAssertEqual(MarkdownBlockParser.parse(source), [
            .heading(level: 1, text: "요약"),
            .heading(level: 2, text: "들여쓴 제목"),
            .heading(level: 3, text: "세부"),
            .paragraph("첫 문단 첫 줄\n첫 문단 둘째 줄"),
            .list([
                MarkdownListItem(marker: "•", text: "하나", depth: 0),
                MarkdownListItem(marker: "•", text: "둘", depth: 0),
                MarkdownListItem(marker: "•", text: "하위", depth: 1),
                MarkdownListItem(marker: "1.", text: "첫째", depth: 0),
                MarkdownListItem(marker: "2)", text: "둘째", depth: 0)
            ]),
            .paragraph("#### 네 단계는 문단\n#붙은샵")
        ])
    }

    func testLineEndingsNormalizedIncludingLoneCarriageReturn() {
        XCTAssertEqual(MarkdownBlockParser.parse("# 제목\r\n- 하나\r- 둘\r\r끝"), [
            .heading(level: 1, text: "제목"),
            .list([
                MarkdownListItem(marker: "•", text: "하나"),
                MarkdownListItem(marker: "•", text: "둘")
            ]),
            .paragraph("끝")
        ])
    }

    func testBoldLineAndRuleAreNotListOrTable() {
        XCTAssertEqual(MarkdownBlockParser.parse("**중요** 안내\n---"), [.paragraph("**중요** 안내\n---")])
    }

    func testTableRequiresSeparatorOnSecondLineAndKeepsLaterRows() {
        let source = """
        앞 문단
        | 이름 | 상태 |
        |:---|---:|
        | 리서처 | **완료** |
        |---|---|
        | 코더 |
        뒤 문단
        """
        XCTAssertEqual(MarkdownBlockParser.parse(source), [
            .paragraph("앞 문단"),
            .table(header: ["이름", "상태"], rows: [["리서처", "**완료**"], ["---", "---"], ["코더"]]),
            .paragraph("뒤 문단")
        ])
    }

    func testTableWithoutSeparatorStaysParagraph() {
        XCTAssertEqual(
            MarkdownBlockParser.parse("| a | b |\n| 1 | 2 |"),
            [.paragraph("| a | b |\n| 1 | 2 |")]
        )
        XCTAssertEqual(MarkdownBlockParser.parse("| 한 줄짜리 | 표"), [.paragraph("| 한 줄짜리 | 표")])
        XCTAssertEqual(
            MarkdownBlockParser.parse("문단 시작\n| a | b |\n|---|---|\n| 1 | 2 |"),
            [.paragraph("문단 시작"), .table(header: ["a", "b"], rows: [["1", "2"]])]
        )
    }

    func testTableCellsHonorEscapedPipeAndPipeInsideCode() {
        XCTAssertEqual(
            MarkdownBlockParser.parse("| 식 | 설명 |\n| --- | --- |\n| `a | b` | x \\| y |"),
            [.table(header: ["식", "설명"], rows: [["`a | b`", "x | y"]])]
        )
    }

    func testFencedCodeKeepsLinesAndUnclosedFenceRunsToEnd() {
        XCTAssertEqual(MarkdownBlockParser.parse("```swift\n- not a list\n  # not heading\n```\n끝"), [
            .code("- not a list\n  # not heading"),
            .paragraph("끝")
        ])
        XCTAssertEqual(MarkdownBlockParser.parse("앞\n```\n| a |\n|---|\n**x**"), [
            .paragraph("앞"),
            .code("| a |\n|---|\n**x**")
        ])
    }

    func testTableCardsMapHeaderLabelsAndUnevenRows() {
        XCTAssertEqual(
            MarkdownTableCards.cards(
                header: ["이름", "", "상태"],
                rows: [["리서처", "a", "완료"], ["코더"], ["x", "y", "z", "w"]]
            ),
            [
                [
                    MarkdownTableField(label: "이름", value: "리서처"),
                    MarkdownTableField(label: "2", value: "a"),
                    MarkdownTableField(label: "상태", value: "완료")
                ],
                [MarkdownTableField(label: "이름", value: "코더")],
                [
                    MarkdownTableField(label: "이름", value: "x"),
                    MarkdownTableField(label: "2", value: "y"),
                    MarkdownTableField(label: "상태", value: "z"),
                    MarkdownTableField(label: "4", value: "w")
                ]
            ]
        )
    }

    func testTableCardsHeaderOnlyTableBecomesOneNumberedCard() {
        XCTAssertEqual(
            MarkdownTableCards.cards(header: ["이름", "상태"], rows: []),
            [[MarkdownTableField(label: "1", value: "이름"), MarkdownTableField(label: "2", value: "상태")]]
        )
        XCTAssertEqual(
            MarkdownBlockParser.parse("| 이름 | 상태 |\n|---|---|"),
            [.table(header: ["이름", "상태"], rows: [])]
        )
    }

    func testTableCardLabelsArePlainTextWithMarkersStripped() {
        XCTAssertEqual(
            MarkdownTableCards.cards(header: ["**이름**", "`code` @봇", "** **"], rows: [["a", "b", "c"]]),
            [[
                MarkdownTableField(label: "이름", value: "a"),
                MarkdownTableField(label: "code @봇", value: "b"),
                MarkdownTableField(label: "3", value: "c")
            ]]
        )
    }

    func testCellSplitTreatsUnpairedBacktickAsLiteralAndKeepsEscapeInsideCode() {
        XCTAssertEqual(MarkdownBlockParser.cells(in: "| a`b | c |"), ["a`b", "c"])
        XCTAssertEqual(MarkdownBlockParser.cells(in: "| `x \\| y` | p \\| q |"), ["`x \\| y`", "p | q"])
    }

    func testListIndentCountsAllLeadingSpacesAndTabs() {
        XCTAssertEqual(MarkdownBlockParser.parse("- 하나\n\t\t- 탭 둘\n \t- 혼합\n-\t탭 구분"), [
            .list([
                MarkdownListItem(marker: "•", text: "하나", depth: 0),
                MarkdownListItem(marker: "•", text: "탭 둘", depth: 1),
                MarkdownListItem(marker: "•", text: "혼합", depth: 1),
                MarkdownListItem(marker: "•", text: "탭 구분", depth: 0)
            ])
        ])
        XCTAssertEqual(MarkdownBlockParser.parse("#\t탭 제목\n-없음"), [
            .heading(level: 1, text: "탭 제목"),
            .paragraph("-없음")
        ])
    }

    func testRenderCacheBypassesTextsLongerThanLimit() {
        XCTAssertEqual(MarkdownRenderCache.maxCacheableCharacters, 16_000)
        XCTAssertTrue(MarkdownRenderCache.isCacheable(String(repeating: "가", count: 16_000)))
        XCTAssertFalse(MarkdownRenderCache.isCacheable(String(repeating: "가", count: 16_001)))

        let cache = MarkdownRenderCache(capacity: 4)
        let longKey = MarkdownRenderCache.Key(text: String(repeating: "a", count: 16_001), highlightsMentions: false, isDark: true)
        var builds = 0
        _ = cache.rendered(for: longKey) { builds += 1; return [] }
        _ = cache.rendered(for: longKey) { builds += 1; return [] }
        XCTAssertEqual(builds, 2)

        let shortKey = MarkdownRenderCache.Key(text: "짧은 글", highlightsMentions: false, isDark: true)
        _ = cache.rendered(for: shortKey) { builds += 1; return [] }
        _ = cache.rendered(for: shortKey) { builds += 1; return [] }
        XCTAssertEqual(builds, 3)
    }

    @MainActor
    func testBotProseCardAndRoomBotBodyRouteThroughMarkdownParser() {
        let source = "# 제목\n- 항목 @bot\n| a | b |\n|---|---|\n| 1 | 2 |"
        let expected = MarkdownBlockParser.parse(source)
        XCTAssertEqual(expected.count, 3)

        let prose = BotProseCard(agentName: "봇", text: source).bodyMarkdown(palette: .dark)
        XCTAssertEqual(prose.blocks, expected)
        XCTAssertFalse(prose.highlightsMentions)

        let roomBody = RoomDetailView.botMessageBody(source, palette: .dark)
        XCTAssertEqual(roomBody.blocks, expected)
        XCTAssertTrue(roomBody.highlightsMentions)
    }

    private func room(state: String) -> RoomSummary {
        RoomSummary(
            id: "room-1",
            name: "검토",
            mode: "coordinator",
            state: state,
            memberCount: 2,
            maxHops: 4,
            activeChainId: "chain-1",
            members: ["bot-a", "bot-b"]
        )
    }

    private let sentAt = Date(timeIntervalSince1970: 1_764_200_000)

    private func awaitingState(_ reducer: RoomDetailReducer) -> RoomDetailState {
        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-1")).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "COMPLETED"))).state
        state = reducer.reduce(state: state, intent: .updateComposer("질문")).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: sentAt)).state
        XCTAssertFalse(state.isAwaitingReply)
        state = reducer.reduce(state: state, intent: .messageSent(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)
        return state
    }

    func testAwaitingReplySetOnSendUnlessReturnedRoomIsHaltedOrArchived() {
        let reducer = RoomDetailReducer()
        XCTAssertTrue(awaitingState(reducer).isAwaitingReply)

        func sent(returning state: String) -> RoomDetailState {
            let draft = RoomDetailState(roomId: "room-1", composerText: "질문")
            XCTAssertTrue(reducer.reduce(state: draft, intent: .sendMessage(now: sentAt)).effects.isEmpty)
            let loaded = reducer.reduce(state: draft, intent: .loaded(room(state: "IDLE"))).state
            let next = reducer.reduce(state: loaded, intent: .sendMessage(now: sentAt)).state
            return reducer.reduce(state: next, intent: .messageSent(room(state: state))).state
        }
        XCTAssertEqual(sent(returning: "COMPLETED").awaitingReplySince, sentAt)
        XCTAssertEqual(sent(returning: "IDLE").awaitingReplySince, sentAt)
        XCTAssertNil(sent(returning: "HALTED").awaitingReplySince)
        XCTAssertNil(sent(returning: "STOPPED").awaitingReplySince)
        XCTAssertNil(sent(returning: "ARCHIVED").awaitingReplySince)
    }

    func testAwaitingReplyClearedByProgressBotMessageAndTerminalEvents() {
        let reducer = RoomDetailReducer()
        let t0 = sentAt.addingTimeInterval(5)

        let progressed = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomProgress(RoomProgressEvent(roomId: "room-1", chainId: "chain-1", botId: "bot-a", label: "분석 중")), receivedAt: t0)
        ).state
        XCTAssertFalse(progressed.isAwaitingReply)
        XCTAssertNotNil(progressed.liveProgress)

        let userEcho = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomMessage(roomId: "room-1", chainId: "chain-1", state: "TURN_ACTIVE", turnSeq: 2, message: RoomMessage(messageId: "u1", roomId: "room-1", senderRole: .user, content: "질문")), receivedAt: t0)
        ).state
        XCTAssertTrue(userEcho.isAwaitingReply)

        let replied = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomMessage(roomId: "room-1", chainId: "chain-1", state: "TURN_ACTIVE", turnSeq: 2, message: RoomMessage(messageId: "a1", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-a", content: "답변")), receivedAt: t0)
        ).state
        XCTAssertFalse(replied.isAwaitingReply)

        let completed = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomCompleted(roomId: "room-1", chainId: "chain-1", state: "COMPLETED", turnSeq: 3, hopCount: 1), receivedAt: t0)
        ).state
        XCTAssertFalse(completed.isAwaitingReply)

        let halted = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomHalted(roomId: "room-1", state: "HALTED", chainId: "chain-1", reason: "stopped_by_owner"), receivedAt: t0)
        ).state
        XCTAssertFalse(halted.isAwaitingReply)

        let ownerTurn = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomUpdated(RoomSummaryPatch(roomId: "room-1", state: "AWAITING_OWNER")), receivedAt: t0)
        ).state
        XCTAssertFalse(ownerTurn.isAwaitingReply)

        let stopped = reducer.reduce(state: awaitingState(reducer), intent: .roomStopped(room(state: "STOPPED"))).state
        XCTAssertFalse(stopped.isAwaitingReply)

        let failed = reducer.reduce(state: awaitingState(reducer), intent: .sendFailed("전송 실패")).state
        XCTAssertFalse(failed.isAwaitingReply)
    }

    func testRefreshWhileRunningKeepsAwaitingReplyAndArrivedProgress() {
        let reducer = RoomDetailReducer()
        let t0 = sentAt.addingTimeInterval(5)

        var state = reducer.reduce(state: awaitingState(reducer), intent: .refresh).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)

        state = reducer.reduce(
            state: state,
            intent: .realtimeEvent(.roomProgress(RoomProgressEvent(roomId: "room-1", chainId: "chain-1", botId: "bot-a", label: "분석 중")), receivedAt: t0)
        ).state
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.liveProgress?.label, "분석 중")
        XCTAssertFalse(state.isAwaitingReply)

        state = reducer.reduce(state: awaitingState(reducer), intent: .loaded(room(state: "COMPLETED"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)
        XCTAssertNil(state.liveProgress)
    }

    func testLoadedSnapshotClearsAwaitingOnlyWhenBotRepliedAfterLastUserMessage() {
        let reducer = RoomDetailReducer()
        func snapshot(_ roles: [RoomSenderRole]) -> RoomSummary {
            RoomSummary(
                id: "room-1",
                name: "검토",
                mode: "coordinator",
                state: "TURN_ACTIVE",
                memberCount: 2,
                maxHops: 4,
                activeChainId: "chain-1",
                members: ["bot-a", "bot-b"],
                messages: roles.enumerated().map { index, role in
                    RoomMessage(
                        messageId: "m\(index)",
                        roomId: "room-1",
                        senderRole: role,
                        senderBotId: role == .assistant ? "bot-a" : nil,
                        content: "내용"
                    )
                }
            )
        }

        let pending = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.assistant, .user]))).state
        XCTAssertEqual(pending.awaitingReplySince, sentAt)

        let systemOnly = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.user, .system]))).state
        XCTAssertEqual(systemOnly.awaitingReplySince, sentAt)

        let replied = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.user, .assistant]))).state
        XCTAssertNil(replied.awaitingReplySince)

        let halted = reducer.reduce(state: awaitingState(reducer), intent: .loaded(room(state: "HALTED"))).state
        XCTAssertNil(halted.awaitingReplySince)
    }

    func testAwaitingReplyHardCapHidesAndTimeoutClearsOnlyMatchingWait() {
        let reducer = RoomDetailReducer()
        let state = awaitingState(reducer)
        let cap = RoomDetailState.awaitingReplyTimeoutSeconds
        XCTAssertEqual(cap, 600)
        XCTAssertTrue(state.showsAwaitingReply(at: sentAt.addingTimeInterval(cap - 1)))
        XCTAssertFalse(state.showsAwaitingReply(at: sentAt.addingTimeInterval(cap)))

        let stale = reducer.reduce(state: state, intent: .awaitingReplyTimedOut(since: sentAt.addingTimeInterval(-1))).state
        XCTAssertEqual(stale.awaitingReplySince, sentAt)

        let timedOut = reducer.reduce(state: state, intent: .awaitingReplyTimedOut(since: sentAt)).state
        XCTAssertNil(timedOut.awaitingReplySince)
        XCTAssertFalse(timedOut.showsAwaitingReply(at: sentAt.addingTimeInterval(1)))
    }

    func testAwaitingReplyCardIsGenericAndTurnsLateAfterThreshold() {
        let threshold = WorkingElapsedFormatter.lateSilenceThresholdSeconds

        let running = RoomAwaitingReplyCard.model(roomId: "room-1", elapsedSeconds: threshold - 1)
        XCTAssertTrue(running.isPlain)
        XCTAssertNil(running.botName)
        XCTAssertNil(running.botIdentity)
        XCTAssertEqual(running.state, .running)
        XCTAssertEqual(running.liveHeartbeatLabel, "응답 준비 중…")
        XCTAssertEqual(running.steps.map(\.label), ["응답 준비 중…"])
        XCTAssertNil(running.note)

        let late = RoomAwaitingReplyCard.model(roomId: "room-1", elapsedSeconds: threshold + 5)
        XCTAssertEqual(late.state, .late)
        XCTAssertNil(late.liveHeartbeatLabel)
        XCTAssertEqual(late.note, .lateSilence(seconds: Int(threshold) + 5))
    }
}
