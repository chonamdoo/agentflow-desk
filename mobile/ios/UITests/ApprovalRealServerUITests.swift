import XCTest

final class ApprovalRealServerUITests: XCTestCase {
    @MainActor
    func testDenialRemainsReachableWithKeyboard() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        let device = XCUIDevice.shared
        let initialOrientation = device.orientation
        defer { device.orientation = initialOrientation }
        for (language, reject, cancel) in [("ko", "거절 보내기", "취소"), ("en", "Reject", "Cancel")] {
            device.orientation = .portrait
            app.launchArguments = ["-AppleLanguages", "(\(language))"]
            app.launch()
            let inbox = app.buttons["확인 필요 1건 보기"].firstMatch
            XCTAssertTrue(inbox.waitForExistence(timeout: 12), "격리 Desk와 연결하고 actionId=note-C42 승인 요청 한 건을 준비하세요.")
            inbox.tap()
            let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'note-C42'")).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 6))
            row.tap()
            let open = app.buttons["deny-open"].firstMatch
            XCTAssertTrue(open.waitForExistence(timeout: 5))
            if !open.isHittable { app.swipeUp() }
            open.tap()
            let field = app.descendants(matching: .any)["deny-reason-field"].firstMatch
            XCTAssertTrue(field.waitForExistence(timeout: 5))
            field.tap()
            let keyboard = app.keyboards.firstMatch
            XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
            field.typeText("814002")
            let send = app.buttons["deny-send"].firstMatch
            let dismiss = app.buttons["deny-cancel"].firstMatch
            for orientation in [UIDeviceOrientation.portrait, .landscapeLeft] {
                device.orientation = orientation
                XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
                XCTAssertEqual(app.frame.width > app.frame.height, orientation.isLandscape)
                XCTAssertEqual(send.label, reject)
                XCTAssertEqual(dismiss.label, cancel)
                for control in [send, dismiss] {
                    XCTAssertTrue(control.isHittable)
                    XCTAssertLessThanOrEqual(control.frame.maxY, keyboard.frame.minY)
                }
                let capture = XCTAttachment(screenshot: app.screenshot())
                capture.name = "C42-\(language)-\(orientation.rawValue)"
                capture.lifetime = .keepAlways
                add(capture)
            }
            dismiss.tap()
            XCTAssertTrue(field.waitForNonExistence(timeout: 5))
            device.orientation = .portrait
            open.tap()
            XCTAssertTrue(field.waitForExistence(timeout: 5))
            XCTAssertFalse(String(describing: field.value).contains("814002"))
            dismiss.tap()
        }
    }
}
