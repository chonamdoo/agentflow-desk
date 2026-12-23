import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import XCTest

final class WorkingCardTests: XCTestCase {
    private let forbiddenTokens: [String] = [
        #"codeden"#,
        #"e-stop"#,
        #"비상정지"#,
        #"\bL[0-3]\b"#,
        #"\borchestrator\b"#,
        #"오케스트레이터"#,
        #"\borca\b"#
    ]

    private let forbiddenAbstractFillers: [String] = [
        "처리 중",
        "로딩 중",
        "잠시만요"
    ]

    func testAllFiveWorkingStagesAndKoreanLabels() {
        XCTAssertEqual(WorkingStage.allCases, [.thinking, .reading, .usingTools, .writing, .done])
        XCTAssertEqual(WorkingStage.thinking.labelKo, "생각 중")
        XCTAssertEqual(WorkingStage.reading.labelKo, "파일 읽는 중")
        XCTAssertEqual(WorkingStage.usingTools.labelKo, "도구 쓰는 중")
        XCTAssertEqual(WorkingStage.writing.labelKo, "글 쓰는 중")
        XCTAssertEqual(WorkingStage.done.labelKo, "완료")

        XCTAssertEqual(WorkingStage.thinking.liveHeartbeatLabelKo, "생각 중…")
        XCTAssertEqual(WorkingStage.reading.liveHeartbeatLabelKo, "작업 중…")
        XCTAssertEqual(WorkingStage.usingTools.liveHeartbeatLabelKo, "작업 중…")
        XCTAssertEqual(WorkingStage.writing.liveHeartbeatLabelKo, "쓰는 중…")
        XCTAssertEqual(WorkingStage.done.liveHeartbeatLabelKo, "")
    }

    func testAllWorkingCardStatesAndBotEyeMapping() {
        XCTAssertEqual(WorkingCardState.running.headerStatusLabelKo, "작업 중")
        XCTAssertEqual(WorkingCardState.waiting.headerStatusLabelKo, "대기 중")
        XCTAssertEqual(WorkingCardState.late.headerStatusLabelKo, "응답이 늦습니다")
        XCTAssertEqual(WorkingCardState.stopped.headerStatusLabelKo, "사람이 멈췄습니다")
        XCTAssertEqual(WorkingCardState.failed.headerStatusLabelKo, "멈춤 — 명령이 실패했습니다")
        XCTAssertEqual(WorkingCardState.done.headerStatusLabelKo, "완료")

        XCTAssertEqual(WorkingCardState.running.botCharacterState, .working)
        XCTAssertEqual(WorkingCardState.late.botCharacterState, .working)
        XCTAssertEqual(WorkingCardState.stopped.botCharacterState, .working)
        XCTAssertEqual(WorkingCardState.failed.botCharacterState, .blocked)
        XCTAssertEqual(WorkingCardState.done.botCharacterState, .idle)
        XCTAssertEqual(WorkingCardState.waiting.botCharacterState, .idle)
    }

