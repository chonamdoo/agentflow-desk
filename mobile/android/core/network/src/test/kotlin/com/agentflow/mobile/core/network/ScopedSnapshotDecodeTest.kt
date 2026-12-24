package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.recall.RecallSnapshotCapabilitiesResponseDto
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScopedSnapshotDecodeTest {

    private val json = NetworkModule.provideJson()

    private fun scopedSnapshot(): String {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/mobile-scope/scoped-snapshot.json")
            if (candidate.isFile) return candidate.readText()
            dir = dir.parentFile
        }
        error("Could not locate design/fixtures/mobile-scope/scoped-snapshot.json")
    }

    @Test
    fun projectLimitedSnapshotDecodesWithTheAllowedProjectIntact() {
        val snapshot = json.decodeFromString<SnapshotResponseDto>(scopedSnapshot())

        assertEquals(listOf("pub-alpha"), snapshot.projects.map { it.id })
        assertEquals(2, snapshot.sessions.size)
        assertTrue(snapshot.sessions.all { it.projectId == "pub-alpha" })
        assertEquals(listOf("inbox-alpha"), snapshot.inbox.map { it.id })
        assertNull(snapshot.roleSessions?.orchestrator)
        assertNotNull(snapshot.settings)
        assertTrue(snapshot.capabilities!!.items.isNotEmpty())

        val af = snapshot.af!!
        assertEquals(1, af.runs.size)
        assertEquals("pub-alpha", af.runs.single().project)
        assertEquals(listOf("pub-alpha"), af.projects.map { it.id })
        assertEquals(af.runs.map { it.run }, af.projects.single().runs.map { it.run })
    }

    @Test
    fun recallCapabilityReaderAcceptsTheProjectLimitedSnapshot() {
        val snapshot = json.decodeFromString<RecallSnapshotCapabilitiesResponseDto>(scopedSnapshot())
        assertTrue(snapshot.capabilities!!.items.isNotEmpty())
    }
}
