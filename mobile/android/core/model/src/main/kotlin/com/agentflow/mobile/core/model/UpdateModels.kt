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
        detailKo = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.",
        isTransient = true,
    ),
    HOST_BOOT_HOLD(
        labelKo = "호스트 보류 · HTTP 409",
        detailKo = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.",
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
    MOBILE_POLICY_BLOCKED("모바일 정책 차단 · 데스크톱 전용"),
    CAPABILITY_UNAVAILABLE("기능 비활성화"),
    CAPABILITY_UNKNOWN("기능 표지 미확인 · 차단"),
    READ_ONLY_BLOCKED("보기만 권한 · 정책 차단"),
    OFFLINE_OR_ERROR("상태 확인 불가"),
}

@Immutable
data class ServerInstalledVersion(
    val version: String,
    val isCurrent: Boolean,
    val isValid: Boolean,
)

@Immutable
data class ServerDeskUpdateStatus(
    val currentVersion: String,
    val previousObservedVersion: String? = null,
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
    val preservedVersionAfterFailure: String?
        get() {
            if (phase != ServerUpdatePhase.FAILED && installError.isNullOrBlank()) return null
            val current = currentVersion.trim().takeIf { it.isNotEmpty() } ?: return null
            val currentRecord = installedVersions.firstOrNull { it.isCurrent }
            if (currentRecord != null && !currentRecord.isValid) return null
            return current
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

@Immutable
data class ProviderCliLastUpdate(
    val startedAt: String,
    val finishedAt: String,
    val outcome: CliUpdateOutcome,
    val beforeVersion: String? = null,
    val afterVersion: String? = null,
    val exitCode: Int? = null,
    val detail: String = "",
)

@Immutable
data class ProviderCliToolStatus(
    val provider: CliProviderId,
    val label: String = provider.displayName,
    val installState: CliInstallState = CliInstallState.UNKNOWN,
    val installed: Boolean = false,
    val currentVersion: String? = null,
    val previousObservedVersion: String? = null,
    val executablePath: String? = null,
    val loggedIn: Boolean? = null,
    val setupMessage: String = "",
    val setupDetail: String? = null,
    val brokenExecutables: ImmutableList<BrokenCliExecutable> = persistentListOf(),
    val latestVersion: String? = null,
    val newVersionAvailable: Boolean? = null,
    val updatePhase: CliUpdatePhase = CliUpdatePhase.IDLE,
    val lastUpdate: ProviderCliLastUpdate? = null,
    val afReinstallNeeded: Boolean = false,
    val afReinstallRoots: ImmutableList<String>? = null,
    val remoteUpdateAccess: RemoteUpdateAccess = RemoteUpdateAccess.CAPABILITY_UNKNOWN,
    val remoteBlockMessage: String? = null,
    val probeError: String? = null,
) {
    val isCurrentlyRunnable: Boolean
        get() = installed &&
            installState != CliInstallState.BROKEN &&
            installState != CliInstallState.MISSING &&
            installState != CliInstallState.UNKNOWN

    val preservedVersionAfterFailure: String?
        get() {
            val record = lastUpdate ?: return null
            if (record.outcome != CliUpdateOutcome.FAILED) return null
            if (!isCurrentlyRunnable) return null
            val live = currentVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            val before = record.beforeVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            return if (live == before) live else null
        }
}

@Immutable
data class SystemCliToolStatus(
    val id: String,
    val label: String,
    val installState: CliInstallState,
    val installed: Boolean,
    val version: String? = null,
    val message: String = "",
    val brokenExecutables: ImmutableList<BrokenCliExecutable> = persistentListOf(),
)

@Immutable
data class HostUpdatesOverview(
    val serverUpdate: ServerDeskUpdateStatus? = null,
    val serverUpdateError: String? = null,
    val serverUpdateCached: Boolean = false,
    val setupCheckedAt: String? = null,
    val setupReady: Boolean? = null,
    val providerCliTools: ImmutableList<ProviderCliToolStatus> = persistentListOf(),
    val systemCliTools: ImmutableList<SystemCliToolStatus> = persistentListOf(),
    val setupWarnings: ImmutableList<String> = persistentListOf(),
    val setupError: String? = null,
    val setupCached: Boolean = false,
    val appSelfUpdateCapability: CapabilityDecision = CapabilityDecision(),
    val providersCliUpdateCapability: CapabilityDecision = CapabilityDecision(),
    val capabilitiesError: String? = null,
    val hostMode: String? = null,
    val estopActive: Boolean? = null,
) {
    val hasPartialOrLoadError: Boolean
        get() = !serverUpdateError.isNullOrBlank() ||
            !setupError.isNullOrBlank() ||
            !capabilitiesError.isNullOrBlank() ||
            providerCliTools.any {
                it.remoteUpdateAccess == RemoteUpdateAccess.OFFLINE_OR_ERROR || !it.probeError.isNullOrBlank()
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
                hostMode.equals("boot_hold", ignoreCase = true) -> UpdateRemoteBlockReason.HOST_BOOT_HOLD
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
        return when (capability.availability) {
            CapabilityAvailability.UNAVAILABLE ->
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
            CapabilityAvailability.UNKNOWN -> when (probeAccess) {
                RemoteUpdateAccess.SERVER_FORBIDDEN_403 ->
                    RemoteUpdateAccess.SERVER_FORBIDDEN_403 to UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE ->
                    RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                else ->
                    RemoteUpdateAccess.CAPABILITY_UNKNOWN to UpdateRemoteBlockReason.CAPABILITY_UNKNOWN.detailKo
            }
            CapabilityAvailability.AVAILABLE -> when (probeAccess) {
                RemoteUpdateAccess.SERVER_FORBIDDEN_403 ->
                    RemoteUpdateAccess.SERVER_FORBIDDEN_403 to UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo
                RemoteUpdateAccess.MOBILE_POLICY_BLOCKED ->
                    RemoteUpdateAccess.MOBILE_POLICY_BLOCKED to UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED.detailKo
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE ->
                    RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                RemoteUpdateAccess.READ_ONLY_BLOCKED ->
                    RemoteUpdateAccess.READ_ONLY_BLOCKED to UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo
                RemoteUpdateAccess.OFFLINE_OR_ERROR ->
                    RemoteUpdateAccess.OFFLINE_OR_ERROR to null
                RemoteUpdateAccess.CAPABILITY_UNKNOWN ->
                    RemoteUpdateAccess.CAPABILITY_UNKNOWN to UpdateRemoteBlockReason.CAPABILITY_UNKNOWN.detailKo
                RemoteUpdateAccess.AVAILABLE -> {
                    if (isMobileScope(scope)) {
                        RemoteUpdateAccess.MOBILE_POLICY_BLOCKED to UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED.detailKo
                    } else {
                        RemoteUpdateAccess.AVAILABLE to null
                    }
                }
            }
        }
    }

    fun canRequestServerInstall(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        if (status.phase == ServerUpdatePhase.INSTALLING || status.phase == ServerUpdatePhase.RESTARTING) return false
        return status.updateAvailable
    }

    fun canRequestServerRestart(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        return status.canRestart && status.phase == ServerUpdatePhase.INSTALLED
    }

    fun canRequestServerRollback(
        scope: String?,
        overview: HostUpdatesOverview,
    ): Boolean {
        val status = overview.serverUpdate ?: return false
        val block = resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = status.remoteInstallBlockedReason,
        )
        if (block != null) return false
        return status.canRollback && status.phase != ServerUpdatePhase.INSTALLING && status.phase != ServerUpdatePhase.RESTARTING
    }

    fun canRequestProviderCliUpdate(
        scope: String?,
        capability: CapabilityDecision,
        tool: ProviderCliToolStatus?,
    ): Boolean {
        if (isReadOnlyScope(scope) || isMobileScope(scope)) return false
        if (!capability.isAvailable) return false
        if (tool == null || !tool.isCurrentlyRunnable) return false
        if (tool.remoteUpdateAccess != RemoteUpdateAccess.AVAILABLE) return false
        return tool.updatePhase != CliUpdatePhase.UPDATING
    }

    fun serverDiagnosticsSummary(
        fallbackServerVersion: String?,
        status: ServerDeskUpdateStatus?,
        error: String?,
        isCached: Boolean = false,
    ): String {
        val current = status?.currentVersion?.takeIf { it.isNotBlank() }
            ?: fallbackServerVersion?.takeIf { it.isNotBlank() }
        if (status == null) {
            return when {
                current != null && !error.isNullOrBlank() -> "$current · 확인 실패"
                current != null -> current
                !error.isNullOrBlank() -> "확인 실패"
                else -> "확인 불가"
            }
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
            status.updateAvailable && !status.latestVersion.isNullOrBlank() ->
                "$base → ${status.latestVersion} 확인됨"
            !status.checkEnabled -> "$base · 확인 꺼짐"
            !status.checkError.isNullOrBlank() -> "$base · 확인 오류"
            !status.latestVersion.isNullOrBlank() -> "$base · 최신"
            else -> "$base · 확인 대기"
        }
        return when {
            error.isNullOrBlank() -> core
            isCached -> "$core · 최신 확인 실패 (캐시)"
            else -> "$core · 확인 실패"
        }
    }

    fun cliDiagnosticsSummary(
        tools: List<ProviderCliToolStatus>,
        setupError: String? = null,
        setupCached: Boolean = false,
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
                !tool.currentVersion.isNullOrBlank() -> tool.currentVersion
                else -> "설치됨"
            }
            "$shortName $detail"
        }
        return when {
            setupError.isNullOrBlank() -> body
            setupCached -> "$body · 최신 진단 실패 (캐시)"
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
            runtimeBlock = overview.serverUpdate?.remoteInstallBlockedReason,
        )
        if (serverBlock == UpdateRemoteBlockReason.READ_ONLY_SCOPE) {
            return if (overview.providerCliTools.any { !it.probeError.isNullOrBlank() }) {
                "차단됨 (보기만 권한 · 정책 차단) · CLI 조회 오류"
            } else {
                "차단됨 (보기만 권한 · 정책 차단)"
            }
        }
        val cliSummary = when {
            overview.providersCliUpdateCapability.availability == CapabilityAvailability.UNAVAILABLE ->
                "CLI 기능 비활성"
            overview.providerCliTools.isNotEmpty() &&
                overview.providerCliTools.all { it.remoteUpdateAccess == RemoteUpdateAccess.SERVER_FORBIDDEN_403 } ->
                "CLI 서버 거절 (HTTP 403)"
            overview.providerCliTools.any { it.remoteUpdateAccess == RemoteUpdateAccess.CAPABILITY_UNAVAILABLE } ->
                "CLI 기능 비활성"
            overview.providersCliUpdateCapability.availability == CapabilityAvailability.UNKNOWN ->
                "CLI 기능 표지 미확인"
            isMobileScope(scope) ->
                "CLI 모바일 정책 차단"
            else -> "CLI 원격 갱신 가능"
        }
        val serverSummary = when (serverBlock) {
            UpdateRemoteBlockReason.CAPABILITY_DISABLED -> "서버 기능 비활성"
            UpdateRemoteBlockReason.CAPABILITY_UNKNOWN -> "서버 기능 표지 미확인"
            UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN -> "서버 거절 (HTTP 403)"
            UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED -> "서버 모바일 정책 차단"
            UpdateRemoteBlockReason.HOST_BOOT_HOLD -> "서버 보류 차단"
            UpdateRemoteBlockReason.ESTOP_ACTIVE -> "서버 전체 정지 차단"
            UpdateRemoteBlockReason.OFFLINE -> "오프라인 차단"
            UpdateRemoteBlockReason.READ_ONLY_SCOPE -> "보기만 권한 차단"
            null -> "서버 원격 설치 허용"
        }
        return "$serverSummary · $cliSummary"
    }
}
