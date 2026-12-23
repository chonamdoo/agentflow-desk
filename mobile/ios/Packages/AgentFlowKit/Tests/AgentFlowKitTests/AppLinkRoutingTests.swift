@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

@MainActor
final class AppLinkRoutingTests: XCTestCase {
    private let session = ProjectSessionSummary(id: "s1", projectId: "p1", title: "배포 대화", status: "idle")
    private var projects: [ProjectSummary] {
        [ProjectSummary(id: "p1", name: "앱", path: "/app", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [session])]
    }
    private let bot = BotSummary(
        id: "b1", slug: "helper", displayName: "도우미", role: "비서", state: .idle, cardState: .idle,
        autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0, activeRunId: "run-1"
    )

    private func connected(_ id: String = "https://desk.tail.ts.net", environmentId: String = "env-1") throws -> ConnectionState {
        ConnectionState(
            profiles: [RemoteHostProfile(id: id, label: "Desk", baseURL: try XCTUnwrap(URL(string: id)), environmentId: environmentId)],
            activeProfileId: id
        )
    }

    private func open(_ link: String, on router: AppRouter, connection: ConnectionState? = nil) throws {
        router.handleDeepLink(try XCTUnwrap(URL(string: link)))
        router.openPendingAppLink(connection: try connection ?? connected(), bots: [bot], projects: projects)
    }

    func testAppLinksOpenTheirOwnScreen() throws {
        let expected: [(String, AppRoute)] = [
            ("agentflow://approval?approvalId=apr-1", .approval(approvalId: "apr-1")),
            ("agentflow://approval?cardId=apr:apr-2", .approval(approvalId: "apr-2")),
            ("agentflow://bot?botId=b1", .botThread(botId: "b1", botName: "도우미", runId: "run-1")),
            ("agentflow://bot?botId=b9", .botThread(botId: "b9", botName: "봇 대화", runId: nil)),
            ("agentflow://session?sessionId=s1&projectName=x", .projectSession(projectId: "p1", sessionId: "s1", projectName: "앱", initialTitle: "배포 대화")),
            ("agentflow://session?sessionId=s9&projectName=my+app", .projectSession(projectId: "", sessionId: "s9", projectName: "my app", initialTitle: "대화")),
            ("agentflow://room?roomId=r1", .roomDetail(roomId: "r1", roomName: "그룹 대화")),
            ("agentflow://notifications", .notifications)
        ]
        for (link, route) in expected {
            let router = AppRouter()
            try open(link, on: router)
            XCTAssertEqual(router.homePath, [route], link)
            XCTAssertFalse(router.isPairingPresented, link)
            XCTAssertNil(router.linkNotice, link)
            try open(link, on: router)
            XCTAssertEqual(router.homePath, [route], "같은 화면을 두 번 쌓지 않는다: \(link)")
        }
    }

    func testBrokenLinksShowANoticeAndNeverOpenPairing() throws {
        for link in [
            "agentflow://approval",
            "agentflow://approval?cardId=run:1",
            "agentflow://bot?botId=..%2Fsecret",
            "agentflow://session?sessionId=a%2Fb",
            "agentflow://session?sessionId=%20",
            "agentflow://room?roomId=\(String(repeating: "r", count: 257))",
            "agentflow://bot?botId=b1&hostId=",
            "agentflow://unknown?id=1"
        ] {
            let router = AppRouter()
            try open(link, on: router)
            XCTAssertEqual(router.homePath, [], link)
            XCTAssertNotNil(router.linkNotice, link)
            XCTAssertFalse(router.isPairingPresented, link)
        }
        let router = AppRouter()
        try open("agentflow://pair?host=https://desk.tail.ts.net&code=abc", on: router)
        XCTAssertTrue(router.isPairingPresented)
        XCTAssertNil(router.linkNotice)
        XCTAssertEqual(router.homePath, [])
    }

