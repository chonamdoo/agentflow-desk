package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskReview
import com.agentflow.mobile.core.network.dto.WorkTaskDetailDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkTaskMapperTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun review(type: String, content: String): WorkTaskReview? = WorkTaskMapper.mapDetail(
        json.decodeFromString<WorkTaskDetailDto>("""{"task":{"id":"t"},"request":{"id":"wreq-1","type":"$type","content":$content},"result":null}"""),
        "t",
    ).review

    @Test
    fun aMessageIsReadyOnlyWhenEveryPartCanBeShown() {
        val complete = """{"accountLabel":"메일","recipients":["a@x.com","b@x.com"],"subject":null,"body":" 본문 ","threadId":null}"""
        val send = review("send", complete) as WorkTaskReview.Send
        assertEquals(listOf("a@x.com", "b@x.com"), send.recipients)
        assertEquals(" 본문 ", send.body)
        assertTrue(review("send_check", complete) is WorkTaskReview.Send)
        listOf(
            complete.replace("\"메일\"", "null"),
            complete.replace("\"b@x.com\"", "7"),
            complete.replace("[\"a@x.com\",\"b@x.com\"]", "[]"),
            complete.replace("\"subject\":null", "\"subject\":{}"),
            complete.replace("\" 본문 \"", "null"),
            "null",
        ).forEach { assertNull(it, review("send", it)) }
    }

    @Test
    fun aResultWithAnUnknownFormatOrABrokenChoiceIsNotAnswerable() {
        assertTrue(review("result", """{"summary":null,"format":"html","content":"<p>"}""") is WorkTaskReview.Approval)
        assertNull(review("result", """{"summary":null,"format":"pdf","content":"x"}"""))
        assertNull(review("result", """{"summary":null,"content":"x"}"""))
        val choice = """{"id":"option-1","title":"가","format":"svg","content":"<svg/>"}"""
        assertTrue(review("result", """{"summary":null,"options":[$choice]}""") is WorkTaskReview.Choice)
        assertNull(review("result", """{"summary":null,"options":[$choice,$choice]}"""))
        assertNull(review("result", """{"summary":null,"options":[$choice,{"id":"option-2","title":"나"}]}"""))
        assertNull(review("brand_new", """{"summary":null,"format":"html","content":"<p>"}"""))
    }

    @Test
    fun answersUseTheShapeOfTheirRequest() {
        fun response(answer: WorkTaskAnswer) = WorkTaskMapper.answerRequest("wreq-1", answer).response
        assertEquals(mapOf("choice" to listOf("a")), response(WorkTaskAnswer.Choose("a")).answers)
        assertEquals(mapOf("feedback" to listOf("더 짧게")), response(WorkTaskAnswer.Revise("더 짧게")).answers)
        assertEquals("allow_once", response(WorkTaskAnswer.Approve).decision)
        assertEquals("deny" to "더 짧게", response(WorkTaskAnswer.Deny("더 짧게")).let { it.decision to it.message })
    }
}
