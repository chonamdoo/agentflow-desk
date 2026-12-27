package com.agentflow.mobile.data.mapper

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test

class DeliveryMapperTest {
    @Test
    fun aFlowTheTeamPinBlocksCannotBeChosen() {
        val body = Json.parseToJsonElement(
            """{"builtins":[{"id":"pinned","valid":true,"selectable":true},""" +
                """{"id":"other","valid":true,"selectable":false,"blockedReason":"팀이 다른 흐름을 정해 두었습니다"}],""" +
                """"customs":[{"id":"older","valid":true}]}""",
        ).jsonObject
        assertEquals(
            listOf(true to "", false to "팀이 다른 흐름을 정해 두었습니다", true to ""),
            DeliveryMapper.codingFlows(body).map { it.selectable to it.blockedReason },
        )
    }
}
