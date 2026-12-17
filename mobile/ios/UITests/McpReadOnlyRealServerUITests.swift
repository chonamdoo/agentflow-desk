import XCTest

final class McpReadOnlyRealServerUITests: XCTestCase {
    @MainActor
    func testBotThreadMcpSectionIsReadOnly() throws {
        let app = XCUIApplication()
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15), "AgentFlow app must be in foreground")

        if let rawUri = ProcessInfo.processInfo.environment["AFDESK_PAIR_URI"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !rawUri.isEmpty,
           let url = URL(string: rawUri)
        {
            app.open(url)
        }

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
            "Allow",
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
        XCTAssertTrue(botsTab.waitForExistence(timeout: 15), "봇 tab must be visible after pairing")
        botsTab.tap()

        let botPredicate = NSPredicate(format: "label CONTAINS 'MCP Verify Bot'")
        let botRow = app.buttons.matching(botPredicate).firstMatch
        if botRow.waitForExistence(timeout: 10) {
            botRow.tap()
        } else {
            let botText = app.staticTexts["MCP Verify Bot"].firstMatch
            XCTAssertTrue(botText.waitForExistence(timeout: 10), "MCP Verify Bot row must exist")
            botText.tap()
        }

        let noticeText = "MCP 연결은 데스크톱에서 바꿀 수 있습니다."
        let attachedRow = app.otherElements["mcp-row-mcp-attached"]
        let unattachedRow = app.otherElements["mcp-row-mcp-unattached"]
        for _ in 0..<8 {
            if app.staticTexts[noticeText].exists
                && attachedRow.exists
                && unattachedRow.exists
            {
                break
            }
            app.swipeUp()
            Thread.sleep(forTimeInterval: 0.7)
        }

        XCTAssertEqual(app.switches.count, 0, "Expected 0 switches on BotThread MCP screen")
        XCTAssertTrue(app.staticTexts["연결된 MCP 도구"].exists, "Missing '연결된 MCP 도구'")
        XCTAssertTrue(attachedRow.waitForExistence(timeout: 5), "Missing Attached MCP row container")
        XCTAssertTrue(attachedRow.staticTexts["Attached MCP"].exists, "Missing 'Attached MCP' in attached row")
        XCTAssertTrue(attachedRow.staticTexts["stdio · 미점검"].exists, "Missing 'stdio · 미점검' in attached row")
        XCTAssertTrue(attachedRow.staticTexts["연결됨"].exists, "Missing '연결됨' in attached row")
        XCTAssertFalse(attachedRow.staticTexts["연결 안 됨"].exists, "Attached MCP row must not show '연결 안 됨'")
        XCTAssertTrue(unattachedRow.waitForExistence(timeout: 5), "Missing Unattached MCP row container")
        XCTAssertTrue(unattachedRow.staticTexts["Unattached MCP"].exists, "Missing 'Unattached MCP' in unattached row")
        XCTAssertTrue(unattachedRow.staticTexts["stdio · 비활성"].exists, "Missing 'stdio · 비활성' in unattached row")
        XCTAssertTrue(unattachedRow.staticTexts["연결 안 됨"].exists, "Missing '연결 안 됨' in unattached row")
        XCTAssertFalse(unattachedRow.staticTexts["연결됨"].exists, "Unattached MCP row must not show '연결됨'")
        XCTAssertTrue(app.staticTexts[noticeText].exists, "Missing desktop read-only notice")
    }
}
