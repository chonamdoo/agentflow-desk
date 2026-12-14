package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class ServerInstalledVersionDto(
    val version: String = "",
    val current: Boolean = false,
    val valid: Boolean = true,
)

@Serializable
data class ServerUpdateStatusDto(
    val current: String = "",
    val currentVersion: String? = null,
    val latest: String? = null,
    val updateAvailable: Boolean = false,
    val available: Boolean = false,
    val enabled: Boolean = true,
    val mode: String = "notify",
    val checkedAt: String? = null,
    val error: String? = null,
    val command: String = "",
    val source: String = "source",
    val state: String = "idle",
    val target: String? = null,
    val progress: String? = null,
    val installError: String? = null,
    val canRestart: Boolean = false,
    val restartCommand: String = "",
    val installed: List<ServerInstalledVersionDto> = emptyList(),
    val rollbackTo: String? = null,
    val canRollback: Boolean = false,
    val warning: String? = null,
)

@Serializable
data class ServerUpdateInstallRequestDto(
    val version: String? = null,
    val restart: Boolean? = null,
)

@Serializable
data class BrokenExecutableDto(
    val path: String = "",
    val code: String? = null,
    val reason: String = "",
    val target: String? = null,
)

@Serializable
data class SetupCommandDto(
    val kind: String = "",
    val command: String = "",
    val url: String? = null,
)

@Serializable
data class SetupCheckDto(
    val id: String = "",
    val label: String = "",
    val state: String = "",
    val installed: Boolean = false,
    val version: String? = null,
    val executablePath: String? = null,
    val loggedIn: Boolean? = null,
    val authMethod: String? = null,
    val account: String? = null,
    val loginExpiresAt: String? = null,
    val loginDeferredToSession: Boolean = false,
    val message: String = "",
    val detail: String? = null,
    val fix: SetupCommandDto? = null,
    val durationMs: Long = 0L,
    val broken: List<BrokenExecutableDto> = emptyList(),
)

@Serializable
data class SetupWarningDto(
    val id: String = "",
    val message: String = "",
)

@Serializable
data class SetupStatusResponseDto(
    val checkedAt: String = "",
    val setupCompleted: Boolean = false,
    val ready: Boolean = false,
    val checks: List<SetupCheckDto> = emptyList(),
    val warnings: List<SetupWarningDto> = emptyList(),
)

@Serializable
data class ProviderCliUpdateRecordDto(
    val startedAt: String = "",
    val finishedAt: String = "",
    val outcome: String = "unknown",
    val beforeVersion: String? = null,
    val afterVersion: String? = null,
    val exitCode: Int? = null,
    val detail: String = "",
)

@Serializable
data class ProviderCliUpdateStatusDto(
    val provider: String = "",
    val installed: Boolean = false,
    val currentVersion: String? = null,
    val latestVersion: String? = null,
    val newVersionAvailable: Boolean? = null,
    val state: String = "idle",
    val lastUpdate: ProviderCliUpdateRecordDto? = null,
    val afReinstallNeeded: Boolean = false,
    val afReinstallRoots: List<String>? = null,
)
