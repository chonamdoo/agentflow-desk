package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

enum class CliProviderId(val wire: String, val displayName: String) {
    CLAUDE("claude", "Claude CLI"),
    CODEX("codex", "Codex CLI"),
    AGY("agy", "Antigravity CLI");

    companion object {
        fun fromWire(raw: String?): CliProviderId? = when (raw?.trim()?.lowercase()) {
            "claude", "claude-code" -> CLAUDE
            "codex" -> CODEX
            "agy", "antigravity" -> AGY
            else -> null
        }
    }
}

enum class CapabilityAvailability {
    AVAILABLE,
    UNAVAILABLE,
    UNKNOWN,
}

@Immutable
data class CapabilityDecision(
    val availability: CapabilityAvailability = CapabilityAvailability.UNKNOWN,
    val reason: String? = null,
) {
    val isAvailable: Boolean
        get() = availability == CapabilityAvailability.AVAILABLE
}

@Immutable
data class AndroidAppUpdateInfo(
    val installedVersion: String = "",
    val versionCode: Int = 0,
    val channelLabel: String = "Google Play · 기기 스토어",
    val remoteInstallSupported: Boolean = false,
)

enum class ServerUpdatePhase(val labelKo: String) {
    IDLE("대기"),
    INSTALLING("설치 중"),
    INSTALLED("설치 완료"),
    RESTARTING("재시작 중"),
    FAILED("설치 실패");

    companion object {
        fun fromWire(raw: String?): ServerUpdatePhase = when (raw?.trim()?.lowercase()) {
            "installing" -> INSTALLING
            "installed" -> INSTALLED
            "restarting" -> RESTARTING
            "failed" -> FAILED
            else -> IDLE
        }
    }
}

enum class ServerUpdateMode(val wire: String, val labelKo: String) {
    OFF("off", "끄기"),
    NOTIFY("notify", "알림"),
    AUTO("auto", "자동 확인");

    companion object {
        fun fromWire(raw: String?): ServerUpdateMode = when (raw?.trim()?.lowercase()) {
            "off" -> OFF
            "auto" -> AUTO
            else -> NOTIFY
        }
    }
}

enum class ServerInstallSource(val wire: String, val labelKo: String) {
    SOURCE("source", "소스 빌드"),
    PACKAGED("packaged", "패키지 설치"),
    DESKTOP("desktop", "데스크톱 앱");

    companion object {
        fun fromWire(raw: String?): ServerInstallSource = when (raw?.trim()?.lowercase()) {
            "packaged" -> PACKAGED
            "desktop" -> DESKTOP
            else -> SOURCE
        }
    }
}

enum class UpdateRemoteBlockReason(
    val labelKo: String,
    val detailKo: String,
    val isTransient: Boolean,
) {
    MOBILE_SESSION_FORBIDDEN(
        labelKo = "서버 거절 · HTTP 403",
        detailKo = "서버가 모바일 세션의 원격 설치·재시작을 거절했습니다 (HTTP 403). 데스크톱에서 직접 진행하세요.",
        isTransient = false,
    ),
    MOBILE_POLICY_BLOCKED(
        labelKo = "모바일 정책 차단 · 데스크톱 전용",
        detailKo = "모바일 세션 정책상 원격 CLI 업데이트를 실행하지 않습니다. 데스크톱에서 직접 진행하세요.",
        isTransient = false,
    ),
    READ_ONLY_SCOPE(
        labelKo = "보기만 권한 · 정책 차단",
        detailKo = "보기만 권한에서는 원격 업데이트를 실행할 수 없습니다.",
        isTransient = false,
    ),
    CAPABILITY_DISABLED(
        labelKo = "서버 기능 비활성",
        detailKo = "서버 기능 표지에서 원격 업데이트 기능이 비활성화되어 있습니다. 데스크톱에서 수동으로 업데이트하세요.",
        isTransient = false,
    ),
    CAPABILITY_UNKNOWN(
        labelKo = "기능 표지 미확인 · 차단",
        detailKo = "서버 기능 표지를 확인하지 못해 원격 설치를 허용하지 않습니다.",
        isTransient = false,
    ),
    ESTOP_ACTIVE(
        labelKo = "전체 정지 중 · HTTP 403",
        detailKo = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다 (HTTP 403).",
        isTransient = true,
    ),
    HOST_BOOT_HOLD(
        labelKo = "호스트 보류 · HTTP 409",
        detailKo = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다 (HTTP 409).",
        isTransient = true,
    ),
    CONFLICT_409(
        labelKo = "충돌·보류 · HTTP 409",
        detailKo = "서버가 충돌 또는 진행 중 작업으로 요청을 보류했습니다 (HTTP 409).",
        isTransient = true,
    ),
    OFFLINE(
        labelKo = "연결 없음",
        detailKo = "호스트에 연결되어 있지 않아 원격 업데이트를 실행할 수 없습니다.",
        isTransient = true,
    ),
}

