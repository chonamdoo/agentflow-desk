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

    func testQuotedSendSuccessClearsMatchingDraftAndPreservesNewDraft() {
        XCTAssertEqual(
            NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                currentDraft: "이유는?",
                originalDraft: "이유는?",
                combinedDraft: "> 원문\n\n이유는?"
            ),
            ""
        )
        XCTAssertEqual(
            NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                currentDraft: "> 원문\n\n이유는?",
                originalDraft: "이유는?",
                combinedDraft: "> 원문\n\n이유는?"
            ),
            ""
        )
        XCTAssertNil(
            NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                currentDraft: "새로 쓴 글",
                originalDraft: "이유는?",
                combinedDraft: "> 원문\n\n이유는?"
            )
        )
        XCTAssertNil(
            NaraMessageActionPolicy.reconcileDraftAfterQuotedSendSuccess(
                currentDraft: "새 글",
                originalDraft: "   ",
                combinedDraft: "> 원문"
            )
        )
    }

    func testQuotedSendFailurePreservesConcurrentDraftEditsWithoutDuplicatingQuote() {
        let unchanged = NaraMessageActionPolicy.reconcileQuotedSendFailure(
            currentDraft: "> 원문\n\n이유는?",
            originalDraft: "이유는?",
            combinedDraft: "> 원문\n\n이유는?",
            quote: "원문"
        )
        XCTAssertEqual(unchanged, .init(draft: "이유는?", shouldRestoreQuote: true))

        let mergedRoomAppend = NaraMessageActionPolicy.reconcileQuotedSendFailure(
            currentDraft: "> 원문\n\n이유는?\n추가 입력",
            originalDraft: "이유는?",
            combinedDraft: "> 원문\n\n이유는?",
            quote: "원문"
        )
        XCTAssertEqual(mergedRoomAppend, .init(draft: "이유는?\n추가 입력", shouldRestoreQuote: true))

        let standaloneAppend = NaraMessageActionPolicy.reconcileQuotedSendFailure(
            currentDraft: "> 원문\n새 글",
            originalDraft: "",
            combinedDraft: "> 원문",
            quote: "원문"
        )
        XCTAssertEqual(standaloneAppend, .init(draft: "새 글", shouldRestoreQuote: true))

        let replacedDraft = NaraMessageActionPolicy.reconcileQuotedSendFailure(
            currentDraft: "완전히 새 글",
            originalDraft: "이유는?",
            combinedDraft: "> 원문\n\n이유는?",
            quote: "원문"
        )
        XCTAssertEqual(replacedDraft, .init(draft: "완전히 새 글", shouldRestoreQuote: true))

        let inlineQuoteRetained = NaraMessageActionPolicy.reconcileQuotedSendFailure(
            currentDraft: "> 원문\n\n고친 질문",
            originalDraft: "이유는?",
            combinedDraft: "> 원문\n\n이유는?",
            quote: "원문"
        )
        XCTAssertEqual(inlineQuoteRetained, .init(draft: "> 원문\n\n고친 질문", shouldRestoreQuote: false))
    }

    func testSelectableBlockSegmentSplitsAroundTables() {
        let blocks: [MarkdownBlock] = [
            .paragraph("앞 문단"),
            .heading(level: 2, text: "제목"),
            .table(header: ["항목", "값"], rows: [["A", "1"]]),
            .paragraph("뒤 문단")
        ]
        XCTAssertEqual(
            NaraSelectableBlockSegment.split(blocks),
            [
                .blocks([.paragraph("앞 문단"), .heading(level: 2, text: "제목")]),
                .table(header: ["항목", "값"], rows: [["A", "1"]]),
                .blocks([.paragraph("뒤 문단")])
            ]
        )
    }

    func testSegmentSelectionDeselectionReportsRemainingSelectionOrNil() {
        var selections: [Int: String] = [:]
        XCTAssertEqual(
            NaraSelectableBlockSegment.updateSelection(&selections, segmentIndex: 0, selected: "앞 구절"),
            "앞 구절"
        )
        XCTAssertEqual(
            NaraSelectableBlockSegment.updateSelection(&selections, segmentIndex: 2, selected: "뒤 구절"),
            "뒤 구절"
        )
        XCTAssertEqual(
            NaraSelectableBlockSegment.updateSelection(&selections, segmentIndex: 2, selected: nil),
            "앞 구절"
        )
        XCTAssertNil(
            NaraSelectableBlockSegment.updateSelection(&selections, segmentIndex: 0, selected: nil)
        )
    }
}
