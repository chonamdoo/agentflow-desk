package com.agentflow.mobile.core.model

private const val READ_ONLY_CONNECTION_KO = "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
private const val ESTOP_KO = "전체 봇 멈춤이 켜져 있어 할 수 없습니다. 멈춤을 해제한 뒤 다시 시도해 주세요."
private const val HOST_HOLD_KO = "컴퓨터가 재개 대기 상태라 지금은 할 수 없습니다. 컴퓨터에서 재개한 뒤 다시 시도해 주세요."
private const val INVALID_INPUT_KO = "보낸 내용이 올바르지 않습니다. 입력한 내용을 확인해 주세요."
private const val NOT_FOUND_KO = "대상을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
private const val OWNER_ONLY_KO = "이 작업은 컴퓨터에서만 할 수 있습니다."
private const val SETTLED_KO = "이미 처리된 요청입니다. 새로 고쳐 최신 상태를 확인해 주세요."

private val SERVER_ERROR_REASONS_KO = mapOf(
    "forbidden" to "이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.",
    "unauthorized" to "기기 인증이 만료되었습니다. 기기를 다시 연결해 주세요.",
    "session_revoked" to "기기 인증이 만료되었습니다. 기기를 다시 연결해 주세요.",
    "project_forbidden" to "이 프로젝트에 접근할 권한이 없습니다.",
    "mobile_readonly" to READ_ONLY_CONNECTION_KO,
    "mobile_scope_denied" to READ_ONLY_CONNECTION_KO,
    "mobile_forbidden" to READ_ONLY_CONNECTION_KO,
    "readonly_forbidden" to READ_ONLY_CONNECTION_KO,
    "readonly_scope" to READ_ONLY_CONNECTION_KO,
    "session_read_only" to "읽기 전용 대화에서는 할 수 없습니다.",
    "owner_required" to OWNER_ONLY_KO,
    "desktop_owner_required" to OWNER_ONLY_KO,
    "owner_approval_required" to OWNER_ONLY_KO,
    "local_confirmation_required" to OWNER_ONLY_KO,
    "local_ingress_required" to OWNER_ONLY_KO,
    "estop_active" to ESTOP_KO,
    "e_estop" to ESTOP_KO,
    "host_boot_hold" to HOST_HOLD_KO,
    "model_not_allowed" to "이 모델은 허용되지 않아 실행하지 않았습니다. 다른 모델을 골라 주세요.",
    "provider_disabled" to "이 프로바이더가 꺼져 있습니다. 컴퓨터 설정에서 켜 주세요.",
    "account_unavailable" to "선택한 계정을 사용할 수 없습니다. 다른 계정을 골라 주세요.",
    "account_auto_switch_forbidden" to "구독 계정은 자동으로 바꾸지 않습니다. 다른 계정을 직접 골라 주세요.",
    "account_switch_retry_transfer_forbidden" to "실패한 요청을 다른 계정으로 다시 보내지 않습니다. 계정을 직접 확인한 뒤 다시 보내 주세요.",
    "account_switch_new_session_required" to "다른 계정으로 이어서 할 수 없습니다. 새 대화를 열어 계정을 직접 골라 주세요.",
    "account_selection_required" to "사용할 계정을 직접 골라 주세요.",
    "account_identity_unverified" to "계정 신원을 확인하지 못했습니다. 컴퓨터에서 공식 CLI 로그인 상태를 확인해 주세요.",
    "account_login_required" to "프로바이더 로그인이 필요합니다. 컴퓨터(Mac/웹)에서 공식 CLI로 로그인해 주세요.",
    "account_multi_login_unsupported" to "이 프로바이더는 다중 계정 로그인을 지원하지 않습니다.",
    "account_concurrent_unsupported" to "이 프로바이더는 여러 계정의 동시 실행을 지원하지 않습니다.",
    "account_logout_unsupported" to "이 프로바이더는 개별 계정 로그아웃을 지원하지 않습니다.",
    "account_switch_blocked" to "지금은 계정을 바꿀 수 없습니다. 컴퓨터에서 계정 상태를 확인해 주세요.",
    "mobile_account_switch_forbidden" to "이 기기에서는 대화 계정을 바꿀 수 없습니다. 컴퓨터에서 허용 여부를 확인해 주세요.",
    "auth_required" to "프로바이더 로그인이 필요합니다. 컴퓨터에서 로그인해 주세요.",
    "policy_denied" to "안전 규칙에 막혀 실행하지 않았습니다.",
    "capability_unavailable" to "컴퓨터에서 이 기능이 꺼져 있습니다.",
    "session_not_found" to "대화를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "project_not_found" to "프로젝트를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "bot_not_found" to "봇을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "conversation_not_found" to "대화를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "side_chat_nested" to "따로 물어본 대화 안에서는 다시 따로 물어볼 수 없어요.",
    "not_found" to NOT_FOUND_KO,
    "request_not_found" to "이 질문을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "request_already_settled" to "이미 처리된 질문입니다. 새로 고쳐 최신 상태를 확인해 주세요.",
    "turn_not_active" to "대화가 이미 끝나 보내지 않았습니다. 새로 고쳐 최신 상태를 확인해 주세요.",
    "turn_running" to "이미 답변을 만드는 중입니다. 끝난 뒤 다시 시도해 주세요.",
    "turn_timeout" to "정해진 시간 안에 끝나지 않아 멈췄습니다.",
    "turn_cancelled" to "실행이 취소되었습니다.",
    "run_state_not_waiting_human_wall" to "이미 끝났거나 기다리는 작업이 없어서 처리하지 못했어요.",
    "approval_already_decided" to SETTLED_KO,
    "approval_not_pending" to SETTLED_KO,
    "ticket_already_consumed" to SETTLED_KO,
    "approval_already_consumed" to SETTLED_KO,
    "approval_expired" to "승인 시간이 지났습니다. 새 요청을 확인해 주세요.",
    "approval_not_found" to "승인 요청을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
    "needs_you_run_not_found" to "이미 취소됐거나 끝난 실행입니다",
    "invalid_request" to INVALID_INPUT_KO,
    "invalid_input" to INVALID_INPUT_KO,
    "invalid_json" to INVALID_INPUT_KO,
    "invalid_timezone" to "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.",
    "invalid_timezone_rule" to "시간대 계산 규칙이 올바르지 않습니다. 다시 선택해 주세요.",
    "bad_request" to INVALID_INPUT_KO,
    "payload_too_large" to "보낸 내용이 너무 큽니다. 크기를 줄여 다시 보내 주세요.",
    "attachment_too_large" to "첨부 파일이 너무 큽니다. 크기를 줄여 다시 보내 주세요.",
    "unsupported_attachment_type" to "지원하지 않는 첨부 파일입니다.",
    "symlink_rejected" to "보안을 위해 심볼릭 링크 경로는 허용되지 않습니다.",
    "shutting_down" to "컴퓨터의 서버가 꺼지는 중입니다. 잠시 후 다시 시도해 주세요.",
    "invalid_project_name" to "프로젝트 이름을 다시 정해 주세요. 비워 두거나, 점(.)으로 시작하거나, /, \\, .., 줄바꿈을 넣을 수 없고 255바이트까지 쓸 수 있어요.",
    "project_folder_unavailable" to "이 자리에 새 프로젝트 폴더를 만들 수 없어요. 컴퓨터의 폴더 위치를 확인해 주세요.",
    "project_folder_exists" to "같은 이름의 폴더나 파일이 이미 있어요. 다른 이름을 써 주세요.",
    "git_not_found" to "이 컴퓨터에 Git이 없어 프로젝트를 만들 수 없어요. Git을 설치한 뒤 다시 시도해 주세요.",
    "git_init_failed" to "Git으로 새 프로젝트를 준비하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
    "project_add_restricted" to "이 휴대폰은 정해진 프로젝트만 쓸 수 있어 새 프로젝트를 추가할 수 없어요. 컴퓨터에서 추가해 주세요.",
    "empty_plan_approval" to PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
    "request_id_mismatch" to "승인 요청 식별자가 일치하지 않아 처리할 수 없어요. 새로 고쳐 다시 확인해 주세요.",
    "inline_media_budget_exceeded" to "대화 그림 용량이 한도를 넘어 이어갈 수 없어요. 이 턴은 자동으로 다시 시도할 수 없으며 원본 그림과 대화 기록은 그대로 유지됩니다. 다음 메시지를 보내면 글 기록만으로 새 대화에서 이어집니다.",
    "feature_disabled" to "연결된 컴퓨터에서 붙여넣기 로그인이 꺼져 있어요. 컴퓨터에서 로그인해 주세요.",
    "invalid_callback_input" to "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
    "callback_scheme_forbidden" to "http://localhost 또는 http://127.0.0.1 주소만 붙여넣을 수 있어요.",
    "callback_host_forbidden" to "localhost 또는 127.0.0.1 주소만 붙여넣을 수 있어요.",
    "callback_port_mismatch" to "이전 로그인 시도의 주소예요. 이번에 연 브라우저 화면의 주소를 붙여넣어 주세요.",
    "callback_listener_unavailable" to "이 로그인 시도는 끝났어요. 다시 시작해 주세요.",
    "login_session_not_active" to "이 로그인 시도는 끝났어요. 다시 시작해 주세요.",
    "login_attempt_not_found" to "이 로그인 시도는 끝났어요. 다시 시작해 주세요.",
    "login_attempt_stale" to "이 로그인 시도는 끝났어요. 다시 시작해 주세요.",
    "callback_relay_in_progress" to "앞서 보낸 주소를 처리하고 있어요. 잠시 기다려 주세요.",
    "callback_already_relayed" to "이미 보냈어요. 결과를 확인하고 있어요.",
    "callback_relay_failed" to "연결된 컴퓨터가 이 주소를 받지 못했어요. 로그인을 다시 시작해 주세요.",
)

private val KOREAN_SENTENCE = Regex("^[^A-Za-z]*[가-힣]|[가-힣](니다|세요|시오|아요|어요|해요|예요|에요)")

fun serverErrorReasonKo(code: String): String? = SERVER_ERROR_REASONS_KO[code.lowercase()]

fun knownServerErrorMessageKo(code: String?): String? =
    code?.trim()?.takeIf { it.isNotEmpty() }?.let(::serverErrorReasonKo)

fun serverErrorMessageKo(code: String?, message: String?): String? {
    val text = message?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    if (KOREAN_SENTENCE.containsMatchIn(text)) return text
    val cleanCode = code?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    return serverErrorReasonKo(cleanCode) ?: "처리하지 못했습니다 ($cleanCode)"
}
