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

    @Test
    fun parsesCloneYamlAndBlocksCustomReportFlowsWithoutAfdesk12() {
        val body = Json.parseToJsonElement(
            """{"kit":{"supportsCustomWorkflows":true,"supportsCustomReportWorkflows":false},""" +
                """"builtins":[{"id":"doc-stage1","readOnly":true,"cloneable":true,"valid":true,""" +
                """"yaml":"id: doc-stage1\n","cloneYaml":"id: doc-stage1\ndoc_gates: true\n"}],""" +
                """"customs":[{"id":"team-pr","disposition":"pr","valid":true},""" +
                """{"id":"team-report","disposition":"report","valid":true}]}""",
        ).jsonObject
        val flows = DeliveryMapper.codingFlows(body)
        val doc = flows.first { it.id == "doc-stage1" }
        assertEquals("id: doc-stage1\n", doc.yaml)
        assertEquals("id: doc-stage1\ndoc_gates: true\n", doc.cloneYaml)

        val pr = flows.first { it.id == "team-pr" }
        assertEquals(true, pr.selectable)
        assertEquals("", pr.blockedReason)

        val report = flows.first { it.id == "team-report" }
        assertEquals(false, report.selectable)
        assertEquals(
            "이 프로젝트 엔진에서는 사용자 정의 보고서 작업 흐름을 시작할 수 없어요. 데스크톱이나 웹에서 프로젝트 엔진을 업데이트해 주세요.",
            report.blockedReason,
        )
    }
}
