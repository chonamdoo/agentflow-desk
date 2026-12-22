package com.agentflow.mobile.core.model

import java.time.Instant
import kotlinx.serialization.Serializable

data class PersonalAssistCapabilities(
    val verified: Boolean = false,
    val connectorRead: Boolean = false,
    val webRead: Boolean = false,
    val webHandoff: Boolean = false,
    val deviceQuery: Boolean = false,
    val action: Boolean = false,
    val reasons: Map<String, String> = emptyMap(),
) {
    companion object {
        const val CAP_CONNECTOR_READ = "personal_assist.connector_read"
        const val CAP_WEB_READ = "personal_assist.web_read"
        const val CAP_WEB_HANDOFF = "personal_assist.web_handoff"
        const val CAP_DEVICE_QUERY = "personal_assist.device_query"
        const val CAP_ACTION = "personal_assist.action"

        val UNVERIFIED = PersonalAssistCapabilities()
    }
}

enum class PersonalQueryKind(val wire: String, val labelKo: String) {
    CALENDAR_BUSY("calendar_busy", "일정 바쁨 구간"),
    CONTACT_SELECTED("contact_selected", "선택한 연락처"),
    ;

    companion object {
        fun fromWire(raw: String?): PersonalQueryKind? = entries.firstOrNull { it.wire == raw }
    }
}

enum class PersonalContactField(val wire: String, val labelKo: String) {
    DISPLAY_NAME("displayName", "이름"),
    PHONE("phone", "전화번호"),
    EMAIL("email", "이메일"),
    ORGANIZATION("organization", "소속"),
    ;

    companion object {
        fun fromWire(raw: String?): PersonalContactField? = entries.firstOrNull { it.wire == raw }
    }
}

sealed interface PersonalDeviceScope {
    data class CalendarBusy(
        val timeZone: String,
        val startIso: String,
        val endIso: String,
    ) : PersonalDeviceScope

    data class ContactSelected(
        val allowedFields: List<PersonalContactField>,
    ) : PersonalDeviceScope
}

data class PendingDeviceQueryRequest(
    val requestId: String,
    val deviceId: String,
    val botId: String,
    val conversationId: String,
    val queryKind: PersonalQueryKind,
    val scope: PersonalDeviceScope,
    val expiresAtIso: String,
    val permissionVersion: Long,
)

@Serializable
data class BusyInterval(
    val start: String,
    val end: String,
)

data class SelectedContactShare(
    val fields: Map<PersonalContactField, String>,
) {
    val isEmpty: Boolean get() = fields.isEmpty()
}

data class DeviceCalendarOption(
    val calendarId: Long,
    val displayName: String,
    val accountName: String,
)

enum class DevicePermissionStatus(val labelKo: String) {
    GRANTED("권한 허용됨"),
    DENIED("권한 거절됨"),
    RESTRICTED_LIMITED("권한 제한됨"),
    GRANTED_THEN_REVOKED("권한 철회됨"),
    EMPTY_NO_TARGET("조회 대상 없음"),
    OFFLINE("기기 오프라인"),
}

enum class PersonalActionKind(val wire: String, val labelKo: String) {
    MAIL_SEND("mail.send", "메일 발송"),
    CHANNEL_SEND("channel.send", "메시지 발송"),
    CALENDAR_CREATE("calendar.create", "일정 등록"),
    UNKNOWN("unknown", "외부 작업"),
    ;

    companion object {
        fun fromWire(raw: String?): PersonalActionKind =
            entries.firstOrNull { it.wire == raw } ?: UNKNOWN
    }
}

