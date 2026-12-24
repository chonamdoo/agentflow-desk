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
    private func makeProfile(scope: MobileScope = .standard) -> RemoteHostProfile {
        RemoteHostProfile(
            id: "host-1",
            label: "Desk-Mac",
            baseURL: URL(string: "http://127.0.0.1:19129")!,
            scope: scope
        )
    }

    #if canImport(AppKit)
    #endif

    func testResumableAndRoomGatesRespectEstopAndReadOnlyScope() {
        XCTAssertTrue(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: true, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .readonly, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: true))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .readonly, estopActive: false))
    }
}
