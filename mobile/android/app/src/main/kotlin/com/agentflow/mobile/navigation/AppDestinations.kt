package com.agentflow.mobile.navigation

import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Serializable
sealed interface AppDestination : NavKey {
    @Serializable
    data object Board : AppDestination

    @Serializable
    data object Briefing : AppDestination

    @Serializable
    data object Threads : AppDestination

    @Serializable
    data object Evidence : AppDestination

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

/** Exactly four tabs: 보드 / 브리핑 / 스레드 / 증거. Settings, 알림함, 사용량 and 장애 접수 are reached from the board header and settings. */
enum class TopLevelTab(
    val destination: AppDestination,
    val labelKo: String,
) {
    BOARD(AppDestination.Board, "보드"),
    BRIEFING(AppDestination.Briefing, "브리핑"),
    THREADS(AppDestination.Threads, "스레드"),
    EVIDENCE(AppDestination.Evidence, "증거"),
}
