import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class ComposerDirectoryQueryTests: XCTestCase {
    private typealias Query = ComposerDirectoryQuery

    func testSkillSelectionDoesNotReopenAfterTheSeparatingSpace() {
        XCTAssertEqual(Query.active(in: "/skill:rev", choosingSkill: false), .skill("rev"))
        let draft = Query.skill("rev").inserting("skill:review", in: "/skill:rev")
        XCTAssertEqual(draft, "/skill:review ")
        XCTAssertNil(Query.active(in: draft ?? "", choosingSkill: false))
        XCTAssertNil(Query.active(in: "계획 /rev", choosingSkill: false))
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

    func testMentionRowsReflectTheActualCandidateSource() {
        typealias Target = WorkspaceClient.ComposerDestination
        func options(_ target: Target?, title: Bool = true, canAttach: Bool = true) -> ComposerMentionOptions {
            ComposerMentionOptions(target: target, hasBotTitle: title, canAttach: canAttach)
        }
        XCTAssertEqual(options(nil).title, "봇 멘션")
        XCTAssertNil(options(nil, title: false).title)
        XCTAssertEqual(options(.home).title, "봇 · 파일 멘션")
        XCTAssertEqual(options(.home, canAttach: false).title, "봇 멘션")
        for target in [Target.project("p"), .session("s")] {
            XCTAssertEqual(options(target, canAttach: false).title, "파일 멘션")
            XCTAssertFalse(ComposerMentionOptions.showsBots(for: target))
        }
        XCTAssertNil(options(.bot("b"), canAttach: false).title)
    }

    func testWorkspaceFilesRequireASessionOrProject() {
        typealias Target = WorkspaceClient.ComposerDestination
        XCTAssertFalse(Target.home.hasFiles)
        XCTAssertFalse(Target.bot("bot").hasFiles)
        XCTAssertTrue(Target.project("project").hasFiles)
        XCTAssertTrue(Target.session("session").hasFiles)
    }
}
