@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class ScopedSnapshotDecodeTests: XCTestCase {
    private func scopedSnapshot() throws -> Data {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { dir.deleteLastPathComponent() }
        return try Data(contentsOf: dir.appendingPathComponent("design/fixtures/mobile-scope/scoped-snapshot.json"))
    }

    func testProjectLimitedSnapshotDecodesWithTheAllowedProjectIntact() throws {
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: scopedSnapshot())

        XCTAssertEqual(DtoMapper.mapRegisteredProjects(snapshot).map(\.id), ["pub-alpha"])
        XCTAssertEqual(snapshot.sessions?.count, 2)
        XCTAssertTrue(snapshot.sessions?.allSatisfy { $0.projectId == "pub-alpha" } ?? false)
        XCTAssertNotNil(snapshot.settings)
        XCTAssertFalse(snapshot.capabilities?.items?.isEmpty ?? true)

        let af = try XCTUnwrap(snapshot.af)
        let run = try XCTUnwrap(af.runs?.first)
        XCTAssertEqual(af.runs?.count, 1)
        XCTAssertEqual(run.project, "pub-alpha")
        XCTAssertEqual(af.cards?.map(\.run), [run.run])
        XCTAssertEqual(af.projects?.map(\.id), ["pub-alpha"])
        XCTAssertEqual(DtoMapper.mapAfRunStates(af).byRun.count, 1)
    }

    func testSmallerSnapshotReadersAcceptTheProjectLimitedSnapshot() throws {
        let data = try scopedSnapshot()
        let sessions = try JSONDecoder().decode(SnapshotSessionsDTO.self, from: data)
        XCTAssertEqual(sessions.sessions?.count, 2)
        XCTAssertNoThrow(try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: data))
    }
}
