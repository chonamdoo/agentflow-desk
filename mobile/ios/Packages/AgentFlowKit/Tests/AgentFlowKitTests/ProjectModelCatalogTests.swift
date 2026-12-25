import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class ProjectModelCatalogTests: XCTestCase {
    private func catalog(_ json: String) throws -> ProjectModelCatalog {
        try JSONDecoder().decode(ProjectModelCatalog.self, from: Data(json.utf8))
    }

    func testListsModelsOfAnyProviderWithoutAConversation() throws {
        let value = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true}],"runner":{"providers":[{"id":"never-seen","capabilities":{"discoveryStatus":"live"},"models":[{"id":"big","resolvedId":"big-2","label":"Big","efforts":["low","high"]},{"id":"other","resolvedId":"big-2","label":"Twice"},{"id":"small"}]}]}}"#)

        XCTAssertEqual(value.choices.map(\.model), ["big-2", "small"])
        XCTAssertEqual(value.choices.map(\.label), ["Big", "small"])
        XCTAssertEqual(value.choices.map(\.provider), ["never-seen", "never-seen"])
        XCTAssertEqual(value.choices.map(\.providerName), ["처음 보는 도구", "처음 보는 도구"])
        XCTAssertEqual(value.choices.first?.efforts, ["low", "high"])
        XCTAssertTrue(value.gaps.isEmpty)
    }

    func testProviderWithoutAModelListSaysWhy() throws {
        let value = try catalog(#"{"providers":[{"id":"local-llm","displayName":"로컬 LLM","enabled":true},{"id":"wait","enabled":true},{"id":"broken","enabled":true},{"id":"off","enabled":false}],"runner":{"providers":[{"id":"wait","capabilities":{"discoveryStatus":"pending"},"models":[]},{"id":"broken","capabilities":{"discoveryStatus":"failed","discoveryError":"no socket"},"models":[]}]}}"#)

        XCTAssertTrue(value.choices.isEmpty)
        XCTAssertEqual(value.gaps.map(\.id), ["local-llm", "wait", "broken", "off"])
        XCTAssertEqual(value.gaps.map(\.name), ["로컬 LLM", "wait", "broken", "off"])
        XCTAssertEqual(value.gaps.map(\.reason), [
            "연결된 컴퓨터가 이 프로바이더의 모델 목록을 주지 않습니다.",
            "모델 목록을 아직 읽는 중입니다. 잠시 뒤 다시 열어 주세요.",
            "연결된 컴퓨터가 모델 목록을 읽지 못했습니다. (no socket)",
            "연결된 컴퓨터에서 꺼 둔 프로바이더입니다."
        ])
    }

    func testAProviderThatOnlyRefreshesByHandDoesNotClaimItIsStillBeingRead() throws {
        let value = try catalog(#"{"providers":[{"id":"hand","enabled":true,"modelRefresh":"manual"},{"id":"auto","enabled":true,"modelRefresh":"background"}],"runner":{"providers":[{"id":"hand","capabilities":{"discoveryStatus":"pending"},"models":[]},{"id":"auto","capabilities":{"discoveryStatus":"pending"},"models":[]}]}}"#)

        XCTAssertEqual(value.gaps.map(\.reason), [
            "연결된 컴퓨터가 아직 모델 목록을 읽지 않았습니다. 컴퓨터에서 모델을 다시 불러온 뒤 다시 열어 주세요.",
            "모델 목록을 아직 읽는 중입니다. 잠시 뒤 다시 열어 주세요."
        ])
    }

    func testAnEmptyResolvedIdKeepsTheModelAndAnEmptyErrorAddsNoBrackets() throws {
        let value = try catalog(#"{"runner":{"providers":[{"id":"local-llm","models":[{"id":"llama3","resolvedId":""}]},{"id":"broken","capabilities":{"discoveryStatus":"failed","discoveryError":""},"models":[]}]}}"#)

        XCTAssertEqual(value.choices.map(\.model), ["llama3"])
        XCTAssertEqual(value.gaps.map(\.reason), ["연결된 컴퓨터가 모델 목록을 읽지 못했습니다."])
    }

    private func source(_ computer: String, project: String = "p1") -> ProjectDefaultModelSource {
        let host = RemoteHostProfile(id: computer, label: computer, baseURL: URL(fileURLWithPath: "/\(computer)"), environmentId: computer)
        let state = ConnectionState(profiles: [host], activeProfileId: host.id)
        return ProjectDefaultModelSource(request: WorkspaceRequest(state), projectID: project, conversation: nil)
    }

    private func picked(_ form: inout ProjectDefaultModelForm, on source: ProjectDefaultModelSource) throws {
        let listed = try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"one","efforts":["high"]}]}]}}"#)
        form.begin(source)
        form.finish(listed, for: source)
        form.choice = listed.choices.first
        form.effort = "high"
    }

    func testAnotherComputerOrProjectStartsWithNothingSelected() throws {
        for next in [source("beta"), source("alpha", project: "p2")] {
            var form = ProjectDefaultModelForm()
            let first = source("alpha")
            try picked(&form, on: first)
            XCTAssertTrue(form.canSave(for: first))
            XCTAssertFalse(form.canSave(for: next))
            let listed = try XCTUnwrap(form.catalog)

            form.begin(next)
            form.finish(listed, for: first)

            XCTAssertNil(form.catalog)
            XCTAssertNil(form.choice)
            XCTAssertNil(form.effort)
            XCTAssertTrue(form.loading)
            XCTAssertFalse(form.canSave(for: next))
        }
    }

    func testNothingCanBeSavedWhileReadingOrAfterAFailure() throws {
        var form = ProjectDefaultModelForm()
        let first = source("alpha")
        try picked(&form, on: first)

        form.begin(first)
        XCTAssertFalse(form.canSave(for: first))
        form.finish(nil, for: first)

        XCTAssertNil(form.choice)
        XCTAssertNil(form.effort)
        XCTAssertFalse(form.loading)
        XCTAssertFalse(form.canSave(for: first))
        form.reset = true
        XCTAssertTrue(form.canSave(for: first))
        form.begin(source("beta"))
        XCTAssertFalse(form.reset)
    }

    func testTheEffortGoesAwayWithAModelThatIsNoLongerListed() throws {
        var form = ProjectDefaultModelForm()
        let first = source("alpha")
        try picked(&form, on: first)

        form.begin(first)
        form.finish(try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"two"}]}]}}"#), for: first)

        XCTAssertNil(form.choice)
        XCTAssertNil(form.effort)
    }

    func testSelectionFromAnotherComputerIsDropped() throws {
        let first = try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"one"}]}]}}"#)
        let second = try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"two"}]}]}}"#)
        let picked = try XCTUnwrap(first.choices.first)

        XCTAssertEqual(first.keeping(picked), picked)
        XCTAssertNil(second.keeping(picked))
        XCTAssertNil(second.keeping(nil))
    }

    func testRefreshingAnUnknownProviderUpdatesOnlyThatProviderAndKeepsOthers() throws {
        let initial = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true,"modelRefresh":"manual"},{"id":"other-tool","displayName":"다른 도구","enabled":true},{"id":"off-tool","displayName":"꺼진 도구","enabled":false}],"runner":{"providers":[{"id":"never-seen","capabilities":{"discoveryStatus":"pending"},"models":[]},{"id":"other-tool","capabilities":{"discoveryStatus":"live"},"models":[{"id":"m-old","label":"Old"}]}]}}"#)
        XCTAssertEqual(initial.providers.map(\.id), ["never-seen", "other-tool"])

        let updated = initial.applying(
            ProjectModelCatalog.RefreshResult(
                id: "never-seen",
                models: [.init(id: "m-new", resolvedId: "m-new-2", label: "New", efforts: ["high"])],
                status: "live"
            )
        )

        XCTAssertEqual(updated.choices.map(\.provider), ["other-tool", "never-seen"])
        XCTAssertEqual(updated.choices.map(\.model), ["m-old", "m-new-2"])
        XCTAssertEqual(updated.choices.last?.providerName, "처음 보는 도구")
        XCTAssertEqual(updated.choices.last?.efforts, ["high"])
        XCTAssertEqual(updated.gaps.map(\.id), ["off-tool"])
    }

    func testFailedRefreshKeepsPreviousModelsAndReportsTheWebCopyReason() throws {
        var form = ProjectDefaultModelForm()
        let first = source("alpha")
        let initial = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true}],"runner":{"providers":[{"id":"never-seen","models":[{"id":"m1","efforts":["high"]}]}]}}"#)
        form.begin(first)
        form.finish(initial, for: first)
        form.choice = initial.choices.first
        form.effort = "high"

        XCTAssertEqual(form.refreshButtonTitle, "처음 보는 도구 모델 다시 불러오기")
        let targets = try XCTUnwrap(form.beginRefresh(for: first))
        XCTAssertEqual(targets.map(\.id), ["never-seen"])
        XCTAssertTrue(form.refreshing)
        XCTAssertEqual(form.refreshButtonTitle, "불러오는 중…")
        XCTAssertNil(form.beginRefresh(for: first))
        XCTAssertFalse(form.canSave(for: first))

        form.finishRefresh(
            results: [(targets[0], .success(.init(id: "never-seen", models: [], status: "failed", error: "CLI missing")))],
            reloaded: nil,
            for: first
        )
        XCTAssertFalse(form.refreshing)
        XCTAssertEqual(form.catalog, initial)
        XCTAssertEqual(form.choice, initial.choices.first)
        XCTAssertEqual(form.effort, "high")
        XCTAssertTrue(form.canSave(for: first))
        XCTAssertEqual(form.refreshNotices, [
            ProjectModelRefreshNotice(
                id: "never-seen",
                failed: true,
                title: "처음 보는 도구 모델 목록을 다시 불러오지 못했어요",
                detail: "CLI missing"
            )
        ])

        let retry = try XCTUnwrap(form.beginRefresh(for: first))
        form.finishRefresh(
            results: [(retry[0], .success(.init(id: "never-seen", models: [], status: "failed", error: "   ")))],
            reloaded: nil,
            for: first
        )
        XCTAssertNil(form.refreshNotices.first?.detail)
    }

    func testRefreshSuccessReplacesModelsAndShowsWebCopyNotice() throws {
        var form = ProjectDefaultModelForm()
        let first = source("alpha")
        let initial = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true}],"runner":{"providers":[{"id":"never-seen","models":[{"id":"m1","efforts":["high"]}]}]}}"#)
        form.begin(first)
        form.finish(initial, for: first)
        form.choice = initial.choices.first
        form.effort = "high"

        let targets = try XCTUnwrap(form.beginRefresh(for: first))
        form.finishRefresh(
            results: [(targets[0], .success(.init(id: "never-seen", models: [.init(id: "m2", label: "M2")], status: "live")))],
            reloaded: nil,
            for: first
        )

        XCTAssertEqual(form.catalog?.choices.map(\.model), ["m2"])
        XCTAssertNil(form.choice)
        XCTAssertNil(form.effort)
        XCTAssertEqual(form.refreshNotices, [
            ProjectModelRefreshNotice(
                id: "never-seen",
                failed: false,
                title: "처음 보는 도구 모델 목록을 다시 불러왔어요.",
                detail: nil
            )
        ])
    }

    func testLateRefreshFromAnotherComputerOrProjectIsDropped() throws {
        var form = ProjectDefaultModelForm()
        let first = source("alpha")
        let second = source("beta")
        let initial = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true}],"runner":{"providers":[{"id":"never-seen","models":[{"id":"m1"}]}]}}"#)
        form.begin(first)
        form.finish(initial, for: first)
        let targets = try XCTUnwrap(form.beginRefresh(for: first))

        form.begin(second)
        form.finishRefresh(
            results: [(targets[0], .success(.init(id: "never-seen", models: [.init(id: "m2")], status: "live")))],
            reloaded: nil,
            for: first
        )

        XCTAssertNil(form.catalog)
        XCTAssertTrue(form.refreshNotices.isEmpty)
        XCTAssertFalse(form.refreshing)
        XCTAssertTrue(form.loading)
    }
}

