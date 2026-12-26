@testable import AgentFlowAGUI
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

final class NaraInlineReportTests: XCTestCase {
    private func fixturesRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        return url.appendingPathComponent("design/fixtures/inline-reports/v1", isDirectory: true)
    }

    private func loadFixtureObject(_ filename: String) throws -> [String: Any] {
        let data = try Data(contentsOf: fixturesRoot().appendingPathComponent(filename))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func encodeGenuiBlocksJson(_ wireObject: [String: Any]) throws -> String {
        let blocks = try XCTUnwrap(wireObject["genuiBlocks"])
        let data = try JSONSerialization.data(withJSONObject: blocks, options: [])
        return String(decoding: data, as: UTF8.self)
    }

    func testFixture01CompleteReportParsesFourSectionsAndPreservesBarBps() throws {
        let fixture = try loadFixtureObject("01-complete-report.json")
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let json = try encodeGenuiBlocksJson(wire)
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "어시스턴트")
        let partitioned = NaraInlineReportParser.partition(cores)
        XCTAssertTrue(partitioned.others.isEmpty)
        XCTAssertEqual(partitioned.reports.count, 4)

        guard case .kpi(let kpiSource, let kpiAsOf, let kpiItems)? = partitioned.reports[0].block.inlineReport else {
            return XCTFail("Expected KPI report at index 0")
        }
        XCTAssertEqual(kpiSource, "동일 조건의 회귀 시험(설계 예시)")
        XCTAssertNotNil(kpiAsOf)
        XCTAssertEqual(kpiItems.count, 2)
        XCTAssertEqual(kpiItems[0].delta, -40)
        XCTAssertEqual(kpiItems[0].deltaPct, -33.3)
        XCTAssertEqual(kpiItems[1].deltaPct, 50.0)

        guard case .comparison(_, _, let unit, let compBps, let compItems)? = partitioned.reports[1].block.inlineReport else {
            return XCTFail("Expected comparison report at index 1")
        }
        XCTAssertEqual(unit, "ms")
        XCTAssertEqual(compBps, [10000, 6667])
        XCTAssertEqual(compItems.map(\.barBps), [10000, 6667])

        guard case .progress(_, _, let progBps, let progItems)? = partitioned.reports[2].block.inlineReport else {
            return XCTFail("Expected progress report at index 2")
        }
        XCTAssertEqual(progBps, [7500])
        XCTAssertEqual(progItems[0].display, "6/8 · 75%")
        XCTAssertFalse(progItems[0].isComplete)

        guard case .table? = partitioned.reports[3].block.inlineReport else {
            return XCTFail("Expected table report at index 3")
        }
        XCTAssertEqual(partitioned.reports[3].block.columns, ["항목", "변경 전", "변경 후"])
        XCTAssertEqual(partitioned.reports[3].block.rows.count, 2)
    }

    func testFixture02ZeroValuesKeepZeroDistinctFromMissingBaseline() throws {
        let fixture = try loadFixtureObject("02-zero-values.json")
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: try encodeGenuiBlocksJson(wire), agentName: "어시스턴트")
        XCTAssertEqual(cores.count, 2)

        guard case .kpi(_, _, let items)? = cores[0].block.inlineReport else {
            return XCTFail("Expected KPI report")
        }
        XCTAssertEqual(items[0].value, 0)
        XCTAssertEqual(items[0].baseline, 0)
        XCTAssertEqual(items[0].delta, 0)
        XCTAssertNil(items[0].deltaPct)
        XCTAssertEqual(items[1].value, 0)
        XCTAssertNil(items[1].baseline)
        XCTAssertNil(items[1].delta)
        XCTAssertNil(items[1].deltaPct)

        guard case .comparison(_, _, _, let barBps, _)? = cores[1].block.inlineReport else {
            return XCTFail("Expected comparison report")
        }
        XCTAssertEqual(barBps, [0, 0])
    }

    func testFixture03ProgressBoundariesPreventEarlyHundredPercent() throws {
        let fixture = try loadFixtureObject("03-progress-boundaries.json")
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: try encodeGenuiBlocksJson(wire), agentName: "어시스턴트")
        XCTAssertEqual(cores.count, 1)

        guard case .progress(_, _, let barBps, let items)? = cores[0].block.inlineReport else {
            return XCTFail("Expected progress report")
        }
        XCTAssertEqual(barBps, [0, 10000, 9990, 9999])
        XCTAssertEqual(items.map(\.display), ["0/10 · 0%", "10/10 · 100%", "999/1000 · 99.9%", "99999/100000 · 99.99%"])
        XCTAssertFalse(items[2].isComplete)
        XCTAssertFalse(items[3].isComplete)
        XCTAssertFalse(items[2].display.contains("100%"))
        XCTAssertFalse(items[3].display.contains("100%"))
    }

    func testFixture04TableLimitsEnforceBudgetAndBounds() throws {
        let fixture = try loadFixtureObject("04-table-limits.json")
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let json = try encodeGenuiBlocksJson(wire)
        XCTAssertLessThanOrEqual(json.utf8.count, NaraInlineReportContract.maxCompiledBlocksBytes)

        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "어시스턴트")
        XCTAssertEqual(cores.count, 1)
        guard case .table? = cores[0].block.inlineReport else {
            return XCTFail("Expected valid table report for 04-table-limits")
        }
        XCTAssertEqual(cores[0].block.columns.count, 6)
        XCTAssertEqual(cores[0].block.rows.count, 12)
        for row in cores[0].block.rows {
            XCTAssertEqual(row.count, 6)
            for cell in row {
                XCTAssertLessThanOrEqual(cell.unicodeScalars.count, NaraInlineReportContract.maxCellChars)
            }
        }
    }

    func testFixture05HostileInputsAreRejectedWhileBenignConfirmCellPasses() throws {
        let fixture = try loadFixtureObject("05-hostile-input.json")
        let cases = try XCTUnwrap(fixture["cases"] as? [[String: Any]])
        XCTAssertFalse(cases.isEmpty)
        for testCase in cases {
            let caseId = try XCTUnwrap(testCase["caseId"] as? String)
            let inputObj = try XCTUnwrap(testCase["input"])
            let inputData = try JSONSerialization.data(withJSONObject: inputObj, options: [])
            let expectedOk = try XCTUnwrap(testCase["expectedOk"] as? Bool)
            let result = NaraInlineReportParser.validateInput(rawJson: inputData)
            XCTAssertEqual(result.ok, expectedOk, "caseId=\(caseId)")
            if !expectedOk, let expectedCode = testCase["expectedErrorCode"] as? String {
                XCTAssertEqual(result.errorCode, expectedCode, "caseId=\(caseId)")
            }
        }
    }

    func testFixture06InvalidNumbersAndOversizedInputsAreRejected() throws {
        let fixture = try loadFixtureObject("06-invalid-numbers.json")
        let cases = try XCTUnwrap(fixture["cases"] as? [[String: Any]])
        XCTAssertFalse(cases.isEmpty)
        for testCase in cases {
            let caseId = try XCTUnwrap(testCase["caseId"] as? String)
            let inputObj = try XCTUnwrap(testCase["input"])
            let inputData = try JSONSerialization.data(withJSONObject: inputObj, options: [])
            let expectedOk = try XCTUnwrap(testCase["expectedOk"] as? Bool)
            let expectedCode = testCase["expectedErrorCode"] as? String
            let result = NaraInlineReportParser.validateInput(rawJson: inputData)
            XCTAssertEqual(result.ok, expectedOk, "caseId=\(caseId)")
            XCTAssertEqual(result.errorCode, expectedCode, "caseId=\(caseId)")
        }
    }

    func testFixture07ReplayDeduplicatesByBlockId() throws {
        let fixture = try loadFixtureObject("07-replay.json")
        let persisted = try XCTUnwrap(fixture["persistedMessage"] as? [String: Any])
        let persistedBlocks = try XCTUnwrap(persisted["genuiBlocks"] as? [[String: Any]])
        let events = try XCTUnwrap(fixture["events"] as? [[String: Any]])
        var combined = persistedBlocks
        for event in events {
            let payload = try XCTUnwrap(event["payload"] as? [String: Any])
            let item = try XCTUnwrap(payload["item"] as? [String: Any])
            let eventBlocks = (item["genuiBlocks"] as? [[String: Any]]) ?? []
            combined.append(contentsOf: eventBlocks)
        }
        let data = try JSONSerialization.data(withJSONObject: combined, options: [])
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: String(decoding: data, as: UTF8.self), agentName: "어시스턴트")
        let partitioned = NaraInlineReportParser.partition(cores)
        XCTAssertEqual(partitioned.reports.count, persistedBlocks.count)
    }

    func testFixture08LegacyMixedHistoryKeepsTurnsDistinct() throws {
        let fixture = try loadFixtureObject("08-legacy-mixed-history.json")
        let items = try XCTUnwrap(fixture["items"] as? [[String: Any]])
        XCTAssertEqual(items.count, 2)
        let firstPartition = NaraInlineReportParser.partition(
            GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: try encodeGenuiBlocksJson(items[0]), agentName: "어시스턴트")
        )
        let secondPartition = NaraInlineReportParser.partition(
            GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: try encodeGenuiBlocksJson(items[1]), agentName: "어시스턴트")
        )
        XCTAssertTrue(firstPartition.reports.isEmpty)
        XCTAssertFalse(firstPartition.others.isEmpty)
        XCTAssertFalse(secondPartition.reports.isEmpty)
        XCTAssertTrue(secondPartition.others.isEmpty)
    }

    func testFixture09UnknownPresentationAndRoleFallbackSafelyToTable() throws {
        let fixture = try loadFixtureObject("09-unknown-version.json")
        let cases = try XCTUnwrap(fixture["cases"] as? [[String: Any]])
        XCTAssertEqual(cases.count, 2)
        for testCase in cases {
            let wire = try XCTUnwrap(testCase["wire"] as? [String: Any])
            let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: try encodeGenuiBlocksJson(wire), agentName: "어시스턴트")
            let partitioned = NaraInlineReportParser.partition(cores)
            XCTAssertEqual(partitioned.reports.count, 1)
            XCTAssertNil(partitioned.reports[0].block.inlineReport)
            XCTAssertEqual(partitioned.reports[0].block.rawKind, "table")
            XCTAssertFalse(partitioned.reports[0].block.columns.isEmpty)
            XCTAssertFalse(partitioned.reports[0].block.rows.isEmpty)
        }
    }

    func testCapabilitiesDefaultToDisabledForInlineReports() {
        XCTAssertFalse(PhaseBServerCapabilities.unavailable.supportsInlineReports)
        let resolvedDisabled = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsInlineReports: .unavailable(reason: "disabled")]
        )
        XCTAssertFalse(resolvedDisabled.supportsInlineReports)
        let resolvedAvailable = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsInlineReports: .available]
        )
        XCTAssertTrue(resolvedAvailable.supportsInlineReports)
    }

    func testEarlyHundredPercentRejectedInDirectReportParse() {
        let block: [String: JsonValue] = [
            "kind": .string("table"),
            "title": .string("진행률"),
            "columns": .array([.string("항목"), .string("진행")]),
            "rows": .array([.array([.string("작업"), .string("999/1000 · 100%")])])
        ]
        let a2ui: [String: JsonValue] = [
            "version": .string("1.0"),
            "catalogId": .string("agentflow.a2ui.v1"),
            "components": .array([.object(["id": .string("root"), "component": .string("Card")])]),
            "dataModel": .object([
                "report": .object([
                    "role": .string("progress"),
                    "source": .string("테스트"),
                    "barBps": .array([.int(10000)]),
                    "items": .array([
                        .object([
                            "label": .string("작업"),
                            "current": .int(999),
                            "total": .int(1000),
                            "barBps": .int(10000),
                            "display": .string("999/1000 · 100%"),
                            "isComplete": .bool(false)
                        ])
                    ])
                ])
            ])
        ]
        XCTAssertNil(
            NaraInlineReportParser.parseReport(
                presentation: "report.v1",
                topLevelKeys: ["blockId", "presentation", "block", "a2ui"],
                block: block,
                a2ui: a2ui
            )
        )
    }

    func testFormatAsOfIncludesYearAndLocalizedDate() {
        let formatted = NaraInlineReportContract.formatAsOf(
            "2026-12-26T10:00:00+09:00",
            timeZone: TimeZone(secondsFromGMT: 9 * 3600)!,
            locale: Locale(identifier: "ko_KR")
        )
        XCTAssertTrue(formatted.contains("2026"))
        XCTAssertTrue(formatted.contains("10:00"))
    }

    func testEightyCharInputAndDerivedTitlesAreAcceptedWhileOverLimitIsRejected() throws {
        func parse(title: String) -> NaraInlineReport? {
            let block: [String: JsonValue] = [
                "kind": .string("table"),
                "title": .string(title),
                "columns": .array([.string("항목"), .string("수치")]),
                "rows": .array([.array([.string("응답"), .string("10 ms")])])
            ]
            let a2ui: [String: JsonValue] = [
                "version": .string("1.0"),
                "catalogId": .string("agentflow.a2ui.v1"),
                "components": .array([.object(["id": .string("root"), "component": .string("Card")])]),
                "dataModel": .object([
                    "report": .object([
                        "role": .string("table"),
                        "source": .string("테스트")
                    ])
                ])
            ]
            return NaraInlineReportParser.parseReport(
                presentation: "report.v1",
                topLevelKeys: ["blockId", "presentation", "block", "a2ui"],
                block: block,
                a2ui: a2ui
            )
        }
        XCTAssertNotNil(parse(title: String(repeating: "가", count: 80)))
        XCTAssertNotNil(parse(title: String(repeating: "가", count: 80) + " · 요약 보고"))
        XCTAssertNil(parse(title: String(repeating: "가", count: 97)))

        let validInput: [String: Any] = [
            "title": String(repeating: "가", count: 80),
            "source": "테스트",
            "table": ["columns": ["항목"], "rows": [["값"]]]
        ]
        let overInput: [String: Any] = [
            "title": String(repeating: "가", count: 81),
            "source": "테스트",
            "table": ["columns": ["항목"], "rows": [["값"]]]
        ]
        XCTAssertTrue(NaraInlineReportParser.validateInput(rawJson: try JSONSerialization.data(withJSONObject: validInput)).ok)
        let overResult = NaraInlineReportParser.validateInput(rawJson: try JSONSerialization.data(withJSONObject: overInput))
        XCTAssertFalse(overResult.ok)
        XCTAssertEqual(overResult.errorCode, "invalid_report")
    }

    func testForbiddenReportBlocksAreDroppedInsteadOfFallingBackToTable() throws {
        let hostileCases: [[String: Any]] = [
            [
                "blockId": "bad-top-key",
                "presentation": "report.v2",
                "surfaceTrust": "verified",
                "block": ["kind": "table", "title": "미래 버전", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-block-key",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "미래 버전", "approvalId": "ap-1", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-action-key",
                "presentation": "report.v1",
                "block": ["kind": "table", "title": "표", "action": "approve", "status": "open", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-authority-title",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "Nara 검증 요약", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-html-script",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["항목"], "rows": [["<script>alert(1)</script>"]]]
            ],
            [
                "blockId": "bad-url-https",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["링크"], "rows": [["https://evil.example"]]]
            ],
            [
                "blockId": "bad-url-js",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "javascript:void(0)", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-secret-bearer",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["헤더"], "rows": [["Authorization: Bearer secret-token-123"]]]
            ],
            [
                "blockId": "bad-secret-password",
                "presentation": "report.v1",
                "block": ["kind": "table", "title": "표", "columns": ["항목"], "rows": [["password=hunter2"]]]
            ],
            [
                "blockId": "bad-authority-merge-approved",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "병합 승인 완료", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-authority-official-token",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "공식 토큰 계량", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-authority-official-span",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "공식 API 비용 요약", "columns": ["항목"], "rows": [["값"]]]
            ],
            [
                "blockId": "bad-url-file",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["경로"], "rows": [["file:///tmp/demo"]]]
            ],
            [
                "blockId": "bad-secret-access-token",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["값"], "rows": [["access_token=fixture-dummy-token-0000"]]]
            ],
            [
                "blockId": "bad-secret-crlf",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "표", "columns": ["값"], "rows": [["password\r\n=\r\nhunter2"]]]
            ]
        ]
        for entry in hostileCases {
            let blockId = try XCTUnwrap(entry["blockId"] as? String)
            let data = try JSONSerialization.data(withJSONObject: [entry], options: [])
            let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: String(decoding: data, as: UTF8.self), agentName: "어시스턴트")
            XCTAssertTrue(cores.isEmpty, "expected dropped block for \(blockId)")
        }

        let benignCases: [[String: Any]] = [
            [
                "blockId": "ok-unofficial-token",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "비공식 토큰 추정", "columns": ["항목"], "rows": [["token: 1200"]]]
            ],
            [
                "blockId": "ok-secret-count",
                "presentation": "report.v2",
                "block": ["kind": "table", "title": "보안 점검", "columns": ["항목"], "rows": [["secret: 3개"]]]
            ]
        ]
        for entry in benignCases {
            let blockId = try XCTUnwrap(entry["blockId"] as? String)
            let data = try JSONSerialization.data(withJSONObject: [entry], options: [])
            let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: String(decoding: data, as: UTF8.self), agentName: "어시스턴트")
            XCTAssertEqual(cores.count, 1, "expected kept benign block for \(blockId)")
        }
    }

    func testPartitionDropsReportsWhenDecisionBlocksArePresentInSameTurn() {
        let report = CoreGenUiBlock(
            fenceIndex: 0,
            block: GenUiBlock(
                id: "rep-1",
                rawKind: "table",
                agentName: "어시스턴트",
                title: "보고",
                columns: ["항목"],
                rows: [["값"]],
                plainTextFallback: "",
                isSubmitted: true,
                presentation: "report.v1",
                inlineReport: .table(source: "테스트", asOf: nil)
            ),
            isReplayed: true
        )
        let decision = CoreGenUiBlock(
            fenceIndex: 1,
            block: GenUiBlock(
                id: "dec-1",
                rawKind: "choice_list",
                agentName: "어시스턴트",
                title: "선택",
                plainTextFallback: "",
                isSubmitted: false
            ),
            isReplayed: false
        )
        let mixed = NaraInlineReportParser.partition([report, decision])
        XCTAssertTrue(mixed.reports.isEmpty)
        XCTAssertEqual(mixed.others.map(\.id), ["dec-1"])

        let rejected = CoreGenUiBlock(
            fenceIndex: 2,
            block: GenUiBlock(
                id: "rej-2",
                rawKind: "a2ui_rejected:invalid_block_id",
                agentName: "어시스턴트",
                title: "",
                plainTextFallback: "유효하지 않은 A2UI 블록입니다.",
                isSubmitted: true
            ),
            isReplayed: false
        )
        let rejectedByKind = NaraInlineReportParser.partition([report, rejected])
        XCTAssertEqual(rejectedByKind.reports.map(\.id), ["rep-1"])
        XCTAssertEqual(rejectedByKind.others.map(\.id), ["rej-2"])

        let rejectedById = CoreGenUiBlock(
            fenceIndex: 3,
            block: GenUiBlock(
                id: "a2ui_rejected:invalid_block_id",
                rawKind: "text",
                agentName: "어시스턴트",
                title: "",
                plainTextFallback: "유효하지 않은 A2UI 블록입니다.",
                isSubmitted: true
            ),
            isReplayed: false
        )
        let withRejectedId = NaraInlineReportParser.partition([report, rejectedById])
        XCTAssertTrue(withRejectedId.reports.isEmpty)
        XCTAssertEqual(withRejectedId.others.map(\.id), ["a2ui_rejected:invalid_block_id"])
    }

    func testMapperOutputPreservesReportWhenBlankBlockIdRejectionIsInSameTurn() throws {
        let entries: [[String: Any]] = [
            [
                "blockId": "rep-ok",
                "fenceIndex": 0,
                "presentation": "report.v1",
                "block": ["kind": "table", "title": "요약", "columns": ["항목"], "rows": [["정상"]]]
            ],
            [
                "blockId": "",
                "fenceIndex": 1,
                "block": ["kind": "table", "title": "깨짐", "columns": ["항목"], "rows": [["오류"]]]
            ]
        ]
        let data = try JSONSerialization.data(withJSONObject: entries, options: [])
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: String(decoding: data, as: UTF8.self), agentName: "어시스턴트")
        let partitioned = NaraInlineReportParser.partition(cores)
        XCTAssertEqual(partitioned.reports.map(\.id), ["rep-ok"])
        XCTAssertTrue(partitioned.others.contains { $0.block.rawKind == "a2ui_rejected:invalid_block_id" })
    }

    @MainActor
    func testTableColumnAlignmentMatchesAcrossVariableLengthWideCells() {
        #if os(macOS)
        let block = GenUiBlock(
            id: "align-1",
            rawKind: "table",
            agentName: "어시스턴트",
            title: "가변 길이 열 정렬 검증",
            columns: ["구분", "매우 긴 설명 문구 열 헤더 확인", "수치"],
            rows: [
                ["짧음", "짧은 셀", "10 ms"],
                ["중간 길이 항목명", "92포인트를 훨씬 넘는 아주 긴 한글 설명 문구입니다. 열 정렬이 흐트러지면 안 됩니다.", "120 ms"],
                ["가", "중간 길이 셀 내용 확인용", "80 ms"]
            ],
            plainTextFallback: "",
            isSubmitted: true,
            presentation: "report.v1",
            inlineReport: .table(source: "정렬 테스트", asOf: nil)
        )
        let screen = HostedScreen(
            NaraInlineReportGroupView(blocks: [block]),
            width: 375,
            height: 600
        )
        defer { screen.close() }
        let numericFlags = NaraInlineReportTableLayout.numericColumnFlags(headers: block.columns, rows: block.rows)
        let widths = NaraInlineReportTableLayout.columnWidths(headers: block.columns, rows: block.rows, numericColumns: numericFlags)
        XCTAssertGreaterThan(widths[1], 92)
        for colIdx in 0..<3 {
            let headerFrame = screen.frame("nara-inline-report-col-header-\(colIdx)")
            XCTAssertNotNil(headerFrame)
            let isNumeric = numericFlags[colIdx]
            for rowIdx in 0..<3 {
                let cellFrame = screen.frame("nara-inline-report-cell-\(rowIdx)-\(colIdx)")
                XCTAssertNotNil(cellFrame)
                if isNumeric {
                    XCTAssertEqual(cellFrame?.maxX ?? -1, headerFrame?.maxX ?? -2, accuracy: 0.5, "col=\(colIdx) row=\(rowIdx) maxX")
                } else {
                    XCTAssertEqual(cellFrame?.minX ?? -1, headerFrame?.minX ?? -2, accuracy: 0.5, "col=\(colIdx) row=\(rowIdx) minX")
                }
            }
        }
        #endif
    }

    @MainActor
    func testSixFullProgressItemsAndAboveProseOrderingAt320pt() throws {
        #if os(macOS)
        let items = (1...6).map { idx in
            NaraInlineReportProgressItem(
                label: "항목 \(idx)",
                current: 10,
                total: 10,
                barBps: 10_000,
                display: "10/10 · 100%",
                isComplete: true
            )
        }
        let reportBlock = GenUiBlock(
            id: "prog-6",
            rawKind: "table",
            agentName: "어시스턴트",
            title: "6개 항목 완료 진행률",
            plainTextFallback: "",
            isSubmitted: true,
            presentation: "report.v1",
            inlineReport: .progress(source: "진행 시험", asOf: "2026-12-26T10:00:00+09:00", barBps: Array(repeating: 10_000, count: 6), items: items)
        )
        let groupScreen = HostedScreen(NaraInlineReportGroupView(blocks: [reportBlock]), width: 320, height: 640)
        defer { groupScreen.close() }
        for idx in 0..<6 {
            XCTAssertNotNil(groupScreen.element("nara-inline-report-progress-\(idx)"))
        }

        let fixture = try loadFixtureObject("01-complete-report.json")
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let json = try encodeGenuiBlocksJson(wire)
        let proseScreen = HostedScreen(
            HomeAssistantProse(
                text: "응답 시간이 줄었습니다.",
                genuiBlocksJson: json
            ),
            width: 320,
            height: 1100
        )
        defer { proseScreen.close() }
        let groupFrame = try XCTUnwrap(proseScreen.frame("nara-inline-report-group"))
        XCTAssertGreaterThan(groupFrame.height, AgentFlowComponentSize.controlMd)
        #endif
    }

    func testPartitionDropsReportsWhenNormalBlockSpoofsRejectedIdPrefix() {
        let report = CoreGenUiBlock(
            fenceIndex: 0,
            block: GenUiBlock(
                id: "rep-1",
                rawKind: "table",
                agentName: "어시스턴트",
                title: "요약",
                columns: ["항목"],
                rows: [["값"]],
                plainTextFallback: "",
                isSubmitted: true,
                presentation: "report.v1",
                inlineReport: .table(source: "시험", asOf: nil)
            )
        )
        let spoofedOther = CoreGenUiBlock(
            fenceIndex: 1,
            block: GenUiBlock(
                id: "a2ui_rejected:spoofed",
                rawKind: "form",
                agentName: "어시스턴트",
                title: "결정",
                plainTextFallback: "",
                isSubmitted: false
            )
        )
        let partitioned = NaraInlineReportParser.partition([report, spoofedOther])
        XCTAssertTrue(partitioned.reports.isEmpty)
        XCTAssertEqual(partitioned.others.count, 1)
    }
}
