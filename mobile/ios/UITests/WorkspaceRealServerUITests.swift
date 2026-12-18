import UIKit
import XCTest

extension XCUIApplication {
    @MainActor
    var settingsBack: XCUIElement {
        navigationBars.buttons.matching(NSPredicate(format: "identifier != 'settings-close'")).firstMatch
    }

    @MainActor
    func verifySettingsChrome(detail: Bool) {
        let controls = navigationBars.buttons
        let close = controls["settings-close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        let deadline = Date(timeIntervalSinceNow: 3)
        while Date() < deadline, close.frame.width < 44 || close.frame.height < 44 {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
        }
        XCTAssertEqual(descendants(matching: .any).matching(identifier: "settings-close").count, 1)
        let window = windows.firstMatch.frame
        let bar = navigationBars.firstMatch.frame
        let closeBounds = close.frame
        var geometry = "close=\(closeBounds), bar=\(bar), window=\(window)"
        XCTAssertTrue(close.isHittable, geometry)
        XCTAssertGreaterThanOrEqual(closeBounds.width, 44, geometry)
        XCTAssertGreaterThanOrEqual(closeBounds.height, 44, geometry)
        XCTAssertEqual(controls.count, detail ? 2 : 1)
        XCTAssertTrue(window.contains(closeBounds), geometry)
        if detail {
            let back = settingsBack
            let backBounds = back.frame
            geometry += ", back=\(backBounds)"
            XCTAssertTrue(back.isHittable, geometry)
            XCTAssertFalse(backBounds.isEmpty, geometry)
            XCTAssertTrue(window.contains(backBounds), geometry)
            XCTAssertFalse(backBounds.intersects(closeBounds), geometry)
        }
        XCTContext.runActivity(named: "Settings geometry") { activity in
            let record = XCTAttachment(string: geometry)
            record.name = detail ? "settings-detail-geometry" : "settings-list-geometry"
            record.lifetime = .keepAlways
            activity.add(record)
        }
        XCTAssertFalse(buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'main-tab-'")).firstMatch.exists)
    }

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
    func testMobileToolsAndDrawerEvidence() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        func capture(_ name: String) {
            let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        let drawer = app.buttons["home-drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 12))
        let tabs = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'main-tab-'")).allElementsBoundByIndex
        let wideTablet = UIDevice.current.userInterfaceIdiom == .pad && app.windows.firstMatch.frame.width >= 600
        let expected = ["main-tab-home", "main-tab-confirmations", "main-tab-projects"] + (wideTablet ? ["main-tab-bots"] : [])
        XCTAssertEqual(tabs.map(\.identifier), expected)
        XCTAssertTrue(tabs.allSatisfy { $0.isHittable && $0.frame.width >= 44 && $0.frame.height >= 44 })
        let tools = app.buttons.matching(NSPredicate(format: "identifier IN %@", ["composer-plus", "home-composer-plus"])).firstMatch
        XCTAssertTrue(tools.waitForExistence(timeout: 5))
        XCTAssertTrue(tools.isHittable)
        XCTAssertGreaterThanOrEqual(tools.frame.width, 44)
        XCTAssertGreaterThanOrEqual(tools.frame.height, 44)
        let last = app.buttons["home-starter-continue-project"]
        XCTAssertTrue(last.waitForExistence(timeout: 5))
        XCTAssertTrue(last.isHittable)
        let input = app.descendants(matching: .any)["home-composer-field"].firstMatch
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertLessThanOrEqual(last.frame.maxY, input.frame.minY)
        let composer = app.descendants(matching: .any)["composer-container"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 5))
        XCTAssertGreaterThanOrEqual(composer.frame.height, 111)
        XCTAssertLessThanOrEqual(last.frame.maxY, composer.frame.minY)
        XCTAssertTrue(composer.frame.contains(tools.frame))
        let rects = tabs.map(\.frame)
        for (left, right) in zip(rects, rects.dropFirst()) {
            XCTAssertLessThan(left.maxX, right.minX)
            XCTAssertEqual(left.width, right.width, accuracy: 1)
            XCTAssertEqual(left.midY, right.midY, accuracy: 1)
        }
        XCTAssertTrue(rects.allSatisfy { $0.minY >= composer.frame.maxY + 11 })
        print("HOME_GEOMETRY width=\(app.frame.width) last=\(last.frame.maxY) input=\(input.frame.minY) plus=\(tools.frame.width)x\(tools.frame.height)")
        capture("home")
        tools.tap()
        let close = app.buttons["composer-tools-close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        let titles = ["파일 추가", "봇 · 파일 멘션", "스킬 호출", "음성 입력"]
        let primary = titles.map { app.buttons.matching(NSPredicate(format: "label == %@", $0)).firstMatch }
        for (row, title) in zip(primary, titles) {
            XCTAssertTrue(row.waitForExistence(timeout: 5), title)
            XCTAssertGreaterThanOrEqual(row.frame.height, 44, title)
        }
        for (current, next) in zip(primary, primary.dropFirst()) {
            XCTAssertLessThanOrEqual(current.frame.maxY, next.frame.minY)
        }
        let permission = app.buttons["실행 권한"]
        XCTAssertTrue(permission.exists)
        XCTAssertEqual(permission.value as? String, "표준")
        capture("input-tools")
        close.tap()
        drawer.tap()
        XCTAssertTrue(app.buttons["home-drawer-bots"].waitForExistence(timeout: 5))
        let closeDrawer = app.buttons["home-drawer-close"]
        XCTAssertTrue(closeDrawer.isHittable)
        XCTAssertTrue(app.buttons["내 사용량"].isHittable)
        capture("menu")
        closeDrawer.tap()
        let restored = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: tools)
        XCTAssertEqual(XCTWaiter.wait(for: [restored], timeout: 5), .completed)
    }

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
    func testSettingsDetailReturnsToListWithOneBackTap() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let drawer = app.buttons["home-drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 15))
        drawer.tap()
        let settings = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '설정'")).firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()
        let accounts = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '모델과 계정'")).firstMatch
        XCTAssertTrue(accounts.waitForExistence(timeout: 5))
        accounts.tap()
        XCTAssertTrue(app.staticTexts["역할별 기본 모델"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["설정 목록"].exists)
        app.verifySettingsChrome(detail: true)
        app.settingsBack.tap()
        XCTAssertTrue(accounts.waitForExistence(timeout: 5))
        XCTAssertTrue(app.textFields["설정 찾기"].exists)
        accounts.tap()
        XCTAssertTrue(app.staticTexts["역할별 기본 모델"].waitForExistence(timeout: 5))
        let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5))
        let end = app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5))
        start.press(forDuration: 0.1, thenDragTo: end)
        XCTAssertTrue(accounts.waitForExistence(timeout: 5))
        XCTAssertTrue(app.textFields["설정 찾기"].exists)
        app.verifySettingsChrome(detail: false)
        app.buttons["settings-close"].tap()
        XCTAssertTrue(drawer.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["main-tab-home"].isHittable)
    }

    @MainActor
    func testSettingsDrawerShortcutReturnsToSettingsIndex() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let drawer = app.buttons["home-drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 15))
        drawer.tap()
        let shortcut = app.buttons["home-drawer-connections"]
        XCTAssertTrue(shortcut.waitForExistence(timeout: 5))
        if !shortcut.isHittable { app.swipeUp() }
        shortcut.tap()
        XCTAssertTrue(app.buttons["연결 탐색"].waitForExistence(timeout: 10))
        app.verifySettingsChrome(detail: true)
        app.settingsBack.tap()
        XCTAssertTrue(app.textFields["설정 찾기"].waitForExistence(timeout: 5))
        app.verifySettingsChrome(detail: false)
    }

    @MainActor
    func testSettingsDetailClosesToConfirmations() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let tab = app.buttons["main-tab-confirmations"]
        XCTAssertTrue(tab.waitForExistence(timeout: 15))
        tab.tap()
        let open = app.buttons["설정"]
        XCTAssertTrue(open.waitForExistence(timeout: 5))
        open.tap()
        let accounts = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '모델과 계정'")).firstMatch
        XCTAssertTrue(accounts.waitForExistence(timeout: 5))
        app.verifySettingsChrome(detail: false)
        accounts.tap()
        XCTAssertTrue(app.staticTexts["역할별 기본 모델"].waitForExistence(timeout: 5))
        app.verifySettingsChrome(detail: true)
        app.buttons["settings-close"].tap()
        XCTAssertTrue(open.waitForExistence(timeout: 5))
        XCTAssertTrue(tab.isHittable)
        XCTAssertFalse(app.textFields["설정 찾기"].exists)
    }

    @MainActor
    func testProjectScratchpadAndTruncatedGitStatus() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let projects = app.buttons["main-tab-projects"].firstMatch
        XCTAssertTrue(projects.waitForExistence(timeout: 15))
        projects.tap()
        let chooser = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '프로젝트 선택' OR label == '프로젝트 전환'")).firstMatch
        XCTAssertTrue(chooser.waitForExistence(timeout: 10))
        chooser.tap()
        let project = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'project-choice-' AND label CONTAINS 'atlas-api'")).firstMatch
        XCTAssertTrue(project.waitForExistence(timeout: 10), "변경 파일 1,001개가 있는 격리 프로젝트 atlas-api가 필요합니다.")
        project.tap()
        let manage = app.buttons["project-manage"]
        XCTAssertTrue(manage.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["project-pm"].isHittable)
        XCTAssertTrue(app.buttons["project-tasks"].isHittable)
        manage.tap()
        let note = app.buttons["project-local-note"].firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 5))
        let back = app.buttons["project-detail-back"]
        let window = app.windows.firstMatch.frame
        let split = UIDevice.current.userInterfaceIdiom == .pad && window.width >= 720
        let row = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'workspace-project-' AND label CONTAINS 'atlas-api'")).firstMatch
        if split {
            XCTAssertTrue(row.isHittable)
            XCTAssertTrue(projects.isHittable)
            XCTAssertFalse(back.exists)
            XCTAssertLessThanOrEqual(row.frame.maxX, window.minX + 320)
            XCTAssertGreaterThanOrEqual(note.frame.minX, window.minX + 320)
        } else {
            XCTAssertTrue(back.isHittable)
            XCTAssertFalse(projects.exists)
            XCTAssertFalse(row.exists)
        }
        XCTAssertFalse(app.navigationBars.buttons["BackButton"].exists)
        note.tap()
        let text = app.textViews["다음에 살펴볼 내용"]
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        text.tap()
        text.typeText("Plan")
        app.buttons["저장"].tap()
        app.buttons["project-tasks"].tap()
        XCTAssertFalse(note.exists)
        if split {
            XCTAssertTrue(projects.isHittable)
            XCTAssertTrue(row.isHittable)
            XCTAssertFalse(back.exists)
            row.tap()
        } else {
            XCTAssertFalse(projects.exists)
            back.tap()
            XCTAssertTrue(projects.waitForExistence(timeout: 5))
            XCTAssertTrue(projects.isHittable)
            XCTAssertFalse(back.exists)
            chooser.tap()
            XCTAssertTrue(project.waitForExistence(timeout: 5))
            project.tap()
        }
        XCTAssertTrue(manage.waitForExistence(timeout: 5))
        app.buttons["project-tasks"].tap()
        app.buttons["project-overview"].tap()
        manage.tap()
        XCTAssertTrue(note.waitForExistence(timeout: 5))
        note.tap()
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        XCTAssertEqual(text.value as? String, "Plan")
        text.tap()
        text.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.03)).tap()
        text.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: "Plan".count))
        XCTAssertEqual(text.value as? String ?? "", "")
        app.buttons["저장"].tap()
        note.tap()
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        XCTAssertEqual(text.value as? String ?? "", "")
        app.buttons["취소"].tap()
        app.buttons["project-session-inspection"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["있음 (일부만 확인)"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["main"].exists)
        XCTAssertTrue(app.staticTexts["0개"].exists)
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
        app.settingsBack.tap()
        XCTAssertTrue(images.waitForExistence(timeout: 5))
        XCTAssertFalse(images.label.contains("보조 모델"))
        let search = app.textFields["설정 찾기"]
        search.tap()
        search.typeText("보조 모델")
        XCTAssertTrue(app.staticTexts["검색 결과가 없습니다"].waitForExistence(timeout: 5))
        XCTAssertFalse(images.exists)
    }
}

