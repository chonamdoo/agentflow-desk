import AgentFlowDomain
import XCTest

final class ReadAloudPolicyTests: XCTestCase {
    private let old = SpokenAnswer(id: "a1", markdown: "전에 받은 답")
    private let new = SpokenAnswer(id: "a2", markdown: "새 답")
    private let next = SpokenAnswer(id: "a3", markdown: "그다음 답")

    private func bot(
        _ id: String, _ role: BotChatRole, _ phase: BotMessagePhase = .done, isFinal: Bool? = nil
    ) -> BotChatMessage {
        BotChatMessage(messageId: id, role: role, content: id, phase: phase, isFinal: isFinal)
    }

    private func opened(_ there: [SpokenAnswer]) -> FinishedAnswers {
        var answers = FinishedAnswers()
        XCTAssertEqual(answers.next(loaded: true, loads: 0, answers: []), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 1, answers: there), [])
        return answers
    }

    func testWhatWasThereOnTheFirstServerLoadStaysSilent() {
        var answers = opened([old])
        XCTAssertEqual(answers.next(loaded: true, loads: 2, answers: [old]), [])
    }

    func testWhatWasKeptOnTheScreenBeforeTheFirstLoadIsNotJudged() {
        var answers = FinishedAnswers()
        XCTAssertEqual(answers.next(loaded: true, loads: 3, answers: [old]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 3, answers: [old, new]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 4, answers: [old, new]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 5, answers: [old, new, next]), [next])
    }

    func testNothingIsJudgedWhileTheScreenShowsAnotherConversation() {
        var answers = FinishedAnswers()
        XCTAssertEqual(answers.next(loaded: false, loads: 7, answers: [old]), [])
        XCTAssertEqual(answers.next(loaded: false, loads: 8, answers: [old]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 8, answers: [new]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 9, answers: [new, next]), [next])
    }

    func testEachNewAnswerIsReadOnceInOrder() {
        var answers = opened([old])
        XCTAssertEqual(answers.next(loaded: true, loads: 2, answers: [old, new, next]), [new, next])
        XCTAssertEqual(answers.next(loaded: true, loads: 3, answers: [old, new, next]), [])
    }

    func testAnswersSavedWhileStoppingAndOnTheLoadAfterAreNotRead() {
        var answers = opened([])
        XCTAssertEqual(answers.next(loaded: true, loads: 1, stopped: true, answers: []), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 1, answers: []), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 2, answers: [old]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 3, answers: [old, new]), [new])
    }

    func testAnotherConversationStartsFresh() {
        var answers = FinishedAnswers()
        XCTAssertFalse(answers.enter("x"))
        XCTAssertEqual(answers.next(loaded: true, loads: 0, answers: []), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 1, answers: []), [])
        XCTAssertFalse(answers.enter(nil))
        XCTAssertFalse(answers.enter("x"))
        XCTAssertTrue(answers.enter("y"))
        XCTAssertEqual(answers.next(loaded: true, loads: 1, answers: [new]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 2, answers: [new]), [])
    }

    func testUnfinishedAndFailedBotAnswersAreNotAnswersYet() {
        let messages = [
            bot("q", .user), bot("done", .assistant), bot("pending", .assistant, .pending),
            bot("open", .assistant, .unknown, isFinal: false), bot("failed", .assistant, .failed)
        ]
        XCTAssertEqual(SpokenAnswer.all(in: messages).map(\.id), ["done"])
    }

    func testAProjectErrorIsNotAnAnswer() {
        let asked = ProjectSessionMessage(id: "q", role: .user, content: "q")
        let failed = ProjectSessionMessage(id: "e", role: .system, content: "실패", isError: true)
        let answered = ProjectSessionMessage(id: "a", role: .assistant, content: "답")
        XCTAssertEqual(SpokenAnswer.all(in: [asked, failed]), [])
        XCTAssertEqual(SpokenAnswer.all(in: [asked, answered, failed]).map(\.id), ["a"])
    }

    func testTextBetweenLessThanAndGreaterThanSignsIsKept() {
        for text in [
            "a < b 이고 c -> d 예요.",
            "3 < 5 이고 7 > 2 예요.",
            "값이 < 기준이면 낮아요. 기준보다 값이 > 크면 높아요.",
            "x<y. z>w 예요."
        ] {
            XCTAssertEqual(ReadAloudText.spoken(text), text)
        }
        XCTAssertEqual(ReadAloudText.spoken("<br/>줄<span class=\"x\">바꿈</span><!-- 숨김 -->"), "줄 바꿈")
        XCTAssertEqual(ReadAloudText.spoken("보기 <https://example.com/a> 예요."), "보기 예요.")
    }

    func testAThinkingBlockThatOnlyClosesIsNotSpoken() {
        XCTAssertEqual(ReadAloudText.spoken("몰래 따져 봄.\n더 따져 봄.</think>답이에요."), "답이에요.")
    }

    func testAnUnclosedCodeFenceInsideAThinkingBlockDoesNotHideTheAnswer() {
        XCTAssertEqual(ReadAloudText.spoken("<think>\n```\nrm -rf x\n</think>\n답이에요."), "답이에요.")
    }

    func testAThinkTagNamedInCodeDoesNotHideTheRest() {
        XCTAssertEqual(
            ReadAloudText.spoken("`<think>`는 여는 표시예요. 다음 문장이에요."),
            "<think>는 여는 표시예요. 다음 문장이에요."
        )
        XCTAssertEqual(ReadAloudText.spoken("앞이에요.\n```\n</think>\n```\n뒤예요."), "앞이에요. 뒤예요.")
    }

    func testAnUnclosedCodeFenceInTheMiddleOfALineIsNotSpoken() {
        XCTAssertEqual(ReadAloudText.spoken("설명이에요. ```rm -rf x"), "설명이에요.")
    }

    func testCodeTablesAndMarksAreNotSpoken() {
        let markdown = "## 결과\n- **신청 화면**을 [고쳤어요](https://example.com).\n```kotlin\nval x = 1\n```\n| 가 | 나 |\n`run`은 그대로예요."
        XCTAssertEqual(ReadAloudText.spoken(markdown), "결과 신청 화면을 고쳤어요. run은 그대로예요.")
    }

    func testAnUnclosedOrTildeCodeBlockIsNotSpoken() {
        XCTAssertEqual(ReadAloudText.spoken("설명이에요.\n```\nrm -rf x"), "설명이에요.")
        XCTAssertEqual(ReadAloudText.spoken("앞이에요.\n~~~\nrm -rf x\n~~~\n뒤예요."), "앞이에요. 뒤예요.")
    }

    func testAThinkingBlockFromALocalModelIsNotSpoken() {
        XCTAssertEqual(ReadAloudText.spoken("<think>몰래 따져 봄. 더 따져 봄.</think>답이에요."), "답이에요.")
        XCTAssertEqual(ReadAloudText.spoken("앞이에요.\n<thinking>끝나지 않은 생각"), "앞이에요.")
    }

    func testALongAnswerIsReadToTheEnd() {
        let long = String(repeating: "이어지는 설명이에요. ", count: 600) + "마지막 문장이에요."
        XCTAssertGreaterThan(long.count, 5_000)
        XCTAssertEqual(ReadAloudText.spoken(long), long)
    }

    func testNestedFencedIndentedAndPreCodeBlocksAreNotSpoken() {
        let nested = "앞이에요.\n````markdown\n```kotlin\nval secret = 1\n```\n````\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(nested), "앞이에요. 뒤예요.")

        let nestedTilde = "앞이에요.\n~~~~~\n~~~\nsecret\n~~~\n~~~~~\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(nestedTilde), "앞이에요. 뒤예요.")

        let indented = "앞이에요.\n    let secret = 1\n\tlet secret2 = 2\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(indented), "앞이에요. 뒤예요.")

        let nestedList = "앞이에요.\n- 항목\n    - 하위 항목"
        XCTAssertEqual(ReadAloudText.spoken(nestedList), "앞이에요. 항목 하위 항목")

        let preCode = "앞이에요.\n<pre><code class=\"swift\">\nlet secret = 1\n</code></pre>\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(preCode), "앞이에요. 뒤예요.")

        let unclosedPre = "앞이에요.\n<pre><code>let secret = 1"
        XCTAssertEqual(ReadAloudText.spoken(unclosedPre), "앞이에요.")

        let inlineFence = "앞이에요. ```val secret = 1``` 뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(inlineFence), "앞이에요. 뒤예요.")

        let numberedIndentedFence = "1. 예시예요.\n    ```swift\n    let secret = 1\n    ```\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(numberedIndentedFence), "예시예요. 뒤예요.")

        let blockquoteFence = "> 앞이에요.\n> ```\n> rm -rf /\n> ```\n> 뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(blockquoteFence), "앞이에요. 뒤예요.")

        let quotedLineInsidePlainFence = "앞이에요.\n```\n> ```\nlet secret = 1\n```\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(quotedLineInsidePlainFence), "앞이에요. 뒤예요.")

        let indentedLineInsidePlainFence = "앞이에요.\n```\n    ```\nlet secret = 1\n```\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(indentedLineInsidePlainFence), "앞이에요. 뒤예요.")

        let indentedTwoSpaceOpeningFence = "앞이에요.\n  ```\n    ```\nlet secret = 1\n  ```\n뒤예요."
        XCTAssertEqual(ReadAloudText.spoken(indentedTwoSpaceOpeningFence), "앞이에요. 뒤예요.")
    }

    func testAnswersLoadedAfterReconnectResyncAreNotRead() {
        var answers = opened([old])
        XCTAssertEqual(answers.next(loaded: true, loads: 1, resync: 1, answers: [old]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 2, resync: 1, answers: [old, new]), [])
        XCTAssertEqual(answers.next(loaded: true, loads: 3, resync: 1, answers: [old, new, next]), [next])

        var coalesced = opened([old])
        XCTAssertEqual(coalesced.next(loaded: true, loads: 2, resync: 1, answers: [old, new]), [])
        XCTAssertEqual(coalesced.next(loaded: true, loads: 3, resync: 1, answers: [old, new, next]), [])
        XCTAssertEqual(coalesced.next(loaded: true, loads: 4, resync: 1, answers: [old, new, next, SpokenAnswer(id: "a4", markdown: "넷째 답")]), [SpokenAnswer(id: "a4", markdown: "넷째 답")])

        var staleDuringResync = opened([old])
        XCTAssertEqual(staleDuringResync.next(loaded: true, loads: 1, stopped: true, resync: 1, answers: [old]), [])
        XCTAssertEqual(staleDuringResync.next(loaded: true, loads: 2, stopped: true, resync: 1, answers: [old]), [])
        XCTAssertEqual(staleDuringResync.next(loaded: true, loads: 2, stopped: false, resync: 1, answers: [old]), [])
        XCTAssertEqual(staleDuringResync.next(loaded: true, loads: 3, stopped: false, resync: 1, answers: [old, new]), [])
        XCTAssertEqual(staleDuringResync.next(loaded: true, loads: 4, stopped: false, resync: 1, answers: [old, new, next]), [next])
    }
}
