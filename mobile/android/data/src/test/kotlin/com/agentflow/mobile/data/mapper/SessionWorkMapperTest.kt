package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionWorkMapperTest {
    private fun item(json: String, position: Int, turnId: String = "t1") = SessionItemDto(
        sessionId = "s1",
        turnId = turnId,
        position = position,
        item = Json.parseToJsonElement(json),
    )

    private fun messages(vararg items: SessionItemDto, provider: String? = "claude"): List<ProjectSessionMessage> =
        DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(session = SessionDto(id = "s1", provider = provider), items = items.toList()),
            "s1",
        ).messages

    private val providers = listOf("claude", "codex", "agy", "never-seen-provider", null)
    private val stoppedAnswer =
        """{"kind":"assistant_message","id":"interrupted-files:t1","status":"cancelled","text":"","fileEvidence":{"truncated":false,"files":[{"path":"a.kt","action":"add","state":"applied"}]}}"""
    private val question = """{"kind":"user_message","id":"u1","input":{"text":"해 줘"}}"""
    private val answer = """{"kind":"assistant_message","id":"a1","text":"끝"}"""

    private fun command(status: String, extra: String = "") =
        """{"kind":"tool_call","id":"c1","toolKind":"command","toolName":"run","status":"$status","command":"ls -al"$extra}"""

    @Test
    fun toolCallsBecomeOneGroupOnTheFollowingAnswerForEveryProvider() {
        providers.forEach { provider ->
            val mapped = messages(
                item(question, 1),
                item(command("completed", ""","exitCode":2,"output":{"text":"없음","truncated":true}"""), 2),
                item("""{"kind":"tool_call","id":"f1","toolKind":"file_edit","toolName":"patch","status":"completed","changes":[{"path":"a.kt","diff":"+one"},{"path":"b.kt"}]}""", 3),
                item("""{"kind":"tool_call","id":"m1","toolKind":"mcp","toolName":"x","status":"in_progress","server":"docs","tool":"search"}""", 4),
                item("""{"kind":"tool_call","id":"n1","toolKind":"hologram","toolName":"projector","status":"waiting_on_moon"}""", 5),
                item("""{"kind":"brand_new_kind","id":"z1","status":"completed","message":"새 종류"}""", 6),
                item(answer, 7),
                provider = provider,
            )
            assertEquals(provider, listOf("u1", "a1"), mapped.map { it.messageId })
            val work = mapped.last().work
            assertEquals(provider, listOf("c1", "f1", "m1", "n1", "z1"), work.map { it.rowId })
            assertEquals(provider, listOf("명령 실행", "파일 수정", "docs · search", "projector", "brand_new_kind"), work.map { it.title })
            assertEquals(provider, listOf("실패", "완료", "실행 중", "waiting_on_moon", "완료"), work.map { it.status })
            assertEquals(provider, listOf("ls -al", "파일 2개", "", "", "새 종류"), work.map { it.summary })
            assertEquals(provider, listOf(true, false, false, false, false), work.map { it.isFailed })
            assertEquals(provider, "ls -al\n\n없음\n\n… 출력 일부만 표시\n\n종료 코드 2", work.first().detail)
            assertTrue(provider, work[1].detail.contains("a.kt\n+one"))
        }
    }

    @Test
    fun storedFileChangesAreShownOnAnswersAndErrors() {
        providers.forEach { provider ->
            val mapped = messages(
                item(question, 1),
                item(
                    """{"kind":"assistant_message","id":"a1","text":"고쳤어요","fileEvidence":{"truncated":true,"files":[
                      {"path":"a.kt","action":"edit","state":"applied","patch":"+one","patchTruncated":true},
                      {"path":"b.kt","action":"teleport","state":"humming","patchTruncated":false}]}}""",
                    2,
                ),
                item("""{"kind":"error","id":"e1","error":{"message":"멈춤"},"fileEvidence":{"truncated":false,"files":[{"path":"c.kt","action":"read","state":"failed"}]}}""", 3, "t2"),
                provider = provider,
            )
            assertEquals(provider, listOf("u1", "a1", "e1"), mapped.map { it.messageId })
            assertEquals(provider, listOf("파일 수정", "teleport", "파일 기록 일부만 표시"), mapped[1].work.map { it.title })
            assertEquals(provider, listOf("적용됨", "humming", ""), mapped[1].work.map { it.status })
            assertEquals(provider, "a.kt\n\n+one\n\n… 변경 내용 일부만 표시", mapped[1].work.first().detail)
            assertEquals(provider, listOf("a1:file:0", "a1:file:1", "a1:file:more"), mapped[1].work.map { it.rowId })
            assertEquals(provider, listOf("파일 읽기"), mapped[2].work.map { it.title })
            assertTrue(provider, mapped[2].work.single().isFailed)
        }
    }

    @Test
    fun aStoppedAnswerWithOnlyFileChangesStillShowsThem() {
        providers.forEach { provider ->
            val mapped = messages(item(question, 1), item(stoppedAnswer, 2), provider = provider)
            assertEquals(provider, 2, mapped.size)
            assertEquals(provider, BotChatRole.SYSTEM, mapped.last().role)
            assertEquals(provider, "", mapped.last().content)
            assertEquals(provider, listOf("파일 추가"), mapped.last().work.map { it.title })
        }
    }

    @Test
    fun aStoppedTurnsFilesStayBeforeTheNextQuestion() {
        val next = """{"kind":"user_message","id":"u2","input":{"text":"그만하고 이거"}}"""
        val mapped = messages(item(question, 1), item(next, 2, "t2"), item(stoppedAnswer, 3))
        assertEquals(listOf("u1", "work-interrupted-files:t1:file:0", "u2"), mapped.map { it.messageId })
    }

    @Test
    fun oneEditStoredAsProposedAndAppliedIsOneRow() {
        providers.forEach { provider ->
            val mapped = messages(
                item(question, 1),
                item(
                    """{"kind":"assistant_message","id":"a1","text":"끝","fileEvidence":{"truncated":false,"files":[
                      {"path":"a.kt","action":"edit","state":"proposed","patch":"+one","patchTruncated":false},
                      {"path":"b.kt","action":"edit","state":"applied","patch":"+one","patchTruncated":false},
                      {"path":"a.kt","action":"edit","state":"applied","patch":"+one","patchTruncated":false},
                      {"path":"a.kt","action":"edit","state":"applied","patch":"+two","patchTruncated":false}]}}""",
                    2,
                ),
                provider = provider,
            )
            val work = mapped.last().work
            assertEquals(provider, listOf("a1:file:0", "a1:file:1", "a1:file:3"), work.map { it.rowId })
            assertEquals(provider, listOf("적용됨", "적용됨", "적용됨"), work.map { it.status })
        }
    }

    @Test
    fun separateEditsStaySeparateRows() {
        providers.forEach { provider ->
            val mapped = messages(
                item(question, 1),
                item(
                    """{"kind":"assistant_message","id":"a1","text":"끝","fileEvidence":{"truncated":false,"files":[
                      {"path":"a.kt","action":"edit","state":"applied","patchTruncated":false},
                      {"path":"a.kt","action":"edit","state":"failed","patchTruncated":false},
                      {"path":"b.kt","action":"edit","state":"proposed","patchTruncated":false},
                      {"path":"b.kt","action":"edit","state":"applied","patchTruncated":false},
                      {"path":"c.kt","action":"edit","state":"applied","patch":"+one","patchTruncated":false},
                      {"path":"c.kt","action":"edit","state":"applied","patch":"+one","patchTruncated":false},
                      {"path":"d.kt","action":"edit","state":"proposed","patch":"+one","patchTruncated":false},
                      {"path":"d.kt","action":"edit","state":"failed","patch":"+one","patchTruncated":false},
                      {"path":"e.kt","action":"edit","state":"proposed","patch":"+one","patchTruncated":false},
                      {"path":"e.kt","action":"edit","state":"proposed","patch":"+one","patchTruncated":false}]}}""",
                    2,
                ),
                provider = provider,
            )
            val work = mapped.last().work
            assertEquals(provider, List(10) { "a1:file:$it" }, work.map { it.rowId })
            assertEquals(provider, listOf("적용됨", "실패", "제안됨", "적용됨", "적용됨", "적용됨", "제안됨", "실패", "제안됨", "제안됨"), work.map { it.status })
            assertEquals(provider, 2, work.count { it.isFailed })
        }
    }

    @Test
    fun answersWithoutAnIdKeepSeparateRows() {
        val files = """"fileEvidence":{"truncated":false,"files":[{"path":"a.kt","action":"edit","state":"applied"}]}"""
        val mapped = messages(
            item(question, 1),
            item("""{"kind":"assistant_message","id":null,"text":"하나",$files}""", 2),
            item("""{"kind":"assistant_message","id":null,"text":"둘",$files}""", 3),
        )
        assertEquals(listOf("t1-2:file:0", "t1-3:file:0"), mapped.flatMap { it.work }.map { it.rowId })
    }

    @Test
    fun aCompletedCallWithAnErrorReadsAsFailed() {
        providers.forEach { provider ->
            val mapped = messages(
                item(question, 1),
                item(command("completed", ""","error":{"message":"권한 없음"}"""), 2),
                item(answer, 3),
                provider = provider,
            )
            assertEquals(provider, "실패", mapped.last().work.single().status)
            assertTrue(provider, mapped.last().work.single().isFailed)
        }
    }

    @Test
    fun theSameItemStaysOneRowFromRunningToAnswered() {
        val running = messages(item(question, 1), item(command("in_progress"), 2))
        val answered = messages(item(question, 1), item(command("in_progress"), 2), item(command("completed"), 3), item(answer, 4))
        assertEquals(listOf("c1"), running.last().work.map { it.rowId })
        assertEquals("실행 중", running.last().work.single().status)
        assertEquals(listOf("c1"), answered.last().work.map { it.rowId })
        assertEquals("완료", answered.last().work.single().status)
        assertEquals(2, answered.size)
    }

    @Test
    fun aConversationWithoutToolsIsUnchanged() {
        val mapped = messages(
            item(question, 1),
            item("""{"kind":"todo_list","id":"todo","todos":[]}""", 2),
            item("""{"kind":"subagent","id":"sub","childThreadId":"c"}""", 3),
            item("""{"kind":"followups","id":"f","suggestions":[]}""", 4),
            item(answer, 5),
            provider = "never-seen-provider",
        )
        assertEquals(listOf("u1", "a1"), mapped.map { it.messageId })
        assertTrue(mapped.all { it.work.isEmpty() })
    }
}
