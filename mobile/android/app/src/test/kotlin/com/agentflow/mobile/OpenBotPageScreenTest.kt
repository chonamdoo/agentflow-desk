package com.agentflow.mobile

import android.os.SystemClock
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotPageDeadline
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.HtmlResultCard
import com.agentflow.mobile.ui.screens.OpenBotPageGuard
import com.agentflow.mobile.ui.screens.PageClock
import com.agentflow.mobile.ui.screens.pageTimeLeftMs
import com.agentflow.mobile.viewmodel.BotParityViewModel
import com.agentflow.mobile.viewmodel.AskedAt
import com.agentflow.mobile.viewmodel.markedFrom
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class OpenBotPageScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private class Owner : LifecycleOwner {
        val registry = LifecycleRegistry.createUnsafe(this)
        override val lifecycle: Lifecycle get() = registry
    }

    private val owner = Owner()
    private val expired = mutableListOf<String>()
    private var shownAgain = 0
    private var now = PageClock(1_000_000L, 5_000L)

    private fun page(expiresAt: Long?) = BotPageSummary(
        pageId = "p1", botId = "b1", title = "주간 보고", sourceKind = "page_blocks_v1", currentVersion = 1L,
        visibility = "private", expiresAt = expiresAt, revokedAt = null, createdAt = 1L, updatedAt = 1L,
    )

    private fun move(state: Lifecycle.State) {
        compose.runOnIdle { owner.registry.currentState = state }
        compose.waitForIdle()
    }

    private fun wait16Seconds() {
        compose.mainClock.advanceTimeBy(16_000L)
        compose.waitForIdle()
    }

    private fun guard(expiresAt: Long?, deadline: BotPageDeadline? = null) {
        compose.setContent {
            CompositionLocalProvider(LocalLifecycleOwner provides owner) {
                OpenBotPageGuard(page(expiresAt), { expired += it }, { shownAgain++ }, deadline) { now }
            }
        }
        move(Lifecycle.State.RESUMED)
    }

    @Test
    fun timeLeftUsesWhicheverClockMovedFurther() {
        val opened = PageClock(1_000L, 100L)
        assertEquals(9_000L, pageTimeLeftMs(11_000L, opened, PageClock(2_000L, 1_100L)))
        assertEquals(1_000L, pageTimeLeftMs(11_000L, opened, PageClock(10_000L, 200L)))
        assertTrue(pageTimeLeftMs(11_000L, opened, PageClock(500L, 20_000L)) <= 0)
    }

    @Test
    fun aPageWithTimeLeftStaysAndOneThatRanOutCloses() {
        guard(expiresAt = 1_030_000L)
        wait16Seconds()
        assertEquals(emptyList<String>(), expired)
        now = PageClock(900_000L, 36_000L)
        wait16Seconds()
        assertEquals(listOf("p1"), expired)
    }

    @Test
    fun comingBackChecksTheServerAndTheClockAtOnce() {
        guard(expiresAt = 1_030_000L)
        assertEquals(0, shownAgain)
        move(Lifecycle.State.CREATED)
        now = PageClock(1_060_000L, 65_000L)
        move(Lifecycle.State.RESUMED)
        assertEquals(1, shownAgain)
        assertEquals(listOf("p1"), expired)
    }

    @Test
    fun aPageWithoutAnEndNeverExpires() {
        guard(expiresAt = null)
        now = PageClock(9_000_000L, 9_000_000L)
        wait16Seconds()
        assertEquals(emptyList<String>(), expired)
    }

    private fun openViewer(
        desk: BotPageDesk,
        screen: LifecycleOwner? = null,
        beforeOpening: () -> Unit = {},
    ): BotParityViewModel {
        val viewModel = BotParityViewModel(desk, desk)
        compose.setContent {
            val state by viewModel.state.collectAsState()
            val shownOn = screen ?: LocalLifecycleOwner.current
            CompositionLocalProvider(LocalLifecycleOwner provides shownOn) {
              AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BotParitySection(
                        state = state,
                        onRefresh = viewModel::refreshAll,
                        onOpenPage = viewModel::openPageBundle,
                        onClosePage = viewModel::closePageBundle,
                        onRevokePage = viewModel::revokePage,
                        onConfirmDashboard = {},
                        onPageExpired = viewModel::expireOpenPage,
                        onRecheckPage = viewModel::recheckOpenPage,
                        onPageVisible = viewModel::pageVisible,
                        onEditMemoryDraft = {},
                        onSaveMemoryDraft = {},
                        onApproveMemory = {},
                        onForgetMemory = {},
                        onToggleChecklistItem = { _, _, _ -> },
                    )
                }
              }
            }
        }
        compose.runOnIdle { viewModel.bind(botPageHost, "b1") }
        compose.onNodeWithText("자료").performClick()
        compose.runOnIdle { beforeOpening() }
        compose.onNodeWithText("열기").performScrollTo().performClick()
        return viewModel
    }

    @Test
    fun aDeadlineMarkedOnArrivalOutlivesARebuiltScreenAndAClockSetBack() {
        now = PageClock(-2_600_000L, 45_000L)
        guard(expiresAt = 1_030_000L, deadline = BotPageDeadline(1_030_000L, 1_000_000L, 5_000L))
        assertEquals(listOf("p1"), expired)
    }

    @Test
    fun theServersLifetimeSetsTheDeadlineOnThePhoneClock() {
        val bundle = BotPageBundle(page(expiresAt = 500L), "page_blocks_v1", emptyList(), null, serverLifetimeMs = 720_000L)
        assertEquals(BotPageDeadline(1_720_000L, 1_000_000L, 5_000L), bundle.markedFrom(AskedAt(1_000_000L, 5_000L)).deadline)
        val silent = bundle.copy(serverLifetimeMs = null)
        assertEquals(BotPageDeadline(500L, 1_000_000L, 5_000L), silent.markedFrom(AskedAt(1_000_000L, 5_000L)).deadline)
    }

    @Test
    fun theOpenViewerTrustsTheServersClockOverAFastPhoneClock() {
        val desk = BotPageDesk().apply {
            expiresAt = System.currentTimeMillis() + 600_000L
            serverLifetimeMs = 720_000L
        }
        val viewModel = openViewer(desk) { desk.expiresAt = System.currentTimeMillis() - 1 }
        compose.waitForIdle()
        assertEquals(null, viewModel.state.value.pagesError)
        compose.onNodeWithText("처음 본문").assertExists()
    }

    @Test
    fun theOpenViewerClosesAPageWhoseTimeHasRunOut() {
        val desk = BotPageDesk().apply { expiresAt = System.currentTimeMillis() + 600_000L }
        val viewModel = openViewer(desk) { desk.expiresAt = System.currentTimeMillis() - 1 }
        compose.waitUntil(5_000) { viewModel.state.value.pagesError != null }
        compose.onNodeWithText("처음 본문").assertDoesNotExist()
        compose.onNodeWithText("만료된 자료라 화면에서 지웠습니다.").assertExists()
    }

    @Test
    fun aPageThatIsNotOnScreenHoldsNoConnection() {
        val desk = BotPageDesk()
        owner.registry.currentState = Lifecycle.State.RESUMED
        openViewer(desk, screen = owner)
        compose.waitUntil(5_000) { desk.events.subscriptionCount.value == 1 }
        move(Lifecycle.State.CREATED)
        compose.waitUntil(5_000) { desk.events.subscriptionCount.value == 0 }
        move(Lifecycle.State.RESUMED)
        compose.waitUntil(5_000) { desk.events.subscriptionCount.value == 1 }
    }

    @Test
    fun aSlowFirstAnswerDoesNotStretchTheDeadline() {
        val desk = BotPageDesk().apply {
            expiresAt = System.currentTimeMillis() + 600_000L
            serverLifetimeMs = 600_000L
        }
        lateinit var held: CompletableDeferred<Unit>
        var askedMonotonicMs = 0L
        val viewModel = openViewer(desk) {
            held = desk.holdNext()
            askedMonotonicMs = SystemClock.elapsedRealtime()
        }
        compose.runOnIdle {
            ShadowSystemClock.advanceBy(Duration.ofMinutes(5))
            held.complete(Unit)
        }
        compose.waitUntil(5_000) { viewModel.state.value.selectedPageBundle != null }
        val deadline = requireNotNull(viewModel.state.value.selectedPageBundle?.deadline)
        assertTrue(deadline.markedMonotonicMs - askedMonotonicMs < 60_000L)
    }

    @Test
    fun theOpenViewerClosesWhenThePageIsRevoked() {
        val desk = BotPageDesk()
        openViewer(desk)
        compose.onNodeWithText("처음 본문").assertExists()

        compose.runOnIdle {
            desk.revoke()
            desk.changed()
        }
        compose.waitUntil(5_000) { compose.onAllNodesWithText("처음 본문").fetchSemanticsNodes().isEmpty() }
        compose.onNodeWithText("철회된 자료라 화면에서 지웠습니다.").assertExists()
    }

    @Test
    fun htmlResultCardTogglesPreviewRawAndExpands() {
        val raw = "<section><h2>속도</h2><script>alert(1)</script></section>"
        val preview = HtmlResultPreview(
            schema = "afdesk.html-preview/1",
            supported = true,
            strippedCount = 1,
            truncated = true,
            nodes = listOf(
                HtmlPreviewNode.Heading(2, "속도"),
                HtmlPreviewNode.Table(null, listOf("항목", "값"), listOf(listOf("중앙값", "86 ms"))),
            ),
        )
        compose.setContent {
            AgentFlowTheme {
                HtmlResultCard(pageId = "pg-html", title = "search.html", rawSource = raw, htmlPreview = preview)
            }
        }
        compose.onNodeWithTag("html-result-preview").assertExists()
        compose.onNodeWithTag("html-result-table-scroll").assertExists()
        compose.onNodeWithTag("html-result-stripped-notice").assertExists()
        compose.onNodeWithTag("html-result-truncated-notice").assertExists()
        compose.onNodeWithTag("html-result-mode-raw").performClick()
        compose.onNodeWithText(raw).assertExists()
        compose.onNodeWithTag("html-result-expand-btn").performClick()
        compose.onNodeWithTag("html-result-expanded-dialog").assertExists()
        compose.onNodeWithTag("html-result-expanded-close").performClick()
        compose.onNodeWithTag("html-result-card").assertExists()
    }
}
