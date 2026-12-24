package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.SessionResultDto
import com.agentflow.mobile.domain.repository.KeptFolder
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SessionArchiveMappingTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun archived(body: String) = json.decodeFromString(SessionResultDto.serializer(), body).toSessionArchive()

    @Test
    fun theServersKeptFolderReasonIsRead() {
        val result = archived(
            """{"session":{"id":"s1","provider":"local-llm"},"seq":4,"worktree":{"status":"kept_changes","reason":"dirty_files","message":"kept"}}""",
        )
        assertEquals("s1", result.session)
        assertEquals(KeptFolder("kept_changes", "dirty_files", "kept"), result.folder)
    }

    @Test
    fun aReasonThisPhoneHasNeverSeenIsKeptAsSent() {
        val result = archived("""{"session":{"id":"s1"},"worktree":{"status":"held","reason":"new_reason","message":null}}""")
        assertEquals(KeptFolder("held", "new_reason", null), result.folder)
    }

    @Test
    fun aServerWithoutTheFolderFieldStillArchives() {
        val result = archived("""{"session":{"id":"s1"}}""")
        assertEquals("s1", result.session)
        assertNull(result.folder)
    }
}
