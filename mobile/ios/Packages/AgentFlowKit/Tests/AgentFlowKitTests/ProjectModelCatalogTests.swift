import Foundation
import XCTest
@testable import AgentFlowData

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

    func testSelectionFromAnotherComputerIsDropped() throws {
        let first = try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"one"}]}]}}"#)
        let second = try catalog(#"{"runner":{"providers":[{"id":"a","models":[{"id":"two"}]}]}}"#)
        let picked = try XCTUnwrap(first.choices.first)

        XCTAssertEqual(first.keeping(picked), picked)
        XCTAssertNil(second.keeping(picked))
        XCTAssertNil(second.keeping(nil))
    }
}
