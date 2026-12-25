package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.AfStateDto
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AttachStopReasonMapperTest {
    private val json = NetworkModule.provideJson()

    private fun state(vararg blocked: String): AfStateDto = json.decodeFromString(
        AfStateDto.serializer(),
        """{"projects":[{"id":"proj-1","runs":[{"run":"run-1","card_state":"IDLE","provider":"local-llm","actions":[]}]}],""" +
            """"attach":{"running":true,"host_id":"host-1","reason":null,"active_runs":[],"blocked":[${blocked.joinToString(",")}]}}""",
    )

    private fun entry(code: String, until: String = "null", count: String = "null", project: String = "proj-1"): String =
        """{"project":"$project","card":"card:1","run":"run-1","code":"$code","until":$until,"count":$count,"inbox_id":null}"""

    private fun reason(af: AfStateDto?) = AttachStopReasonMapper.find(af, "proj-1", "run-1", ZoneId.of("UTC"))

    @Test
    fun theRunCarriesTheServerReasonAndWhatToDoNext() {
        val target = DeskMappers.mapEvidenceTargets(state(entry("needs_interactive_session")), emptyList()).single()

        assertEquals("지금 권한으로는 AI가 혼자 이어서 하지 못해요.", target.stopReason?.summary)
        assertEquals("컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요.", target.stopReason?.nextStep)
    }

    @Test
    fun everyKnownCodeHasItsOwnWords() {
        val words = listOf("no_scope", "unsupported", "needs_interactive_session", "provider_not_locked", "stalled", "backed_off")
            .map { reason(state(entry(it)))!! }

        assertEquals(6, words.map { it.summary }.distinct().size)
        assertEquals(6, words.map { it.nextStep }.distinct().size)
        assertEquals(emptyList<String>(), words.map { it.summary }.filter { it == "붙이지 못함" })
    }

    @Test
    fun aCodeThePhoneHasNeverSeenStillSaysSomething() {
        val reason = reason(state(entry("a_code_from_a_newer_server")))

        assertEquals("붙이지 못함", reason?.summary)
        assertEquals("컴퓨터에서 이 작업의 상태를 확인해 주세요.", reason?.nextStep)
    }

    @Test
    fun countAndRetryTimeAreShownOnlyWhenTheServerSendsThem() {
        assertEquals(
            "시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요 · 3회 · 09:30에 다시 시도",
            reason(state(entry("backed_off", until = "\"2026-12-23T09:30:00+00:00\"", count = "3")))?.summary,
        )
        assertEquals("시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요", reason(state(entry("backed_off")))?.summary)
        assertEquals("진행이 없어서 멈췄어요 · 5턴", reason(state(entry("stalled", count = "5")))?.summary)
    }

    @Test
    fun nothingIsMadeUpWhenTheServerSendsNoReason() {
        assertNull(reason(null))
        assertNull(reason(json.decodeFromString(AfStateDto.serializer(), """{"projects":[]}""")))
        assertNull(reason(state()))
        assertNull(reason(state(entry("stalled", project = "proj-2"))))
    }
}
