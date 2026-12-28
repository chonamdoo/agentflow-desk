package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.core.designsystem.components.nara.InMemoryTurnJumpBookmarkPersistence
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraTurnJumpRail
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailItem
import com.agentflow.mobile.core.designsystem.components.nara.clampTurnStepIndex
import com.agentflow.mobile.core.designsystem.components.nara.decodeTurnJumpBookmarks
import com.agentflow.mobile.core.designsystem.components.nara.encodeTurnJumpBookmarks
import com.agentflow.mobile.core.designsystem.components.nara.extractBotTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.extractRoomTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.extractSessionTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.filterTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.resolveNextTurnJumpTarget
import com.agentflow.mobile.core.designsystem.components.nara.sampleRailTickItems
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForBot
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForRoom
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForSession
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionUserQuestion
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w400dp-h800dp-xhdpi")
class TurnJumpRailTests {
    @get:Rule val compose = createComposeRule()

    @Test
    fun extractsSessionTurnsWithIndexingErrorsQuestionsAndBookmarks() {
        val longBody = "가".repeat(160)
        val messages = listOf(
            ProjectSessionMessage(
                messageId = "s-1",
                role = BotChatRole.USER,
                content = "  첫 번째   질문입니다\n줄바꿈 포함 ",
                createdAtEpochMs = 1_700_000_000_000L,
            ),
            ProjectSessionMessage(
                messageId = "s-empty",
                role = BotChatRole.ASSISTANT,
                content = "   ",
            ),
            ProjectSessionMessage(
                messageId = "s-2",
                role = BotChatRole.ASSISTANT,
                content = longBody,
                isError = true,
            ),
            ProjectSessionMessage(
                messageId = "s-3",
                role = BotChatRole.ASSISTANT,
                content = "",
                userQuestion = SessionUserQuestion(
                    requestId = "req-1",
                    status = "pending",
                    questions = persistentListOf(
                        SessionQuestion(
                            id = "q-1",
                            question = "어느 브랜치에서 진행할까요?",
                        ),
                    ),
                ),
            ),
        )

        val extracted = extractSessionTurnJumpItems(messages, bookmarkedIds = setOf("s-2"))

        assertEquals(3, extracted.size)
        assertEquals(0, extracted[0].turnIndex)
        assertEquals("s-1", extracted[0].id)
        assertEquals("나", extracted[0].speakerLabel)
        assertEquals("첫 번째 질문입니다 줄바꿈 포함", extracted[0].preview)
        assertTrue(extracted[0].timestamp.matches(Regex("\\d{2}:\\d{2}")))
        assertFalse(extracted[0].isBookmarked)
        assertFalse(extracted[0].hasError)

        assertEquals(1, extracted[1].turnIndex)
        assertEquals("s-2", extracted[1].id)
        assertEquals("어시스턴트", extracted[1].speakerLabel)
        assertEquals(120, extracted[1].preview.length)
        assertTrue(extracted[1].preview.endsWith("…"))
        assertTrue(extracted[1].isBookmarked)
        assertTrue(extracted[1].hasError)

        assertEquals(2, extracted[2].turnIndex)
        assertEquals("s-3", extracted[2].id)
        assertEquals("어느 브랜치에서 진행할까요?", extracted[2].preview)
    }

    @Test
    fun extractsBotTurnsWithDisplayNameAndSkipsBlankMessages() {
        val messages = listOf(
            BotChatMessage(
                messageId = "b-1",
                conversationId = "c-1",
                seq = 1,
                role = BotChatRole.USER,
                content = "배포 상태 확인해줘",
            ),
            BotChatMessage(
                messageId = "b-blank",
                conversationId = "c-1",
                seq = 2,
                role = BotChatRole.ASSISTANT,
                content = "",
            ),
            BotChatMessage(
                messageId = "b-2",
                conversationId = "c-1",
                seq = 3,
                role = BotChatRole.ASSISTANT,
                content = "정상 운영 중입니다.",
                createdAtEpochMs = 1_700_000_060_000L,
            ),
        )

        val extracted = extractBotTurnJumpItems(messages, botDisplayName = "운영 봇", bookmarkedIds = setOf("b-1"))

        assertEquals(2, extracted.size)
        assertEquals("나", extracted[0].speakerLabel)
        assertTrue(extracted[0].isBookmarked)
        assertEquals("운영 봇", extracted[1].speakerLabel)
        assertEquals(1, extracted[1].turnIndex)
        assertEquals("정상 운영 중입니다.", extracted[1].preview)
    }