enum class RemoteUpdateAccess(val labelKo: String) {
    AVAILABLE("원격 갱신 가능"),
    SERVER_FORBIDDEN_403("서버 거절 · HTTP 403"),
    CONFLICT_409("충돌·보류 · HTTP 409"),
    MOBILE_POLICY_BLOCKED("모바일 정책 차단 · 데스크톱 전용"),
    CAPABILITY_UNAVAILABLE("기능 비활성화"),
    CAPABILITY_UNKNOWN("기능 표지 미확인 · 차단"),
    READ_ONLY_BLOCKED("보기만 권한 · 정책 차단"),
    OFFLINE_OR_ERROR("상태 확인 불가 · 오류"),
}

@Immutable
data class ServerInstalledVersion(
    val version: String,
    val isCurrent: Boolean,
    val isValid: Boolean,
)

@Immutable
data class ServerHealthyCache(
    val version: String,
    val latestVersion: String? = null,
    val checkedAt: String? = null,
    val source: ServerInstallSource = ServerInstallSource.SOURCE,
)

@Immutable
data class ServerDeskUpdateStatus(
    val currentVersion: String,
    val latestVersion: String? = null,
    val updateAvailable: Boolean = false,
    val checkEnabled: Boolean = true,
    val mode: ServerUpdateMode = ServerUpdateMode.NOTIFY,
    val source: ServerInstallSource = ServerInstallSource.SOURCE,
    val phase: ServerUpdatePhase = ServerUpdatePhase.IDLE,
    val targetVersion: String? = null,
    val progressMessage: String? = null,
    val checkError: String? = null,
    val installError: String? = null,
    val checkedAt: String? = null,
    val manualUpdateCommand: String = "",
    val canRestart: Boolean = false,
    val restartCommand: String = "",
    val installedVersions: ImmutableList<ServerInstalledVersion> = persistentListOf(),
    val rollbackTo: String? = null,
    val canRollback: Boolean = false,
    val warning: String? = null,
    val remoteInstallBlockedReason: UpdateRemoteBlockReason? = null,
) {
    val hasValidCurrentSemVer: Boolean
        get() = UpdateAccessPolicy.isStrictSemVer(currentVersion)

    val hasValidLatestSemVer: Boolean
        get() = UpdateAccessPolicy.isStrictSemVer(latestVersion)

    val effectiveUpdateAvailable: Boolean
        get() = updateAvailable &&
            checkEnabled &&
            checkError.isNullOrBlank() &&
            installError.isNullOrBlank() &&
            hasValidCurrentSemVer &&
            hasValidLatestSemVer

    val isConfirmedUpToDate: Boolean
        get() = checkEnabled &&
            checkError.isNullOrBlank() &&
            installError.isNullOrBlank() &&
            !effectiveUpdateAvailable &&
            hasValidCurrentSemVer &&
            hasValidLatestSemVer

    val preservedVersionAfterFailure: String?
        get() {
            if (phase != ServerUpdatePhase.FAILED && installError.isNullOrBlank()) return null
            val current = currentVersion.trim().takeIf { it.isNotEmpty() } ?: return null
            val currentRecord = installedVersions.firstOrNull { it.isCurrent }
            if (currentRecord != null && !currentRecord.isValid) return null
            return current
        }

    fun toHealthyCacheIfValid(): ServerHealthyCache? {
        val current = currentVersion.trim().takeIf { it.isNotEmpty() } ?: return null
        if (phase == ServerUpdatePhase.FAILED || !installError.isNullOrBlank()) return null
        val currentRecord = installedVersions.firstOrNull { it.isCurrent }
        if (currentRecord != null && !currentRecord.isValid) return null
        return ServerHealthyCache(
            version = current,
            latestVersion = latestVersion?.trim()?.takeIf { it.isNotEmpty() },
            checkedAt = checkedAt?.trim()?.takeIf { it.isNotEmpty() },
            source = source,
        )
    }
}

enum class CliInstallState(val labelKo: String, val tone: StatusTone) {
    READY("설치됨", StatusTone.DONE),
    BROKEN("깨진 설치", StatusTone.FAILED),
    MISSING("미설치", StatusTone.NEEDS),
    WARNING("점검 필요", StatusTone.NEEDS),
    UNKNOWN("확인 불가", StatusTone.IDLE),
}

enum class CliUpdatePhase(val labelKo: String) {
    IDLE("대기"),
    UPDATING("업데이트 중");

