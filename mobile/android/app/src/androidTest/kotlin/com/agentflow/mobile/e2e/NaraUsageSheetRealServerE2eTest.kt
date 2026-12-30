package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import java.time.DayOfWeek
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.temporal.TemporalAdjusters
import java.util.Locale
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class NaraUsageSheetRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun drawerOpensUsageSheetAndSwitchesTabsAgainstRealServer() {
        val pairUri = InstrumentationRegistry.getArguments().getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(launchIntent) {
            completeInitialPairing()

            waitForTag("home-welcome-header", timeoutMs = 20_000L)
            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 20_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").performClick()

            openUsageSheetFromDrawer()

            waitForTag("nara-usage-screen", timeoutMs = 10_000L)
            composeRule.onNodeWithTag("nara-usage-screen").assertIsDisplayed()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("agentflow-tab-capsule").fetchSemanticsNodes().isEmpty()
            }
            composeRule.onNodeWithTag("nara-part-head").assertIsDisplayed()
            composeRule.onAllNodesWithText("사용량").assertCountEquals(1)

            composeRule.onNodeWithTag("nara-usage-filter-toggle").assertIsDisplayed().performClick()
            waitForTag("nara-usage-filters", timeoutMs = 5_000L)
            composeRule.onNodeWithTag("nara-usage-filters").assertIsDisplayed()

            composeRule.onNodeWithTag("nara-usage-filter-toggle").assertIsDisplayed().performClick()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("nara-usage-filters").fetchSemanticsNodes().isEmpty()
            }

            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsDisplayed().assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsDisplayed().assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsDisplayed().assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-비용").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-토큰").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-한도").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsNotSelected()

            composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("nara-usage-screen").fetchSemanticsNodes().isEmpty()
            }
            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 10_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").assertIsDisplayed()
        }
    }

    @Test
    fun costTabMatchesRealServerAccountBreakdownAcrossRangesAndProviderFilter() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val ownerToken = args.getString("afdesk_owner_token")?.trim().orEmpty()
        require(pairUri.isNotEmpty() && serverUrl.isNotEmpty() && ownerToken.isNotEmpty()) {
            "Missing real-server instrumentation args ('afdesk_pair_uri', 'afdesk_server_url', 'afdesk_owner_token')"
        }

        val zone = ZoneId.systemDefault()
        val today = LocalDate.now(zone)
        val firstOfPrevMonth = today.minusMonths(1).withDayOfMonth(1)
        val sixtyOneDaysAgo = today.minusDays(61)
        val from = if (firstOfPrevMonth.isBefore(sixtyOneDaysAgo)) firstOfPrevMonth else sixtyOneDaysAgo
        val tzOffsetMinutes = (zone.rules.getOffset(Instant.now()).totalSeconds / 60).coerceIn(-840, 840)
        val reportJson = fetchUsageReport(serverUrl, ownerToken, from.toString(), today.toString(), tzOffsetMinutes)

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(launchIntent) {
            completeInitialPairing()

            waitForTag("home-welcome-header", timeoutMs = 20_000L)
            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 20_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").performClick()

            openUsageSheetFromDrawer()

            waitForTag("nara-usage-screen", timeoutMs = 10_000L)
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsDisplayed().performClick()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsSelected()
            waitForTag("nara-usage-report-total", timeoutMs = 10_000L)

            val ranges = listOf(
                Triple("오늘", today, today),
                Triple("이번 주", today.with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY)), today),
                Triple("이번 달", today.withDayOfMonth(1), today),
            )
            ranges.forEach { (label, start, end) ->
                composeRule.onNodeWithTag("nara-usage-range-$label").assertIsDisplayed().performClick()
                composeRule.onNodeWithTag("nara-usage-range-$label").assertIsSelected()
                assertCostMatchesServer(reportJson, start, end, providerFilter = null)
            }

            val firstProvider = firstReportedProvider(reportJson)
            if (firstProvider != null) {
                composeRule.onNodeWithTag("nara-usage-filter-toggle").assertIsDisplayed().performClick()
                waitForTag("nara-usage-filters", timeoutMs = 5_000L)
                val providerChipTag = "nara-usage-ai-$firstProvider"
                waitForTag(providerChipTag, timeoutMs = 5_000L)
                composeRule.onNodeWithTag(providerChipTag).assertIsDisplayed().performClick()
                composeRule.onNodeWithTag(providerChipTag).assertIsSelected()
                assertCostMatchesServer(reportJson, today.withDayOfMonth(1), today, providerFilter = firstProvider)

                composeRule.onNodeWithTag("nara-usage-ai-all").assertIsDisplayed().performClick()
                composeRule.onNodeWithTag("nara-usage-ai-all").assertIsSelected()
                assertCostMatchesServer(reportJson, today.withDayOfMonth(1), today, providerFilter = null)
            }
        }
    }

    private fun fetchUsageReport(
        serverUrl: String,
        ownerToken: String,
        from: String,
        to: String,
        tzOffsetMinutes: Int,
    ): JSONObject {
        val url = "$serverUrl/api/usage/report?from=$from&to=$to&tzOffsetMinutes=$tzOffsetMinutes"
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 10_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $ownerToken")
        }
        val code = conn.responseCode
        val body = (if (code in 200..299) conn.inputStream else conn.errorStream)
            ?.bufferedReader(Charsets.UTF_8)
            ?.use { it.readText() }
            .orEmpty()
        conn.disconnect()
        assertEquals("GET /api/usage/report failed: $body", 200, code)
        return JSONObject(body)
    }

    private fun firstReportedProvider(report: JSONObject): String? {
        val providerSeries = report.optJSONObject("series")?.optJSONArray("provider")
        if (providerSeries != null && providerSeries.length() > 0) {
            val key = providerSeries.optJSONObject(0)?.optString("key")?.trim().orEmpty()
            if (key.isNotEmpty()) return key
        }
        val daily = report.optJSONArray("dailyByAccount")
        if (daily != null && daily.length() > 0) {
            val provider = daily.optJSONObject(0)?.optString("provider")?.trim().orEmpty()
            if (provider.isNotEmpty()) return provider
        }
        return null
    }

    private fun assertCostMatchesServer(
        report: JSONObject,
        start: LocalDate,
        end: LocalDate,
        providerFilter: String?,
    ) {
        val daysArray = report.optJSONArray("days")
        val allDays = buildList {
            if (daysArray != null) {
                for (i in 0 until daysArray.length()) {
                    add(daysArray.optString(i))
                }
            }
        }
        val sliceDays = allDays.filter { raw ->
            val parsed = runCatching { LocalDate.parse(raw) }.getOrNull() ?: return@filter false
            !parsed.isBefore(start) && !parsed.isAfter(end)
        }.toSet()
        val isFullRange = allDays.isEmpty() || sliceDays.size == allDays.size

        val expectedAccounts = aggregateExpectedAccounts(report, sliceDays, allDays.isNotEmpty(), isFullRange, providerFilter)
        val expectedAccountHeadline = when {
            expectedAccounts.isEmpty() -> null
            expectedAccounts.any { it.hasKnown } && expectedAccounts.any { it.hasUnpriced } ->
                "확인된 비용 ${formatUsd(expectedAccounts.sumOf { it.knownCost })}"
            expectedAccounts.any { it.hasKnown } -> formatUsd(expectedAccounts.sumOf { it.knownCost })
            expectedAccounts.any { it.hasUnpriced } -> "가격을 몰라요"
            else -> "기록 없음"
        }

        if (expectedAccountHeadline != null) {
            composeRule.waitUntil(timeoutMillis = 10_000L) {
                composeRule.onAllNodesWithTag("nara-usage-account-breakdown", useUnmergedTree = true)
                    .fetchSemanticsNodes().isNotEmpty()
            }
            val accountMatcher = hasAnyAncestor(hasTestTag("nara-usage-account-breakdown"))
            composeRule.onAllNodes(hasText(expectedAccountHeadline) and accountMatcher, useUnmergedTree = true)
                .onFirst()
                .performScrollTo().assertIsDisplayed()
            expectedAccounts.forEach { acc ->
                val expectedRowValue = when {
                    acc.hasKnown && acc.hasUnpriced -> "${formatUsd(acc.knownCost)} (일부)"
                    acc.hasKnown -> formatUsd(acc.knownCost)
                    acc.hasUnpriced -> "가격 모름"
                    else -> "기록 없음"
                }
                composeRule.onAllNodes(hasText(expectedRowValue) and accountMatcher, useUnmergedTree = true)
                    .onFirst()
                    .performScrollTo().assertIsDisplayed()
            }

            val expectedBodyText = when {
                expectedAccounts.any { it.hasKnown } -> formatUsd(expectedAccounts.sumOf { it.knownCost })
                expectedAccounts.any { it.hasUnpriced } -> "가격을 몰라요"
                else -> "$0.00"
            }
            val totalMatcher = hasAnyAncestor(hasTestTag("nara-usage-report-total"))
            composeRule.onAllNodes(hasText(expectedBodyText) and totalMatcher, useUnmergedTree = true)
                .onFirst()
                .performScrollTo().assertIsDisplayed()
        } else {
            composeRule.onAllNodesWithTag("nara-usage-account-breakdown", useUnmergedTree = true)
                .assertCountEquals(0)
            val totalNodeTexts = composeRule.onAllNodes(
                hasAnyAncestor(hasTestTag("nara-usage-report-total")),
                useUnmergedTree = true,
            ).fetchSemanticsNodes()
            assertTrue("Expected usage report total node to render", totalNodeTexts.isNotEmpty())
        }
    }

    private data class ExpectedAccountCost(
        val key: String,
        var knownCost: Double = 0.0,
        var hasKnown: Boolean = false,
        var hasUnpriced: Boolean = false,
    )

    private fun aggregateExpectedAccounts(
        report: JSONObject,
        sliceDays: Set<String>,
        hasAllDays: Boolean,
        isFullRange: Boolean,
        providerFilter: String?,
    ): List<ExpectedAccountCost> {
        val acc = linkedMapOf<String, ExpectedAccountCost>()
        fun matchesProvider(provider: String): Boolean =
            providerFilter == null || provider.equals(providerFilter, ignoreCase = true)
        fun record(provider: String, accountId: String, totals: JSONObject?) {
            if (totals == null) return
            val key = "${provider.trim().lowercase()}:${accountId.trim()}"
            val entry = acc.getOrPut(key) { ExpectedAccountCost(key = key) }
            val status = totals.optString("costStatus", "").trim().lowercase()
            val unpricedTurns = totals.optInt("unpricedTurns", 0)
            val turns = totals.optInt("turns", 0)
            val hasResolved = totals.has("resolvedCostUsd") && !totals.isNull("resolvedCostUsd")
            val resolved = if (hasResolved) totals.optDouble("resolvedCostUsd") else Double.NaN
            val hasRaw = totals.has("costUsd") && !totals.isNull("costUsd")
            val rawCost = if (hasRaw) totals.optDouble("costUsd") else Double.NaN
            val unpriced = status == "unknown" || status == "partial" || unpricedTurns > 0
            when {
                hasResolved && resolved.isFinite() -> {
                    entry.knownCost += resolved
                    entry.hasKnown = true
                    if (unpriced) entry.hasUnpriced = true
                }
                unpriced -> {
                    if (hasRaw && rawCost.isFinite() && (rawCost > 0.0 || (status != "unknown" && turns > unpricedTurns))) {
                        entry.knownCost += rawCost
                        entry.hasKnown = true
                    }
                    entry.hasUnpriced = true
                }
                hasRaw && rawCost.isFinite() && (turns > 0 || rawCost > 0.0) -> {
                    entry.knownCost += rawCost
                    entry.hasKnown = true
                }
                turns > 0 -> entry.hasUnpriced = true
            }
        }
        val daily = report.optJSONArray("dailyByAccount")
        if (daily != null && daily.length() > 0) {
            for (i in 0 until daily.length()) {
                val row = daily.optJSONObject(i) ?: continue
                val provider = row.optString("provider")
                val date = row.optString("date")
                if (matchesProvider(provider) && (!hasAllDays || date in sliceDays)) {
                    record(provider, row.optString("accountId"), row.optJSONObject("totals"))
                }
            }
        } else if (isFullRange) {
            val byAccount = report.optJSONArray("byAccount")
            if (byAccount != null) {
                for (i in 0 until byAccount.length()) {
                    val row = byAccount.optJSONObject(i) ?: continue
                    val provider = row.optString("provider")
                    if (matchesProvider(provider)) {
                        record(provider, row.optString("accountId"), row.optJSONObject("totals"))
                    }
                }
            }
        }
        return acc.values.toList()
    }

    private fun formatUsd(value: Double): String = String.format(Locale.US, "$%,.2f", value)

    private fun openUsageSheetFromDrawer() {
        waitForTag("drawer-usage-row", timeoutMs = 10_000L)
        val row = composeRule.onNodeWithTag("drawer-usage-row")
        val drawer = composeRule.onNodeWithTag("drawer-scroll-content")
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            row.performScrollTo()
            val viewport = drawer.fetchSemanticsNode().boundsInRoot
            val bounds = row.fetchSemanticsNode().boundsInRoot
            row.isDisplayed() && !bounds.isEmpty && viewport.contains(bounds.center)
        }
        row.assertIsDisplayed().performClick()
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = if (waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L) == "코드가 같습니다") {
            "코드가 같습니다"
        } else {
            "주소가 같습니다"
        }
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("호스트 확인하고 연결"), timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("이 권한으로 연결"), timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server during registration step")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("대화로"), timeoutMs = 15_000L)
        scrollToAndClick("대화로")
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForContentDescription(desc: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithContentDescription(desc).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun waitForAnyScrollableText(labels: List<String>, timeoutMs: Long): String {
        var matched: String? = null
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            matched = labels.firstOrNull { hasAnyNodeWithText(it) }
            matched != null
        }
        return checkNotNull(matched)
    }

    private fun scrollToAndClick(text: String) {
        val scrollable = composeRule.onAllNodes(hasScrollAction()).fetchSemanticsNodes()
        if (scrollable.isNotEmpty()) {
            runCatching {
                composeRule.onNode(hasScrollAction()).performScrollToNode(hasText(text, substring = true))
            }
        }
        composeRule.onAllNodesWithText(text, substring = true).onFirst().performClick()
    }
}
