package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CompletionCheckMapperTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun row(position: Int, turnId: String, item: String, sessionId: String = "s-1") =
        """{"sessionId":"$sessionId","threadId":"th-1","turnId":"$turnId","position":$position,"item":$item,
            "createdAt":"2026-12-22T04:00:0$position.000Z","updatedAt":"2026-12-22T04:00:0$position.000Z"}"""

    private fun turn(id: String, kind: String?) =
        """{"sessionId":"s-1","id":"$id","threadId":"th-1","status":"completed","startedAt":"2026-12-22T04:00:00.000Z",
            "completedAt":null,"error":null,"forkPoint":null,"kind":${kind?.let { "\"$it\"" }}}"""

    private fun userMessage(id: String, text: String, origin: String? = null) =
        """{"id":"$id","kind":"user_message","status":"completed","clientMessageId":"c-$id",
            "input":{"text":"$text","attachments":[]${origin?.let { ",\"origin\":\"$it\"" }.orEmpty()}}}"""

    private fun answer(id: String, text: String) = """{"id":"$id","kind":"assistant_message","status":"completed","text":"$text"}"""

    private fun check(
        state: String = "retry_running",
        autoTurnIds: String = """["t-2"]""",
        id: String = "cc_1",
        itemId: String = id,
    ) = """{"id":"$itemId","kind":"completion_check","chainId":"$id","sessionId":"s-1","projectId":"proj-1","originTurnId":"t-1",
            "state":"$state","status":null,"reason":null,"stoppedBy":null,"stopDetail":null,"returnedCount":1,"maxReturns":3,
            "commandsHash":"aaaa","failures":[{"index":0,"command":"pnpm test","exitCode":1,"timedOut":false,"logTailBytes":8192},
            {"index":1,"command":"sleep 900","exitCode":null,"timedOut":true,"logTailBytes":0}],
            "autoTurnIds":$autoTurnIds,"updatedAt":"2026-12-22T04:00:00Z"}"""

    private fun detail(
        items: List<String>,
        turns: List<String> = emptyList(),
        provider: String = "local-llm",
    ): ProjectSessionDetail {
        val body = """{"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"$provider"},
            "threads":[],"turns":[${turns.joinToString(",")}],"items":[${items.joinToString(",")}],"queuedMessages":[]}"""
        return DeskMappers.mapSessionDetail(json.decodeFromString(SessionDetailResponseDto.serializer(), body), "s-1")
    }

    @Test
    fun aStoredCheckIsReadApartFromTheMessages() {
        val detail = detail(
            listOf(
                row(1, "t-1", userMessage("u-1", "고쳐 줘")),
                row(2, "t-1", answer("a-1", "고쳤어요")),
                row(3, "t-1", check()),
                row(4, "t-2", userMessage("u-2", "실패 로그", origin = "completion_check")),
                row(5, "t-2", answer("a-2", "다시 고쳤어요")),
            ),
        )
        assertEquals(listOf("u-1", "a-1", "a-2"), detail.messages.map { it.messageId })
        val check = detail.completionChecks.single()
        assertEquals("cc_1", check.id)
        assertEquals("retry_running", check.state)
        assertNull(check.status)
        assertNull(check.reason)
        assertEquals(1, check.returnedCount)
        assertEquals(3, check.maxReturns)
        assertEquals(listOf("t-2"), check.autoTurnIds)
        assertEquals("a-1", check.afterMessageId)
        assertEquals(
            listOf(CompletionCheckFailure("pnpm test", 1, false), CompletionCheckFailure("sleep 900", null, true)),
            check.failures,
        )
    }

    @Test
    fun everyProviderReadsTheSameCheckAndHidesTheSameAutomaticMessage() {
        for (provider in listOf("claude", "codex", "agy", "local-llm")) {
            val detail = detail(
                listOf(
                    row(1, "t-1", userMessage("u-1", "고쳐 줘")),
                    row(2, "t-1", check()),
                    row(3, "t-2", userMessage("u-2", "실패 로그", origin = "completion_check")),
                ),
                provider = provider,
            )
            assertEquals(provider, detail.session.provider)
            assertEquals(provider, listOf("u-1"), detail.messages.map { it.messageId })
            assertEquals(provider, listOf("retry_running"), detail.completionChecks.map { it.state })
            assertEquals(provider, listOf(AutomaticReturn("u-2", 1, "u-1")), detail.automaticReturns)
        }
    }

    @Test
    fun anAutomaticMessageIsRecognizedByEachServerMarkAlone() {
        val message = userMessage("u-2", "실패 로그")
        val marks = mapOf(
            "origin" to detail(listOf(row(1, "t-2", userMessage("u-2", "실패 로그", origin = "completion_check")))),
            "turn kind" to detail(listOf(row(1, "t-2", message)), listOf(turn("t-2", "completion_check"))),
            "autoTurnIds" to detail(listOf(row(1, "t-2", message), row(2, "t-1", check()))),
        )
        marks.forEach { (mark, detail) ->
            assertTrue(mark, detail.messages.isEmpty())
            assertEquals(mark, listOf("u-2"), detail.automaticReturns.map { it.id })
        }
        assertEquals(listOf(null, null, 1), marks.values.map { it.automaticReturns.single().number })
    }

    @Test
    fun automaticMessagesAreCountedInTheOrderTheServerGave() {
        val detail = detail(
            listOf(
                row(1, "t-1", userMessage("u-1", "고쳐 줘")),
                row(2, "t-1", check(autoTurnIds = """["t-2","t-3"]""")),
                row(3, "t-2", userMessage("u-2", "실패 로그", origin = "completion_check")),
                row(4, "t-2", answer("a-2", "다시 고쳤어요")),
                row(5, "t-3", userMessage("u-3", "실패 로그", origin = "completion_check")),
                row(6, "t-9", userMessage("u-9", "실패 로그", origin = "completion_check")),
            ),
        )
        assertEquals(
            listOf(AutomaticReturn("u-2", 1, "u-1"), AutomaticReturn("u-3", 2, "a-2"), AutomaticReturn("u-9", null, "a-2")),
            detail.automaticReturns,
        )
    }

    @Test
    fun aPersonsMessageIsNeverHiddenByItsWords() {
        val detail = detail(
            listOf(
                row(1, "t-1", userMessage("u-1", "completion_check 실패 로그")),
                row(2, "t-3", userMessage("u-3", "실패 로그", origin = "phone")),
                row(3, "t-1", check(autoTurnIds = "[]")),
            ),
            listOf(turn("t-1", null), turn("t-3", "work")),
        )
        assertEquals(listOf("u-1", "u-3"), detail.messages.map { it.messageId })
        assertTrue(detail.automaticReturns.isEmpty())
    }

    @Test
    fun anUnknownOriginBreaksNothingAndKeepsTheMessage() {
        for (origin in listOf("\"a_new_origin\"", "\"\"", "null", "7", "true", "{}", "[]")) {
            val message = """{"id":"u-2","kind":"user_message","status":"completed",
                "input":{"text":"이어서 해 줘","attachments":[],"origin":$origin}}"""
            val loaded = detail(listOf(row(1, "t-2", message), row(2, "t-2", answer("a-2", "했어요"))))
            assertEquals(origin, listOf("u-2", "a-2"), loaded.messages.map { it.messageId })
            assertTrue(origin, loaded.automaticReturns.isEmpty())

            val automatic = detail(listOf(row(1, "t-2", message)), listOf(turn("t-2", "completion_check")))
            assertTrue(origin, automatic.messages.isEmpty())
            assertEquals(origin, listOf("u-2"), automatic.automaticReturns.map { it.id })
        }
    }

    @Test
    fun theSameIdReplacesTheEarlierValue() {
        val detail = detail(listOf(row(1, "t-1", check("check_running")), row(2, "t-1", check("retry_running"))))
        assertEquals(listOf("retry_running"), detail.completionChecks.map { it.state })
        assertNull(detail.completionChecks.single().afterMessageId)
    }

    @Test
    fun theSameChainIdReplacesTheEarlierValueUnderAnotherItemId() {
        val detail = detail(
            listOf(
                row(1, "t-1", check("retry_running", itemId = "item-1")),
                row(2, "t-1", check("reported", itemId = "item-2")),
            ),
        )
        assertEquals(listOf("cc_1"), detail.completionChecks.map { it.id })
        assertEquals(listOf("reported"), detail.completionChecks.map { it.state })
    }

    @Test
    fun anotherConversationsResultNeitherHidesNorNumbersAMessage() {
        val detail = detail(
            listOf(
                row(1, "t-1", userMessage("u-1", "고쳐 줘")),
                row(2, "t-1", check()),
                row(3, "t-2", userMessage("u-2", "실패 로그", origin = "completion_check")),
                row(4, "t-3", userMessage("u-3", "이어서 해 줘")),
                row(5, "t-9", check(autoTurnIds = """["t-3","t-2"]""", id = "cc_9"), sessionId = "s-9"),
            ),
        )
        assertEquals(listOf("u-1", "u-3"), detail.messages.map { it.messageId })
        assertEquals(listOf(AutomaticReturn("u-2", 1, "u-1")), detail.automaticReturns)
    }

    @Test
    fun missingFieldsDoNotBreakTheConversation() {
        val detail = detail(
            listOf(
                row(1, "t-1", userMessage("u-1", "안녕")),
                row(2, "t-1", """{"id":"cc_2","kind":"completion_check","failures":[{}, 3],"autoTurnIds":null}"""),
            ),
        )
        assertEquals(listOf("u-1"), detail.messages.map { it.messageId })
        val check = detail.completionChecks.single()
        assertEquals("cc_2", check.id)
        assertNull(check.state)
        assertNull(check.returnedCount)
        assertTrue(check.failures.isEmpty())
    }

    @Test
    fun onlyAnAvailableCapabilityOpensTheResults() {
        fun available(body: String) =
            CompletionCheckMapper.isAvailable(json.decodeFromString(CapabilitiesSnapshotDto.serializer(), body))
        assertTrue(available("""{"schema":1,"items":{"sessions.completion_checks":{"state":"available"}}}"""))
        assertFalse(available("""{"schema":1,"items":{"sessions.completion_checks":{"state":"unavailable","reason":"disabled"}}}"""))
        assertFalse(available("""{"schema":1,"items":{}}"""))
        assertFalse(available("""{"schema":2,"items":{"sessions.completion_checks":{"state":"available"}}}"""))
        assertFalse(CompletionCheckMapper.isAvailable(null))
    }
}
