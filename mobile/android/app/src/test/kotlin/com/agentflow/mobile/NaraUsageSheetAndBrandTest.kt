package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.nara.NaraPaceStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageAccountGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageLimitWindow
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageProviderCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageProviderGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageRange
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageTab
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.components.nara.computePaceStatus
import com.agentflow.mobile.core.designsystem.components.nara.computeTimeRemainingPercent
import com.agentflow.mobile.core.designsystem.components.nara.formatResetCountdownKo
import com.agentflow.mobile.core.designsystem.components.nara.formatStaleRefreshBanner
import com.agentflow.mobile.core.designsystem.components.nara.formatTokenCountKo
import com.agentflow.mobile.core.designsystem.components.nara.isLowRemaining
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UsageAccountBucket
import com.agentflow.mobile.core.model.UsageDailyAccountRow
import com.agentflow.mobile.core.model.UsageProviderEntry
import com.agentflow.mobile.core.model.UsageSeriesItem
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.UsageTokenTotals
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.UsageRepository
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.MobileMenuActions
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import com.agentflow.mobile.ui.components.NaraUsageSheet
import com.agentflow.mobile.ui.components.buildUsageProviderGroups
import com.agentflow.mobile.ui.components.computeAllCoolingDownSeconds
import com.agentflow.mobile.ui.components.computeUsageReportSection
import com.agentflow.mobile.ui.components.formatAccountLabelKo
import com.agentflow.mobile.ui.components.formatUnavailableReasonKo
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.viewmodel.UsageViewModel
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class NaraUsageSheetAndBrandTest {
    @get:Rule
    val compose = createComposeRule()

    private val baseToday: LocalDate = LocalDate.of(2025, 12, 6)
    private val baseNowMs: Long = baseToday.atTime(12, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()

    private fun testHost(id: String = "mac-main", name: String = "집 Mac") = HostProfile(
        id = id,
        displayName = name,
        baseUrl = "https://$id.tail.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun multiAccountSnapshot(
        limitsFailed: Boolean = false,
        staleWindow: Boolean = false,
    ) = UsageSnapshot(
        rangeLabel = "12월 1일 – 12월 7일 · Asia/Seoul",
        timezone = "Asia/Seoul",
        totalCostUsd = 12.5,
        perDayUsd = 1.79,
        estimatedCostUsd = 12.5,
        billingLabel = "구독 로그인",
        isApiEquivalent = true,
        dailyCostUsd = listOf(1.0, 2.0, 1.5, 3.0, 2.0, 1.0, 2.0),
        dailyLabels = listOf("12/1", "12/2", "12/3", "12/4", "12/5", "12/6", "12/7"),
        warnRemainingPercent = 20,
        limitsFailed = limitsFailed,
        allDays = (5L downTo 0L).map { baseToday.minusDays(it).toString() },
        tokenTotals = UsageTokenTotals(
            inputTokens = 12_000L,
            outputTokens = 3_500L,
            cacheReadTokens = 40_000L,
            totalTokens = 55_500L,
            costUsd = 12.5,
            turns = 10,
            unpricedTurns = 1,
        ),
        providerSeries = listOf(
            UsageSeriesItem(
                key = "claude",
                label = "Claude",
                provider = "claude",
                costUsd = 12.5,
                tokens = 45_000L,
                turns = 8,
                dailyCostUsd = listOf(1.0, 2.0, 1.5, 3.0, 2.0, 3.0),
                dailyTokens = listOf(5_000L, 6_000L, 7_000L, 8_000L, 6_000L, 13_000L),
            ),
            UsageSeriesItem(
                key = "codex",
                label = "Codex",
                provider = "codex",
                costUsd = 0.0,
                costStatus = "unknown",
                unpricedTurns = 2,
                tokens = 10_500L,
                turns = 2,
                dailyCostUsd = listOf(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                dailyTokens = listOf(1_500L, 1_500L, 1_500L, 1_500L, 1_500L, 3_000L),
            ),
        ),
        modelSeries = listOf(
            UsageSeriesItem(
                key = "opus-5",
                label = "Opus 5",
                provider = "claude",
                costUsd = 12.5,
                tokens = 45_000L,
                turns = 8,
                dailyCostUsd = listOf(1.0, 2.0, 1.5, 3.0, 2.0, 3.0),
                dailyTokens = listOf(5_000L, 6_000L, 7_000L, 8_000L, 6_000L, 13_000L),
            ),
            UsageSeriesItem(
                key = "gpt-x",
                label = "GPT X",
                provider = "codex",
                costUsd = 0.0,
                costStatus = "unknown",
                unpricedTurns = 2,
                tokens = 10_500L,
                turns = 2,
            ),
        ),
        providerEntries = listOf(
            UsageProviderEntry(provider = "claude", displayName = "Claude", accountId = "acc-1", accountLabel = "내 계정", state = "available"),
            UsageProviderEntry(provider = "claude", displayName = "Claude", accountId = "acc-2", accountLabel = "사무실 계정", state = "available"),
            UsageProviderEntry(provider = "codex", displayName = "Codex", accountId = "cx-1", accountLabel = "예비 계정", state = "billing_inactive"),
            UsageProviderEntry(provider = "antigravity", displayName = "Antigravity", accountId = "ag-1", unavailableReason = "manual_only"),
        ),
        windows = listOf(
            LimitWindowRow(
                label = "내 계정 · 5시간 세션",
                rawLabel = "5시간 세션",
                provider = "claude",
                accountId = "acc-1",
                accountLabel = "내 계정",
                usedPercent = 29,
                level = LimitLevel.OK,
                resetsAtEpochMs = baseNowMs + 150L * 60_000L,
                windowMinutes = 300,
                stale = false,
                key = "claude:acc-1:5h",
                measuredAtEpochMs = baseNowMs - 120_000L,
            ),
            LimitWindowRow(
                label = "내 계정 · 라벨만 있음",
                rawLabel = "5시간 라벨",
                provider = "claude",
                accountId = "acc-1",
                accountLabel = "내 계정",
                usedPercent = 40,
                level = LimitLevel.OK,
                resetsAtEpochMs = baseNowMs + 120L * 60_000L,
                windowMinutes = null,
                stale = false,
                key = "claude:acc-1:no-dur",
            ),
            LimitWindowRow(
                label = "사무실 계정 · 이번 주",
                rawLabel = "이번 주",
                provider = "claude",
                accountId = "acc-2",
                accountLabel = "사무실 계정",
                usedPercent = 88,
                level = LimitLevel.WARNING,
                resetsAtEpochMs = baseNowMs + 120L * 60_000L,
                windowMinutes = 10_080,
                stale = staleWindow,
                key = "claude:acc-2:wk",
            ),
        ),
        budgets = emptyList(),
    )

    @Test
    fun paceMathRespectsFivePercentBoundaryAndHidesWhenInputsMissing() {
        assertNull(computeTimeRemainingPercent(baseNowMs, null, 300))
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs, 300))
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs - 1_000L, 300))
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs + 3_600_000L, null))
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs + 3_600_000L, 0))
        assertNull(formatResetCountdownKo(baseNowMs, null))
        assertNull(formatResetCountdownKo(baseNowMs, baseNowMs))
        assertNull(formatResetCountdownKo(baseNowMs, baseNowMs - 60_000L))

        val halfTime = computeTimeRemainingPercent(baseNowMs, baseNowMs + 150L * 60_000L, 300)
        assertEquals(50.0f, halfTime)

        assertEquals(NaraPaceStatus.COMFORTABLE, computePaceStatus(56, 50.0f))
        assertEquals(NaraPaceStatus.ON_TRACK, computePaceStatus(55, 50.0f))
        assertEquals(NaraPaceStatus.ON_TRACK, computePaceStatus(50, 50.0f))
        assertEquals(NaraPaceStatus.ON_TRACK, computePaceStatus(45, 50.0f))
        assertEquals(NaraPaceStatus.FAST_BURN, computePaceStatus(44, 50.0f))

        assertNull(computePaceStatus(null, 50.0f))
        assertNull(computePaceStatus(50, null))
        assertFalse(isLowRemaining(0, 20))
        assertTrue(isLowRemaining(1, 20))
        assertTrue(isLowRemaining(20, 20))
        assertFalse(isLowRemaining(21, 20))
        assertEquals("5.6만", formatTokenCountKo(55_500L))
        assertEquals("9,999", formatTokenCountKo(9_999L))
        assertNull(formatStaleRefreshBanner(emptyList()))
        assertEquals(
            "집 Mac, 회사 Mac 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.",
            formatStaleRefreshBanner(listOf("집 Mac", "회사 Mac", "집 Mac")),
        )
    }

    @Test
    fun groupingSupportsZeroOneAndMultiAccountsAndNeverGuessesDurationFromLabel() {
        val snapshot = multiAccountSnapshot(staleWindow = true).copy(
            providerEntries = multiAccountSnapshot(staleWindow = true).providerEntries + listOf(
                UsageProviderEntry(provider = "gemini", displayName = "Gemini", accountId = "default:gemini", state = "unknown"),
                UsageProviderEntry(provider = "qwen", displayName = "Qwen", accountId = "host:mac", state = "auth_failed", unavailableReason = "auth_failed"),
            ),
        )
        val result = buildUsageProviderGroups(
            snapshot = snapshot,
            hostLabel = "집 Mac",
            nowEpochMs = baseNowMs,
            selectedProviderId = null,
        )
        val claude = result.groups.first { it.providerId == "claude" }
        assertEquals(2, claude.accounts.size)
        assertEquals("내 계정", claude.accounts[0].accountLabel)
        assertEquals("사무실 계정", claude.accounts[1].accountLabel)
        assertEquals(12, claude.accounts[1].lowestWindow()?.remainingPercent)
        assertTrue(claude.accounts[1].isLow(20))
        assertNull(claude.accounts[0].windows[1].windowMinutes)

        val codex = result.groups.first { it.providerId == "codex" }
        assertEquals(1, codex.accounts.size)
        assertTrue(codex.accounts[0].billingInactive)

        val antigravity = result.groups.first { it.providerId == "antigravity" }
        assertEquals(1, antigravity.accounts.size)
        assertTrue(antigravity.accounts[0].windows.isEmpty())
        assertTrue(antigravity.accounts[0].unavailableReason!!.contains("자동 조회를 지원하지 않아요"))

        val gemini = result.groups.first { it.providerId == "gemini" }
        assertEquals(1, gemini.accounts.size)
        assertEquals("내 계정", gemini.accounts[0].accountLabel)

        val qwen = result.groups.first { it.providerId == "qwen" }
        assertEquals("내 계정", qwen.accounts[0].accountLabel)
        assertTrue(qwen.accounts[0].unavailableReason!!.contains("로그인"))
        assertNull(qwen.unavailableReason)
        assertNull(claude.unavailableReason)

        assertEquals("내 계정", formatAccountLabelKo("default", null))
        assertEquals("내 계정", formatAccountLabelKo("default:claude", "default:claude"))
        assertEquals("내 계정", formatAccountLabelKo("host:mac-1", null))
        assertTrue(formatUnavailableReasonKo("identity_unverified").contains("신원"))
        assertTrue(formatUnavailableReasonKo("rate_limited").contains("제한"))
        assertTrue(formatUnavailableReasonKo("fetch_failed").contains("가져오지"))

        assertEquals(listOf("집 Mac"), result.staleNames)
        assertTrue(result.hasAnyPaceTick)
    }

    @Test
    fun providerCardExpandsFirstUsableAccountAndShowsUnknownStatusOnCollapsedRow() {
        val group = NaraUsageProviderGroup(
            providerId = "claude",
            displayName = "Claude",
            accounts = listOf(
                NaraUsageAccountGroup(accountId = "old", accountLabel = "만료 계정", billingInactive = true),
                NaraUsageAccountGroup(
                    accountId = "main",
                    accountLabel = "주력 계정",
                    windows = listOf(
                        NaraUsageLimitWindow(
                            id = "w1",
                            label = "5시간 세션",
                            remainingPercent = 65,
                            resetsAtEpochMs = baseNowMs + 60_000L * 60,
                            windowMinutes = 300,
                        ),
                    ),
                ),
                NaraUsageAccountGroup(
                    accountId = "unknown-acc",
                    accountLabel = "미확인 계정",
                    windows = listOf(
                        NaraUsageLimitWindow(
                            id = "w2",
                            label = "주간",
                            remainingPercent = null,
                            resetsAtEpochMs = null,
                            windowMinutes = null,
                            isReached = false,
                        ),
                    ),
                ),
                NaraUsageAccountGroup(
                    accountId = "auth-acc",
                    accountLabel = "인증 필요 계정",
                    unavailableReason = "로그인 상태를 확인하지 못했어요.",
                ),
            ),
        )
        var expanded by mutableStateOf(emptySet<String>())
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                NaraUsageProviderCard(
                    group = group,
                    nowEpochMs = baseNowMs,
                    warnRemainingPercent = 20,
                    expandedAccountKeys = expanded,
                    onToggleAccount = { key ->
                        expanded = if (key in expanded) expanded - key else expanded + key
                    },
                )
            }
        }
        compose.onNodeWithText("결제 중단").assertIsDisplayed()
        compose.onNodeWithText("5시간 세션").assertIsDisplayed()
        compose.onNodeWithText("65% 남음").assertIsDisplayed()
        compose.onAllNodesWithText("아직 몰라요").assertCountEquals(2)
        compose.onNodeWithTag("nara-usage-accordion-claude:auth-acc:3").performClick()
        compose.onNodeWithText("로그인 상태를 확인하지 못했어요.").assertIsDisplayed()
    }

    @Test
    fun reportUsesDailyResolvedCostKeepsUnmappedModelsAndSlicesLocalCalendar() {
        val kst = ZoneId.of("Asia/Seoul")
        val kstEarlyMorningMs = Instant.parse("2025-12-07T15:30:00Z").toEpochMilli()
        val snapshot = UsageSnapshot(
            rangeLabel = "전체 범위",
            timezone = "Asia/Seoul",
            totalCostUsd = 99.0,
            perDayUsd = 10.0,
            estimatedCostUsd = 99.0,
            billingLabel = "구독 로그인",
            isApiEquivalent = true,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
            allDays = listOf("2025-11-30", "2025-12-01", "2025-12-07", "2025-12-08"),
            tokenTotals = UsageTokenTotals(
                inputTokens = 100L,
                outputTokens = 50L,
                cacheReadTokens = 25L,
                totalTokens = 999_000L,
            ),
            dailyTotals = mapOf(
                "2025-12-07" to UsageTokenTotals(inputTokens = 40L, outputTokens = 10L, cacheReadTokens = 5L, totalTokens = 55L),
                "2025-12-08" to UsageTokenTotals(inputTokens = 80L, outputTokens = 20L, cacheReadTokens = 15L, totalTokens = 115L),
            ),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "codex",
                    label = "Codex",
                    provider = "codex",
                    costUsd = 5.0,
                    resolvedCostUsd = 5.0,
                    costStatus = "known",
                    tokens = 1_000L,
                    turns = 4,
                    dailyCostUsd = listOf(5.0, 0.0, 0.0, 0.0),
                    dailyResolvedCostUsd = listOf(5.0, null, null, null),
                    dailyTokens = listOf(500L, 100L, 200L, 300L),
                ),
            ),
            modelSeries = listOf(
                UsageSeriesItem(
                    key = "orphan-model",
                    label = "Orphan Model",
                    provider = "",
                    costUsd = 0.0,
                    tokens = 400L,
                    turns = 2,
                    dailyCostUsd = listOf(0.0, 0.0, 0.0, 0.0),
                    dailyResolvedCostUsd = listOf(null, null, null, null),
                    dailyTokens = listOf(0L, 0L, 100L, 300L),
                ),
            ),
        )

        val todayCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = kstEarlyMorningMs,
            zoneId = kst,
        )
        assertTrue(todayCost.allUnpriced)
        assertEquals("가격을 몰라요", todayCost.totalValueText)
        assertNull(todayCost.providerCards.first().shareRatio)
        assertTrue(todayCost.dailyPoints.isEmpty())
        assertEquals("기타 모델", todayCost.unmappedModelCard?.displayName)
        assertEquals("가격 모름", todayCost.unmappedModelCard?.rows?.first()?.valueText)

        val todayTokens = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.TOKENS,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = kstEarlyMorningMs,
            zoneId = kst,
        )
        assertEquals("80", todayTokens.tokenInputText)
        assertEquals("20", todayTokens.tokenOutputText)
        assertEquals("15", todayTokens.tokenCacheText)
        assertEquals("어제 200", todayTokens.comparisonText)

        val monthCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.MONTH,
            selectedProviderId = null,
            nowEpochMs = kstEarlyMorningMs,
            zoneId = kst,
        )
        assertTrue(monthCost.allUnpriced)
        assertNull(monthCost.comparisonText)

        val emptyFilterCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "missing-ai",
            nowEpochMs = kstEarlyMorningMs,
            zoneId = kst,
        )
        assertEquals("$0.00", emptyFilterCost.totalValueText)
        assertTrue(emptyFilterCost.providerCards.isEmpty())

        val emptyFilterTokens = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.TOKENS,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "missing-ai",
            nowEpochMs = kstEarlyMorningMs,
            zoneId = kst,
        )
        assertEquals("0", emptyFilterTokens.totalValueText)
    }

    @Test
    fun cooldownWaitAppliesOnlyWhenAllVisibleAccountsAreCoolingDown() {
        val cooling = NaraUsageProviderGroup(
            providerId = "claude",
            displayName = "Claude",
            accounts = listOf(
                NaraUsageAccountGroup(
                    accountId = "a1",
                    accountLabel = "계정 1",
                    nextFetchAllowedAtEpochMs = baseNowMs + 25_000L,
                    manualRefreshAllowed = false,
                ),
            ),
        )
        val ready = NaraUsageProviderGroup(
            providerId = "codex",
            displayName = "Codex",
            accounts = listOf(
                NaraUsageAccountGroup(
                    accountId = "a2",
                    accountLabel = "계정 2",
                    nextFetchAllowedAtEpochMs = baseNowMs + 25_000L,
                    manualRefreshAllowed = true,
                ),
            ),
        )
        assertEquals(25L, computeAllCoolingDownSeconds(listOf(cooling), baseNowMs))
        assertNull(computeAllCoolingDownSeconds(listOf(cooling, ready), baseNowMs))
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun usageViewModelCancelsInFlightLoadOnHostChangeAndPreservesLimitsOnPartialFailure() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val firstResponse = CompletableDeferred<Result<UsageSnapshot>>()
            var callCount = 0
            val initialSnapshot = multiAccountSnapshot(limitsFailed = false)
            val repo = object : UsageRepository {
                override suspend fun sessionUsage(host: HostProfile, id: String): Result<ComposerUsage> =
                    Result.success(ComposerUsage(used = null, remaining = null, capacity = null, percent = null))
                override suspend fun completionCheckUsage(host: HostProfile, id: String): Result<CompletionCheckUsage?> =
                    Result.success(null)
                override suspend fun composerDirectoryItems(
                    host: HostProfile,
                    target: ComposerDirectoryTarget,
                    skills: Boolean,
                    provider: String?,
                    providerDirectory: ProviderDirectory,
                ): Result<List<ComposerDirectoryItem>> = Result.success(emptyList())
                override fun subscriptionLimits(host: HostProfile): Flow<Loadable<List<SubscriptionLimit>?>> = emptyFlow()
                override suspend fun load(): Result<UsageSnapshot> {
                    callCount += 1
                    return when (callCount) {
                        1 -> firstResponse.await()
                        2 -> Result.success(initialSnapshot)
                        else -> Result.success(
                            initialSnapshot.copy(
                                windows = emptyList(),
                                providerEntries = emptyList(),
                                warnRemainingPercent = 5,
                                limitsFailed = true,
                            ),
                        )
                    }
                }
            }

            val vm = UsageViewModel(repo)
            vm.load()
            runCurrent()
            assertEquals(1, callCount)
            vm.resetForHostChange()
            firstResponse.complete(Result.success(initialSnapshot.copy(rangeLabel = "stale-host-a")))
            advanceUntilIdle()
            assertEquals(Loadable.Idle, vm.state.value)

            vm.load()
            advanceUntilIdle()
            val afterInitial = (vm.state.value as Loadable.Loaded).value
            assertEquals(initialSnapshot.windows.size, afterInitial.windows.size)

            vm.load()
            advanceUntilIdle()
            val afterPartialFailure = (vm.state.value as Loadable.Loaded).value
            assertTrue(afterPartialFailure.limitsFailed)
            assertEquals(initialSnapshot.windows.size, afterPartialFailure.windows.size)
            assertEquals(initialSnapshot.providerEntries.size, afterPartialFailure.providerEntries.size)
            assertEquals(initialSnapshot.warnRemainingPercent, afterPartialFailure.warnRemainingPercent)
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun worstWindowPicksLowestRemainingAndPerAccountReasonDoesNotBleed() {
        val mixedAccount = NaraUsageAccountGroup(
            accountId = "mix",
            accountLabel = "혼합 계정",
            windows = listOf(
                NaraUsageLimitWindow(
                    id = "w-limited",
                    label = "5시간 세션",
                    remainingPercent = 40,
                    resetsAtEpochMs = null,
                    windowMinutes = null,
                    isReached = true,
                ),
                NaraUsageLimitWindow(
                    id = "w-low",
                    label = "주간",
                    remainingPercent = 5,
                    resetsAtEpochMs = null,
                    windowMinutes = null,
                    isReached = false,
                ),
            ),
        )
        assertEquals(5, mixedAccount.worstWindow()?.remainingPercent)

        val snapshot = UsageSnapshot(
            rangeLabel = "전체",
            timezone = "Asia/Seoul",
            totalCostUsd = 0.0,
            perDayUsd = 0.0,
            estimatedCostUsd = 0.0,
            billingLabel = "구독 로그인",
            isApiEquivalent = false,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            budgets = emptyList(),
            providerEntries = listOf(
                UsageProviderEntry(
                    provider = "claude",
                    displayName = "Claude",
                    accountId = "auth-bad",
                    accountLabel = "만료된 로그인",
                    state = "auth_failed",
                    unavailableReason = "auth_failed",
                ),
                UsageProviderEntry(
                    provider = "claude",
                    displayName = "Claude",
                    accountId = "working",
                    accountLabel = "정상 계정",
                    state = "available",
                ),
                UsageProviderEntry(
                    provider = "claude",
                    displayName = "Claude",
                    accountId = "empty-other",
                    accountLabel = "다른 계정",
                    state = "available",
                ),
            ),
            windows = listOf(
                LimitWindowRow(
                    label = "5시간 세션",
                    usedPercent = 70,
                    level = LimitLevel.OK,
                    resetsAtEpochMs = null,
                    stale = true,
                    key = "claude:auth-bad:5h",
                    provider = "claude",
                    accountId = "auth-bad",
                    accountLabel = "만료된 로그인",
                ),
                LimitWindowRow(
                    label = "주간 세션",
                    usedPercent = 20,
                    level = LimitLevel.OK,
                    resetsAtEpochMs = null,
                    stale = false,
                    key = "claude:working:wk",
                    provider = "claude",
                    accountId = "working",
                    accountLabel = "정상 계정",
                ),
            ),
        )
        val built = buildUsageProviderGroups(
            snapshot = snapshot,
            hostLabel = "집 Mac",
            nowEpochMs = baseNowMs,
            selectedProviderId = null,
        )
        val claude = built.groups.single()
        assertNull(claude.unavailableReason)
        assertEquals("로그인 상태를 확인하지 못했어요.", claude.accounts[0].unavailableReason)
        assertNull(claude.accounts[1].unavailableReason)
        assertNull(claude.accounts[2].unavailableReason)

        var expanded by mutableStateOf(emptySet<String>())
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraUsageProviderCard(
                    group = claude,
                    nowEpochMs = baseNowMs,
                    warnRemainingPercent = 20,
                    expandedAccountKeys = expanded,
                    onToggleAccount = { key ->
                        expanded = if (key in expanded) expanded - key else expanded + key
                    },
                )
            }
        }
        compose.onNodeWithText("주간 세션").assertIsDisplayed()
        compose.onNodeWithText("80% 남음").assertIsDisplayed()
        compose.onNodeWithTag("nara-usage-accordion-claude:auth-bad:0").performClick()
        compose.onNodeWithText("로그인 상태를 확인하지 못했어요.").assertIsDisplayed()
        compose.onNodeWithText("5시간 세션").assertIsDisplayed()
        compose.onNodeWithTag("nara-usage-accordion-claude:empty-other:2").performClick()
        compose.onNodeWithText("아직 잰 한도가 없어요.").assertIsDisplayed()
    }

    @Test
    fun mixedPricedAndUnpricedDayKeepsKnownCostAndChartBar() {
        val kst = ZoneId.of("Asia/Seoul")
        val dayMs = Instant.parse("2025-12-08T03:00:00Z").toEpochMilli()
        val snapshot = UsageSnapshot(
            rangeLabel = "이번 주",
            timezone = "Asia/Seoul",
            totalCostUsd = 12.34,
            perDayUsd = 12.34,
            estimatedCostUsd = 12.34,
            billingLabel = "구독 로그인",
            isApiEquivalent = true,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
            allDays = listOf("2025-12-07", "2025-12-08"),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "claude",
                    label = "Claude",
                    provider = "claude",
                    costUsd = 12.34,
                    resolvedCostUsd = null,
                    costStatus = "partial",
                    turns = 2,
                    unpricedTurns = 1,
                    tokens = 5_000L,
                    dailyCostUsd = listOf(0.0, 12.34),
                    dailyResolvedCostUsd = listOf(null, null),
                    dailyTokens = listOf(0L, 5_000L),
                ),
            ),
        )

        val todayCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = dayMs,
            zoneId = kst,
        )
        assertFalse(todayCost.allUnpriced)
        assertTrue(todayCost.hasPartialUnpriced)
        assertEquals("$12.34", todayCost.totalValueText)
        assertEquals("$12.34", todayCost.providerCards.single().headlineText)

        val weekCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = null,
            nowEpochMs = dayMs,
            zoneId = kst,
        )
        assertFalse(weekCost.allUnpriced)
        assertTrue(weekCost.hasPartialUnpriced)
        assertEquals("$12.34", weekCost.totalValueText)
        assertEquals(12.34, weekCost.dailyPoints.single().value, 0.001)
    }

    @Test
    fun emptySliceAfterMidnightReturnsZeroInsteadOfFullSeriesTotal() {
        val kst = ZoneId.of("Asia/Seoul")
        val nextDayAfterLastMs = Instant.parse("2025-12-08T15:30:00Z").toEpochMilli()
        val snapshot = UsageSnapshot(
            rangeLabel = "62일",
            timezone = "Asia/Seoul",
            totalCostUsd = 321.45,
            perDayUsd = 5.18,
            estimatedCostUsd = 321.45,
            billingLabel = "구독 로그인",
            isApiEquivalent = true,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
            allDays = listOf("2025-12-07", "2025-12-08"),
            tokenTotals = UsageTokenTotals(totalTokens = 987_654L),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "claude",
                    label = "Claude",
                    provider = "claude",
                    costUsd = 321.45,
                    resolvedCostUsd = 321.45,
                    costStatus = "known",
                    turns = 200,
                    tokens = 987_654L,
                    dailyCostUsd = listOf(200.0, 121.45),
                    dailyResolvedCostUsd = listOf(200.0, 121.45),
                    dailyTokens = listOf(600_000L, 387_654L),
                ),
                UsageSeriesItem(
                    key = "legacy",
                    label = "Legacy",
                    provider = "legacy",
                    costUsd = 50.0,
                    tokens = 10_000L,
                    turns = 5,
                ),
            ),
        )

        val todayCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = nextDayAfterLastMs,
            zoneId = kst,
        )
        assertFalse(todayCost.allUnpriced)
        assertEquals("$0.00", todayCost.totalValueText)
        assertTrue(todayCost.providerCards.isEmpty())
        assertTrue(todayCost.dailyPoints.isEmpty())
        assertEquals("어제 $121.45", todayCost.comparisonText)

        val todayTokens = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.TOKENS,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = nextDayAfterLastMs,
            zoneId = kst,
        )
        assertEquals("0", todayTokens.totalValueText)
        assertTrue(todayTokens.providerCards.isEmpty())
    }

    @Test
    fun cooldownDoesNotDisableRefreshOnCostOrTokensAndFirstLoadLimitsFailureAvoidsStaleClaim() {
        val controller = NaraSheetController()
        val snapshot = UsageSnapshot(
            rangeLabel = "이번 주",
            timezone = "Asia/Seoul",
            totalCostUsd = 0.0,
            perDayUsd = 0.0,
            estimatedCostUsd = 0.0,
            billingLabel = "구독 로그인",
            isApiEquivalent = false,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
            limitsFailed = true,
            providerEntries = listOf(
                UsageProviderEntry(
                    provider = "claude",
                    displayName = "Claude",
                    accountId = "a1",
                    accountLabel = "내 계정",
                    nextFetchAllowedAtEpochMs = baseNowMs + 30_000L,
                    manualRefreshAllowed = false,
                ),
            ),
        )
        val built = buildUsageProviderGroups(
            snapshot = snapshot,
            hostLabel = "집 Mac",
            nowEpochMs = baseNowMs,
            selectedProviderId = null,
        )
        assertTrue(built.staleNames.isEmpty())

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    NaraUsageSheet(
                        state = Loadable.Loaded(snapshot),
                        activeHost = testHost(),
                        providers = ProviderDirectory(),
                        nowEpochMs = baseNowMs,
                        isRefreshing = false,
                        isOffline = false,
                        onRefresh = {},
                        onOpenSettings = {},
                        onDismiss = {},
                    )
                }
            }
        }
        val verticalScroll = hasAnyAncestor(hasTestTag("nara-usage-sheet")) and
            SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange)
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-stale-banner"))
        compose.onNodeWithText("집 Mac 한도를 불러오지 못했어요.").assertIsDisplayed()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-refresh-row"))
        compose.onNodeWithTag("nara-usage-refresh-row").assertIsNotEnabled()

        compose.onNodeWithTag("nara-usage-tab-비용").performClick()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-refresh-row"))
        compose.onNodeWithTag("nara-usage-refresh-row").assertIsEnabled()

        compose.onNodeWithTag("nara-usage-tab-토큰").performClick()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-refresh-row"))
        compose.onNodeWithTag("nara-usage-refresh-row").assertIsEnabled()
    }

    @Test
    fun usageSheetExpandsSecondaryAccountShowsStaleBannerAndHidesPaceWithoutWindowMinutes() {
        val controller = NaraSheetController()
        var isOffline by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    NaraUsageSheet(
                        state = Loadable.Loaded(multiAccountSnapshot(staleWindow = true)),
                        activeHost = testHost(),
                        providers = ProviderDirectory(
                            persistentListOf(
                                ProviderEntry(ProviderId("claude"), "Claude", usesLogin = true),
                                ProviderEntry(ProviderId("codex"), "Codex", usesLogin = true),
                            ),
                        ),
                        nowEpochMs = baseNowMs,
                        isRefreshing = false,
                        isOffline = isOffline,
                        onRefresh = {},
                        onOpenSettings = {},
                        onDismiss = {},
                    )
                }
            }
        }

        compose.onNodeWithTag("nara-usage-sheet").assertIsDisplayed()
        compose.onNodeWithText("5시간 세션").assertIsDisplayed()
        compose.onNodeWithText("71% 남음").assertIsDisplayed()
        compose.onNodeWithText("여유 있음").assertIsDisplayed()
        compose.onAllNodesWithText("적정 속도").assertCountEquals(0)
        compose.onNodeWithText("곧 차요").assertIsDisplayed()
        compose.onNodeWithText("12% 남음").assertIsDisplayed()
        compose.onNodeWithText("결제 중단").assertIsDisplayed()

        compose.onNodeWithTag("nara-usage-accordion-claude:acc-2:1").performClick()
        compose.onNode(hasAnyAncestor(hasTestTag("nara-usage-sheet")) and hasScrollAction())
            .performScrollToNode(hasText("이번 주"))
        compose.onNodeWithText("이번 주").assertIsDisplayed()

        compose.onNode(hasAnyAncestor(hasTestTag("nara-usage-sheet")) and hasScrollAction())
            .performScrollToNode(hasTestTag("nara-usage-stale-banner"))
        compose.onNodeWithTag("nara-usage-stale-banner").assertIsDisplayed()

        compose.runOnIdle { isOffline = true }
        compose.waitForIdle()
        compose.onAllNodesWithTag("nara-usage-stale-banner").assertCountEquals(0)
    }

    @Test
    fun usageSheetFiltersAndCostTokenTabsReuseServerData() {
        val controller = NaraSheetController()
        val snapshot = multiAccountSnapshot()
        val unpricedCost = computeUsageReportSection(
            snapshot = snapshot,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "codex",
            nowEpochMs = baseNowMs,
        )
        assertTrue(unpricedCost.allUnpriced)
        assertEquals("가격을 몰라요", unpricedCost.totalValueText)
        assertTrue(unpricedCost.dailyPoints.isEmpty())

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProvideNaraSheetHost(controller = controller) {
                    NaraUsageSheet(
                        state = Loadable.Loaded(snapshot),
                        activeHost = testHost(),
                        providers = ProviderDirectory(),
                        nowEpochMs = baseNowMs,
                        isRefreshing = false,
                        isOffline = false,
                        refreshError = "새로고침에 실패했어요.",
                        onRefresh = {},
                        onOpenSettings = {},
                        onDismiss = {},
                    )
                }
            }
        }

        val verticalScroll = hasAnyAncestor(hasTestTag("nara-usage-sheet")) and
            SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange)
        compose.onAllNodesWithTag("nara-usage-filter-dot", useUnmergedTree = true).assertCountEquals(0)
        compose.onNodeWithTag("nara-usage-filter-toggle").performClick()
        compose.onAllNodesWithTag("nara-usage-host-mini").assertCountEquals(0)
        compose.onNodeWithTag("nara-usage-ai-codex").performClick()
        compose.onNodeWithTag("nara-usage-filter-dot", useUnmergedTree = true).assertIsDisplayed()
        compose.onAllNodesWithTag("nara-usage-provider-card-claude").assertCountEquals(0)
        compose.onNodeWithTag("nara-usage-provider-card-codex").assertIsDisplayed()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-stale-banner"))
        compose.onNodeWithTag("nara-usage-stale-banner").assertIsDisplayed()
        compose.onNodeWithText("사용량을 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요. (새로고침에 실패했어요.)").assertIsDisplayed()

        compose.onNodeWithTag("nara-usage-tab-비용").performClick()
        compose.onAllNodesWithText("$0.00").assertCountEquals(0)
        compose.onAllNodesWithText("가격을 몰라요").onFirst().assertIsDisplayed()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-stale-banner"))
        compose.onNodeWithTag("nara-usage-stale-banner").assertIsDisplayed()

        compose.onNodeWithTag("nara-usage-tab-토큰").performClick()
        compose.onAllNodesWithText("1.1만").onFirst().assertIsDisplayed()
        compose.onNode(verticalScroll).performScrollToNode(hasTestTag("nara-usage-stale-banner"))
        compose.onNodeWithTag("nara-usage-stale-banner").assertIsDisplayed()
    }

    @Test
    fun drawerUsageRowOpensUsageActionNextToSettings() {
        var openedUsage = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked = false) {
                    CompositionLocalProvider(
                        LocalMobileMenu provides MobileMenuActions(
                            host = testHost(),
                            onUsage = { openedUsage += 1 },
                            onScope = {},
                            onBots = {},
                            onSchedule = {},
                            onOperations = {},
                            onProjectTool = {},
                            onSettingsTool = {},
                            readLimits = { emptyFlow() },
                        ),
                    ) {
                        MobileMenuDrawer(
                            onDismiss = {},
                            onSettings = {},
                            title = {},
                            content = {},
                        )
                    }
                }
            }
        }
        compose.onNodeWithTag("drawer-usage-row").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(1, openedUsage) }
    }

    @Test
    fun brandLogoRendersColorMarkAndLightMklRingEvenWhenTileFlagIsFalse() {
        var darkMode by mutableStateOf(false)
        var withTile by mutableStateOf(false)
        var captured: View? = null
        compose.setContent {
            captured = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                Box(Modifier.size(64.dp).background(AgentFlowTokens.colors.bg)) {
                    BrandLogo(size = 64.dp, withTileBackground = withTile)
                }
            }
        }
        val lightBitmap = captureView(requireNotNull(captured))
        val lightColorPixels = countColoredPixels(lightBitmap)
        val lightEdgeDarkness = sampleTopEdgeLuma(lightBitmap)
        assertTrue("light BrandLogo must render pastel color pixels, got $lightColorPixels", lightColorPixels >= 100)

        compose.runOnIdle {
            darkMode = true
            withTile = true
        }
        compose.waitForIdle()
        val darkBitmap = captureView(requireNotNull(captured))
        val darkColorPixels = countColoredPixels(darkBitmap)
        assertTrue("dark BrandLogo must render pastel color pixels, got $darkColorPixels", darkColorPixels >= 100)
        assertTrue("light edge must show mkl inner ring contrast against white bg", lightEdgeDarkness < 252.0)

        lightBitmap.recycle()
        darkBitmap.recycle()
    }

    @Test
    fun usageSheetSeparatesUnpairedAuthExpiredAndOfflineStatesWithoutDuplicateError() {
        var host by mutableStateOf<HostProfile?>(null)
        var authExpired by mutableStateOf(false)
        var isOffline by mutableStateOf(false)
        var pairingClicks = 0
        var refreshClicks = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                NaraUsageSheet(
                    state = Loadable.Failed("네트워크 오류"),
                    activeHost = host,
                    providers = ProviderDirectory(),
                    nowEpochMs = 1_765_000_000_000L,
                    isRefreshing = false,
                    isOffline = isOffline,
                    authExpired = authExpired,
                    onOpenPairing = { pairingClicks += 1 },
                    onRefresh = { refreshClicks += 1 },
                    onOpenSettings = {},
                    onDismiss = {},
                    asFullScreen = true,
                )
            }
        }
        compose.onNodeWithText("연결된 Nara가 없어요").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(0)
        compose.onAllNodesWithText("사용량을 불러오지 못했어요").assertCountEquals(0)
        compose.onNodeWithText("기기 연결").performClick()
        compose.onNodeWithTag("nara-usage-refresh-row").assertIsNotEnabled()
        compose.runOnIdle {
            assertEquals(1, pairingClicks)
            host = testHost()
            authExpired = true
        }
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(1)
        compose.onAllNodesWithText("연결된 Nara가 없어요").assertCountEquals(0)
        compose.onAllNodesWithText("사용량을 불러오지 못했어요").assertCountEquals(0)
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.runOnIdle {
            assertEquals(2, pairingClicks)
            authExpired = false
            isOffline = true
        }
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(0)
        compose.onAllNodesWithText("사용량을 불러오지 못했어요").assertCountEquals(0)
        compose.onNodeWithText("다시 시도").performClick()
        compose.onNodeWithTag("nara-usage-refresh-row").assertIsNotEnabled()
        compose.runOnIdle { assertEquals(1, refreshClicks) }
    }

    @Test
    fun usageScreenSeparatesUnpairedAuthExpiredOfflineAndHidesDuplicateErrors() {
        var isUnpaired by mutableStateOf(true)
        var authExpired by mutableStateOf(false)
        var isOffline by mutableStateOf(false)
        var usageState by mutableStateOf<Loadable<UsageSnapshot>>(Loadable.Failed("인증 만료"))
        var pairingClicks = 0
        var retryClicks = 0
        val cachedSnapshot = UsageSnapshot(
            rangeLabel = "12월 22일 – 12월 29일",
            timezone = "Asia/Seoul",
            totalCostUsd = 1.5,
            perDayUsd = 0.2,
            estimatedCostUsd = null,
            billingLabel = "API 결제",
            isApiEquivalent = false,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                UsageScreen(
                    state = usageState,
                    nowMs = 1_765_000_000_000L,
                    onRetry = { retryClicks += 1 },
                    onBack = {},
                    onBudget = { Result.success("ok") },
                    isUnpaired = isUnpaired,
                    authExpired = authExpired,
                    isOffline = isOffline,
                    onOpenPairing = { pairingClicks += 1 },
                )
            }
        }
        compose.onNodeWithText("연결된 Nara가 없어요").assertIsDisplayed()
        compose.onAllNodesWithText("사용량을 불러오지 못했습니다").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(0)
        compose.onAllNodesWithText("예산 알림").assertCountEquals(0)
        compose.onNodeWithText("기기 연결").performClick()

        compose.runOnIdle {
            assertEquals(1, pairingClicks)
            isUnpaired = false
            authExpired = true
        }
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(1)
        compose.onAllNodesWithText("사용량을 불러오지 못했습니다").assertCountEquals(0)
        compose.onAllNodesWithText("예산 알림").assertCountEquals(0)
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()

        compose.runOnIdle {
            assertEquals(2, pairingClicks)
            authExpired = false
            isOffline = true
            usageState = Loadable.Loaded(cachedSnapshot)
        }
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(0)
        compose.onAllNodesWithText("예산 알림").assertCountEquals(0)
        compose.onNodeWithText("다시 시도").performClick()
        compose.runOnIdle { assertEquals(1, retryClicks) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h568dp-xhdpi")
    fun usageLimitRowsWrapWithoutCollisionAndTabsMeet48dpAt320dpLargeFont() {
        val snapshot = multiAccountSnapshot()
        compose.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 2.0f)) {
                AgentFlowTheme(darkTheme = true) {
                    Box(Modifier.width(320.dp).height(568.dp)) {
                        NaraUsageSheet(
                            state = Loadable.Loaded(snapshot),
                            activeHost = testHost(),
                            providers = ProviderDirectory(),
                            nowEpochMs = baseNowMs,
                            isRefreshing = false,
                            isOffline = false,
                            authExpired = false,
                            onOpenPairing = {},
                            onRefresh = {},
                            onOpenSettings = {},
                            onDismiss = {},
                            asFullScreen = true,
                        )
                    }
                }
            }
        }
        val tabLimits = compose.onNodeWithTag("nara-usage-tab-한도").assertIsDisplayed().getUnclippedBoundsInRoot()
        val tabCost = compose.onNodeWithTag("nara-usage-tab-비용").assertIsDisplayed().getUnclippedBoundsInRoot()
        val tabTokens = compose.onNodeWithTag("nara-usage-tab-토큰").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("한도 tab height >= 48dp", (tabLimits.bottom - tabLimits.top).value >= 48f)
        assertTrue("비용 tab height >= 48dp", (tabCost.bottom - tabCost.top).value >= 48f)
        assertTrue("토큰 tab height >= 48dp", (tabTokens.bottom - tabTokens.top).value >= 48f)

        val rowBounds = compose.onNodeWithTag("nara-usage-limit-row-claude:acc-1:5h").getUnclippedBoundsInRoot()
        val labelBounds = compose.onNodeWithText("5시간 세션").assertIsDisplayed().getUnclippedBoundsInRoot()
        val remainingBounds = compose.onNodeWithText("71% 남음").assertIsDisplayed().getUnclippedBoundsInRoot()
        val resetBounds = compose.onNodeWithText("2시간 30분 뒤 초기화").assertIsDisplayed().getUnclippedBoundsInRoot()
        val paceBounds = compose.onNodeWithText("여유 있음").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("label must stay inside row", labelBounds.right <= rowBounds.right + 0.5.dp)
        assertTrue("remaining must stay inside row", remainingBounds.right <= rowBounds.right + 0.5.dp)
        assertTrue(
            "label and remaining must not collide horizontally or vertically",
            labelBounds.right <= remainingBounds.left - 4.dp || labelBounds.bottom <= remainingBounds.top + 0.5.dp,
        )
        assertTrue("reset text must stay inside row", resetBounds.right <= rowBounds.right + 0.5.dp)
        assertTrue("pace text must stay inside row", paceBounds.right <= rowBounds.right + 0.5.dp)
        assertTrue(
            "reset and pace must not collide horizontally or vertically",
            resetBounds.right <= paceBounds.left - 4.dp || resetBounds.bottom <= paceBounds.top + 0.5.dp,
        )

        compose.onNode(hasScrollAction()).performScrollToNode(hasTestTag("nara-usage-accordion-claude:acc-2:1"))
        val accordionRow = compose.onNodeWithTag("nara-usage-accordion-claude:acc-2:1").assertIsDisplayed().getUnclippedBoundsInRoot()
        val accountLabel = compose.onNodeWithText("사무실 계정", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        val accountStatus = compose.onNodeWithText("12% 남음", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("collapsed account label must keep readable width", (accountLabel.right - accountLabel.left) >= 60.dp)
        assertTrue("collapsed account label must stay inside row", accountLabel.right <= accordionRow.right + 0.5.dp)
        assertTrue(
            "collapsed account label and status must not collide",
            accountLabel.right <= accountStatus.left - 4.dp || accountLabel.bottom <= accountStatus.top + 0.5.dp,
        )
    }

    @Test
    fun usageScreenOmitsDuplicateTitleWhenShownInsideSettingsHeader() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                UsageScreen(
                    state = Loadable.Loaded(multiAccountSnapshot()),
                    nowMs = baseNowMs,
                    onRetry = {},
                    onBack = {},
                    onCloseSettings = {},
                )
            }
        }
        compose.onAllNodesWithText("사용량").assertCountEquals(1)
    }

    @Test
    fun accountBreakdownAggregatesDailySliceAndAvoidsFakeZeroForUnpricedOrOldServer() {
        val today = LocalDate.of(2026, 12, 24)
        val nowMs = today.atTime(12, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
        val withAccounts = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-22", "2026-12-23", "2026-12-24"),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-23",
                    provider = "claude",
                    accountId = "acc-a",
                    label = "개인",
                    totals = UsageTokenTotals(totalTokens = 12_000L, resolvedCostUsd = 1.5, costStatus = "reported", turns = 2),
                ),
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-a",
                    label = "개인",
                    totals = UsageTokenTotals(totalTokens = 8_000L, resolvedCostUsd = 0.5, costStatus = "reported", turns = 1),
                ),
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-b",
                    label = "업무",
                    totals = UsageTokenTotals(totalTokens = 5_000L, costStatus = "unknown", unpricedTurns = 2, turns = 2),
                ),
                UsageDailyAccountRow(
                    date = "2026-12-01",
                    provider = "claude",
                    accountId = "acc-a",
                    label = "개인",
                    totals = UsageTokenTotals(totalTokens = 99_000L, resolvedCostUsd = 9.0, costStatus = "reported", turns = 3),
                ),
            ),
        )
        val tokensComputed = computeUsageReportSection(
            snapshot = withAccounts,
            tab = NaraUsageTab.TOKENS,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertEquals(
            listOf("개인" to "2만", "업무" to "5,000"),
            tokensComputed.accountCard?.rows?.map { it.label to it.valueText },
        )
        val costComputed = computeUsageReportSection(
            snapshot = withAccounts,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertEquals(
            listOf("개인" to "$2.00", "업무" to "가격 모름"),
            costComputed.accountCard?.rows?.map { it.label to it.valueText },
        )
        assertEquals("확인된 비용 $2.00", costComputed.accountCard?.headlineText)
        assertTrue(costComputed.hasPartialUnpriced)
        assertNull(costComputed.accountEmptyMessage)

        val emptyDailyFallback = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-23", "2026-12-24"),
            dailyByAccount = emptyList(),
            byAccount = listOf(
                UsageAccountBucket(
                    key = "claude:acc-a",
                    provider = "claude",
                    accountId = "acc-a",
                    label = "개인",
                    totals = UsageTokenTotals(totalTokens = 3_000L, costUsd = 1.25, costStatus = "partial", unpricedTurns = 1, turns = 2),
                ),
                UsageAccountBucket(
                    key = "claude:acc-z",
                    provider = "claude",
                    accountId = "acc-z",
                    label = "무료",
                    totals = UsageTokenTotals(totalTokens = 1_000L, costUsd = 0.0, costStatus = "partial", unpricedTurns = 1, turns = 2),
                ),
            ),
        )
        val fallbackCost = computeUsageReportSection(
            snapshot = emptyDailyFallback,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertEquals(
            listOf("개인" to "$1.25 (일부)", "무료" to "$0.00 (일부)"),
            fallbackCost.accountCard?.rows?.map { it.label to it.valueText },
        )
        assertEquals("확인된 비용 $1.25", fallbackCost.accountCard?.headlineText)
        assertTrue(fallbackCost.hasPartialUnpriced)
        val narrowFallback = computeUsageReportSection(
            snapshot = emptyDailyFallback,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertNull(narrowFallback.accountCard)
        assertEquals("이 기간의 계정별 집계 정보가 없어요.", narrowFallback.accountEmptyMessage)

        val oldServerSnapshot = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            byAccount = null,
            dailyByAccount = null,
        )
        val oldServerComputed = computeUsageReportSection(
            snapshot = oldServerSnapshot,
            tab = NaraUsageTab.TOKENS,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertNull(oldServerComputed.accountCard)
        assertEquals("계정별 집계 정보가 없어요.", oldServerComputed.accountEmptyMessage)

        val unknownWithoutUnpricedTurns = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-u",
                    label = "미산정",
                    totals = UsageTokenTotals(
                        totalTokens = 2_000L,
                        costUsd = 0.0,
                        resolvedCostUsd = null,
                        costStatus = "unknown",
                        unpricedTurns = 0,
                        turns = 2,
                    ),
                ),
            ),
        )
        val unknownCostComputed = computeUsageReportSection(
            snapshot = unknownWithoutUnpricedTurns,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertEquals(
            listOf("미산정" to "가격 모름"),
            unknownCostComputed.accountCard?.rows?.map { it.label to it.valueText },
        )
        assertEquals("가격을 몰라요", unknownCostComputed.accountCard?.headlineText)
        assertFalse(unknownCostComputed.hasPartialUnpriced)

        val unknownWithPositiveRawCost = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-u",
                    label = "혼합",
                    totals = UsageTokenTotals(
                        totalTokens = 2_000L,
                        costUsd = 1.25,
                        resolvedCostUsd = null,
                        costStatus = "unknown",
                        unpricedTurns = 1,
                        turns = 2,
                    ),
                ),
            ),
        )
        val unknownPositiveComputed = computeUsageReportSection(
            snapshot = unknownWithPositiveRawCost,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertEquals(
            listOf("혼합" to "$1.25 (일부)"),
            unknownPositiveComputed.accountCard?.rows?.map { it.label to it.valueText },
        )
        assertEquals("확인된 비용 $1.25", unknownPositiveComputed.accountCard?.headlineText)
        assertTrue(unknownPositiveComputed.hasPartialUnpriced)

        val sameDayZeroAndUnpriced = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "claude",
                    label = "Claude",
                    provider = "claude",
                    costUsd = 0.0,
                    resolvedCostUsd = null,
                    costStatus = "partial",
                    unpricedTurns = 1,
                    tokens = 2_000L,
                    turns = 2,
                    dailyCostUsd = listOf(0.0),
                    dailyResolvedCostUsd = listOf(null),
                    dailyTokens = listOf(2_000L),
                ),
            ),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-z",
                    label = "무료",
                    totals = UsageTokenTotals(
                        totalTokens = 2_000L,
                        costUsd = 0.0,
                        resolvedCostUsd = null,
                        costStatus = "partial",
                        unpricedTurns = 1,
                        turns = 2,
                    ),
                ),
            ),
        )
        val sameDayComputed = computeUsageReportSection(
            snapshot = sameDayZeroAndUnpriced,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertFalse(sameDayComputed.allUnpriced)
        assertTrue(sameDayComputed.hasPartialUnpriced)
        assertEquals("$0.00", sameDayComputed.totalValueText)
        assertEquals("$0.00", sameDayComputed.providerCards.single().headlineText)
        assertEquals("확인된 비용 $0.00", sameDayComputed.accountCard?.headlineText)
        assertEquals(listOf("무료" to "$0.00 (일부)"), sameDayComputed.accountCard?.rows?.map { it.label to it.valueText })

        val sameDayZeroToken = sameDayZeroAndUnpriced.copy(
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "claude",
                    label = "Claude",
                    provider = "claude",
                    costUsd = 0.0,
                    resolvedCostUsd = null,
                    costStatus = "partial",
                    unpricedTurns = 1,
                    tokens = 0L,
                    turns = 2,
                    dailyCostUsd = listOf(0.0),
                    dailyResolvedCostUsd = listOf(null),
                    dailyTokens = listOf(0L),
                ),
            ),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-z",
                    label = "무료",
                    totals = UsageTokenTotals(
                        totalTokens = 0L,
                        costUsd = 0.0,
                        resolvedCostUsd = null,
                        costStatus = "partial",
                        unpricedTurns = 1,
                        turns = 2,
                    ),
                ),
            ),
        )
        val sameDayZeroTokenComputed = computeUsageReportSection(
            snapshot = sameDayZeroToken,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = "claude",
            nowEpochMs = nowMs,
        )
        assertFalse(sameDayZeroTokenComputed.allUnpriced)
        assertTrue(sameDayZeroTokenComputed.hasPartialUnpriced)
        assertEquals("$0.00", sameDayZeroTokenComputed.totalValueText)
        assertEquals("$0.00", sameDayZeroTokenComputed.providerCards.single().headlineText)

        val legacyMixed = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "p1",
                    label = "P1",
                    provider = "p1",
                    costUsd = 0.0,
                    resolvedCostUsd = 0.0,
                    costStatus = "reported",
                    tokens = 1_000L,
                    turns = 1,
                    dailyCostUsd = listOf(0.0),
                    dailyResolvedCostUsd = emptyList(),
                    dailyTokens = listOf(1_000L),
                ),
                UsageSeriesItem(
                    key = "p2",
                    label = "P2",
                    provider = "p2",
                    costUsd = 0.0,
                    resolvedCostUsd = null,
                    costStatus = "unknown",
                    unpricedTurns = 1,
                    tokens = 2_000L,
                    turns = 1,
                    dailyCostUsd = listOf(0.0),
                    dailyResolvedCostUsd = emptyList(),
                    dailyTokens = listOf(2_000L),
                ),
            ),
            dailyByAccount = null,
            byAccount = null,
        )
        val legacyMixedComputed = computeUsageReportSection(
            snapshot = legacyMixed,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = nowMs,
        )
        assertFalse(legacyMixedComputed.allUnpriced)
        assertTrue(legacyMixedComputed.hasPartialUnpriced)
        assertEquals("$0.00", legacyMixedComputed.totalValueText)
        assertEquals("$0.00", legacyMixedComputed.providerCards[0].headlineText)
        assertEquals("가격을 몰라요", legacyMixedComputed.providerCards[1].headlineText)

        val legacyZeroDay = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-23", "2026-12-24"),
            providerSeries = listOf(
                UsageSeriesItem(
                    key = "claude",
                    label = "Claude",
                    provider = "claude",
                    costUsd = 1.0,
                    resolvedCostUsd = null,
                    costStatus = "partial",
                    unpricedTurns = 1,
                    tokens = 2_000L,
                    turns = 2,
                    dailyCostUsd = listOf(1.0, 0.0),
                    dailyResolvedCostUsd = emptyList(),
                    dailyTokens = listOf(2_000L, 0L),
                ),
            ),
            dailyByAccount = null,
            byAccount = null,
        )
        val legacyZeroDayComputed = computeUsageReportSection(
            snapshot = legacyZeroDay,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = nowMs,
        )
        assertTrue(legacyZeroDayComputed.providerCards.isEmpty())
        assertFalse(legacyZeroDayComputed.allUnpriced)
        assertFalse(legacyZeroDayComputed.hasPartialUnpriced)
        assertEquals("$0.00", legacyZeroDayComputed.totalValueText)

        val fallbackPositivePartial = multiAccountSnapshot().copy(
            allDays = emptyList(),
            totalCostUsd = null,
            tokenTotals = UsageTokenTotals(
                totalTokens = 2_000L,
                costUsd = 1.50,
                resolvedCostUsd = null,
                costStatus = "partial",
                unpricedTurns = 1,
                turns = 2,
            ),
            providerSeries = emptyList(),
            modelSeries = emptyList(),
            dailyByAccount = null,
            byAccount = listOf(
                UsageAccountBucket(
                    key = "claude:acc-a",
                    provider = "claude",
                    accountId = "acc-a",
                    label = "개인",
                    totals = UsageTokenTotals(
                        totalTokens = 2_000L,
                        costUsd = 1.50,
                        resolvedCostUsd = null,
                        costStatus = "partial",
                        unpricedTurns = 1,
                        turns = 2,
                    ),
                ),
            ),
        )
        val fallbackPositiveComputed = computeUsageReportSection(
            snapshot = fallbackPositivePartial,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = null,
            nowEpochMs = nowMs,
        )
        assertFalse(fallbackPositiveComputed.allUnpriced)
        assertTrue(fallbackPositiveComputed.hasPartialUnpriced)
        assertEquals("$1.50", fallbackPositiveComputed.totalValueText)
        assertEquals("확인된 비용 $1.50", fallbackPositiveComputed.accountCard?.headlineText)

        val fallbackZeroPartialNoAccounts = multiAccountSnapshot().copy(
            allDays = emptyList(),
            totalCostUsd = null,
            tokenTotals = UsageTokenTotals(
                totalTokens = 2_000L,
                costUsd = 0.0,
                resolvedCostUsd = null,
                costStatus = "partial",
                unpricedTurns = 1,
                turns = 2,
            ),
            providerSeries = emptyList(),
            modelSeries = emptyList(),
            dailyByAccount = null,
            byAccount = null,
        )
        val fallbackZeroComputed = computeUsageReportSection(
            snapshot = fallbackZeroPartialNoAccounts,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.WEEK,
            selectedProviderId = null,
            nowEpochMs = nowMs,
        )
        assertFalse(fallbackZeroComputed.allUnpriced)
        assertTrue(fallbackZeroComputed.hasPartialUnpriced)
        assertEquals("$0.00", fallbackZeroComputed.totalValueText)

        val legacyTotals = UsageTokenTotals(costUsd = 5.0, totalTokens = 2000L, turns = 2)
        val legacyNoSeries = fallbackZeroPartialNoAccounts.copy(
            allDays = listOf("2026-12-23", "2026-12-24"),
            tokenTotals = legacyTotals,
            totalCostUsd = 5.0,
            dailyTotals = emptyMap(),
        )
        fun legacyCost(snapshot: UsageSnapshot, range: NaraUsageRange = NaraUsageRange.DAY) =
            computeUsageReportSection(snapshot, NaraUsageTab.COST, range, null, nowEpochMs = nowMs)
        assertEquals("$5.00", legacyCost(legacyNoSeries, NaraUsageRange.WEEK).totalValueText)
        assertEquals("가격을 몰라요", legacyCost(legacyNoSeries).totalValueText)
        val legacyWithDays = legacyNoSeries.copy(
            dailyTotals = mapOf(
                "2026-12-23" to UsageTokenTotals(costUsd = 3.5, turns = 1),
                "2026-12-24" to UsageTokenTotals(costUsd = 1.5, turns = 1),
            ),
        )
        assertEquals("$1.50", legacyCost(legacyWithDays).totalValueText)
        val unknown = legacyNoSeries.copy(
            allDays = emptyList(),
            totalCostUsd = 0.0,
            tokenTotals = legacyTotals.copy(costUsd = 0.0, costStatus = "unknown"),
        )
        assertEquals("가격을 몰라요", legacyCost(unknown).totalValueText)
        assertFalse(legacyCost(unknown).hasPartialUnpriced)

        listOf(listOf<Double?>(null), emptyList()).forEach { resolvedDaily ->
            val fullRangePartialNoAccounts = multiAccountSnapshot().copy(
                allDays = listOf("2026-12-24"),
                providerSeries = listOf(
                    UsageSeriesItem(
                        key = "claude",
                        label = "Claude",
                        provider = "claude",
                        costUsd = 0.0,
                        resolvedCostUsd = null,
                        costStatus = "partial",
                        unpricedTurns = 1,
                        tokens = 1_000L,
                        turns = 2,
                        dailyCostUsd = listOf(0.0),
                        dailyResolvedCostUsd = resolvedDaily,
                        dailyTokens = listOf(1_000L),
                    ),
                ),
                modelSeries = listOf(
                    UsageSeriesItem(
                        key = "m-zero",
                        label = "M Zero",
                        provider = "claude",
                        costUsd = 0.0,
                        resolvedCostUsd = null,
                        costStatus = "partial",
                        unpricedTurns = 1,
                        tokens = 0L,
                        turns = 2,
                        dailyCostUsd = listOf(0.0),
                        dailyResolvedCostUsd = resolvedDaily,
                        dailyTokens = listOf(0L),
                    ),
                ),
                dailyByAccount = null,
                byAccount = null,
            )
            val fullRangeComputed = computeUsageReportSection(
                snapshot = fullRangePartialNoAccounts,
                tab = NaraUsageTab.COST,
                range = NaraUsageRange.DAY,
                selectedProviderId = null,
                nowEpochMs = nowMs,
            )
            assertFalse(fullRangeComputed.allUnpriced)
            assertTrue(fullRangeComputed.hasPartialUnpriced)
            assertEquals("$0.00", fullRangeComputed.totalValueText)
            assertEquals("$0.00", fullRangeComputed.providerCards.single().headlineText)
            assertEquals("$0.00", fullRangeComputed.providerCards.single().rows.single().valueText)
        }

        val unknownAccountEmptySeries = multiAccountSnapshot().copy(
            allDays = listOf("2026-12-24"),
            totalCostUsd = null,
            providerSeries = emptyList(),
            modelSeries = emptyList(),
            tokenTotals = UsageTokenTotals(totalTokens = 0L, costStatus = "unknown", unpricedTurns = 1, turns = 1),
            dailyByAccount = listOf(
                UsageDailyAccountRow(
                    date = "2026-12-24",
                    provider = "claude",
                    accountId = "acc-u",
                    label = "미산정",
                    totals = UsageTokenTotals(totalTokens = 0L, costStatus = "unknown", unpricedTurns = 1, turns = 1),
                ),
            ),
        )
        val unknownAccountEmptyComputed = computeUsageReportSection(
            snapshot = unknownAccountEmptySeries,
            tab = NaraUsageTab.COST,
            range = NaraUsageRange.DAY,
            selectedProviderId = null,
            nowEpochMs = nowMs,
        )
        assertTrue(unknownAccountEmptyComputed.allUnpriced)
        assertEquals("가격을 몰라요", unknownAccountEmptyComputed.totalValueText)
    }

    private fun captureView(view: View): Bitmap {
        val bitmap = Bitmap.createBitmap(view.width.coerceAtLeast(1), view.height.coerceAtLeast(1), Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun countColoredPixels(bitmap: Bitmap): Int {
        var count = 0
        for (y in 0 until bitmap.height) {
            for (x in 0 until bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val r = Color.red(px)
                val g = Color.green(px)
                val b = Color.blue(px)
                val maxCh = maxOf(r, g, b)
                val minCh = minOf(r, g, b)
                if (maxCh - minCh >= 20) count += 1
            }
        }
        return count
    }

    private fun sampleTopEdgeLuma(bitmap: Bitmap): Double {
        val y = (bitmap.height * 3 / 128).coerceIn(0, bitmap.height - 1)
        val x = bitmap.width / 2
        val px = bitmap.getPixel(x, y)
        return 0.2126 * Color.red(px) + 0.7152 * Color.green(px) + 0.0722 * Color.blue(px)
    }
}