    companion object {
        fun fromWire(raw: String?): CliUpdatePhase = when (raw?.trim()?.lowercase()) {
            "updating" -> UPDATING
            else -> IDLE
        }
    }
}

enum class CliUpdateOutcome(val labelKo: String, val tone: StatusTone) {
    UPDATED("업데이트됨", StatusTone.DONE),
    UNCHANGED("최신 상태", StatusTone.IDLE),
    FAILED("업데이트 실패", StatusTone.FAILED),
    UNKNOWN("결과 확인 불가", StatusTone.NEEDS);

    companion object {
        fun fromWire(raw: String?): CliUpdateOutcome = when (raw?.trim()?.lowercase()) {
            "updated" -> UPDATED
            "unchanged" -> UNCHANGED
            "failed" -> FAILED
            else -> UNKNOWN
        }
    }
}

@Immutable
data class BrokenCliExecutable(
    val path: String,
    val code: String = "unknown",
    val reason: String,
    val target: String? = null,
)

enum class CliUpdateCheckStatus(val labelKo: String, val tone: StatusTone) {
    UP_TO_DATE("최신", StatusTone.DONE),
    UPDATE_AVAILABLE("새 버전 있음", StatusTone.NEEDS),
    UNSUPPORTED_INSTALL_METHOD("지원하지 않는 설치 방식", StatusTone.FAILED),
    UNAVAILABLE("새 판 확인 불가", StatusTone.IDLE),
    CHECK_ON_HOST("컴퓨터에서 확인", StatusTone.IDLE);

    companion object {
        fun fromWire(
            raw: String?,
            newVersionAvailable: Boolean?,
            latestVersion: String?,
        ): CliUpdateCheckStatus = when (raw?.trim()?.lowercase()) {
            "up_to_date" -> UP_TO_DATE
            "update_available" -> UPDATE_AVAILABLE
            "unsupported_install_method" -> UNSUPPORTED_INSTALL_METHOD
            "unavailable" -> UNAVAILABLE
            else -> when {
                newVersionAvailable == true -> UPDATE_AVAILABLE
                newVersionAvailable == false && !latestVersion.isNullOrBlank() -> UP_TO_DATE
                else -> UNAVAILABLE
            }
        }

        fun fromMobileSummaryDisplayState(
            raw: String?,
            currentVersion: String?,
            latestVersion: String?,
        ): CliUpdateCheckStatus {
            val normalized = raw?.trim()?.lowercase()
            return when (normalized) {
                "up_to_date" -> if (currentVersion.isNullOrBlank() || latestVersion.isNullOrBlank()) {
                    UNAVAILABLE
                } else {
                    UP_TO_DATE
                }
                "update_available" -> UPDATE_AVAILABLE
                "unsupported_install_method" -> UNSUPPORTED_INSTALL_METHOD
                "unavailable" -> UNAVAILABLE
                "updating" -> UNAVAILABLE
                else -> CHECK_ON_HOST
            }
        }
    }
}

enum class CliPostUpdateCheckStatus(val labelKo: String, val tone: StatusTone) {
    PASSED("설치 후 확인 완료", StatusTone.DONE),
    DEGRADED("일부 항목 확인 필요", StatusTone.NEEDS),
    UNVERIFIED("설치 후 확인 미완료", StatusTone.IDLE);

    companion object {
        fun fromWire(raw: String?): CliPostUpdateCheckStatus = when (raw?.trim()?.lowercase()) {
            "passed" -> PASSED
            "degraded" -> DEGRADED
            else -> UNVERIFIED
        }
    }
}

@Immutable
data class ProviderCliAutoUpdateReadOnly(
    val enabled: Boolean = false,
    val effectiveEnabled: Boolean = false,
    val eligible: Boolean = false,
    val deferReason: String? = null,
    val nextEligibleAt: String? = null,
    val retryCount: Int = 0,
    val maxRetries: Int = 1,
    val autoPausedReason: String? = null,
) {
    val badgeLabelKo: String
        get() = when {
            !autoPausedReason.isNullOrBlank() -> "일시 중지"
            effectiveEnabled -> "켜짐"
            enabled -> "켜짐 (비활성)"
            else -> "꺼짐"
        }

    val badgeTone: StatusTone
        get() = when {
            !autoPausedReason.isNullOrBlank() -> StatusTone.NEEDS
            effectiveEnabled -> StatusTone.DONE
            else -> StatusTone.IDLE
        }
}

@Immutable
data class ProviderCliPostUpdateCheckSummary(
    val status: CliPostUpdateCheckStatus = CliPostUpdateCheckStatus.UNVERIFIED,
    val issues: ImmutableList<String> = persistentListOf(),
)

