import AgentFlowDomain
import Foundation

public enum DecisionEvidenceJsonParser {
    private static let evidenceTopLevelKeys: Set<String> = [
        "impact", "pros", "cons", "recommendation", "unverified", "unverifiedOverflow", "groundingSkipped", "triangulation"
    ]

    public static func hasAnyEvidenceKey(_ container: [String: JsonValue]) -> Bool {
        evidenceTopLevelKeys.contains { container[$0] != nil }
    }

    public static func parseEvidenceItem(_ value: JsonValue) -> DecisionEvidenceItem? {
        guard case .object(let map) = value, let rawKind = string(map["kind"]) else { return nil }
        let kind = rawKind.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !kind.isEmpty else { return nil }
        let isFileLine = DecisionEvidenceKind(wireValue: kind) == .fileLine
        return DecisionEvidenceItem(
            kind: kind, path: string(map["path"]),
            line: strictOptionalInt(map["line"], invalidSentinel: isFileLine ? -1 : nil),
            lineEnd: strictOptionalInt(map["lineEnd"], invalidSentinel: isFileLine ? -1 : nil),
            command: string(map["command"]), output: string(map["output"]), metric: string(map["metric"]),
            value: string(map["value"]), url: string(map["url"]), title: string(map["title"]), note: string(map["note"]),
            messageId: string(map["messageId"]), quote: string(map["quote"])
        )
    }

    public static func parseEvidenceItems(_ value: JsonValue?) -> [DecisionEvidenceItem] {
        guard case .array(let items)? = value else { return [] }
        return items.compactMap(parseEvidenceItem)
    }

    public static func parseClaims(_ value: JsonValue?) -> [DecisionEvidenceClaim] {
        guard case .array(let items)? = value else { return [] }
        return items.compactMap { item in
            guard case .object(let map) = item, let text = string(map["text"]) else { return nil }
            return DecisionEvidenceClaim(text: text, evidence: parseEvidenceItems(map["evidence"]))
        }
    }

    public static func parseOptionClaims(from container: [String: JsonValue]) -> DecisionOptionClaims {
        DecisionOptionClaims(
            impact: parseClaims(container["impact"]),
            pros: parseClaims(container["pros"]),
            cons: parseClaims(container["cons"])
        )
    }

    public static func parseRecommendation(_ value: JsonValue?) -> DecisionRecommendation? {
        guard case .object(let map)? = value, let reason = string(map["reason"]) else { return nil }
        return DecisionRecommendation(
            optionId: string(map["optionId"]) ?? "",
            reason: reason,
            evidence: parseEvidenceItems(map["evidence"])
        )
    }

    public static func parseUnverified(_ value: JsonValue?) -> [DecisionUnverifiedItem] {
        guard case .array(let items)? = value else { return [] }
        return items.compactMap { item in
            guard case .object(let map) = item, let text = string(map["text"]) else { return nil }
            return DecisionUnverifiedItem(
                text: text, optionId: string(map["optionId"]), field: string(map["field"]),
                origin: string(map["origin"]) ?? "", code: string(map["code"])
            )
        }
    }

    public static func parseTriangulation(_ value: JsonValue?) -> DecisionCardTriangulation? {
        guard case .object(let map)? = value,
              let outcome = DecisionTriangulationOutcome(wireValue: string(map["outcome"])) else { return nil }
        let parsedMode: DecisionTriangulationMode?
        switch map["mode"] {
        case nil, .null:
            parsedMode = nil
        case .string(let rawMode):
            guard let mode = DecisionTriangulationMode(wireValue: rawMode), mode == .auto || mode == .manual else {
                return nil
            }
            parsedMode = mode
        default:
            return nil
        }
        let votes: [DecisionTriangulationVote] = {
            guard case .array(let rawVotes)? = map["votes"] else { return [] }
            return rawVotes.compactMap { entry in
                guard case .object(let voteMap) = entry else { return nil }
                return DecisionTriangulationVote(
                    source: string(voteMap["source"]) ?? "", optionId: string(voteMap["optionId"]) ?? "",
                    reason: string(voteMap["reason"]) ?? "", evidenceRefs: strings(voteMap["evidenceRefs"])
                )
            }
        }()
        let evidenceCheck: DecisionTriangulationEvidenceCheck = {
            guard case .object(let checkMap)? = map["evidenceCheck"] else { return DecisionTriangulationEvidenceCheck() }
            return DecisionTriangulationEvidenceCheck(verified: strings(checkMap["verified"]), failed: strings(checkMap["failed"]))
        }()
        return DecisionCardTriangulation(
            mode: parsedMode,
            independence: DecisionTriangulationIndependence(wireValue: string(map["independence"])),
            votes: votes,
            outcome: outcome,
            evidenceCheck: evidenceCheck
        )
    }

    public static func parseCardEvidence(from container: [String: JsonValue]) -> DecisionCardEvidence {
        DecisionCardEvidence(
            recommendation: parseRecommendation(container["recommendation"]),
            unverified: parseUnverified(container["unverified"]),
            unverifiedOverflow: max(0, strictInt(container["unverifiedOverflow"]) ?? 0),
            triangulation: parseTriangulation(container["triangulation"]),
            groundingSkipped: max(0, strictInt(container["groundingSkipped"]) ?? 0)
        )
    }

    public static func parseRoomEvidenceEnvelope(
        from raw: JsonValue?
    ) -> (evidence: DecisionCardEvidence, rawJson: String?, isEmptyEnvelope: Bool) {
        switch raw {
        case .string(let text):
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty,
                  let data = trimmed.data(using: .utf8),
                  let decoded = try? JSONDecoder().decode(JsonValue.self, from: data),
                  case .object(let obj) = decoded else {
                return (DecisionCardEvidence(), nil, false)
            }
            return (parseCardEvidence(from: obj), text, obj.isEmpty)
        case .object(let obj):
            let encoded = (try? JSONEncoder().encode(JsonValue.object(obj))).flatMap { String(data: $0, encoding: .utf8) }
            return (parseCardEvidence(from: obj), encoded, obj.isEmpty)
        default:
            return (DecisionCardEvidence(), nil, false)
        }
    }

    private static func string(_ value: JsonValue?) -> String? {
        if case .string(let s)? = value { return s }
        return nil
    }

    private static func strings(_ value: JsonValue?) -> [String] {
        guard case .array(let items)? = value else { return [] }
        return items.compactMap(string)
    }

    private static func strictOptionalInt(_ value: JsonValue?, invalidSentinel: Int?) -> Int? {
        switch value {
        case nil, .null:
            return nil
        default:
            return strictInt(value) ?? invalidSentinel
        }
    }

    private static func strictInt(_ value: JsonValue?) -> Int? {
        switch value {
        case .int(let n)?:
            return Int(exactly: n)
        case .double(let d)?:
            guard d.isFinite, d.rounded(.towardZero) == d, d >= Double(Int.min), d <= Double(Int.max) else { return nil }
            return Int(exactly: d)
        default:
            return nil
        }
    }
}
