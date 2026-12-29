@testable import AgentFlowFeatures
import XCTest

final class SettingsPrivacyTests: XCTestCase {
    func testPermissionRowsSeparateUnverifiableAndDeviceStates() {
        let rows = PrivacySettingsModel.buildPermissionRows(
            notifications: .granted,
            microphone: .prompt,
            camera: .unverifiable,
            canOpenAppSettings: true
        )
        let byId = Dictionary(uniqueKeysWithValues: rows.map { ($0.id, $0) })
        XCTAssertEqual(byId["notifications"]?.state, .granted)
        XCTAssertEqual(byId["notifications"]?.canOpenAppSettings, true)
        XCTAssertEqual(byId["microphone"]?.state, .prompt)
        XCTAssertEqual(byId["camera"]?.state, .unverifiable)
        XCTAssertEqual(byId["camera"]?.canOpenAppSettings, false)
        XCTAssertEqual(byId["host_accessibility"]?.state, .unverifiable)
        XCTAssertEqual(byId["host_accessibility"]?.canOpenAppSettings, false)
    }

    func testRedactedDiagnosticsPreviewMarksNoAutoSendAndNoTelemetry() throws {
        let rows = PrivacySettingsModel.buildPermissionRows(
            notifications: .denied,
            microphone: .unverifiable,
            camera: .unverifiable,
            canOpenAppSettings: false
        )
        let text = PrivacySettingsModel.buildRedactedDiagnosticsPreview(
            connected: true,
            scopeRawValue: "mobile:readonly",
            permissions: rows
        )
        let data = try XCTUnwrap(text.data(using: .utf8))
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(json["platform"] as? String, "ios")
        XCTAssertEqual(json["redacted"] as? Bool, true)
        XCTAssertEqual(json["autoSent"] as? Bool, false)
        XCTAssertEqual(json["usageTelemetry"] as? String, "not_collected")
        let searchScope = try XCTUnwrap(json["searchScope"] as? [String: Any])
        XCTAssertEqual(searchScope["perDeviceIndexingToggleSupported"] as? Bool, false)
        XCTAssertEqual(searchScope["scope"] as? String, "mobile:readonly")
    }

    func testDeskPreferenceSearchFindsPrivacySection() {
        XCTAssertTrue(DeskPreference.matches("개인정보").contains(.privacy))
        XCTAssertTrue(DeskPreference.matches("진단 미리보기").contains(.privacy))
    }

    func testRefreshTriggerActivatesForPreviewOrPermissions() {
        XCTAssertFalse(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: false, previewOpen: false))
        XCTAssertTrue(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: true, previewOpen: false))
        XCTAssertTrue(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: false, previewOpen: true))
        XCTAssertTrue(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: true, previewOpen: true))
    }
}
