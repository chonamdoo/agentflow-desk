package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.ui.components.formatEffortLabelKo
import com.agentflow.mobile.ui.components.formatProviderDisplayName
import com.agentflow.mobile.ui.components.reconcileSelectedModelWithCatalog
import com.agentflow.mobile.ui.components.resolveModelSelectionWithEffort
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatModelPickerHelpersTest {
    @Test
    fun providerNamesPreferServerLabelAndKoreanEffortLabelsMapCleanly() {
        assertEquals("Server Label", formatProviderDisplayName("agy", "Server Label"))
        assertEquals("Claude", formatProviderDisplayName("claude", providers = testProviders))
        assertEquals("Codex", formatProviderDisplayName("codex", providers = testProviders))
        assertEquals("Antigravity", formatProviderDisplayName("agy", providers = testProviders))
        assertEquals("Antigravity", formatProviderDisplayName("antigravity", providers = testProviders))
        assertEquals("노바 로컬", formatProviderDisplayName("nova-local", providers = testProviders))
        assertEquals("never-seen", formatProviderDisplayName("never-seen", providers = testProviders))

        assertEquals("기본", formatEffortLabelKo(null))
        assertEquals("낮음", formatEffortLabelKo("low"))
        assertEquals("보통", formatEffortLabelKo("medium"))
        assertEquals("높음", formatEffortLabelKo("high"))
        assertEquals("매우 높음", formatEffortLabelKo("xhigh"))
        assertEquals("최대", formatEffortLabelKo("max"))
        assertEquals("extreme", formatEffortLabelKo("extreme"))
    }

    @Test
    fun resolveModelSelectionWithEffortAndReconcileStaleEffort() {
        val codex = ChatModelOption(
            accountId = "host:codex",
            provider = "codex",
            model = "gpt-5.4",
            label = "Codex · GPT-5.4",
            efforts = listOf("low", "medium", "high"),
            defaultEffort = "medium",
        )
        val agy = ChatModelOption(
            accountId = "host:agy",
            provider = "agy",
            model = "gemini-4-neon-high",
            label = "Antigravity · Gemini 4",
        )

        assertEquals("medium", resolveModelSelectionWithEffort(codex, null).effort)
        assertEquals("high", resolveModelSelectionWithEffort(codex, codex.withEffort("high")).effort)
        assertNull(resolveModelSelectionWithEffort(agy, codex.withEffort("high")).effort)

        val stale = codex.withEffort("xhigh")
        val reconciled = reconcileSelectedModelWithCatalog(stale, listOf(codex))
        assertNotNull(reconciled)
        assertNull(reconciled?.effort)
        assertTrue(reconciled?.clearEffort == true)
    }
}
