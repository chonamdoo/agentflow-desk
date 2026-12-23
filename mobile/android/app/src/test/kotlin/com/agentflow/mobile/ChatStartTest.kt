package com.agentflow.mobile

import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.navigation.resolveChatStart
import com.agentflow.mobile.navigation.waitsForSend
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ChatStartTest {
    private fun session(id: String, project: String, at: Long, status: String = "idle") =
        ProjectSessionSummary(sessionId = id, projectId = project, title = id, status = status, updatedAtEpochMs = at)

    private val alpha = RegisteredProject("a", "Alpha", sessions = persistentListOf(session("a-old", "a", 1), session("a-new", "a", 5)))
    private val beta = RegisteredProject("b", "Beta", sessions = persistentListOf(session("b-1", "b", 9)))
    private val empty = RegisteredProject("c", "Gamma")

    private fun start(last: LastChat?, projects: List<RegisteredProject> = listOf(alpha, beta, empty)) =
        resolveChatStart(projects, last)?.let { it.project.projectId to it.session?.sessionId }

    @Test
    fun savedConversationWinsOverNewerOnes() {
        assertEquals("a" to "a-old", start(LastChat("a", "a-old")))
    }

    @Test
    fun missingOrArchivedConversationFallsBackInsideTheSameProject() {
        assertEquals("a" to "a-new", start(LastChat("a", "gone")))
        assertEquals("a" to "a-new", start(LastChat("a", null)))
        val archived = alpha.copy(sessions = persistentListOf(session("a-old", "a", 1), session("a-new", "a", 5, "archived")))
        assertEquals("a" to "a-old", start(LastChat("a", "a-new"), listOf(archived, beta)))
    }

    @Test
    fun aSavedTaskConversationOpensAgainButIsNotPickedByItself() {
        val withTask = alpha.copy(taskSessions = persistentListOf(session("a-task", "a", 20).copy(parentSessionId = "a-new")))
        assertEquals("a" to "a-task", start(LastChat("a", "a-task"), listOf(withTask)))
        assertEquals("a" to "a-new", start(LastChat("a", null), listOf(withTask)))
    }

    @Test
    fun withoutASavedProjectTheMostRecentConversationOpens() {
        assertEquals("b" to "b-1", start(null))
        assertEquals("b" to "b-1", start(LastChat("removed", "gone")))
    }

    @Test
    fun anEmptyLastProjectOpensTheMostRecentConversationOfAll() {
        assertEquals("b" to "b-1", start(LastChat("c", null)))
    }

    @Test
    fun onlyAPickThatWouldOpenANewConversationWaitsForTheSend() {
        val projects = listOf(alpha, beta, empty)
        assertTrue(waitsForSend("a", true, "c"))
        assertFalse(waitsForSend("a", true, "c", projects))
        assertTrue(waitsForSend("c", true, "a", projects))
        assertTrue(waitsForSend(null, true, "c", projects))
        assertFalse(waitsForSend("c", true, "c", projects))
        assertFalse(waitsForSend("a", false, "c"))
    }

    @Test
    fun aNewConversationStartsOnlyWhenThereIsNoneAtAll() {
        assertEquals("c" to null, start(LastChat("c", null), listOf(empty)))
        assertEquals("c" to null, start(null, listOf(empty)))
        assertNull(start(LastChat("a", "a-old"), emptyList()))
    }

    @Test
    fun eachComputerRemembersItsOwnLastConversation() {
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())
        assertNull(prefs.lastChat("desk-a"))
        prefs.setLastChat("desk-a", LastChat("a", "a-old"))
        prefs.setLastChat("desk-b", LastChat("b", null))
        assertEquals(LastChat("a", "a-old"), DevicePrefs(RuntimeEnvironment.getApplication()).lastChat("desk-a"))
        assertEquals(LastChat("b", null), prefs.lastChat("desk-b"))
        prefs.setLastChat("desk-a", LastChat("a", null))
        assertEquals(LastChat("a", null), prefs.lastChat("desk-a"))
    }
}
