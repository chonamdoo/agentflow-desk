package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

enum class SecretRequestStatus(val wire: String, val settledText: String?) {
    PENDING("pending", null),
    SAVED("saved", "보안 저장됨 · 원문 비공개"),
    DECLINED("declined", "거절됨"),
    CANCELLED("cancelled", "요청 종료됨"),
    TIMED_OUT("timed_out", "시간 초과"),
    ;

    companion object {
        fun fromWire(raw: String?): SecretRequestStatus? = entries.firstOrNull { it.wire == raw }
    }
}

enum class SecretRequestLock(val reason: String) {
    OWNER_ONLY("이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요."),
    READ_ONLY("이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요."),
    REPLAYED("지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."),
    TURNED_OFF("비밀 값 요청 받기를 꺼 두었어요. 컴퓨터 설정의 비밀 값에서 다시 켤 수 있어요."),
}

@Immutable
data class SecretRequestField(
    val name: String,
    val label: String,
    val placeholder: String? = null,
    val secret: Boolean = true,
    val optional: Boolean = false,
)

@Immutable
data class SecretRequest(
    val requestId: String,
    val sessionId: String,
    val status: SecretRequestStatus,
    val label: String? = null,
    val reason: String? = null,
    val url: String? = null,
    val fields: ImmutableList<SecretRequestField> = persistentListOf(),
    val createdAtEpochMs: Long = 0L,
) {
    val isPending: Boolean get() = status == SecretRequestStatus.PENDING
    val hasDetails: Boolean get() = label != null && fields.isNotEmpty()
}

sealed interface SecretRequestAnswer {
    class Save(val values: Map<String, String>) : SecretRequestAnswer {
        override fun toString(): String = "Save(values=<hidden>)"
    }

    data object Decline : SecretRequestAnswer
}

object SecretRequestCopy {
    const val LOAD_FAILED = "비밀 값 요청을 불러오지 못했어요"
    const val NOT_SAVED = "답을 저장하지 못했어요. 다시 답해 주세요."

    fun answerFailure(code: String): String = when (code) {
        "owner_required" -> SecretRequestLock.TURNED_OFF.reason
        "forbidden" -> SecretRequestLock.OWNER_ONLY.reason
        "readonly_forbidden" -> SecretRequestLock.READ_ONLY.reason
        "already_answered" -> "이미 답한 요청이에요. 방금 보낸 답은 쓰지 않았어요."
        "agent_stopped" -> "작업이 멈춰 요청이 끝났어요. 방금 보낸 답은 쓰지 않았어요."
        "expired" -> "답할 시간이 지났어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."
        "not_found" -> "이 요청을 찾을 수 없어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."
        "fields_mismatch" -> "요청한 칸과 맞지 않아 저장하지 않았어요. 다시 넣어 주세요."
        "invalid_value" -> "비었거나 너무 긴 값이 있어 저장하지 않았어요. 다시 넣어 주세요."
        "network_error", "invalid_response", "empty_response", "host_changed" ->
            "답이 전해졌는지 확인하지 못했어요. 요청이 남아 있으면 다시 답해 주세요."
        "insecure_transport" -> "안전한 연결이 아니라서 값을 보내지 않았어요. 기기를 다시 연결해 주세요."
        else -> NOT_SAVED
    }
}
