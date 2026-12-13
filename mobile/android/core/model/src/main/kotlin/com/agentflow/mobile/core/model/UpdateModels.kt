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

@Immutable
data class AndroidAppUpdateInfo(
    val installedVersion: String = "",
    val versionCode: Int = 0,
    val channelLabel: String = "Google Play · 기기 스토어",
    val remoteInstallSupported: Boolean = false,
)

enum class ServerUpdatePhase(val labelKo: String) {
    IDLE("대기"),
    INSTALLING("다운로드 · 설치 중"),
    INSTALLED("설치 완료 · 재시작 대기"),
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

enum class UpdateRemoteBlockReason(val labelKo: String, val detailKo: String) {
    MOBILE_SESSION_FORBIDDEN(
        labelKo = "데스크톱 전용 · 403",
        detailKo = "모바일 세션에서는 원격 설치·재시작을 실행할 수 없습니다 (HTTP 403). 데스크톱에서 직접 진행하세요.",
    ),
    READ_ONLY_SCOPE(
        labelKo = "보기만 권한 · 차단",
        detailKo = "보기만 권한에서는 원격 업데이트를 실행할 수 없습니다.",
    ),
    CAPABILITY_DISABLED(
        labelKo = "서버 기능 꺼짐 · 503",
        detailKo = "서버에서 원격 자동 업데이트 기능이 꺼져 있습니다 (HTTP 503). 데스크톱에서 수동으로 업데이트하세요.",
    ),
    ESTOP_ACTIVE(
        labelKo = "전체 정지 중 · 403",
        detailKo = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.",
    ),
    HOST_BOOT_HOLD(
        labelKo = "호스트 보류 · 409",
        detailKo = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.",
    ),
    OFFLINE(
        labelKo = "연결 없음",
        detailKo = "호스트에 연결되어 있지 않아 원격 업데이트를 실행할 수 없습니다.",
    ),
}

enum class RemoteUpdateAccess(val labelKo: String) {
    AVAILABLE("원격 갱신 가능"),
    DESKTOP_ONLY_BLOCKED("데스크톱 전용 · 403"),
    CAPABILITY_UNAVAILABLE("기능 비활성화 · 503"),
    READ_ONLY_BLOCKED("보기만 권한 · 차단"),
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
        get() = if (phase == ServerUpdatePhase.FAILED || !installError.isNullOrBlank()) {
            currentVersion.takeIf { it.isNotBlank() }
        } else {
            null
        }
}

enum class CliInstallState(val labelKo: String, val tone: StatusTone) {
    READY("설치됨", StatusTone.DONE),
    BROKEN("깨진 설치", StatusTone.FAILED),
    MISSING("미설치", StatusTone.NEEDS),
    WARNING("점검 필요", StatusTone.NEEDS),
    UNKNOWN("미확인", StatusTone.IDLE),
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
    val remoteUpdateAccess: RemoteUpdateAccess = RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED,
    val remoteBlockMessage: String? = null,
) {
    val preservedVersionAfterFailure: String?
        get() = if (lastUpdate?.outcome == CliUpdateOutcome.FAILED) {
            currentVersion?.takeIf { it.isNotBlank() }
                ?: lastUpdate.beforeVersion?.takeIf { it.isNotBlank() }
        } else {
            null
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
    val setupCheckedAt: String? = null,
    val setupReady: Boolean? = null,
    val providerCliTools: ImmutableList<ProviderCliToolStatus> = persistentListOf(),
    val systemCliTools: ImmutableList<SystemCliToolStatus> = persistentListOf(),
    val setupWarnings: ImmutableList<String> = persistentListOf(),
    val setupError: String? = null,
)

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
    val deferReason: String? = null,
    override val message: String,
) : IllegalStateException(message)

object UpdateAccessPolicy {
    fun isReadOnlyScope(scope: String?): Boolean =
        MobileScope.fromWire(scope) == MobileScope.MOBILE_READONLY

    fun canRequestServerInstall(
        scope: String?,
        status: ServerDeskUpdateStatus?,
    ): Boolean {
        if (isReadOnlyScope(scope)) return false
        if (status == null) return false
        if (status.remoteInstallBlockedReason != null) return false
        if (status.phase == ServerUpdatePhase.INSTALLING || status.phase == ServerUpdatePhase.RESTARTING) return false
        return status.updateAvailable
    }

    fun canRequestServerRestart(
        scope: String?,
        status: ServerDeskUpdateStatus?,
    ): Boolean {
        if (isReadOnlyScope(scope)) return false
        if (status == null) return false
        if (status.remoteInstallBlockedReason != null) return false
        return status.canRestart && status.phase == ServerUpdatePhase.INSTALLED
    }

