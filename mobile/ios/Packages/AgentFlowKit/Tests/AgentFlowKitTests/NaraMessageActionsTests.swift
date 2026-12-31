@testable import AgentFlowDesignSystem
import XCTest

@MainActor
final class NaraMessageActionsTests: XCTestCase {
    func testAttachmentOnlyUserMessageHidesCopyAndBodyOnlyCopyExcludesSummary() {
        XCTAssertNil(
            NaraMessageActionPolicy.userCopyText(
                rawText: "",
                hasAttachments: true,
                content: "첨부 파일 1개: report.pdf"
            )
        )
        XCTAssertFalse(
            NaraMessageActionPolicy.hasCopyableUserText(
                rawText: "   ",
                hasAttachments: true,
                content: "첨부 파일 2개: a.png, b.log"
            )
        )
        XCTAssertEqual(
            NaraMessageActionPolicy.userCopyText(
                rawText: "  본문만 복사해요  ",
                hasAttachments: true,
                content: "본문만 복사해요\n\n첨부 파일: a.png"
            ),
            "본문만 복사해요"
        )
        XCTAssertEqual(
            NaraMessageActionPolicy.userCopyText(
                rawText: nil,
                hasAttachments: false,
                content: "일반 문장"
            ),
            "일반 문장"
        )
    }

    func testQuoteFormattingPreservesDraftAndLines() {
        let phrase = "첫째 줄\n둘째 줄"
        XCTAssertEqual(
            NaraMessageActionPolicy.combineQuotedDraft(quote: phrase, draft: "기존 초안"),
            "> 첫째 줄\n> 둘째 줄\n\n기존 초안"
        )
        XCTAssertEqual(
            NaraMessageActionPolicy.combineSideChatQuestion(quote: phrase, question: "이유가 뭔가요?"),
            "> 첫째 줄\n> 둘째 줄\n\n이유가 뭔가요?"
        )
        XCTAssertEqual(
            NaraMessageActionPolicy.combineQuotedDraft(quote: "   ", draft: "그대로"),
            "그대로"
        )
    }

    func testSideChatDismissYieldsToUpperOverlayOrAlert() {
        XCTAssertFalse(
            NaraMessageActionPolicy.shouldDismissSideChat(
                activeAlertPresent: true,
                topOverlayId: nil,
                sideChatSheetId: "session-side-chat"
            )
        )
        XCTAssertFalse(
            NaraMessageActionPolicy.shouldDismissSideChat(
                activeAlertPresent: false,
                topOverlayId: "upper-lightbox",
                sideChatSheetId: "session-side-chat"
            )
        )
        XCTAssertTrue(
            NaraMessageActionPolicy.shouldDismissSideChat(
                activeAlertPresent: false,
                topOverlayId: "session-side-chat",
                sideChatSheetId: "session-side-chat"
            )
        )
        XCTAssertTrue(
            NaraMessageActionPolicy.shouldDismissSideChat(
                activeAlertPresent: false,
                topOverlayId: nil,
                sideChatSheetId: "session-side-chat"
            )
        )
    }

    func testToastReportsHonestClipboardOutcome() {
        let toast = NaraMessageToastState()
        toast.show(.failedPermission)
        XCTAssertEqual(toast.current?.tone, .error)
        XCTAssertEqual(toast.current?.message, "복사하지 못했어요. 권한을 확인해 주세요.")
        toast.show(.success)
        XCTAssertEqual(toast.current?.tone, .ok)
        XCTAssertEqual(toast.current?.message, "복사했어요.")
        toast.dismiss()
        XCTAssertNil(toast.current)
    }
}
