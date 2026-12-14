package com.agentflow.mobile

import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.HomeStatusPillAction
import java.time.ZoneOffset
import java.time.ZonedDateTime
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
    fun greetingForHourCoversMorningAfternoonAndEveningBoundaries() {
        for (hour in 5..11) {
            assertEquals("좋은 아침이에요", HomeBriefingHelpers.greetingForHour(hour))
        }
        for (hour in 12..17) {
            assertEquals("좋은 오후예요", HomeBriefingHelpers.greetingForHour(hour))
        }
        for (hour in listOf(0, 1, 4, 18, 21, 23)) {
            assertEquals("즐거운 저녁이에요", HomeBriefingHelpers.greetingForHour(hour))
        }
    }

    @Test
    fun timeOfDayGreetingUsesZoneHour() {
        val morningMs = ZonedDateTime.of(2026, 11, 29, 9, 30, 0, 0, ZoneOffset.UTC).toInstant().toEpochMilli()
        val afternoonMs = ZonedDateTime.of(2026, 11, 29, 14, 15, 0, 0, ZoneOffset.UTC).toInstant().toEpochMilli()
        val eveningMs = ZonedDateTime.of(2026, 11, 29, 20, 0, 0, 0, ZoneOffset.UTC).toInstant().toEpochMilli()

        assertEquals("좋은 아침이에요", HomeBriefingHelpers.timeOfDayGreeting(morningMs, ZoneOffset.UTC))
        assertEquals("좋은 오후예요", HomeBriefingHelpers.timeOfDayGreeting(afternoonMs, ZoneOffset.UTC))
        assertEquals("즐거운 저녁이에요", HomeBriefingHelpers.timeOfDayGreeting(eveningMs, ZoneOffset.UTC))
    }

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
    fun briefingUiStateExposesUnifiedModelLabelFallback() {
        val base = BriefingUiState(currentModel = "claude-sonnet-4-5")
        assertEquals("claude-sonnet-4-5", base.selectedModel?.label ?: base.currentModel ?: "기본 모델")

        val selected = ChatModelOption("acc-1", "codex", "gpt-5", "Codex · gpt-5")
        val updated = BriefingReducer.selectModel(base, selected)
        assertEquals("Codex · gpt-5", updated.selectedModel?.label ?: updated.currentModel ?: "기본 모델")

        val reset = BriefingReducer.selectModel(BriefingUiState(), null)
        assertEquals("기본 모델", reset.selectedModel?.label ?: reset.currentModel ?: "기본 모델")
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
}
