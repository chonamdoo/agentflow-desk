#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class ToolsUsageSettingsRealServerTests: XCTestCase {
    @MainActor
    func testUsageOverviewAndIdleCompactionSettingsRoundTripAndReadonly403() async throws {
        try await LiveDesk.run { desk in
            let standardPhone = try await desk.pair(.standard)
            let readonlyPhone = try await desk.pair(.readonly)

            let standardSurfaces = LiveSurfaceRepository(
                apiClient: standardPhone.api,
                profileStore: standardPhone.profiles,
                approvals: standardPhone.repository()
            )
            let overview = try await standardSurfaces.fetchUsage(now: Date())
            let usageLoadState = NaraLoadState.forUsageValue(
                hasValue: true,
                isLoading: false,
                isStale: false,
                hasLoadError: false
            )
            XCTAssertFalse(usageLoadState.isFailed)
            XCTAssertFalse(overview.rangeFrom.isEmpty)
            XCTAssertFalse(overview.rangeTo.isEmpty)

            let standardClient = WorkspaceClient(
                api: standardPhone.api,
                profiles: standardPhone.profiles,
                host: standardPhone.profile
            )
            let initial = try await standardClient.fetchIdleCompactionSettings()
            let unwrappedInitial = try XCTUnwrap(initial, "Real server must expose compaction.idleCompact* fields")
            XCTAssertFalse(unwrappedInitial.enabled)
            XCTAssertEqual(unwrappedInitial.minUsedPercent, 50)

            let saved = try await standardClient.updateIdleCompactionSettings(enabled: true, minUsedPercent: 70)
            XCTAssertTrue(saved.enabled)
            XCTAssertEqual(saved.minUsedPercent, 70)

            let reloaded = try await standardClient.fetchIdleCompactionSettings()
            XCTAssertEqual(reloaded, WorkspaceClient.IdleCompactionSettings(enabled: true, minUsedPercent: 70))

            do {
                _ = try await standardClient.updateIdleCompactionSettings(enabled: true, minUsedPercent: 91)
                XCTFail("Out-of-range idleCompactMinUsedPercent must be refused")
            } catch {
                let afterInvalid = try await standardClient.fetchIdleCompactionSettings()
                XCTAssertEqual(afterInvalid, WorkspaceClient.IdleCompactionSettings(enabled: true, minUsedPercent: 70))
            }

            let readonlyClient = WorkspaceClient(
                api: readonlyPhone.api,
                profiles: readonlyPhone.profiles,
                host: readonlyPhone.profile
            )
            let readonlyRead = try await readonlyClient.fetchIdleCompactionSettings()
            XCTAssertEqual(readonlyRead, WorkspaceClient.IdleCompactionSettings(enabled: true, minUsedPercent: 70))

            do {
                _ = try await readonlyClient.updateIdleCompactionSettings(enabled: false, minUsedPercent: 45)
                XCTFail("mobile:readonly client must refuse write to /api/settings")
            } catch {
                let stillSaved = try await standardClient.fetchIdleCompactionSettings()
                XCTAssertEqual(stillSaved, WorkspaceClient.IdleCompactionSettings(enabled: true, minUsedPercent: 70))
            }

            let readonlyContext = try await readonlyPhone.profiles.boundRequestContext(for: readonlyPhone.profile, requireWrite: false)
            let readonlyToken = try XCTUnwrap(readonlyContext.token)
            var req = URLRequest(url: desk.baseURL.appendingPathComponent("/api/settings"))
            req.httpMethod = "PATCH"
            req.setValue("Bearer \(readonlyToken)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONEncoder().encode(IdleCompactionPatchRequestDTO(enabled: false, minUsedPercent: 45))
            let (respData, resp) = try await URLSession.shared.data(for: req)
            let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            XCTAssertEqual(status, 403, "Real server must return HTTP 403 for mobile:readonly PATCH /api/settings, got \(status): \(String(decoding: respData, as: UTF8.self))")
        }
    }
}
#endif
