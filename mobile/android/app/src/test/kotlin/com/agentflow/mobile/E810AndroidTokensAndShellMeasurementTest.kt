package com.agentflow.mobile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class E810AndroidTokensAndShellMeasurementTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun shellHeaderCardsButtonsAndDockMatchE810GeometryAt360x740InDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        var selectedTab by mutableIntStateOf(0)
        val tabs = buildTopLevelTabSpecs(0)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                val tokens = AgentFlowTokens.colors
                Box(modifier = Modifier.width(360.dp).height(740.dp).background(tokens.bg)) {
                    Scaffold(
                        modifier = Modifier.fillMaxSize(),
                        containerColor = tokens.bg,
                        bottomBar = {
                            AgentFlowTabBar(
                                tabs = tabs,
                                selectedIndex = selectedTab,
                                onSelect = { selectedTab = it },
                                modifier = Modifier.testTag("e810-dock"),
                            )
                        },
                    ) { innerPadding ->
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(innerPadding)
                                .padding(horizontal = AgentFlowSpacing.s4u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                        ) {
                            BackHeader(
                                onBack = {},
                                title = "대화",
                                trailing = {
                                    TextAction(
                                        label = "전체 대화",
                                        onClick = {},
                                        modifier = Modifier.testTag("e810-text-action"),
                                    )
                                },
                                modifier = Modifier.testTag("e810-header"),
                            )
                            ScreenTitle(
                                text = "무엇을 맡길까요?",
                                subtitle = "Studio Mac · 연결됨",
                                modifier = Modifier.testTag("e810-title"),
                            )
                            SectionLabel("이어서 확인할 일", modifier = Modifier.testTag("e810-section"))
                            DsCard(modifier = Modifier.testTag("e810-card")) {
                                Box(modifier = Modifier.fillMaxWidth().height(24.dp).testTag("e810-card-child")) {
                                    Text("로그인 오류 확인", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                                }
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                PrimaryActionButton(
                                    label = "대화 열기",
                                    onClick = {},
                                    modifier = Modifier.weight(1f).testTag("e810-primary-btn"),
                                )
                                SecondaryActionButton(
                                    label = "색상 · 설정",
                                    onClick = {},
                                    modifier = Modifier.weight(1f).testTag("e810-secondary-btn"),
                                )
                            }
                        }
                    }
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val header = composeRule.onNodeWithTag("e810-header").assertIsDisplayed().getUnclippedBoundsInRoot()
            composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().assertHasClickAction()
            val textAction = composeRule.onNodeWithTag("e810-text-action").assertIsDisplayed().getUnclippedBoundsInRoot()
            val title = composeRule.onNodeWithTag("e810-title").assertIsDisplayed().getUnclippedBoundsInRoot()
            val card = composeRule.onNodeWithTag("e810-card").assertIsDisplayed().getUnclippedBoundsInRoot()
            val cardChild = composeRule.onNodeWithTag("e810-card-child").assertIsDisplayed().getUnclippedBoundsInRoot()
            val primaryBtn = composeRule.onNodeWithTag("e810-primary-btn").assertIsDisplayed().getUnclippedBoundsInRoot()
            val secondaryBtn = composeRule.onNodeWithTag("e810-secondary-btn").assertIsDisplayed().getUnclippedBoundsInRoot()
            val dock = composeRule.onNodeWithTag("e810-dock").assertIsDisplayed().getUnclippedBoundsInRoot()
            val tabHome = composeRule.onNodeWithContentDescription("대화").assertIsDisplayed().getUnclippedBoundsInRoot()

            val headerH = (header.bottom - header.top).value
            val cardTopPad = (cardChild.top - card.top).value
            val cardBottomPad = (card.bottom - cardChild.bottom).value
            val cardLeftPad = (cardChild.left - card.left).value
            val cardRightPad = (card.right - cardChild.right).value
            val primaryH = (primaryBtn.bottom - primaryBtn.top).value
            val secondaryH = (secondaryBtn.bottom - secondaryBtn.top).value
            val dockH = (dock.bottom - dock.top).value
            val tabHomeH = (tabHome.bottom - tabHome.top).value

            println(
                "E810_MEASURE dark=$isDark " +
                    "header=[${header.left.value},${header.top.value},${header.right.value},${header.bottom.value}] h=$headerH " +
                    "title=[${title.left.value},${title.top.value},${title.right.value},${title.bottom.value}] " +
                    "card=[${card.left.value},${card.top.value},${card.right.value},${card.bottom.value}] pad=(t=$cardTopPad,b=$cardBottomPad,l=$cardLeftPad,r=$cardRightPad) " +
                    "primary=[${primaryBtn.left.value},${primaryBtn.top.value},${primaryBtn.right.value},${primaryBtn.bottom.value}] h=$primaryH " +
                    "secondary=[${secondaryBtn.left.value},${secondaryBtn.top.value},${secondaryBtn.right.value},${secondaryBtn.bottom.value}] h=$secondaryH " +
                    "dock=[${dock.left.value},${dock.top.value},${dock.right.value},${dock.bottom.value}] h=$dockH tabH=$tabHomeH",
            )

            assertTrue("header height == 62dp (actual=$headerH)", abs(headerH - 62f) <= 0.5f)
            assertTrue("text action height >= 48dp", (textAction.bottom - textAction.top).value >= 48f)
            assertEquals(16f, card.left.value, 0.5f)
            assertEquals(344f, card.right.value, 0.5f)
            assertTrue("card symmetric vertical padding <= 1.5dp", abs(cardTopPad - cardBottomPad) <= 1.5f)
            assertTrue("card symmetric horizontal padding <= 1.5dp", abs(cardLeftPad - cardRightPad) <= 1.5f)
            assertTrue("primary button height >= 50dp (actual=$primaryH)", primaryH >= 49.5f)
            assertTrue("secondary button height >= 50dp (actual=$secondaryH)", secondaryH >= 49.5f)
            assertEquals(0f, dock.left.value, 0.5f)
            assertEquals(360f, dock.right.value, 0.5f)
            assertEquals(740f, dock.bottom.value, 0.5f)
            assertEquals(76f, dockH, 0.5f)
            assertEquals((320f - (tabs.size - 1) * AgentFlowDockMetrics.tabGap.value) / tabs.size, (tabHome.right - tabHome.left).value, 0.5f)
            assertEquals(52f, tabHomeH, 0.5f)
            assertTrue("no horizontal clipping", primaryBtn.right.value <= 360.5f && secondaryBtn.right.value <= 360.5f)
        }
    }

    @Test
    fun backHeaderCentersTitleWithoutTrailingAndExposesBackSemanticsAndDisabledButtonsRender() {
        var darkTheme by mutableStateOf(false)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                val tokens = AgentFlowTokens.colors
                Column(
                    modifier = Modifier
                        .width(360.dp)
                        .height(740.dp)
                        .background(tokens.bg)
                        .padding(horizontal = AgentFlowSpacing.s4u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    BackHeader(
                        onBack = {},
                        title = "연결 설정",
                        modifier = Modifier.testTag("e810-centered-header"),
                    )
                    PhasedActionButton(
                        label = "보내기",
                        phase = ButtonPhase.SUBMITTING,
                        onClick = {},
                        modifier = Modifier.fillMaxWidth().testTag("e810-submitting-btn"),
                    )
                }
            }
        }

        for (isDark in listOf(false, true)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().assertHasClickAction()
            val header = composeRule.onNodeWithTag("e810-centered-header").assertIsDisplayed().getUnclippedBoundsInRoot()
            val titleNode = composeRule.onNodeWithText("연결 설정").assertIsDisplayed().getUnclippedBoundsInRoot()
            val headerCenterX = (header.left.value + header.right.value) / 2f
            val titleCenterX = (titleNode.left.value + titleNode.right.value) / 2f
            assertTrue(
                "Expected centered BackHeader title (headerCenter=$headerCenterX, titleCenter=$titleCenterX, isDark=$isDark)",
                abs(headerCenterX - titleCenterX) <= 1.5f,
            )

            val submittingBtn = composeRule.onNodeWithTag("e810-submitting-btn")
                .assertIsDisplayed()
                .assertIsNotEnabled()
                .getUnclippedBoundsInRoot()
            assertTrue(
                "Expected submitting button height >= 50dp",
                (submittingBtn.bottom - submittingBtn.top).value >= 49.5f,
            )
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
    fun backHeaderAndDockMatchE810GeometryAt390x844InDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        val tabs = buildTopLevelTabSpecs(0)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                val tokens = AgentFlowTokens.colors
                Box(modifier = Modifier.width(390.dp).height(844.dp).background(tokens.bg)) {
                    Scaffold(
                        modifier = Modifier.fillMaxSize(),
                        containerColor = tokens.bg,
                        bottomBar = {
                            AgentFlowTabBar(
                                tabs = tabs,
                                selectedIndex = 0,
                                onSelect = {},
                                modifier = Modifier.testTag("e810-dock-390"),
                            )
                        },
                    ) { innerPadding ->
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(innerPadding)
                                .padding(horizontal = AgentFlowSpacing.s4u),
                        ) {
                            BackHeader(
                                onBack = {},
                                title = "연결 설정",
                                modifier = Modifier.testTag("e810-header-390"),
                            )
                        }
                    }
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val header = composeRule.onNodeWithTag("e810-header-390").assertIsDisplayed().getUnclippedBoundsInRoot()
            val dock = composeRule.onNodeWithTag("e810-dock-390").assertIsDisplayed().getUnclippedBoundsInRoot()
            val tabHome = composeRule.onNodeWithContentDescription("대화").assertIsDisplayed().getUnclippedBoundsInRoot()

            assertEquals(74f, (header.bottom - header.top).value, 0.5f)
            assertEquals(390f, dock.right.value, 0.5f)
            assertEquals(844f, dock.bottom.value, 0.5f)
            assertEquals(76f, (dock.bottom - dock.top).value, 0.5f)
            assertEquals((350f - (tabs.size - 1) * AgentFlowDockMetrics.tabGap.value) / tabs.size, (tabHome.right - tabHome.left).value, 0.5f)
            assertEquals(52f, (tabHome.bottom - tabHome.top).value, 0.5f)
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h568dp-xhdpi")
    fun threeTabsShareDockWidthAndStayTappableAt320x568WithBadgeInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        var selectedTab by mutableIntStateOf(0)
        val tabs = buildTopLevelTabSpecs(120)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(320.dp).height(568.dp).background(AgentFlowTokens.colors.bg)) {
                    AgentFlowTabBar(
                        tabs = tabs,
                        selectedIndex = selectedTab,
                        onSelect = { selectedTab = it },
                        modifier = Modifier.testTag("e810-dock-320"),
                    )
                }
            }
        }

        assertEquals(listOf("대화", "확인", "프로젝트"), tabs.map { it.label })
        val dockInset = AgentFlowDockMetrics.horizontalInset.value + AgentFlowDockMetrics.capsulePadding.value
        val gap = AgentFlowDockMetrics.tabGap.value
        val tabWidth = (320f - 2 * dockInset - (tabs.size - 1) * gap) / tabs.size

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val dock = composeRule.onNodeWithTag("e810-dock-320").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertEquals(0f, dock.left.value, 0.5f)
            assertEquals(320f, dock.right.value, 0.5f)

            tabs.forEachIndexed { index, tab ->
                val node = composeRule.onNodeWithContentDescription(tab.label).assertIsDisplayed().assertHasClickAction()
                val bounds = node.getUnclippedBoundsInRoot()
                val expectedLeft = dockInset + index * (tabWidth + gap)
                assertEquals("${tab.label} left dark=$isDark", expectedLeft, bounds.left.value, 1f)
                assertEquals("${tab.label} right dark=$isDark", expectedLeft + tabWidth, bounds.right.value, 1f)
                assertTrue("${tab.label} height >= 48dp", (bounds.bottom - bounds.top).value >= 48f)

                node.performClick()
                composeRule.waitForIdle()
                assertEquals(index, selectedTab)
            }
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w390dp-h740dp-xhdpi")
    fun backHeaderUsesCompact62dpHeightOnShortWide390x740Window() {
        var darkTheme by mutableStateOf(true)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                val tokens = AgentFlowTokens.colors
                Column(
                    modifier = Modifier
                        .width(390.dp)
                        .height(740.dp)
                        .background(tokens.bg)
                        .padding(horizontal = AgentFlowSpacing.s4u),
                ) {
                    BackHeader(
                        onBack = {},
                        title = "연결 설정",
                        modifier = Modifier.testTag("e810-header-390x740"),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val header = composeRule.onNodeWithTag("e810-header-390x740")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertEquals(62f, (header.bottom - header.top).value, 0.5f)
        }
    }
}
