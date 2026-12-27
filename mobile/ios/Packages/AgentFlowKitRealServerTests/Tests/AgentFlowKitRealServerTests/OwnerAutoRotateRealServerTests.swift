#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

@MainActor
final class OwnerAutoRotateRealServerTests: XCTestCase {
    private func patch(_ provider: String, _ policy: [String: Any]) -> [String: Any] {
        ["providers": ["accountFailover": [provider: policy]]]
    }

    private func status(_ desk: LiveDesk, _ method: String, token: String, body: [String: Any]) async throws -> (Int, String?) {
        var request = URLRequest(url: desk.baseURL.appendingPathComponent("/api/settings"))
        request.httpMethod = method
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, (json?["error"] as? [String: Any])?["code"] as? String)
    }

    func testPhoneReadsTheOwnerPolicyButCannotChangeIt() async throws {
        try await LiveDesk.run { desk in
            let list = try await desk.call("GET", "/api/provider-accounts")
            let served = try XCTUnwrap(list["accountCapabilitiesByProvider"] as? [String: [String: Any]])
            let gates = ["officialLogin", "identityVerification", "isolatedMultiProfile"]
            let capable = served.filter { entry in gates.allSatisfy { entry.value[$0] as? Bool == true } }.keys.sorted()
            let wire = try XCTUnwrap(capable.first)
            let provider = ProviderId(wire)

            for scope in [MobileScope.standard, .readonly] {
                let phone = try await desk.pair(scope)
                let repository = LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles)
                func slices() async throws -> [ProviderFailoverSlice] {
                    let snapshot = try await repository.load()
                    XCTAssertEqual(
                        snapshot.accountCapabilitiesByProvider.filter(\.value.supportsMultiAccount).keys.map(\.wire).sorted(),
                        capable
                    )
                    return AccountFailoverProjection.buildSlices(snapshot: snapshot)
                }

                let initial = try await slices()
                XCTAssertEqual(
                    initial.filter { $0.rotationPolicy != nil }.map(\.provider.wire).sorted(),
                    initial.map(\.provider.wire).filter(capable.contains).sorted()
                )
                XCTAssertFalse(initial.contains(where: \.ownerAutoRotate))

                try await desk.call("PATCH", "/api/settings", self.patch(wire, ["ownerAutoRotate": true, "proactiveSwitchRemainingPct": 15]))
                let on = try await slices()
                XCTAssertEqual(on.filter(\.ownerAutoRotate).map(\.provider), [provider])
                XCTAssertEqual(on.first { $0.provider == provider }?.rotationPolicy?.proactiveSwitchRemainingPct, 15)

                let token = try await phone.profiles.activeRequestContext().token
                let refused = try await self.status(
                    desk, "PATCH", token: try XCTUnwrap(token), body: self.patch(wire, ["ownerAutoRotate": false])
                )
                XCTAssertEqual(refused.0, 403)
                XCTAssertEqual(refused.1, scope == .standard ? "owner_required" : "forbidden")
                let unchanged = try await slices()
                XCTAssertEqual(unchanged, on)

                try await desk.call("PATCH", "/api/settings", self.patch(wire, ["ownerAutoRotate": false, "proactiveSwitchRemainingPct": NSNull()]))
                let off = try await slices()
                XCTAssertEqual(off.first { $0.provider == provider }?.rotationPolicy, ProviderFailoverPolicyData())
            }
        }
    }
}
#endif