@Immutable
data class ProviderCliLastUpdate(
    val startedAt: String,
    val finishedAt: String,
    val outcome: CliUpdateOutcome,
    val beforeVersion: String? = null,
    val afterVersion: String? = null,
    val exitCode: Int? = null,
    val detail: String = "",
    val trigger: String? = null,
    val targetVersion: String? = null,
    val outcomeDetail: String? = null,
    val failureClass: String? = null,
)

@Immutable
data class ProviderCliHealthyCache(
    val version: String,
    val executablePath: String? = null,
    val loggedIn: Boolean? = null,
    val checkedAt: String? = null,
)

@Immutable
data class ProviderCliToolStatus(
    val provider: CliProviderId,
    val label: String = provider.displayName,
    val installState: CliInstallState = CliInstallState.UNKNOWN,
    val installed: Boolean = false,
    val currentVersion: String? = null,
    val lastHealthyCache: ProviderCliHealthyCache? = null,
    val unconfirmedObservedVersion: String? = null,
    val executablePath: String? = null,
    val loggedIn: Boolean? = null,
    val setupMessage: String = "",
    val setupDetail: String? = null,
    val brokenExecutables: ImmutableList<BrokenCliExecutable> = persistentListOf(),
    val latestVersion: String? = null,
    val newVersionAvailable: Boolean? = null,
    val checkStatus: CliUpdateCheckStatus = CliUpdateCheckStatus.UNAVAILABLE,
    val latestPublishedAt: String? = null,
    val checkedAt: String? = null,
    val installMethod: String? = null,
    val autoUpdate: ProviderCliAutoUpdateReadOnly? = null,
    val postUpdateCheck: ProviderCliPostUpdateCheckSummary? = null,
    val updatePhase: CliUpdatePhase = CliUpdatePhase.IDLE,
    val lastUpdate: ProviderCliLastUpdate? = null,
    val afReinstallNeeded: Boolean = false,
    val afReinstallRoots: ImmutableList<String>? = null,
    val remoteUpdateAccess: RemoteUpdateAccess = RemoteUpdateAccess.CAPABILITY_UNKNOWN,
    val remoteBlockMessage: String? = null,
    val probeHttpStatus: Int? = null,
    val probeError: String? = null,
) {
    val isCurrentlyRunnable: Boolean
        get() = installed &&
            installState != CliInstallState.BROKEN &&
            installState != CliInstallState.MISSING &&
            installState != CliInstallState.UNKNOWN

    val isConfirmedUnrunnable: Boolean
        get() = installState == CliInstallState.BROKEN || installState == CliInstallState.MISSING

    val isUnknownState: Boolean
        get() = installState == CliInstallState.UNKNOWN

    val statusPillLabelKo: String
        get() = if (installState == CliInstallState.WARNING && loggedIn == false) {
            "로그인 필요"
        } else {
            installState.labelKo
        }

    val preservedVersionAfterFailure: String?
        get() {
            val record = lastUpdate ?: return null
            if (record.outcome != CliUpdateOutcome.FAILED) return null
            if (!isCurrentlyRunnable) return null
            val live = currentVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            val before = record.beforeVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            return if (live == before) live else null
        }

    fun toHealthyCacheIfReady(checkedAt: String? = null): ProviderCliHealthyCache? {
        if (!isCurrentlyRunnable) return null
        if (installState != CliInstallState.READY) return null
        val version = currentVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return ProviderCliHealthyCache(
            version = version,
            executablePath = executablePath,
            loggedIn = loggedIn,
            checkedAt = checkedAt,
        )
    }
}

@Immutable
data class SystemCliToolStatus(
    val id: String,
    val label: String,
    val installState: CliInstallState,
    val installed: Boolean,
    val version: String? = null,
    val executablePath: String? = null,
    val loggedIn: Boolean? = null,
    val message: String = "",
    val brokenExecutables: ImmutableList<BrokenCliExecutable> = persistentListOf(),
) {
    val statusPillLabelKo: String
        get() = if (installState == CliInstallState.WARNING && loggedIn == false) {
            "로그인 필요"
        } else {
            installState.labelKo
        }
}

