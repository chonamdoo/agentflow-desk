package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionUserQuestionMapperTest {
    private fun messages(vararg items: String) = DeskMappers.mapSessionDetail(
        SessionDetailResponseDto(
            items = items.mapIndexed { index, item ->
                SessionItemDto(sessionId = "s1", turnId = "t1", position = index, item = Json.parseToJsonElement(item))
            },
        ),
        "s1",
    ).messages

    @Test
    fun pendingAndSettledQuestionsStayInTheConversation() {
        val questions = """[{"id":"q0","header":"배포","question":"어디에 배포할까요?","multiSelect":false,"allowFreeText":false,
            "options":[{"id":"q0_o0","label":"개발","description":"내부 확인용"},{"id":"q0_o1","label":"운영"}]}]"""
        val mapped = messages(
            """{"id":"i1","kind":"user_question","status":"in_progress","requestId":"r1","questions":$questions}""",
            """{"id":"i2","kind":"user_question","status":"completed","requestId":"r2","questions":$questions,"answers":{"q0":["q0_o1"]}}""",
            """{"id":"i3","kind":"user_question","status":"cancelled","requestId":"r3","questions":$questions}""",
        )
        assertEquals(listOf("i1", "i2", "i3"), mapped.map { it.messageId })
        val pending = requireNotNull(mapped[0].userQuestion)
        assertTrue(pending.isPending)
        assertEquals("r1", pending.requestId)
        assertEquals("어디에 배포할까요?", mapped[0].content)
        assertEquals(listOf("q0_o0", "q0_o1"), pending.questions.single().options.map { it.id })
        assertEquals("내부 확인용", pending.questions.single().options.first().description)
        assertFalse(pending.questions.single().allowFreeText)
        val settled = requireNotNull(mapped[1].userQuestion)
        assertFalse(settled.isPending)
        assertEquals("운영", settled.questions.single().displayAnswer(settled.answers.getValue("q0")))
        assertFalse(requireNotNull(mapped[2].userQuestion).isPending)
    }

    @Test
    fun toleratedShapesFollowTheServerRulesAndUnanswerableItemsAreSkipped() {
        val mapped = messages(
            """{"id":"i1","kind":"user_question","status":"in_progress","requestId":"r1","questions":[
                {"key":"memo","question":"메모를 남겨 주세요"},{"id":"pick","question":"고르기","options":["하나","둘"],"multiSelect":true,"allowOther":true}]}""",
            """{"id":"i2","kind":"user_question","status":"in_progress","questions":[{"id":"q0","question":"답할 곳 없음"}]}""",
        )
        val questions = requireNotNull(mapped.single().userQuestion).questions
        assertEquals(listOf("memo", "pick"), questions.map { it.id })
        assertTrue(questions[0].allowFreeText)
        assertEquals(listOf("하나", "둘"), questions[1].options.map { it.id })
        assertTrue(questions[1].multiSelect)
        assertTrue(questions[1].allowFreeText)
    }

    @Test
    fun aNullFreeTextFlagFallsThroughToTheNextNameAndThenToTheServerRule() {
        val question = """"question":"고르기","options":["하나"]"""
        val questions = requireNotNull(
            messages(
                """{"id":"i1","kind":"user_question","status":"in_progress","requestId":"r1","questions":[
                    {"id":"next",$question,"allowFreeText":null,"allowCustom":null,"allowOther":true},
                    {"id":"none",$question,"allowFreeText":null},
                    {"id":"first",$question,"allowFreeText":false,"allowOther":true}]}""",
            ).single().userQuestion,
        ).questions
        assertEquals(mapOf("next" to true, "none" to false, "first" to false), questions.associate { it.id to it.allowFreeText })
    }
}
