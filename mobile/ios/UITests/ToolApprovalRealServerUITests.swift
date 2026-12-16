import XCTest

final class ToolApprovalRealServerUITests: XCTestCase {
    @MainActor
    func testToolApprovalVisualEvidence() throws {
        continueAfterFailure = false
        let marker = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_TOOL_APPROVAL_FIXTURE"])
        XCTAssertFalse(marker.isEmpty)
        let app = XCUIApplication()
        let device = XCUIDevice.shared
        let initialOrientation = device.orientation
        defer { device.orientation = initialOrientation }
        for style in ["Dark", "Light"] {
            device.orientation = .portrait
            app.launchArguments = ["-AppleLanguages", "(ko)", "-UIUserInterfaceStyle", style]
            app.launch()
            let inbox = app.buttons["확인 필요 1건 보기"].firstMatch
            XCTAssertTrue(inbox.waitForExistence(timeout: 12), "격리 Desk에 \(marker) 도구 승인 요청 한 건을 준비하세요.")
            inbox.tap()
            let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", marker)).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 6))
            row.tap()
            let open = app.buttons["이번만 승인"].firstMatch
            XCTAssertTrue(open.waitForExistence(timeout: 5))
            if !open.isHittable { app.swipeUp() }
            device.orientation = .landscapeLeft
            let rotated = NSPredicate { _, _ in app.frame.width > app.frame.height }
            XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: rotated, object: app)], timeout: 5), .completed)
            if !open.isHittable { app.swipeUp() }
            open.tap()
            let approve = app.buttons["tool-approval-confirm"].firstMatch
            let cancel = app.buttons["tool-approval-cancel"].firstMatch
            XCTAssertTrue(cancel.waitForExistence(timeout: 5))
            XCTAssertEqual(approve.label, "이번 한 번 승인")
            XCTAssertEqual(cancel.label, "취소")
            let window = app.windows.firstMatch.frame
            for control in [approve, cancel] {
                XCTAssertTrue(control.isHittable)
                XCTAssertGreaterThanOrEqual(control.frame.height, 44)
                XCTAssertTrue(window.contains(control.frame), "\(control.label) \(control.frame) ⊄ \(window)")
            }
            let capture = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            capture.name = "1486-tool-approval-\(style)-landscape-\(Int(window.width))x\(Int(window.height))"
            capture.lifetime = .keepAlways
            add(capture)
            cancel.tap()
            XCTAssertTrue(cancel.waitForNonExistence(timeout: 5))
            XCTAssertTrue(open.exists)
            app.terminate()
        }
    }
}