    @Test
    fun extractsMultiBotRoomTurnsSkippingPassSignalsAndFlaggingFailures() {
        val messages = listOf(
            RoomMessage(
                messageId = "r-1",
                roomId = "room-a",
                senderRole = "user",
                content = "@alpha @beta 설계 검토 부탁해",
            ),
            RoomMessage(
                messageId = "r-pass",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "alpha",
                content = "(pass)",
            ),
            RoomMessage(
                messageId = "r-2",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "alpha",
                content = "API 경계가 명확합니다.",
            ),
            RoomMessage(
                messageId = "r-3",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "beta",
                content = "",
                status = "failed",
            ),
        )

        val extracted = extractRoomTurnJumpItems(
            messages = messages,
            participantNames = mapOf("alpha" to "알파", "beta" to "베타"),
            bookmarkedIds = setOf("r-2"),
        )

        assertEquals(3, extracted.size)
        assertEquals("나", extracted[0].speakerLabel)
        assertEquals(0, extracted[0].turnIndex)
        assertEquals("알파", extracted[1].speakerLabel)
        assertTrue(extracted[1].isBookmarked)
        assertEquals(1, extracted[1].turnIndex)
        assertEquals("베타", extracted[2].speakerLabel)
        assertEquals("응답 실패", extracted[2].preview)
        assertTrue(extracted[2].hasError)
        assertEquals(2, extracted[2].turnIndex)
    }

    @Test
    fun bookmarksAreIsolatedPerScopeAndPersistAcrossReload() {
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(persistence = persistence)
        val sessionScope = turnJumpScopeForSession("sess-1")
        val botScope = turnJumpScopeForBot("bot-1")
        val roomScope = turnJumpScopeForRoom("room-1")

        assertEquals("session:sess-1", sessionScope)
        assertEquals("bot:bot-1", botScope)
        assertEquals("room:room-1", roomScope)

        assertTrue(store.toggle(sessionScope, "m-1"))
        assertTrue(store.toggle(botScope, "m-1"))
        assertTrue(store.toggle(roomScope, "m-2"))

        assertTrue(store.isBookmarked(sessionScope, "m-1"))
        assertTrue(store.isBookmarked(botScope, "m-1"))
        assertFalse(store.isBookmarked(roomScope, "m-1"))
        assertTrue(store.isBookmarked(roomScope, "m-2"))

        val reloaded = TurnJumpBookmarkStore(persistence = persistence)
        assertEquals(setOf("m-1"), reloaded.bookmarkedIds(sessionScope))
        assertEquals(setOf("m-1"), reloaded.bookmarkedIds(botScope))
        assertEquals(setOf("m-2"), reloaded.bookmarkedIds(roomScope))

        assertFalse(reloaded.toggle(sessionScope, "m-1"))
        assertFalse(reloaded.isBookmarked(sessionScope, "m-1"))
        assertTrue(reloaded.isBookmarked(botScope, "m-1"))
        assertTrue(reloaded.isBookmarked(roomScope, "m-2"))
    }

    @Test
    fun bookmarkStoreEvictsOldestEntriesByPerScopeAndGlobalCaps() {
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(
            persistence = persistence,
            maxPerScope = 2,
            maxTotalEntries = 3,
        )
        val sessionScope = turnJumpScopeForSession("s1")
        val roomScope = turnJumpScopeForRoom("r1")

        store.toggle(sessionScope, "a")
        store.toggle(sessionScope, "b")
        store.toggle(sessionScope, "c")

        assertEquals(setOf("b", "c"), store.bookmarkedIds(sessionScope))
        assertEquals(2, store.scopeCount(sessionScope))

        store.toggle(roomScope, "x")
        store.toggle(roomScope, "y")

        assertEquals(3, store.totalCount())
        assertFalse(store.isBookmarked(sessionScope, "b"))
        assertTrue(store.isBookmarked(sessionScope, "c"))
        assertEquals(setOf("x", "y"), store.bookmarkedIds(roomScope))
    }

