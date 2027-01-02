package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class U19HostAvailabilityKind(val labelKo: String) {
    SUPPORTED_ONLINE("지원됨"),
    UNSUPPORTED("미지원"),
    OFFLINE("오프라인"),
    UNAUTHENTICATED("미인증"),
}

enum class U19ReadinessStep(val order: Int, val titleKo: String, val detailKo: String, val tone: StatusTone) {
    NO_HOST(1, "등록한 호스트가 없음", "호스트를 먼저 등록해 주세요.", StatusTone.NEEDS),
    OFFLINE_OR_REVOKED(2, "호스트 오프라인 또는 접근 차단", "연결이 끊겼거나 격리·철회된 상태예요. 철회된 기기는 다시 등록해 주세요.", StatusTone.FAILED),
    FETCH_FAILED(3, "설정 조회 실패", "재조회 전까지 준비 완료 여부를 확정하지 않아요.", StatusTone.NEEDS),
    SETUP_INCOMPLETE(4, "초기 설정 미완료", "초기 설정 저장은 연결된 로컬 데스크톱 소유자만 진행할 수 있어요.", StatusTone.NEEDS),
    PROVIDER_DISABLED(5, "프로바이더 비활성", "꺼짐 상태예요. 데스크톱에서 활성화할 수 있어요.", StatusTone.IDLE),
    CLI_MISSING_OR_BROKEN(6, "실행 가능한 CLI 없음", "호스트에 실행 가능한 CLI가 없거나 실행 파일이 깨졌어요.", StatusTone.FAILED),
    PROFILE_UNAUTHENTICATED(7, "전용 프로필 미인증", "전역 로그인과 별도로 전용 프로필 인증이 필요해요.", StatusTone.NEEDS),
    READY(8, "준비됨", "연결 및 실행 준비가 완료됐어요.", StatusTone.DONE),
}

@Immutable
data class U19ReadinessResult(
    val step: U19ReadinessStep,
    val availability: U19HostAvailabilityKind,
    val headlineKo: String,
    val detailKo: String,
    val fixCommand: String? = null,
    val loginDeferredToSession: Boolean = false,
)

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

object U19ReadinessClassifier {
    fun classify(
        hasHost: Boolean,
        isOnline: Boolean,
        authExpired: Boolean,
        hostMode: HostMode,
        setupFetchFailed: Boolean,
        setupCompleted: Boolean?,
        providerEnabled: Boolean = true,
        cliRunnable: Boolean = true,
        brokenSummary: String? = null,
        fixCommand: String? = null,
        profileAuthenticated: Boolean = true,
        loginDeferredToSession: Boolean = false,
    ): U19ReadinessResult = when {
        !hasHost -> U19ReadinessResult(
            step = U19ReadinessStep.NO_HOST,
            availability = U19HostAvailabilityKind.OFFLINE,
            headlineKo = U19ReadinessStep.NO_HOST.titleKo,
            detailKo = U19ReadinessStep.NO_HOST.detailKo,
        )
        authExpired -> U19ReadinessResult(
            step = U19ReadinessStep.OFFLINE_OR_REVOKED,
            availability = U19HostAvailabilityKind.UNAUTHENTICATED,
            headlineKo = "기기 인증이 만료됐거나 철회됐어요",
            detailKo = "다시 연결(재페어링)해 기기 권한을 복구해 주세요.",
        )
        !isOnline || hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING -> U19ReadinessResult(
            step = U19ReadinessStep.OFFLINE_OR_REVOKED,
            availability = U19HostAvailabilityKind.OFFLINE,
            headlineKo = if (!isOnline) "호스트가 오프라인이에요" else "호스트 상태 · ${hostMode.labelKo}",
            detailKo = "연결을 복구하거나 데스크톱 상태를 확인해 주세요.",
        )
        setupFetchFailed || hostMode == HostMode.BOOT_HOLD || hostMode == HostMode.UNKNOWN -> U19ReadinessResult(
            step = U19ReadinessStep.FETCH_FAILED,
            availability = U19HostAvailabilityKind.OFFLINE,
            headlineKo = U19ReadinessStep.FETCH_FAILED.titleKo,
            detailKo = if (hostMode == HostMode.BOOT_HOLD) {
                "호스트가 재개 대기(boot-hold) 중이라 설정 완료 여부를 확정할 수 없어요."
            } else {
                U19ReadinessStep.FETCH_FAILED.detailKo
            },
        )
        setupCompleted == false -> U19ReadinessResult(
            step = U19ReadinessStep.SETUP_INCOMPLETE,
            availability = U19HostAvailabilityKind.SUPPORTED_ONLINE,
            headlineKo = U19ReadinessStep.SETUP_INCOMPLETE.titleKo,
            detailKo = U19ReadinessStep.SETUP_INCOMPLETE.detailKo,
        )
        !providerEnabled -> U19ReadinessResult(
            step = U19ReadinessStep.PROVIDER_DISABLED,
            availability = U19HostAvailabilityKind.SUPPORTED_ONLINE,
            headlineKo = U19ReadinessStep.PROVIDER_DISABLED.titleKo,
            detailKo = U19ReadinessStep.PROVIDER_DISABLED.detailKo,
        )
        !cliRunnable -> U19ReadinessResult(
            step = U19ReadinessStep.CLI_MISSING_OR_BROKEN,
            availability = U19HostAvailabilityKind.SUPPORTED_ONLINE,
            headlineKo = if (!brokenSummary.isNullOrBlank()) "실행 파일 오류 감지" else "미설치",
            detailKo = brokenSummary?.takeIf { it.isNotBlank() } ?: U19ReadinessStep.CLI_MISSING_OR_BROKEN.detailKo,
            fixCommand = fixCommand?.takeIf { it.isNotBlank() },
        )
        !profileAuthenticated && !loginDeferredToSession -> U19ReadinessResult(
            step = U19ReadinessStep.PROFILE_UNAUTHENTICATED,
            availability = U19HostAvailabilityKind.UNAUTHENTICATED,
            headlineKo = U19ReadinessStep.PROFILE_UNAUTHENTICATED.titleKo,
            detailKo = "호스트 전역 CLI 로그인은 전용 프로필 인증 증거가 아니에요. 전용 프로필 인증을 따로 진행하세요.",
        )
        else -> U19ReadinessResult(
            step = U19ReadinessStep.READY,
            availability = U19HostAvailabilityKind.SUPPORTED_ONLINE,
            headlineKo = if (loginDeferredToSession) "세션 시작 시 확인" else "준비됨",
            detailKo = if (loginDeferredToSession) {
                "세션을 시작할 때 프로바이더 인증 상태를 확인합니다."
            } else {
                U19ReadinessStep.READY.detailKo
            },
            loginDeferredToSession = loginDeferredToSession,
        )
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
