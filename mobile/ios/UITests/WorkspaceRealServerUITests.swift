import XCTest

final class WorkspaceRealServerUITests: XCTestCase {
    @MainActor
    func testEditVisionAndReadItAfterRelaunch() throws {
        continueAfterFailure = false
        let projectId = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_VISION_PROJECT_ID"], "빈 비전이 있는 격리 시험 프로젝트 ID가 필요합니다.")
        XCTAssertFalse(projectId.isEmpty)
        let app = XCUIApplication()
        let marker = "864906"
        let editor = app.textViews["project-vision-editor"]
        let save = app.buttons["project-vision-save"]

        @MainActor func openVision() {
            app.launch()
            let projects = app.buttons["프로젝트"].firstMatch
            XCTAssertTrue(projects.waitForExistence(timeout: 15))
            projects.tap()
            let chooser = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '프로젝트 선택' OR label == '프로젝트 전환'")).firstMatch
            XCTAssertTrue(chooser.waitForExistence(timeout: 10))
            chooser.tap()
            let project = app.buttons["project-choice-\(projectId)"]
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            project.tap()
            let vision = app.buttons["프로젝트 비전"]
            XCTAssertTrue(vision.waitForExistence(timeout: 5))
            vision.tap()
            XCTAssertTrue(editor.waitForExistence(timeout: 15))
            XCTAssertTrue(editor.isEnabled)
            XCTAssertFalse(save.isEnabled)
        }

        @MainActor func editAndSave(_ input: String, expected: String) {
            editor.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.05)).tap()
            editor.typeText(input)
            XCTAssertEqual(editor.value as? String ?? "", expected)
            XCTAssertTrue(save.isEnabled)
            save.tap()
            let saved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "isEnabled == false"), object: save)
            XCTAssertEqual(XCTWaiter.wait(for: [saved], timeout: 10), .completed)
            let ready = XCTNSPredicateExpectation(predicate: NSPredicate(format: "isEnabled == true"), object: editor)
            XCTAssertEqual(XCTWaiter.wait(for: [ready], timeout: 15), .completed)
            XCTAssertFalse(save.isEnabled)
            XCTAssertFalse(app.buttons["다시 불러오기"].exists)
        }

        openVision()
        guard (editor.value as? String ?? "").isEmpty else { return XCTFail("빈 비전만 시험할 수 있습니다.") }
        editAndSave(marker, expected: marker)
        app.terminate()
        openVision()
        guard editor.value as? String == marker else { return XCTFail("재실행 뒤 저장한 비전과 다릅니다.") }
        editAndSave(String(repeating: XCUIKeyboardKey.delete.rawValue, count: marker.count), expected: "")
    }

    @MainActor
    func testDisabledUtilityModelIsAbsentFromSettingsAndSearch() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let drawer = app.buttons["home-drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 15))
        drawer.tap()
        let settings = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '설정'")).firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()
        let images = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '이미지'")).firstMatch
        XCTAssertTrue(images.waitForExistence(timeout: 5))
        images.tap()
        XCTAssertTrue(app.staticTexts["이미지 엔진"].waitForExistence(timeout: 15))
        let utility = NSPredicate(format: "label CONTAINS '보조 모델'")
        XCTAssertFalse(app.descendants(matching: .any).matching(utility).firstMatch.exists)
        app.buttons["설정 목록"].tap()
        XCTAssertTrue(images.waitForExistence(timeout: 5))
        XCTAssertFalse(images.label.contains("보조 모델"))
        let search = app.textFields["설정 찾기"]
        search.tap()
        search.typeText("보조 모델")
        XCTAssertTrue(app.staticTexts["검색 결과가 없습니다"].waitForExistence(timeout: 5))
        XCTAssertFalse(images.exists)
    }
}