    @Test
    fun clearAllRemovesAllScopesAndClearsPersistenceOnAuthLoss() {
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(persistence = persistence)
        store.toggle(turnJumpScopeForSession("s1"), "m-1")
        store.toggle(turnJumpScopeForBot("b1"), "m-2")
        store.toggle(turnJumpScopeForRoom("r1"), "m-3")

        assertEquals(3, store.totalCount())
        store.clearAll()

        assertEquals(0, store.totalCount())
        assertTrue(store.snapshots.value.isEmpty())
        assertTrue(persistence.load().isEmpty())
        assertTrue(store.bookmarkedIds(turnJumpScopeForSession("s1")).isEmpty())
    }

    @Test
    fun bookmarkEncodingHandlesSpecialCharactersAndCorruptInput() {
        val original = mapOf(
            "session:a:b;c" to listOf("id:1;2\nline", "id-2"),
            "room:r|9" to listOf("msg:x"),
        )
        val encoded = encodeTurnJumpBookmarks(original)
        assertEquals(original, decodeTurnJumpBookmarks(encoded))
        assertTrue(decodeTurnJumpBookmarks("corrupt-data").isEmpty())
        assertTrue(decodeTurnJumpBookmarks("").isEmpty())
        assertTrue(decodeTurnJumpBookmarks("1;99:short").isEmpty())
    }

    @Test
    fun filterBookmarkedSteppingAndPrevNextClampingWorkCorrectly() {
        val items = listOf(
            TurnJumpRailItem(id = "t0", turnIndex = 0, preview = "p0", speakerLabel = "나", isBookmarked = false),
            TurnJumpRailItem(id = "t1", turnIndex = 1, preview = "p1", speakerLabel = "봇", isBookmarked = true),
            TurnJumpRailItem(id = "t2", turnIndex = 2, preview = "p2", speakerLabel = "나", isBookmarked = false),
            TurnJumpRailItem(id = "t3", turnIndex = 3, preview = "p3", speakerLabel = "봇", isBookmarked = true),
            TurnJumpRailItem(id = "t4", turnIndex = 4, preview = "p4", speakerLabel = "나", isBookmarked = false),
        )

        assertEquals(0, clampTurnStepIndex(0, -1, 5))
        assertEquals(4, clampTurnStepIndex(4, 1, 5))
        assertEquals(2, clampTurnStepIndex(1, 1, 5))
        assertNull(clampTurnStepIndex(0, 1, 0))

        assertEquals(listOf("t1", "t3"), filterTurnJumpItems(items, bookmarkedOnly = true).map { it.id })
        assertEquals(5, filterTurnJumpItems(items, bookmarkedOnly = false).size)

        assertEquals("t1", resolveNextTurnJumpTarget(items, "t0", delta = 1, bookmarkedOnly = true)?.id)
        assertEquals("t1", resolveNextTurnJumpTarget(items, "t2", delta = -1, bookmarkedOnly = true)?.id)
        assertEquals("t3", resolveNextTurnJumpTarget(items, "t2", delta = 1, bookmarkedOnly = true)?.id)
        assertEquals("t3", resolveNextTurnJumpTarget(items, "t3", delta = 1, bookmarkedOnly = true)?.id)
        assertEquals("t1", resolveNextTurnJumpTarget(items, "t1", delta = -1, bookmarkedOnly = true)?.id)
        assertEquals("t0", resolveNextTurnJumpTarget(items, "t0", delta = -1, bookmarkedOnly = false)?.id)
        assertEquals("t4", resolveNextTurnJumpTarget(items, "t4", delta = 1, bookmarkedOnly = false)?.id)

        val unstarred = items.map { it.copy(isBookmarked = false) }
        assertNull(resolveNextTurnJumpTarget(unstarred, "t0", delta = 1, bookmarkedOnly = true))
    }

    @Test
    fun sampleRailTicksPreservesEndpointsAndHighlightsBookmarks() {
        val items = (0 until 40).map { idx ->
            TurnJumpRailItem(
                id = "t-$idx",
                turnIndex = idx,
                preview = "turn $idx",
                speakerLabel = if (idx % 2 == 0) "나" else "봇",
                isBookmarked = idx == 15,
                hasError = idx == 27,
            )
        }
        val ticks = sampleRailTickItems(items, maxTicks = 10)
        assertEquals(10, ticks.size)
        assertEquals("t-0", ticks.first().id)
        assertEquals("t-39", ticks.last().id)
        assertTrue(ticks.any { it.id == "t-15" })
        assertTrue(ticks.any { it.id == "t-27" })
    }