enum class PersonalActionState(val wire: String, val labelKo: String) {
    PROPOSED("proposed", "제안됨"),
    PENDING_APPROVAL("pending_approval", "승인 대기"),
    APPROVED_AWAITING_EXECUTE("approved", "승인됨"),
    CLAIMED("claimed", "실행 중"),
    SUCCEEDED("succeeded", "완료됨"),
    FAILED_CONFIRMED("failed_confirmed", "실패 확인"),
    OUTCOME_UNCERTAIN("outcome_uncertain", "결과 미확인"),
    REJECTED("rejected", "거절됨"),
    EXPIRED("expired", "만료됨"),
    REVOKED("revoked", "철회됨"),
    UNKNOWN("unknown", "상태 미확인"),
    ;

    val isTerminal: Boolean
        get() = this == SUCCEEDED ||
            this == FAILED_CONFIRMED ||
            this == REJECTED ||
            this == EXPIRED ||
            this == REVOKED

    companion object {
        fun resolve(rawState: String?, approvedAt: Long?): PersonalActionState = when (rawState) {
            "proposed" -> PROPOSED
            "pending_approval" -> if (approvedAt != null) APPROVED_AWAITING_EXECUTE else PENDING_APPROVAL
            "claimed" -> CLAIMED
            "succeeded" -> SUCCEEDED
            "failed_confirmed" -> FAILED_CONFIRMED
            "outcome_uncertain" -> OUTCOME_UNCERTAIN
            "rejected" -> REJECTED
            "expired" -> EXPIRED
            "revoked" -> REVOKED
            else -> UNKNOWN
        }
    }
}

data class PersonalActionSummaryModel(
    val actionId: String,
    val approvalId: String?,
    val owner: String,
    val deviceScope: String,
    val botId: String,
    val conversationId: String,
    val connectionId: String,
    val connectorId: String,
    val serviceKind: String,
    val accountId: String,
    val actionKind: PersonalActionKind,
    val rawState: String,
    val effectiveState: PersonalActionState,
    val canonicalPayloadSha256: String,
    val effectFingerprint: String,
    val effectId: String,
    val permissionVersion: Long,
    val policyEpoch: Long,
    val expiresAtEpochMs: Long,
    val confirmRepeat: Boolean,
    val targetRef: String,
    val previewSummary: String,
    val approvedAt: Long?,
    val approvedBy: String?,
    val approvedDevice: String?,
    val completedAt: Long?,
    val outcomeCode: String?,
    val externalRef: String?,
    val createdAt: Long,
    val updatedAt: Long,
) {
    val isAwaitingDecision: Boolean
        get() = effectiveState == PersonalActionState.PENDING_APPROVAL && !approvalId.isNullOrBlank()

    val isResolved: Boolean
        get() = effectiveState != PersonalActionState.PROPOSED &&
            effectiveState != PersonalActionState.PENDING_APPROVAL

    fun isExecutable(nowEpochMs: Long): Boolean =
        effectiveState == PersonalActionState.APPROVED_AWAITING_EXECUTE &&
            !approvalId.isNullOrBlank() &&
            nowEpochMs < expiresAtEpochMs
}

data class PersonalConnectionAccessStatus(
    val connectionId: String,
    val kind: String,
    val label: String,
    val state: String,
    val canRead: Boolean,
    val canApprove: Boolean,
    val blockReason: String?,
)

enum class PersonalWebHandoffState(val wire: String, val labelKo: String) {
    OWNER_HOST_REQUIRED("owner_host_required", "소유자 화면 필요"),
    HANDOFF_PENDING("handoff_pending", "로그인 인계 대기"),
    OWNER_EXCLUSIVE_CONTROL("owner_exclusive_control", "소유자 직접 로그인 중"),
    AUTHENTICATED("authenticated", "인증 확인됨"),
    REAUTH_REQUIRED("reauth_required", "재인증 필요"),
    MFA_REQUIRED("mfa_required", "추가 인증 필요"),
    EXPIRED("expired", "세션 만료"),
    REVOKED("revoked", "세션 철회"),
    UNAVAILABLE("unavailable", "사용 불가"),
    UNKNOWN("unknown", "상태 미확인"),
    ;

