import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowFeatures

final class ChannelPreviewTests: XCTestCase {
    func testCancelKeepsDraftAndFinishRequiresConfirmation() {
        var preview = ChannelPreview()
        preview.project = "project"
        preview.bot = "bot"
        preview.finishDisconnect()
        XCTAssertEqual(preview.stage, .manage)
        preview.requestDisconnect()
        XCTAssertEqual(preview.stage, .confirmDisconnect)
        preview.cancelDisconnect()
        XCTAssertEqual(preview.stage, .manage)
        XCTAssertEqual(preview.project, "project")
        XCTAssertEqual(preview.bot, "bot")
        preview.requestDisconnect()
        preview.finishDisconnect()
        XCTAssertEqual(preview.stage, .finished)
    }

    func testIncompleteMessageAndEditsInvalidateOutput() {
        var preview = ChannelPreview()
        preview.input = .init(sender: "operator", channel: "chat-1", message: "  \n ")
        preview.preview(.unverified)
        XCTAssertNil(preview.result)
        preview.input.message = "/board"
        preview.preview(.message)
        XCTAssertEqual(preview.result, .message)
        preview.input.sender = "new"
        XCTAssertNil(preview.result)
        preview.preview(.unverified)
        XCTAssertEqual(preview.result, .unverified)
        preview.input.channel = ""
        XCTAssertNil(preview.result)
        XCTAssertFalse(preview.input.ready)
    }

    func testPreviewIdentityChangesWithHostOrChannel() {
        func key(_ host: String, _ id: String) -> ChannelPreviewScope {
            let profile = RemoteHostProfile(id: "p", label: "Desk", baseURL: URL(fileURLWithPath: host), environmentId: "dev")
            let state = ConnectionState(profiles: [profile], activeProfileId: profile.id)
            return ChannelPreviewScope(directory: DirectoryScope(state), channel: id)
        }
        XCTAssertNotEqual(key("/desk", "work"), key("/desk", "home"))
        XCTAssertNotEqual(key("/desk", "work"), key("/other", "work"))
    }
}