    func testLinkForAnotherComputerIsRefusedAndMatchingOneOpens() throws {
        for expected in ["environmentId=env-2", "hostId=https%3A%2F%2Fother.tail.ts.net"] {
            let refused = AppRouter()
            try open("agentflow://bot?botId=b1&\(expected)", on: refused)
            XCTAssertEqual(refused.homePath, [], expected)
            XCTAssertNotNil(refused.linkNotice, expected)
            XCTAssertNil(refused.pendingAppLink, expected)
        }
        for expected in ["environmentId=env-1", "hostId=https%3A%2F%2Fdesk.tail.ts.net"] {
            let allowed = AppRouter()
            try open("agentflow://bot?botId=b1&\(expected)", on: allowed)
            XCTAssertEqual(allowed.homePath.count, 1, expected)
        }

        let profile = try XCTUnwrap(connected().activeProfile)
        XCTAssertFalse(AppLink(target: .notifications, deviceId: "d1").isAddressed(to: profile, deviceId: "d2"))
        XCTAssertFalse(AppLink(target: .notifications, deviceId: "d1").isAddressed(to: profile, deviceId: nil))
        XCTAssertTrue(AppLink(target: .notifications, hostId: profile.id, deviceId: "d1").isAddressed(to: profile, deviceId: "d1"))
    }

    func testLinkForADeviceWaitsForTheDeviceListAndIsRefusedWhenItCannotBeChecked() throws {
        let link = "agentflow://approval?approvalId=apr-1&deviceId=d1"
        func device(_ id: String, isCurrent: Bool = true) -> PairedDevice {
            PairedDevice(id: id, label: id, lastSeenAt: nil, isCurrent: isCurrent, scope: "mobile:standard", biometricKeyRegistered: nil)
        }
        func checked(_ devices: [PairedDevice], error: String? = nil, requiresRepair: Bool = false) throws -> ConnectionState {
            var state = try connected()
            state.devices = devices
            state.serverPush = error == nil && !requiresRepair ? ServerPushStatus(apns: false, fcm: false) : nil
            state.devicesError = error
            state.requiresRepair = requiresRepair
            return state
        }
        for (state, opens) in [
            (try checked([device("d1")]), true),
            (try checked([device("d2")]), false),
            (try checked([device("d1", isCurrent: false)]), false),
            (try checked([]), false),
            (try checked([], error: "네트워크 오류"), false),
            (try checked([], requiresRepair: true), false)
        ] {
            let router = AppRouter()
            try open(link, on: router)
            XCTAssertNotNil(router.pendingAppLink)
            XCTAssertNil(router.linkNotice)
            XCTAssertEqual(router.homePath, [])
            router.openPendingAppLink(connection: state, bots: [], projects: [])
            XCTAssertNil(router.pendingAppLink)
            XCTAssertEqual(router.homePath, opens ? [.approval(approvalId: "apr-1")] : [])
            XCTAssertEqual(router.linkNotice == nil, opens)
        }
        let otherComputer = AppRouter()
        try open("\(link)&environmentId=env-2", on: otherComputer)
        XCTAssertNil(otherComputer.pendingAppLink)
        XCTAssertNotNil(otherComputer.linkNotice)
    }

    func testLinkWaitsUntilAComputerIsConnected() throws {
        let router = AppRouter()
        try open("agentflow://approval?approvalId=apr-1", on: router, connection: ConnectionState())
        XCTAssertEqual(router.homePath, [])
        XCTAssertNotNil(router.pendingAppLink)
        router.openPendingAppLink(connection: try connected(), bots: [], projects: [])
        XCTAssertEqual(router.homePath, [.approval(approvalId: "apr-1")])
        XCTAssertNil(router.pendingAppLink)
    }

