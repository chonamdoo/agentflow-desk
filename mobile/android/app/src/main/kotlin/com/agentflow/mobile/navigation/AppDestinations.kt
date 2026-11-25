package com.agentflow.mobile.navigation

import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Serializable
sealed interface AppDestination : NavKey {
    @Serializable
    data object Home : AppDestination

    @Serializable
    data object Inbox : AppDestination

    @Serializable
    data object Bots : AppDestination

    @Serializable
    data class BotLiveRun(val botId: String) : AppDestination

    @Serializable
    data class RunDiff(val sessionId: String) : AppDestination

    @Serializable
    data object Projects : AppDestination

    @Serializable
    data object Connection : AppDestination
}

enum class TopLevelTab(
    val destination: AppDestination,
    val labelKo: String,
) {
    HOME(AppDestination.Home, "홈"),
    INBOX(AppDestination.Inbox, "당신 차례"),
    BOTS(AppDestination.Bots, "봇"),
    PROJECTS(AppDestination.Projects, "프로젝트"),
    CONNECTION(AppDestination.Connection, "연결"),
}
