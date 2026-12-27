import AgentFlowDomain
import Foundation

struct CallbackRelayRequestDTO: Encodable, Sendable, Equatable {
    var callbackUrl: String?
    var code: String?
    var query: String?
}

enum MobileOAuthCallbackRelay {
    static let UNSHIP_TRIGGER = "모든 지원 프로바이더가 콜백 주소 붙여넣기 없이 공식 인증만으로 휴대폰 로그인을 끝내면 이 파일을 지운다"
    static let maxInputBytes = 4096
    static var isIsolated: Bool { ProcessInfo.processInfo.environment["AFDESK_B_OFF"] == "1" }

    static func request(from pasted: String) -> CallbackRelayRequestDTO? {
        let value = pasted.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, value.utf8.count <= maxInputBytes,
              !value.unicodeScalars.contains(where: { CharacterSet.whitespacesAndNewlines.union(.controlCharacters).contains($0) })
        else { return nil }
        let lowered = value.lowercased()
        if lowered.hasPrefix("localhost:") || lowered.hasPrefix("127.0.0.1:") {
            return loopbackRequest("http://\(value)")
        }
        if lowered.contains("://") { return loopbackRequest(value) }
        if value.hasPrefix("?") || lowered.hasPrefix("code=") || lowered.contains("&code=") {
            return CallbackRelayRequestDTO(query: value)
        }
        return CallbackRelayRequestDTO(code: value)
    }

    private static func loopbackRequest(_ address: String) -> CallbackRelayRequestDTO? {
        guard let parts = URLComponents(string: address),
              parts.scheme?.lowercased() == "http",
              let host = parts.host?.lowercased(), ["localhost", "127.0.0.1"].contains(host),
              let port = parts.port, (1...65535).contains(port),
              parts.user == nil, parts.password == nil, parts.fragment == nil
        else { return nil }
        return CallbackRelayRequestDTO(callbackUrl: address)
    }

    static func messageKo(code: String) -> String? {
        switch code {
        case "feature_disabled":
            return "연결된 컴퓨터에서 붙여넣기 로그인이 꺼져 있습니다. 컴퓨터에서 로그인해 주세요."
        case "invalid_callback_input", "callback_scheme_forbidden", "callback_host_forbidden":
            return "Safari 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요."
        case "callback_port_mismatch":
            return "이전 로그인 시도의 주소입니다. 이번에 연 Safari 화면의 주소를 붙여넣어 주세요."
        case "callback_listener_unavailable", "login_session_not_active", "login_attempt_not_found", "login_attempt_stale":
            return "이 로그인 시도는 끝났습니다. 다시 시작해 주세요."
        case "callback_relay_in_progress":
            return "앞서 보낸 주소를 처리하고 있습니다. 잠시 기다려 주세요."
        case "callback_already_relayed":
            return "이미 보냈습니다. 결과를 확인하고 있습니다."
        case "callback_relay_failed":
            return "연결된 컴퓨터가 이 주소를 받지 못했습니다. 로그인을 다시 시작해 주세요."
        default:
            return nil
        }
    }
}
