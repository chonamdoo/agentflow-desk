import AgentFlowDomain
import XCTest

final class ReadAloudScopeTests: XCTestCase {
    private func summary(_ markdown: String) -> String {
        ReadAloudScope.summary.shortened(ReadAloudText.spoken(markdown))
    }

    private func sentence(_ units: Int) -> String {
        String(repeating: "가", count: units - 1) + "."
    }

    func testSummaryKeepsTheFirstTwoSentencesOfALongKoreanAnswer() {
        let long = "첫 문장이에요. 둘째 문장이에요. " + String(repeating: "뒤에 이어지는 설명이에요. ", count: 400)
        XCTAssertEqual(summary(long), "첫 문장이에요. 둘째 문장이에요.")
        XCTAssertEqual(ReadAloudScope.full.shortened(ReadAloudText.spoken(long)), ReadAloudText.spoken(long))
    }

    func testSummaryKeepsTheFirstTwoSentencesOfALongEnglishAnswer() {
        let long = "Is the build green? Yes, it is! " + String(repeating: "More detail follows here. ", count: 40)
        XCTAssertEqual(summary(long), "Is the build green? Yes, it is!")
    }

    func testAnAnswerOfTwoHundredTwentyCharactersIsReadWhole() {
        let exact = "가. 나. " + sentence(214)
        XCTAssertEqual(exact.utf16.count, 220)
        XCTAssertEqual(ReadAloudScope.summary.shortened(exact), exact)
        XCTAssertEqual(ReadAloudScope.summary.shortened(exact + "다"), "가. 나.")
    }

    func testASecondSentenceThatDoesNotFitIsLeftOut() {
        let first = sentence(100)
        XCTAssertEqual(ReadAloudScope.summary.shortened(first + " " + sentence(119)), first + " " + sentence(119))
        XCTAssertEqual(ReadAloudScope.summary.shortened(first + " " + sentence(120)), first)
    }

    func testTextWithoutSentenceMarksIsCutAtASpace() {
        let words = String(repeating: "설명 ", count: 100).trimmingCharacters(in: .whitespaces)
        XCTAssertEqual(summary(words), String(repeating: "설명 ", count: 73).trimmingCharacters(in: .whitespaces))
        let unbroken = String(repeating: "가", count: 300)
        XCTAssertEqual(summary(unbroken), String(repeating: "가", count: 220))
        let earlySpace = "가 " + String(repeating: "나", count: 300)
        XCTAssertEqual(summary(earlySpace), "가 " + String(repeating: "나", count: 218))
    }

    func testEmojiCountAsTwoCharactersAndAreNeverCutInHalf() {
        XCTAssertEqual(summary(String(repeating: "😀", count: 110)), String(repeating: "😀", count: 110))
        XCTAssertEqual(summary(String(repeating: "😀", count: 200)), String(repeating: "😀", count: 110))
        XCTAssertEqual(summary("가" + String(repeating: "😀", count: 200)), "가" + String(repeating: "😀", count: 109))
        let marked = "좋아요 😀! 됐어요 🎉. " + String(repeating: "😀", count: 200)
        XCTAssertEqual(summary(marked), "좋아요 😀! 됐어요 🎉.")
    }

    func testAnUnknownProvidersThinkingIsLeftOutBeforeTheSummaryIsTaken() {
        let answer = "<think>몰래 따져 봄. 더 따져 봄.</think>첫 문장이에요. 둘째 문장이에요. "
            + String(repeating: "뒤에 이어지는 설명이에요. ", count: 40)
        XCTAssertEqual(summary(answer), "첫 문장이에요. 둘째 문장이에요.")
    }

    func testAMissingOrUnknownSavedValueMeansSummary() throws {
        let name = "read-aloud-scope-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { UserDefaults.standard.removePersistentDomain(forName: name) }
        XCTAssertEqual(ReadAloudScope.saved(in: defaults), .summary)
        defaults.set("headline", forKey: ReadAloudScope.key)
        XCTAssertEqual(ReadAloudScope.saved(in: defaults), .summary)
        defaults.set(ReadAloudScope.full.rawValue, forKey: ReadAloudScope.key)
        let reopened = try XCTUnwrap(UserDefaults(suiteName: name))
        XCTAssertEqual(ReadAloudScope.saved(in: reopened), .full)
        XCTAssertEqual(ReadAloudScope.allCases.map(\.label), ["요약만", "전체"])
    }
}
