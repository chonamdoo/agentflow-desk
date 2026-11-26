package com.agentflow.mobile.navigation

import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Serializable
sealed interface AppDestination : NavKey {
    @Serializable
    data object Home : AppDestination

    @Serializable
    data object Approvals : AppDestination

    @Serializable
    data object Projects : AppDestination

    @Serializable
    data object Bots : AppDestination

    @Serializable
    data object Notifications : AppDestination

    @Serializable
    data object GlobalHalt : AppDestination

    @Serializable
    data object Settings : AppDestination

    @Serializable
    data object Scope : AppDestination

    @Serializable
    data object Usage : AppDestination

    @Serializable
    data object Incidents : AppDestination

    @Serializable
    data object Pairing : AppDestination

    @Serializable
    data class Reference(val page: String) : AppDestination

    @Serializable
    data class Approval(val approvalId: String) : AppDestination

    @Serializable
    data class EvidenceDetail(val runId: String) : AppDestination

    @Serializable
    data class BotThread(val botId: String) : AppDestination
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