    companion object {
        fun fromWire(raw: String?): PersonalWebHandoffState = when (raw?.lowercase()) {
            "owner_host_required" -> OWNER_HOST_REQUIRED
            "handoff_pending", "pending" -> HANDOFF_PENDING
            "owner_exclusive_control" -> OWNER_EXCLUSIVE_CONTROL
            "active", "authenticated" -> AUTHENTICATED
            "reauth_required" -> REAUTH_REQUIRED
            "mfa_required" -> MFA_REQUIRED
            "expired", "ended" -> EXPIRED
            "revoked" -> REVOKED
            "unavailable", "disabled" -> UNAVAILABLE
            else -> UNKNOWN
        }
    }
}

data class PersonalWebHandoffStatusModel(
    val sessionId: String,
    val botId: String,
    val siteId: String,
    val origin: String,
    val accountId: String,
    val persistenceMode: String,
    val state: PersonalWebHandoffState,
    val supportsDirectHandoffOnDevice: Boolean = false,
    val guidance: String,
    val observedAt: String = "",
)

data class DevicePresenceState(
    val deviceId: String,
    val online: Boolean,
    val supportedKinds: List<PersonalQueryKind>,
)

data class DeviceRespondOutcome(
    val recorded: Boolean,
    val requestId: String,
    val status: String,
)

data class PersonalAssistOverview(
    val capabilities: PersonalAssistCapabilities,
    val connections: List<PersonalConnectionAccessStatus>,
    val activeScope: String,
    val estopActive: Boolean,
    val hostMode: HostMode,
    val webHandoffStatus: PersonalWebHandoffStatusModel,
)

object PersonalAccessPolicy {
    const val MAX_BUSY_INTERVALS = 256
    const val MAX_CONTACT_FIELD_LENGTH = 256
    const val OWNER_HOST_HANDOFF_GUIDANCE =
        "이 기기에서는 보호된 직접 웹 로그인을 지원하지 않습니다. 소유자 컴퓨터 화면에서 로그인을 계속한 뒤 상태를 다시 확인하세요."

    fun isVerifiedOwnerScope(scope: String?): Boolean = MobileScope.isMobileOwner(scope)

    fun canShareDeviceData(
        scope: String?,
        capabilities: PersonalAssistCapabilities,
        estopActive: Boolean,
        hostMode: HostMode,
        connected: Boolean,
    ): Boolean = connected &&
        isVerifiedOwnerScope(scope) &&
        capabilities.verified &&
        capabilities.deviceQuery &&
        !estopActive &&
        hostMode == HostMode.NORMAL

    fun canDecidePersonalAction(
        scope: String?,
        capabilities: PersonalAssistCapabilities,
        estopActive: Boolean,
        hostMode: HostMode,
        connected: Boolean,
        action: PersonalActionSummaryModel,
    ): Boolean = canOperatePersonalAction(scope, capabilities, estopActive, hostMode, connected) &&
        action.isAwaitingDecision

    fun canOperatePersonalAction(
        scope: String?,
        capabilities: PersonalAssistCapabilities,
        estopActive: Boolean,
        hostMode: HostMode,
        connected: Boolean,
    ): Boolean = connected &&
        isVerifiedOwnerScope(scope) &&
        capabilities.verified &&
        capabilities.action &&
        !estopActive &&
        hostMode == HostMode.NORMAL

    fun blockReasonForScope(
        scope: String?,
        capabilities: PersonalAssistCapabilities,
        estopActive: Boolean,
        hostMode: HostMode,
        connected: Boolean,
    ): String? = when {
        !connected -> "호스트와 연결되어 있지 않아 조회와 승인을 진행할 수 없습니다."
        MobileScope.fromWire(scope) == MobileScope.MOBILE_READONLY ->
            "보기 전용(mobile:readonly) 기기에서는 승인 및 기기 자료 공유를 실행할 수 없습니다."
        !isVerifiedOwnerScope(scope) ->
            "기기 권한 범위가 확인되지 않아 승인 및 자료 공유가 차단되었습니다."
        estopActive -> "전체 봇 멈춤이 켜져 있어 승인 및 자료 공유를 진행할 수 없습니다."
        hostMode != HostMode.NORMAL -> "현재 호스트 상태(${hostMode.labelKo})에서는 실행할 수 없습니다."
        !capabilities.verified -> "서버 기능 표지를 확인하지 못해 실행이 차단되었습니다."
        else -> null
    }

