package com.agentflow.mobile.navigation

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Stable
@Serializable
sealed interface AppDestination : NavKey {
    @Immutable
    @Serializable
    data object Home : AppDestination

    @Immutable
    @Serializable
    data object Approvals : AppDestination

    @Immutable
    @Serializable
    data object Projects : AppDestination

    @Immutable
    @Serializable
    data object Search : AppDestination

    @Immutable
    @Serializable
    data class Shortcut(val target: MobileShortcut) : AppDestination

    @Immutable
    @Serializable
    data object Bots : AppDestination

    @Immutable
    @Serializable
    data object Notifications : AppDestination

    @Immutable
    @Serializable
    data object GlobalHalt : AppDestination

    @Immutable
    @Serializable
    data object Settings : AppDestination

    @Immutable
    @Serializable
    data object AppUpdates : AppDestination

    @Immutable
    @Serializable
    data object Scope : AppDestination

    @Immutable
    @Serializable
    data object Usage : AppDestination

    @Immutable
    @Serializable
    data object Incidents : AppDestination

    @Immutable
    @Serializable
    data object Pairing : AppDestination

    @Immutable
    @Serializable
    data class Reference(val page: String) : AppDestination

    @Immutable
    @Serializable
    data class Approval(val approvalId: String) : AppDestination

    @Immutable
    @Serializable
    data class EvidenceDetail(val runId: String) : AppDestination

    @Immutable
    @Serializable
    data class ProjectSession(
        val sessionId: String,
        val projectName: String = "",
    ) : AppDestination

    @Immutable
    @Serializable
    data class BotThread(val botId: String) : AppDestination

    @Immutable
    @Serializable
    data class RoomThread(val roomId: String) : AppDestination

    @Immutable
    @Serializable
    data object BotCatalog : AppDestination

    @Immutable
    @Serializable
    data object Schedules : AppDestination

    @Immutable
    @Serializable
    data object HealthStudio : AppDestination

    @Immutable
    @Serializable
    data object QaList : AppDestination

    @Immutable
    @Serializable
    data class QaDetail(
        val afRun: String,
        val requestId: String,
        val attempt: Int? = null,
        val platform: String? = null,
    ) : AppDestination

    @Immutable
    @Serializable
    data object HostModeDetail : AppDestination

    @Immutable
    @Serializable
    data class StopHandoff(
        val runId: String,
        val exitCode: Int? = null,
    ) : AppDestination
}

@Serializable
enum class MobileShortcut(val label: String) {
    CHAT("새 대화"),
    RECENT("최근 대화"),
    FLOW("작업 흐름"),
    CHANNELS("연결 · 채널"),
    DIFF("Diff · PR"),
    TASK("새 작업"),
}

enum class TopLevelTab(
    val destination: AppDestination,
    val labelKo: String,
) {
    HOME(AppDestination.Home, "홈"),
    APPROVALS(AppDestination.Approvals, "확인"),
    PROJECTS(AppDestination.Projects, "프로젝트"),
    BOTS(AppDestination.Bots, "봇"),
}
