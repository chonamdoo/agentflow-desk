import UIKit
import XCTest

extension XCUIApplication {
    @MainActor
    func openBotsFromHomeDrawer() {
        let home = buttons["main-tab-home"]
        XCTAssertTrue(home.waitForExistence(timeout: 15))
        home.tap()
        let drawer = buttons["home-drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 10))
        drawer.tap()
        let bots = buttons["home-drawer-bots"]
        XCTAssertTrue(bots.waitForExistence(timeout: 5))
        bots.tap()
    }
}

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
            let projects = app.buttons["main-tab-projects"].firstMatch
            XCTAssertTrue(projects.waitForExistence(timeout: 15))
            projects.tap()
            let chooser = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '프로젝트 선택' OR label == '프로젝트 전환'")).firstMatch
            XCTAssertTrue(chooser.waitForExistence(timeout: 10))
            chooser.tap()
            let project = app.buttons["project-choice-\(projectId)"]
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            project.tap()
            app.buttons["project-manage"].tap()
            let vision = app.buttons["project-vision"]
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
            let saved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == '저장' AND isEnabled == false"), object: save)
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
    func testCreateEmptyProjectAndDuplicateRefusal() throws {
        continueAfterFailure = false
        let projectName = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_EMPTY_PROJECT_NAME"], "빈 프로젝트 시험 이름이 필요합니다.")
        XCTAssertFalse(projectName.isEmpty)
        let app = XCUIApplication()
        app.launch()

        @MainActor func openAddProject() {
            let chooser = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '프로젝트 선택' OR label == '프로젝트 전환'")).firstMatch
            XCTAssertTrue(chooser.waitForExistence(timeout: 10))
            chooser.tap()
            let addButton = app.buttons["프로젝트 추가"].firstMatch
            XCTAssertTrue(addButton.waitForExistence(timeout: 10))
            addButton.tap()
        }

        let projects = app.buttons["main-tab-projects"].firstMatch
        XCTAssertTrue(projects.waitForExistence(timeout: 15))
        projects.tap()

        openAddProject()
        let nameField = app.textFields["empty-project-name-input"].firstMatch
        XCTAssertTrue(nameField.waitForExistence(timeout: 10))
        nameField.tap()
        nameField.typeText(projectName)
        let createButton = app.buttons["empty-project-create-button"].firstMatch
        XCTAssertTrue(createButton.isEnabled)
        createButton.tap()

        XCTAssertTrue(app.otherElements["empty-project-created-notice"].firstMatch.waitForExistence(timeout: 15))
        let openButton = app.buttons["empty-project-open-button"].firstMatch
        XCTAssertTrue(openButton.waitForExistence(timeout: 5))
        openButton.tap()
        XCTAssertTrue(app.staticTexts[projectName].firstMatch.waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["project-new-session-button"].firstMatch.waitForExistence(timeout: 10))

        openAddProject()
        let duplicateField = app.textFields["empty-project-name-input"].firstMatch
        XCTAssertTrue(duplicateField.waitForExistence(timeout: 10))
        duplicateField.tap()
        duplicateField.typeText(projectName)
        app.buttons["empty-project-create-button"].firstMatch.tap()

        let existingNotice = app.otherElements["empty-project-existing-notice"].firstMatch
        let errorBanner = app.otherElements["empty-project-error-banner"].firstMatch
        XCTAssertTrue(existingNotice.waitForExistence(timeout: 15) || errorBanner.exists)
        XCTAssertEqual(duplicateField.value as? String ?? "", projectName)
    }
}
