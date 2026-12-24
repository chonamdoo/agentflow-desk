import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class BotMemoryStatusAndProvenanceTests: XCTestCase {
    func testBotMemoryNoteStatusAndProvenanceDecodeServerValuesWithoutFakeActiveFallback() throws {
        let json = """
        [
            {"botId":"b1","noteId":"n-active","title":"활성","body":"본문","provenance":"owner","status":"active"},
            {"botId":"b1","noteId":"n-pending","title":"대기","body":"본문","provenance":"bot_proposed","status":"pending"},
            {"botId":"b1","noteId":"n-quarantined","title":"격리","body":"본문","provenance":"bot_proposed","status":"quarantined","sourceTaint":1,"sourceRef":"web:ext"},
            {"botId":"b1","noteId":"n-expired","title":"만료","body":"본문","provenance":"verified","status":"expired"},
            {"botId":"b1","noteId":"n-unknown","title":"미상","body":"본문","provenance":"external_feed","status":"unrecognized_future_status"},
            {"botId":"b1","noteId":"n-missing","title":"누락","body":"본문"}
        ]
        """
        let notes = try JSONDecoder().decode([BotMemoryNote].self, from: Data(json.utf8))
        XCTAssertEqual(notes.count, 6)

        XCTAssertEqual(notes[0].status, .active)
        XCTAssertEqual(notes[0].status.labelKo, "활성")
        XCTAssertEqual(notes[0].status.tone, .done)
        XCTAssertEqual(notes[0].provenance, .owner)
        XCTAssertEqual(notes[0].provenance.labelKo, "소유자 작성")
        XCTAssertFalse(notes[0].status.canApprove)
        XCTAssertFalse(notes[0].status.isInactive)

        XCTAssertEqual(notes[1].status, .pending)
        XCTAssertEqual(notes[1].status.labelKo, "승인 대기")
        XCTAssertEqual(notes[1].status.tone, .needs)
        XCTAssertEqual(notes[1].provenance, .proposed)
        XCTAssertEqual(notes[1].provenance.labelKo, "봇 제안")
        XCTAssertTrue(notes[1].status.isPendingApproval)
        XCTAssertTrue(notes[1].status.canApprove)
        XCTAssertFalse(notes[1].status.isInactive)

        XCTAssertEqual(notes[2].status, .quarantined)
        XCTAssertEqual(notes[2].status.labelKo, "격리됨")
        XCTAssertEqual(notes[2].status.tone, .refusal)
        XCTAssertEqual(notes[2].provenance, .proposed)
        XCTAssertEqual(notes[2].provenance.labelKo, "봇 제안")
        XCTAssertFalse(notes[2].status.isPendingApproval)
        XCTAssertTrue(notes[2].status.canApprove)
        XCTAssertFalse(notes[2].status.isInactive)

        XCTAssertEqual(notes[3].status, .expired)
        XCTAssertEqual(notes[3].status.labelKo, "만료됨")
        XCTAssertEqual(notes[3].status.tone, .idle)
        XCTAssertEqual(notes[3].provenance, .verified)
        XCTAssertEqual(notes[3].provenance.labelKo, "소유자 승인")
        XCTAssertTrue(notes[3].status.isInactive)

        XCTAssertEqual(notes[4].status, .unknown)
        XCTAssertEqual(notes[4].status.labelKo, "알 수 없음")
        XCTAssertEqual(notes[4].status.tone, .idle)
        XCTAssertEqual(notes[4].provenance, .unverified)
        XCTAssertEqual(notes[4].provenance.labelKo, "미검증")
        XCTAssertTrue(notes[4].status.isInactive)

        XCTAssertEqual(notes[5].status, .unknown)
        XCTAssertEqual(notes[5].status.labelKo, "알 수 없음")
        XCTAssertTrue(notes[5].status.isInactive)
        XCTAssertTrue(notes[0].status.canForget)
        XCTAssertTrue(notes[1].status.canForget)
        XCTAssertTrue(notes[2].status.canForget)
        XCTAssertTrue(notes[3].status.canForget)
        XCTAssertTrue(notes[4].status.canForget)
        XCTAssertTrue(notes[5].status.canForget)
        XCTAssertFalse(BotMemoryNoteStatus.forgotten.canForget)
        XCTAssertFalse(BotMemoryNoteStatus.revoked.canForget)
    }
}
