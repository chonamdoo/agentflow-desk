import Foundation

public enum DurationCopy {
    public static func elapsed(seconds: TimeInterval) -> String {
        let total = max(0, Int(seconds.rounded(.down)))
        if total < 60 { return "\(total)초" }
        if total < 3600 { return "\(total / 60)분 \(total % 60)초" }
        return "\(total / 3600)시간 \(total % 3600 / 60)분"
    }

    public static func untilReset(_ reset: Date, now: Date) -> String {
        let minutes = Int((reset.timeIntervalSince(now) / 60).rounded(.down))
        guard reset > now else { return "초기화 시각이 지났어요" }
        guard minutes > 0 else { return "곧 초기화" }
        let days = minutes / 1440
        let hours = minutes % 1440 / 60
        let parts: [String]
        if days > 0 {
            parts = ["\(days)일", hours > 0 ? "\(hours)시간" : ""]
        } else {
            parts = [hours > 0 ? "\(hours)시간" : "", minutes % 60 > 0 ? "\(minutes % 60)분" : ""]
        }
        return parts.filter { !$0.isEmpty }.joined(separator: " ") + " 뒤 초기화"
    }
}
