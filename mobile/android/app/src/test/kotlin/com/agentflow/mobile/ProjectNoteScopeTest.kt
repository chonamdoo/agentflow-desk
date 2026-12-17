package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.viewmodel.noteKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class ProjectNoteScopeTest {
    @Test
    fun notesFollowPairingAndProjectButNotDisplayNames() {
        val host = HostProfile("id", "alias", "http://127.0.0.1", transportKind = TailscaleTransportKind.entries.first())
        val key = noteKey(host, "a")
        assertEquals(key, noteKey(host.copy(displayName = "renamed"), "a"))
        assertNotEquals(key, noteKey(host, "b"))
        assertNotEquals(key, noteKey(host.copy(pairedAtEpochMs = 1), "a"))
        assertNotEquals(key, noteKey(host.copy(id = "other"), "a"))
    }
}
