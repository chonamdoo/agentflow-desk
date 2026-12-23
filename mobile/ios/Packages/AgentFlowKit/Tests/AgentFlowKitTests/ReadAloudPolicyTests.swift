import AgentFlowDomain
import XCTest

final class ReadAloudPolicyTests: XCTestCase {
    private let old = SpokenAnswer(id: "a1", markdown: "전에 받은 답")
    private let new = SpokenAnswer(id: "a2", markdown: "새 답")

    private func bot(_ id: String, _ role: BotChatRole, _ phase: BotMessagePhase = .done) -> BotChatMessage {
        BotChatMessage(messageId: id, role: role, content: id, phase: phase)
    }

    func testAnAnswerThatWasAlreadyThereStaysSilent() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old))
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old))
    }

    func testANewAnswerIsReadOnceAfterTheTurnEnds() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old))
        XCTAssertNil(answers.next(loaded: true, answering: true, answer: nil))
        XCTAssertNil(answers.next(loaded: true, answering: true, answer: new))
        XCTAssertEqual(answers.next(loaded: true, answering: false, answer: new), new)
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: new))
    }

    func testOpeningAChatThatIsStillAnsweringReadsThatAnswer() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: true, answer: new))
        XCTAssertEqual(answers.next(loaded: true, answering: false, answer: new), new)
    }

    func testASavedListThatFillsInLaterStaysSilent() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old))
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: new))
    }

    func testTheServersDoneNoticeReadsAnAnswerThatNeverShowedAsBeingWritten() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old))
        XCTAssertEqual(answers.next(loaded: true, answering: false, answer: new, announced: "a2"), new)
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: new, announced: "a2"))
    }

    func testADoneNoticeDoesNotReadTheAnswerThatWasThereOnOpen() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: old, announced: "a1"))
    }

    func testSendingBeforeTheConversationLoadsStillReadsTheReply() {
        var answers = FinishedAnswers()
        XCTAssertNil(answers.next(loaded: false, sending: true, answering: false, answer: nil))
        XCTAssertEqual(answers.next(loaded: true, answering: false, answer: new), new)
    }

    func testAnotherConversationStartsFresh() {
        var answers = FinishedAnswers()
        XCTAssertFalse(answers.enter("x"))
        XCTAssertNil(answers.next(loaded: true, answering: true, answer: nil))
        XCTAssertFalse(answers.enter(nil))
        XCTAssertFalse(answers.enter("x"))
        XCTAssertTrue(answers.enter("y"))
        XCTAssertNil(answers.next(loaded: true, answering: false, answer: new))
    }

    func testUnfinishedFailedAndStoppedBotAnswersAreNotRead() {
        XCTAssertNil(SpokenAnswer.latest(in: [bot("q", .user), bot("a", .assistant, .pending)]))
        XCTAssertNil(SpokenAnswer.latest(in: [bot("q", .user), bot("a", .assistant, .failed)]))
        XCTAssertNil(SpokenAnswer.latest(in: [bot("q", .user), bot("a", .assistant), bot("q2", .user)]))
        XCTAssertEqual(SpokenAnswer.latest(in: [bot("q", .user), bot("a", .assistant)])?.id, "a")
    }

    func testSessionErrorsAreNotRead() {
        let asked = ProjectSessionMessage(id: "q", role: .user, content: "q")
        let failed = ProjectSessionMessage(id: "e", role: .assistant, content: "실패", isError: true)
        let answered = ProjectSessionMessage(id: "a", role: .assistant, content: "답")
        XCTAssertNil(SpokenAnswer.latest(in: [asked, failed]))
        XCTAssertEqual(SpokenAnswer.latest(in: [asked, answered])?.id, "a")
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
}
