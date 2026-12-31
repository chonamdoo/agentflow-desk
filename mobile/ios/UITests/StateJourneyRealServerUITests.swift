import UIKit
import XCTest

final class StateJourneyRealServerUITests: XCTestCase {
    @MainActor
    func testProjectStartEvidence() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let uri = try mintPairUri(baseURLString: XCTUnwrap(env["AFDESK_SERVER_URL"]), ownerToken: XCTUnwrap(env["AFDESK_OWNER_TOKEN"]), scope: "mobile:standard")
        let app = XCUIApplication()
        app.launchArguments += ["-AppleLanguages", "(ko)", "-AppleLocale", "ko_KR"]
        app.launch()
        app.open(try XCTUnwrap(URL(string: uri)))
        _ = completePairingFlow(app)
        func save(_ name: String) {
            let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        let home = app.buttons["main-tab-home"].firstMatch
        XCTAssertTrue(home.waitForExistence(timeout: 12))
        home.tap()
        let target = app.buttons["home-project-target"].firstMatch
        XCTAssertTrue(target.waitForExistence(timeout: 12))
        for (tag, expected) in [("event", "checklist"), ("writing", "paragraph")] {
            target.tap()
            let project = app.buttons["project-choice-" + (try XCTUnwrap(env["AFDESK_PROJECT_" + tag.uppercased()]))].firstMatch
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            project.tap()
            let card = app.buttons["project-start-suggestion-" + expected].firstMatch
            let visible = card.waitForExistence(timeout: 12)
            XCTAssertTrue(app.buttons["main-tab-projects"].isSelected)
            XCTAssertTrue(app.buttons["project-start-material"].exists)
            XCTAssertTrue(app.staticTexts["project-start-title"].exists)
            save("project-" + tag)
            XCTAssertTrue(visible)
            XCTAssertGreaterThanOrEqual(card.frame.height, 44)
            XCTAssertEqual(card.frame.minX, app.windows.firstMatch.frame.maxX - card.frame.maxX, accuracy: 1.5)
            if tag == "event" {
                home.tap()
                XCTAssertTrue(home.isSelected)
                XCTAssertFalse(app.buttons["project-start-material"].exists)
            }
            if tag == "writing" {
                app.swipeUp()
                save("project-scrolled")
                XCTAssertTrue(card.isHittable)
                card.tap()
                let editor = app.descendants(matching: .any)["home-composer-field"].firstMatch
                XCTAssertEqual(editor.value as? String, "원고 첫 문단을 내 말투를 살려 다듬어 줘.")
                save("project-draft")
            }
        }
    }