    func testElapsedTimeFormatting() {
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: -5), "0초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 0), "0초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 3.9), "3초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 42), "42초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 4.2, showTenths: true), "4.2초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 12.4, showTenths: true), "12.4초")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 60), "1:00")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 72), "1:12")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 72, showTenths: true), "1:12")
        XCTAssertEqual(WorkingElapsedFormatter.format(seconds: 724), "12:04")
    }

    func testPlainHeaderStripsBotIdentityAndBotHeaderKeepsIt() {
        let botCard = WorkingCardModel(
            id: "bot-1",
            isPlain: false,
            botName: "Content Studio",
            stage: .thinking,
            state: .running,
            elapsedSeconds: 3
        )
        XCTAssertFalse(botCard.isPlain)
        XCTAssertEqual(botCard.botName, "Content Studio")
        XCTAssertNotNil(botCard.botIdentity)
        XCTAssertEqual(botCard.formattedElapsed, "3초")
        XCTAssertTrue(botCard.showsLiveHeartbeat)

        let plainCard = WorkingCardModel(
            id: "plain-1",
            isPlain: true,
            botName: "ShouldBeIgnored",
            botIdentity: BotVisualIdentity(silhouette: .hex, hueIndex: 2),
            stage: .usingTools,
            state: .running,
            elapsedSeconds: 9
        )
        XCTAssertTrue(plainCard.isPlain)
        XCTAssertNil(plainCard.botName)
        XCTAssertNil(plainCard.botIdentity)
        XCTAssertEqual(plainCard.formattedElapsed, "9초")
    }

    func testDoneStateCollapsesInPlaceAndBuildsSummary() {
        let details = WorkingDetailPayload(
            fullCommand: "swift test --filter WorkingCardTests",
            readFiles: [
                WorkingReadFile(path: "src/auth/login.tsx", lineCount: 142),
                WorkingReadFile(path: "src/auth/usePassword.ts", lineCount: 38),
                WorkingReadFile(path: "src/ui/Input.tsx", lineCount: 96)
            ],
            timeBreakdown: WorkingTimeBreakdown(thinkingSeconds: 1.1, commandSeconds: 1.2, writingSeconds: 1.9)
        )
        let model = WorkingCardModel(
            id: "done-1",
            botName: "Content Studio",
            stage: .done,
            state: .done,
            elapsedSeconds: 4.2,
            steps: [
                WorkingStep(id: "s1", kind: .thinking, label: "무엇을 할지 고름", status: .done),
                WorkingStep(id: "s2", kind: .command, label: "명령 1개 실행함", detail: "종료 코드 0", status: .done)
            ],
            details: details
        )

        XCTAssertEqual(model.formattedElapsed, "4.2초")
        XCTAssertEqual(model.headerStatusText, "완료 · 명령 1개 · 파일 3개")
        XCTAssertFalse(model.showsLiveHeartbeat)
        XCTAssertFalse(model.showsStepsByDefault)
        XCTAssertTrue(model.hasExpandableContent)
        XCTAssertEqual(details.readFiles.first?.lineCountLabelKo, "142줄")
        XCTAssertEqual(details.timeBreakdown?.totalSeconds ?? 0, 4.2, accuracy: 0.001)
    }

    func testWorkingGlyphsAreNonEmpty() {
        let glyphs: [DsGlyph] = [
            .workingStop,
            .workingCheck,
            .workingChevronDown,
            .workingChevronUp,
            .workingThinking,
            .workingFolder,
            .workingTerminal,
            .workingRetry,
            .workingCopy,
            .workingWarn,
            .workingBad,
            .workingInfo
        ]
        for glyph in glyphs {
            XCTAssertFalse(glyph.layers.isEmpty)
        }
        for kind in WorkingStepKind.allCases {
            XCTAssertFalse(kind.glyph.layers.isEmpty)
        }
        for noteKind in WorkingNoteKind.allCases {
            XCTAssertFalse(noteKind.glyph.layers.isEmpty)
        }
    }

    func testWorkingCardMapperHandlesStagesLateStoppedFailedAndDone() {
        let idle = AgUiSessionState()
        XCTAssertNil(WorkingCardMapper.from(sessionState: idle, botId: "b1", botName: "Studio", elapsedSeconds: 0))

        let thinking = AgUiSessionState(activeRunId: "r1", isRunning: true)
        let thinkingModel = WorkingCardMapper.from(sessionState: thinking, botId: "b1", botName: "Studio", elapsedSeconds: 1)
        XCTAssertEqual(thinkingModel?.stage, .thinking)
        XCTAssertEqual(thinkingModel?.state, .running)
        XCTAssertEqual(thinkingModel?.steps.first?.status, .running)

        let reading = AgUiSessionState(
            activeRunId: "r1",
            isRunning: true,
            toolCalls: [AgUiToolCall(id: "t1", name: "read_file", argumentsBuffer: "src/auth/login.tsx", isFinished: false)]
        )
        let readingModel = WorkingCardMapper.from(sessionState: reading, botId: "b1", botName: "Studio", elapsedSeconds: 5)
        XCTAssertEqual(readingModel?.stage, .reading)
        XCTAssertEqual(readingModel?.state, .running)

        let toolsLate = AgUiSessionState(
            activeRunId: "r1",
            isRunning: true,
            toolCalls: [AgUiToolCall(id: "t2", name: "shell", argumentsBuffer: "swift test", isFinished: false)]
        )
        let lateModel = WorkingCardMapper.from(
            sessionState: toolsLate,
            botId: "b1",
            botName: "Studio",
            elapsedSeconds: 42,
            silenceSeconds: 22
        )
        XCTAssertEqual(lateModel?.stage, .usingTools)
        XCTAssertEqual(lateModel?.state, .late)
        XCTAssertEqual(lateModel?.note?.kind, .warn)
        XCTAssertFalse(lateModel?.showsLiveHeartbeat ?? true)

        let writing = AgUiSessionState(
            activeRunId: "r1",
            isRunning: true,
            messages: [AgUiTranscriptMessage(id: "m1", role: .assistant, text: "원인을 찾았습니다.", isFinished: false, timestamp: 0)],
            toolCalls: [AgUiToolCall(id: "t2", name: "shell", argumentsBuffer: "swift test", resultContent: "ok", isFinished: true)]
        )
        let writingModel = WorkingCardMapper.from(sessionState: writing, botId: "b1", botName: "Studio", elapsedSeconds: 14)
        XCTAssertEqual(writingModel?.stage, .writing)
        XCTAssertEqual(writingModel?.streamingText, "원인을 찾았습니다.")
        XCTAssertTrue(writingModel?.showsLiveHeartbeat ?? false)

        let stoppedModel = WorkingCardMapper.from(
            sessionState: toolsLate,
            botId: "b1",
            botName: "Studio",
            elapsedSeconds: 28,
            userStopped: true
        )
        XCTAssertEqual(stoppedModel?.state, .stopped)
        XCTAssertEqual(stoppedModel?.steps.first?.status, .skipped)
        XCTAssertEqual(stoppedModel?.note?.kind, .info)

        let failed = AgUiSessionState(
            activeRunId: "r1",
            isRunning: false,
            toolCalls: [AgUiToolCall(id: "t2", name: "shell", argumentsBuffer: "missing-cmd", isFinished: false)],
            lastRunError: "종료 코드 127 · command not found"
        )
        let failedModel = WorkingCardMapper.from(sessionState: failed, botId: "b1", botName: "Studio", elapsedSeconds: 6)
        XCTAssertEqual(failedModel?.state, .failed)
        XCTAssertEqual(failedModel?.note?.kind, .bad)

        let done = AgUiSessionState(
            activeRunId: "r1",
            isRunning: false,
            completedSteps: ["무엇을 할지 고름"],
            toolCalls: [AgUiToolCall(id: "t2", name: "shell", argumentsBuffer: "swift test", resultContent: "pass", isFinished: true)]
        )
        let doneModel = WorkingCardMapper.from(sessionState: done, botId: "b1", botName: "Studio", elapsedSeconds: 4.2)
        XCTAssertEqual(doneModel?.stage, .done)
        XCTAssertEqual(doneModel?.state, .done)
        XCTAssertEqual(doneModel?.formattedElapsed, "4.2초")
        XCTAssertNotNil(doneModel?.details?.fullCommand)
    }

    func testRoomEntriesPreserveAskOrderAndWaitingState() {
        let room = RoomSummary(id: "room-1", name: "11월 릴리스 룸", mode: "concurrent", state: "active", memberCount: 3, maxHops: 2)
        let bots = [
            BotSummary(id: "b1", slug: "studio", displayName: "Content Studio", role: "general", state: .working, cardState: .working, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0, activeRunId: "r1"),
            BotSummary(id: "b2", slug: "coder", displayName: "Coder Bridge", role: "coding", state: .working, cardState: .working, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0, activeRunId: "r2"),
            BotSummary(id: "b3", slug: "qa", displayName: "QA Reviewer", role: "ops", state: .paused, cardState: .paused, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0)
        ]

        let entries = WorkingCardMapper.roomEntries(
            for: room,
            bots: bots,
            elapsedSecondsByBotId: ["b1": 9, "b2": 22, "b3": 0]
        )
        XCTAssertEqual(entries.map(\.id), ["b1", "b2", "b3"])
        XCTAssertEqual(entries[0].state, .running)
        XCTAssertEqual(entries[0].formattedElapsed, "9초")
        XCTAssertEqual(entries[1].state, .late)
        XCTAssertEqual(entries[1].formattedElapsed, "22초")
        XCTAssertEqual(entries[2].state, .waiting)

        XCTAssertEqual(WorkingCopyCatalog.roomAnsweringCountLabel(2), "2명이 답하는 중")
        XCTAssertEqual(WorkingCopyCatalog.roomStopButtonLabel(activeCount: 1), "멈추기")
        XCTAssertEqual(WorkingCopyCatalog.roomStopButtonLabel(activeCount: 2), "둘 다 멈추기")
        XCTAssertEqual(WorkingCopyCatalog.roomStopButtonLabel(activeCount: 3), "모두 멈추기")
    }

    func testZeroForbiddenTokensAndAbstractFillersAcrossWorkingCopy() {
        let strings = WorkingCopyCatalog.allUserFacingStrings + [DesignReference.workingCard.title]
        XCTAssertFalse(strings.isEmpty)

        for text in strings {
            for pattern in forbiddenTokens {
                XCTAssertNil(
                    text.range(of: pattern, options: [.regularExpression, .caseInsensitive]),
                    "Forbidden token \(pattern) found in Working copy: \(text)"
                )
            }
            for filler in forbiddenAbstractFillers {
                XCTAssertFalse(
                    text.contains(filler),
                    "Forbidden abstract filler '\(filler)' found in Working copy: \(text)"
                )
            }
        }
    }

    @MainActor
    func testWorkingViewsConstructCleanly() {
        let card = WorkingCardView(
            model: WorkingCardModel(
                id: "smoke",
                botName: "Content Studio",
                stage: .thinking,
                state: .running,
                elapsedSeconds: 3
            ),
            onStop: {}
        )
        let room = WorkingRoomStackView(
            roomName: "11월 릴리스 룸",
            entries: [
                WorkingCardModel(id: "r1", botName: "Content Studio", stage: .writing, state: .running, elapsedSeconds: 9),
                WorkingCardModel(id: "r2", botName: "Coder Bridge", stage: .thinking, state: .waiting, elapsedSeconds: 0)
            ],
            onStopAll: {}
        )
        let reference = WorkingCardReferenceView()
        XCTAssertEqual(room.activeCount, 1)
        _ = card.body
        _ = room.body
        _ = reference.body
    }
}
