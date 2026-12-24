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
    func testReducerRejectsOtherProductReleaseAndDropsStaleResponse() {
        let reducer = AppUpdateReducer()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let firstCheck = reducer.reduce(state: AppUpdateState(installed: installed), intent: .check(isOnline: true))

        let serverPayload = OfficialReleaseMetadata(
            productId: "agentflow-desk",
            platform: "macos",
            channel: .appStore,
            latestVersion: "9.9.9",
            summary: "Remote desk server version must never be treated as iOS app version."
        )
        let mismatched = reducer.reduce(
            state: firstCheck.state,
            intent: .received(.success(serverPayload), generation: 1)
        )
        if case .error(.targetMismatch) = mismatched.state.phase {
        } else {
            XCTFail("Expected targetMismatch error for non-iOS payload")
        }
        XCTAssertFalse(mismatched.state.showsHomeNotice)
        XCTAssertFalse(mismatched.state.hasApplyGuideAction)

        let secondCheck = reducer.reduce(state: mismatched.state, intent: .check(isOnline: true))
        XCTAssertEqual(secondCheck.state.activeGeneration, 2)

        let staleMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            summary: "Stale response"
        )
        let ignoredLate = reducer.reduce(
            state: secondCheck.state,
            intent: .received(.success(staleMeta), generation: 1)
        )
        XCTAssertEqual(ignoredLate.state.phase, .checking)
        XCTAssertNil(ignoredLate.state.lastSuccessfulCheck)
    }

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

}