    fun canRequestServerRollback(
        scope: String?,
        status: ServerDeskUpdateStatus?,
    ): Boolean {
        if (isReadOnlyScope(scope)) return false
        if (status == null) return false
        if (status.remoteInstallBlockedReason != null) return false
        return status.canRollback && status.phase != ServerUpdatePhase.INSTALLING && status.phase != ServerUpdatePhase.RESTARTING
    }

    fun canRequestProviderCliUpdate(
        scope: String?,
        tool: ProviderCliToolStatus?,
    ): Boolean {
        if (isReadOnlyScope(scope)) return false
        if (tool == null) return false
        if (!tool.installed || tool.installState == CliInstallState.BROKEN) return false
        if (tool.remoteUpdateAccess != RemoteUpdateAccess.AVAILABLE) return false
        return tool.updatePhase != CliUpdatePhase.UPDATING
    }

    fun serverDiagnosticsSummary(
        fallbackServerVersion: String?,
        status: ServerDeskUpdateStatus?,
        error: String?,
    ): String {
        val current = status?.currentVersion?.takeIf { it.isNotBlank() }
            ?: fallbackServerVersion?.takeIf { it.isNotBlank() }
        if (status == null) {
            return when {
                current != null && !error.isNullOrBlank() -> "$current · 확인 실패"
                current != null -> current
                !error.isNullOrBlank() -> "확인 실패"
                else -> "미확인"
            }
        }
        val base = current ?: "미확인"
        return when {
            status.phase == ServerUpdatePhase.FAILED || !status.installError.isNullOrBlank() ->
                "$base · 설치 실패 (기존 버전 유지)"
            status.phase == ServerUpdatePhase.INSTALLING ->
                "$base · 설치 중${status.targetVersion?.let { " ($it)" }.orEmpty()}"
            status.phase == ServerUpdatePhase.INSTALLED ->
                "$base · 재시작 대기${status.targetVersion?.let { " ($it)" }.orEmpty()}"
            status.phase == ServerUpdatePhase.RESTARTING ->
                "$base · 재시작 중"
            status.updateAvailable && !status.latestVersion.isNullOrBlank() ->
                "$base → ${status.latestVersion} 확인됨"
            !status.checkEnabled -> "$base · 확인 꺼짐"
            !status.checkError.isNullOrBlank() -> "$base · 확인 오류"
            !status.latestVersion.isNullOrBlank() -> "$base · 최신"
            else -> "$base · 미확인"
        }
    }

    fun cliDiagnosticsSummary(tools: List<ProviderCliToolStatus>): String {
        if (tools.isEmpty()) return "미확인"
        return tools.joinToString(" · ") { tool ->
            val shortName = when (tool.provider) {
                CliProviderId.CLAUDE -> "Claude"
                CliProviderId.CODEX -> "Codex"
                CliProviderId.AGY -> "Antigravity"
            }
            val detail = when {
                tool.installState == CliInstallState.BROKEN -> "깨진 설치"
                !tool.installed -> "미설치"
                tool.lastUpdate?.outcome == CliUpdateOutcome.FAILED ->
                    "${tool.preservedVersionAfterFailure ?: tool.currentVersion ?: "설치됨"} (실패·기존 유지)"
                !tool.currentVersion.isNullOrBlank() -> tool.currentVersion
                else -> "설치됨"
            }
            "$shortName $detail"
        }
    }

    fun remoteInstallBoundarySummary(
        scope: String?,
        overview: HostUpdatesOverview,
    ): String {
        if (isReadOnlyScope(scope)) return "차단됨 (보기만 권한)"
        val serverBlocked = overview.serverUpdate?.remoteInstallBlockedReason
        val cliAllBlocked403 = overview.providerCliTools.isNotEmpty() &&
            overview.providerCliTools.all { it.remoteUpdateAccess == RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED }
        val cliAnyDisabled503 = overview.providerCliTools.any {
            it.remoteUpdateAccess == RemoteUpdateAccess.CAPABILITY_UNAVAILABLE
        }
        return when {
            serverBlocked == UpdateRemoteBlockReason.CAPABILITY_DISABLED && cliAllBlocked403 ->
                "서버 503 비활성 · CLI 403 데스크톱 전용"
            serverBlocked == UpdateRemoteBlockReason.CAPABILITY_DISABLED ->
                "서버 원격 설치 비활성 (503)"
            cliAllBlocked403 ->
                "CLI 원격 갱신 차단 (403 · 데스크톱 전용)"
            cliAnyDisabled503 ->
                "CLI 원격 갱신 비활성 (503)"
            else -> "서버 정책 판정 대기"
        }
    }
}