    fun filterAndClampBusyIntervals(
        rawIntervals: List<Pair<Long, Long>>,
        windowStartIso: String,
        windowEndIso: String,
    ): List<BusyInterval> {
        val winStart = runCatching { Instant.parse(windowStartIso) }.getOrNull()
            ?: runCatching { java.time.OffsetDateTime.parse(windowStartIso).toInstant() }.getOrNull()
            ?: return emptyList()
        val winEnd = runCatching { Instant.parse(windowEndIso) }.getOrNull()
            ?: runCatching { java.time.OffsetDateTime.parse(windowEndIso).toInstant() }.getOrNull()
            ?: return emptyList()
        if (!winStart.isBefore(winEnd)) return emptyList()
        val winStartMs = winStart.toEpochMilli()
        val winEndMs = winEnd.toEpochMilli()
        return rawIntervals.asSequence()
            .filter { (startMs, endMs) -> startMs < endMs && endMs > winStartMs && startMs < winEndMs }
            .map { (startMs, endMs) ->
                val clampedStart = maxOf(startMs, winStartMs) / 1000L * 1000L
                val clampedEnd = minOf(endMs, winEndMs) / 1000L * 1000L
                clampedStart to clampedEnd
            }
            .filter { (startMs, endMs) -> startMs < endMs }
            .sortedWith(compareBy<Pair<Long, Long>> { it.first }.thenBy { it.second })
            .take(MAX_BUSY_INTERVALS)
            .map { (startMs, endMs) ->
                BusyInterval(
                    start = Instant.ofEpochMilli(startMs).toString(),
                    end = Instant.ofEpochMilli(endMs).toString(),
                )
            }
            .toList()
    }

    fun filterSelectedContactFields(
        rawFields: Map<PersonalContactField, String>,
        allowedFields: List<PersonalContactField>,
    ): SelectedContactShare {
        val allowed = allowedFields.toSet()
        val sanitized = linkedMapOf<PersonalContactField, String>()
        for (field in allowedFields) {
            if (field !in allowed) continue
            val value = rawFields[field]?.trim().orEmpty()
            if (value.isEmpty() || value.toByteArray(Charsets.UTF_8).size > MAX_CONTACT_FIELD_LENGTH) continue
            if (value.any { it.isISOControl() }) continue
            sanitized[field] = value
        }
        return SelectedContactShare(fields = sanitized)
    }

    fun defaultMobileHandoffStatus(
        capabilities: PersonalAssistCapabilities,
        sessionId: String = "",
    ): PersonalWebHandoffStatusModel = if (!capabilities.verified || !capabilities.webHandoff) {
        PersonalWebHandoffStatusModel(
            sessionId = sessionId,
            botId = "",
            siteId = "",
            origin = "",
            accountId = "",
            persistenceMode = "",
            state = PersonalWebHandoffState.UNAVAILABLE,
            supportsDirectHandoffOnDevice = false,
            guidance = "서버에서 웹 로그인 인계 기능이 꺼져 있거나 확인할 수 없습니다.",
        )
    } else {
        PersonalWebHandoffStatusModel(
            sessionId = sessionId,
            botId = "",
            siteId = "",
            origin = "",
            accountId = "",
            persistenceMode = "",
            state = PersonalWebHandoffState.OWNER_HOST_REQUIRED,
            supportsDirectHandoffOnDevice = false,
            guidance = OWNER_HOST_HANDOFF_GUIDANCE,
        )
    }
}
