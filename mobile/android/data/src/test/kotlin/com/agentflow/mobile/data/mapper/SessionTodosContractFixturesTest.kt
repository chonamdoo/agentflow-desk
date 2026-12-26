package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ActiveTodoPlanParser
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.TodoOuterTurnState
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.core.model.WorkItemConflictCode
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionTurnDto
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionTodosContractFixturesTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun fixture(name: String): JsonObject {
        val candidates = listOf(
            File("../../../design/fixtures/session-todos/v1/$name"),
            File("design/fixtures/session-todos/v1/$name"),
            File("../../design/fixtures/session-todos/v1/$name"),
        )
        val file = candidates.firstOrNull { it.isFile }
            ?: error("Fixture not found: $name (cwd=${File(".").absolutePath})")
        return json.parseToJsonElement(file.readText()).jsonObject
    }

    @Test
    fun fixture02ActiveTodoPlanParserDistinguishesClearMalformedOrderAndDuplicateIds() {
        val snapshots = fixture("02-plan-change-and-lifecycle.json").getValue("snapshots").jsonObject
        assertNull(ActiveTodoPlanParser.parse(snapshots.getValue("neverEmitted")))

        val cleared = requireNotNull(ActiveTodoPlanParser.parse(snapshots.getValue("explicitClear")))
        assertTrue(cleared.isExplicitClear)
        assertTrue(cleared.entries.isEmpty())

        val activeTrueEmpty = requireNotNull(
            ActiveTodoPlanParser.parse(
                json.parseToJsonElement(
                    """{"planId":"p-c","rootThreadId":"t-1","generation":1,"planRevision":2,"active":true,"source":"native_tool","turnId":"turn-1","lastSeq":5,"entries":[]}""",
                ),
            ),
        )
        assertTrue(activeTrueEmpty.isExplicitClear)

        val onlyMalformedEntry = json.parseToJsonElement(
            """{"planId":"p-bad","rootThreadId":"t-1","generation":1,"planRevision":2,"active":false,"source":"native_tool","turnId":"turn-1","lastSeq":5,"entries":[{"entryId":"e1","text":"no status"}]}""",
        )
        assertNull(ActiveTodoPlanParser.parse(onlyMalformedEntry))

        val active = requireNotNull(ActiveTodoPlanParser.parse(snapshots.getValue("activePlan")))
        assertFalse(active.isExplicitClear)
        assertEquals(1, active.completedCount)
        assertEquals(2, active.activeCount)
        assertEquals(listOf("e1", "e2"), active.entries.map { it.entryId })

        val badFirstThenValidSameIdAndReversedPositions = json.parseToJsonElement(
            """{
                "planId":"p-1","rootThreadId":"t-1","generation":1,"planRevision":2,"active":true,
                "source":"native_tool","turnId":"turn-1","lastSeq":5,
                "entries":[
                    {"entryId":"dup","text":"   ","status":"pending","position":5},
                    {"entryId":"second","text":"나중 순서","status":"waiting_v9","position":1},
                    {"entryId":"dup","text":"유효 중복","status":"in_progress","position":0},
                    {"entryId":"dup","text":"무시될 중복","status":"completed","position":2}
                ]
            }""",
        )
        val parsed = requireNotNull(ActiveTodoPlanParser.parse(badFirstThenValidSameIdAndReversedPositions))
        assertEquals(listOf("dup", "second"), parsed.entries.map { it.entryId })
        assertEquals("유효 중복", parsed.entries.first().text)
        assertEquals(ReportedTodoStatus.IN_PROGRESS, parsed.entries.first().status)
        assertEquals(ReportedTodoStatus.UNKNOWN, parsed.entries.last().status)

        assertNull(ActiveTodoPlanParser.parse(json.parseToJsonElement("""{"planId":"broken"}""")))
        assertNull(ActiveTodoPlanParser.parse(json.parseToJsonElement("""[]""")))

        val activeTurnId = snapshots.getValue("activePlan").jsonObject["turnId"]?.jsonPrimitive?.content.orEmpty()
        val mapped = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(id = "s1", status = "idle"),
                turns = listOf(SessionTurnDto(id = activeTurnId, status = "interrupted")),
                activeTodoPlan = snapshots.getValue("activePlan"),
            ),
            "s1",
        )
        assertEquals("plan-active-1", mapped.activeTodoPlan?.planId)
        assertEquals(TodoOuterTurnState.INTERRUPTED, mapped.activeTodoPlanOuterTurnState)

        val isolated = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(id = "s1"),
                activeTodoPlan = json.parseToJsonElement("""{"planId":"broken"}"""),
            ),
            "s1",
        )
        assertNull(isolated.activeTodoPlan)
    }

    @Test
    fun fixture03ConflictCodesAndUnknownActorStaySafe() {
        val wireCodes = fixture("03-work-item-protection-conflicts.json")
            .getValue("conflictCodes")
            .jsonArray
            .map { it.jsonPrimitive.content }
        assertEquals(WorkItemConflictCode.entries.map { it.wire }, wireCodes)
        wireCodes.forEach { code ->
            assertNotNull(code, WorkItemConflictCode.fromWire(code))
        }
        assertEquals(WorkItemActor.HUMAN, WorkItemActor.fromWire("human"))
        assertEquals(WorkItemActor.AGENT, WorkItemActor.fromWire("agent"))
        assertEquals(WorkItemActor.SYSTEM, WorkItemActor.fromWire("system"))
        assertNull(WorkItemActor.fromWire("future_actor_v9"))
        assertNull(WorkItemActor.fromWire(null))
    }
}
