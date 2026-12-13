import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

private struct StubComposerModelRepository: ComposerModelRepository {
    func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel] {
        [
            ComposerModel(
                accountId: "acc-1",
                provider: "claude",
                model: "claude-sonnet",
                label: "Claude Sonnet"
            )
        ]
    }
}

private struct FixedAppUpdateChecker: AppUpdateChecker {
    let result: Result<OfficialReleaseMetadata, AppUpdateFailure>

    func checkForUpdates(installed: InstalledAppIdentity) async -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        result
    }
}

final class AppUpdateAndComposerTests: XCTestCase {
    func testSemanticVersionComparatorHandlesCoreBuildAndInvalidInputs() {
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.0.1", current: "1.0.0"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "0.9.9", current: "1.0.0"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "v1.2.0", current: "1.1.9"), true)
        XCTAssertEqual(
            SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0", latestBuild: "21", currentBuild: "20"),
            true
        )
        XCTAssertEqual(
            SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0", latestBuild: "20", currentBuild: "20"),
            false
        )
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "dev", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0", current: "dev"))
    }

    func testReducerBlocksDuplicateChecksDropsLateResponsesAndRejectsTargetMismatch() {
        let reducer = AppUpdateReducer()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let initial = AppUpdateState(installed: installed)

        let firstCheck = reducer.reduce(state: initial, intent: .check(isOnline: true))
        XCTAssertEqual(firstCheck.state.phase, .checking)
        XCTAssertEqual(firstCheck.state.activeGeneration, 1)
        XCTAssertEqual(firstCheck.effects, [.fetchRelease(installed: installed, generation: 1)])
        XCTAssertFalse(firstCheck.state.canStartCheck)

        let duplicateCheck = reducer.reduce(state: firstCheck.state, intent: .check(isOnline: true))
        XCTAssertTrue(duplicateCheck.effects.isEmpty)
        XCTAssertEqual(duplicateCheck.state.activeGeneration, 1)

        let serverPayload = OfficialReleaseMetadata(
            productId: "agentflow-desk",
            platform: "macos",
            channel: .appStore,
            latestVersion: "9.9.9",
            summary: "Remote desk server version must never be treated as iOS app version."
        )
        let mismatched = reducer.reduce(
            state: firstCheck.state,
            intent: .received(.success(serverPayload), generation: 1)
        )
        if case .error(.targetMismatch) = mismatched.state.phase {
        } else {
            XCTFail("Expected targetMismatch error for non-iOS payload")
        }
        XCTAssertFalse(mismatched.state.showsHomeNotice)
        XCTAssertFalse(mismatched.state.hasApplyGuideAction)

        let secondCheck = reducer.reduce(state: mismatched.state, intent: .check(isOnline: true))
        XCTAssertEqual(secondCheck.state.activeGeneration, 2)

        let staleMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            summary: "Stale response"
        )
        let ignoredLate = reducer.reduce(
            state: secondCheck.state,
            intent: .received(.success(staleMeta), generation: 1)
        )
        XCTAssertEqual(ignoredLate.state.phase, .checking)
        XCTAssertNil(ignoredLate.state.lastSuccessfulCheck)
    }

    func testReducerSeparatesLastSuccessFromFailureAndHandlesRetryDeferralAndLatest() {
        let reducer = AppUpdateReducer()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let checking = reducer.reduce(state: AppUpdateState(installed: installed), intent: .check(isOnline: true))

        let release = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            latestBuild: "25",
            summary: "답장 입력창과 업데이트 안내를 개선했어요.",
            releaseNotes: ["입력창 내부 테두리를 없앴어요.", "스토어 안내를 추가했어요."],
            storeAvailability: .unverified
        )
        let available = reducer.reduce(
            state: checking.state,
            intent: .received(.success(release), generation: checking.state.activeGeneration)
        )
        XCTAssertTrue(available.state.showsHomeNotice)
        XCTAssertTrue(available.state.hasApplyGuideAction)
        XCTAssertEqual(available.state.availableSnapshot?.storeAvailability, .unverified)
        XCTAssertEqual(available.state.lastSuccessfulCheck?.latestVersion, "1.1.0")

        let expanded = reducer.reduce(state: available.state, intent: .toggleReleaseNotes)
        XCTAssertTrue(expanded.state.releaseNotesExpanded)

        let guided = reducer.reduce(state: expanded.state, intent: .presentGuide)
        XCTAssertTrue(guided.state.guideSheetPresented)

        let deferred = reducer.reduce(state: guided.state, intent: .toggleDeferCurrentVersion)
        XCTAssertTrue(deferred.state.isDeferredForAvailableVersion)
        XCTAssertFalse(deferred.state.showsHomeNotice)
        XCTAssertFalse(deferred.state.guideSheetPresented)

        let unDeferred = reducer.reduce(state: deferred.state, intent: .toggleDeferCurrentVersion)
        XCTAssertFalse(unDeferred.state.isDeferredForAvailableVersion)
        XCTAssertTrue(unDeferred.state.showsHomeNotice)

        let alertsOff = reducer.reduce(state: unDeferred.state, intent: .setAlertsEnabled(false))
        XCTAssertFalse(alertsOff.state.showsHomeNotice)
        XCTAssertEqual(alertsOff.effects, [.persistAlertsEnabled(false)])

        let offlineFail = reducer.reduce(state: unDeferred.state, intent: .check(isOnline: false))
        XCTAssertEqual(offlineFail.state.phase, .error(.offline))
        XCTAssertEqual(offlineFail.state.lastSuccessfulCheck?.latestVersion, "1.1.0")
        XCTAssertFalse(offlineFail.state.hasApplyGuideAction)

        let retry = reducer.reduce(state: offlineFail.state, intent: .check(isOnline: true))
        XCTAssertEqual(retry.state.phase, .checking)

        let currentMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.0.0",
            latestBuild: "20",
            summary: "",
            storeAvailability: .verifiedAvailable
        )
        let current = reducer.reduce(
            state: retry.state,
            intent: .received(.success(currentMeta), generation: retry.state.activeGeneration)
        )
        if case .current = current.state.phase {
        } else {
            XCTFail("Expected .current phase")
        }
        XCTAssertFalse(current.state.hasApplyGuideAction)
        XCTAssertFalse(current.state.showsHomeNotice)
    }

    func testPendingContractCheckerNeverFakesLatestOrExampleVersion() async {
        let checker = PendingContractAppUpdateChecker()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let result = await checker.checkForUpdates(installed: installed)
        XCTAssertEqual(result, .failure(.unconfiguredFeed))
    }

    func testChannelGuidanceContainsNoArbitraryUrlsOrAutoInstallClaims() {
        for channel in AppDistributionChannel.allCases {
            XCTAssertFalse(channel.guideSteps.isEmpty)
            for step in channel.guideSteps {
                XCTAssertFalse(step.contains("http://"))
                XCTAssertFalse(step.contains("https://"))
                XCTAssertFalse(step.contains("itms-apps://"))
            }
        }
        XCTAssertTrue(AppDistributionChannel.appStore.guideButtonTitle.contains("App Store"))
        XCTAssertTrue(AppDistributionChannel.testFlight.guideButtonTitle.contains("TestFlight"))
    }

    @MainActor
    func testUpdateViewsAndComposerLayoutMeasureCleanlyAcrossThemes() throws {
        #if os(macOS)
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let availableSnapshot = AppUpdateSnapshot(
            installed: installed,
            latestVersion: "1.1.0",
            latestBuild: "25",
            summary: "답장 칸의 테두리와 업데이트 안내가 달라졌어요.",
            releaseNotes: [
                "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
                "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다."
            ],
            storeAvailability: .unverified
        )
        let currentSnapshot = AppUpdateSnapshot(
            installed: installed,
            latestVersion: "1.0.0",
            latestBuild: "20",
            summary: "",
            storeAvailability: .verifiedAvailable
        )

        let states: [(String, AppUpdateState)] = [
            ("updates", AppUpdateState(installed: installed, phase: .available(availableSnapshot))),
            ("release", AppUpdateState(installed: installed, phase: .available(availableSnapshot), releaseNotesExpanded: true)),
            ("current", AppUpdateState(installed: installed, phase: .current(currentSnapshot))),
            ("updateerror", AppUpdateState(installed: installed, phase: .error(.offline)))
        ]

        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let noticeHost = NSHostingView(
                rootView: AppUpdateNoticeBanner(version: "1.1.0") {}
                    .padding(.horizontal, AgentFlowSpace.u5)
                    .frame(width: 390)
                    .environment(\.colorScheme, scheme)
            )
            let noticeSize = noticeHost.fittingSize
            XCTAssertGreaterThanOrEqual(noticeSize.height, 48)
            XCTAssertLessThanOrEqual(noticeSize.width, 390.5)

            for (name, state) in states {
                let store = AppUpdateStore(initialState: state, reducer: AppUpdateReducer()) { _, _ in }
                let host = NSHostingView(
                    rootView: AppUpdateView(store: store)
                        .frame(width: 390, height: 844)
                        .environment(\.colorScheme, scheme)
                )
                host.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
                host.layoutSubtreeIfNeeded()
                XCTAssertEqual(host.bounds.width, 390, "Unexpected width for \(name)")
                XCTAssertEqual(host.bounds.height, 844, "Unexpected height for \(name)")
            }

            let guideHost = NSHostingView(
                rootView: AppUpdateGuideSheet(
                    channel: .appStore,
                    targetVersion: "1.1.0",
                    storeAvailability: .unverified,
                    onClose: {}
                )
                .frame(width: 390, height: 420)
                .environment(\.colorScheme, scheme)
            )
            guideHost.frame = CGRect(x: 0, y: 0, width: 390, height: 420)
            guideHost.layoutSubtreeIfNeeded()
            XCTAssertEqual(guideHost.bounds.width, 390)
        }

        let attachment = ChatAttachmentDraft(
            id: "att-1",
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: Data("hello".utf8).base64EncodedString(),
            sizeBytes: 5
        )
        let composerFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄",
            attachments: [attachment],
            scheme: .dark
        )
        let removeRect = try XCTUnwrap(composerFrames["composer-attachment-remove-att-1"])
        XCTAssertGreaterThanOrEqual(removeRect.width, 44)
        XCTAssertGreaterThanOrEqual(removeRect.height, 44)

        let plusRect = try XCTUnwrap(composerFrames["composer-plus"])
        XCTAssertGreaterThanOrEqual(plusRect.width, 44)
        XCTAssertGreaterThanOrEqual(plusRect.height, 44)

        let sendRect = try XCTUnwrap(composerFrames["composer-send"])
        XCTAssertGreaterThanOrEqual(sendRect.width, 44)
        XCTAssertGreaterThanOrEqual(sendRect.height, 44)

        let replyChipRect = try XCTUnwrap(composerFrames["composer-reply-target-chip"])
        let replyChevronRect = try XCTUnwrap(composerFrames["composer-reply-target-chevron"])
        XCTAssertLessThanOrEqual(abs(replyChevronRect.midY - replyChipRect.midY), 0.5)
        XCTAssertEqual(replyChipRect.maxX - replyChevronRect.maxX, 12, accuracy: 1.0)

        let modelChipRect = try XCTUnwrap(composerFrames["composer-model-chip-box"])
        let modelChevronRect = try XCTUnwrap(composerFrames["composer-model-chevron"])
        XCTAssertLessThanOrEqual(abs(modelChevronRect.midY - modelChipRect.midY), 0.5)
        XCTAssertEqual(modelChipRect.maxX - modelChevronRect.maxX, 10, accuracy: 1.0)

        let twoLineFrames = Self.measureComposerFrames(
            text: "다시 로그인한 다음에\n멈춘 작업을 확인해 줘.",
            attachments: [],
            scheme: .dark
        )
        let fourLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄\n세 번째 줄\n네 번째 줄",
            attachments: [],
            scheme: .dark
        )
        let fiveLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄\n세 번째 줄\n네 번째 줄\n다섯 번째 줄 스크롤 확인",
            attachments: [],
            scheme: .dark
        )
        let twoLineField = try XCTUnwrap(twoLineFrames["composer-field"])
        let fourLineField = try XCTUnwrap(fourLineFrames["composer-field"])
        let fiveLineField = try XCTUnwrap(fiveLineFrames["composer-field"])
        XCTAssertGreaterThan(fourLineField.height, twoLineField.height)
        XCTAssertLessThanOrEqual(fourLineField.height, ComposerLayoutMetrics.inputMaxHeight + 0.5)
        XCTAssertLessThanOrEqual(fiveLineField.height, ComposerLayoutMetrics.inputMaxHeight + 0.5)
        XCTAssertEqual(fiveLineField.height, fourLineField.height, accuracy: 1.0)
        #endif
    }

    #if os(macOS)
    @MainActor
    private static func measureComposerFrames(
        text: String,
        attachments: [ChatAttachmentDraft],
        scheme: ColorScheme
    ) -> [String: CGRect] {
        final class Box: @unchecked Sendable {
            var frames: [String: CGRect] = [:]
        }
        let box = Box()
        let view = ComposerGeometryHarness(initialText: text, initialAttachments: attachments)
            .frame(width: 390)
            .environment(\.colorScheme, scheme)
            .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                box.frames = next
            }
        let host = NSHostingView(rootView: view)
        let fitting = host.fittingSize
        host.frame = CGRect(x: 0, y: 0, width: 390, height: max(220, fitting.height))
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        return box.frames
    }
    #endif
}

private struct ComposerGeometryHarness: View {
    @State private var text: String
    @State private var attachments: [ChatAttachmentDraft]
    @State private var selectedModel: ComposerModel? = ComposerModel(
        accountId: "acc-1",
        provider: "claude",
        model: "claude-sonnet",
        label: "Claude Sonnet"
    )
    @FocusState private var isFocused: Bool

    init(initialText: String, initialAttachments: [ChatAttachmentDraft]) {
        _text = State(initialValue: initialText)
        _attachments = State(initialValue: initialAttachments)
    }

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "답장을 입력하세요",
            isSending: false,
            canSend: !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            isFocused: $isFocused,
            attachments: $attachments,
            modelConfig: UnifiedComposerModelConfig(
                repository: StubComposerModelRepository(),
                target: .session("sess-1"),
                currentModel: "Claude Sonnet",
                selection: $selectedModel
            ),
            replyTargetConfig: UnifiedComposerReplyTargetConfig(
                selection: .bot(botId: "b1", displayName: "PR 리뷰"),
                candidates: [RoomMentionParser.MentionCandidate(botId: "b1", slug: "pr-review", displayName: "PR 리뷰")],
                onSelect: { _ in }
            ),
            onSubmit: {}
        )
    }
}
