import AgentFlowAGUI
import AgentFlowDomain
import Foundation

enum ServerMetaMapper {
    static func autonomy(requested: String?, effective: String?) -> SessionAutonomy? {
        let requested = trimmed(requested)
        let effective = trimmed(effective)
        guard requested != nil || effective != nil else { return nil }
        return SessionAutonomy(requested: requested, effective: effective)
    }

    static func limitResume(_ value: JsonValue?, turns: [SessionTurnDTO]) -> SessionLimitResume? {
        guard let object = value?.objectValue,
              let state = object["state"]?.stringValue, state == "scheduled" || state == "not_scheduled",
              let failedTurnId = trimmed(object["failedTurnId"]?.stringValue) else { return nil }
        let failed = turns.first { $0.id == failedTurnId }
        return SessionLimitResume(
            isScheduled: state == "scheduled",
            failedTurnId: failedTurnId,
            resumeAt: date(object["resumeAt"]?.stringValue),
            reason: trimmed(object["reason"]?.stringValue),
            resetsAt: date(failed?.error?.objectValue?["resetsAt"]?.stringValue)
        )
    }

    static func supplements(_ dto: SessionDetailResponseDTO) -> SessionDetailSupplements? {
        let limit = limitResume(dto.session?.limitResume, turns: dto.turns ?? [])
        let timing = dto.turnTiming.flatMap { value -> String? in
            guard value != .null, let data = try? JSONEncoder().encode(value) else { return nil }
            return String(decoding: data, as: UTF8.self)
        }
        guard limit != nil || timing != nil else { return nil }
        return SessionDetailSupplements(limitResume: limit, turnTimingJson: timing)
    }

    static func riskBriefing(_ value: JsonValue?) -> DiffRiskBriefing? {
        guard let object = value?.objectValue, object["schema"] == .int(1) else { return nil }
        func items(_ key: String) -> [[String: JsonValue]] {
            (object[key]?.arrayValue ?? []).compactMap(\.objectValue)
        }
        let tier: DiffRiskBriefing.Tier
        switch object["riskTier"]?.stringValue {
        case "low": tier = .low
        case "standard": tier = .standard
        case "human_required": tier = .humanRequired
        default: tier = .unknown
        }
        let paths = items("hardestToUndoPaths").compactMap { $0["path"]?.stringValue }
        var total = paths.count
        if case .int(let declared)? = object["hardestToUndoTotalCount"] { total = max(total, Int(clamping: declared)) }
        let unverified = items("unverifiedScope")
        let failed = unverified.filter {
            $0["status"]?.stringValue == "failed" && $0["reason"]?.stringValue != "superseded_by_retry"
        }.count
        return DiffRiskBriefing(
            tier: tier,
            hardestPaths: paths,
            hardestTotal: total,
            failedChecks: failed,
            passedChecks: items("verifiedScope").filter { $0["status"]?.stringValue == "passed" }.count,
            unverifiedChecks: unverified.count - failed,
            passedTruncated: object["verifiedTruncated"] == .bool(true),
            unverifiedTruncated: object["unverifiedTruncated"] == .bool(true),
            isIncomplete: object["diffIncomplete"] == .bool(true)
        )
    }

    private static func trimmed(_ value: String?) -> String? {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else { return nil }
        return value
    }

    private static func date(_ value: String?) -> Date? {
        guard let value else { return nil }
        let precise = ISO8601DateFormatter()
        precise.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return precise.date(from: value) ?? ISO8601DateFormatter().date(from: value)
    }
}
