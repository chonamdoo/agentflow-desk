import AgentFlowAGUI
import AgentFlowDomain
import Foundation

enum OutboundSendWire {
    static func requestBody(_ approval: ApprovalRequest, previewWire: String) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .withoutEscapingSlashes
        func text(_ value: String) throws -> String { String(decoding: try encoder.encode(value), as: UTF8.self) }
        let approvalId = try text(approval.id)
        let botId = try text(approval.botId)
        let runId = try text(approval.runId)
        let fields = [
            "\"approvalId\":\(approvalId)",
            "\"botId\":\(botId)",
            "\"runId\":\(runId)",
            "\"policyEpoch\":\(approval.policyEpoch)",
            "\"preview\":\(previewWire)",
            "\"requestAgainOnFailure\":true"
        ]
        let joined = fields.joined(separator: ",")
        return Data("{\(joined)}".utf8)
    }

    static func read(statusCode: Int, body: Data) -> OutboundSendResult {
        let root = (try? JSONDecoder().decode(JsonValue.self, from: body)).flatMap(fields)
        let error = root?["error"].flatMap(fields)
        let code = text(error, "code")
        if let delivery = root?["delivery"].flatMap(fields) {
            let answeredBefore = code == closedCode
            let message = answeredBefore ? nil : text(error, "message")
            let known = text(delivery, "reasonCode").flatMap { deliveryReasons[$0] }
            let reason = known ?? message ?? text(delivery, "reason") ?? text(delivery, "reasonCode") ?? (answeredBefore ? nil : code)
            switch text(delivery, "state") {
            case "sent":
                return .sent(deliveredAt: text(delivery, "deliveredAt"))
            case "not_sent":
                return .notSent(
                    reason: code.flatMap { sendReasons[$0] } ?? reason ?? noReason,
                    retryApprovalId: text(delivery, "retryApprovalId")
                )
            default:
                return .unknown(reason: reason)
            }
        }
        if (200..<300).contains(statusCode) {
            return root?["ok"] == JsonValue.bool(true) ? .sent(deliveredAt: text(root, "deliveredAt")) : .unknown()
        }
        let message = text(error, "message")
        guard let code else {
            let reason = message ?? "\(noReason) (HTTP \(statusCode))"
            return statusCode >= 500 ? .unknown(reason: reason) : .refused(reason: reason)
        }
        if code == closedCode { return .notSent(reason: closedReason) }
        if code == expiredCode { return .notSent(reason: expiredReason) }
        let reason = refusalReason(code: code, message: message)
        if neverLeftCodes.contains(code) || code.hasPrefix("egress_") { return .notSent(reason: reason) }
        if statusCode >= 500 { return .unknown(reason: reason) }
        return .refused(reason: reason)
    }

    static func refusalReason(code: String, message: String?) -> String {
        sendReasons[code]
            ?? UserFacingCopy.refusalMessageKo(code: code, fallback: message.map { "\($0) (\(code))" } ?? code)
    }

    private static func fields(_ value: JsonValue) -> [String: JsonValue]? {
        if case .object(let fields) = value { return fields }
        return nil
    }

    private static func text(_ object: [String: JsonValue]?, _ key: String) -> String? {
        guard case .string(let value)? = object?[key] else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static let noReason = "서버가 까닭을 알려 주지 않았어요"
    private static let neverLeftCodes: Set<String> = ["upstream_resolve_failed", "ssrf_blocked"]
    private static let closedCode = "approval_already_consumed"
    private static let closedReason = "이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."
    private static let expiredCode = "approval_expired"
    private static let expiredReason = "유효 시간이 지나 보내지 않았습니다. 새 요청이 필요해요."
    private static let deliveryReasons = [
        "approval_closed": closedReason,
        "result_not_recorded": "보내기를 시작했지만 결과가 기록되지 않았습니다.",
        "gate_closed_before_dispatch": "보내기 직전에 보낼 수 없게 되어 보내지 않았습니다."
    ]
    private static let sendReasons = [
        "mobile_readonly": "보기 전용으로 연결된 기기에서는 메시지를 보낼 수 없습니다.",
        "forbidden": "이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.",
        "approval_not_found": "승인 요청을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
        "approval_not_approved": "승인된 요청이 아니라 보내지 않았습니다.",
        "approval_scope_mismatch": "승인한 봇이나 받는 곳과 달라 보내지 않았습니다.",
        "payload_hash_mismatch": "승인한 내용과 달라 보내지 않았습니다.",
        "policy_epoch_mismatch": "승인한 뒤 봇 설정이 바뀌어 보내지 않았습니다.",
        "binding_not_found": "이 봇이 메신저에 연결되어 있지 않습니다. 컴퓨터에서 연결해 주세요.",
        "binding_send_forbidden": "이 봇은 이 메신저로 보낼 수 없게 되어 있습니다. 컴퓨터에서 권한을 확인해 주세요.",
        "bot_not_active": "봇이 멈춰 있어 보내지 않았습니다.",
        "estop_active": "전체 봇 멈춤이 켜져 있어 보내지 않았습니다.",
        "connector_not_found": "메신저 연결을 찾을 수 없습니다. 컴퓨터에서 확인해 주세요.",
        "connector_credentials_missing": "메신저 로그인 정보가 없습니다. 컴퓨터에서 다시 연결해 주세요.",
        "personal_action_approval_required": "개인 계정으로 보내는 메시지라 여기서는 보낼 수 없습니다.",
        "attachments_unsupported": "이 메신저로는 첨부 파일을 보낼 수 없습니다."
    ]
}