    @Test
    fun railHidesForSingleTurnAndClearsOverlayOnConversationSwitchAndAuthLoss() {
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence())
        val twoTurns = listOf(
            TurnJumpRailItem(id = "m-1", turnIndex = 0, preview = "첫 질문", speakerLabel = "나"),
            TurnJumpRailItem(id = "m-2", turnIndex = 1, preview = "첫 답변", speakerLabel = "봇"),
        )
        var items by mutableStateOf(twoTurns.take(1))
        var conversationKey by mutableStateOf("sess-a")
        var authExpired by mutableStateOf(false)
        var darkTheme by mutableStateOf(false)

        compose.setContent {
            CompositionLocalProvider(LocalTurnJumpBookmarkStore provides store) {
                AgentFlowTheme(darkTheme = darkTheme) {
                    val listState = rememberLazyListState()
                    Box(modifier = Modifier.fillMaxSize()) {
                        LazyColumn(state = listState) {
                            items(items, key = { it.id }) { item ->
                                Text(item.preview)
                            }
                        }
                        NaraTurnJumpRail(
                            items = items,
                            listState = listState,
                            scopeKey = turnJumpScopeForSession(conversationKey),
                            conversationKey = conversationKey,
                            authExpired = authExpired,
                        )
                    }
                }
            }
        }

        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)

        compose.runOnIdle { items = twoTurns }
        compose.onNodeWithTag("nara-turn-jump-rail").assertIsDisplayed()
        compose.onNodeWithContentDescription("대화 목차 열기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("nara-turn-jump-panel").assertIsDisplayed()

        compose.onNodeWithTag("nara-turn-jump-star-m-2")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertTrue(store.isBookmarked(turnJumpScopeForSession("sess-a"), "m-2"))

        compose.onNodeWithTag("nara-turn-jump-filter-bookmarked").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.onNodeWithTag("nara-turn-jump-item-m-2").assertIsDisplayed()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-item-m-1").fetchSemanticsNodes().size)

        compose.runOnIdle { conversationKey = "sess-b" }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)

        compose.runOnIdle { darkTheme = true }
        compose.onNodeWithContentDescription("대화 목차 열기").performClick()
        compose.onNodeWithTag("nara-turn-jump-panel").assertIsDisplayed()

        compose.runOnIdle { authExpired = true }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w960dp-h720dp-xhdpi")
    fun tabletPopoverSupportsExpandStarAndNavigation() {
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence())
        val turns = listOf(
            TurnJumpRailItem(id = "m-1", turnIndex = 0, preview = "아키텍처 점검", speakerLabel = "나"),
            TurnJumpRailItem(id = "m-2", turnIndex = 1, preview = "리스크 2건 발견", speakerLabel = "봇", hasError = true),
            TurnJumpRailItem(id = "m-3", turnIndex = 2, preview = "패치 완료", speakerLabel = "봇"),
        )

        compose.setContent {
            CompositionLocalProvider(LocalTurnJumpBookmarkStore provides store) {
                AgentFlowTheme(darkTheme = true) {
                    val listState = rememberLazyListState()
                    Box(modifier = Modifier.fillMaxSize()) {
                        LazyColumn(state = listState) {
                            items(turns, key = { it.id }) { item ->
                                Text(item.preview)
                            }
                        }
                        NaraTurnJumpRail(
                            items = turns,
                            listState = listState,
                            scopeKey = turnJumpScopeForRoom("room-tablet"),
                            conversationKey = "room-tablet",
                        )
                    }
                }
            }
        }

        compose.onNodeWithTag("nara-turn-jump-rail").assertIsDisplayed()
        compose.onNodeWithContentDescription("대화 목차 열기").performClick()
        compose.onNodeWithTag("nara-turn-jump-panel").assertIsDisplayed()
        compose.onNodeWithTag("nara-turn-jump-star-m-2").performClick()
        assertTrue(store.isBookmarked(turnJumpScopeForRoom("room-tablet"), "m-2"))
        compose.onNodeWithTag("nara-turn-jump-item-m-3").performClick()
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
    }
}
