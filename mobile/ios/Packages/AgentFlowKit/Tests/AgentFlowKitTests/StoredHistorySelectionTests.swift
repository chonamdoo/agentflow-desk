import AgentFlowAGUI
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class StoredHistorySelectionTests: XCTestCase {
    private let flat = #"{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}"#
    private let nodes = #"""
    [{"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["title","list"]},
    {"id":"title","component":"Text","text":"고르기"},{"id":"list","component":"List","children":["a"]},
    {"id":"a","component":"Row","children":["label","pick"]},{"id":"label","component":"Text","text":"A"},
    {"id":"pick","component":"ChoicePicker","optionId":"a"}]
    """#

    private var created: String { #"{"createSurface":{"surfaceId":"bot-form","components":\#(nodes)}}"# }
    private var history: String { #"{"kind":"choice_list","content":{"messages":[\#(created)]}}"# }

    private func stored(_ blocks: [String]) -> String {
        let entries = blocks.enumerated().map { #"{"blockId":"i:\#($0.offset)","fenceIndex":\#($0.offset),"block":\#($0.element)}"# }
        return "[" + entries.joined(separator: ",") + "]"
    }

    private func cores(_ blocks: [String]) -> [CoreGenUiBlock] {
        GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: stored(blocks), agentName: "봇")
    }

    func testCurrentStoredChoicesStaySelectable() {
        let current = cores([
            flat, #"{"kind":"choice_list","components":\#(nodes)}"#, #"{"kind":"choice_list","a2ui":{"components":\#(nodes)}}"#
        ])
        XCTAssertEqual(current.map(\.isReplayed), [false, false, false])
        XCTAssertEqual(current.map(\.isSelectable), [true, true, true])
        XCTAssertEqual(current.map { $0.selectableOption(id: "a")?.title }, ["A", "A", "A"])
        XCTAssertTrue(current.allSatisfy { $0.selectableOption(id: "missing") == nil })
    }

    func testReplayedHistoryKeepsItsOptionsButIsNeverSelectable() {
        let replayed = cores([
            history, #"{"kind":"choice_list","messages":[\#(created)]}"#, #"{"kind":"choice_list","content":[\#(created)]}"#,
            #"{"kind":"choice_list","a2ui":\#(created)}"#,
            #"{"messages":[\#(created),{"deleteSurface":{"surfaceId":"bot-form"}},\#(created)]}"#
        ])
        XCTAssertEqual(replayed.count, 5)
        for core in replayed {
            XCTAssertEqual(core.block.rawKind, "choice_list", core.id)
            XCTAssertEqual(core.block.options.map(\.id), ["a"], core.id)
            XCTAssertTrue(core.isReplayed, core.id)
            XCTAssertFalse(core.isSelectable, core.id)
            XCTAssertNil(core.selectableOption(id: "a"), core.id)
        }
    }

    func testOtherCardsAndRejectedHistoryAreNotSelectable() {
        let others = cores([
            #"{"kind":"form","title":"안건","fields":[{"id":"topic","label":"안건"}]}"#,
            #"{"messages":[\#(created),{"deleteSurface":{"surfaceId":"bot-form"}}]}"#
        ])
        XCTAssertEqual(others.map(\.block.rawKind), ["form", "a2ui_rejected:invalid_surface"])
        XCTAssertEqual(others.map(\.isSelectable), [false, false])
    }

    func testLiveHistoryFollowsTheServerStatus() throws {
        func live(_ status: String) throws -> GenUiBlock {
            let raw = #"{"status":"\#(status)","messages":[\#(created)]}"#
            let content = try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
            let item = AgUiActivityItem(id: "genui:saved", activityType: "genui", content: content, timestamp: 0)
            return try XCTUnwrap(GenUiActivityMapper.block(from: item, agentName: "봇"))
        }
        XCTAssertFalse(try live("open").isSubmitted)
        XCTAssertTrue(try live("submitted").isSubmitted)
        XCTAssertEqual(try live("open").options.map(\.id), ["a"])
    }

    #if canImport(AppKit)
    private typealias Height = @MainActor (ProjectSessionMessage, Bool) throws -> CGFloat

    @MainActor
    private func checkConfirm(height: Height) throws {
        func added(_ blocks: [String]) throws -> CGFloat {
            let fences = blocks.map { _ in "```a2ui\n{}\n```" }.joined(separator: "\n\n")
            let message = ProjectSessionMessage(
                id: "m-1", role: .assistant, content: "골라 주세요.\n\n" + fences, genuiBlocksJson: stored(blocks)
            )
            return try height(message, true) - height(message, false)
        }
        func rendered(_ source: String) throws -> CGFloat {
            let message = ProjectSessionMessage(
                id: "m-1", role: .assistant, content: "골라 주세요.\n\n" + source, genuiBlocksJson: stored([history])
            )
            return try height(message, false)
        }
        let legacy = try rendered("```a2ui\n{}\n```")
        let express = try rendered(#"<a2ui>root = Card(Text("다시 열기"))</a2ui>"#)
        XCTAssertEqual(express, legacy, accuracy: 0.5)
        let current = try added([flat])
        XCTAssertGreaterThan(current, 0)
        let replayed = try added([history])
        XCTAssertEqual(replayed, 0, accuracy: 0.5)
        let together = try added([flat, history])
        XCTAssertEqual(together, current, accuracy: 0.5)
    }

    @MainActor
    func testHomeReplyOffersConfirmOnlyForTheCurrentChoice() throws {
        try checkConfirm { message, canChoose in
            let reply = HomeAssistantProse(
                text: message.content, genuiBlocksJson: message.genuiBlocksJson, canChoose: canChoose,
                onSelectChoice: { _, optionId in XCTFail("\(optionId) was sent without a press") }
            )
            return NSHostingView(rootView: reply.fixedSize(horizontal: false, vertical: true).frame(width: 390)).fittingSize.height
        }
    }

    @MainActor
    func testProjectSessionOffersConfirmOnlyForTheCurrentChoice() throws {
        try checkConfirm { message, canChoose in
            let session = ProjectSessionSummary(
                id: "s1", projectId: "p1", title: "대화", status: "idle", archivedAt: canChoose ? nil : "2026-01-01T00:00:00Z"
            )
            let state = ProjectSessionState(sessionId: "s1", session: session, messages: [message])
            let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { effect, _ in
                if case .fetchSession = effect { return }
                XCTFail("\(effect) ran without a press")
            }
            let view = ProjectSessionView(sessionId: "s1", projectName: "", initialTitle: "", store: store)
            let size = NSSize(width: 390, height: 240)
            let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
            host.frame = NSRect(origin: .zero, size: size)
            let window = NSWindow(contentRect: host.frame, styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            defer {
                window.contentView = nil
                window.close()
            }
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.1))
            host.layoutSubtreeIfNeeded()
            return try XCTUnwrap(self.contentHeights(in: host).max())
        }
    }

    @MainActor
    private func contentHeights(in view: NSView) -> [CGFloat] {
        let own = (view as? NSScrollView)?.documentView.map { [$0.frame.height] } ?? []
        return own + view.subviews.flatMap { contentHeights(in: $0) }
    }
    #endif
}
