import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

final class IosFourVisualParityFixesTests: XCTestCase {
    func testTranscriptSearchEmptyPromptMatchesSelectedScope() {
        XCTAssertEqual(
            TranscriptSearch.emptyPromptText(projectName: nil),
            "모든 프로젝트의 보관하지 않은 대화에서 검색합니다."
        )
        XCTAssertEqual(
            TranscriptSearch.emptyPromptText(projectName: "   "),
            "모든 프로젝트의 보관하지 않은 대화에서 검색합니다."
        )
        XCTAssertEqual(
            TranscriptSearch.emptyPromptText(projectName: "agentflow-desk"),
            "agentflow-desk의 보관하지 않은 대화에서 검색합니다."
        )
    }

    func testPausedBotRetainsDraftAndBlocksOnlyItsOwnPromptUntilResumeSucceeds() {
        let reducer = BotsReducer()
        let draft = ComposerDraftSnapshot(text: "저장한 초안")
        let send = BotsIntent.sendPrompt(botId: "a", prompt: draft.text)
        func summary(_ state: BotCharacterState) -> BotSummary {
            BotSummary(id: "a", slug: "a", displayName: "A", role: "coding", state: state,
                       cardState: state == .paused ? .paused : .idle, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0)
        }
        var state = reducer.reduce(state: BotsState(), intent: .updateBotDraft(botId: "a", draft: draft)).state
        state = reducer.reduce(state: state, intent: .toggleBotState(botId: "a", active: false)).state
        XCTAssertTrue(reducer.reduce(state: state, intent: send).effects.isEmpty)
        state = reducer.reduce(state: state, intent: .botStateUpdated(summary(.paused))).state
        let blocked = reducer.reduce(state: state, intent: send)
        XCTAssertTrue(blocked.effects.isEmpty)
        XCTAssertNil(blocked.state.pendingSubmissionsByBotId["a"])
        XCTAssertFalse(blocked.state.sendingPromptBotIds.contains("a"))
        XCTAssertEqual(blocked.state.draftsByBotId["a"]?.text, draft.text)
        XCTAssertFalse(reducer.reduce(state: state, intent: .sendPrompt(botId: "b", prompt: "다른 봇")).effects.isEmpty)
        state = reducer.reduce(state: state, intent: .toggleBotState(botId: "a", active: true)).state
        state = reducer.reduce(state: state, intent: .botToggleFailed("연결 끊김")).state
        XCTAssertTrue(reducer.reduce(state: state, intent: send).effects.isEmpty)
        let resumed = reducer.reduce(state: state, intent: .botStateUpdated(summary(.idle)))
        XCTAssertTrue(resumed.effects.isEmpty)
        XCTAssertEqual(resumed.state.draftsByBotId["a"]?.text, draft.text)
        XCTAssertEqual(reducer.reduce(state: resumed.state, intent: send).effects.count, 1)
    }

    func testBotHeaderFollowsPauseThenReturnsToLiveState() {
        let paused = BotLiveRunView.headerState(isPaused: true, hasInterrupt: false, isRunning: true)
        XCTAssertEqual(paused.character, .paused)
        XCTAssertEqual(paused.card, .paused)
        XCTAssertEqual(BotLiveRunView.headerState(isPaused: false, hasInterrupt: true, isRunning: true).card, .needsYou)
        XCTAssertEqual(BotLiveRunView.headerState(isPaused: false, hasInterrupt: false, isRunning: true).card, .working)
        XCTAssertEqual(BotLiveRunView.headerState(isPaused: false, hasInterrupt: false, isRunning: false).card, .idle)
    }

    func testBotLiveRunViewAnchorsToBottomOnlyWhenConversationHasActivity() {
        XCTAssertFalse(
            BotLiveRunView.shouldAnchorToBottom(persistedCount: 0, streamCount: 0, isRunning: false)
        )
        XCTAssertTrue(
            BotLiveRunView.shouldAnchorToBottom(persistedCount: 1, streamCount: 0, isRunning: false)
        )
        XCTAssertTrue(
            BotLiveRunView.shouldAnchorToBottom(persistedCount: 0, streamCount: 1, isRunning: false)
        )
        XCTAssertTrue(
            BotLiveRunView.shouldAnchorToBottom(persistedCount: 0, streamCount: 0, isRunning: true)
        )
    }

