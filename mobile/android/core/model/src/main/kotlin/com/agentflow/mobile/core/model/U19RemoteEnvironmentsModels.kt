package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class U19HostAvailabilityKind(val labelKo: String) {
    SUPPORTED_ONLINE("지원됨"),
    UNSUPPORTED("미지원"),
    OFFLINE("오프라인"),
    UNAUTHENTICATED("미인증"),
}

@Immutable
data class U19WriteGateDecision(
    val allowed: Boolean,
    val availability: U19HostAvailabilityKind,
    val lockReasonKo: String? = null,
)

object U19HostDisplayFormatter {
    fun formatHostLabel(
        name: String,
        hostId: String,
        allNames: Collection<String>,
    ): String {
        val cleanName = name.trim().ifEmpty { hostId.take(6).ifEmpty { "호스트" } }
        val duplicate = allNames.count { it.trim().equals(cleanName, ignoreCase = true) } > 1
        val shortId = hostId.trim().take(6)
        return if (duplicate && shortId.isNotEmpty()) "$cleanName · $shortId" else cleanName
    }
}

object U19RemoteWriteGate {
    fun evaluate(
        hasHost: Boolean,
        isOnline: Boolean,
        authExpired: Boolean,
        scope: String?,
        hostMode: HostMode,
        remoteEncryptedAvailable: Boolean,
        requiresEncryptedCapability: Boolean = true,
        remoteEncryptedReason: String? = null,
    ): U19WriteGateDecision = when {
        !hasHost || !isOnline -> U19WriteGateDecision(
            allowed = false,
            availability = U19HostAvailabilityKind.OFFLINE,
            lockReasonKo = "오프라인 상태에서는 원격 기능을 확인할 수 없어요.",
        )
        authExpired -> U19WriteGateDecision(
            allowed = false,
            availability = U19HostAvailabilityKind.UNAUTHENTICATED,
            lockReasonKo = "기기 인증이 만료돼 원격 기능이 잠겼어요. 다시 연결해 주세요.",
        )
        hostMode != HostMode.NORMAL -> U19WriteGateDecision(
            allowed = false,
            availability = U19HostAvailabilityKind.OFFLINE,
            lockReasonKo = if (hostMode == HostMode.UNKNOWN) {
                "알 수 없는 호스트 모드에서는 안전을 위해 변경을 차단해요."
            } else {
                "현재 호스트 상태(${hostMode.labelKo})에서는 원격 기능을 변경할 수 없어요."
            },
        )
        !MobileScope.isMobileOwner(scope.orEmpty()) -> U19WriteGateDecision(
            allowed = false,
            availability = U19HostAvailabilityKind.UNAUTHENTICATED,
            lockReasonKo = "보기만 권한(mobile:readonly)에서는 조회만 가능해요.",
        )
        requiresEncryptedCapability && !remoteEncryptedAvailable -> U19WriteGateDecision(
            allowed = false,
            availability = U19HostAvailabilityKind.UNSUPPORTED,
            lockReasonKo = remoteEncryptedReason?.takeIf { it.isNotBlank() }
                ?: "이 서버는 암호화 원격 기능(remote.encrypted)을 지원하지 않아요.",
        )
        else -> U19WriteGateDecision(
            allowed = true,
            availability = U19HostAvailabilityKind.SUPPORTED_ONLINE,
            lockReasonKo = null,
        )
    }
}
