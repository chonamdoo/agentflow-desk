import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class NaraShellAndPartsTests: XCTestCase {
    func testAllTwentyOneNaraPartsAndDrawerWidthLimitAreRegistered() {
        XCTAssertEqual(NaraPartKind.allCases.count, 21)
        XCTAssertEqual(
            Set(NaraPartKind.allCases.map(\.rawValue)),
            Set([
                "shell", "head", "dock", "sheet", "msg", "input", "ask",
                "run", "flow", "out", "note", "row", "view", "sift",
                "sent", "hist", "num", "cal", "pick", "form", "stop"
            ])
        )
        XCTAssertLessThanOrEqual(AgentFlowLayout.drawerMaxWidth, 304)
        XCTAssertGreaterThanOrEqual(AgentFlowComponentSize.controlMd, 44)
        XCTAssertEqual(NaraShellDepth.maxPhoneDepth, 3)
        XCTAssertTrue(NaraShellDepth.isAllowed(3))
        XCTAssertFalse(NaraShellDepth.isAllowed(4))
    }

    @MainActor
    func testSheetCoordinatorRejectsNestedSheetsAndAllowsSingleLevelAlert() {
        let coordinator = NaraSheetCoordinator()
        XCTAssertTrue(coordinator.presentSheet(id: "picker"))
        XCTAssertFalse(coordinator.presentSheet(id: "nested"))
        XCTAssertEqual(coordinator.rejectedNestedSheetCount, 1)
        XCTAssertEqual(coordinator.activeSheetId, "picker")

        let alert = NaraAlertModel(
            id: "confirm-stop",
            title: NaraCopy.stopAllConfirmTitle,
            message: NaraCopy.stopAllConfirmDetail,
            primaryLabel: NaraCopy.stopAllAction,
            secondaryLabel: NaraCopy.cancelFallback,
            isDestructive: true
        )
        XCTAssertEqual(alert.buttonCount, 2)
        XCTAssertTrue(coordinator.presentAlert(alert))
        XCTAssertFalse(coordinator.presentAlert(alert))

        coordinator.dismissSheet(id: "picker")
        XCTAssertNil(coordinator.activeSheetId)
        XCTAssertNil(coordinator.activeAlert)

        coordinator.pushOverlay(id: "diff")
        coordinator.pushOverlay(id: "side-chat")
        XCTAssertEqual(coordinator.topOverlayId, "side-chat")
        coordinator.popOverlay(id: "side-chat")
        XCTAssertEqual(coordinator.topOverlayId, "diff")
    }

    func testPhoneLockMatchesActionKindsAndNeverDependsOnProviderNames() {
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "acct1", actionLabel: "API 키"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "pair", actionLabel: "임의 동작"))
        XCTAssertFalse(NaraPhoneLock.isLocked(screen: "chat", actionLabel: "보내기"))
        XCTAssertFalse(NaraPhoneLock.isLocked(screen: "chat", actionLabel: "unknown-provider-xyz"))
    }

    @MainActor
    func testPhoneTabsExposeConversationConfirmationsProjectsWithStableIds() {
        XCTAssertEqual(AgentFlowTabBar.items, [.home, .confirmations, .projects])
        XCTAssertEqual(AgentFlowTabBar.items.map(\.rawValue), ["home", "confirmations", "projects"])
        XCTAssertEqual(AgentFlowTabBar.items.map(\.title), ["대화", "확인", "프로젝트"])
    }

    @MainActor
    func testStartupRestoresLastProjectSessionWithFallbackPerHost() {
        let suiteName = "nara.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let p1Active = ProjectSessionSummary(id: "s1", projectId: "p1", title: "첫 대화", status: "idle")
        let p1Second = ProjectSessionSummary(id: "s2", projectId: "p1", title: "둘째 대화", status: "done")
        let p1Archived = ProjectSessionSummary(id: "s3", projectId: "p1", title: "보관됨", status: "archived")
        let p2Latest = ProjectSessionSummary(id: "s4", projectId: "p2", title: "다른 프로젝트", status: "idle")
        let projects = [
            ProjectSummary(id: "p1", name: "Alpha", path: "/a", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [p1Active, p1Second, p1Archived]),
            ProjectSummary(id: "p2", name: "Beta", path: "/b", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [p2Latest])
        ]

        let router = AppRouter(lastSessionDefaults: defaults)
        router.recordLastProjectSession(hostId: "host-a", projectId: "p2", sessionId: "s4")
        router.recordLastProjectSession(hostId: "host-b", projectId: "p1", sessionId: "s3")

        XCTAssertEqual(
            router.resolveStartupSession(hostId: "host-a", projects: projects),
            .projectSession(projectId: "p2", sessionId: "s4", projectName: "Beta", initialTitle: "다른 프로젝트")
        )
        XCTAssertEqual(
            router.resolveStartupSession(hostId: "host-b", projects: projects),
            .projectSession(projectId: "p1", sessionId: "s1", projectName: "Alpha", initialTitle: "첫 대화")
        )
        XCTAssertEqual(
            router.resolveStartupSession(hostId: "host-c", projects: projects),
            .projectSession(projectId: "p1", sessionId: "s1", projectName: "Alpha", initialTitle: "첫 대화")
        )
        XCTAssertNil(router.resolveStartupSession(hostId: "host-a", projects: []))

        XCTAssertTrue(router.openLastProjectSessionIfNeeded(hostId: "host-a", projects: projects))
        XCTAssertFalse(router.openLastProjectSessionIfNeeded(hostId: "host-a", projects: projects))
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
    }

    func testComposerStopAndSendIntegrationSwitchesOnDraftAndAttachments() {
        XCTAssertTrue(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "   ",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "추가 지시",
                attachments: [],
                hasStopHandler: true
            )
        )
        let attachment = ChatAttachmentDraft(
            id: "a1",
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: "YQ==",
            sizeBytes: 1
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "",
                attachments: [attachment],
                hasStopHandler: true
            )
        )
        XCTAssertTrue(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                text: "",
                attachments: []
            )
        )
    }

    @MainActor
    func testConnectionExpiredCopyAndNaraNumNeverFabricateZero() {
        XCTAssertEqual(
            NaraCopy.connectionExpired,
            "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요."
        )
        XCTAssertEqual(NaraNum.displayText(value: nil, failed: false), NaraCopy.noValue)
        XCTAssertEqual(NaraNum.displayText(value: nil, failed: true), NaraCopy.loadFailed)
        XCTAssertEqual(NaraNum.displayText(value: "42", failed: false), "42")
    }

    @MainActor
    func testNaraPartsRenderWithoutClippingAtPhoneWidths375And430() throws {
        for width in [CGFloat(375), CGFloat(430)] {
            for scheme in [ColorScheme.light, .dark] {
                let sample = VStack(spacing: AgentFlowSpace.u2) {
                    NaraHead(title: "긴 프로젝트 이름과 상태 표시 테스트", actions: [])
                    NaraNote(
                        message: NaraCopy.connectionExpired,
                        tone: .failed,
                        actionTitle: NaraCopy.reconnect,
                        onAction: {}
                    )
                    NaraRow(title: "대화 항목", subtitle: "방금", state: .selected, badgeCount: 3) {
                        Image(systemName: "bubble.left")
                    }
                    NaraFlow(steps: [
                        NaraFlowStep(id: "1", title: "설계", owner: "봇", state: .done),
                        NaraFlowStep(id: "2", title: "확인", owner: "나", state: .waitingForHuman)
                    ])
                    NaraNum(label: "사용량", value: nil, failed: true)
                    NaraStop(scope: .all(label: NaraCopy.stopAllAction), onStop: {})
                }
                .frame(width: width)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: sample)
                renderer.scale = 1
                let image = try XCTUnwrap(renderer.cgImage)
                XCTAssertEqual(image.width, Int(width))
                XCTAssertGreaterThanOrEqual(image.height, Int(AgentFlowComponentSize.controlMd * 6))
            }
        }
    }
}
