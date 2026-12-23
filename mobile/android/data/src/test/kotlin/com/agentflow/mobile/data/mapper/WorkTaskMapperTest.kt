package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.WorkDocumentFormat
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskDetail
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskReview
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.core.network.dto.WorkTaskDetailDto
import com.agentflow.mobile.core.network.dto.WorkTasksResponseDto
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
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

    private val wire = NetworkModule.provideJson()

    private val fixture: JsonObject by lazy {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/pm-work-tasks/responses.json") }
            .first { it.isFile }
        wire.parseToJsonElement(file.readText()).jsonObject
    }

    private fun detail(name: String): WorkTaskDetail {
        val dto = wire.decodeFromJsonElement<WorkTaskDetailDto>(fixture.getValue("details").jsonObject.getValue(name))
        return WorkTaskMapper.mapDetail(dto, dto.task.id)
    }

    @Test
    fun theSharedListIsReadAsTheServerSendsIt() {
        val board = WorkTaskMapper.map(wire.decodeFromJsonElement<WorkTasksResponseDto>(fixture.getValue("list")), "session-pm")
        assertEquals("project-1" to "0123456789abcdef", board.projectId to board.revision)
        assertEquals("확인 필요 5 · 작업 6개", board.stripLabel)
        assertEquals(List(5) { WorkTaskStatus.NEEDS_REVIEW } + WorkTaskStatus.WAITING, board.tasks.map { it.status })
        assertEquals("포스터 시안, 광고 문구 작업이 끝나면 시작", board.tasks.last().note)
        assertEquals(1_798_002_000_000L, board.tasks.first().startedAtEpochMs)
        assertEquals(
            listOf(
                WorkTaskRequestType.RESULT,
                WorkTaskRequestType.RESULT,
                WorkTaskRequestType.QUESTION,
                WorkTaskRequestType.SEND,
                WorkTaskRequestType.SEND,
                null,
            ),
            board.tasks.map { it.request?.type },
        )
        val question = requireNotNull(board.tasks[2].request?.question)
        assertEquals(listOf("option-1" to "서울", "option-2" to "부산"), question.options.map { it.id to it.label })
        assertEquals(listOf("option-2"), question.answerValues(listOf("option-2"), ""))
        assertEquals(listOf("대전"), question.answerValues(emptyList(), "대전"))
    }

    @Test
    fun aRequestOfAnUnknownKindKeepsTheTextItCameWith() {
        val dto = wire.decodeFromJsonElement<WorkTaskDetailDto>(wire.parseToJsonElement(
            """{"task":{"id":"t-1","title":"작업","status":"needs_review"},
               "request":{"id":"wreq-9","type":"later_kind","title":"새 요청","content":{"summary":"정해 주세요","content":"<p>원문</p>"}}}""",
        ))

        val detail = WorkTaskMapper.mapDetail(dto, "t-1")

        assertNull(detail.review)
        assertEquals("정해 주세요", detail.received)
    }

    @Test
    fun everySharedDetailCanBeShown() {
        val names = fixture.getValue("details").jsonObject.keys
        assertEquals(
            setOf(
                "approvalDone", "approvalOpen", "choiceDone", "choiceOpen", "questionOpen",
                "sendCheckDone", "sendCheckOpen", "sendDone", "sendOpen",
            ),
            names,
        )
        val choice = detail("choiceOpen").review as WorkTaskReview.Choice
        assertEquals("두 가지 색으로 그렸어요", choice.summary)
        assertEquals(
            listOf("option-1" to WorkDocumentFormat.SVG, "option-2" to WorkDocumentFormat.HTML),
            choice.choices.map { it.id to it.document.format },
        )
        assertEquals("**내일** 신청하세요", (detail("approvalOpen").review as WorkTaskReview.Approval).document.content)
        assertEquals("두 곳의 자료가 있어요", detail("questionOpen").context)
        val send = detail("sendOpen").review as WorkTaskReview.Send
        assertEquals("홍보 메일" to listOf("press@example.com", "partner@example.com"), send.account to send.recipients)
        assertEquals("신청 안내" to "내일 10시에 신청을 엽니다.", send.subject to send.body)
        val check = detail("sendCheckOpen").review as WorkTaskReview.Send
        assertEquals("홍보 채널" to listOf("#launch"), check.account to check.recipients)
        assertNull(check.subject)
        assertEquals("option-2", detail("choiceDone").outcome?.chosenId)
        names.filter { it.endsWith("Done") }.forEach { name ->
            assertNull(name, detail(name).requestId)
            assertTrue(name, detail(name).outcome?.review != null)
        }
    }

    @Test
    fun theSharedEventNamesTheParentConversationAndRevision() {
        val events = DeskRealtimeEventParser.parseFrame(fixture.getValue("event").toString())
        val event = events.single() as DeskRealtimeEvent.WorkTasksUpdated
        assertEquals("session-pm" to "0123456789abcdef", event.sessionId to event.revision)
    }
}
