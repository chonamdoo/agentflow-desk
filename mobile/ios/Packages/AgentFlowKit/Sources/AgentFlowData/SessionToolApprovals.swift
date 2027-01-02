import AgentFlowAGUI
import AgentFlowDomain
import Foundation

struct PendingToolApprovals: Decodable, Sendable {
    let approvals: [SessionToolRecord]
}

private let hiddenCategories: Set<Unicode.GeneralCategory> = [
    .format, .lineSeparator, .paragraphSeparator, .privateUse, .unassigned, .surrogate
]

private extension Unicode.Scalar {
    var isHiddenOrReordering: Bool {
        let traits = properties
        return traits.isDefaultIgnorableCodePoint || traits.isBidiControl || hiddenCategories.contains(traits.generalCategory)
            || (traits.generalCategory == .spaceSeparator && self != " ")
    }
}

private extension String {
    var isSafeToDisplay: Bool {
        unicodeScalars.allSatisfy { !$0.isHiddenOrReordering && $0.properties.generalCategory != .control }
    }

    var isSafeToPreview: Bool {
        unicodeScalars.allSatisfy { !$0.isHiddenOrReordering && ($0.value < 0x7F || $0.properties.generalCategory != .control) }
    }
}

private func literalKeyCount(_ value: Any) -> Int {
    if let object = value as? NSDictionary {
        return object.count + object.allValues.reduce(0) { $0 + literalKeyCount($1) }
    }
    if let list = value as? NSArray {
        return list.reduce(0) { $0 + literalKeyCount($1) }
    }
    return 0
}

private extension JsonValue {
    var keyCount: Int {
        switch self {
        case .array(let values): return values.reduce(0) { $0 + $1.keyCount }
        case .object(let values): return values.count + values.values.reduce(0) { $0 + $1.keyCount }
        default: return 0
        }
    }

