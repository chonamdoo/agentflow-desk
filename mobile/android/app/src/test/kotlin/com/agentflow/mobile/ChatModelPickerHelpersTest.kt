package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CustomModelEntry
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.ui.components.activeServiceTiers
import com.agentflow.mobile.ui.components.applyCustomModels
import com.agentflow.mobile.ui.components.filterHiddenModels
import com.agentflow.mobile.ui.components.formatEffortLabelKo
import com.agentflow.mobile.ui.components.formatEffectiveServiceTierSuffixKo
import com.agentflow.mobile.ui.components.formatProviderDisplayName
import com.agentflow.mobile.ui.components.formatServiceTierLabelKo
import com.agentflow.mobile.ui.components.formatServiceTierSuffixKo
import com.agentflow.mobile.ui.components.reconcileSelectedModelWithCatalog
import com.agentflow.mobile.ui.components.resolveModelSelectionWithEffort
import com.agentflow.mobile.ui.components.resolveScopedModelOption
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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

    @Test
    fun serviceTierLabelsResetAndReconcileFollowModelCapabilities() {
        val fastOnly = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(
                ModelServiceTier(id = "standard", label = "Standard"),
                ModelServiceTier(id = "fast", label = "Fast", description = "2배 속도 · 사용량 증가"),
            ),
        )
        val multiTier = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-b",
            label = "Model B",
            serviceTiers = listOf(
                ModelServiceTier(id = "fast", label = "Fast"),
                ModelServiceTier(id = "ultrafast", label = "Ultra", description = "가장 빠른 응답"),
                ModelServiceTier(id = "turbo", label = "터보"),
            ),
        )
        val noTier = ChatModelOption(
            accountId = "acc-2",
            provider = "provider-b",
            model = "model-c",
            label = "Model C",
        )

        assertEquals(listOf("fast"), activeServiceTiers(fastOnly).map { it.id })
        assertEquals("보통", formatServiceTierLabelKo(null))
        assertEquals("보통", formatServiceTierLabelKo("standard"))
        assertEquals("빠름", formatServiceTierLabelKo("fast"))
        assertEquals("초고속", formatServiceTierLabelKo("ultrafast"))
        assertEquals("터보", formatServiceTierLabelKo("turbo", "터보"))

        val withFast = fastOnly.withServiceTier("fast")
        assertEquals("빠름", formatServiceTierSuffixKo(withFast))
        assertNull(formatServiceTierSuffixKo(fastOnly.withServiceTier(null)))
        assertNull(formatServiceTierSuffixKo(noTier.withServiceTier("fast")))

        val withUltra = multiTier.withServiceTier("ultrafast")
        assertEquals("초고속", formatServiceTierSuffixKo(withUltra))
        assertNull(resolveModelSelectionWithEffort(fastOnly, withUltra).serviceTier)
        assertEquals("fast", resolveModelSelectionWithEffort(multiTier, withFast).serviceTier)
        assertNull(resolveModelSelectionWithEffort(noTier, withFast).serviceTier)

        val staleTier = fastOnly.copy(serviceTier = "ultrafast")
        val reconciled = reconcileSelectedModelWithCatalog(staleTier, listOf(fastOnly))
        assertNotNull(reconciled)
        assertNull(reconciled?.serviceTier)
        assertTrue(reconciled?.clearServiceTier == true)

        val resetToStandard = withFast.withServiceTier(null)
        assertTrue(resetToStandard.clearServiceTier)
        val reselectedAfterReset = resolveModelSelectionWithEffort(fastOnly, resetToStandard)
        assertNull(reselectedAfterReset.serviceTier)
        assertTrue(reselectedAfterReset.clearServiceTier)
        val switchedModelAfterReset = resolveModelSelectionWithEffort(multiTier, resetToStandard)
        assertNull(switchedModelAfterReset.serviceTier)
        assertTrue(switchedModelAfterReset.clearServiceTier)
        assertFalse(resolveModelSelectionWithEffort(multiTier, withFast).clearServiceTier)

        assertEquals("빠름", formatEffectiveServiceTierSuffixKo(null, "fast"))
        assertEquals("초고속", formatEffectiveServiceTierSuffixKo(null, "ultrafast"))
        assertNull(formatEffectiveServiceTierSuffixKo(null, "standard"))
        assertNull(formatEffectiveServiceTierSuffixKo(null, null))
        assertNull(formatEffectiveServiceTierSuffixKo(resetToStandard, "fast"))
        assertEquals("빠름", formatEffectiveServiceTierSuffixKo(withFast, "ultrafast"))
    }

    @Test
    fun scopedModelLookupPreventsCrossProviderAndCrossAccountServiceTierBleed() {
        val providerAFast = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "shared-model",
            label = "Provider A Shared",
            serviceTiers = listOf(ModelServiceTier(id = "fast", label = "Fast")),
        )
        val providerASecondAccountNoTier = ChatModelOption(
            accountId = "acc-2",
            provider = "provider-a",
            model = "shared-model",
            label = "Provider A Shared Backup",
        )
        val providerBNoTier = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-b",
            model = "shared-model",
            label = "Provider B Shared",
        )
        val catalog = listOf(providerAFast, providerASecondAccountNoTier, providerBNoTier)

        assertEquals(
            providerBNoTier,
            resolveScopedModelOption(
                choices = catalog,
                targetModel = "shared-model",
                targetProvider = "provider-b",
                targetAccountId = "acc-1",
            ),
        )
        assertTrue(
            activeServiceTiers(
                resolveScopedModelOption(
                    choices = catalog,
                    targetModel = "shared-model",
                    targetProvider = "provider-b",
                    targetAccountId = "acc-1",
                ),
            ).isEmpty(),
        )
        assertEquals(
            providerASecondAccountNoTier,
            resolveScopedModelOption(
                choices = catalog,
                targetModel = "shared-model",
                targetProvider = "provider-a",
                targetAccountId = "acc-2",
            ),
        )
        assertNull(
            resolveScopedModelOption(
                choices = catalog,
                targetModel = "shared-model",
                targetProvider = "provider-a",
                targetAccountId = "missing-account",
            ),
        )
        assertNull(
            resolveScopedModelOption(
                choices = catalog,
                targetModel = "shared-model",
                targetProvider = "provider-a",
                targetAccountId = null,
            ),
        )
        assertNull(
            resolveScopedModelOption(
                choices = catalog,
                targetModel = "shared-model",
                targetProvider = null,
                targetAccountId = null,
            ),
        )
        assertEquals(
            providerBNoTier,
            resolveScopedModelOption(
                choices = listOf(providerAFast, providerBNoTier),
                targetModel = "shared-model",
                targetProvider = "provider-b",
            ),
        )
        assertNull(
            resolveScopedModelOption(
                choices = listOf(providerAFast, providerBNoTier),
                targetModel = "shared-model",
                targetProvider = "provider-c",
            ),
        )
        assertEquals(
            providerAFast,
            resolveScopedModelOption(
                choices = listOf(providerAFast, providerBNoTier),
                targetModel = "shared-model",
                targetProvider = "provider-a",
            ),
        )
        val reconciledMissing = reconcileSelectedModelWithCatalog(
            selected = providerBNoTier,
            catalog = listOf(providerAFast),
        )
        assertEquals(providerBNoTier, reconciledMissing)
        assertTrue(activeServiceTiers(reconciledMissing).isEmpty())
    }

    @Test
    fun customModelsAppendWithoutOverridingListedAndHiddenKeepsActiveSelection() {
        val listedA = ChatModelOption(
            accountId = "acc-1",
            provider = "codex",
            model = "gpt-5.4",
            label = "GPT-5.4",
            providerLabel = "Codex",
            efforts = listOf("low", "high"),
            defaultEffort = "high",
        )
        val listedB = ChatModelOption(
            accountId = "acc-1",
            provider = "codex",
            model = "gpt-5.4-mini",
            label = "GPT-5.4 Mini",
            providerLabel = "Codex",
            efforts = listOf("low"),
        )
        val withCustom = applyCustomModels(
            models = listOf(listedA, listedB),
            custom = mapOf(
                "Codex" to listOf(
                    CustomModelEntry(id = "gpt-5.4", label = "Should Not Override"),
                    CustomModelEntry(id = "gpt-custom", label = "My Custom"),
                    CustomModelEntry(id = "  "),
                ),
            ),
        )
        assertEquals(listOf("gpt-5.4", "gpt-5.4-mini", "gpt-custom"), withCustom.map { it.model })
        assertEquals("GPT-5.4", withCustom.first().label)
        assertEquals("My Custom", withCustom.last().label)
        assertEquals(listOf("low", "high"), withCustom.last().efforts)
        assertEquals("high", withCustom.last().defaultEffort)
        assertEquals("Codex", withCustom.last().providerLabel)

        val visibleWithoutSelection = filterHiddenModels(
            models = withCustom,
            hidden = mapOf("codex" to listOf("gpt-5.4-mini", "gpt-custom")),
        )
        assertEquals(listOf("gpt-5.4"), visibleWithoutSelection.map { it.model })

        val visibleWithSelection = filterHiddenModels(
            models = withCustom,
            hidden = mapOf("codex" to listOf("gpt-5.4-mini")),
            selected = listedB,
        )
        assertEquals(listOf("gpt-5.4", "gpt-5.4-mini", "gpt-custom"), visibleWithSelection.map { it.model })
    }
}