    func testApprovalNotificationTapOpensThatApprovalEvenOnColdStart() throws {
        let inbox = NotificationTapInbox()
        let push = try XCTUnwrap(NotificationTap.parse(identifier: "server-push", userInfo: ["cardId": "apr:apr-7"]))
        inbox.receive(push)

        let router = AppRouter()
        inbox.attach { router.handleNotificationTap($0) }
        router.openPendingAppLink(connection: try connected(), bots: [], projects: [])
        XCTAssertEqual(router.homePath, [.approval(approvalId: "apr-7")])

        let local = try XCTUnwrap(
            NotificationTap.parse(identifier: AppLink.localApprovalIdentifier("apr-8"), userInfo: [:])
        )
        inbox.receive(local)
        router.openPendingAppLink(connection: try connected(), bots: [], projects: [])
        XCTAssertEqual(router.homePath.last, .approval(approvalId: "apr-8"))

        var replayed = 0
        inbox.attach { _ in replayed += 1 }
        XCTAssertEqual(replayed, 0)

        for (identifier, info) in [("mobile-push-self-test", [:]), ("approval-", [:]), ("x", ["cardId": "run:1"]), ("x", ["cardId": "apr:../a"])] as [(String, [String: String])] {
            XCTAssertNil(NotificationTap.parse(identifier: identifier, userInfo: info), identifier)
        }
    }

    func testNotificationInboxRowsOpenTheirSessionOrApproval() throws {
        func row(kind: String, id: String, sessionId: String?) throws -> NotificationItem {
            var object: [String: Any] = ["id": id, "kind": kind, "status": "open", "title": "알림", "projectId": "p1"]
            object["sessionId"] = sessionId
            let data = try JSONSerialization.data(withJSONObject: object)
            return SurfaceMapper.notification(try JSONDecoder().decode(InboxItemDTO.self, from: data))
        }
        let expected: [(NotificationItem, AppRoute)] = [
            (try row(kind: "approval", id: "apr-1", sessionId: "s1"), .approval(approvalId: "apr-1")),
            (try row(kind: "question", id: "n1", sessionId: "s1"), .projectSession(projectId: "p1", sessionId: "s1", projectName: "앱", initialTitle: "배포 대화")),
            (try row(kind: "run_failed", id: "n2", sessionId: "s2"), .projectSession(projectId: "p1", sessionId: "s2", projectName: "앱", initialTitle: "알림")),
            (try row(kind: "question", id: "n3", sessionId: "run-1"), .botThread(botId: "b1", botName: "도우미", runId: "run-1"))
        ]
        for (item, route) in expected {
            let router = AppRouter()
            router.push(.notifications)
            router.openNotification(item, bots: [bot], projects: projects)
            XCTAssertEqual(router.homePath, [.notifications, route])
        }
        let router = AppRouter()
        router.openNotification(try row(kind: "info", id: "n4", sessionId: ""), bots: [bot], projects: projects)
        XCTAssertEqual(router.homePath, [])
        XCTAssertEqual(router.selectedTab, .confirmations)
    }

    func testChangingComputersClosesScreensOfThePreviousOneButKeepsSettings() {
        let router = AppRouter()
        router.projectDetailId = "p1"
        router.homePath = [.botThread(botId: "b1", botName: "도우미", runId: nil), .deviceSettings]
        router.confirmationsPath = [.approval(approvalId: "apr-1")]
        router.projectsPath = [.projectSession(projectId: "", sessionId: "s9", projectName: "", initialTitle: "")]
        router.botsPath = [.roomDetail(roomId: "r1", roomName: "회의")]
        router.leavePreviousComputer()
        XCTAssertEqual(router.homePath, [.deviceSettings])
        XCTAssertEqual(router.confirmationsPath, [])
        XCTAssertEqual(router.projectsPath, [])
        XCTAssertEqual(router.botsPath, [])
        XCTAssertNil(router.projectDetailId)
    }

    func testSessionOpenedFromALinkWithoutAKnownProjectSurvivesProjectReload() throws {
        let router = AppRouter()
        try open("agentflow://session?sessionId=s9", on: router)
        router.push(.projectSession(projectId: "gone", sessionId: "s2", projectName: "", initialTitle: ""))
        router.reconcileProjects(["p1"])
        XCTAssertEqual(
            router.homePath,
            [.projectSession(projectId: "", sessionId: "s9", projectName: "", initialTitle: "대화")]
        )
    }
}
