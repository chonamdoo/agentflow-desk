import XCTest

final class ToolApprovalRealServerUITests: XCTestCase {
    @MainActor
    func testToolApprovalVisualEvidence() throws {
        continueAfterFailure = false
        guard let marker = ProcessInfo.processInfo.environment["AFDESK_TOOL_APPROVAL_FIXTURE"], !marker.isEmpty else {
            return XCTFail("AFDESK_TOOL_APPROVAL_FIXTURE가 없습니다. 격리 Desk에 도구 승인 요청 한 건을 준비하고 그 표식을 넘기세요.")
        }
        let app = XCUIApplication()
        let device = XCUIDevice.shared
        let initialOrientation = device.orientation
        defer { device.orientation = initialOrientation }
        device.orientation = .portrait
        app.launchArguments = ["-AppleLanguages", "(ko)"]
        app.launch()
        let inbox = app.buttons["확인 필요 1건 보기"].firstMatch
        XCTAssertTrue(inbox.waitForExistence(timeout: 12), "격리 Desk에 \(marker) 도구 승인 요청 한 건을 준비하세요.")
        inbox.tap()
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", marker)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 6))
        row.tap()
        let open = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "이번만 승인")).firstMatch
        XCTAssertTrue(open.waitForExistence(timeout: 5), "이번만 승인 버튼이 없습니다.\n\(app.debugDescription)")
        if !open.isHittable { app.swipeUp() }
        rotate(app, to: .landscapeLeft)
        if !open.isHittable { app.swipeUp() }
        open.tap()
        let approve = app.buttons["tool-approval-confirm"].firstMatch
        let cancel = app.buttons["tool-approval-cancel"].firstMatch
        XCTAssertTrue(cancel.waitForExistence(timeout: 5))
        XCTAssertEqual(approve.label, "이번 한 번 승인")
        XCTAssertEqual(cancel.label, "취소")
        assertInsideWindow(app, stage: "landscape-first", approve, cancel)
        let capture = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        capture.name = "1486-tool-approval-landscape-dimensions"
        capture.lifetime = .keepAlways
        add(capture)
        rotate(app, to: .portrait)
        assertInsideWindow(app, stage: "portrait", approve, cancel)
        rotate(app, to: .landscapeLeft)
        assertInsideWindow(app, stage: "landscape-again", approve, cancel)
        cancel.tap()
        XCTAssertTrue(cancel.waitForNonExistence(timeout: 5))
        XCTAssertTrue(open.exists)
        app.terminate()
    }

    @MainActor
    private func rotate(_ app: XCUIApplication, to orientation: UIDeviceOrientation) {
        XCUIDevice.shared.orientation = orientation
        let landscape = orientation.isLandscape
        let rotated = NSPredicate { _, _ in (app.frame.width > app.frame.height) == landscape }
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: rotated, object: app)], timeout: 5), .completed)
    }

    @MainActor
    private func assertInsideWindow(_ app: XCUIApplication, stage: String, _ controls: XCUIElement...) {
        let window = app.windows.firstMatch.frame
        var lines = ["1486-frames stage=\(stage) app=\(String(describing: app.frame)) window=\(String(describing: window))"]
        for control in controls {
            XCTAssertTrue(control.waitForExistence(timeout: 5), control.debugDescription)
            let frame = control.frame
            lines.append("1486-frames stage=\(stage) id=\(control.identifier) label=\(control.label) frame=\(String(describing: frame)) maxY=\(frame.maxY) maxX=\(frame.maxX) hittable=\(control.isHittable)")
        }
        let report = lines.joined(separator: "\n")
        print(report)
        let log = XCTAttachment(string: report)
        log.name = "1486-tool-approval-frames-\(stage)"
        log.lifetime = .keepAlways
        add(log)
        for control in controls {
            XCTAssertTrue(control.isHittable, "\(control.label) \(control.frame)")
            XCTAssertGreaterThanOrEqual(control.frame.height, 44)
            XCTAssertTrue(window.contains(control.frame), "\(control.label) \(control.frame) ⊄ \(window)")
        }
    }
}
