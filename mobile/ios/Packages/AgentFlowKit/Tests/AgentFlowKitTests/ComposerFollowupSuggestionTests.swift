@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class ComposerFollowupSuggestionTests: XCTestCase {
    private func makeSessionItem(kind: String, id: String, pos: Int, data: [String: JsonValue]) -> SessionItemDTO {
        var obj = data
        obj["id"] = .string(id)
        obj["kind"] = .string(kind)
        return SessionItemDTO(
            sessionId: "s-1",
            threadId: "th-1",
            turnId: "turn-1",
            position: pos,
            item: .object(obj),
            createdAt: nil,
            updatedAt: nil
        )
    }

    func testMapsMaxFourNonEmptySuggestionsAndClearsAfterMessages() {
        let followupsItem = makeSessionItem(
            kind: "followups",
            id: "fu-1",
            pos: 1,
            data: [
                "suggestions": .array([
                    .object(["prompt": .string("   ")]),
                    .object(["prompt": .string("첫 번째 추천"), "label": .string(" 1번 ")]),
                    .object(["prompt": .string("두 번째 추천")]),
                    .object(["prompt": .string("세 번째 추천")]),
                    .object(["prompt": .string("네 번째 추천")]),
                    .object(["prompt": .string("다섯 번째 잘림")])
                ])
            ]
        )
        let mapped = DtoMapper.mapSessionFollowups(from: [followupsItem])
        XCTAssertEqual(mapped?.itemId, "fu-1")
        XCTAssertEqual(mapped?.suggestions.count, 4)
        XCTAssertEqual(mapped?.suggestions.first?.prompt, "첫 번째 추천")
        XCTAssertEqual(mapped?.suggestions.first?.label, "1번")
        XCTAssertNil(mapped?.suggestions[1].label)

        let assistantAfter = makeSessionItem(
            kind: "assistant_message",
            id: "m-2",
            pos: 2,
            data: ["text": .string("새 답변")]
        )
        XCTAssertNil(DtoMapper.mapSessionFollowups(from: [followupsItem, assistantAfter]))

        let userAfter = makeSessionItem(
            kind: "user_message",
            id: "m-3",
            pos: 3,
            data: ["text": .string("새 질문")]
        )
        XCTAssertNil(DtoMapper.mapSessionFollowups(from: [followupsItem, userAfter]))

        let followupsAfter = makeSessionItem(
            kind: "followups",
            id: "fu-2",
            pos: 4,
            data: ["suggestions": .array([.object(["prompt": .string("최신 추천")])])]
        )
        let latest = DtoMapper.mapSessionFollowups(from: [followupsItem, userAfter, followupsAfter])
        XCTAssertEqual(latest?.itemId, "fu-2")
        XCTAssertEqual(latest?.suggestions.map(\.prompt), ["최신 추천"])
    }

    func testParsesRealtimeFollowupsItemAndClearsOnMessageCompleted() throws {
        var cursor = DeskRealtimeFrameParser.SessionCursor()
        let followupsFrame = Data("""
        {
          "type": "events",
          "events": [{
            "seq": 10,
            "type": "agent.item.completed",
            "payload": {
              "sessionId": "s-1",
              "turnId": "turn-1",
              "item": {
                "id": "fu-rt-1",
                "kind": "followups",
                "suggestions": [
                  { "prompt": "테스트 실행해 줘", "label": "테스트" },
                  { "prompt": "  " },
                  { "prompt": "PR 초안 만들어 줘" }
                ]
              }
            }
          }]
        }
        """.utf8)
        let events = DeskRealtimeFrameParser.parseSessionEvents(from: followupsFrame, sessionId: "s-1", cursor: &cursor)
        let updated = events.compactMap { event -> SessionFollowups? in
            if case .followupsUpdated("s-1", let f) = event { return f }
            return nil
        }.first
        XCTAssertEqual(updated?.itemId, "fu-rt-1")
        XCTAssertEqual(updated?.suggestions.map(\.prompt), ["테스트 실행해 줘", "PR 초안 만들어 줘"])

        let userFrame = Data("""
        {
          "type": "events",
          "events": [{
            "seq": 11,
            "type": "agent.item.completed",
            "payload": {
              "sessionId": "s-1",
              "turnId": "turn-2",
              "item": {
                "id": "m-rt-2",
                "kind": "user_message",
                "text": "새 입력"
              }
            }
          }]
        }
        """.utf8)
        let clearEvents = DeskRealtimeFrameParser.parseSessionEvents(from: userFrame, sessionId: "s-1", cursor: &cursor)
        XCTAssertTrue(clearEvents.contains { event in
            if case .changed(let sid) = event {
                return sid == "s-1"
            }
            return false
        })
    }

    func testFollowupsSettingsDecodeDefaults() throws {
        let empty = try JSONDecoder().decode(FollowupsSettingsDTO.self, from: Data("{}".utf8))
        XCTAssertEqual(empty.domain, FollowupsSettings(enabled: true, sendOnClick: false))

        let custom = try JSONDecoder().decode(FollowupsSettingsDTO.self, from: Data("""
        {"enabled": false, "sendOnClick": true}
        """.utf8))
        XCTAssertEqual(custom.domain, FollowupsSettings(enabled: false, sendOnClick: true))
    }

    func testVisibilityGuardsEnforceAllHideConditions() {
        let followups = SessionFollowups(
            itemId: "fu-1",
            suggestions: [
                FollowupSuggestion(prompt: "첫 추천"),
                FollowupSuggestion(prompt: "둘째 추천")
            ]
        )
        var base = ProjectSessionState(sessionId: "s-1")
        base.session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "테스트", status: "completed")
        base.followups = followups
        let enabled = FollowupsSettings(enabled: true, sendOnClick: false)

        let shown = base.visibleFollowupSuggestion(settings: enabled, canCompose: true)
        XCTAssertEqual(shown?.suggestion.prompt, "첫 추천")
        XCTAssertEqual(shown?.total, 2)

        XCTAssertNil(base.visibleFollowupSuggestion(settings: FollowupsSettings(enabled: false), canCompose: true))
        XCTAssertNil(base.visibleFollowupSuggestion(settings: enabled, canCompose: false))
        XCTAssertNil(base.visibleFollowupSuggestion(settings: enabled, canCompose: true, hasPendingApproval: true))
        XCTAssertNil(base.visibleFollowupSuggestion(settings: enabled, canCompose: true, hasPendingDecisionCard: true))

        var offline = base
        offline.isOffline = true
        XCTAssertNil(offline.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var unavailable = base
        unavailable.accessState = .unavailable(statusCode: 404, code: "not_found")
        XCTAssertNil(unavailable.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var sending = base
        sending.isSending = true
        XCTAssertNil(sending.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var running = base
        running.session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "테스트", status: "running")
        XCTAssertNil(running.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var archived = base
        archived.session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "테스트", status: "completed", archivedAt: "2026-12-26T00:00:00Z")
        XCTAssertNil(archived.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var draft = base
        draft.composerText = "작성 중"
        XCTAssertNil(draft.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var attached = base
        attached.attachments = [ChatAttachmentDraft(id: "a-1", name: "a.png", mimeType: "image/png", dataBase64: "AQ==", sizeBytes: 12)]
        XCTAssertNil(attached.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var question = base
        question.userQuestions = [
            SessionUserQuestion(
                id: "uq-1",
                requestId: "q-1",
                status: .pending,
                questions: [SessionQuestion(id: "p-1", prompt: "어떻게 할까요?")]
            )
        ]
        XCTAssertNil(question.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        var withQuote = base
        withQuote.attachedQuotes = [
            AttachedQuoteDraft(
                ref: QuoteRef(sessionId: "s-0", itemId: "i-0", contentRevision: 1, contentSha256: "abc"),
                previewText: "인용",
                speakerOrigin: "user",
                projectId: "p-1",
                visibilityScope: "project",
                createdAt: "2026-12-26T00:00:00Z",
                hostId: "host-a",
                sessionTitle: "이전 대화"
            )
        ]
        XCTAssertNil(withQuote.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        let choiceJson = #"[{"blockId":"c-1","fenceIndex":0,"block":{"kind":"choice_list","title":"선택","options":[{"id":"o-1","title":"예"},{"id":"o-2","title":"아니오"}]}}]"#
        let choiceMsg = ProjectSessionMessage(id: "m-choice", role: .assistant, content: "고르세요", genuiBlocksJson: choiceJson)
        let plainMsg = ProjectSessionMessage(id: "m-plain", role: .assistant, content: "완료했습니다")
        let userMsg = ProjectSessionMessage(id: "m-user", role: .user, content: "다음")

        XCTAssertTrue(ProjectSessionView.hasActiveDecisionCard(messages: [choiceMsg], submittedChoiceBlockIds: []))
        XCTAssertFalse(ProjectSessionView.hasActiveDecisionCard(messages: [choiceMsg], submittedChoiceBlockIds: ["m-choice"]))
        XCTAssertFalse(ProjectSessionView.hasActiveDecisionCard(messages: [choiceMsg, userMsg, plainMsg], submittedChoiceBlockIds: []))
        XCTAssertFalse(ProjectSessionView.hasActiveDecisionCard(messages: [choiceMsg, userMsg], submittedChoiceBlockIds: []))

        let staleTurnFollowup = SessionItemDTO(
            sessionId: "s-1",
            threadId: "th-1",
            turnId: "turn-old",
            position: 3,
            item: .object([
                "id": .string("fu-stale"),
                "kind": .string("followups"),
                "suggestions": .array([.object(["prompt": .string("옛 턴 추천")])])
            ]),
            createdAt: nil,
            updatedAt: nil
        )
        let newerMsg = SessionItemDTO(
            sessionId: "s-1",
            threadId: "th-1",
            turnId: "turn-new",
            position: 1,
            item: .object(["id": .string("m-new"), "kind": .string("assistant_message"), "text": .string("새 답변")]),
            createdAt: nil,
            updatedAt: nil
        )
        XCTAssertNil(DtoMapper.mapSessionFollowups(from: [newerMsg, staleTurnFollowup]))

        let reducer = ProjectSessionReducer()
        let dismissed = reducer.reduce(state: base, intent: .dismissFollowupSuggestion).state
        XCTAssertEqual(dismissed.dismissedFollowupItemId, "fu-1")
        XCTAssertNil(dismissed.visibleFollowupSuggestion(settings: enabled, canCompose: true))

        let newItem = reducer.reduce(
            state: dismissed,
            intent: .realtimeFollowupsUpdated(
                sessionId: "s-1",
                followups: SessionFollowups(itemId: "fu-2", suggestions: [FollowupSuggestion(prompt: "새 추천")])
            )
        ).state
        XCTAssertEqual(newItem.visibleFollowupSuggestion(settings: enabled, canCompose: true)?.suggestion.prompt, "새 추천")
    }

    func testCycleWrapsAndSendClearsFollowups() {
        let reducer = ProjectSessionReducer()
        var state = ProjectSessionState(sessionId: "s-1")
        state.session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "테스트", status: "completed")
        state.followups = SessionFollowups(
            itemId: "fu-1",
            suggestions: [
                FollowupSuggestion(prompt: "A"),
                FollowupSuggestion(prompt: "B"),
                FollowupSuggestion(prompt: "C")
            ]
        )

        let next = reducer.reduce(state: state, intent: .cycleFollowupSuggestion(delta: 1)).state
        XCTAssertEqual(next.followupIndex, 1)
        let prev = reducer.reduce(state: state, intent: .cycleFollowupSuggestion(delta: -1)).state
        XCTAssertEqual(prev.followupIndex, 2)

        var withDraft = next
        withDraft.composerText = "보낼 글"
        let sent = reducer.reduce(state: withDraft, intent: .sendMessage).state
        XCTAssertNil(sent.followups)
        XCTAssertEqual(sent.followupIndex, 0)
    }

    @MainActor
    func testFollowupSuggestionBarRendersAt320And375InLightAndDark() throws {
        struct ComposerHost: View {
            @FocusState private var focused: Bool
            @State private var text = ""
            let config: ComposerFollowupSuggestionConfig

            var body: some View {
                UnifiedChatComposer(
                    text: $text,
                    placeholder: "프로젝트 대화에 메시지 보내기",
                    compactPlaceholder: "메시지 입력",
                    isSending: false,
                    canSend: false,
                    isFocused: $focused,
                    followupSuggestion: config,
                    onSubmit: {}
                )
            }
        }
        let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_FOLLOWUP_DIR"]
        if let outDir {
            try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
        }
        let config = ComposerFollowupSuggestionConfig(
            suggestion: FollowupSuggestion(prompt: "변경된 테스트를 실행해서 회귀가 없는지 확인해 줘", label: "테스트"),
            index: 0,
            total: 3,
            sendOnClick: false,
            busy: false,
            onCycle: { _ in },
            onApply: { _ in },
            onDismiss: {}
        )
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            for width in [320, 375] {
                let view = ComposerHost(config: config)
                    .padding(AgentFlowSpace.u3)
                    .frame(width: CGFloat(width), alignment: .leading)
                    .background(palette.bg)
                    .environment(\.colorScheme, scheme)

                #if os(macOS)
                let hosting = NSHostingView(rootView: view)
                hosting.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                hosting.frame = NSRect(x: 0, y: 0, width: CGFloat(width), height: 400)
                hosting.layoutSubtreeIfNeeded()
                let fitting = hosting.fittingSize
                let targetHeight = max(fitting.height, 110)
                hosting.frame = NSRect(x: 0, y: 0, width: CGFloat(width), height: targetHeight)
                let window = NSWindow(
                    contentRect: hosting.frame,
                    styleMask: [.borderless],
                    backing: .buffered,
                    defer: false
                )
                window.appearance = hosting.appearance
                window.contentView = hosting
                hosting.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
                hosting.cacheDisplay(in: hosting.bounds, to: rep)
                XCTAssertEqual(Int(hosting.bounds.width), width)
                XCTAssertGreaterThan(Int(hosting.bounds.height), 80)
                if let outDir {
                    let themeName = scheme == .dark ? "dark" : "light"
                    let url = URL(fileURLWithPath: outDir).appendingPathComponent("followup-bar-\(themeName)-\(width).png")
                    let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                    try png.write(to: url)
                }
                #else
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2.0
                renderer.proposedSize = ProposedViewSize(width: CGFloat(width), height: nil)
                let image = try XCTUnwrap(renderer.cgImage)
                XCTAssertEqual(image.width, width * 2)
                XCTAssertGreaterThan(image.height, 80)
                #endif
            }
        }
    }
}
