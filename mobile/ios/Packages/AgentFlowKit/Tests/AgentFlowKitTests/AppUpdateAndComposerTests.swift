import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Network
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class AppUpdateAndComposerTests: XCTestCase {
    #if os(macOS)
    #endif

    func testContextKeyKeepsRoomBotAndConversationWithSameIdentifierSeparate() {
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .session("42"), roomID: nil), "42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: nil), "bot:42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: "42"), "room:42")
        XCTAssertNil(ComposerUsageSource.sessionID(for: .bot(""), roomID: nil))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: ""))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: nil))
    }

    func testContextUsageSeparatesUnknownAndObservedZero() throws {
        let decoder = JSONDecoder()
        let unknown = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"unknown","usedPercent":0}"#.utf8))
        XCTAssertNil(unknown.percent)
        let zero = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"observed","usedTokens":0,"usedPercent":0}"#.utf8))
        XCTAssertEqual(zero.percent, 0)
    }

    #if os(macOS)

    #endif
}
