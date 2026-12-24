import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class ChannelIndexTests: XCTestCase {
    func testSameProfileWithDifferentEnvironmentDoesNotShareChannelSheet() {
        let url = URL(fileURLWithPath: "/host")
        func scope(_ name: String) -> DirectoryScope {
            let host = RemoteHostProfile(id: "p", label: "Desk", baseURL: url, environmentId: name)
            return DirectoryScope(ConnectionState(profiles: [host], activeProfileId: host.id))
        }
        XCTAssertNotEqual(scope("alpha"), scope("beta"))
    }
}
