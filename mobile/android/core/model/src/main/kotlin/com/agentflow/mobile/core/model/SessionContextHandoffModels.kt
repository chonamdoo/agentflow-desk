package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

const val SESSION_HANDOFF_CAPABILITY_ID: String = "sessions.handoff"
const val SESSION_CONTEXT_HANDOFF_NOTICE_CODE: String = "context_handoff"
const val MAX_CONTEXT_HANDOFF_NOTE_CHARS: Int = 4_000
const val HANDOFF_FORK_SUPPORTED_ON_MOBILE: Boolean = false

@Immutable
data class ContextHandoffEligibility(
    val allowed: Boolean,
    val blockedCode: String? = null,
    val blockedReasonKo: String? = null,
    val handoffForkSupported: Boolean = HANDOFF_FORK_SUPPORTED_ON_MOBILE,
)

object SessionContextHandoffPolicy {
    fun normalizeAccountId(raw: String?): String? =
        raw?.trim()?.takeIf {
            it.isNotEmpty() &&
                !it.equals("default", ignoreCase = true) &&
                !it.startsWith("default:", ignoreCase = true) &&
                !it.startsWith("host:", ignoreCase = true)
        }

    fun requestsHostDefaultAccount(raw: String?): Boolean {
        val clean = raw?.trim().orEmpty()
        return clean.startsWith("host:", ignoreCase = true) ||
            clean.equals("default", ignoreCase = true) ||
            clean.startsWith("default:", ignoreCase = true)
    }

    fun isTurnBlockingStatus(rawStatus: String?): Boolean {
        val normalized = rawStatus?.trim()?.lowercase().orEmpty()
        return ProjectSessionSummary.isActiveTurnStatus(normalized) || normalized == "waiting"
    }

    fun isReadOnlySession(session: ProjectSessionSummary): Boolean =
        session.isSideChat ||
            session.forkKind.equals("review", ignoreCase = true) ||
            session.role.equals("review", ignoreCase = true)

    fun evaluate(
        sessionsHandoffAvailable: Boolean,
        online: Boolean,
        authExpired: Boolean,
        scope: String?,
        estopActive: Boolean = false,
        session: ProjectSessionSummary?,
        projectArchived: Boolean = false,
        isTurnRunning: Boolean = false,
        isSessionDeleted: Boolean = false,
        isInFlight: Boolean = false,
    ): ContextHandoffEligibility {
        if (!sessionsHandoffAvailable) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "capability_unavailable",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(503, "capability_unavailable"),
            )
        }
        if (authExpired) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "unauthorized",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(401, "unauthorized"),
            )
        }
        if (!online) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "offline",
                blockedReasonKo = "연결이 끊겨 지금은 컨텍스트를 인계할 수 없어요.",
            )
        }
        if (estopActive) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "estop",
                blockedReasonKo = "전체 정지 중에는 컨텍스트를 인계할 수 없어요.",
            )
        }
        if (!MobileScope.isMobileOwner(scope)) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "readonly_forbidden",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(403, "readonly_forbidden"),
            )
        }
        if (session == null || isSessionDeleted) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "session_not_found",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(404, "session_not_found"),
            )
        }
        if (projectArchived) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "project_archived",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(409, "project_archived"),
            )
        }
        if (session.isArchived) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "session_archived",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(409, "session_archived"),
            )
        }
        if (isReadOnlySession(session)) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "session_read_only",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(409, "session_read_only"),
            )
        }
        if (!session.afRun.isNullOrBlank()) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "af_session_unsupported",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(409, "af_session_unsupported"),
            )
        }
        if (isTurnRunning || isTurnBlockingStatus(session.status)) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "turn_running",
                blockedReasonKo = SessionContextHandoffParser.errorMessageKo(409, "turn_running"),
            )
        }
        if (isInFlight) {
            return ContextHandoffEligibility(
                allowed = false,
                blockedCode = "in_flight",
                blockedReasonKo = "컨텍스트 인계를 진행하고 있어요.",
            )
        }
        return ContextHandoffEligibility(
            allowed = true,
            handoffForkSupported = HANDOFF_FORK_SUPPORTED_ON_MOBILE,
        )
    }
}

@Immutable
@Serializable
data class ContextHandoffHop(
    val provider: String,
    val model: String? = null,
    val accountId: String? = null,
    val accountDisplayName: String? = null,
    val switchedAt: String? = null,
)

@Immutable
@Serializable
data class SessionContextHandoff(
    val seqIndex: Int = 0,
    val sources: List<ContextHandoffHop> = emptyList(),
    val target: ContextHandoffHop,
    val updatedAt: String? = null,
) {
    val chain: List<ContextHandoffHop>
        get() = sources + target

    val hasChain: Boolean
        get() = sources.isNotEmpty() && (target.provider.isNotBlank() || !target.model.isNullOrBlank())
}

@Immutable
data class ContextHandoffRequest(
    val provider: String,
    val model: String? = null,
    val accountId: String? = null,
    val clearAccount: Boolean = false,
    val effort: String? = null,
    val note: String? = null,
)

@Immutable
data class ContextHandoffResult(
    val session: ProjectSessionSummary,
    val contextHandoff: SessionContextHandoff,
    val noticeMessage: ProjectSessionMessage? = null,
)

class ContextHandoffException(
    val httpStatus: Int,
    val errorCode: String? = null,
    override val message: String,
) : IllegalStateException(message)