@Immutable
data class HostUpdatesOverview(
    val serverUpdate: ServerDeskUpdateStatus? = null,
    val serverHealthyCache: ServerHealthyCache? = null,
    val serverUpdateError: String? = null,
    val serverUpdateErrorStatus: Int? = null,
    val serverRuntimeBlockReason: UpdateRemoteBlockReason? = null,
    val setupCheckedAt: String? = null,
    val setupReady: Boolean? = null,
    val providerCliTools: ImmutableList<ProviderCliToolStatus> = persistentListOf(),
    val systemCliTools: ImmutableList<SystemCliToolStatus> = persistentListOf(),
    val setupWarnings: ImmutableList<String> = persistentListOf(),
    val setupError: String? = null,
    val appSelfUpdateCapability: CapabilityDecision = CapabilityDecision(),
    val providersCliUpdateCapability: CapabilityDecision = CapabilityDecision(),
    val capabilitiesError: String? = null,
    val hostMode: String? = null,
    val estopActive: Boolean? = null,
) {
    val hasServerHealthyCache: Boolean
        get() = serverHealthyCache != null

    val hasProviderHealthyCache: Boolean
        get() = providerCliTools.any { it.lastHealthyCache != null }

    val hasPartialOrLoadError: Boolean
        get() = !serverUpdateError.isNullOrBlank() ||
            !setupError.isNullOrBlank() ||
            !capabilitiesError.isNullOrBlank() ||
            providerCliTools.any {
                it.remoteUpdateAccess == RemoteUpdateAccess.OFFLINE_OR_ERROR ||
                    it.remoteUpdateAccess == RemoteUpdateAccess.CONFLICT_409 ||
                    !it.probeError.isNullOrBlank()
            }
}

@Immutable
data class UpdatesUiState(
    val androidApp: AndroidAppUpdateInfo = AndroidAppUpdateInfo(),
    val overview: HostUpdatesOverview = HostUpdatesOverview(),
    val isLoading: Boolean = false,
    val isRefreshing: Boolean = false,
    val isMutating: Boolean = false,
    val activeScope: String = MobileScope.MOBILE_READONLY.wire,
    val lastActionMessage: String? = null,
    val lastActionError: String? = null,
    val lastBlockedReason: UpdateRemoteBlockReason? = null,
    val authExpired: Boolean = false,
)

enum class UpdateActionFailureKind {
    FORBIDDEN_MOBILE_SCOPE,
    READ_ONLY_SCOPE,
    CAPABILITY_UNAVAILABLE,
    ESTOP_ACTIVE,
    HOST_BOOT_HOLD,
    CONFLICT_409,
    PROVIDER_DISABLED,
    PROVIDER_NOT_INSTALLED,
    UPDATE_IN_PROGRESS,
    UPDATE_DEFERRED,
    OFFLINE,
    SERVER_ERROR,
}

class UpdateActionException(
    val kind: UpdateActionFailureKind,
    val code: String? = null,
    val httpStatus: Int? = null,
    val capability: String? = null,
    val reason: String? = null,
    val deferReason: String? = null,
    override val message: String,
) : IllegalStateException(message)

object UpdateAccessPolicy {
    private val STRICT_SEMVER_REGEX = Regex("""^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$""")

    fun deferReasonLabelKo(reason: String?): String? {
        val normalized = reason?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        return when (normalized) {
            "af_run_active" -> "진행 중인 af 작업 종료 대기 (af_run_active)"
            "provider_turn_running" -> "실행 중인 대화 턴 종료 대기 (provider_turn_running)"
            "approval_pending" -> "승인 대기 중 (approval_pending)"
            "auth_in_progress" -> "공식 CLI 로그인 진행 중 (auth_in_progress)"
            "state_unknown" -> "작업 상태 확인 불가로 보류 (state_unknown)"
            "release_soak_pending" -> "배포 후 24시간 출시 대기 중 (release_soak_pending)"
            "retry_backoff" -> "일시 오류 후 24시간 재시도 대기 중 (retry_backoff)"
            "host_boot_hold" -> "호스트 보류 상태 (host_boot_hold)"
            "estop_active" -> "전체 정지 활성 (estop_active)"
            "provider_disabled" -> "프로바이더 꺼짐 (provider_disabled)"
            "unsupported_install_method" -> "지원하지 않는 설치 방식 (unsupported_install_method)"
            else -> "업데이트 보류 ($normalized)"
        }
    }

    fun installMethodLabelKo(method: String?): String? {
        val normalized = method?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        return when (normalized) {
            "native" -> "공식 설치"
            "npm" -> "npm"
            "homebrew", "brew" -> "Homebrew"
            "nix" -> "Nix"
            "snap" -> "Snap"
            "system_package" -> "시스템 패키지"
            "unknown" -> "설치 방식 확인 불가"
            else -> method.trim()
        }
    }

