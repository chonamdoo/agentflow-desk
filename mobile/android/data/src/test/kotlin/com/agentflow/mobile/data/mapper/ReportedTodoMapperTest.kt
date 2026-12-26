package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.dto.SessionThreadDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReportedTodoMapperTest {
    private fun item(json: String, position: Int, sessionId: String = "s1") = SessionItemDto(
        sessionId = sessionId,
        turnId = "t$position",
        position = position,
        item = Json.parseToJsonElement(json),
    )

    private fun todo(vararg items: SessionItemDto, provider: String = "claude") = DeskMappers.mapSessionDetail(
        SessionDetailResponseDto(session = SessionDto(id = "s1", provider = provider), items = items.toList()),
        "s1",
    ).reportedTodo

    private fun list(id: String, todos: String) = """{"kind":"todo_list","id":"$id","status":"in_progress","todos":$todos}"""

    @Test
    fun onlyTheLastListOfThisSessionIsKeptForEveryProvider() {
        listOf("claude", "codex", "agy", "never-seen-provider").forEach { provider ->
            val mapped = requireNotNull(
                todo(
                    item(list("todo:t2", """[{"text":"새 일","status":"pending"}]"""), position = 2),
                    item(list("todo:t1", """[{"text":"옛 일","status":"completed"}]"""), position = 1),
                    item(list("todo:t9", """[{"text":"남의 일","status":"pending"}]"""), position = 9, sessionId = "s2"),
                    item("""{"kind":"assistant_message","id":"a1","text":"끝"}""", position = 3),
                    provider = provider,
                ),
            )
            assertEquals(provider, "todo:t2", mapped.itemId)
            assertEquals(provider, listOf("새 일"), mapped.todos.map { it.text })
        }
    }

    @Test
    fun oneConversationFromANewOrLoginlessProviderDoesNotHideTheOthers() {
        val providers = listOf("claude", "codex", "agy", "never-seen-provider", null)
        val project = DeskMappers.mapRegisteredProjects(
            projects = listOf(ProjectDto(id = "p", path = "/p", name = "독서 모임")),
            sessions = providers.mapIndexed { index, provider -> SessionDto(id = "s$index", projectId = "p", provider = provider) },
        ).single()
        assertEquals(providers, project.sessions.map { it.provider })
    }

    @Test
    fun statusNamesAndTextFallbackFollowTheSharedRule() {
        val raws = listOf("pending", "open", "todo", "in_progress", "running", "ACTIVE", " completed ", "done", "cancelled", "canceled", "dropped", "waiting_on_review", "")
        val todos = raws.mapIndexed { index, raw -> """{"text":"일 $index","status":"$raw"}""" } +
            """{"content":"content 로 온 일"}""" +
            """{"text":"   ","status":"completed"}""" +
            """{"status":"completed"}""" +
            """"글자만""""
        val mapped = requireNotNull(todo(item(list("todo:t1", todos.joinToString(",", "[", "]")), position = 1)))
        assertEquals(
            List(3) { ReportedTodoStatus.PENDING } +
                List(3) { ReportedTodoStatus.IN_PROGRESS } +
                List(2) { ReportedTodoStatus.COMPLETED } +
                List(3) { ReportedTodoStatus.CANCELLED } +
                List(3) { ReportedTodoStatus.UNKNOWN },
            mapped.todos.map { it.status },
        )
        assertEquals("content 로 온 일", mapped.todos.last().text)
        assertEquals(2, mapped.completedCount)
        assertEquals(mapped.todos.size - 3, mapped.activeCount)
    }

    @Test
    fun aSessionWithoutATodoListHasNone() {
        assertNull(todo(item("""{"kind":"assistant_message","id":"a1","text":"안녕"}""", position = 1)))
    }

    @Test
    fun followupsAreMappedOnlyAfterLatestTurnAndCappedAtFour() {
        val active = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(id = "s1"),
                items = listOf(
                    item("""{"kind":"assistant_message","id":"a1","text":"완료"}""", position = 1),
                    item(
                        """{"kind":"followups","id":"fu-1","source":"utility","suggestions":[
                            {"prompt":"하나","label":"1번"},
                            {"prompt":"둘"},
                            {"prompt":"셋"},
                            {"prompt":"넷"},
                            {"prompt":"다섯"}
                        ]}""",
                        position = 2,
                    ),
                ),
            ),
            "s1",
        )
        assertEquals("fu-1", active.followups?.itemId)
        assertEquals(4, active.followups?.suggestions?.size)
        assertEquals("1번", active.followups?.suggestions?.first()?.displayText)

        val clearedByUser = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(id = "s1"),
                items = listOf(
                    item("""{"kind":"followups","id":"fu-1","source":"utility","suggestions":[{"prompt":"하나"}]}""", position = 1),
                    item("""{"kind":"user_message","id":"u2","text":"새 질문"}""", position = 2),
                ),
            ),
            "s1",
        )
        assertNull(clearedByUser.followups)
    }

    @Test
    fun followupsIgnoreChildThreadsAndFollowLastRootTurn() {
        val mapped = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(id = "s1"),
                threads = listOf(
                    SessionThreadDto(id = "root", sessionId = "s1"),
                    SessionThreadDto(id = "child-1", sessionId = "s1", parentThreadId = "root"),
                ),
                items = listOf(
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "root",
                        turnId = "t1",
                        position = 1,
                        item = Json.parseToJsonElement("""{"kind":"followups","id":"fu-root","source":"utility","suggestions":[{"prompt":"루트 추천"}]}"""),
                    ),
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "root",
                        turnId = "t1",
                        position = 2,
                        item = Json.parseToJsonElement("""{"kind":"assistant_message","id":"a-root","text":"마무리"}"""),
                    ),
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "child-1",
                        turnId = "t-sub",
                        position = 3,
                        item = Json.parseToJsonElement("""{"kind":"user_message","id":"u-sub","text":"서브"}"""),
                    ),
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "child-1",
                        turnId = "t-sub",
                        position = 4,
                        item = Json.parseToJsonElement("""{"kind":"followups","id":"fu-sub","source":"utility","suggestions":[{"prompt":"서브 추천"}]}"""),
                    ),
                ),
            ),
            "s1",
        )
        assertEquals("fu-root", mapped.followups?.itemId)
        assertEquals(listOf("루트 추천"), mapped.followups?.suggestions?.map { it.prompt })
    }
}
