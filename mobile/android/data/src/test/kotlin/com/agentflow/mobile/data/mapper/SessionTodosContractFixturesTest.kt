package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ActiveTodoPlanParser
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.core.model.WorkItemConflictCode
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
    fun fixture02ActiveTodoPlanParserDistinguishesNullClearDuplicateIdsAndMalformedJson() {
        val snapshots = fixture("02-plan-change-and-lifecycle.json").getValue("snapshots").jsonObject
        assertNull(ActiveTodoPlanParser.parse(snapshots.getValue("neverEmitted")))

        val cleared = requireNotNull(ActiveTodoPlanParser.parse(snapshots.getValue("explicitClear")))
        assertTrue(cleared.isExplicitClear)
        assertTrue(cleared.entries.isEmpty())

        val active = requireNotNull(ActiveTodoPlanParser.parse(snapshots.getValue("activePlan")))
        assertFalse(active.isExplicitClear)
        assertEquals(1, active.completedCount)
        assertEquals(2, active.activeCount)
        assertEquals(listOf("e1", "e2"), active.entries.map { it.entryId })

        val duplicateAndBad = json.parseToJsonElement(
            """{
                "planId":"p-1","rootThreadId":"t-1","generation":1,"planRevision":2,"active":true,
                "source":"native_tool","turnId":"turn-1","lastSeq":5,
                "entries":[
                    {"entryId":"dup","text":"first","status":"in_progress"},
                    {"entryId":"dup","text":"second","status":"completed"},
                    {"entryId":"missing-status","text":"no status"},
                    {"entryId":"blank-text","text":"   ","status":"pending"},
                    {"entryId":"future","text":"unknown status","status":"waiting_v9"}
                ]
            }""",
        )
        val deduped = requireNotNull(ActiveTodoPlanParser.parse(duplicateAndBad))
        assertEquals(listOf("dup", "future"), deduped.entries.map { it.entryId })
        assertEquals("first", deduped.entries.first().text)
        assertEquals(ReportedTodoStatus.IN_PROGRESS, deduped.entries.first().status)
        assertEquals(ReportedTodoStatus.UNKNOWN, deduped.entries.last().status)

        assertNull(ActiveTodoPlanParser.parse(json.parseToJsonElement("""{"planId":"broken"}""")))
        assertNull(ActiveTodoPlanParser.parse(json.parseToJsonElement("""[]""")))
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