    fun outcomeDetailLabelKo(detail: String?): String? {
        val normalized = detail?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        return when (normalized) {
            "upgraded" -> "버전 상향 확인"
            "unchanged" -> "버전 변경 없음"
            "downgraded" -> "버전 하향으로 실패 기록"
            "binary_path_changed" -> "실행 파일 경로 변경 감지"
            "auth_or_source_error" -> "인증·권한 또는 출처 검증 실패"
            "transient_network" -> "일시 네트워크 오류"
            "timeout" -> "설치 제한 시간 초과"
            "estop_active" -> "전체 정지로 중단"
            "server_restarted" -> "서버 재기동으로 결과 미확정"
            "nonzero_exit" -> "설치 명령 오류 종료"
            "version_unparseable" -> "설치 후 버전 해석 불가"
            else -> normalized
        }
    }

    fun isStrictSemVer(raw: String?): Boolean {
        val trimmed = raw?.trim() ?: return false
        if (trimmed.isEmpty()) return false
        return STRICT_SEMVER_REGEX.matches(trimmed)
    }

    fun isReadOnlyScope(scope: String?): Boolean =
        MobileScope.fromWire(scope) == MobileScope.MOBILE_READONLY

    fun isMobileScope(scope: String?): Boolean {
        val normalized = scope?.trim()?.lowercase().orEmpty()
        return normalized.isEmpty() ||
            normalized == "mobile:readonly" ||
            normalized == "readonly" ||
            normalized == "mobile:standard" ||
            normalized == "standard" ||
            normalized.startsWith("mobile:")
    }

    fun resolveServerRemoteInstallBlock(
        scope: String?,
        capability: CapabilityDecision,
        hostMode: String? = null,
        estopActive: Boolean? = null,
        runtimeBlock: UpdateRemoteBlockReason? = null,
    ): UpdateRemoteBlockReason? {
        if (isReadOnlyScope(scope)) return UpdateRemoteBlockReason.READ_ONLY_SCOPE
        return when (capability.availability) {
            CapabilityAvailability.UNAVAILABLE -> UpdateRemoteBlockReason.CAPABILITY_DISABLED
            CapabilityAvailability.UNKNOWN -> when (runtimeBlock) {
                UpdateRemoteBlockReason.CAPABILITY_DISABLED,
                UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN,
                UpdateRemoteBlockReason.READ_ONLY_SCOPE,
                -> runtimeBlock
                else -> UpdateRemoteBlockReason.CAPABILITY_UNKNOWN
            }
            CapabilityAvailability.AVAILABLE -> when {
                runtimeBlock != null && !runtimeBlock.isTransient -> runtimeBlock
                HostMode.fromWire(hostMode) == HostMode.BOOT_HOLD -> UpdateRemoteBlockReason.HOST_BOOT_HOLD
                estopActive == true -> UpdateRemoteBlockReason.ESTOP_ACTIVE
                runtimeBlock != null -> runtimeBlock
                else -> null
            }
        }
    }

    fun resolveProviderCliRemoteAccess(
        scope: String?,
        capability: CapabilityDecision,
        probeAccess: RemoteUpdateAccess,
    ): Pair<RemoteUpdateAccess, String?> {
        if (isReadOnlyScope(scope)) {
            return RemoteUpdateAccess.READ_ONLY_BLOCKED to UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo
        }
        if (probeAccess == RemoteUpdateAccess.SERVER_FORBIDDEN_403) {
            return RemoteUpdateAccess.SERVER_FORBIDDEN_403 to UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo
        }
        if (probeAccess == RemoteUpdateAccess.CONFLICT_409) {
            return RemoteUpdateAccess.CONFLICT_409 to UpdateRemoteBlockReason.CONFLICT_409.detailKo
        }
        if (probeAccess == RemoteUpdateAccess.CAPABILITY_UNAVAILABLE ||
            capability.availability == CapabilityAvailability.UNAVAILABLE
        ) {
            return RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
        }
        if (probeAccess == RemoteUpdateAccess.OFFLINE_OR_ERROR) {
            return RemoteUpdateAccess.OFFLINE_OR_ERROR to null
        }
        if (isMobileScope(scope)) {
            return RemoteUpdateAccess.MOBILE_POLICY_BLOCKED to UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED.detailKo
        }
        if (capability.availability == CapabilityAvailability.UNKNOWN ||
            probeAccess == RemoteUpdateAccess.CAPABILITY_UNKNOWN
        ) {
            return RemoteUpdateAccess.CAPABILITY_UNKNOWN to UpdateRemoteBlockReason.CAPABILITY_UNKNOWN.detailKo
        }
        return when (probeAccess) {
            RemoteUpdateAccess.READ_ONLY_BLOCKED ->
                RemoteUpdateAccess.READ_ONLY_BLOCKED to UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo
            RemoteUpdateAccess.MOBILE_POLICY_BLOCKED ->
                RemoteUpdateAccess.MOBILE_POLICY_BLOCKED to UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED.detailKo
            RemoteUpdateAccess.AVAILABLE ->
                RemoteUpdateAccess.AVAILABLE to null
            else ->
                RemoteUpdateAccess.CAPABILITY_UNKNOWN to UpdateRemoteBlockReason.CAPABILITY_UNKNOWN.detailKo
        }
    }