    @MainActor
    func testPausedBotHeaderAndComposerBounds() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let server = try XCTUnwrap(env["AFDESK_SERVER_URL"])
        let owner = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"])
        let name = "개인 봇"
        _ = try ensureTargetBot(baseURLString: server, ownerToken: owner, displayName: name)
        let uri = try mintPairUri(baseURLString: server, ownerToken: owner, scope: "mobile:standard")
        let app = XCUIApplication()
        app.launch()
        app.open(try XCTUnwrap(URL(string: uri)))
        _ = completePairingFlow(app)
        app.openBotsFromHomeDrawer()
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", name)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()
        let settings = app.buttons["bot-settings-button"]
        XCTAssertTrue(settings.waitForExistence(timeout: 10))
        let chip = app.buttons["bot-deep-drill-toggle"]
        let composer = app.descendants(matching: .any)["bot-composer-field"].firstMatch
        XCTAssertTrue(chip.waitForExistence(timeout: 8))
        XCTAssertTrue(composer.waitForExistence(timeout: 8))
        print("Bot detail bounds", app.frame.width, app.scrollViews.firstMatch.frame.maxY, chip.frame.minY, chip.frame.maxY, composer.frame.minY)
        XCTAssertLessThanOrEqual(chip.frame.maxY, composer.frame.minY)
        XCTAssertLessThanOrEqual(app.scrollViews.firstMatch.frame.maxY, chip.frame.minY)
        XCTAssertFalse(app.staticTexts["모바일 QA 요청을 처리하지 못했습니다"].exists)
        let send = app.buttons["bot-composer-send"]
        let draft = "draft872"
        composer.tap()
        composer.typeText(draft)
        XCTAssertTrue(send.isEnabled)
        settings.tap()
        let pause = app.buttons["bot-pause-resume-button"]
        XCTAssertTrue(pause.waitForExistence(timeout: 5))
        pause.tap()
        let confirm = app.buttons["멈추기"].firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 3))
        confirm.tap()
        let paused = app.descendants(matching: .any).matching(NSPredicate(format: "label == '상태 일시정지'")).firstMatch
        XCTAssertTrue(paused.waitForExistence(timeout: 10))
        app.buttons["닫기"].firstMatch.tap()
        XCTAssertTrue(app.descendants(matching: .any)["bot-composer-paused"].waitForExistence(timeout: 4))
        XCTAssertFalse(send.isEnabled)
        XCTAssertFalse(composer.isEnabled)
        XCTAssertEqual(composer.value as? String, draft)
        let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        attachment.name = "paused-bot"
        attachment.lifetime = .keepAlways
        add(attachment)
        settings.tap()
        XCTAssertTrue(pause.waitForExistence(timeout: 5))
        pause.tap()
        let idle = app.descendants(matching: .any).matching(NSPredicate(format: "label == '상태 쉬는 중'")).firstMatch
        XCTAssertTrue(idle.waitForExistence(timeout: 10))
        app.buttons["닫기"].firstMatch.tap()
        XCTAssertTrue(composer.isEnabled)
        XCTAssertTrue(send.isEnabled)
        XCTAssertEqual(composer.value as? String, draft)
    }

    @MainActor
    func testRealAppLifecycleDeepLinkKeyboardAndRevocationConvergence() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let serverURLString = try XCTUnwrap(env["AFDESK_SERVER_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let ownerToken = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let negativeControl = env["AFDESK_NEGATIVE_CONTROL"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        _ = try ensureTargetBot(baseURLString: serverURLString, ownerToken: ownerToken, displayName: "EI-895-Sim-Bot")
        let rawUri: String
        if let configuredUri = env["AFDESK_PAIR_URI"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !configuredUri.isEmpty {
            rawUri = configuredUri
        } else {
            rawUri = try mintPairUri(baseURLString: serverURLString, ownerToken: ownerToken, scope: "mobile:standard")
        }
        XCTAssertFalse(rawUri.isEmpty)
        let pairURL = try XCTUnwrap(URL(string: rawUri))

        let app = XCUIApplication()
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15))
        app.open(pairURL)
        _ = completePairingFlow(app)

        app.openBotsFromHomeDrawer()
        let botText = app.staticTexts["EI-895-Sim-Bot"].firstMatch
        XCTAssertTrue(botText.waitForExistence(timeout: 12))

        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 8) || app.state != .runningForeground)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(botText.waitForExistence(timeout: 10))
        let schedules = app.buttons["bots-open-schedules"]
        XCTAssertTrue(schedules.waitForExistence(timeout: 5))
        if !schedules.isHittable { app.swipeUp() }
        schedules.tap()
        let scheduleBar = app.navigationBars["예약 스케줄"]
        XCTAssertTrue(scheduleBar.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'main-tab-'")).firstMatch.exists)
        scheduleBar.buttons["BackButton"].tap()
        XCTAssertTrue(schedules.waitForExistence(timeout: 5))
        let homeTab = app.buttons["main-tab-home"].firstMatch
        if UIDevice.current.userInterfaceIdiom == .pad && app.windows.firstMatch.frame.width >= 600 {
            XCTAssertTrue(homeTab.waitForExistence(timeout: 5))
            homeTab.tap()
        } else {
            XCTAssertFalse(homeTab.exists)
            let back = app.buttons["bots-back-button"]
            XCTAssertTrue(back.waitForExistence(timeout: 5))
            back.tap()
            XCTAssertTrue(homeTab.waitForExistence(timeout: 5))
        }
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
        app.openBotsFromHomeDrawer()
        XCTAssertTrue(app.staticTexts["EI-895-Sim-Bot"].firstMatch.waitForExistence(timeout: 12))

        let probeToken = try mintExchangedMobileToken(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            scope: "mobile:standard",
            deviceLabel: "iOS-895-C49-Probe"
        )
        let (preRevokeProbeStatus, _) = try sendJSONRequest(
            method: "GET",
            urlString: "\(serverURLString)/api/bots",
            token: probeToken
        )
        XCTAssertEqual(preRevokeProbeStatus, 200)
        let preRevokeDevices = try countActiveNetworkDevices(baseURLString: serverURLString, ownerToken: ownerToken)
        XCTAssertGreaterThanOrEqual(preRevokeDevices, 2)

        if negativeControl != "c49_omit_revocation_trigger" {
            let revokeStatus = try revokeAllDevicesOnServer(baseURLString: serverURLString, ownerToken: ownerToken)
            XCTAssertEqual(revokeStatus, 200)
        }

        let postRevokeDevices = try countActiveNetworkDevices(baseURLString: serverURLString, ownerToken: ownerToken)
        XCTAssertEqual(
            postRevokeDevices,
            0,
            "C49_REVOKED_CREDENTIAL_ACCEPTED: server storage still holds \(postRevokeDevices) active devices (negativeControl=\(negativeControl))"
        )
        let botsBeforeStaleWrite = try countBotsOnServer(baseURLString: serverURLString, ownerToken: ownerToken)
        let (staleReadStatus, _) = try sendJSONRequest(
            method: "GET",
            urlString: "\(serverURLString)/api/bots",
            token: probeToken
        )
        let (staleWriteStatus, _) = try sendJSONRequest(
            method: "POST",
            urlString: "\(serverURLString)/api/bots",
            token: probeToken,
            body: [
                "displayName": "Stale-UI-Probe-Bot",
                "role": "Revoked",
                "kind": "assistant",
                "autonomyLevel": 1
            ]
        )
        let botsAfterStaleWrite = try countBotsOnServer(baseURLString: serverURLString, ownerToken: ownerToken)
        XCTAssertEqual(
            staleReadStatus,
            401,
            "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked token read returned \(staleReadStatus) (negativeControl=\(negativeControl))"
        )
        XCTAssertEqual(
            staleWriteStatus,
            401,
            "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked token write returned \(staleWriteStatus) (negativeControl=\(negativeControl))"
        )
        XCTAssertEqual(botsAfterStaleWrite, botsBeforeStaleWrite)

        app.terminate()
        app.launch()

        let expiredBanner = app.staticTexts["연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요."].firstMatch
        let homeDrawer = app.buttons["home-drawer-button"].firstMatch
        XCTAssertTrue(
            expiredBanner.waitForExistence(timeout: 12),
            "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked iOS session must surface expired banner on relaunch (negativeControl=\(negativeControl))"
        )
        XCTAssertTrue(homeDrawer.waitForExistence(timeout: 10))
        XCTAssertTrue(homeDrawer.isHittable)
        XCTAssertLessThanOrEqual(expiredBanner.frame.maxY, homeDrawer.frame.minY)

        app.openBotsFromHomeDrawer()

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

    @MainActor
    func testRealAppBiometricLockKoreanLargeTextKeyboardAndDuplicateApprovalGuard() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let serverURLString = try XCTUnwrap(env["AFDESK_SERVER_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let ownerToken = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let negativeControl = env["AFDESK_NEGATIVE_CONTROL"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        let botId = try ensureTargetBot(baseURLString: serverURLString, ownerToken: ownerToken, displayName: "EI-895-Sim-Bot")
        let suffix = String(UUID().uuidString.prefix(8))
        let bioMarker = "EI895-BIO-\(suffix)"
        let raceMarker = "EI895-C17-\(suffix)"
        let bioApprovalId = try createBotApproval(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            botId: botId,
            runId: bioMarker,
            stepId: "step-\(bioMarker)",
            actionClass: "financial"
        )
        let raceApprovalId = try createBotApproval(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            botId: botId,
            runId: raceMarker,
            stepId: "step-\(raceMarker)",
            actionClass: "write_external"
        )
        let pairUri = try mintPairUri(baseURLString: serverURLString, ownerToken: ownerToken, scope: "mobile:standard")
        let pairURL = try XCTUnwrap(URL(string: pairUri))

        let app = XCUIApplication()
        app.launchArguments = [
            "-AppleLanguages", "(ko)",
            "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXL"
        ]
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15))
        app.open(pairURL)
        let sawSimulatorBiometricFallback = completePairingFlow(app)
        XCTAssertTrue(sawSimulatorBiometricFallback, "Simulator pairing must surface non-Secure-Enclave biometric fallback notice")

        let homeTab = app.buttons["main-tab-home"].firstMatch
        XCTAssertTrue(homeTab.waitForExistence(timeout: 15))
        homeTab.tap()

        let composer = app.descendants(matching: .any)["home-composer-field"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        XCTAssertTrue(composer.isHittable)
        composer.tap()
        let homeKeyboard = app.keyboards.firstMatch
        XCTAssertTrue(homeKeyboard.waitForExistence(timeout: 8))
        XCTAssertLessThanOrEqual(composer.frame.maxY, homeKeyboard.frame.minY + 4)
        composer.typeText("한글-c45")
        let homeTypedValue = (composer.value as? String) ?? ""
        XCTAssertTrue(
            homeTypedValue.contains("한글") && homeTypedValue.contains("c45"),
            "Korean/large-text composer must preserve both Korean and ASCII input '한글-c45', got: \(homeTypedValue)"
        )

        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 8) || app.state != .runningForeground)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))

        let confirmationsTab = app.buttons.matching(
            NSPredicate(format: "label == '확인' OR label BEGINSWITH '확인, '")
        ).firstMatch
        XCTAssertTrue(confirmationsTab.waitForExistence(timeout: 15))
        confirmationsTab.tap()

        let bioRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS %@", bioMarker))
            .firstMatch
        XCTAssertTrue(waitForScrollableElement(bioRow, in: app, timeout: 15), "Pending financial approval \(bioMarker) must appear on Confirmations tab")
        bioRow.tap()

        let faceIdNotice = app.staticTexts["Face ID가 필요합니다"].firstMatch
        XCTAssertTrue(waitForScrollableElement(faceIdNotice, in: app, timeout: 10))
        let faceIdApproveButton = app.buttons["Face ID로 이번만 승인"].firstMatch
        XCTAssertTrue(waitForScrollableElement(faceIdApproveButton, in: app, timeout: 10))
        faceIdApproveButton.tap()

        let refusalTitle = app.staticTexts["요청이 처리되지 않았습니다"].firstMatch
        let biometricKeyDetail = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS 'P-256 biometric key'")
        ).firstMatch
        XCTAssertTrue(refusalTitle.waitForExistence(timeout: 10), "Simulator without Secure Enclave biometric key must surface refusal banner on high-risk approval")
        XCTAssertTrue(biometricKeyDetail.waitForExistence(timeout: 8), "High-risk financial approval must fail closed specifically on missing P-256 biometric key")
        XCTAssertFalse(app.staticTexts["접수됨"].firstMatch.exists)

        let bioStatusAfterAttempt = try fetchApprovalStatus(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            botId: botId,
            approvalId: bioApprovalId
        )
        XCTAssertEqual(bioStatusAfterAttempt, "pending", "High-risk approval must remain pending on server after simulator biometric failure")

        let denyOpen = app.buttons["deny-open"].firstMatch
        XCTAssertTrue(waitForScrollableElement(denyOpen, in: app, timeout: 8))
        denyOpen.tap()
        let denyField = app.descendants(matching: .any)["deny-reason-field"].firstMatch
        XCTAssertTrue(denyField.waitForExistence(timeout: 8))
        denyField.tap()
        let denialKeyboard = app.keyboards.firstMatch
        XCTAssertTrue(denialKeyboard.waitForExistence(timeout: 8))
        let denySend = app.buttons["deny-send"].firstMatch
        let denyCancel = app.buttons["deny-cancel"].firstMatch
        XCTAssertEqual(denySend.label, "거절 보내기")
        XCTAssertEqual(denyCancel.label, "취소")
        for control in [denySend, denyCancel] {
            XCTAssertTrue(control.isHittable)
            XCTAssertLessThanOrEqual(control.frame.maxY, denialKeyboard.frame.minY)
        }
        denyField.typeText("한글거절사유")
        let denyTyped = (denyField.value as? String) ?? ""
        XCTAssertTrue(
            denyTyped.contains("한글거절사유"),
            "Denial reason field must contain typed Korean text '한글거절사유', got: \(denyTyped)"
        )
        XCTAssertNotEqual(denyTyped, "거절 이유")
        denyCancel.tap()
        XCTAssertTrue(denyField.waitForNonExistence(timeout: 8))

        let backToConfirmations = app.navigationBars.buttons.element(boundBy: 0)
        XCTAssertTrue(backToConfirmations.waitForExistence(timeout: 8))
        backToConfirmations.tap()
        _ = try decideApprovalOnServer(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            botId: botId,
            approvalId: bioApprovalId,
            action: "deny"
        )

        let raceRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS %@", raceMarker))
            .firstMatch
        XCTAssertTrue(waitForScrollableElement(raceRow, in: app, timeout: 15), "Pending competing approval \(raceMarker) must appear on Confirmations tab")
        raceRow.tap()

        let raceApproveButton = app.buttons["Face ID로 이번만 승인"].firstMatch
        XCTAssertTrue(waitForScrollableElement(raceApproveButton, in: app, timeout: 10))

        if negativeControl != "c17_omit_competing_resolution" {
            let competingStatus = try decideApprovalOnServer(
                baseURLString: serverURLString,
                ownerToken: ownerToken,
                botId: botId,
                approvalId: raceApprovalId,
                action: "deny"
            )
            XCTAssertEqual(competingStatus, 200)
        }

        raceApproveButton.tap()
        let alreadyDeniedDetail = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS 'already denied'")
        ).firstMatch
        XCTAssertTrue(
            refusalTitle.waitForExistence(timeout: 10),
            "C17_APPROVAL_SECOND_DECISION_ACCEPTED: stale iOS approval screen must surface refusal banner (negativeControl=\(negativeControl))"
        )
        XCTAssertTrue(
            alreadyDeniedDetail.waitForExistence(timeout: 8),
            "C17_APPROVAL_SECOND_DECISION_ACCEPTED: server must reject duplicate approval with 'already denied' conflict before biometric challenge (negativeControl=\(negativeControl))"
        )
        XCTAssertFalse(
            biometricKeyDetail.exists,
            "C17_APPROVAL_SECOND_DECISION_ACCEPTED: rejection must come from C17 server conflict, not simulator biometric key check (negativeControl=\(negativeControl))"
        )
        XCTAssertFalse(app.staticTexts["접수됨"].firstMatch.exists)

        let raceStatusOnServer = try fetchApprovalStatus(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            botId: botId,
            approvalId: raceApprovalId
        )
        XCTAssertEqual(
            raceStatusOnServer,
            "denied",
            "C17_APPROVAL_SECOND_DECISION_ACCEPTED: competing terminal server decision must remain denied (negativeControl=\(negativeControl))"
        )

        let backAfterRace = app.navigationBars.buttons.element(boundBy: 0)
        XCTAssertTrue(backAfterRace.waitForExistence(timeout: 8))
        backAfterRace.tap()
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 8) || app.state != .runningForeground)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(raceRow.waitForNonExistence(timeout: 12), "Resolved approval card must disappear after foreground refresh")

        let qaDeepLink = try XCTUnwrap(URL(string: "agentflow://qa/run-895?requestId=req-\(suffix)"))
        app.open(qaDeepLink)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))

        let qaResult = app.navigationBars["QA 결과"]
        XCTAssertTrue(qaResult.waitForExistence(timeout: 10))
        qaResult.buttons.element(boundBy: 0).tap()

        app.openBotsFromHomeDrawer()
        XCTAssertTrue(app.staticTexts["EI-895-Sim-Bot"].firstMatch.waitForExistence(timeout: 12))
    }

    @MainActor
    @discardableResult
    private func completePairingFlow(_ app: XCUIApplication) -> Bool {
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
        var sawSimulatorBiometricFallback = false
        for _ in 0..<24 {
            if !app.navigationBars["기기 연결"].exists && app.buttons["main-tab-home"].exists && app.buttons["main-tab-home"].isHittable {
                break
            }
            if app.staticTexts["시뮬레이터 · 보안 칩 없음"].firstMatch.exists
                || app.buttons["생체 인증 없이 완료"].firstMatch.exists
                || app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Face ID 미등록'")).firstMatch.exists {
                sawSimulatorBiometricFallback = true
            }
            var tapped = false
            for label in pairingButtons {
                let btn = app.buttons[label].firstMatch
                if btn.waitForExistence(timeout: 0.6) && btn.isHittable {
                    if label == "생체 인증 없이 완료" {
                        sawSimulatorBiometricFallback = true
                    }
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
        return sawSimulatorBiometricFallback
    }

    @MainActor
    private func waitForScrollableElement(_ element: XCUIElement, in app: XCUIApplication, timeout: TimeInterval) -> Bool {
        if element.waitForExistence(timeout: min(4, timeout)) && element.isHittable {
            return true
        }
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if element.exists && element.isHittable {
                return true
            }
            app.swipeUp()
            Thread.sleep(forTimeInterval: 0.4)
            if element.exists && element.isHittable {
                return true
            }
        }
        return element.exists
    }

    private func sendJSONRequest(
        method: String,
        urlString: String,
        token: String,
        body: [String: Any]? = nil
    ) throws -> (Int, [String: Any]) {
        guard let url = URL(string: urlString) else {
            return (0, [:])
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let sem = DispatchSemaphore(value: 0)
        final class Box: @unchecked Sendable {
            var status = 0
            var json: [String: Any] = [:]
        }
        let box = Box()
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            box.status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if let data, let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                box.json = parsed
            }
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + 10)
        return (box.status, box.json)
    }

    private func ensureTargetBot(baseURLString: String, ownerToken: String, displayName: String) throws -> String {
        let (listStatus, listBody) = try sendJSONRequest(
            method: "GET",
            urlString: "\(baseURLString)/api/bots",
            token: ownerToken
        )
        XCTAssertEqual(listStatus, 200)
        let bots = (listBody["bots"] as? [[String: Any]]) ?? []
        if let existing = bots.first(where: { ($0["displayName"] as? String) == displayName }),
           let existingId = (existing["botId"] as? String) ?? (existing["id"] as? String) {
            return existingId
        }
        let (createStatus, created) = try sendJSONRequest(
            method: "POST",
            urlString: "\(baseURLString)/api/bots",
            token: ownerToken,
            body: [
                "displayName": displayName,
                "role": "SimulatorVerifier",
                "kind": "assistant",
                "autonomyLevel": 1
            ]
        )
        XCTAssertLessThan(createStatus, 300)
        return try XCTUnwrap(
            ((created["bot"] as? [String: Any])?["botId"] as? String)
                ?? (created["botId"] as? String)
        )
    }

    private func mintPairUri(baseURLString: String, ownerToken: String, scope: String) throws -> String {
        let (status, body) = try sendJSONRequest(
            method: "POST",
            urlString: "\(baseURLString)/api/network/mobile-pair",
            token: ownerToken,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(status, 200)
        return try XCTUnwrap(body["pairUri"] as? String)
    }

    private func createBotApproval(
        baseURLString: String,
        ownerToken: String,
        botId: String,
        runId: String,
        stepId: String,
        actionClass: String
    ) throws -> String {
        let (status, body) = try sendJSONRequest(
            method: "POST",
            urlString: "\(baseURLString)/api/bots/\(botId)/approvals",
            token: ownerToken,
            body: [
                "runId": runId,
                "stepId": stepId,
                "actionClass": actionClass,
                "reversible": false
            ]
        )
        XCTAssertEqual(status, 201)
        return try XCTUnwrap(
            (body["approvalId"] as? String)
                ?? ((body["approval"] as? [String: Any])?["approvalId"] as? String)
        )
    }

    private func decideApprovalOnServer(
        baseURLString: String,
        ownerToken: String,
        botId: String,
        approvalId: String,
        action: String
    ) throws -> Int {
        let (status, _) = try sendJSONRequest(
            method: "POST",
            urlString: "\(baseURLString)/api/bots/\(botId)/approvals/\(approvalId)/\(action)",
            token: ownerToken,
            body: ["reason": "competing-screen"]
        )
        return status
    }

    private func fetchApprovalStatus(
        baseURLString: String,
        ownerToken: String,
        botId: String,
        approvalId: String
    ) throws -> String? {
        let (status, body) = try sendJSONRequest(
            method: "GET",
            urlString: "\(baseURLString)/api/bots/\(botId)/approvals",
            token: ownerToken
        )
        XCTAssertEqual(status, 200)
        let rows = (body["approvals"] as? [[String: Any]]) ?? (body["items"] as? [[String: Any]]) ?? []
        let match = rows.first { row in
            (row["approvalId"] as? String) == approvalId || (row["id"] as? String) == approvalId
        }
        return match?["status"] as? String
    }

    private func revokeAllDevicesOnServer(baseURLString: String, ownerToken: String) throws -> Int {
        let (status, _) = try sendJSONRequest(
            method: "DELETE",
            urlString: "\(baseURLString)/api/network/devices",
            token: ownerToken
        )
        return status
    }

    private func mintExchangedMobileToken(
        baseURLString: String,
        ownerToken: String,
        scope: String,
        deviceLabel: String
    ) throws -> String {
        let (pairStatus, pairBody) = try sendJSONRequest(
            method: "POST",
            urlString: "\(baseURLString)/api/network/mobile-pair",
            token: ownerToken,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200)
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let envId = try XCTUnwrap(pairBody["environmentId"] as? String)
        guard let url = URL(string: "\(baseURLString)/api/auth/pair/exchange") else {
            return ""
        }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: [
            "code": code,
            "deviceLabel": deviceLabel,
            "env": envId
        ])
        let sem = DispatchSemaphore(value: 0)
        final class Box: @unchecked Sendable {
            var status = 0
            var json: [String: Any] = [:]
        }
        let box = Box()
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            box.status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if let data, let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                box.json = parsed
            }
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + 10)
        XCTAssertEqual(box.status, 200)
        return try XCTUnwrap(box.json["sessionToken"] as? String)
    }

    private func countActiveNetworkDevices(baseURLString: String, ownerToken: String) throws -> Int {
        let (status, body) = try sendJSONRequest(
            method: "GET",
            urlString: "\(baseURLString)/api/network",
            token: ownerToken
        )
        XCTAssertEqual(status, 200)
        return ((body["devices"] as? [[String: Any]]) ?? []).count
    }

    private func countBotsOnServer(baseURLString: String, ownerToken: String) throws -> Int {
        let (status, body) = try sendJSONRequest(
            method: "GET",
            urlString: "\(baseURLString)/api/bots",
            token: ownerToken
        )
        XCTAssertEqual(status, 200)
        return ((body["bots"] as? [[String: Any]]) ?? []).count
    }

    @MainActor
    func testUsageCostMatchesRealServerAndSwitchesRangeAndProviderFilter() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let serverURLString = try XCTUnwrap(env["AFDESK_SERVER_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines)).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let ownerToken = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        let today = Date()
        let fromDate = calendar.date(byAdding: .day, value: -61, to: today) ?? today
        func dayString(_ date: Date) -> String {
            let c = calendar.dateComponents([.year, .month, .day], from: date)
            return String(format: "%04d-%02d-%02d", c.year ?? 1970, c.month ?? 1, c.day ?? 1)
        }
        let (reportStatus, reportBody) = try sendJSONRequest(
            method: "GET",
            urlString: "\(serverURLString)/api/usage/report?from=\(dayString(fromDate))&to=\(dayString(today))&tzOffsetMinutes=\(calendar.timeZone.secondsFromGMT(for: today) / 60)",
            token: ownerToken
        )
        XCTAssertEqual(reportStatus, 200)

        let uri = try mintPairUri(baseURLString: serverURLString, ownerToken: ownerToken, scope: "mobile:standard")
        let app = XCUIApplication()
        app.launchArguments += ["-AppleLanguages", "(ko)", "-AppleLocale", "ko_KR"]
        app.launch()
        app.open(try XCTUnwrap(URL(string: uri)))
        _ = completePairingFlow(app)

        let drawer = app.buttons["home-drawer-button"].firstMatch
        XCTAssertTrue(drawer.waitForExistence(timeout: 12))
        drawer.tap()
        let usageRow = app.descendants(matching: .any)["home-drawer-usage"].firstMatch
        XCTAssertTrue(usageRow.waitForExistence(timeout: 10))
        usageRow.tap()

        XCTAssertTrue(app.descendants(matching: .any)["nara-usage-sheet"].waitForExistence(timeout: 10))
        let costTab = app.buttons["nara-usage-tab-cost"].firstMatch
        XCTAssertTrue(costTab.waitForExistence(timeout: 8))
        costTab.tap()

        let days = (reportBody["days"] as? [String]) ?? []
        let todayStr = dayString(today)
        let weekday = calendar.component(.weekday, from: today)
        let mondayOffset = (weekday + 5) % 7
        let weekStartStr = dayString(calendar.date(byAdding: .day, value: -mondayOffset, to: today) ?? today)
        let monthComponents = calendar.dateComponents([.year, .month], from: today)
        let monthStartStr = String(format: "%04d-%02d-01", monthComponents.year ?? 1970, monthComponents.month ?? 1)

        func usdString(_ value: Double) -> String {
            let cents = (value * 100).rounded() / 100
            let whole = Int(cents)
            let fraction = Int(((cents - Double(whole)) * 100).rounded())
            var digits = String(whole)
            var grouped = ""
            while digits.count > 3 {
                grouped = "," + digits.suffix(3) + grouped
                digits = String(digits.dropLast(3))
            }
            return "$\(digits)\(grouped).\(String(format: "%02d", fraction))"
        }

        func expectedAccounts(from startStr: String, providerFilter: String?) -> [(known: Double, hasKnown: Bool, hasUnpriced: Bool)] {
            let sliceDays = Set(days.filter { $0 >= startStr && $0 <= todayStr })
            let isFullRange = days.isEmpty || sliceDays.count == days.count
            var grouped: [String: (known: Double, hasKnown: Bool, hasUnpriced: Bool)] = [:]
            func record(provider: String, accountId: String, totals: [String: Any]) {
                if let providerFilter, provider.lowercased() != providerFilter.lowercased() { return }
                let key = "\(provider.lowercased()):\(accountId)"
                var entry = grouped[key] ?? (0.0, false, false)
                let status = ((totals["costStatus"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let unpricedTurns = (totals["unpricedTurns"] as? Int) ?? 0
                let turns = (totals["turns"] as? Int) ?? 0
                let resolved = totals["resolvedCostUsd"] as? Double
                let rawCost = totals["costUsd"] as? Double
                let unpriced = status == "unknown" || status == "partial" || unpricedTurns > 0
                if let resolved, resolved.isFinite {
                    entry.known += resolved
                    entry.hasKnown = true
                    if unpriced { entry.hasUnpriced = true }
                } else if unpriced {
                    if let rawCost, rawCost.isFinite, (rawCost > 0 || (status != "unknown" && turns > unpricedTurns)) {
                        entry.known += rawCost
                        entry.hasKnown = true
                    }
                    entry.hasUnpriced = true
                } else if let rawCost, rawCost.isFinite, (turns > 0 || rawCost > 0) {
                    entry.known += rawCost
                    entry.hasKnown = true
                } else if turns > 0 {
                    entry.hasUnpriced = true
                }
                grouped[key] = entry
            }
            let daily = (reportBody["dailyByAccount"] as? [[String: Any]]) ?? []
            if !daily.isEmpty {
                for row in daily {
                    let date = (row["date"] as? String) ?? ""
                    if !days.isEmpty && !sliceDays.contains(date) { continue }
                    if let totals = row["totals"] as? [String: Any] {
                        record(provider: (row["provider"] as? String) ?? "", accountId: (row["accountId"] as? String) ?? "", totals: totals)
                    }
                }
            } else if isFullRange {
                let byAccount = (reportBody["byAccount"] as? [[String: Any]]) ?? []
                for row in byAccount {
                    if let totals = row["totals"] as? [String: Any] {
                        record(provider: (row["provider"] as? String) ?? "", accountId: (row["accountId"] as? String) ?? "", totals: totals)
                    }
                }
            }
            return Array(grouped.values)
        }

        func assertExpectedCost(startStr: String, providerFilter: String?) {
            let accounts = expectedAccounts(from: startStr, providerFilter: providerFilter)
            let card = app.descendants(matching: .any)["nara-usage-account-breakdown"].firstMatch
            if accounts.isEmpty {
                XCTAssertFalse(card.exists, "Expected no account breakdown card when server has no rows for range")
                XCTAssertTrue(app.descendants(matching: .any)["nara-usage-sheet"].exists)
                return
            }
            XCTAssertTrue(card.waitForExistence(timeout: 8))
            let anyKnown = accounts.contains(where: \.hasKnown)
            let anyUnpriced = accounts.contains(where: \.hasUnpriced)
            let sumKnown = accounts.reduce(0.0) { $0 + $1.known }
            let expectedHeadline = anyKnown && anyUnpriced
                ? "확인된 비용 \(usdString(sumKnown))"
                : (anyKnown ? usdString(sumKnown) : "가격을 몰라요")
            XCTAssertTrue(card.staticTexts[expectedHeadline].firstMatch.waitForExistence(timeout: 5), "Expected account headline '\(expectedHeadline)'")
            let expectedBody = anyKnown ? usdString(sumKnown) : "가격을 몰라요"
            let body = app.staticTexts.matching(
                NSPredicate(format: "identifier == %@ AND label == %@", "nara-usage-metric-total", expectedBody)
            ).firstMatch
            XCTAssertTrue(body.waitForExistence(timeout: 5), "Expected body headline '\(expectedBody)'")
        }

        for (rangeId, startStr) in [("day", todayStr), ("week", weekStartStr), ("month", monthStartStr)] {
            let rangeBtn = app.buttons["nara-usage-range-\(rangeId)"].firstMatch
            XCTAssertTrue(rangeBtn.waitForExistence(timeout: 8))
            rangeBtn.tap()
            assertExpectedCost(startStr: startStr, providerFilter: nil)
        }

        let series = reportBody["series"] as? [String: Any]
        let providers = (series?["provider"] as? [[String: Any]]) ?? []
        if let firstProvider = providers.first?["key"] as? String, !firstProvider.isEmpty {
            let filterToggle = app.buttons["nara-usage-filter-toggle"].firstMatch
            XCTAssertTrue(filterToggle.waitForExistence(timeout: 5))
            filterToggle.tap()
            XCTAssertTrue(app.descendants(matching: .any)["nara-usage-filter-chips"].waitForExistence(timeout: 5))
            let providerChip = app.buttons["nara-usage-filter-provider-\(firstProvider.lowercased())"].firstMatch
            XCTAssertTrue(providerChip.waitForExistence(timeout: 5))
            providerChip.tap()
            assertExpectedCost(startStr: monthStartStr, providerFilter: firstProvider)
            let allChip = app.buttons["nara-usage-filter-provider-all"].firstMatch
            XCTAssertTrue(allChip.waitForExistence(timeout: 5))
            allChip.tap()
            assertExpectedCost(startStr: monthStartStr, providerFilter: nil)
        }
    }

    @MainActor
    func testSessionHtmlResultPreviewRawExpandAndRevocation() throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        let serverURLString = try XCTUnwrap(env["AFDESK_SERVER_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines)).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let ownerToken = try XCTUnwrap(env["AFDESK_OWNER_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines))
        let targetSessionId = try resolveHtmlArtifactSessionId(
            baseURLString: serverURLString,
            ownerToken: ownerToken,
            explicitSessionId: env["AFDESK_HTML_SESSION_ID"]
        )

        let uri = try mintPairUri(baseURLString: serverURLString, ownerToken: ownerToken, scope: "mobile:standard")
        let app = XCUIApplication()
        app.launchArguments += ["-AppleLanguages", "(ko)", "-AppleLocale", "ko_KR"]
        app.launch()
        app.open(try XCTUnwrap(URL(string: uri)))
        _ = completePairingFlow(app)

        let sessionButton = app.buttons["home-drawer-project-session-\(targetSessionId)"].firstMatch
        if !sessionButton.waitForExistence(timeout: 3) {
            let drawer = app.buttons["home-drawer-button"].firstMatch
            XCTAssertTrue(drawer.waitForExistence(timeout: 12))
            drawer.tap()
        }
        XCTAssertTrue(waitForScrollableElement(sessionButton, in: app, timeout: 12))
        sessionButton.tap()

        let card = app.descendants(matching: .any)["html-result-card"].firstMatch
        XCTAssertTrue(waitForScrollableElement(card, in: app, timeout: 15))
        let windowFrame = app.windows.firstMatch.frame
        XCTAssertGreaterThan(card.frame.height, 44)
        XCTAssertLessThanOrEqual(card.frame.maxX, windowFrame.maxX + 1.5)

        let previewButton = app.buttons["html-result-mode-preview"].firstMatch
        let rawButton = app.buttons["html-result-mode-raw"].firstMatch
        let expandButton = app.buttons["html-result-expand-button"].firstMatch
        XCTAssertTrue(previewButton.waitForExistence(timeout: 8))
        XCTAssertTrue(rawButton.waitForExistence(timeout: 8))
        XCTAssertTrue(expandButton.waitForExistence(timeout: 8))
        for control in [previewButton, rawButton, expandButton] {
            XCTAssertGreaterThanOrEqual(control.frame.height, 44)
            XCTAssertGreaterThanOrEqual(control.frame.width, 44)
            XCTAssertLessThanOrEqual(control.frame.maxX, windowFrame.maxX + 1.5)
        }

        let inlinePreview = app.descendants(matching: .any)["html-result-preview"].firstMatch
        XCTAssertTrue(inlinePreview.waitForExistence(timeout: 8))
        XCTAssertGreaterThan(inlinePreview.frame.height, 20)

        rawButton.tap()
        let inlineRaw = app.descendants(matching: .any)["html-result-raw"].firstMatch
        XCTAssertTrue(inlineRaw.waitForExistence(timeout: 8))
        XCTAssertGreaterThan(inlineRaw.frame.height, 20)

        previewButton.tap()
        XCTAssertTrue(inlinePreview.waitForExistence(timeout: 8))

        expandButton.tap()
        let expandedCard = app.descendants(matching: .any)["html-result-card-expanded"].firstMatch
        XCTAssertTrue(expandedCard.waitForExistence(timeout: 10))
        XCTAssertLessThanOrEqual(expandedCard.frame.maxX, windowFrame.maxX + 1.5)
        let expandedPreview = app.descendants(matching: .any)["html-result-preview-expanded"].firstMatch
        XCTAssertTrue(expandedPreview.waitForExistence(timeout: 8))
        XCTAssertGreaterThan(expandedPreview.frame.height, 20)

        let expandedRawButton = app.buttons["html-result-expanded-raw"].firstMatch
        XCTAssertTrue(expandedRawButton.waitForExistence(timeout: 8))
        expandedRawButton.tap()
        let expandedRaw = app.descendants(matching: .any)["html-result-raw-expanded"].firstMatch
        XCTAssertTrue(expandedRaw.waitForExistence(timeout: 8))
        XCTAssertGreaterThan(expandedRaw.frame.height, 20)

        let closeButton = app.buttons["html-result-expanded-close"].firstMatch
        XCTAssertTrue(closeButton.waitForExistence(timeout: 8))
        closeButton.tap()
        XCTAssertTrue(expandedCard.waitForNonExistence(timeout: 8))
        XCTAssertTrue(card.waitForExistence(timeout: 8))

        expandButton.tap()
        XCTAssertTrue(expandedCard.waitForExistence(timeout: 8))
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 8) || app.state != .runningForeground)
        let revokeStatus = try revokeAllDevicesOnServer(baseURLString: serverURLString, ownerToken: ownerToken)
        XCTAssertEqual(revokeStatus, 200)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(expandedCard.waitForNonExistence(timeout: 10))
        XCTAssertTrue(card.waitForNonExistence(timeout: 10))
    }

    private func resolveHtmlArtifactSessionId(
        baseURLString: String,
        ownerToken: String,
        explicitSessionId: String?
    ) throws -> String {
        if let explicit = explicitSessionId?.trimmingCharacters(in: .whitespacesAndNewlines), !explicit.isEmpty {
            return explicit
        }
        guard let url = URL(string: "\(baseURLString)/api/sessions") else {
            XCTFail("Invalid server URL")
            return ""
        }
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("Bearer \(ownerToken)", forHTTPHeaderField: "Authorization")
        let sem = DispatchSemaphore(value: 0)
        final class SessionsBox: @unchecked Sendable {
            var status = 0
            var rows: [[String: Any]] = []
        }
        let box = SessionsBox()
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            box.status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if let data, let parsed = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] {
                box.rows = parsed
            }
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + 10)
        XCTAssertEqual(box.status, 200)
        for row in box.rows {
            guard let sid = row["id"] as? String, !sid.isEmpty,
                  var components = URLComponents(string: "\(baseURLString)/api/artifacts") else {
                continue
            }
            components.queryItems = [
                URLQueryItem(name: "sessionId", value: sid),
                URLQueryItem(name: "origin", value: "turn")
            ]
            guard let artURL = components.url else { continue }
            var artReq = URLRequest(url: artURL)
            artReq.httpMethod = "GET"
            artReq.setValue("Bearer \(ownerToken)", forHTTPHeaderField: "Authorization")
            let artSem = DispatchSemaphore(value: 0)
            final class ArtifactsBox: @unchecked Sendable {
                var rows: [[String: Any]] = []
            }
            let artBox = ArtifactsBox()
            URLSession.shared.dataTask(with: artReq) { data, _, _ in
                if let data, let parsed = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] {
                    artBox.rows = parsed
                }
                artSem.signal()
            }.resume()
            _ = artSem.wait(timeout: .now() + 10)
            let hasHtml = artBox.rows.contains { art in
                let id = (art["id"] as? String) ?? ""
                let kind = (art["kind"] as? String) ?? ""
                let mediaType = ((art["mediaType"] as? String) ?? "").lowercased()
                let threadId = ((art["threadId"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                let itemId = ((art["itemId"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                return id.hasPrefix("tres-") && kind == "file" && mediaType.hasPrefix("text/html") && !threadId.isEmpty && !itemId.isEmpty
            }
            if hasHtml {
                return sid
            }
        }
        return try XCTUnwrap(nil as String?, "AFDESK_HTML_SESSION_ID 또는 서버 귀속 HTML 결과물이 있는 세션이 필요합니다.")
    }
}
