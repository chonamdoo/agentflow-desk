import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

@MainActor
final class FourTabShellLayoutTests: XCTestCase {
    func testResumableAndRoomGatesRespectEstopAndReadOnlyScope() {
        XCTAssertTrue(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: true, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .readonly, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: true))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .readonly, estopActive: false))
    }
}