    func testRoomFooterLabelHidesRawRoomIdentifiersAndPreservesReadableNames() {
        let rawId = "room_a8f3d4a4-a2f0-40b9-86db-4591518f4b36"
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier(rawId))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("room-a8f3d4a4-a2f0-40b9-86db-4591518f4b36"))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("a8f3d4a4-a2f0-40b9-86db-4591518f4b36"))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("room_deadbeef"))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("room-release-check"))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("room-incident-triage"))
        XCTAssertTrue(RoomDetailView.isRawRoomIdentifier("room_release_check"))
        XCTAssertFalse(RoomDetailView.isRawRoomIdentifier("room-w2"))
        XCTAssertFalse(RoomDetailView.isRawRoomIdentifier("agentflow-desk"))
        XCTAssertFalse(RoomDetailView.isRawRoomIdentifier("릴리즈 점검"))
        XCTAssertFalse(RoomDetailView.isRawRoomIdentifier("room-디자인-검토"))

        let roomWithRawPath = RoomSummary(
            id: rawId,
            name: "릴리즈 점검",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/state/rooms/\(rawId)"
        )
        XCTAssertEqual(RoomDetailView.resolvedFooterLabel(for: roomWithRawPath), "릴리즈 점검")

        let roomWithSlugIdPath = RoomSummary(
            id: "room-release-check",
            name: "릴리즈 점검",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/state/rooms/room-release-check"
        )
        XCTAssertEqual(RoomDetailView.resolvedFooterLabel(for: roomWithSlugIdPath), "릴리즈 점검")

        let roomWithOnlySlugIdName = RoomSummary(
            id: "room-release-check",
            name: "room-release-check",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/state/rooms/room-release-check"
        )
        XCTAssertNil(RoomDetailView.resolvedFooterLabel(for: roomWithOnlySlugIdName))

        let roomWithNamedWorkspace = RoomSummary(
            id: rawId,
            name: "릴리즈 점검",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/work/agentflow-desk",
            workspaceLabel: "agentflow-desk"
        )
        XCTAssertEqual(RoomDetailView.resolvedFooterLabel(for: roomWithNamedWorkspace), "agentflow-desk")

        let roomWithHumanShortLabel = RoomSummary(
            id: rawId,
            name: "릴리즈 점검",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/work/room-w2"
        )
        XCTAssertEqual(RoomDetailView.resolvedFooterLabel(for: roomWithHumanShortLabel), "room-w2")

        let roomWithOnlyRawName = RoomSummary(
            id: rawId,
            name: rawId,
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            workspacePath: "/state/rooms/\(rawId)"
        )
        XCTAssertNil(RoomDetailView.resolvedFooterLabel(for: roomWithOnlyRawName))
    }

    func testDisabledPrimaryButtonMeetsWcagContrastInDarkAndLightThemes() {
        let darkColors = AchromaticPrimaryButtonStyle.disabledContrastColors(for: .dark)
        let lightColors = AchromaticPrimaryButtonStyle.disabledContrastColors(for: .light)

        let darkRatio = contrastRatio(foreground: darkColors.foreground, background: darkColors.background)
        let lightRatio = contrastRatio(foreground: lightColors.foreground, background: lightColors.background)

        XCTAssertGreaterThanOrEqual(darkRatio, 4.5)
        XCTAssertGreaterThanOrEqual(lightRatio, 4.5)
    }

    func testComposerSurfaceAndStoppingContrastInBothThemes() {
        for palette in [AgentFlowPalette.dark, .light] {
            let colors = palette.composerColors
            XCTAssertNotEqual(colors.surface, palette.homeCanvas)
            XCTAssertNotEqual(colors.surface, colors.control)
            for ink in [palette.fg, palette.fg3] {
                XCTAssertGreaterThanOrEqual(contrastRatio(foreground: ink, background: colors.surface), 4.5)
            }
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: palette.fg, background: colors.control), 4.5)
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: colors.stoppingInk, background: colors.stoppingFill), 4.5)
        }
    }

    func testFocusRingUsesFg3AndSelectionMarkUsesMonochromeFg() {
        for palette in [AgentFlowPalette.dark, .light] {
            XCTAssertEqual(palette.ring, palette.fg3)
            XCTAssertEqual(palette.selectionMark(selected: true), palette.radioSelected)
            XCTAssertEqual(palette.selectionMark(selected: false), palette.fg4)
            XCTAssertNotEqual(palette.selectionMark(selected: true), palette.accent)
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: palette.ring, background: palette.s2), 3)
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: palette.ring, background: palette.s1), 3)
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: palette.selectionMark(selected: true), background: palette.s2), 3)
            XCTAssertGreaterThanOrEqual(contrastRatio(foreground: palette.selectionMark(selected: true), background: palette.s1), 3)
        }
    }

    private func contrastRatio(foreground: Color, background: Color) -> Double {
        let l1 = relativeLuminance(foreground)
        let l2 = relativeLuminance(background)
        let lighter = max(l1, l2)
        let darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    private func relativeLuminance(_ color: Color) -> Double {
        let comps = sRGBComponents(color)
        func linearize(_ channel: Double) -> Double {
            channel <= 0.03928 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linearize(comps.r) + 0.7152 * linearize(comps.g) + 0.0722 * linearize(comps.b)
    }

    private func sRGBComponents(_ color: Color) -> (r: Double, g: Double, b: Double) {
        #if canImport(AppKit)
        let nsColor = NSColor(color).usingColorSpace(.sRGB) ?? NSColor.black
        return (Double(nsColor.redComponent), Double(nsColor.greenComponent), Double(nsColor.blueComponent))
        #elseif canImport(UIKit)
        let uiColor = UIColor(color)
        var r: CGFloat = 0
        var g: CGFloat = 0
        var b: CGFloat = 0
        var a: CGFloat = 0
        uiColor.getRed(&r, green: &g, blue: &b, alpha: &a)
        return (Double(r), Double(g), Double(b))
        #else
        return (0, 0, 0)
        #endif
    }
}
