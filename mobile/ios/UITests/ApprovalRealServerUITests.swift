import XCTest

final class ApprovalRealServerUITests: XCTestCase {
    @MainActor
    func testToolApprovalVisualEvidence() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-AppleLanguages", "(ko)", "-AppleLocale", "ko_KR"]
        let device = XCUIDevice.shared
        let initialOrientation = device.orientation
        defer { device.orientation = initialOrientation }
        device.orientation = .portrait
        app.launch()
        let home = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "확인 필요")).firstMatch
        if home.waitForExistence(timeout: 5), home.isHittable {
            home.tap()
        } else {
            let tab = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "확인")).firstMatch
            XCTAssertTrue(tab.waitForExistence(timeout: 5) && tab.isHittable)
            tab.tap()
        }
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Edit (medium)")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 14))
        func capture(_ name: String, controls: [XCUIElement] = []) {
            let width = Int(app.frame.width.rounded())
            let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            attachment.name = "\(width)-\(name)"
            attachment.lifetime = .keepAlways
            add(attachment)
            for e in controls {
                print("AF1405_METRIC \(width) \(name) \(e.label) \(e.frame) hittable=\(e.isHittable)")
            }
        }
        capture("inbox", controls: [row])
        row.tap()
        let approve = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "이번만 승인")).firstMatch
        let reject = app.buttons["deny-open"].firstMatch
        XCTAssertTrue(approve.waitForExistence(timeout: 6))
        capture("detail", controls: [approve, reject])
        if !approve.isHittable { app.swipeUp() }
        approve.tap()
        let once = app.buttons["이번 한 번 승인"].firstMatch
        let cancel = app.buttons["취소"].firstMatch
        XCTAssertTrue(cancel.waitForExistence(timeout: 5))
        for orientation in [UIDeviceOrientation.portrait, .landscapeLeft] {
            device.orientation = orientation
            let rotated = NSPredicate { _, _ in (app.frame.width > app.frame.height) == orientation.isLandscape }
            XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: rotated, object: app)], timeout: 7), .completed)
            capture("sheet-top", controls: [once, cancel])
            if !cancel.isHittable { app.swipeUp() }
            capture("sheet-actions", controls: [once, cancel])
            XCTAssertTrue(cancel.isHittable)
            if #available(iOS 17.0, *) {
                try app.performAccessibilityAudit(for: [.sufficientElementDescription, .hitRegion, .textClipped])
            }
        }
        cancel.tap()
        XCTAssertTrue(cancel.waitForNonExistence(timeout: 5))
        device.orientation = .portrait
        if !reject.isHittable { app.swipeUp() }
        reject.tap()
        let field = app.descendants(matching: .any)["deny-reason-field"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        capture("deny")
        field.tap()
        field.typeText("QA")
        let send = app.buttons["deny-send"].firstMatch
        let dismiss = app.buttons["deny-cancel"].firstMatch
        for orientation in [UIDeviceOrientation.portrait, .landscapeLeft] {
            device.orientation = orientation
            let keyboard = app.keyboards.firstMatch
            XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
            capture("deny-keyboard", controls: [send, dismiss, keyboard])
        }
        device.orientation = .portrait
    }

    @MainActor
    func testDenialRemainsReachableWithKeyboard() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        let fixture = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_APPROVAL_FIXTURE"])
        XCTAssertNotNil(UUID(uuidString: fixture))
        let marker = "note-C42-\(fixture)"
        let device = XCUIDevice.shared
        let initialOrientation = device.orientation
        defer { device.orientation = initialOrientation }
        for (language, reject, cancel) in [("ko", "거절 보내기", "취소"), ("en", "Reject", "Cancel")] {
            device.orientation = .portrait
            app.launchArguments = [
                "-AppleLanguages", "(\(language))", "-UIUserInterfaceStyle", "Dark",
                "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXL",
            ]
            app.launch()
            let inbox = app.buttons["확인 필요 1건 보기"].firstMatch
            XCTAssertTrue(inbox.waitForExistence(timeout: 12), "격리 Desk와 연결하고 actionId=\(marker) 승인 요청 한 건을 준비하세요.")
            inbox.tap()
            let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", marker)).firstMatch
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
            if language == "ko" {
                XCTAssertTrue(keyboard.keys["ㅂ"].exists, "한글 두벌식 키보드가 필요합니다.")
            }
            field.typeText("QA")
            let send = app.buttons["deny-send"].firstMatch
            let dismiss = app.buttons["deny-cancel"].firstMatch
            for orientation in [UIDeviceOrientation.portrait, .landscapeLeft] {
                device.orientation = orientation
                XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
                let rotated = NSPredicate { _, _ in (app.frame.width > app.frame.height) == orientation.isLandscape }
                XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: rotated, object: app)], timeout: 5), .completed)
                XCTAssertEqual(field.value as? String, "QA")
                XCTAssertEqual(send.label, reject)
                XCTAssertEqual(dismiss.label, cancel)
                for control in [send, dismiss] {
                    XCTAssertTrue(control.isHittable)
                    XCTAssertLessThanOrEqual(control.frame.maxY, keyboard.frame.minY)
                }
                let capture = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
                capture.name = "C42-\(language)-\(orientation.rawValue)"
                capture.lifetime = .keepAlways
                add(capture)
            }
            dismiss.tap()
            XCTAssertTrue(field.waitForNonExistence(timeout: 5))
            device.orientation = .portrait
            open.tap()
            XCTAssertTrue(field.waitForExistence(timeout: 5))
            XCTAssertFalse(String(describing: field.value).contains("QA"))
            if language == "ko" {
                dismiss.tap()
                continue
            }
            field.tap()
            field.typeText("QA")
            send.tap()
            XCTAssertTrue(field.waitForNonExistence(timeout: 20), "격리 시뮬레이터에서 Touch ID를 승인하세요.")
            app.terminate()
            app.launch()
            XCTAssertTrue(app.buttons["봇"].firstMatch.waitForExistence(timeout: 10))
            app.buttons["확인"].firstMatch.tap()
            XCTAssertFalse(row.waitForExistence(timeout: 4))
        }
    }
}