#if os(macOS)
extension ProjectModelCatalogTests {
    func testAProjectWithAConversationReadsItsModelListAndOneWithoutReadsTheComputerList() async throws {
        let desk = try await ScreenActionDesk()
        let providers = ["claude", "codex", "agy", "local-llm"]
        let rows = providers.map { #"{"accountId":"host:\#($0)","provider":"\#($0)","model":"m-\#($0)","label":"M \#($0)"}"# }
        desk.server.reply("GET /api/sessions/s1/chat-models", #"{"models":[\#(rows.joined(separator: ","))]}"#)
        desk.server.reply("GET /api/snapshot", #"{"runner":{"providers":[{"id":"claude","models":[{"id":"cached"}]}]}}"#)
        let client = desk.repository.workspace(for: desk.profile)

        let talked = try await client.projectModelCatalog(conversation: "s1")
        XCTAssertEqual(talked.choices.map(\.provider), providers)
        XCTAssertEqual(talked.choices.map(\.model), providers.map { "m-\($0)" })
        XCTAssertEqual(desk.server.requests("GET /api/snapshot"), [])

        let fresh = try await client.projectModelCatalog(conversation: nil)
        XCTAssertEqual(fresh.choices.map(\.model), ["cached"])
        XCTAssertEqual(desk.server.requests("GET /api/sessions/s1/chat-models").count, 1)
    }

    func testRefreshModelsPostsForUnknownProviderKeepsPartialFailureAndBlocksReadonly() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(
            "POST /api/providers/never-seen/refresh-models",
            #"{"id":"never-seen","models":[{"id":"m1","resolvedId":"m1-r","label":"M1","efforts":["low"]}],"status":"live","error":null,"fetchedAt":"2026-12-25T00:00:00Z"}"#
        )
        desk.server.reply(
            "POST /api/providers/other-tool/refresh-models",
            #"{"id":"other-tool","models":[],"status":"failed","error":"no socket","fetchedAt":null}"#
        )
        let targets = [
            ProjectModelCatalog.ProviderTarget(id: "never-seen", name: "처음 보는 도구"),
            ProjectModelCatalog.ProviderTarget(id: "other-tool", name: "다른 도구")
        ]
        let outcome = await ProjectDefaultModelRefresher.refresh(
            targets: targets,
            client: desk.repository.workspace(for: desk.profile),
            conversation: nil
        )

        XCTAssertFalse(outcome.unauthorized)
        XCTAssertNil(outcome.reloaded)
        XCTAssertEqual(desk.server.requests("GET /api/snapshot"), [])
        XCTAssertEqual(desk.server.requests("POST /api/providers/never-seen/refresh-models").count, 1)
        XCTAssertEqual(desk.server.requests("POST /api/providers/other-tool/refresh-models").count, 1)
        XCTAssertEqual(outcome.results.map(\.target.id), ["never-seen", "other-tool"])

        let readonlyDesk = try await ScreenActionDesk(scope: .readonly)
        let readonlyClient = readonlyDesk.repository.workspace(for: readonlyDesk.profile)
        do {
            _ = try await readonlyClient.refreshModels("never-seen")
            XCTFail("읽기 전용 연결에서 모델 새로 받기가 통과하면 안 됩니다.")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertEqual(readonlyDesk.server.requests("POST /api/providers/never-seen/refresh-models"), [])
    }

    @MainActor
    func testRefreshButtonRespectsReadonlyBusyStateAndMinimumTouchTarget() throws {
        let loaded = try catalog(#"{"providers":[{"id":"never-seen","displayName":"처음 보는 도구","enabled":true}],"runner":{"providers":[{"id":"never-seen","capabilities":{"discoveryStatus":"pending"},"models":[]}]}}"#)
        var tapped = 0

        let active = HostedScreen(
            VStack {
                ProjectDefaultModelRows(
                    catalog: loaded,
                    choice: .constant(nil),
                    effort: .constant(nil),
                    refreshTitle: "처음 보는 도구 모델 다시 불러오기",
                    refreshing: false,
                    onRefresh: { tapped += 1 }
                )
            }
        )
        defer { active.close() }
        let frame = try XCTUnwrap(active.frame("project-model-refresh"))
        XCTAssertGreaterThanOrEqual(frame.height, 44)
        XCTAssertEqual((active.element("project-model-refresh") as AnyObject?)?.accessibilityRole?(), .button)
        XCTAssertTrue(active.isEnabled("project-model-refresh"))
        XCTAssertTrue(active.press("project-model-refresh"))
        XCTAssertEqual(tapped, 1)

        let busy = HostedScreen(
            VStack {
                ProjectDefaultModelRows(
                    catalog: loaded,
                    choice: .constant(nil),
                    effort: .constant(nil),
                    refreshTitle: "불러오는 중…",
                    refreshing: true,
                    onRefresh: { tapped += 1 }
                )
            }
        )
        defer { busy.close() }
        XCTAssertNotNil(busy.element("project-model-refresh"))
        XCTAssertFalse(busy.isEnabled("project-model-refresh"))
        XCTAssertFalse(busy.press("project-model-refresh"))
        XCTAssertEqual(tapped, 1)

        let readonly = HostedScreen(
            VStack {
                ProjectDefaultModelRows(
                    catalog: loaded,
                    choice: .constant(nil),
                    effort: .constant(nil),
                    onRefresh: nil
                )
            }
        )
        defer { readonly.close() }
        XCTAssertNil(readonly.element("project-model-refresh"))
    }
}
#endif
