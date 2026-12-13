import XCTest

final class StateJourneyRealServerUITests: XCTestCase {
    @MainActor
    func testRealAppLifecycleDeepLinkKeyboardAndRevocationConvergence() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let rawUri = try XCTUnwrap(env["AFDESK_PAIR_URI"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        XCTAssertFalse(rawUri.isEmpty)
        let pairURL = try XCTUnwrap(URL(string: rawUri))
        let serverURLString = try XCTUnwrap(env["AFDESK_SERVER_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let ownerToken = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let negativeControl = env["AFDESK_NEGATIVE_CONTROL"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        let app = XCUIApplication()
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15))
        app.open(pairURL)

        let pairingButtons = [
            "코드가 같습니다",
            "다음",
            "호스트 확인하고 연결",
            "이 권한으로 연결",
            "생체 인증 없이 완료",
            "완료",
            "확인으로",
            "홈으로",
            "허용",
            "Allow"
        ]

        for _ in 0..<20 {
            if !app.navigationBars["기기 연결"].exists && app.buttons["봇"].exists && app.buttons["봇"].isHittable {
                break
            }
            var tapped = false
            for label in pairingButtons {
                let btn = app.buttons[label].firstMatch
                if btn.waitForExistence(timeout: 0.6) && btn.isHittable {
                    btn.tap()
                    tapped = true
                    Thread.sleep(forTimeInterval: 1.0)
                    break
                }
            }
            if !tapped {
                app.swipeUp()
                Thread.sleep(forTimeInterval: 0.6)
            }
        }

        let botsTab = app.buttons["봇"].firstMatch
        XCTAssertTrue(botsTab.waitForExistence(timeout: 15))
        botsTab.tap()
        let botText = app.staticTexts["EI-895-Sim-Bot"].firstMatch
        XCTAssertTrue(botText.waitForExistence(timeout: 12))

        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 8) || app.state != .runningForeground)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(botsTab.waitForExistence(timeout: 10))
        XCTAssertTrue(botText.waitForExistence(timeout: 10))

        let homeTab = app.buttons["홈"].firstMatch
        XCTAssertTrue(homeTab.waitForExistence(timeout: 5))
        homeTab.tap()
        let composer = app.descendants(matching: .any)["home-composer-field"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "Home composer field (home-composer-field) must exist")
        XCTAssertTrue(composer.isHittable, "Home composer field must be hittable")
        composer.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 8), "Software keyboard must appear when composer is tapped")
        composer.typeText("c45-draft")
        let typedValue = (composer.value as? String) ?? ""
        XCTAssertTrue(typedValue.contains("c45-draft"), "Composer must contain typed draft 'c45-draft', got: \(typedValue)")

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["봇"].firstMatch.waitForExistence(timeout: 15))
        app.buttons["봇"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["EI-895-Sim-Bot"].firstMatch.waitForExistence(timeout: 12))

        if negativeControl != "c49_omit_revocation_trigger" {
            let revokeStatus = try revokeAllDevicesOnServer(baseURLString: serverURLString, ownerToken: ownerToken)
            XCTAssertEqual(revokeStatus, 200)
        }

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["홈"].firstMatch.waitForExistence(timeout: 15))
        app.buttons["봇"].firstMatch.tap()

        let expiredBanner = app.staticTexts["세션 인증이 만료되었습니다"].firstMatch
        let reconnectButton = app.buttons.matching(NSPredicate(format: "label CONTAINS '다시 연결' OR label CONTAINS '연결'")).firstMatch
        let authNotice = app.staticTexts.matching(NSPredicate(format: "label CONTAINS '만료' OR label CONTAINS '인증' OR label CONTAINS '불러오지'")).firstMatch
        let staleBot = app.staticTexts["EI-895-Sim-Bot"].firstMatch

        let reconnectVisible = expiredBanner.waitForExistence(timeout: 12)
            || reconnectButton.waitForExistence(timeout: 4)
            || authNotice.waitForExistence(timeout: 4)
        let staleCleared = staleBot.waitForNonExistence(timeout: 10)

        XCTAssertTrue(staleCleared, "C49_REVOKED_CREDENTIAL_ACCEPTED: stale bot data remained accessible (negativeControl=\(negativeControl))")
        XCTAssertTrue(reconnectVisible, "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked iOS session must surface unauthorized/re-pair state (negativeControl=\(negativeControl))")
    }

    private func revokeAllDevicesOnServer(baseURLString: String, ownerToken: String) throws -> Int {
        guard let url = URL(string: "\(baseURLString)/api/network/devices") else {
            return 0
        }
        var req = URLRequest(url: url)
        req.httpMethod = "DELETE"
        req.setValue("Bearer \(ownerToken)", forHTTPHeaderField: "Authorization")
        let sem = DispatchSemaphore(value: 0)
        final class Box: @unchecked Sendable { var status = 0 }
        let box = Box()
        URLSession.shared.dataTask(with: req) { _, resp, _ in
            box.status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + 10)
        return box.status
    }
}