object SessionContextHandoffParser {
    fun parseJson(element: JsonElement?): SessionContextHandoff? {
        val root = element as? JsonObject ?: return null
        val container = (root["contextHandoff"] as? JsonObject)
            ?: (root["data"] as? JsonObject)?.takeIf { it.containsKey("target") || it.containsKey("sources") }
            ?: (root["handoff"] as? JsonObject)?.takeIf { it.containsKey("target") || it.containsKey("sources") }
            ?: root
        val targetObj = container["target"] as? JsonObject ?: return null
        val target = parseHop(targetObj) ?: return null
        val sourcesArray = container["sources"] as? JsonArray ?: return null
        val sources = sourcesArray.mapNotNull { entry ->
            (entry as? JsonObject)?.let(::parseHop)
        }
        if (sources.isEmpty()) return null
        val seqIndex = (container["seqIndex"] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && !it.isString }
            ?.intOrNull
            ?: sources.size
        val updatedAt = container.cleanString("updatedAt")
        return SessionContextHandoff(
            seqIndex = seqIndex.coerceAtLeast(1),
            sources = sources,
            target = target,
            updatedAt = updatedAt,
        )
    }

    private fun parseHop(obj: JsonObject): ContextHandoffHop? {
        val provider = obj.cleanString("provider").orEmpty()
        val model = obj.cleanString("model")
        if (provider.isEmpty() && model == null) return null
        return ContextHandoffHop(
            provider = provider,
            model = model,
            accountId = obj.cleanString("accountId"),
            accountDisplayName = obj.cleanString("accountDisplayName"),
            switchedAt = obj.cleanString("switchedAt"),
        )
    }

    private fun JsonObject.cleanString(key: String): String? =
        (this[key] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && it.isString }
            ?.contentOrNull
            ?.trim()
            ?.takeIf { it.isNotEmpty() }

    fun errorMessageKo(
        httpStatus: Int,
        errorCode: String?,
        serverMessage: String? = null,
    ): String {
        val normalized = errorCode?.trim()?.lowercase().orEmpty()
        return when (normalized) {
            "handoff_no_change" -> "이미 같은 프로바이더·모델·계정을 쓰고 있어요."
            "secret_detected" -> "인계 메모에 민감한 정보가 들어 있어 저장할 수 없어요."
            "account_provider_mismatch" -> "선택한 계정이 해당 프로바이더와 맞지 않아요."
            "mobile_account_switch_forbidden" -> "모바일에서 대화 계정 전환이 꺼져 있어요. 데스크톱 설정에서 허용해 주세요."
            "readonly_forbidden", "mobile_readonly", "mobile_scope_denied" ->
                "보기만 권한에서는 모델이나 계정을 바꿀 수 없어요."
            "forbidden" -> "이 대화의 모델이나 계정을 바꿀 권한이 없어요."
            "session_not_found" -> "대화를 찾지 못했어요. 목록을 새로 고쳐 주세요."
            "provider_account_not_found" -> "선택한 계정을 찾지 못했어요. 계정 목록을 새로 고쳐 주세요."
            "session_archived" -> "보관된 대화에서는 컨텍스트 인계를 할 수 없어요."
            "project_archived" -> "보관된 프로젝트의 대화에서는 컨텍스트 인계를 할 수 없어요."
            "turn_running" -> "답변이 진행 중이에요. 끝난 뒤에 다시 전환해 주세요."
            "session_read_only" -> "읽기 전용 대화에서는 컨텍스트 인계를 할 수 없어요."
            "af_session_unsupported" -> "자동 실행(af) 관리 대화에서는 컨텍스트 인계를 지원하지 않아요."
            "provider_disabled" -> "비활성화된 프로바이더예요. 설정에서 먼저 켜 주세요."
            "provider_update_in_progress" -> "선택한 프로바이더가 업데이트 중이에요. 잠시 뒤 다시 시도해 주세요."
            "unknown_provider" -> "지원하지 않는 프로바이더예요."
            "invalid_request" -> "인계 요청 값이 올바르지 않아요. 입력을 확인해 주세요."
            "account_unavailable" -> "선택한 계정이 비활성화되었거나 보관되어 사용할 수 없어요."
            "account_selection_required" -> "사용할 계정을 직접 선택해 주세요."
            "account_identity_unverified" -> "계정 신원 확인이 필요해요. 데스크톱에서 계정 상태를 확인해 주세요."
            "account_login_required" -> "선택한 계정에 로그인이 필요해요. 데스크톱에서 로그인해 주세요."
            "account_multi_login_unsupported" -> "이 프로바이더는 다중 계정 로그인을 지원하지 않아요."
            "model_not_allowed", "provider_not_allowed", "policy_denied" ->
                "정책상 허용되지 않은 프로바이더 또는 모델이에요."
            "capability_unavailable" -> "이 서버에서는 대화 내 컨텍스트 인계를 지원하지 않아요."
            else -> serverMessage?.trim()?.takeIf { it.isNotEmpty() } ?: when (httpStatus) {
                401 -> "기기 인증이 만료됐거나 해제됐어요. 기기를 다시 연결해 주세요."
                403 -> "이 대화에서 컨텍스트를 인계할 권한이 없어요."
                404 -> "대화 또는 계정 정보를 찾지 못했어요."
                409 -> "지금 상태에서는 컨텍스트를 인계할 수 없어요."
                else -> "컨텍스트를 인계하지 못했어요 (HTTP $httpStatus)."
            }
        }
    }
}
