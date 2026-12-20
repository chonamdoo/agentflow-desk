@testable import AgentFlowFeatures
import AVFoundation
import XCTest

final class PairingCameraAccessTests: XCTestCase {
    @MainActor
    func testDenialRestrictionAndReturnFromSettingsDoNotRequestAgain() async {
        for (status, expected): (AVAuthorizationStatus, PairingCameraAccess) in [
            (.denied, .denied), (.restricted, .denied), (.authorized, .ready), (.denied, .denied)
        ] {
            let actual = await PairingCameraAccess.resolve(
                status: status,
                hasCamera: {
                    XCTAssertEqual(status, .authorized)
                    return true
                },
                request: {
                    XCTFail("Unexpected permission request")
                    return false
                }
            )
            XCTAssertEqual(actual, expected)
        }
    }

    @MainActor
    func testUnsupportedCameraKeepsManualPathWithoutPrompt() async {
        for status in [AVAuthorizationStatus.authorized, .notDetermined] {
            let access = await PairingCameraAccess.resolve(
                status: status,
                hasCamera: { false },
                request: {
                    XCTFail("No camera")
                    return true
                }
            )
            XCTAssertEqual(access, .unavailable)
        }
    }

    @MainActor
    func testFirstDecisionControlsPreview() async {
        for granted in [false, true] {
            var requests = 0
            let access = await PairingCameraAccess.resolve(
                status: .notDetermined,
                hasCamera: { true },
                request: {
                    requests += 1
                    return granted
                }
            )
            XCTAssertEqual(requests, 1)
            XCTAssertEqual(access, granted ? .ready : .denied)
        }
    }
}