    fun canRequestServerInstall(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        if (!overview.serverUpdateError.isNullOrBlank()) return false
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = overview.serverRuntimeBlockReason ?: status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        if (status.phase == ServerUpdatePhase.INSTALLING || status.phase == ServerUpdatePhase.RESTARTING) return false
        return status.effectiveUpdateAvailable
    }

    fun canRequestServerRestart(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        if (!overview.serverUpdateError.isNullOrBlank()) return false
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = overview.serverRuntimeBlockReason ?: status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        return status.canRestart && status.phase == ServerUpdatePhase.INSTALLED
    }

    fun canRequestServerRollback(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        if (!overview.serverUpdateError.isNullOrBlank()) return false
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = overview.serverRuntimeBlockReason ?: status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        return status.canRollback &&
            status.phase != ServerUpdatePhase.INSTALLING &&
            status.phase != ServerUpdatePhase.RESTARTING
    }

    fun canRequestProviderCliUpdate(
        scope: String?,
        capability: CapabilityDecision,
        tool: ProviderCliToolStatus?,
    ): Boolean {
        if (tool == null || !tool.isCurrentlyRunnable) return false
        val (resolvedAccess, _) = resolveProviderCliRemoteAccess(
            scope = scope,
            capability = capability,
            probeAccess = tool.remoteUpdateAccess,
        )
        if (resolvedAccess != RemoteUpdateAccess.AVAILABLE) return false
        return tool.updatePhase != CliUpdatePhase.UPDATING
    }

    fun serverDiagnosticsSummary(
        fallbackServerVersion: String?,
        status: ServerDeskUpdateStatus?,
        healthyCache: ServerHealthyCache?,
        error: String?,
    ): String {
        if (status == null) {
            val cachedVer = healthyCache?.version?.takeIf { it.isNotBlank() }
            val fallbackVer = fallbackServerVersion?.takeIf { it.isNotBlank() }
            return when {
                !error.isNullOrBlank() && cachedVer != null -> "$cachedVer · 최신 확인 실패 (캐시)"
                !error.isNullOrBlank() && fallbackVer != null -> "$fallbackVer · 확인 실패"
                !error.isNullOrBlank() -> "확인 실패"
                cachedVer != null -> "$cachedVer (캐시)"
                fallbackVer != null -> fallbackVer
                else -> "확인 불가"
            }
        }
        val current = status.currentVersion.takeIf { it.isNotBlank() }
            ?: if (status.phase == ServerUpdatePhase.FAILED || !status.installError.isNullOrBlank()) {
                null
            } else {
                fallbackServerVersion?.takeIf { it.isNotBlank() }
            }
        val base = current ?: "확인 불가"
        val core = when {
            status.preservedVersionAfterFailure != null ->
                "$base · 설치 실패 (기존 버전 유지)"
            status.phase == ServerUpdatePhase.FAILED || !status.installError.isNullOrBlank() ->
                "$base · 설치 실패 (유지 미확인)"
            status.phase == ServerUpdatePhase.INSTALLING ->
                "$base · 설치 중${status.targetVersion?.let { " ($it)" }.orEmpty()}"
            status.phase == ServerUpdatePhase.INSTALLED ->
                "$base · 설치 완료${status.targetVersion?.let { " ($it)" }.orEmpty()}"
            status.phase == ServerUpdatePhase.RESTARTING ->
                "$base · 재시작 중"
            status.effectiveUpdateAvailable && !status.latestVersion.isNullOrBlank() ->
                "$base → ${status.latestVersion} 확인됨"
            !status.checkEnabled -> "$base · 확인 꺼짐"
            !status.checkError.isNullOrBlank() -> "$base · 확인 오류"
            status.isConfirmedUpToDate -> "$base · 최신"
            !status.hasValidCurrentSemVer || (!status.latestVersion.isNullOrBlank() && !status.hasValidLatestSemVer) ->
                "$base · 확인 불가"
            else -> "$base · 확인 대기"
        }
        return when {
            error.isNullOrBlank() -> core
            healthyCache != null -> "$core · 최신 확인 실패 (캐시)"
            else -> "$core · 확인 실패"
        }
    }

