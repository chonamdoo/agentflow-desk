package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.DiffRiskBriefing
import com.agentflow.mobile.core.network.dto.ProviderDescriptorDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotRunnerDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ServerMetaMapperTest {

    private val json = Json { ignoreUnknownKeys = true }

    private fun detail(body: String) =
        DeskMappers.mapSessionDetail(json.decodeFromString<SessionDetailResponseDto>(body), "s1")

    @Test
    fun appliedAutonomyWinsAndFallsBackToTheStoredValue() {
        val capped = detail("""{"session":{"id":"s1","autonomy":"full","effectiveAutonomy":"supervised"}}""")
        val older = detail("""{"session":{"id":"s1","autonomy":"auto","effectiveAutonomy":null}}""")

        assertEquals("권한 · 승인 후 수정 · 상한 적용", capped.session.autonomyLineKo)
        assertEquals("권한 · 자동 수정", older.session.autonomyLineKo)
        assertNull(detail("""{"session":{"id":"s1"}}""").session.autonomyLineKo)
    }

    @Test
    fun limitStateFollowsTheServerAndNeverPromisesResumeWithoutASchedule() {
        val turn = """"turns":[{"id":"t1","sessionId":"s1","status":"failed","error":{"resetsAt":"2026-12-28T10:00:00Z"}}]"""
        val scheduled = detail(
            """{"session":{"id":"s1","limitResume":{"state":"scheduled","failedTurnId":"t1","resumeAt":"2026-12-28T10:01:00Z"}},$turn}""",
        ).limitState
        val refused = detail(
            """{"session":{"id":"s1","limitResume":{"state":"not_scheduled","failedTurnId":"t1","reason":"setting_off"}},$turn}""",
        ).limitState

        assertEquals(true, scheduled?.scheduled)
        assertEquals(1_798_452_060_000L, scheduled?.resumeAtEpochMs)
        assertEquals(1_798_452_000_000L, scheduled?.resetsAtEpochMs)
        assertEquals(false, refused?.scheduled)
        assertEquals("setting_off", refused?.reason)
        assertNull(refused?.resumeAtEpochMs)
        assertEquals(false, detail("""{"session":{"id":"s1","limitResume":null},$turn}""").limitState?.scheduled)
        assertNull(detail("""{"session":{"id":"s1"},"turns":[{"id":"t2","sessionId":"s1","status":"completed"}]}""").limitState)
    }

    @Test
    fun turnTimingMovesTheTurnStartPastTheQueueWaitAndIgnoresQueuedTurns() {
        val turns = """"turns":[{"id":"t1","sessionId":"s1","status":"running","startedAt":"2026-12-27T00:00:00Z"}]"""
        val running = detail(
            """{"session":{"id":"s1"},$turns,"turnTiming":{"turnId":"t1","startedAtMs":1798329660000,"budgetMs":1800000}}""",
        )
        val queued = detail(
            """{"session":{"id":"s1"},$turns,"turnTiming":{"turnId":"t1","startedAtMs":1798329660000,"budgetMs":null}}""",
        )

        assertEquals(1_798_329_660_000L, running.activeTurnStartedAtEpochMs)
        assertEquals(1_798_329_600_000L, queued.activeTurnStartedAtEpochMs)
        assertNull(detail("""{"session":{"id":"s1"},$turns}""").turnTiming)
    }

    @Test
    fun aFocusedSessionWindowKeepsTheTurnTiming() {
        val window = DeskMappers.mapSessionWindow(
            json.decodeFromString<SessionWindowResponseDto>(
                """{"session":{"id":"s1"},"turnTiming":{"turnId":"t1","startedAtMs":1798329660000,"budgetMs":1800000}}""",
            ),
            "s1",
        )

        assertEquals("t1", window.turnTiming?.turnId)
        assertEquals(1_798_329_660_000L, window.activeTurnStartedAtEpochMs)
    }

    @Test
    fun liveStreamSupportComesFromTheDescriptorForAnyProvider() {
        val runners = json.decodeFromString<SnapshotRunnerDto>(
            """{"providers":[{"id":"brand-new","capabilities":{"liveTodoStream":false,"liveSubagentStream":false}},{"id":"older","capabilities":{}}]}""",
        ).providers

        val directory = mapProviderDirectory(
            listOf(ProviderDescriptorDto(id = "brand-new"), ProviderDescriptorDto(id = "older")),
            runners,
        )

        assertEquals(listOf(false, null), directory.entries.map { it.liveTodoStream })
        assertEquals(listOf(false, null), directory.entries.map { it.liveSubagentStream })
    }

    @Test
    fun riskBriefingCountsChecksAndRejectsAnUnknownSchema() {
        val briefing = DiffRiskBriefing.parse(
            json.parseToJsonElement(
                """{"schema":1,"riskTier":"human_required","hardestToUndoPaths":[{"path":"db/1.sql","reason":"migration"}],
                "hardestToUndoTotalCount":4,"diffIncomplete":true,"verifiedScope":[{"status":"passed"}],"unverifiedScope":[{"status":"failed"},{"status":"stale"},{"status":"failed","reason":"superseded_by_retry"}],
                "unverifiedTruncated":true}""",
            ),
        )

        assertEquals("사람 확인 필요", briefing?.riskLabelKo)
        assertEquals(4, briefing?.hardestToUndoTotal)
        assertEquals(1, briefing?.verifiedCount)
        assertEquals(1, briefing?.failedCount)
        assertEquals(2, briefing?.unverifiedCount)
        assertEquals(true, briefing?.diffIncomplete)
        assertNull(DiffRiskBriefing.parse(json.parseToJsonElement("""{"schema":2,"riskTier":"low"}""")))
    }
}