    var hasReliableToolPreview: Bool {
        switch self {
        case .double(let value): return abs(value) < 9_007_199_254_740_992
        case .string(let value): return value.isSafeToPreview
        case .array(let values): return values.allSatisfy(\.hasReliableToolPreview)
        case .object(let values):
            return values.keys.allSatisfy(\.isSafeToPreview) && values.values.allSatisfy(\.hasReliableToolPreview)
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
    let projectId: String?
    let executionCwd: String?
    let securityWarning: String?
    let turnHasNonEmptyPlan: Bool?
    let createdAt: FlexibleTimestamp
    let expiresAt: FlexibleTimestamp

    func pending(for profile: RemoteHostProfile, inputIntact: Bool) throws -> ApprovalRequest {
        guard status == "pending", decision == nil,
              [sessionId, approvalId, turnId, provider, requestId, toolName].allSatisfy({ !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }),
              let created = createdAt.date, let expires = expiresAt.date, expires > created,
              actionHash.utf8.count == 64, actionHash.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
            throw DomainError.invalidInput("도구 요청 정보를 확인할 수 없습니다.")
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .prettyPrinted, .withoutEscapingSlashes]
        let rawEncodedInput = try String(decoding: encoder.encode(toolInput), as: UTF8.self)
        let scannedInput = NaraInvisibleCharacterScanner.scan(rawEncodedInput)
        let reliable = inputIntact && toolInput != .null && toolInput.hasReliableToolPreview
        let input: String
        if reliable {
            input = rawEncodedInput
        } else if inputIntact && toolInput != .null && scannedInput.hasHiddenCharacters {
            input = scannedInput.annotatedText
        } else {
            input = "입력 원문을 정확히 표시할 수 없습니다. 데스크톱에서 확인하세요."
        }
        func displayable(_ value: String?) -> String? {
            guard let value, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, value.isSafeToDisplay else { return nil }
            return value
        }
        let project = displayable(projectId)
        let cwd = displayable(executionCwd)
        let folderName = cwd.map { URL(fileURLWithPath: $0).lastPathComponent }.flatMap { $0.isEmpty ? nil : $0 }
        let projectLabel: String
        if let project, !UserFacingCopy.isOpaqueIdentifier(project) {
            projectLabel = project
        } else if let folderName {
            projectLabel = folderName
        } else {
            projectLabel = "확인할 수 없음"
        }
        let target = "프로젝트: \(projectLabel)\n실행 폴더: \(cwd ?? "확인할 수 없음")"
        let isPlanTool = PlanApprovalValidator.isPlanTool(toolName)
        let hasPlanBody = PlanApprovalValidator.hasNonEmptyPlan(text: rawEncodedInput)
        let effectiveTurnHasPlan = turnHasNonEmptyPlan ?? true
        let emptyPlanBlocked = isPlanTool && (!hasPlanBody || !effectiveTurnHasPlan)
        let cleanWarning = securityWarning?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedWarning = (cleanWarning?.isEmpty == false) ? cleanWarning : nil
        let binding = SessionToolBinding(
            host: profile,
            approvalId: approvalId,
            turnId: turnId,
            risk: riskLevel,
            mobileApprovable: mobileApprovable && reliable && project != nil && cwd != nil
                && [approvalId, sessionId, turnId, provider, requestId, toolName, riskLevel].allSatisfy(\.isSafeToDisplay)
                && !emptyPlanBlocked,
            securityWarning: resolvedWarning,
            isPlanApproval: isPlanTool,
            isEmptyPlanApproval: emptyPlanBlocked,
            turnHasNonEmptyPlan: effectiveTurnHasPlan
        )
        let riskLabel = UserFacingCopy.toolRiskLevelLabelKo(riskLevel)
        return ApprovalRequest(
            id: ApprovalRequest.sessionToolId(approvalId), cardId: nil, source: .sessionTool,
            botId: sessionId, botName: provider, runId: sessionId, actionId: requestId,
            actionClass: ["bash", "execute", "shell", "terminal", "run_command"].contains(toolName.lowercased()) ? .shell : .writeLocal,
            title: "\(toolName) (\(riskLabel))", authorityTool: toolName, authorityTarget: target,
            payloadSha256: actionHash, botExplanation: input, reversible: false, tainted: false,
            policyEpoch: 0, createdAt: created, expiresAt: expires, sessionTool: binding,
            securityWarning: resolvedWarning,
            isPlanApproval: isPlanTool,
            isEmptyPlanApproval: emptyPlanBlocked,
            turnHasNonEmptyPlan: effectiveTurnHasPlan
        )
    }
}

extension LiveAgentFlowRepository {
    func pendingTools(in context: HostRequestContext, sessionId: String? = nil) async throws -> [ApprovalRequest] {
        var query = [URLQueryItem(name: "status", value: "pending")]
        if let sessionId { query.append(URLQueryItem(name: "sessionId", value: sessionId)) }
        let (data, _) = try await apiClient.getData(
            baseURL: context.profile.baseURL, path: "/api/tool-approvals",
            queryItems: query,
            bearerToken: context.token,
            accept: "application/json",
            classifyApprovalRead: true
        )
        try await profileStore.verifyContextActive(context)
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let list: PendingToolApprovals
        do {
            list = try decoder.decode(PendingToolApprovals.self, from: data)
        } catch {
            throw DomainError.networkFailure(UserFacingCopy.errorMessageKo(error))
        }
        guard Set(list.approvals.map(\.approvalId)).count == list.approvals.count else {
            throw DomainError.invalidInput("도구 요청이 중복되었습니다. 목록을 다시 확인하세요.")
        }
        let raw = ((try? JSONSerialization.jsonObject(with: data)) as? NSDictionary)?["approvals"] as? NSArray
        var literalCounts: [String: Int] = [:]
        for case let row as NSDictionary in raw ?? [] {
            guard let id = row["approvalId"] as? String, let input = row["toolInput"] else { continue }
            literalCounts[id] = literalKeyCount(input)
        }
        return try list.approvals.map {
            try $0.pending(for: context.profile, inputIntact: literalCounts[$0.approvalId] == $0.toolInput.keyCount)
        }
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
            guard let current = pending.first(where: { $0.id == item.id }),
                  !item.isExpired(at: Date()), !current.isExpired(at: Date()),
                  current.runId == item.runId, current.sessionTool?.turnId == binding.turnId,
                  current.botName == item.botName, current.actionId == item.actionId,
                  current.payloadSha256 == item.payloadSha256,
                  decision == .deny || current.isIdentical(to: item) else {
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
            let outcomeMessage = decision == .deny ? "요청을 거절했습니다." : "처리 결과를 접수했습니다."
            return ApprovalOutcome(approvalId: item.id, decision: decision, acceptedByServer: true, message: outcomeMessage)
        }
    }
}