    fun cliDiagnosticsSummary(
        tools: List<ProviderCliToolStatus>,
        setupError: String? = null,
    ): String {
        if (tools.isEmpty()) return if (!setupError.isNullOrBlank()) "확인 실패" else "확인 불가"
        val body = tools.joinToString(" · ") { tool ->
            val shortName = when (tool.provider) {
                CliProviderId.CLAUDE -> "Claude"
                CliProviderId.CODEX -> "Codex"
                CliProviderId.AGY -> "Antigravity"
            }
            val detail = when {
                tool.installState == CliInstallState.BROKEN -> "깨진 설치"
                tool.installState == CliInstallState.MISSING -> "미설치"
                tool.installState == CliInstallState.UNKNOWN -> "확인 불가"
                tool.preservedVersionAfterFailure != null ->
                    "${tool.preservedVersionAfterFailure} (실패·기존 유지)"
                tool.lastUpdate?.outcome == CliUpdateOutcome.FAILED ->
                    "${tool.currentVersion ?: "설치됨"} (업데이트 실패)"
                tool.installState == CliInstallState.WARNING && tool.loggedIn == false ->
                    if (!tool.currentVersion.isNullOrBlank()) "${tool.currentVersion} (로그인 필요)" else "로그인 필요"
                !tool.currentVersion.isNullOrBlank() -> tool.currentVersion
                else -> "설치됨"
            }
            "$shortName $detail"
        }
        val hasHealthyCache = tools.any { it.lastHealthyCache != null }
        return when {
            setupError.isNullOrBlank() -> body
            hasHealthyCache -> "$body · 최신 진단 실패 (이전 정상 관측 보관)"
            else -> "$body · 진단 실패"
        }
    }

    fun remoteInstallBoundarySummary(
        scope: String?,
        overview: HostUpdatesOverview,
    ): String {
        val serverBlock = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = overview.serverRuntimeBlockReason ?: overview.serverUpdate?.remoteInstallBlockedReason,
        )
        if (serverBlock == UpdateRemoteBlockReason.READ_ONLY_SCOPE) {
            return if (overview.providerCliTools.any { !it.probeError.isNullOrBlank() }) {
                "차단됨 (보기만 권한 · 정책 차단) · CLI 조회 오류"
            } else {
                "차단됨 (보기만 권한 · 정책 차단)"
            }
        }
        val resolvedCliAccesses = overview.providerCliTools.map { tool ->
            resolveProviderCliRemoteAccess(
                scope = scope,
                capability = overview.providersCliUpdateCapability,
                probeAccess = tool.remoteUpdateAccess,
            ).first
        }
        val cliSummary = when {
            resolvedCliAccesses.isNotEmpty() && resolvedCliAccesses.all { it == RemoteUpdateAccess.SERVER_FORBIDDEN_403 } ->
                "CLI 서버 거절 (HTTP 403)"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.SERVER_FORBIDDEN_403 } ->
                "CLI 일부 서버 거절 (HTTP 403)"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.CONFLICT_409 } ->
                "CLI 충돌·보류 (HTTP 409)"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.CAPABILITY_UNAVAILABLE } ||
                overview.providersCliUpdateCapability.availability == CapabilityAvailability.UNAVAILABLE ->
                "CLI 기능 비활성"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.OFFLINE_OR_ERROR } ->
                "CLI 조회 오류"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.MOBILE_POLICY_BLOCKED } || isMobileScope(scope) ->
                "CLI 모바일 정책 차단"
            resolvedCliAccesses.any { it == RemoteUpdateAccess.CAPABILITY_UNKNOWN } ||
                overview.providersCliUpdateCapability.availability == CapabilityAvailability.UNKNOWN ->
                "CLI 기능 표지 미확인"
            else -> "CLI 원격 갱신 가능"
        }
        val serverSummary = when (serverBlock) {
            UpdateRemoteBlockReason.CAPABILITY_DISABLED -> "서버 기능 비활성"
            UpdateRemoteBlockReason.CAPABILITY_UNKNOWN -> "서버 기능 표지 미확인"
            UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN -> "서버 거절 (HTTP 403)"
            UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED -> "서버 모바일 정책 차단"
            UpdateRemoteBlockReason.HOST_BOOT_HOLD -> "서버 보류 차단 (HTTP 409)"
            UpdateRemoteBlockReason.CONFLICT_409 -> "서버 충돌 차단 (HTTP 409)"
            UpdateRemoteBlockReason.ESTOP_ACTIVE -> "서버 전체 정지 차단 (HTTP 403)"
            UpdateRemoteBlockReason.OFFLINE -> "오프라인 차단"
            UpdateRemoteBlockReason.READ_ONLY_SCOPE -> "보기만 권한 차단"
            null -> "서버 원격 설치 허용"
        }
        return "$serverSummary · $cliSummary"
    }
}
