import AgentFlowDomain
import Foundation

extension SessionSupplementRenderer {
    static let UNSHIP_TRIGGER = "지원하는 모든 프로바이더 CLI가 턴 경과·남은 시간을 직접 알려 주거나, 3~6개월 점검에서 쓰임이 0건이면 이 파일과 시험 파일을 지운다"

    func turnTimingLine(json: String?, now: Date) -> String? {
        let isIsolated = ProcessInfo.processInfo.environment["AFDESK_B_OFF"] == "1"
        return turnTimingLine(json: json, now: now, isIsolated: isIsolated)
    }

    func turnTimingLine(json: String?, now: Date, isIsolated: Bool) -> String? {
        guard !isIsolated,
              let data = json?.data(using: .utf8),
              let timing = try? JSONDecoder().decode(TurnTimingPayload.self, from: data),
              !timing.turnId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              timing.startedAtMs > 0 else { return nil }
        if timing.budgetSource == "queued_not_started" { return "차례를 기다리는 중 · 아직 시작 전" }
        guard let budget = timing.budgetMs, budget > 0 else { return nil }
        let elapsed = max(0, Int(now.timeIntervalSince1970 * 1000) - timing.startedAtMs)
        let elapsedMinutes = elapsed / 60_000
        let remainingMinutes = max(0, budget - elapsed) / 60_000
        return "이번 답 \(SessionLimitResume.span(minutes: elapsedMinutes)) 경과 · 시간 한도까지 \(SessionLimitResume.span(minutes: remainingMinutes)) 남음"
    }
}

private struct TurnTimingPayload: Decodable {
    let turnId: String
    let startedAtMs: Int
    let budgetMs: Int?
    let budgetSource: String?
}
