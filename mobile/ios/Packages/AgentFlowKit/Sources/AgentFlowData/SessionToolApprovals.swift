import AgentFlowAGUI
import AgentFlowDomain
import Foundation

struct PendingToolApprovals: Decodable, Sendable {
    let approvals: [SessionToolRecord]
}

private struct ToolProjects: Decodable {
    struct Session: Decodable { let id: String; let projectId: String?; let cwd: String? }
    struct Project: Decodable { let id: String; let name: String; let path: String }
    let sessions: [Session]
    let projects: [Project]

    func targets() -> [String: String] {
        let byId = Dictionary(grouping: projects, by: \.id)
        return sessions.reduce(into: [:]) { targets, session in
            guard let id = session.projectId, let matches = byId[id], matches.count == 1,
                  let project = matches.first, !project.name.isEmpty,
                  !project.path.isEmpty, let cwd = session.cwd, !cwd.isEmpty else { return }
            targets[session.id] = "\(project.name) · \(id)\n\(project.path)\n\(cwd)"
        }
    }
}

private extension JsonValue {
    var hasReliableToolPreview: Bool {
        switch self {
        case .double(let value): return abs(value) < 9_007_199_254_740_992
        case .array(let values): return values.allSatisfy(\.hasReliableToolPreview)
        case .object(let values): return values.values.allSatisfy(\.hasReliableToolPreview)
        default: return true
        }
    }
}

struct SessionToolDecision: Encodable, Sendable {
    let decision: String
    let actionHash: String
    let reason: String?
}

struct SessionToolResult: Decodable, Sendable {
    let approval: SessionToolRecord
}

struct SessionToolRecord: Decodable, Sendable {
    let approvalId: String
    let sessionId: String
    let turnId: String
    let requestId: String
    let provider: String
    let toolName: String
    let toolInput: JsonValue
    let riskLevel: String
    let mobileApprovable: Bool
    let status: String
    let decision: String?
    let actionHash: String
    let createdAt: FlexibleTimestamp
    let expiresAt: FlexibleTimestamp

    func pending(for profile: RemoteHostProfile, target: String?) throws -> ApprovalRequest {
        guard status == "pending", decision == nil,
              [sessionId, approvalId, turnId, provider, requestId, toolName].allSatisfy({ !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }),
              let created = createdAt.date, let expires = expiresAt.date, expires > created,
              actionHash.utf8.count == 64, actionHash.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
            throw DomainError.invalidInput("도구 요청 정보를 확인할 수 없습니다.")
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .prettyPrinted, .withoutEscapingSlashes]
        let reliable = toolInput != .null && toolInput.hasReliableToolPreview
        let input = reliable ? String(decoding: try encoder.encode(toolInput), as: UTF8.self) : "입력 원문을 정확히 표시할 수 없습니다. 데스크톱에서 확인하세요."
        let binding = SessionToolBinding(
            host: profile, approvalId: approvalId, turnId: turnId, risk: riskLevel,
            mobileApprovable: mobileApprovable && reliable && target != nil
        )
        return ApprovalRequest(
            id: "tool-approval:\(approvalId)", cardId: nil, source: .sessionTool,
            botId: sessionId, botName: provider, runId: sessionId, actionId: requestId,
            actionClass: ["bash", "execute", "shell", "terminal", "run_command"].contains(toolName.lowercased()) ? .shell : .writeLocal,
            title: "\(toolName) (\(riskLevel))", authorityTool: toolName, authorityTarget: target ?? "프로젝트 경로를 확인할 수 없습니다.",
            payloadSha256: actionHash, botExplanation: input, reversible: false, tainted: false,
            policyEpoch: 0, createdAt: created, expiresAt: expires, sessionTool: binding
        )
    }
}

extension LiveAgentFlowRepository {
    func pendingTools(in context: HostRequestContext, sessionId: String? = nil) async throws -> [ApprovalRequest] {
        var query = [URLQueryItem(name: "status", value: "pending")]
        if let sessionId { query.append(URLQueryItem(name: "sessionId", value: sessionId)) }
        let list: PendingToolApprovals = try await apiClient.get(
            baseURL: context.profile.baseURL, path: "/api/tool-approvals",
            queryItems: query,
            bearerToken: context.token
        )
        try await profileStore.verifyContextActive(context)
        guard Set(list.approvals.map(\.approvalId)).count == list.approvals.count else {
            throw DomainError.invalidInput("도구 요청이 중복되었습니다. 목록을 다시 확인하세요.")
        }
        guard !list.approvals.isEmpty else { return [] }
        let snapshot: ToolProjects = try await apiClient.get(
            baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token
        )
        try await profileStore.verifyContextActive(context)
        let targets = snapshot.targets()
        return try list.approvals.map { try $0.pending(for: context.profile, target: targets[$0.sessionId]) }
    }

    func submitToolDecision(
        _ item: ApprovalRequest,
        decision: ApprovalResolution,
        reason: String?
    ) async throws -> ApprovalOutcome {
        guard let binding = item.sessionTool, item.orderedActionButtons.contains(decision),
              let session = RemoteHostProfile.encodePathSegment(item.runId),
              let identifier = RemoteHostProfile.encodePathSegment(binding.approvalId) else {
            throw DomainError.serverRefused(code: "mobile_tool_risk_blocked", message: "이 요청은 데스크톱에서 확인하세요.")
        }
        let context = try await profileStore.boundRequestContext(for: binding.host, requireWrite: true)
        return try await profileStore.executeIsolated(context: context) { pinned in
            let pending = try await pendingTools(in: pinned, sessionId: item.runId)
            guard pending.first(where: { $0.id == item.id }) == item, !item.isExpired(at: Date()) else {
                throw DomainError.serverRefused(code: "approval_changed", message: "요청이 변경되거나 만료됐습니다. 목록을 다시 확인하세요.")
            }
            try Task.checkCancellation()
            let result: SessionToolResult = try await apiClient.post(
                baseURL: pinned.profile.baseURL,
                path: "/api/sessions/\(session)/tool-approvals/\(identifier)/decision",
                body: SessionToolDecision(decision: decision.rawValue, actionHash: item.payloadSha256, reason: decision == .deny ? reason : nil),
                bearerToken: pinned.token
            )
            let record = result.approval
            guard record.approvalId == binding.approvalId, record.sessionId == item.runId,
                  record.turnId == binding.turnId, record.requestId == item.actionId,
                  record.actionHash == item.payloadSha256, record.decision == decision.rawValue,
                  record.status == (decision == .deny ? "denied" : "approved") else {
                throw DomainError.invalidInput("결과가 원래 요청과 다릅니다. 목록을 다시 확인하세요.")
            }
            return ApprovalOutcome(approvalId: item.id, decision: decision, acceptedByServer: true, message: "처리 결과를 접수했습니다.")
        }
    }
}
