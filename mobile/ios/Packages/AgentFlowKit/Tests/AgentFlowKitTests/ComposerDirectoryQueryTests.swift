import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

private struct StubComposerUsageRepository: ComposerUsageRepository {
    func fetchContextUsage(for scope: ComposerUsageScope) async throws -> ComposerUsage? { nil }
    func fetchCompletionCheckUsage(for scope: ComposerUsageScope) async throws -> CompletionCheckUsage? { nil }
}

final class ComposerDirectoryQueryTests: XCTestCase {
    private typealias Query = ComposerDirectoryQuery

    private func skills(_ names: [String]) -> [ComposerDirectoryEntry] {
        names.map { ComposerDirectoryEntry(name: $0, kind: .skill) }
    }

    func testExplicitSkillPreservesAnExistingMessage() {
        let draft = "첫 줄\n둘째 줄"
        XCTAssertEqual(Query.active(in: draft, choosingSkill: true), .skill(""))
        XCTAssertEqual(Query.skill("").inserting("review", in: draft), "/skill:review 첫 줄\n둘째 줄")
        XCTAssertEqual(Query.skill("").inserting("review", in: "@"), "/skill:review ")
        XCTAssertNil(Query.skill("").inserting("a b", in: draft))
        XCTAssertNil(Query.skill("").inserting("unsafe\ncommand", in: draft))
    }

    func testMentionTargetsTheFinalTokenAndKeepsQuotedFileNames() {
        XCTAssertEqual(Query.mention(in: "준비"), "준비 @")
        XCTAssertEqual(Query.mention(in: "준비 @r"), "준비 @r")
        XCTAssertEqual(Query.active(in: "준비 @r", choosingSkill: false), .file("r"))
        XCTAssertEqual(Query.file("r").inserting("report 1.txt", in: "준비 @r"), "준비 @\"report 1.txt\" ")
        XCTAssertNil(Query.file("r").inserting("report.txt", in: "준비 @s"))
        XCTAssertNil(Query.active(in: "user@example.com", choosingSkill: false))
        XCTAssertNil(Query.file("").inserting("file\n@bot", in: "@"))
    }

    @MainActor
    func testDirectoryCacheReusesSameTargetAndClearsOnSourceScopeChange() throws {
        let hostA = RemoteHostProfile(
            id: "https://desk-a.tail.ts.net",
            label: "Desk A",
            baseURL: try XCTUnwrap(URL(string: "https://desk-a.tail.ts.net")),
            scope: .standard
        )
        let hostB = RemoteHostProfile(
            id: "https://desk-b.tail.ts.net",
            label: "Desk B",
            baseURL: try XCTUnwrap(URL(string: "https://desk-b.tail.ts.net")),
            scope: .standard
        )
        let scopeA = ComposerDirectorySuggestions.CacheScope(profile: hostA, generation: 1)
        let scopeRelogin = ComposerDirectorySuggestions.CacheScope(profile: hostA, generation: 2)
        let scopeB = ComposerDirectorySuggestions.CacheScope(profile: hostB, generation: 1)
        let requestA = ComposerDirectorySuggestions.Request(
            target: .project("proj-1"),
            profile: hostA,
            generation: 1,
            skills: true,
            retry: 0
        )
        var state = ComposerDirectorySuggestions.DirectoryState()
        var fetchCount = 0

        if state.begin(requestA, scope: scopeA) {
            fetchCount += 1
            state.finish(skills(["review", "plan"]), for: requestA)
        }
        XCTAssertEqual(fetchCount, 1)
        XCTAssertEqual(state.entries, skills(["review", "plan"]))
        XCTAssertEqual(state.loaded, requestA)

        XCTAssertFalse(state.begin(nil, scope: scopeA))
        XCTAssertTrue(state.entries.isEmpty)

        XCTAssertTrue(state.begin(requestA, scope: scopeA))
        XCTAssertEqual(state.entries, skills(["review", "plan"]))
        XCTAssertEqual(state.loaded, requestA)
        fetchCount += 1
        state.finish(skills(["review", "plan", "ship"]), for: requestA)
        XCTAssertEqual(fetchCount, 2)
        XCTAssertEqual(state.entries, skills(["review", "plan", "ship"]))
        XCTAssertEqual(state.loaded, requestA)

        state.syncScope(scopeRelogin)
        XCTAssertTrue(state.entries.isEmpty)
        XCTAssertNil(state.loaded)
        state.finish(skills(["stale-a"]), for: requestA)
        XCTAssertTrue(state.entries.isEmpty)

        let expiredSource = ComposerUsageSource(profile: hostA, repository: StubComposerUsageRepository(), workspace: nil, generation: 2)
        let expiredScope = ComposerDirectorySuggestions.cacheScope(for: expiredSource)
        XCTAssertNil(expiredScope)
        state.syncScope(expiredScope)
        XCTAssertTrue(state.entries.isEmpty)
        XCTAssertNil(state.loaded)

        let requestRelogin = ComposerDirectorySuggestions.Request(
            target: .project("proj-1"),
            profile: hostA,
            generation: 2,
            skills: true,
            retry: 0
        )
        XCTAssertTrue(state.begin(requestRelogin, scope: scopeRelogin))
        XCTAssertTrue(state.entries.isEmpty)
        fetchCount += 1
        state.finish(skills(["deploy"]), for: requestRelogin)
        XCTAssertEqual(fetchCount, 3)
        XCTAssertEqual(state.entries, skills(["deploy"]))

        let requestB = ComposerDirectorySuggestions.Request(
            target: .project("proj-1"),
            profile: hostB,
            generation: 1,
            skills: true,
            retry: 0
        )
        XCTAssertTrue(state.begin(requestB, scope: scopeB))
        XCTAssertTrue(state.entries.isEmpty)
        fetchCount += 1
        state.finish(skills(["other-host"]), for: requestB)
        XCTAssertEqual(fetchCount, 4)
        XCTAssertEqual(state.entries, skills(["other-host"]))
    }
}
