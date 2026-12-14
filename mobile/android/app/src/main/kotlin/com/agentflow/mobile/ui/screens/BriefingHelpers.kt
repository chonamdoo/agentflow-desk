package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.HomeContentState
import java.time.Instant
import java.time.ZoneId

enum class HomeStatusPillAction {
    OPEN_HALT,
    OPEN_PAIRING,
    RETRY,
    OPEN_HOST_DETAIL,
    OPEN_APPROVALS,
    OPEN_QA,
    OPEN_SETTINGS,
}

@Immutable
data class HomeStatusPill(
    val label: String,
    val tone: StatusTone,
    val action: HomeStatusPillAction,
)

@Immutable
data class HomeAttentionSectionModel(
    val title: String,
    val badgeText: String,
    val summaryLines: List<String>,
    val cards: List<BoardCard>,
    val pendingConfirmCount: Int,
    val pendingQaCount: Int,
)

object HomeBriefingHelpers {
    fun greetingForHour(hour: Int): String = when (hour) {
        in 5..11 -> "좋은 아침이에요"
        in 12..17 -> "좋은 오후예요"
        else -> "즐거운 저녁이에요"
    }

    fun timeOfDayGreeting(
        epochMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val hour = Instant.ofEpochMilli(epochMs).atZone(zone).hour
        return greetingForHour(hour)
    }

    fun isConnectivityError(message: String?): Boolean {
        val normalized = message?.trim()?.lowercase() ?: return false
        if (normalized.isEmpty()) return false
        return CONNECTIVITY_ERROR_MARKERS.any { normalized.contains(it) }
    }

    fun formatUserFacingError(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || isConnectivityError(trimmed)) {
            return NETWORK_UNREACHABLE_KO
        }
        return trimmed
    }

    fun resolveTopStatusPill(
        contentState: HomeContentState,
        estopActive: Boolean,
        pendingConfirmCount: Int,
        hostStatus: HostStatus?,
        isOffline: Boolean = false,
    ): HomeStatusPill {
        if (estopActive) {
            return HomeStatusPill("정지 중", StatusTone.FAILED, HomeStatusPillAction.OPEN_HALT)
        }
        return when (contentState) {
            HomeContentState.Unpaired -> HomeStatusPill("기기 연결", StatusTone.IDLE, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.AuthExpired -> HomeStatusPill("재연결 필요", StatusTone.NEEDS, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.Unreachable -> HomeStatusPill("연결 끊김", StatusTone.FAILED, HomeStatusPillAction.RETRY)
            HomeContentState.Loading -> HomeStatusPill("연결 중", StatusTone.IDLE, HomeStatusPillAction.OPEN_SETTINGS)
            is HomeContentState.Loaded -> when {
                isOffline ->
                    HomeStatusPill("오프라인", StatusTone.FAILED, HomeStatusPillAction.RETRY)
                hostStatus != null && hostStatus.mode != HostMode.NORMAL ->
                    HomeStatusPill(hostStatus.mode.labelKo, hostStatus.mode.tone, HomeStatusPillAction.OPEN_HOST_DETAIL)
                pendingConfirmCount > 0 ->
                    HomeStatusPill("확인 $pendingConfirmCount", StatusTone.NEEDS, HomeStatusPillAction.OPEN_APPROVALS)
                else ->
                    HomeStatusPill("연결됨", StatusTone.DONE, HomeStatusPillAction.OPEN_SETTINGS)
            }
        }
    }

    fun resolveHeroStatusPill(
        contentState: HomeContentState,
        estopActive: Boolean,
        pendingConfirmCount: Int,
        pendingQaCount: Int,
        hostStatus: HostStatus?,
        isOffline: Boolean = false,
    ): HomeStatusPill? {
        if (estopActive) {
            return HomeStatusPill("전체 봇 정지 중", StatusTone.FAILED, HomeStatusPillAction.OPEN_HALT)
        }
        return when (contentState) {
            HomeContentState.Unpaired -> HomeStatusPill("기기 연결하기", StatusTone.IDLE, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.AuthExpired -> HomeStatusPill("기기 다시 연결", StatusTone.NEEDS, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.Unreachable -> HomeStatusPill("연결 다시 시도", StatusTone.FAILED, HomeStatusPillAction.RETRY)
            HomeContentState.Loading -> null
            is HomeContentState.Loaded -> when {
                isOffline ->
                    HomeStatusPill("연결 다시 시도", StatusTone.FAILED, HomeStatusPillAction.RETRY)
                hostStatus != null && hostStatus.mode != HostMode.NORMAL ->
                    HomeStatusPill(hostStatus.mode.labelKo, hostStatus.mode.tone, HomeStatusPillAction.OPEN_HOST_DETAIL)
                pendingConfirmCount > 0 ->
                    HomeStatusPill("확인 ${pendingConfirmCount}건 기다리는 중", StatusTone.NEEDS, HomeStatusPillAction.OPEN_APPROVALS)
                pendingQaCount > 0 ->
                    HomeStatusPill("모바일 QA ${pendingQaCount}건 대기", StatusTone.NEEDS, HomeStatusPillAction.OPEN_QA)
                else -> null
            }
        }
    }

    private val CONNECTIVITY_ERROR_MARKERS = listOf(
        "failed to connect",
        "unable to resolve host",
        "connection refused",
        "connection reset",
        "connect timed out",
        "read timed out",
        "socket timeout",
        "sockettimeoutexception",
        "connectexception",
        "unknownhostexception",
        "econnrefused",
        "ehostunreach",
        "enetunreach",
        "no route to host",
        "network is unreachable",
        "socket closed",
        "broken pipe",
        "unexpected end of stream",
        "end of stream",
        "failed to connect",
        "stream was reset",
        "cleartext",
        "eofexception",
        "socketexception",
        "http://127.0.0.1",
        "https://127.0.0.1",
        "http://localhost",
        "https://localhost",
        "127.0.0.1:",
        "호스트에 연결할 수 없습니다",
        "연결할 수 없습니다",
        "연결 끊김",
        "응답 없음",
    )

    private const val NETWORK_UNREACHABLE_KO =
        "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."

    fun buildAttentionSection(
        contentState: HomeContentState,
        pendingConfirmCount: Int,
        pendingQaCount: Int,
        nowMs: Long,
    ): HomeAttentionSectionModel? {
        val loaded = contentState as? HomeContentState.Loaded ?: return null
        val snapshot = loaded.snapshot
        val activeCards = snapshot.boardCards.filter {
            BoardProjection.isAttention(it) || it.cardState == CardState.WORKING
        }
        if (activeCards.isEmpty() && pendingConfirmCount == 0 && pendingQaCount == 0) {
            return null
        }
        val workingCount = activeCards.count { it.cardState == CardState.WORKING }
        val badgeText = when {
            pendingConfirmCount > 0 && workingCount > 0 -> "확인 $pendingConfirmCount · 작업 $workingCount"
            pendingConfirmCount > 0 -> "확인 $pendingConfirmCount"
            workingCount > 0 -> "작업 $workingCount"
            pendingQaCount > 0 -> "QA $pendingQaCount"
            else -> "${activeCards.size}건"
        }
        return HomeAttentionSectionModel(
            title = "진행 · 확인 카드",
            badgeText = badgeText,
            summaryLines = BriefingSummary.lines(snapshot.boardCards, snapshot.approvals, nowMs),
            cards = activeCards.take(4),
            pendingConfirmCount = pendingConfirmCount,
            pendingQaCount = pendingQaCount,
        )
    }
}
