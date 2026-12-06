import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class DecisionCardHostileFixturesTests: XCTestCase {
    private func hostileDir() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("design/fixtures/decision-cards/hostile")
    }

    private func loadFixture(_ name: String) throws -> [String: JsonValue] {
        let url = hostileDir().appendingPathComponent(name)
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode([String: JsonValue].self, from: data)
    }

    private func decodeRoomCard(options: JsonValue, evidenceJson: JsonValue) throws -> RoomOwnerCard {
        let optionsData = try JSONEncoder().encode(options)
        let optionsStr = try XCTUnwrap(String(data: optionsData, encoding: .utf8))
        let wire: [String: JsonValue] = [
            "cardId": .string("card-hostile"),
            "kind": .string("action_proposal"),
            "roomId": .string("room-hostile"),
            "reason": .string("hostile"),
            "status": .string("pending"),
            "optionsJson": .string(optionsStr),
            "evidenceJson": evidenceJson
        ]
        let wireData = try JSONEncoder().encode(wire)
        let dto = try JSONDecoder().decode(RoomOwnerCardDTO.self, from: wireData)
        return try XCTUnwrap(SurfaceMapper.roomOwnerCard(dto, fallbackRoomId: "room-hostile"))
    }

    private func str(_ v: JsonValue?) -> String? {
        if case .string(let s)? = v { return s }
        return nil
    }

    private func bool(_ v: JsonValue?) -> Bool? {
        if case .bool(let b)? = v { return b }
        return nil
    }

    private func arr(_ v: JsonValue?) -> [JsonValue] {
        if case .array(let a)? = v { return a }
        return []
    }

    private func obj(_ v: JsonValue?) -> [String: JsonValue]? {
        if case .object(let o)? = v { return o }
        return nil
    }

    private func strList(_ v: JsonValue?) -> [String] {
        arr(v).compactMap(str)
    }

    private func strMatrix(_ v: JsonValue?) -> [[String]] {
        arr(v).map(strList)
    }

    private func unverifiedFailures(
        _ actual: [DecisionUnverifiedItem],
        expected: [JsonValue],
        ctx: String
    ) -> [String] {
        guard actual.count == expected.count else {
            return ["\(ctx): unverified count expected=\(expected.count) actual=\(actual.count)"]
        }
        var errs: [String] = []
        for (idx, (act, expVal)) in zip(actual, expected).enumerated() {
            guard let em = obj(expVal) else {
                errs.append("\(ctx)[\(idx)]: malformed expected unverified")
                continue
            }
            if act.text != str(em["text"]) {
                errs.append("\(ctx)[\(idx)].text expected=\(String(describing: str(em["text"]))) actual=\(act.text)")
            }
            if act.optionId != str(em["optionId"]) {
                errs.append("\(ctx)[\(idx)].optionId expected=\(String(describing: str(em["optionId"]))) actual=\(String(describing: act.optionId))")
            }
            if act.field != str(em["field"]) {
                errs.append("\(ctx)[\(idx)].field expected=\(String(describing: str(em["field"]))) actual=\(String(describing: act.field))")
            }
            if act.origin != str(em["origin"]) {
                errs.append("\(ctx)[\(idx)].origin expected=\(String(describing: str(em["origin"]))) actual=\(act.origin)")
            }
            if act.code != str(em["code"]) {
                errs.append("\(ctx)[\(idx)].code expected=\(String(describing: str(em["code"]))) actual=\(String(describing: act.code))")
            }
        }
        return errs
    }

    func testHostile01UrlSsrf() throws {
        let fx = try loadFixture("01-url-ssrf.json")
        var failures: [String] = []
        for entry in arr(fx["urlCases"]) {
            guard let m = obj(entry), let id = str(m["id"]), let url = str(m["url"]), let expected = bool(m["clickable"]) else {
                XCTFail("malformed urlCase")
                return
            }
            let actual = DecisionEvidenceValidator.safeWebURL(url) != nil
            if actual != expected {
                failures.append("\(id): url=\(url) expected=\(expected) actual=\(actual)")
            }
        }
        XCTAssertTrue(failures.isEmpty, "01-url-ssrf failures:\n" + failures.joined(separator: "\n"))

        let cardFx = try XCTUnwrap(obj(fx["cardCase"]))
        let input = try XCTUnwrap(obj(cardFx["input"]))
        let expected = try XCTUnwrap(obj(cardFx["expected"]))
        let card = try decodeRoomCard(options: try XCTUnwrap(input["options"]), evidenceJson: try XCTUnwrap(input["evidence"]))
        XCTAssertEqual(card.evidenceState.rawValue, str(expected["evidenceState"]))
        XCTAssertEqual(card.options[0].claims.pros.map(\.text), strList(expected["keptProsTexts"]))
        XCTAssertEqual(card.options[0].claims.pros.flatMap(\.evidence).compactMap(\.safeExternalURL?.absoluteString), strList(expected["keptLinkUrls"]))
        let unvErrs = unverifiedFailures(card.decisionEvidence.unverified, expected: arr(expected["unverified"]), ctx: "01 cardCase")
        XCTAssertTrue(unvErrs.isEmpty, unvErrs.joined(separator: "\n"))
    }

    func testHostile02BidiControlTag() throws {
        let fx = try loadFixture("02-bidi-control-tag.json")
        for entry in arr(fx["textCases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let input = try XCTUnwrap(str(m["input"]))
            let keepNl = try XCTUnwrap(bool(m["preserveNewlines"]))
            let expected = try XCTUnwrap(str(m["expected"]))
            XCTAssertEqual(DecisionEvidenceValidator.cleanText(input, preserveNewlines: keepNl), expected, "textCase \(id)")
        }
        let cardFx = try XCTUnwrap(obj(fx["cardCase"]))
        let input = try XCTUnwrap(obj(cardFx["input"]))
        let expected = try XCTUnwrap(obj(cardFx["expected"]))
        let card = try decodeRoomCard(options: try XCTUnwrap(input["options"]), evidenceJson: try XCTUnwrap(input["evidence"]))
        XCTAssertEqual(card.evidenceState.rawValue, str(expected["evidenceState"]))
        XCTAssertEqual(card.options[0].claims.impact.map(\.text), strList(expected["keptImpactTexts"]))
        XCTAssertEqual(card.options[0].claims.pros.map(\.text), strList(expected["keptProsTexts"]))
        XCTAssertEqual(card.decisionEvidence.recommendation?.reason, str(expected["recommendationReason"]))
        let unvErrs = unverifiedFailures(card.decisionEvidence.unverified, expected: arr(expected["unverified"]), ctx: "02 cardCase")
        XCTAssertTrue(unvErrs.isEmpty, unvErrs.joined(separator: "\n"))
    }

    func testHostile03TriangulationCanonical() throws {
        let fx = try loadFixture("03-triangulation-canonical.json")
        let forbiddenWords = strList(fx["forbiddenWords"])
        let baseOptions: JsonValue = .array([
            .object([
                "optionId": .string("opt-1"),
                "actionKind": .string("save_research_artifact"),
                "label": .string("저장")
            ])
        ])
        var failures: [String] = []
        for entry in arr(fx["cases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let tri = try XCTUnwrap(m["triangulation"])
            let exp = try XCTUnwrap(obj(m["expected"]))
            let expVisible = try XCTUnwrap(bool(exp["visible"]))
            let expOutcome = str(exp["outcomeLabel"])
            let expInd = str(exp["independenceLabel"])
            let expState = try XCTUnwrap(str(exp["roomEvidenceStateWhenOnlyTriangulation"]))

            let card = try decodeRoomCard(options: baseOptions, evidenceJson: .object(["triangulation": tri]))
            let pres = DecisionCardPresentation(roomCard: card)
            let visible = pres.triangulation != nil
            if visible != expVisible {
                failures.append("\(id): visible expected=\(expVisible) actual=\(visible) outcome=\(String(describing: pres.triangulation?.outcomeLabel))")
            }
            if pres.triangulation?.outcomeLabel != expOutcome {
                failures.append("\(id): outcomeLabel expected=\(String(describing: expOutcome)) actual=\(String(describing: pres.triangulation?.outcomeLabel))")
            }
            if pres.triangulation?.independenceLabel != expInd {
                failures.append("\(id): independenceLabel expected=\(String(describing: expInd)) actual=\(String(describing: pres.triangulation?.independenceLabel))")
            }
            for word in forbiddenWords {
                if pres.triangulation?.outcomeLabel.contains(word) == true || pres.triangulation?.independenceLabel?.contains(word) == true {
                    failures.append("\(id): forbidden word \(word) appeared in triangulation labels")
                }
            }
            if card.evidenceState.rawValue != expState {
                failures.append("\(id): evidenceState expected=\(expState) actual=\(card.evidenceState.rawValue)")
            }
            if bool(exp["forbidCanonicalProposerMatch"]) == true {
                if pres.triangulation?.votes.contains(where: { $0.sourceLabel == "제안자" }) == true {
                    failures.append("\(id): spoofed proposer vote matched canonical label \"제안자\"")
                }
            }
            if bool(exp["forbidCanonicalProviderPrefixMatch"]) == true {
                if pres.triangulation?.votes.contains(where: { $0.sourceLabel == "bot 확인" }) == true {
                    failures.append("\(id): spoofed provider vote matched canonical label \"bot 확인\"")
                }
            }
        }
        XCTAssertTrue(failures.isEmpty, "03-triangulation-canonical failures:\n" + failures.joined(separator: "\n"))
    }

    func testHostile04DuplicateOptionIds() throws {
        let fx = try loadFixture("04-duplicate-option-ids.json")
        let roomFx = try XCTUnwrap(obj(fx["roomCardCase"]))
        let roomInput = try XCTUnwrap(obj(roomFx["input"]))
        let roomExp = try XCTUnwrap(obj(roomFx["expected"]))
        let card = try decodeRoomCard(options: try XCTUnwrap(roomInput["options"]), evidenceJson: try XCTUnwrap(roomInput["evidence"]))
        if case .int(let count)? = roomExp["optionsCount"] {
            XCTAssertEqual(card.options.count, Int(count))
        } else {
            XCTFail("missing optionsCount")
        }
        XCTAssertEqual(card.options.map { $0.claims.pros.map(\.text) }, strMatrix(roomExp["perIndexProsTexts"]))
        XCTAssertEqual(card.options.map { $0.claims.cons.map(\.text) }, strMatrix(roomExp["perIndexConsTexts"]))
        let firstId = try XCTUnwrap(str(roomExp["firstWinsOptionId"]))
        XCTAssertEqual(card.options.first(where: { $0.optionId == firstId })?.label, str(roomExp["firstWinsLabel"]))
        let pres = DecisionCardPresentation(roomCard: card)
        XCTAssertEqual(pres.optionClaimsById[firstId]?.pros.map(\.text), strList(roomExp["firstWinsProsTexts"]))
        XCTAssertEqual(pres.recommendation?.optionId, str(roomExp["recommendationOptionId"]))

        let genuiFx = try XCTUnwrap(obj(fx["genuiChoiceCase"]))
        let genuiExp = try XCTUnwrap(obj(genuiFx["expected"]))
        let block = try XCTUnwrap(
            GenUiActivityMapper.block(
                from: AgUiActivityItem(id: "genui:dup", activityType: "genui", content: try XCTUnwrap(obj(genuiFx["input"])), timestamp: 1),
                agentName: "봇"
            )
        )
        let bPres = DecisionCardPresentation(block: block)
        if case .int(let count)? = genuiExp["optionsCount"] {
            XCTAssertEqual(block.options.count, Int(count))
        } else {
            XCTFail("missing genui optionsCount")
        }
        XCTAssertEqual(block.options.map { $0.claims.pros.map(\.text) }, strMatrix(genuiExp["perIndexProsTexts"]))
        let gFirstId = try XCTUnwrap(str(genuiExp["firstWinsOptionId"]))
        XCTAssertEqual(block.options.first(where: { $0.id == gFirstId })?.title, str(genuiExp["firstWinsLabel"]))
        XCTAssertEqual(bPres.optionClaimsById[gFirstId]?.pros.map(\.text), strList(genuiExp["firstWinsProsTexts"]))
    }

    func testHostile05ContainerPrecedence() throws {
        let fx = try loadFixture("05-container-precedence.json")
        var failures: [String] = []
        for entry in arr(fx["cases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let input = try XCTUnwrap(obj(m["input"]))
            let exp = try XCTUnwrap(obj(m["expected"]))
            let block = try XCTUnwrap(
                GenUiActivityMapper.block(
                    from: AgUiActivityItem(id: "genui:\(id)", activityType: "genui", content: input, timestamp: 1),
                    agentName: "봇"
                )
            )
            let expIds = strList(exp["optionIds"])
            let expTitles = strList(exp["optionTitles"])
            if block.options.map(\.id) != expIds {
                failures.append("\(id): optionIds expected=\(expIds) actual=\(block.options.map(\.id))")
            }
            if block.options.map(\.title) != expTitles {
                failures.append("\(id): optionTitles expected=\(expTitles) actual=\(block.options.map(\.title))")
            }
            let firstPros = block.options.first?.claims.pros.map(\.text) ?? []
            let expFirstPros = strList(exp["firstOptionProsTexts"])
            if firstPros != expFirstPros {
                failures.append("\(id): firstOptionProsTexts expected=\(expFirstPros) actual=\(firstPros)")
            }
            if (block.decisionEvidence.triangulation != nil) != bool(exp["hasTriangulation"]) {
                failures.append("\(id): hasTriangulation expected=\(String(describing: bool(exp["hasTriangulation"]))) actual=\(block.decisionEvidence.triangulation != nil)")
            }
            if (block.decisionEvidence.recommendation != nil) != bool(exp["hasRecommendation"]) {
                failures.append("\(id): hasRecommendation expected=\(String(describing: bool(exp["hasRecommendation"]))) actual=\(block.decisionEvidence.recommendation != nil)")
            }
            if let expRecId = str(exp["recommendationOptionId"]),
               block.decisionEvidence.recommendation?.optionId != expRecId {
                failures.append("\(id): recommendationOptionId expected=\(expRecId) actual=\(String(describing: block.decisionEvidence.recommendation?.optionId))")
            }
            failures.append(contentsOf: unverifiedFailures(block.decisionEvidence.unverified, expected: arr(exp["unverified"]), ctx: "05 \(id)"))
        }
        XCTAssertTrue(failures.isEmpty, "05-container-precedence failures:\n" + failures.joined(separator: "\n"))
    }

    func testHostile06OptionlessForm() throws {
        let fx = try loadFixture("06-optionless-form.json")
        var failures: [String] = []
        for entry in arr(fx["cases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let input = try XCTUnwrap(obj(m["input"]))
            let exp = try XCTUnwrap(obj(m["expected"]))
            let block = try XCTUnwrap(
                GenUiActivityMapper.block(
                    from: AgUiActivityItem(id: "genui:\(id)", activityType: "genui", content: input, timestamp: 1),
                    agentName: "봇"
                )
            )
            if case .int(let expCount)? = exp["optionsCount"] {
                if block.options.count != Int(expCount) {
                    failures.append("\(id): optionsCount expected=\(expCount) actual=\(block.options.count)")
                }
            } else {
                failures.append("\(id): missing optionsCount")
            }
            let expImpact = strList(exp["blockImpactTexts"])
            if block.blockClaims.impact.map(\.text) != expImpact {
                failures.append("\(id): blockImpactTexts expected=\(expImpact) actual=\(block.blockClaims.impact.map(\.text))")
            }
            if (block.decisionEvidence.recommendation != nil) != bool(exp["hasRecommendation"]) {
                failures.append("\(id): hasRecommendation expected=\(String(describing: bool(exp["hasRecommendation"]))) actual=\(block.decisionEvidence.recommendation != nil)")
            }
            failures.append(contentsOf: unverifiedFailures(block.decisionEvidence.unverified, expected: arr(exp["unverified"]), ctx: "06 \(id)"))
        }
        XCTAssertTrue(failures.isEmpty, "06-optionless-form failures:\n" + failures.joined(separator: "\n"))
    }

    func testHostile07MalformedLineEndAndEnvelope() throws {
        let fx = try loadFixture("07-malformed-line-end-and-envelope.json")
        var failures: [String] = []
        for entry in arr(fx["pathCases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let path = try XCTUnwrap(str(m["path"]))
            let valid = try XCTUnwrap(bool(m["valid"]))
            let actual = DecisionEvidenceValidator.validateFileLinePath(path) != nil
            if actual != valid {
                failures.append("path \(id): expected=\(valid) actual=\(actual)")
            }
        }
        for entry in arr(fx["lineEndCases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let claim = try XCTUnwrap(m["claim"])
            let expKept = try XCTUnwrap(bool(m["expectedKept"]))
            let expCode = str(m["expectedUnverifiedCode"])
            let opts: JsonValue = .array([
                .object([
                    "optionId": .string("opt-1"),
                    "actionKind": .string("save_research_artifact"),
                    "label": .string("저장"),
                    "impact": .array([claim])
                ])
            ])
            let card = try decodeRoomCard(options: opts, evidenceJson: .string("{}"))
            let kept = !card.options[0].claims.impact.isEmpty
            let code = card.decisionEvidence.unverified.first?.code
            if kept != expKept || code != expCode {
                failures.append("lineEnd \(id): kept expected=\(expKept) actual=\(kept), code expected=\(String(describing: expCode)) actual=\(String(describing: code))")
            }
        }
        let plainOpts: JsonValue = .array([
            .object([
                "optionId": .string("opt-1"),
                "actionKind": .string("save_research_artifact"),
                "label": .string("저장")
            ])
        ])
        for entry in arr(fx["evidenceEnvelopeCases"]) {
            let m = try XCTUnwrap(obj(entry))
            let id = try XCTUnwrap(str(m["id"]))
            let expState = try XCTUnwrap(str(m["expectedState"]))
            let expNotice = str(m["expectedMissingNotice"])
            let card = try decodeRoomCard(options: plainOpts, evidenceJson: m["evidenceJson"] ?? .null)
            if card.evidenceState.rawValue != expState {
                failures.append("envelope \(id): expected=\(expState) actual=\(card.evidenceState.rawValue)")
            }
            let pres = DecisionCardPresentation(roomCard: card)
            let actualNotice: String? = pres.showsMissingEvidenceNotice ? DecisionCardCopy.missingEvidenceNotice : nil
            if actualNotice != expNotice || (expNotice != nil && !pres.allVisibleTexts.contains(expNotice!)) {
                failures.append("envelope \(id): missingNotice expected=\(String(describing: expNotice)) actual=\(String(describing: actualNotice))")
            }
        }
        XCTAssertTrue(failures.isEmpty, "07-malformed-line-end-and-envelope failures:\n" + failures.joined(separator: "\n"))
    }
}
