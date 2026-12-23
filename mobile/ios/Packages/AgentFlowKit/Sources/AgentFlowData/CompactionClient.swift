import AgentFlowAGUI
import AgentFlowDomain
import Foundation

package struct CompactionPolicy: Equatable, Sendable {
    package struct Idle: Equatable, Sendable {
        package static let percentRange = 40...90
        package let enabled: Bool
        package let minUsedPercent: Int
    }

    package static let percentRange = 1...100
    package let autoPercent: Int?
    package let idle: Idle?

    init(settings: [String: JsonValue]) {
        let compaction = settings["compaction"]?.objectValue
        let auto = compaction?["autoCompactThresholdPercent"] ?? settings["autoCompactThresholdPercent"]
        autoPercent = auto?.intValue.flatMap { Self.percentRange.contains($0) ? $0 : nil }
        if let enabled = compaction?["idleCompactEnabled"]?.boolValue,
           let percent = compaction?["idleCompactMinUsedPercent"]?.intValue {
            idle = Idle(enabled: enabled, minUsedPercent: percent)
        } else {
            idle = nil
        }
    }
}

package enum CompactionChange: Equatable, Sendable {
    case auto(Int?)
    case idleEnabled(Bool)
    case idlePercent(Int)

    var patch: [String: JsonValue] {
        switch self {
        case .auto(let percent): ["autoCompactThresholdPercent": percent.map { .int(Int64($0)) } ?? .null]
        case .idleEnabled(let enabled): ["idleCompactEnabled": .bool(enabled)]
        case .idlePercent(let percent): ["idleCompactMinUsedPercent": .int(Int64(percent))]
        }
    }

    func isApplied(to policy: CompactionPolicy) -> Bool {
        switch self {
        case .auto(let percent): policy.autoPercent == percent
        case .idleEnabled(let enabled): policy.idle?.enabled == enabled
        case .idlePercent(let percent): policy.idle?.minUsedPercent == percent
        }
    }
}

extension WorkspaceClient {
    package func compactionPolicy() async throws -> CompactionPolicy {
        try await execute { context in
            CompactionPolicy(settings: try await api.get(
                baseURL: context.profile.baseURL, path: "/api/settings", bearerToken: context.token
            ))
        }
    }

    package func changeCompaction(_ change: CompactionChange) async throws -> CompactionPolicy {
        do {
            let _: JsonValue = try await execute(write: true) { context in
                try await api.patch(
                    baseURL: context.profile.baseURL, path: "/api/settings",
                    body: ["compaction": JsonValue.object(change.patch)], bearerToken: context.token
                )
            }
        } catch DomainError.serverRefused(let code, _) where ["forbidden", "readonly_forbidden", "mobile_readonly"].contains(code) {
            throw DomainError.invalidInput("이 기기의 권한으로는 바꿀 수 없어요. 승인·검토 권한으로 다시 연결해 주세요.")
        }
        let saved = try await compactionPolicy()
        guard change.isApplied(to: saved) else {
            throw DomainError.invalidInput("압축 설정이 저장되지 않았어요. 다시 확인해 주세요.")
        }
        return saved
    }
}
