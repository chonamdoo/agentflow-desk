package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.lastSent
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class SessionMessageDeliveryTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun messages(
        sessionStatus: String,
        secondTurn: String,
        secondItem: String = "completed",
        archivedAt: String = "",
    ): List<ProjectSessionMessage> =
        DeskMappers.mapSessionDetail(
            json.decodeFromString<SessionDetailResponseDto>(
                """{"session":{"id":"s1","status":"$sessionStatus","archivedAt":"$archivedAt"},
                "turns":[{"id":"t1","status":"running"},{"id":"t2","status":"$secondTurn"}],
                "items":[
                {"sessionId":"s1","turnId":"t1","position":1,"item":{"id":"one","kind":"user_message","status":"completed","input":{"text":"첫 말"}}},
                {"sessionId":"s1","turnId":"t2","position":2,"item":{"id":"two","kind":"user_message","status":"$secondItem",
                 "input":{"text":" 둘째 말 ","attachments":[{"name":"a.png"}]}}},
                {"sessionId":"s1","turnId":"t1","position":3,"item":{"id":"answer","kind":"assistant_message","text":"답"}}]}""",
            ),
            "s1",
        ).messages

    @Test
    fun aWaitingMessageStaysBelowTheAnswerThatIsStillRunning() {
        val mapped = messages("running", "queued")
        assertEquals(listOf("one", "answer", "two"), mapped.map { it.messageId })
        assertEquals(MessageDelivery.QUEUED, mapped.last().delivery)
        assertEquals("answer", mapped.lastSent?.messageId)
    }

    @Test
    fun aWaitingMessageBecomesAnOrdinaryOneWhenItsTurnStarts() {
        val mapped = messages("running", "running")
        assertEquals(listOf("one", "two", "answer"), mapped.map { it.messageId })
        assertEquals(setOf(MessageDelivery.SENT), mapped.map { it.delivery }.toSet())
    }

    @Test
    fun aMessageLeftBehindByArchivingDoesNotPromiseAnAnswer() {
        listOf("archived", "idle").forEach { assertEquals(MessageDelivery.HELD, messages(it, "queued").last().delivery) }
    }

    @Test
    fun anArchivedConversationThatStillReadsAsRunningDoesNotPromiseAnAnswer() {
        listOf("queued", "running").forEach {
            val mapped = messages(it, "queued", archivedAt = "2026-12-23T00:00:00Z")
            assertEquals(MessageDelivery.HELD, mapped.last().delivery)
        }
    }

    @Test
    fun aDroppedMessageKeepsOnlyTheTypedTextForTheComposer() {
        val dropped = messages("idle", "interrupted", "cancelled").single { it.messageId == "two" }
        assertEquals(MessageDelivery.DROPPED, dropped.delivery)
        assertEquals("둘째 말", dropped.typedText)
        assertEquals(true, dropped.hasAttachments)
        assertEquals("둘째 말\n\n첨부 파일: a.png", dropped.content)
    }
}
