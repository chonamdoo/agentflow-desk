package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProviderDirectoryTest {
    private val directory = ProviderDirectory(
        persistentListOf(ProviderEntry(ProviderId("Aurora"), "오로라", persistentListOf("aurora-cli"))),
    )

    @Test
    fun aProviderMissingFromTheListIsOneProviderWhateverItsCase() {
        assertEquals(ProviderId("ollama"), directory.idOf(" Ollama "))
        assertEquals(directory.idOf("ollama"), directory.idOf("OLLAMA"))
        assertEquals(ProviderDirectory().idOf("Claude"), ProviderDirectory().idOf("claude"))
        assertNull(directory.idOf(" "))
    }

    @Test
    fun aListedProviderKeepsTheServersIdAndName() {
        listOf("aurora", "AURORA", "Aurora-CLI").forEach {
            assertEquals(ProviderId("Aurora"), directory.idOf(it))
            assertEquals("오로라", directory.nameOf(it))
        }
    }
}
