import Foundation

public enum BotDecisionConflict {
    public static let shownAgain = "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요."
    public static let notReadAgain = "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요."

    public static func matches(_ error: Error) -> Bool {
        guard case DomainError.serverRefused(let code, _) = error else { return false }
        return code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "dashboard_decisions_conflict"
    }
}
