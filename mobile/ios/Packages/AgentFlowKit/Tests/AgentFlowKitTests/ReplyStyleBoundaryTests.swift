@testable import AgentFlowData
import XCTest

final class ReplyStyleBoundaryTests: XCTestCase {
    func testOnlyRejectedSavesCanRetainInput() {
        for saving in [false, true] {
            for code in [401, 403] {
                XCTAssertEqual(ReplyStyleFailure(status: code, saving: saving), .denied)
            }
            for code in [409, 500, 503] {
                XCTAssertEqual(ReplyStyleFailure(status: code, saving: saving), .retry)
            }
        }
        for code in [400, 422] {
            XCTAssertEqual(ReplyStyleFailure(status: code, saving: true), .rejected)
            XCTAssertEqual(ReplyStyleFailure(status: code, saving: false), .retry)
        }
    }

    func testContextRequiresVerifiedAccountAndDevice() throws {
        let decoder = JSONDecoder()
        let id = try decoder.decode(ReplyStyleContext.self, from: Data(#"{"accountId":"user:1","deviceId":"ios.2"}"#.utf8))
        XCTAssertTrue(id.valid)
        XCTAssertThrowsError(try decoder.decode(ReplyStyleContext.self, from: Data(#"{"accountId":"user:1"}"#.utf8)))
        XCTAssertFalse(ReplyStyleContext(accountId: "user:1", deviceId: "").valid)
        XCTAssertFalse(ReplyStyleContext(accountId: "a/b", deviceId: "ios.2").valid)
        let own = try decoder.decode(ReplyStyleResponse.self, from: Data(#"{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1"}]}"#.utf8))
        XCTAssertTrue(own.matches(id))
        let other = try decoder.decode(ReplyStyleResponse.self, from: Data(#"{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:2"}]}"#.utf8))
        XCTAssertFalse(other.matches(id))
        let invalid = ReplyStyleResponse(accountId: id.accountId, styleActive: true, examples: [])
        XCTAssertFalse(invalid.matches(id))
        let tooMany = ReplyStyleResponse(accountId: id.accountId, styleActive: true, examples: Array(repeating: own.examples[0], count: 11))
        XCTAssertFalse(tooMany.matches(id))
    }
}
