package com.agentflow.mobile

import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.HomeStatusPillAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BriefingHelpersTest {
    private fun loadedState(cards: List<BoardCard> = emptyList()): HomeContentState.Loaded =
        HomeContentState.Loaded(
            DeskSnapshot(
                serverVersion = "0.7.10",
                generatedAt = "2026-11-29T00:00:00Z",
                estop = EstopState(active = false),
                bots = emptyList(),
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = cards,
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "sess-1",
            ),
        )

    @Test
    fun resolveTopStatusPillPrioritizesEstopAndConnectionStates() {
        val estopPill = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = loadedState(),
            estopActive = true,
            pendingConfirmCount = 2,
            hostStatus = null,
        )
        assertEquals("정지 중", estopPill.label)
        assertEquals(StatusTone.FAILED, estopPill.tone)
        assertEquals(HomeStatusPillAction.OPEN_HALT, estopPill.action)

        val unpaired = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = HomeContentState.Unpaired,
            estopActive = false,
            pendingConfirmCount = 0,
            hostStatus = null,
        )
        assertEquals("기기 연결", unpaired.label)
        assertEquals(HomeStatusPillAction.OPEN_PAIRING, unpaired.action)

        val authExpired = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = HomeContentState.AuthExpired("만료"),
            estopActive = false,
            pendingConfirmCount = 0,
            hostStatus = null,
        )
        assertEquals("재연결 필요", authExpired.label)
        assertEquals(StatusTone.NEEDS, authExpired.tone)

        val unreachable = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = HomeContentState.Unreachable("timeout"),
            estopActive = false,
            pendingConfirmCount = 0,
            hostStatus = null,
        )
        assertEquals("연결 끊김", unreachable.label)
        assertEquals(HomeStatusPillAction.RETRY, unreachable.action)

        val bootHold = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = loadedState(),
            estopActive = false,
            pendingConfirmCount = 1,
            hostStatus = HostStatus(mode = HostMode.BOOT_HOLD, headlessHost = true, canResume = true),
        )
        assertEquals(HostMode.BOOT_HOLD.labelKo, bootHold.label)
        assertEquals(HomeStatusPillAction.OPEN_HOST_DETAIL, bootHold.action)

        val pendingConfirm = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = loadedState(),
            estopActive = false,
            pendingConfirmCount = 3,
            hostStatus = null,
        )
        assertEquals("확인 3", pendingConfirm.label)
        assertEquals(StatusTone.NEEDS, pendingConfirm.tone)
        assertEquals(HomeStatusPillAction.OPEN_APPROVALS, pendingConfirm.action)

        val connected = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = loadedState(),
            estopActive = false,
            pendingConfirmCount = 0,
            hostStatus = null,
        )
        assertEquals("연결됨", connected.label)
        assertEquals(StatusTone.DONE, connected.tone)
        assertEquals(HomeStatusPillAction.OPEN_SETTINGS, connected.action)
    }

    @Test
    fun resolveHeroStatusPillIsShownOnlyWhenNeeded() {
        assertNull(
            HomeBriefingHelpers.resolveHeroStatusPill(
                contentState = loadedState(),
                estopActive = false,
                pendingConfirmCount = 0,
                pendingQaCount = 0,
                hostStatus = null,
            ),
        )
        assertNull(
            HomeBriefingHelpers.resolveHeroStatusPill(
                contentState = HomeContentState.Loading,
                estopActive = false,
                pendingConfirmCount = 0,
                pendingQaCount = 0,
                hostStatus = null,
            ),
        )
        val confirmHero = HomeBriefingHelpers.resolveHeroStatusPill(
            contentState = loadedState(),
            estopActive = false,
            pendingConfirmCount = 2,
            pendingQaCount = 1,
            hostStatus = null,
        )
        assertNotNull(confirmHero)
        assertEquals("확인 2건 기다리는 중", confirmHero?.label)
        assertEquals(HomeStatusPillAction.OPEN_APPROVALS, confirmHero?.action)

        val qaHero = HomeBriefingHelpers.resolveHeroStatusPill(
            contentState = loadedState(),
            estopActive = false,
            pendingConfirmCount = 0,
            pendingQaCount = 1,
            hostStatus = null,
        )
        assertEquals("모바일 QA 1건 대기", qaHero?.label)
        assertEquals(HomeStatusPillAction.OPEN_QA, qaHero?.action)
    }

    @Test
    fun buildAttentionSectionReturnsNullWhenIdleAndBuildsCompactSectionWhenActive() {
        assertNull(
            HomeBriefingHelpers.buildAttentionSection(
                contentState = loadedState(),
                pendingConfirmCount = 0,
                pendingQaCount = 0,
                nowMs = 0L,
            ),
        )

        val cards = listOf(
            BoardCard("c1", "PR 머지 승인", "agentflow", CardState.NEEDS_YOU, WaitingKind.HUMAN),
            BoardCard("c2", "빌드 실행 중", "android", CardState.WORKING, WaitingKind.NONE),
        )
        val section = HomeBriefingHelpers.buildAttentionSection(
            contentState = loadedState(cards),
            pendingConfirmCount = 1,
            pendingQaCount = 0,
            nowMs = 0L,
        )
        assertNotNull(section)
        assertEquals("진행 · 확인 카드", section?.title)
        assertEquals("확인 1 · 작업 1", section?.badgeText)
        assertEquals(2, section?.cards?.size)
        assertTrue(section?.summaryLines?.isNotEmpty() == true)
    }

    @Test
    fun isConnectivityErrorMatchesTransportFailuresAndIgnoresAppToolTimeouts() {
        assertTrue(HomeBriefingHelpers.isConnectivityError("Failed to connect to /10.0.2.2:19122"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("connect timed out"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Read timed out"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Socket timeout"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Unable to resolve host \"desk.local\""))

        assertFalse(HomeBriefingHelpers.isConnectivityError("Tool execution timed out after 30s"))
        assertFalse(HomeBriefingHelpers.isConnectivityError("Provider CLI command timeout"))
        assertFalse(HomeBriefingHelpers.isConnectivityError("작업이 timeout으로 중단되었습니다"))
        assertFalse(HomeBriefingHelpers.isConnectivityError(null))
        assertFalse(HomeBriefingHelpers.isConnectivityError("   "))
    }

    @Test
    fun connectionNoticeReusesParsedTimestampAndDrawerSessionsSortDescending() {
        val parsed = requireNotNull(HomeBriefingHelpers.parseTimestampEpochMs("2026-12-28T00:00:00Z"))
        assertEquals(1798416000000L, parsed)
        val notice = HomeBriefingHelpers.resolveConnectionNotice(
            hostName = "desk",
            isReconnecting = false,
            lastSnapshotAt = "not-a-timestamp",
            nowMs = 1798416120000L,
            lastSeenMs = parsed,
        )
        assertEquals("${com.agentflow.mobile.ui.UiFormat.lastSeenLabel(1798416120000L, parsed)}까지 받음", notice.lastSeen)
        assertNull(HomeBriefingHelpers.parseTimestampEpochMs("invalid"))

        val project = com.agentflow.mobile.core.model.RegisteredProject(
            projectId = "p1",
            name = "Demo",
            sessions = kotlinx.collections.immutable.persistentListOf(
                com.agentflow.mobile.core.model.ProjectSessionSummary(
                    sessionId = "s1",
                    projectId = "p1",
                    title = "older",
                    status = "idle",
                    updatedAtEpochMs = 100L,
                ),
                com.agentflow.mobile.core.model.ProjectSessionSummary(
                    sessionId = "s2",
                    projectId = "p1",
                    title = "newest",
                    status = "idle",
                    updatedAtEpochMs = 300L,
                ),
                com.agentflow.mobile.core.model.ProjectSessionSummary(
                    sessionId = "s3",
                    projectId = "p1",
                    title = "middle",
                    status = "idle",
                    updatedAtEpochMs = 200L,
                ),
            ),
        )
        val sorted = com.agentflow.mobile.ui.screens.recentDrawerSessions(
            projects = listOf(project),
            excludeIds = emptySet(),
            limit = null,
        )
        assertEquals(listOf("s2", "s3", "s1"), sorted.map { it.second.sessionId })
    }
}
