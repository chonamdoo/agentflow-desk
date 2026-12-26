@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class ProviderCliUpdateTests: XCTestCase {
    func testDecodesCachedFiveFieldMobileSummaryWithoutHostPathsOrLogs() throws {
        let json = """
        {
          "cliUpdateSummary": [
            {
              "provider": "codex",
              "currentVersion": "0.179.0",
              "latestVersion": "0.180.0",
              "displayState": "update_available",
              "checkedAt": "2026-12-20T01:00:00Z"
            },
            {
              "provider": "claude",
              "currentVersion": "2.1.353",
              "latestVersion": "2.1.353",
              "displayState": "up_to_date",
              "checkedAt": "2026-12-20T01:00:00Z"
            },
            {
              "provider": "agy",
              "currentVersion": "1.6.1",
              "latestVersion": null,
              "displayState": "updating",
              "checkedAt": "2026-12-20T01:00:00Z"
            }
          ]
        }
        """
        let envelope = try JSONDecoder().decode(
            UpdatesCliUpdateSummaryEnvelopeDTO.self,
            from: Data(json.utf8)
        )
        let items = (envelope.cliUpdateSummary ?? []).compactMap { $0.toDomain(providers: knownProviders) }
        XCTAssertEqual(items.count, 3)

        XCTAssertEqual(items[0].provider, "codex")
        XCTAssertEqual(items[0].displayName, "Codex CLI")
        XCTAssertEqual(items[0].currentVersion, "0.179.0")
        XCTAssertEqual(items[0].latestVersion, "0.180.0")
        XCTAssertEqual(items[0].checkStatus, .updateAvailable)
        XCTAssertEqual(items[0].phase, .idle)
        XCTAssertEqual(items[0].checkedAt, "2026-12-20T01:00:00Z")

        XCTAssertEqual(items[1].checkStatus, .upToDate)
        XCTAssertEqual(items[2].phase, .updating)
        XCTAssertNil(items[2].latestVersion)
    }

    func testMissingSummaryEnvelopeMapsToCheckOnHostFallback() throws {
        let json = "{}"
        let envelope = try JSONDecoder().decode(
            UpdatesCliUpdateSummaryEnvelopeDTO.self,
            from: Data(json.utf8)
        )
        XCTAssertNil(envelope.cliUpdateSummary)

        let missingDisplayStateJson = """
        {
          "cliUpdateSummary": [
            {
              "provider": "codex",
              "currentVersion": "0.179.0",
              "latestVersion": "0.179.0",
              "checkStatus": "up_to_date",
              "checkedAt": "2026-12-20T01:00:00Z"
            }
          ]
        }
        """
        let missingStateEnvelope = try JSONDecoder().decode(
            UpdatesCliUpdateSummaryEnvelopeDTO.self,
            from: Data(missingDisplayStateJson.utf8)
        )
        let mapped = (missingStateEnvelope.cliUpdateSummary ?? []).compactMap { $0.toDomain() }
        XCTAssertEqual(mapped.count, 1)
        XCTAssertEqual(mapped[0].checkStatus, .checkOnHost)
        XCTAssertEqual(mapped[0].checkStatus.labelKo, "컴퓨터에서 확인")
    }

    func testUnknownCheckStatusAndOutcomeFallBackSafely() {
        XCTAssertEqual(
            ProviderCliUpdateCheckStatus.fromWire("future_status", newVersionAvailable: nil, latestVersion: nil),
            .unavailable
        )
        XCTAssertEqual(
            ProviderCliUpdateCheckStatus.fromMobileSummaryDisplayState(
                "future_display_state",
                currentVersion: "1.0.0",
                latestVersion: "1.0.1"
            ),
            .checkOnHost
        )
        XCTAssertEqual(ProviderCliUpdateCheckStatus.checkOnHost.labelKo, "컴퓨터에서 확인")
        XCTAssertEqual(
            ProviderCliUpdateCheckStatus.fromMobileSummaryDisplayState(
                "up_to_date",
                currentVersion: "1.0.0",
                latestVersion: nil
            ),
            .unavailable
        )
        XCTAssertEqual(
            ProviderCliUpdateCheckStatus.fromWire("unsupported_install_method", newVersionAvailable: nil, latestVersion: nil),
            .unsupportedInstallMethod
        )
        XCTAssertEqual(
            ProviderCliUpdateOutcome.fromWire("future_outcome"),
            .unknown
        )
        XCTAssertEqual(
            ProviderCliPostUpdateCheckStatus.fromWire("future_check"),
            .unverified
        )
        XCTAssertTrue(
            ProviderCliUpdateCopy.readOnlyNoticeKo.contains("읽기 전용")
        )
    }
}
