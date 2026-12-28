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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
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
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.nara.NaraPaceStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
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
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UsageProviderEntry
import com.agentflow.mobile.core.model.UsageSeriesItem
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.UsageTokenTotals
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.MobileMenuActions
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import com.agentflow.mobile.ui.components.NaraUsageSheet
import com.agentflow.mobile.ui.components.buildUsageProviderGroups
import com.agentflow.mobile.ui.components.computeUsageReportSection
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.flow.emptyFlow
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

    private val baseNowMs = 1_765_000_000_000L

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
        allDays = listOf(
            "2026-12-01",
            "2026-12-02",
            "2026-12-03",
            "2026-12-04",
            "2026-12-05",
            "2026-12-06",
            "2026-12-07",
        ),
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
                dailyCostUsd = listOf(1.0, 2.0, 1.5, 3.0, 2.0, 1.0, 2.0),
                dailyTokens = listOf(5_000L, 6_000L, 7_000L, 8_000L, 6_000L, 6_000L, 7_000L),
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
                dailyCostUsd = listOf(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                dailyTokens = listOf(1_500L, 1_500L, 1_500L, 1_500L, 1_500L, 1_500L, 1_500L),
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
                dailyCostUsd = listOf(1.0, 2.0, 1.5, 3.0, 2.0, 1.0, 2.0),
                dailyTokens = listOf(5_000L, 6_000L, 7_000L, 8_000L, 6_000L, 6_000L, 7_000L),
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
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs + 3_600_000L, null))
        assertNull(computeTimeRemainingPercent(baseNowMs, baseNowMs + 3_600_000L, 0))
        assertNull(formatResetCountdownKo(baseNowMs, null))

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
        val result = buildUsageProviderGroups(
            snapshot = multiAccountSnapshot(staleWindow = true),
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
        assertEquals(0, antigravity.accounts.size)
        assertTrue(antigravity.unavailableReason!!.contains("자동 조회를 지원하지 않아요"))

        assertEquals(listOf("집 Mac"), result.staleNames)
        assertTrue(result.hasAnyPaceTick)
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
                        hosts = listOf(testHost(), testHost("mini", "사무실 Mini")),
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
                        hosts = listOf(testHost(), testHost("mini", "사무실 Mini")),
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

        compose.onAllNodesWithTag("nara-usage-filter-dot", useUnmergedTree = true).assertCountEquals(0)
        compose.onNodeWithTag("nara-usage-filter-toggle").performClick()
        compose.onNodeWithTag("nara-usage-ai-codex").performClick()
        compose.onNodeWithTag("nara-usage-filter-dot", useUnmergedTree = true).assertIsDisplayed()
        compose.onAllNodesWithTag("nara-usage-provider-card-claude").assertCountEquals(0)
        compose.onNodeWithTag("nara-usage-provider-card-codex").assertIsDisplayed()

        compose.onNodeWithTag("nara-usage-tab-비용").performClick()
        compose.onAllNodesWithText("$0.00").assertCountEquals(0)
        compose.onAllNodesWithText("가격을 몰라요").onFirst().assertIsDisplayed()

        compose.onNodeWithTag("nara-usage-tab-토큰").performClick()
        compose.onAllNodesWithText("1.1만").onFirst().assertIsDisplayed()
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