extension WorkspaceRealServerUITests {
    @MainActor
    func testReadOnlyChannelPreviews() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()

        func tap(_ element: XCUIElement, towardTop: Bool = false) {
            XCTAssertTrue(element.waitForExistence(timeout: 10))
            for _ in 0..<3 {
                if element.isHittable { break }
                if towardTop { app.swipeDown() } else { app.swipeUp() }
            }
            XCTAssertTrue(element.isHittable)
            element.tap()
        }

        func open(_ name: String) {
            tap(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", name)).firstMatch)
        }

        func capture(_ name: String) {
            let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }

        tap(app.buttons["home-drawer-button"])
        open("설정")
        open("MCP와 소셜 연결")
        open("연결 탐색")
        let all = app.buttons["channel-filter-all"].firstMatch
        let tools = app.buttons["channel-filter-tools"].firstMatch
        tap(tools)
        XCTAssertTrue(tools.isSelected)
        XCTAssertFalse(all.isSelected)
        tap(all)
        XCTAssertTrue(all.isSelected)
        tap(app.buttons["승인 티켓"])
        tap(app.buttons["발급 미리보기"])
        let ticket = app.staticTexts["예시 티켓 · 사용 전 · 실제 코드는 발급하지 않았습니다."]
        XCTAssertTrue(ticket.waitForExistence(timeout: 4))
        capture("ticketMade")
        tap(app.buttons["예시 티켓 폐기"])
        XCTAssertTrue(ticket.waitForNonExistence(timeout: 3))

        tap(app.buttons["외부 수신"])
        let check = app.buttons["허용 여부 확인"]
        XCTAssertTrue(check.waitForExistence(timeout: 8))
        XCTAssertFalse(check.isEnabled)
        let fields = app.descendants(matching: .any)
        let sender = fields["channel-sender"].firstMatch
        tap(sender)
        sender.typeText("operator\n")
        fields["channel-id"].firstMatch.typeText("chat-1\n")
        fields["channel-message"].firstMatch.typeText("/board")
        if app.keyboards.firstMatch.exists { tap(app.buttons["입력 완료"]) }
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3))
        XCTAssertTrue(check.isEnabled)
        tap(check)
        XCTAssertTrue(app.staticTexts["확인 불가 · 신뢰하는 발신자 정보는 데스크톱에서 확인하세요."].waitForExistence(timeout: 5))
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3))
        capture("webhook")
        tap(app.buttons["연결 찾기"], towardTop: true)
        let mail = app.buttons["channel-filter-mail"].firstMatch
        XCTAssertTrue(mail.waitForExistence(timeout: 5))
        XCTAssertTrue(mail.isSelected)
        XCTAssertTrue(app.staticTexts["검색 결과 · 1"].waitForExistence(timeout: 5))
        capture("channel-discovery")
        open("Gmail")
        XCTAssertTrue(app.staticTexts["Gmail · 미연결"].waitForExistence(timeout: 5))
        let recovery = app.staticTexts["데스크톱의 연결 관리에서 인증 만료 여부를 확인하고 다시 연결하세요."]
        XCTAssertTrue(recovery.waitForExistence(timeout: 5))
        let notice = recovery.frame
        let window = app.windows.firstMatch.frame
        XCTAssertFalse(notice.isEmpty)
        XCTAssertTrue(window.contains(notice))
        let geometry = XCTAttachment(string: "recovery=\(notice), window=\(window)")
        geometry.name = "disconnected-recovery-bounds"
        geometry.lifetime = .keepAlways
        add(geometry)
        capture("disconnected-recovery")
        tap(app.buttons["연결 관리 미리보기"])
        let example = app.staticTexts["예시 연결입니다. 실제 계정에는 영향이 없습니다."]
        XCTAssertTrue(example.waitForExistence(timeout: 4))
        capture("connManage")
        tap(app.buttons["연결 해제"])
        XCTAssertTrue(app.staticTexts["연결을 해제할까요?"].waitForExistence(timeout: 4))
        XCTAssertTrue(app.buttons["예시 연결 해제"].exists)
        capture("connOff")
        tap(app.buttons["취소"])
        XCTAssertTrue(example.waitForExistence(timeout: 4))
        tap(app.buttons["연결 해제"])
        tap(app.buttons["관리로 돌아가기"])
        tap(app.buttons["취소"])
        XCTAssertTrue(app.staticTexts["Gmail · 미연결"].waitForExistence(timeout: 4))
    }
}
