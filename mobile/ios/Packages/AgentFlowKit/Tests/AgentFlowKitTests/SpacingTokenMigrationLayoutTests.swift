import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class SpacingTokenMigrationLayoutTests: XCTestCase {
    func testAgentFlowSpaceThirteenStepScaleValuesAndTouchTargetSeparation() {
        XCTAssertEqual(AgentFlowSpace.u0_5, 2)
        XCTAssertEqual(AgentFlowSpace.u1, 4)
        XCTAssertEqual(AgentFlowSpace.u1_5, 6)
        XCTAssertEqual(AgentFlowSpace.u2, 8)
        XCTAssertEqual(AgentFlowSpace.u2_5, 10)
        XCTAssertEqual(AgentFlowSpace.u3, 12)
        XCTAssertEqual(AgentFlowSpace.u3_5, 14)
        XCTAssertEqual(AgentFlowSpace.u4, 16)
        XCTAssertEqual(AgentFlowSpace.u5, 20)
        XCTAssertEqual(AgentFlowSpace.u6, 24)
        XCTAssertEqual(AgentFlowSpace.u7, 32)
        XCTAssertEqual(AgentFlowSpace.u8, 48)
        XCTAssertEqual(AgentFlowSpace.u9, 72)

        let scale: [CGFloat] = [
            AgentFlowSpace.u0_5,
            AgentFlowSpace.u1,
            AgentFlowSpace.u1_5,
            AgentFlowSpace.u2,
            AgentFlowSpace.u2_5,
            AgentFlowSpace.u3,
            AgentFlowSpace.u3_5,
            AgentFlowSpace.u4,
            AgentFlowSpace.u5,
            AgentFlowSpace.u6,
            AgentFlowSpace.u7,
            AgentFlowSpace.u8,
            AgentFlowSpace.u9
        ]
        XCTAssertEqual(scale, [2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32, 48, 72])
        XCTAssertEqual(GenUiFrameView.minimumTouchTargetHeight, 44)
        XCTAssertEqual(AgentFlowLayout.controlMinHeight, 48)
        XCTAssertEqual(AgentFlowLayout.tabBarBottomPadding, 12)
    }

    #if os(macOS)
    @MainActor
    private func measureHostedSize<Content: View>(
        _ view: Content,
        width: CGFloat,
        colorScheme: ColorScheme
    ) -> CGSize {
        let wrapped = view
            .frame(width: width)
            .fixedSize(horizontal: false, vertical: true)
            .environment(\.colorScheme, colorScheme)
        let hostingView = NSHostingView(rootView: wrapped)
        hostingView.frame = CGRect(origin: .zero, size: CGSize(width: width, height: 4000))
        hostingView.layoutSubtreeIfNeeded()
        let controller = NSHostingController(rootView: wrapped)
        let fitted = controller.sizeThatFits(in: CGSize(width: width, height: CGFloat.greatestFiniteMagnitude))
        XCTAssertEqual(hostingView.fittingSize.width, fitted.width, accuracy: 0.5)
        XCTAssertEqual(hostingView.fittingSize.height, fitted.height, accuracy: 0.5)
        return fitted
    }

    @MainActor
    private func makeGenUiFormBlock() -> GenUiBlock {
        GenUiBlock(
            id: "gen-form-1",
            rawKind: GenUiAllowedKind.form.rawValue,
            agentName: "Research Bot",
            title: "가게 정보",
            submitLabel: "보내기",
            fields: [
                GenUiField(id: "name", label: "상호", value: "써니 베이커리", placeholder: "상호 입력", isRequired: true),
                GenUiField(id: "city", label: "지역", value: "서울", placeholder: "지역 입력", isRequired: false)
            ],
            plainTextFallback: "가게 정보 입력"
        )
    }

    @MainActor
    private func makeGenUiChoiceBlock() -> GenUiBlock {
        GenUiBlock(
            id: "gen-choice-1",
            rawKind: GenUiAllowedKind.choiceList.rawValue,
            agentName: "Planner Bot",
            title: "배포 전략 선택",
            submitLabel: "선택",
            options: [
                GenUiOption(id: "opt-a", title: "단계적 배포", subtitle: "카나리 10% 후 전체 적용", selected: true),
                GenUiOption(id: "opt-b", title: "즉시 배포", subtitle: "검증 완료 후 바로 전환", selected: false)
            ],
            plainTextFallback: "배포 전략 선택"
        )
    }

    @MainActor
    private func makeWorkingDoneModel() -> WorkingCardModel {
        WorkingCardModel(
            id: "work-done-1",
            botName: "Content Studio",
            stage: .done,
            state: .done,
            elapsedSeconds: 4.2,
            steps: [
                WorkingStep(id: "s1", kind: .thinking, label: "계획 정리", status: .done),
                WorkingStep(id: "s2", kind: .command, label: "테스트 실행", detail: "swift test", status: .done)
            ],
            note: WorkingNote.lateSilence(seconds: 20),
            details: WorkingDetailPayload(
                fullCommand: "swift test --package-path mobile/ios/Packages/AgentFlowKit",
                readFiles: [
                    WorkingReadFile(path: "Sources/AgentFlowDesignSystem/GenUiFrameView.swift", lineCount: 416),
                    WorkingReadFile(path: "Sources/AgentFlowDesignSystem/WorkingCardView.swift", lineCount: 1084)
                ],
                timeBreakdown: WorkingTimeBreakdown(thinkingSeconds: 1.1, commandSeconds: 1.5, writingSeconds: 1.6)
            )
        )
    }

    @MainActor
    private func makeWorkingRoomStack() -> WorkingRoomStackView {
        WorkingRoomStackView(
            roomName: "릴리스 점검 그룹",
            entries: [
                WorkingCardModel(
                    id: "e1",
                    botName: "Coder Bridge",
                    stage: .usingTools,
                    state: .running,
                    elapsedSeconds: 12,
                    steps: [WorkingStep(id: "st1", kind: .command, label: "빌드 확인", detail: "swift build", status: .running)]
                ),
                WorkingCardModel(
                    id: "e2",
                    botName: "QA Reviewer",
                    stage: .thinking,
                    state: .late,
                    elapsedSeconds: 24,
                    note: .lateSilence(seconds: 24)
                )
            ],
            onStopAll: {}
        )
    }

    @MainActor
    private func makeStatusBadgesStack() -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                CardStateBadge(state: .needsYou)
                StatusPill(text: "진행 중", tone: .running)
                WaitingKindChip(kind: .providerBackoff, resumeAt: "14:32")
            }
            ExitCodeBadge(exitCode: .busy)
            InlineNotice(tone: .needs, icon: "exclamationmark.shield", title: "확인 필요", detail: "승인 전까지 실행되지 않습니다.")
            ResultButton(title: "보내기", phase: .accepted) {}
            BotToolActivityStrip(activities: [
                BotToolActivity(kind: .skill, name: "ios-qa", detail: "smoke"),
                BotToolActivity(kind: .tool, name: "swift_test")
            ])
            AgentFlowTabBar(selection: .home, confirmationsBadgeCount: 3) { _ in }
        }
    }

    @MainActor
    private func makeFeatureComponentsStack() -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            EmptyStateCard(title: "연결된 Desk가 없습니다", detail: "기기를 연결해 주세요.", actionTitle: "기기 연결") {}
            QaBindingChainRowView(
                chain: QaBindingChain(
                    approvedSha: "abcdef1234567",
                    checkoutSha: "abcdef1234567",
                    builtSha: "11223344556677",
                    installedSha: "11223344556677",
                    runId: "run_1",
                    matched: true
                )
            )
            QaNodesSummaryCard(nodes: [
                QaNodeSummary(
                    nodeId: "node-1",
                    label: "Mac Studio QA",
                    online: true,
                    simulators: [
                        QaNodeSimulator(name: "iPhone 16 Pro", platform: "ios", udidOrAvd: "SIM-1234567890", state: "booted")
                    ]
                )
            ])
            ResumableSessionsBanner(
                sessions: [ResumableSessionSummary(id: "sess-1", title: "중단된 작업", status: "interrupted")],
                canResume: true,
                onResume: { _ in }
            )
            PreSendMcpPreviewCard(servers: [
                McpPreviewServer(id: "mcp-1", name: "filesystem", transport: "stdio", status: .ready)
            ])
        }
    }

    @MainActor
    func testMigratedViewsMatchPreMigrationSizeThatFitsAcrossWidthsAndColorSchemes() {
        let schemes: [ColorScheme] = [.light, .dark]
        let expectedByWidth: [CGFloat: (form: CGFloat, choice: CGFloat, workingCard: CGFloat, workingRoom: CGFloat, badges: CGFloat, features: CGFloat)] = [
            320: (form: 192.0, choice: 226.0, workingCard: 464.0, workingRoom: 360.0, badges: 307.5, features: 450.0),
            390: (form: 192.0, choice: 226.0, workingCard: 438.0, workingRoom: 360.0, badges: 295.0, features: 450.0)
        ]

        for scheme in schemes {
            for width in [CGFloat(320), CGFloat(390)] {
                let expected = expectedByWidth[width]!

                let formSize = measureHostedSize(GenUiFrameView(block: makeGenUiFormBlock()), width: width, colorScheme: scheme)
                let choiceSize = measureHostedSize(
                    GenUiFrameView(block: makeGenUiChoiceBlock(), onSelectChoice: { _ in }),
                    width: width,
                    colorScheme: scheme
                )
                let workingCardSize = measureHostedSize(
                    WorkingCardView(model: makeWorkingDoneModel(), initiallyExpanded: true),
                    width: width,
                    colorScheme: scheme
                )
                let workingRoomSize = measureHostedSize(makeWorkingRoomStack(), width: width, colorScheme: scheme)
                let badgesSize = measureHostedSize(makeStatusBadgesStack(), width: width, colorScheme: scheme)
                let featuresSize = measureHostedSize(makeFeatureComponentsStack(), width: width, colorScheme: scheme)

                XCTAssertEqual(formSize.width, width, accuracy: 0.5)
                XCTAssertEqual(formSize.height, expected.form, accuracy: 0.5)

                XCTAssertEqual(choiceSize.width, width, accuracy: 0.5)
                XCTAssertEqual(choiceSize.height, expected.choice, accuracy: 0.5)

                XCTAssertEqual(workingCardSize.width, width, accuracy: 0.5)
                XCTAssertEqual(workingCardSize.height, expected.workingCard, accuracy: 0.5)

                XCTAssertEqual(workingRoomSize.width, width, accuracy: 0.5)
                XCTAssertEqual(workingRoomSize.height, expected.workingRoom, accuracy: 0.5)

                XCTAssertEqual(badgesSize.width, width, accuracy: 0.5)
                XCTAssertEqual(badgesSize.height, expected.badges, accuracy: 0.5)

                XCTAssertEqual(featuresSize.width, width, accuracy: 0.5)
                XCTAssertEqual(featuresSize.height, expected.features, accuracy: 0.5)
            }
        }
    }

    @MainActor
    func testAgentFlowSpaceTokensDriveMeasuredLayoutHeightDirectly() {
        let tokens: [CGFloat] = [
            AgentFlowSpace.u0_5,
            AgentFlowSpace.u1,
            AgentFlowSpace.u1_5,
            AgentFlowSpace.u2,
            AgentFlowSpace.u2_5,
            AgentFlowSpace.u3,
            AgentFlowSpace.u3_5,
            AgentFlowSpace.u4,
            AgentFlowSpace.u5,
            AgentFlowSpace.u6,
            AgentFlowSpace.u7,
            AgentFlowSpace.u8,
            AgentFlowSpace.u9
        ]

        for token in tokens {
            let probe = VStack(spacing: token) {
                Color.clear.frame(height: 10)
                Color.clear.frame(height: 10)
            }
            .padding(.vertical, token)
            let size = measureHostedSize(probe, width: 320, colorScheme: .light)
            XCTAssertEqual(size.height, 20 + token * 3, accuracy: 0.5)
        }
    }
    #endif
}
